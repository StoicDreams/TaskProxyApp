pub(crate) use crate::app::AppUpdate;
use crate::os::{Os, Spec, StartEnv};
use crate::prelude::*;
use std::future::Future;

/// The app's version, which the window `window` shows in its title.
pub(crate) fn get_version(app: &AppCtx, window: Option<&str>) -> String {
    let version = app.host().version();
    if let Some(window) = window {
        app.host()
            .set_title(window, &format!("Task Proxy - v{}", version));
    }
    version
}

/// The newer release of the app, or None when it is up to date.
pub(crate) async fn check_update(app: AppCtx) -> Result<Option<AppUpdate>, String> {
    app.host().check_update().await
}

/// Installs the newer release, if there is one, and restarts into it.
pub(crate) async fn install_update(app: AppCtx) -> Result<String, String> {
    let installed = app.host().install_update().await?;
    if installed == crate::app::Installed::Nothing {
        return Ok("App is up to date.".to_string());
    }
    after_install(&app, installed).await
}

/// Saves what's open, then ends or restarts into the update installed. A save that fails stops it there, with the
/// error, so nothing changed is lost to the restart (2026-12-09: the saves' errors were dropped and it restarted).
async fn after_install(app: &AppCtx, installed: crate::app::Installed) -> Result<String, String> {
    // Restarting or ending skips the save that normally happens when the window closes.
    let mut unsaved = Vec::new();
    // Each read in its file's turn, after every save of it begun before, so an older copy never lands after this one
    // (and this one, read before them, never replaced what they saved).
    let app_saved = crate::appdata::in_save_order(app, crate::appdata::APPDATA_FILENAME, async {
        // (App data never read is the blank default, and is never written over what's saved: nothing of it to lose)
        match get_state_data::<TaskProxyData>(app) {
            Ok(data) if data.is_saved => save_app_data_to_local_storage(app, &data).await.map(|_| ()),
            _ => Ok(()),
        }
    })
    .await;
    if let Err(err) = app_saved {
        unsaved.push(err);
    }
    if let Ok(id) = get_state_data::<ProjectData>(app).map(|data| data.id)
        && !id.is_empty()
    {
        let project_saved = crate::appdata::in_project_save_order(app, &id, async {
            // (Another project opened meanwhile was saved as it was left)
            match get_state_data::<ProjectData>(app) {
                Ok(data) if data.id == id => persist_project_data(data, app).await.map(|_| ()),
                _ => Ok(()),
            }
        })
        .await;
        if let Err(err) = project_saved {
            unsaved.push(err);
        }
    }
    if !unsaved.is_empty() {
        let why = unsaved.join(" ");
        return Err(if installed == crate::app::Installed::Exit {
            format!("The update is ready to install, but your changes couldn't be saved ({why}). Save them, then close Task Proxy to finish updating.")
        } else {
            format!("The update is installed, but your changes couldn't be saved ({why}). Save them, then restart Task Proxy to finish updating.")
        });
    }
    if installed == crate::app::Installed::Exit {
        app.exit(0);
        return Ok("Update installing...".to_string());
    }
    restart_app(app).await.map_err(|err| {
        format!(
            "The update was installed, but Task Proxy could not restart itself ({}). Close Task Proxy and open it again to finish updating.",
            err
        )
    })?;
    Ok("Update installed and app restarting...".to_string())
}

/// The program to start again: the AppImage itself when running from one, since the running file is inside its
/// mount, which goes away with this copy.
fn current_binary() -> Result<PathBuf, String> {
    #[cfg(target_os = "linux")]
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        return Ok(PathBuf::from(appimage));
    }
    crate::os::this_program().map_err(|err| err.to_string())
}

/// Tells the copy a restart starts that it replaces this one (the native app's `single::REPLACES`).
pub const REPLACES: &str = "TASKPROXY_REPLACES";

/// How long a new copy of the app must keep running before this copy exits, in checks a tenth of a second apart.
const RESTART_CHECKS: usize = 20;
const RESTART_STEP: Duration = Duration::from_millis(100);
const RESTART_ATTEMPTS: usize = 3;

/// Starts a new copy of the app and exits this one once the new copy is running.
/// Tauri's restart exits even when the new copy fails to start, which left no app open at all.
/// When the new copy fails every attempt, this copy keeps running and returns the error.
pub(crate) async fn restart_app(app: &AppCtx) -> Result<(), String> {
    let path = current_binary()?;
    let os = crate::os::of(app);
    let spec = restart_spec(os.as_ref(), &path);
    let mut error = String::new();
    for _ in 0..RESTART_ATTEMPTS {
        match start_and_confirm(os.as_ref(), &spec, RESTART_CHECKS, || sleep(RESTART_STEP)).await {
            Ok(()) => {
                app.exit(0);
                return Ok(());
            }
            Err(err) => {
                eprintln!("Restart attempt failed: {}", err);
                error = err;
            }
        }
    }
    Err(error)
}

/// How the new copy is started: `path` with this copy's arguments, the computer's own environment, and told it
/// replaces this one.
fn restart_spec(os: &dyn Os, path: &std::path::Path) -> Spec {
    // The new copy starts with the computer's own environment. An AppImage sets up its own as it starts, and handing
    // it this copy's made each restart nest another AppImage's folders in front of the last.
    let mut spec = Spec::new(path.to_string_lossy())
        .args(std::env::args_os().skip(1).map(|arg| arg.to_string_lossy().into_owned()))
        .start_env(StartEnv::Own)
        .envs(os.host_env());
    // AppImageLauncher 3.0.0-beta-3 starts AppImages through an interpreter that hands AppImageLauncher an argument
    // list with no end marker, so a start fails whenever the memory after that list is not empty. This variable makes
    // the interpreter start the AppImage directly.
    if cfg!(target_os = "linux") && os.var("APPIMAGE").is_some() {
        spec = spec.env("APPIMAGELAUNCHER_DISABLE", "1");
    }
    // The new copy replaces this one: it waits for this one to end rather than asking it to show its window and ending
    // (the native app's `single::REPLACES`)
    spec.env(REPLACES, "1")
}

/// Starts a program and checks `checks` times, `pause` apart, that it is still running.
async fn start_and_confirm<F: Future<Output = ()>>(
    os: &dyn Os,
    spec: &Spec,
    checks: usize,
    mut pause: impl FnMut() -> F,
) -> Result<(), String> {
    let mut started = os.start(spec).map_err(|err| err.to_string())?;
    for _ in 0..checks {
        pause().await;
        if let Some(exit) = started.process.try_wait().map_err(|err| err.to_string())? {
            return Err(format!("the new copy stopped at once with {}", exit));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os::Played;

    /// The new copy is told it replaces this one, so it waits for this one to end rather than handing over to it and
    /// ending at once, which made every restart into an update fail (2026-12-07).
    #[test]
    fn the_new_copy_is_told_it_replaces_this_one() {
        let played = Played::new();
        let spec = restart_spec(&played, std::path::Path::new("/opt/taskproxy"));
        assert!(spec.env.iter().any(|(name, value)| name == REPLACES && value.as_deref() == Some("1")), "{:?}", spec.env);
    }

    /// A save that fails before restarting into an update is said, and the app isn't restarted, so the changes it
    /// holds aren't lost (2026-12-09: the save's error was dropped and it restarted).
    #[tokio::test]
    async fn an_update_never_restarts_over_changes_that_couldnt_be_saved() {
        let dir = tempfile::tempdir().unwrap();
        // (The data folder is a file, so nothing can be saved in it)
        std::fs::write(dir.path().join("data"), "x").unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let played = crate::os::play(&app);
        std::fs::create_dir_all(dir.path().join("shop")).unwrap();
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = String::from("an-update-never-restarts");
            project.path = dir.path().join("shop").to_string_lossy().to_string();
        }
        for installed in [crate::app::Installed::Restart, crate::app::Installed::Exit] {
            let err = after_install(&app, installed).await.unwrap_err();
            assert!(err.contains("your changes couldn't be saved") && err.contains("Save them"), "{err}");
        }
        assert!(played.calls().is_empty(), "no new copy started: {:?}", played.calls());
    }

    /// The save before an update's restart waits for a save of the app's data begun before it, then writes the data as
    /// it is by then: it wrote the copy it took at once, and the older save, landing after it, put older data back.
    #[tokio::test]
    async fn an_updates_save_lands_after_an_older_save_with_the_newer_data() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let set_region = |region: &str| {
            let mut data = app.state::<SharedAppData>().lock().unwrap();
            data.is_saved = true;
            data.data.insert(String::from("region"), serde_json::json!(region));
            data.clone()
        };
        let old = set_region("old");
        let older = {
            let app = app.clone();
            async move { save_app_data_to_local_storage(&app, &old).await.map(|_| ()).unwrap() }
        };
        set_region("new");
        let saved = {
            let app = app.clone();
            async move { after_install(&app, crate::app::Installed::Exit).await }
        };
        crate::appdata::tests::lands_after_an_older_save(&app, crate::appdata::APPDATA_FILENAME, older, saved).await.unwrap();
        assert_eq!(get_app_data_from_local_storage(&app).await.unwrap().data["region"], "new");
    }

    #[tokio::test]
    async fn a_process_that_keeps_running_counts_as_started() {
        let played = Played::new();
        played.program("taskproxy", |call| {
            call.wait_until_ended();
            0
        });
        let spec = Spec::new("taskproxy").arg("--minimized");
        assert!(start_and_confirm(&played, &spec, 3, || async {}).await.is_ok());
        assert_eq!(played.calls()[0].args, ["--minimized"]);
    }

    #[tokio::test]
    async fn a_process_that_stops_at_once_is_an_error() {
        let played = Played::new();
        played.program("taskproxy", |_| 3);
        let waiting = played.clone();
        let err = start_and_confirm(&played, &Spec::new("taskproxy"), 3, || {
            let played = waiting.clone();
            async move {
                // (Checked once it has stopped)
                let pid = played.calls()[0].pid;
                played.ended(pid).await;
            }
        })
        .await
        .unwrap_err();
        assert_eq!(err, "the new copy stopped at once with exit code 3");
    }

    #[tokio::test]
    async fn a_process_that_cannot_start_is_an_error() {
        let played = Played::new();
        assert!(
            start_and_confirm(&played, &Spec::new("/nonexistent/taskproxy"), 3, || async {})
                .await
                .is_err()
        );
    }
}
