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

/// What screens drawn without a wake of their own tell the services' host when something they read in the
/// background has come (`page_media::markdown_ui`'s pictures): the native host draws the window again on any event.
pub const REDRAW: &str = "native-redraw";

/// Sends messages to the window's thread, from any thread.
pub trait UiSender: Send + Sync {
    fn send(&self, message: UiMessage);
}

/// Runs a command's work on the app's runtime: in order with the others when it's a data patch (`patch_app_data`,
/// `patch_project_data`, `ordered`), so two quick changes to one value land in the order made
/// (`taskproxy::app::spawn_ordered`), else on its own.
pub fn spawn_command<F>(turns: std::sync::Arc<taskproxy::app::OrderedTurns>, ordered: bool, work: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    if ordered {
        taskproxy::app::spawn_ordered(turns, work);
    } else {
        drop(taskproxy::app::spawn(work));
    }
}

/// Draws frames until nothing a test started is still going and the last frame started nothing more: what each
/// action asked of the services has landed and been drawn, on any computer, however slow (2026-12-09: checks a fixed
/// number of frames after an action passed here and failed on CI). For tests on a runtime of more than one thread,
/// or none (`#[test]`); a single-threaded one runs its work only while the test awaits, so it uses `settled`. The limit
/// only ends a test whose work never ends, which is a bug: work meant to go on for good isn't started from a test.
#[cfg(test)]
pub fn settle<S>(harness: &mut fabric_ui::Harness<'_, S>) {
    let work = taskproxy::app::settle::here();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let quiet = work.going() == 0;
        harness.step();
        if quiet && work.going() == 0 {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "{} pieces of background work never ended", work.going());
        std::thread::yield_now();
    }
}

/// `settle`, letting the test's own runtime run its work between frames.
#[cfg(test)]
pub async fn settled<S>(harness: &mut fabric_ui::Harness<'_, S>) {
    let work = taskproxy::app::settle::here();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let quiet = work.going() == 0;
        harness.step();
        if quiet && work.going() == 0 {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "{} pieces of background work never ended", work.going());
        tokio::task::yield_now().await;
    }
}

#[cfg(test)]
mod settle_tests {
    /// Settling draws until an answer asked for by a frame has landed and been drawn, however long it takes.
    #[test]
    fn settling_draws_until_what_a_frame_asked_for_is_drawn() {
        let answer = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
        let (release, held) = std::sync::mpsc::channel::<()>();
        let held = std::sync::Mutex::new(Some(held));
        let shown = answer.clone();
        let mut asked = false;
        let mut h = fabric_ui::Harness::new(move |ui| {
            if !asked {
                asked = true;
                let (answer, held) = (shown.clone(), held.lock().unwrap().take().unwrap());
                drop(taskproxy::app::spawn_blocking(move || {
                    let _ = held.recv();
                    *answer.lock().unwrap() = Some(String::from("Answered"));
                }));
            }
            let text = shown.lock().unwrap().clone().unwrap_or_else(|| String::from("Waiting"));
            ui.label(&text);
        });
        h.step();
        drop(release);
        super::settle(&mut h);
        assert!(h.query(fabric_ui::Role::Label, "Answered").is_some(), "{}", h.tree().dump());
    }
}
