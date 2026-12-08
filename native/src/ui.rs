//! How work done off the window's thread reaches it: the services' events, commands' answers, and redraws.

/// What the window's thread is asked to do.
#[derive(Clone, Debug, PartialEq)]
pub enum UiMessage {
    /// Draw the native UI again, as what it shows may have changed.
    Redraw,
    /// Set the window's title.
    Title(String),
    /// Everything is saved and the window may close.
    Closed,
    /// Bring the window to the front: another copy of the app was started.
    Show,
    /// Close the window as its close button does, saving first: the app was asked to end (SIGTERM, Ctrl+C).
    CloseRequested,
    /// Show the screen saver over every monitor (`true`), or close it (`false`): someone came back.
    ScreenSaver(bool),
    /// The clipboard's text, read after the paste shortcut, for the winit window to paste.
    Paste(String),
}

/// Asks the window to close, saving first, when the app is asked to end: Ctrl+C, or SIGTERM where there is one
/// (as `RunNative.ps1` ends the app before starting it again). Without this, the app would end unsaved.
pub fn close_on_signals(ui: std::sync::Arc<dyn UiSender>) {
    taskproxy::app::spawn(async move {
        #[cfg(unix)]
        {
            let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) else {
                return;
            };
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        }
        #[cfg(not(unix))]
        {
            if tokio::signal::ctrl_c().await.is_err() {
                return;
            }
        }
        ui.send(UiMessage::CloseRequested);
    });
}

/// Sends messages to the window's thread, from any thread.
pub trait UiSender: Send + Sync {
    fn send(&self, message: UiMessage);
}

/// Runs a command's work on the app's runtime: in order with the others when it's a data patch (`patch_app_data`,
/// `patch_project_data`, `ordered`), so two quick changes to one value land in the order made
/// (`taskproxy::app::spawn_ordered`), else on its own.
pub fn spawn_command<F>(ordered: bool, work: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    if ordered {
        taskproxy::app::spawn_ordered(work);
    } else {
        drop(taskproxy::app::spawn(work));
    }
}
