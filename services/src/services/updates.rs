pub(crate) use crate::app::AppUpdate;
use crate::prelude::*;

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
    // Restarting or ending skips the save that normally happens when the window closes.
    if let Ok(data) = get_state_data::<TaskProxyData>(&app) {
        _ = save_app_data_to_local_storage(&app, &data).await;
    }
    if let Ok(data) = get_state_data::<ProjectData>(&app)
        && !data.id.is_empty()
    {
        _ = persist_project_data(data, &app).await;
    }
    if installed == crate::app::Installed::Exit {
        app.exit(0);
        return Ok("Update installing...".to_string());
    }
    restart_app(&app).await.map_err(|err| {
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
    std::env::current_exe().map_err(|err| err.to_string())
}

/// How long a new copy of the app must keep running before this copy exits.
const RESTART_CHECK: Duration = Duration::from_secs(2);
const RESTART_ATTEMPTS: usize = 3;

/// Starts a new copy of the app and exits this one once the new copy is running.
/// Tauri's restart exits even when the new copy fails to start, which left no app open at all.
/// When the new copy fails every attempt, this copy keeps running and returns the error.
pub(crate) async fn restart_app(app: &AppCtx) -> Result<(), String> {
    let path = current_binary()?;
    let mut error = String::new();
    for _ in 0..RESTART_ATTEMPTS {
        let mut command = std::process::Command::new(&path);
        command.args(std::env::args_os().skip(1));
        // The new copy starts with the computer's own environment. An AppImage sets up its own as it starts, and
        // handing it this copy's made each restart nest another AppImage's folders in front of the last.
        for (name, value) in crate::common::host_env() {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        // AppImageLauncher 3.0.0-beta-3 starts AppImages through an interpreter that hands
        // AppImageLauncher an argument list with no end marker, so a start fails whenever the memory
        // after that list is not empty. This variable makes the interpreter start the AppImage directly.
        #[cfg(target_os = "linux")]
        if std::env::var_os("APPIMAGE").is_some() {
            command.env("APPIMAGELAUNCHER_DISABLE", "1");
        }
        match start_and_confirm(command, RESTART_CHECK).await {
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

/// Starts a process and waits to see that it is still running after `wait`.
async fn start_and_confirm(
    mut command: std::process::Command,
    wait: Duration,
) -> Result<(), String> {
    let mut child = command.spawn().map_err(|err| err.to_string())?;
    let step = Duration::from_millis(100);
    let mut waited = Duration::ZERO;
    while waited < wait {
        sleep(step).await;
        waited += step;
        if let Some(status) = child.try_wait().map_err(|err| err.to_string())? {
            return Err(format!("the new copy stopped at once with {}", status));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_process_that_keeps_running_counts_as_started() {
        let mut command = std::process::Command::new("sleep");
        command.arg("5");
        assert!(
            start_and_confirm(command, Duration::from_millis(300))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn a_process_that_stops_at_once_is_an_error() {
        let mut command = std::process::Command::new("sh");
        command.args(["-c", "exit 3"]);
        let err = start_and_confirm(command, Duration::from_millis(300))
            .await
            .unwrap_err();
        assert!(err.contains('3'), "{}", err);
    }

    #[tokio::test]
    async fn a_process_that_cannot_start_is_an_error() {
        let command = std::process::Command::new("/nonexistent/taskproxy");
        assert!(
            start_and_confirm(command, Duration::from_millis(300))
                .await
                .is_err()
        );
    }
}
