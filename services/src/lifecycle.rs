//! What the backend does as the app starts, as its window closes, and as it exits.

use crate::prelude::*;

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
    // The Tasks page's items changed on disk, read again.
    crate::services::tasks::watch(app);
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
