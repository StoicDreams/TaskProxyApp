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
/// (as a session ending does). Without this, the app would end unsaved.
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

/// Whether a frame's input (a key, text, a button, the wheel) may have changed what the app shows. What's drawn before
/// the widget that took it only shows the change in the frame after, so that one is drawn at once: else the change
/// waits for whatever draws next, as the pointer moving (2026-12-29: remote screens left clicks unshown).
pub fn had_input(input: &fabric_ui::UiInput) -> bool {
    let changed = |b: &fabric_ui::ButtonState| b.pressed || b.released;
    !input.events.is_empty() || changed(&input.primary) || changed(&input.secondary) || input.wheel != fabric_ui::Vec2::ZERO || input.other_presses > 0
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
        let (quiet, started) = (work.going() == 0, work.started());
        harness.step();
        // (Work the frame started may have ended within it, its answer not drawn yet: that takes another frame)
        if quiet && work.started() == started {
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
        let (quiet, started) = (work.going() == 0, work.started());
        harness.step();
        // (Work the frame started may have ended within it, its answer not drawn yet: that takes another frame)
        if quiet && work.started() == started {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "{} pieces of background work never ended", work.going());
        tokio::task::yield_now().await;
    }
}

/// A markdown page in `folder` once one is written whole, for tests waiting for one: a page is written under a
/// temporary name beside it, then renamed (2026-12-21: a test on CI took the temporary file, gone when it was read).
#[cfg(test)]
pub fn page_written(folder: &std::path::Path) -> Option<std::path::PathBuf> {
    std::fs::read_dir(folder).ok()?.filter_map(|e| Some(e.ok()?.path())).find(|p| p.extension().is_some_and(|e| e == "md"))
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

    /// A UI whose next frame asks for an answer that lands before that frame ends, after it drew "Waiting".
    fn answered_within_a_frame() -> fabric_ui::Harness<'static> {
        let answer = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
        let mut frame = 0;
        // (Making the harness draws the first frame)
        fabric_ui::Harness::new(move |ui| {
            frame += 1;
            let text = answer.lock().unwrap().clone().unwrap_or_else(|| String::from("Waiting"));
            ui.label(&text);
            if frame == 2 {
                let answer = answer.clone();
                drop(taskproxy::app::spawn_blocking(move || *answer.lock().unwrap() = Some(String::from("Answered"))));
                let work = taskproxy::app::settle::here();
                while work.going() > 0 {
                    std::thread::yield_now();
                }
            }
        })
    }

    /// An answer that lands within the frame that asked for it is drawn too (2026-12-21: settling stopped at that
    /// frame, nothing going before or after it, and the Tests page still showed "Finding the tests" on CI).
    #[test]
    fn settling_draws_an_answer_that_landed_within_the_frame_that_asked() {
        let mut h = answered_within_a_frame();
        super::settle(&mut h);
        assert!(h.query(fabric_ui::Role::Label, "Answered").is_some(), "{}", h.tree().dump());
    }

    /// The same, on the test's own runtime.
    #[tokio::test(flavor = "multi_thread")]
    async fn settled_draws_an_answer_that_landed_within_the_frame_that_asked() {
        let mut h = answered_within_a_frame();
        super::settled(&mut h).await;
        assert!(h.query(fabric_ui::Role::Label, "Answered").is_some(), "{}", h.tree().dump());
    }

    /// A page still being written, under its temporary name, isn't one written yet.
    #[test]
    fn a_page_being_written_is_not_one_written() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(super::page_written(&dir.path().join("none")), None);
        std::fs::write(dir.path().join(".a.md.0123.tmp"), "half").unwrap();
        assert_eq!(super::page_written(dir.path()), None);
        std::fs::write(dir.path().join("a.md"), "whole").unwrap();
        assert_eq!(super::page_written(dir.path()), Some(dir.path().join("a.md")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame that may have changed something is followed by another; the pointer moving alone, or a button held,
    /// isn't (areas would draw without end).
    #[test]
    fn only_input_that_may_change_something_draws_again() {
        use fabric_ui::{ButtonState, InputEvent, Key, UiInput, vec2};
        let held = ButtonState { down: true, ..ButtonState::default() };
        assert!(!had_input(&UiInput::default()));
        assert!(!had_input(&UiInput { pointer: Some(vec2(4.0, 4.0)), primary: held, ..UiInput::default() }));
        assert!(had_input(&UiInput { primary: ButtonState { released: true, ..ButtonState::default() }, ..UiInput::default() }));
        assert!(had_input(&UiInput { secondary: ButtonState { pressed: true, ..held }, ..UiInput::default() }));
        assert!(had_input(&UiInput { events: vec![InputEvent::Key(Key::Enter)], ..UiInput::default() }));
        assert!(had_input(&UiInput { wheel: vec2(0.0, 3.0), ..UiInput::default() }));
    }
}
