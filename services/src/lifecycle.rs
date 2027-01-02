//! What the backend does as the app starts, as its window closes, and as it exits.

use crate::prelude::*;

/// Ends the process now, once all that matters is saved. Not through the C library's `exit`: it unloads the graphics
/// libraries while the app's other threads still run, which corrupted memory and ended the app as a crash (2026-12-22).
/// The system lets go of all it held.
pub fn end_process(code: i32) -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    #[cfg(unix)]
    // SAFETY: only ends the process
    unsafe {
        libc::_exit(code)
    }
    #[cfg(not(unix))]
    std::process::exit(code)
}

/// Starts the backend's own work, once the app context is made.
pub fn start(app: &AppCtx) {
    // Where installed language packs are kept, for the editor's language servers.
    crate::services::languages::init(app);
    crate::services::theme_packages::init(app);
    // Streams project files to the window for previews, so large files such as videos are never sent whole.
    if let Err(err) = crate::services::file_server::start(app.clone()) {
        eprintln!("The file preview server could not start: {}", err);
    }
    // Lets scripts Task Proxy runs open terminals in it, rather than windows of their own.
    if let Err(err) = crate::services::script_api::start(app.clone()) {
        eprintln!("Scripts cannot reach Task Proxy: {}", err);
    }
    crate::services::terminal_controller::remove_stale_temp_scripts(app);
    // The approved browsers and the log of what they did, for Remote Connections.
    crate::app::spawn(crate::remote::load(app.clone()));
    crate::app::spawn(crate::background::background_tasks(app.clone()));
    // Changes made to the open project's pages and settings outside Task Proxy, as through git.
    crate::app::spawn(crate::services::project_watch::watch(app.clone()));
    // Every project's git status, as its repo changes.
    crate::app::spawn(crate::services::git_watch::watch(app.clone()));
    // The Tasks page's items changed on disk, read again.
    crate::services::tasks::watch(app);
    // The open project kept in step with the services its plugins sync it with.
    crate::plugins::sync::watch(app);
    // The open project's triggers turned on here, run when their moment comes.
    crate::services::triggers::watch(app);
    // The open project's tests run again when a file is saved, where Run on Save is on.
    crate::services::test_runner::watch(app);
    // The team told of runs ending, where a project is set to.
    crate::services::team_notify::watch(app);
}

/// Saves the app's data and the open project's now, from the backend's own copies, as the header's Save does: what
/// each said, or why it couldn't be saved.
pub async fn save_now(app: &AppCtx) -> (Result<(), String>, Result<(), String>) {
    join!(save_app_data_in_order(app), save_project_data_in_order(app))
}

/// Saves the app's data as it is now, once every save of it begun before has been written (so an older copy never
/// lands after this one). Data never read is never written over.
async fn save_app_data_in_order(app: &AppCtx) -> Result<(), String> {
    crate::appdata::in_save_order(app, crate::appdata::APPDATA_FILENAME, async {
        let app_data = app.try_state::<SharedAppData>().and_then(|state| state.lock().ok().map(|data| data.to_owned()));
        match app_data {
            Some(data) if data.is_saved => save_app_data_to_local_storage(app, &data).await.map(|_| ()),
            // (Never read, so never written over)
            _ => Err(String::from("The app's data isn't loaded, so it wasn't saved.")),
        }
    })
    .await
}

/// Saves the open project's data as it is now, as `save_app_data_in_order` saves the app's. With none open, nothing.
async fn save_project_data_in_order(app: &AppCtx) -> Result<(), String> {
    let open = |app: &AppCtx| {
        app.try_state::<CurrentProject>()
            .and_then(|state| state.lock().ok().map(|data| data.to_owned()))
            .filter(|data| !data.id.is_empty())
    };
    let Some(id) = open(app).map(|data| data.id) else {
        return Ok(());
    };
    crate::appdata::in_project_save_order(app, &id, async {
        // (Another project opened meanwhile was saved as it was left)
        match open(app).filter(|data| data.id == id) {
            Some(data) => persist_project_data(data, app).await.map(|_| ()),
            None => Ok(()),
        }
    })
    .await
}

/// Saves everything as the window closes. The window first sends what it has changed and not yet sent, such as a
/// setting changed a moment ago or a draft still being typed, then says it is ready (`close_ready`). A window that
/// doesn't answer is waited for only so long.
pub async fn save_on_close(app: &AppCtx) {
    let _ = tokio::time::timeout(
        crate::services::shared_data::CLOSE_WAIT,
        crate::services::shared_data::CLOSE_READY.notified(),
    )
    .await;
    let save_app_data = async {
        if let Err(err) = save_app_data_in_order(app).await {
            eprintln!("App data could not be saved as the window closed: {}", err);
        }
    };
    let save_project_data = async {
        if let Err(err) = save_project_data_in_order(app).await {
            eprintln!(
                "The project's data could not be saved as the window closed: {}",
                err
            );
        }
    };
    let save_remote_log = async {
        if let Err(err) = crate::remote::save_log(app).await {
            eprintln!(
                "The Remote Connections log could not be saved as the window closed: {}",
                err
            );
        }
    };
    join!(save_app_data, save_project_data, save_remote_log);
}

/// Ends what the app started, as it exits. Exiting skips destructors, which would leave scripts and temp files
/// behind.
pub fn shutdown(app: &AppCtx) {
    let processes = app
        .state::<crate::services::terminal_controller::TerminalManager>()
        .processes
        .clone();
    crate::app::block_on(crate::services::terminal_controller::shutdown(processes));
    crate::app::block_on(crate::services::lsp::stop_all(app));
    // (Each project's VPN tells its server it's leaving)
    crate::services::vpn::close_all(app);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appdata::tests::lands_after_an_older_save;

    /// Ending the process runs nothing the libraries left to run at its exit, and gives its code. (Run in a process of
    /// its own by the test after it, as it ends the one it's in.)
    #[cfg(unix)]
    #[test]
    #[ignore = "ends the process it runs in: run by ending_the_app_runs_none_of_the_libraries_exit_work"]
    fn ends_this_process() {
        extern "C" fn at_exit() {
            // SAFETY: only ends the process, with a code of its own
            unsafe { libc::_exit(3) }
        }
        // SAFETY: a function that takes and gives nothing, there for as long as the process
        assert_eq!(unsafe { libc::atexit(at_exit) }, 0);
        end_process(7);
    }

    #[cfg(unix)]
    #[test]
    fn ending_the_app_runs_none_of_the_libraries_exit_work() {
        let this = std::env::current_exe().unwrap();
        let ended = std::process::Command::new(this).args(["lifecycle::tests::ends_this_process", "--exact", "--ignored"]).output().unwrap();
        assert_eq!(ended.status.code(), Some(7), "{}", String::from_utf8_lossy(&ended.stdout));
    }

    /// Says which session it's in, to the file named. (Run in a process of its own by the test after it.)
    #[cfg(unix)]
    #[test]
    #[ignore = "run by a_program_on_its_own_is_in_no_terminal_of_this_ones"]
    fn says_its_session() {
        let Ok(file) = std::env::var("SAY_SESSION_IN") else { return };
        // SAFETY: both only read this process's ids
        let ids = unsafe { (libc::getpid(), libc::getsid(0)) };
        std::fs::write(file, format!("{} {}", ids.0, ids.1)).unwrap();
    }

    /// A program started on its own leads a session of its own, so the terminal this one is in, closing, doesn't end
    /// it (2026-12-28: a new build of the app ended with the terminal the first was started from).
    #[cfg(unix)]
    #[test]
    fn a_program_on_its_own_is_in_no_terminal_of_this_ones() {
        let dir = tempfile::tempdir().unwrap();
        let said = dir.path().join("said");
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command.args(["lifecycle::tests::says_its_session", "--exact", "--ignored"]).env("SAY_SESSION_IN", &said);
        crate::os::on_its_own(&mut command);
        let mut child = command.spawn().unwrap();
        let id = child.id();
        assert!(child.wait().unwrap().success());
        assert_eq!(std::fs::read_to_string(said).unwrap(), format!("{id} {id}"));
    }

    fn set_region(app: &AppCtx, region: &str) -> TaskProxyData {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("region"), serde_json::json!(region));
        data.clone()
    }

    /// Saving now (the header's Save, and closing) waits for a save of the app's data begun before it and still
    /// writing, and then writes the data as it is by then: it wrote the copy it took at once, and the older save,
    /// landing after it, put the older data back on disk.
    #[tokio::test]
    async fn saving_now_lands_after_an_older_save_with_the_newer_data() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let old = set_region(&app, "old");
        let older = {
            let app = app.clone();
            async move { save_app_data_to_local_storage(&app, &old).await.map(|_| ()).unwrap() }
        };
        set_region(&app, "new");
        let saved = {
            let app = app.clone();
            async move { save_now(&app).await }
        };
        let (saved_app, saved_project) = lands_after_an_older_save(&app, crate::appdata::APPDATA_FILENAME, older, saved).await;
        saved_app.unwrap();
        saved_project.unwrap();
        assert_eq!(get_app_data_from_local_storage(&app).await.unwrap().data["region"], "new");
    }
}
