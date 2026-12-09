//! The screen saver: black screens over every monitor, with a little that moves (`saver_art.rs`), made for OLED and
//! HDR screens so nothing burns in. It's shown by the window (`gtk_window.rs`, `winit_window.rs`) when asked through
//! `UiMessage::ScreenSaver`, and closes on any key, click or real pointer move. It never locks the computer.
//!
//! Settings' Screen Saver card keeps its choices in app data (`app-screen-saver`, `Config`). It starts by itself
//! when this computer has been idle long enough (the system's idle time, `idle.rs`, or Task Proxy's own window's
//! input where the system can't say), or when another computer or browser has screens open here and nobody has used
//! this computer for `REMOTE_IDLE`. Remote screens' input is never this computer's: it doesn't wake the saver.
//!
//! The decisions are plain functions (`step`, `Wake`), and the watcher (`watch`) runs them on a thread of its own,
//! so nothing slow (D-Bus, X11) is on the window's thread.

use crate::ui::{UiMessage, UiSender};
use serde_json::{Value, json};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;

/// The app data key the screen saver's choices are kept under.
pub const KEY: &str = "app-screen-saver";

/// The idle minutes offered, and the one chosen until another is.
pub const MINUTES: [u32; 11] = [1, 2, 3, 5, 10, 15, 20, 30, 45, 60, 120];
pub const DEFAULT_MINUTES: u32 = 10;

/// How long nobody has used this computer before it shows while a remote screen is open here.
pub const REMOTE_IDLE: Duration = Duration::from_secs(30);

/// Once shown, the system's idle time is trusted to say someone came back only after this long (the click or key
/// that started it, and the system's own rounding).
const GRACE: Duration = Duration::from_secs(2);
/// How much shorter than the saver has shown the system's idle time must be to mean someone used the computer.
const SLACK: Duration = Duration::from_secs(2);
/// A pointer moved at least this far (in points) from where it first was is someone back.
pub const MOVE_TO_WAKE: f32 = 8.0;
/// A key or button pressed this soon after showing is the one that started it (Start Now, held or repeating).
const PRESS_GRACE: Duration = Duration::from_millis(500);

/// The screen savers to choose from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saver {
    Shimmer,
    Stars,
    Clock,
    Black,
}

impl Saver {
    pub const ALL: [Saver; 4] = [Saver::Shimmer, Saver::Stars, Saver::Clock, Saver::Black];

    pub fn id(self) -> &'static str {
        match self {
            Saver::Shimmer => "shimmer",
            Saver::Stars => "stars",
            Saver::Clock => "clock",
            Saver::Black => "black",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Saver::Shimmer => "Rainbow Shimmer",
            Saver::Stars => "Drifting Stars",
            Saver::Clock => "Drifting Clock",
            Saver::Black => "Pure Black",
        }
    }

    /// What it shows, for Settings.
    pub fn about(self) -> &'static str {
        match self {
            Saver::Shimmer => "Black, with a soft rainbow band gliding across now and then.",
            Saver::Stars => "Black, with a few dim stars drifting, fading in and out.",
            Saver::Clock => "Black, with the time in dim grey, drifting slowly so it never stays in one place.",
            Saver::Black => "Only black: an OLED screen's pixels are all off.",
        }
    }

    /// The saver with `id`; Rainbow Shimmer for one unknown.
    pub fn from_id(id: &str) -> Saver {
        Saver::ALL.into_iter().find(|s| s.id() == id).unwrap_or(Saver::Shimmer)
    }
}

/// The screen saver's choices, as kept in `app-screen-saver`: `{ saver, idle, minutes, remote }`.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub saver: Saver,
    /// It starts once this computer has been idle `minutes`.
    pub idle: bool,
    pub minutes: u32,
    /// It starts while another computer or browser has screens open here and nobody uses this computer.
    pub remote: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config { saver: Saver::Shimmer, idle: false, minutes: DEFAULT_MINUTES, remote: false }
    }
}

impl Config {
    /// The choices kept, anything missing or not understood as it starts (off).
    pub fn read(saved: &Value) -> Config {
        let base = Config::default();
        Config {
            saver: saved["saver"].as_str().map_or(base.saver, Saver::from_id),
            idle: saved["idle"].as_bool().unwrap_or(base.idle),
            minutes: saved["minutes"].as_u64().filter(|m| *m >= 1).map_or(base.minutes, |m| m.min(24 * 60) as u32),
            remote: saved["remote"].as_bool().unwrap_or(base.remote),
        }
    }

    pub fn to_value(&self) -> Value {
        json!({ "saver": self.saver.id(), "idle": self.idle, "minutes": self.minutes, "remote": self.remote })
    }

    /// How long this computer must be idle before it starts by itself, if it does: the idle timer's, or while a
    /// remote screen is open here `REMOTE_IDLE`, the sooner of those turned on.
    pub fn idle_needed(&self, remote_open: bool) -> Option<Duration> {
        let timer = self.idle.then(|| Duration::from_secs(u64::from(self.minutes) * 60));
        let remote = (self.remote && remote_open).then_some(REMOTE_IDLE);
        match (timer, remote) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

/// How long this computer has gone unused, as far as Task Proxy can tell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Idle {
    /// The system's idle time, where it says (`idle.rs`).
    pub system: Option<Duration>,
    /// Since Task Proxy's own window last had input, and whether it has focus (so input goes to it), for where the
    /// system can't say.
    pub window: Duration,
    pub focused: bool,
}

impl Idle {
    /// Whether nobody has used the computer for `needed`. Without the system's idle time, Task Proxy's window is
    /// trusted only while it has focus: someone working in another program gives it no input. A remote screen's
    /// wait (`remote`) takes the window's word either way, since someone away at another computer leaves it
    /// wherever it was.
    fn at_least(&self, needed: Duration, remote: bool) -> bool {
        match self.system {
            Some(idle) => idle >= needed,
            None => (self.focused || remote) && self.window >= needed,
        }
    }
}

/// What the watcher does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Start,
    Stop,
    Nothing,
}

/// What to do now: start the saver (idle long enough, and not right after it was closed), stop it (the system says
/// someone has used the computer since it showed), or nothing. `shown_for` is how long it has shown, while it does;
/// `closed_ago` how long since someone closed it, so a system whose idle time never resets can't show it again at
/// once.
pub fn step(config: &Config, idle: &Idle, remote_open: bool, shown_for: Option<Duration>, closed_ago: Option<Duration>) -> Step {
    if let Some(shown_for) = shown_for {
        return if came_back(idle.system, shown_for) { Step::Stop } else { Step::Nothing };
    }
    let Some(needed) = config.idle_needed(remote_open) else { return Step::Nothing };
    let by_remote = config.remote && remote_open && needed == REMOTE_IDLE;
    if idle.at_least(needed, by_remote) && closed_ago.is_none_or(|ago| ago >= needed) {
        Step::Start
    } else {
        Step::Nothing
    }
}

/// Whether someone has used the computer since the saver showed `shown_for` ago, by the system's idle time: shorter
/// than it has shown, by more than the system's rounding. Never in its first moments, nor where the system can't say.
pub fn came_back(system_idle: Option<Duration>, shown_for: Duration) -> bool {
    shown_for >= GRACE && system_idle.is_some_and(|idle| idle + SLACK < shown_for)
}

/// What the saver's windows saw, deciding whether someone is back: a key or button pressed (after the first
/// moments), or the pointer moved further than a nudge from where it first was.
#[derive(Debug, Default)]
pub struct Wake {
    first: Option<(f32, f32)>,
}

/// Input in a saver's window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seen {
    /// A key, a button, the wheel or a touch.
    Press,
    /// The pointer, at this place on the screen (the same across monitors).
    Pointer(f32, f32),
}

impl Wake {
    /// Whether `seen`, `shown_for` after the saver showed, means someone is back.
    pub fn seen(&mut self, seen: Seen, shown_for: Duration) -> bool {
        match seen {
            Seen::Press => shown_for >= PRESS_GRACE,
            Seen::Pointer(x, y) => match self.first {
                None => {
                    self.first = Some((x, y));
                    false
                }
                Some((fx, fy)) => ((x - fx).powi(2) + (y - fy).powi(2)).sqrt() >= MOVE_TO_WAKE,
            },
        }
    }
}

/// What the window and the watcher share, process-wide.
struct Control {
    /// The window's messages, once it's open.
    window: Option<Arc<dyn UiSender>>,
    /// Since when it shows, while it does.
    shown_at: Option<Instant>,
    /// When someone last closed it.
    closed_at: Option<Instant>,
    /// Task Proxy's own window: its last input, and whether it has focus.
    input_at: Instant,
    focused: bool,
}

static CONTROL: LazyLock<Mutex<Control>> = LazyLock::new(|| {
    Mutex::new(Control { window: None, shown_at: None, closed_at: None, input_at: Instant::now(), focused: true })
});

#[cfg(test)]
thread_local! {
    /// A test's stand-in for the window, on its own thread.
    static TEST_WINDOW: std::cell::RefCell<Option<Arc<dyn UiSender>>> = const { std::cell::RefCell::new(None) };
}

/// The window takes the screen saver's messages from now on.
pub fn attach(window: Arc<dyn UiSender>) {
    if let Ok(mut c) = CONTROL.lock() {
        c.window = Some(window);
    }
}

/// A test's window, for this thread only.
#[cfg(test)]
pub fn attach_here(window: Arc<dyn UiSender>) {
    TEST_WINDOW.with(|w| *w.borrow_mut() = Some(window));
}

fn window() -> Option<Arc<dyn UiSender>> {
    #[cfg(test)]
    if let Some(w) = TEST_WINDOW.with(|w| w.borrow().clone()) {
        return Some(w);
    }
    CONTROL.lock().ok().and_then(|c| c.window.clone())
}

/// Shows the screen saver on this computer's screens now (Settings' Start Now, here or from a remote screen).
/// False when there's no window to show it (a recording, a test).
pub fn start_now() -> bool {
    match window() {
        Some(window) => {
            window.send(UiMessage::ScreenSaver(true));
            true
        }
        None => false,
    }
}

/// The window shows the saver (`true`) or closed it (`false`, someone came back).
pub fn shown(on: bool) {
    if let Ok(mut c) = CONTROL.lock() {
        let now = Instant::now();
        if on {
            c.shown_at.get_or_insert(now);
        } else if c.shown_at.take().is_some() {
            c.closed_at = Some(now);
            c.input_at = now;
        }
    }
}

/// The system's idle time as the watcher last read it, in milliseconds (`u64::MAX`: unknown).
static SYSTEM_IDLE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);

/// How long this computer has gone without input, as the system last said (None where it can't say, or before the
/// watcher has looked): for the ticket timer's time away.
pub fn system_idle() -> Option<Duration> {
    let ms = SYSTEM_IDLE_MS.load(std::sync::atomic::Ordering::Relaxed);
    (ms != u64::MAX).then(|| Duration::from_millis(ms))
}

/// Task Proxy's own window had input (a key, a click, the pointer moved): this computer is in use.
pub fn local_input() {
    if let Ok(mut c) = CONTROL.lock() {
        c.input_at = Instant::now();
    }
}

/// Task Proxy's own window took or lost focus.
pub fn focus_changed(focused: bool) {
    if let Ok(mut c) = CONTROL.lock() {
        c.focused = focused;
        c.input_at = Instant::now();
    }
}

/// The saver's settings as kept.
pub fn config(app: &AppCtx) -> Config {
    Config::read(&taskproxy::shell_view::app_value(app, KEY))
}

/// Watches for when to show and hide the screen saver, on a thread of its own, for as long as the app runs.
pub fn watch(app: AppCtx) {
    let _ = std::thread::Builder::new().name(String::from("screen saver")).spawn(move || {
        let source = crate::idle::system();
        loop {
            let (shown_at, closed_at, input_at, focused, window) = match CONTROL.lock() {
                Ok(c) => (c.shown_at, c.closed_at, c.input_at, c.focused, c.window.clone()),
                Err(_) => return,
            };
            let now = Instant::now();
            let idle = Idle { system: source.idle(), window: now.saturating_duration_since(input_at), focused };
            SYSTEM_IDLE_MS.store(idle.system.map_or(u64::MAX, |d| d.as_millis().min(u128::from(u64::MAX - 1)) as u64), std::sync::atomic::Ordering::Relaxed);
            let shown_for = shown_at.map(|at| now.saturating_duration_since(at));
            let closed_ago = closed_at.map(|at| now.saturating_duration_since(at));
            let config = config(&app);
            match (step(&config, &idle, crate::remote_screens::open_count() > 0, shown_for, closed_ago), window) {
                (Step::Start, Some(window)) => window.send(UiMessage::ScreenSaver(true)),
                (Step::Stop, Some(window)) => window.send(UiMessage::ScreenSaver(false)),
                _ => {}
            }
            // (Often while it shows, so it goes as soon as someone's back)
            std::thread::sleep(if shown_for.is_some() { Duration::from_millis(400) } else { Duration::from_secs(2) });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    fn system(s: u64) -> Idle {
        Idle { system: Some(secs(s)), window: Duration::ZERO, focused: false }
    }

    #[test]
    fn choices_read_as_kept_and_start_off() {
        let off = Config::read(&Value::Null);
        assert_eq!(off, Config::default());
        assert!(!off.idle && !off.remote, "off until turned on");
        let kept = Config { saver: Saver::Stars, idle: true, minutes: 5, remote: true };
        assert_eq!(Config::read(&kept.to_value()), kept);
        let odd = Config::read(&json!({ "saver": "fireworks", "minutes": 0, "idle": "yes" }));
        assert_eq!((odd.saver, odd.minutes, odd.idle), (Saver::Shimmer, DEFAULT_MINUTES, false));
        for saver in Saver::ALL {
            assert_eq!(Saver::from_id(saver.id()), saver);
        }
    }

    #[test]
    fn it_starts_once_the_computer_is_idle_for_the_minutes_chosen() {
        let config = Config { idle: true, minutes: 5, ..Config::default() };
        assert_eq!(step(&config, &system(299), false, None, None), Step::Nothing);
        assert_eq!(step(&config, &system(300), false, None, None), Step::Start);
        // Off, never by itself
        assert_eq!(step(&Config::default(), &system(100_000), true, None, None), Step::Nothing);
    }

    #[test]
    fn a_remote_screen_starts_it_once_nobody_uses_this_computer_for_a_while() {
        let config = Config { remote: true, ..Config::default() };
        assert_eq!(step(&config, &system(29), true, None, None), Step::Nothing);
        assert_eq!(step(&config, &system(30), true, None, None), Step::Start);
        assert_eq!(step(&config, &system(3_000), false, None, None), Step::Nothing, "only while a screen is open here");
        // With the idle timer on too, the sooner wins
        let both = Config { idle: true, minutes: 1, remote: true, ..Config::default() };
        assert_eq!(both.idle_needed(true), Some(REMOTE_IDLE));
        assert_eq!(both.idle_needed(false), Some(secs(60)));
    }

    #[test]
    fn without_the_systems_idle_time_the_window_counts_only_while_it_has_focus() {
        let config = Config { idle: true, minutes: 1, ..Config::default() };
        let away = Idle { system: None, window: secs(61), focused: false };
        assert_eq!(step(&config, &away, false, None, None), Step::Nothing, "someone may be working in another program");
        assert_eq!(step(&config, &Idle { focused: true, ..away }, false, None, None), Step::Start);
        // A remote screen's wait takes the window's word
        let remote = Config { remote: true, ..Config::default() };
        assert_eq!(step(&remote, &Idle { system: None, window: secs(31), focused: false }, true, None, None), Step::Start);
    }

    #[test]
    fn closed_by_someone_it_waits_the_whole_time_again_even_if_the_system_never_resets() {
        let config = Config { idle: true, minutes: 1, ..Config::default() };
        assert_eq!(step(&config, &system(500), false, None, Some(secs(10))), Step::Nothing);
        assert_eq!(step(&config, &system(500), false, None, Some(secs(60))), Step::Start);
    }

    #[test]
    fn it_stops_once_the_system_says_someone_used_the_computer_since_it_showed() {
        let config = Config::default();
        // Started by Start Now: the system's idle time grows with it
        assert_eq!(step(&config, &system(10), false, Some(secs(10)), None), Step::Nothing);
        assert_eq!(step(&config, &system(3), false, Some(secs(10)), None), Step::Stop);
        // Started by the timer: idle far longer than it has shown
        assert_eq!(step(&config, &system(700), false, Some(secs(100)), None), Step::Nothing);
        // Never in its first moments, nor where the system can't say
        assert!(!came_back(Some(Duration::ZERO), Duration::from_millis(1500)));
        assert!(!came_back(None, secs(1000)));
        // Remote screens' input isn't this computer's: the system's idle time keeps growing, so it stays
        assert_eq!(step(&Config { remote: true, ..config }, &system(400), true, Some(secs(370)), None), Step::Nothing);
    }

    #[test]
    fn a_key_click_or_real_move_wakes_it_but_not_a_nudge_or_the_click_that_started_it() {
        let mut wake = Wake::default();
        let at = |ms| Duration::from_millis(ms);
        assert!(!wake.seen(Seen::Pointer(100.0, 100.0), at(10)), "where the pointer is when it shows");
        assert!(!wake.seen(Seen::Pointer(103.0, 104.0), at(2000)), "a nudge");
        assert!(wake.seen(Seen::Pointer(100.0, 109.0), at(2000)));
        assert!(!Wake::default().seen(Seen::Press, at(100)), "Start Now's own press");
        assert!(Wake::default().seen(Seen::Press, at(800)));
    }

    #[test]
    fn start_now_asks_the_window_to_show_it() {
        struct Heard(Mutex<Vec<UiMessage>>);
        impl UiSender for Heard {
            fn send(&self, message: UiMessage) {
                self.0.lock().unwrap().push(message);
            }
        }
        let heard = Arc::new(Heard(Mutex::new(Vec::new())));
        attach_here(heard.clone());
        assert!(start_now());
        assert_eq!(*heard.0.lock().unwrap(), vec![UiMessage::ScreenSaver(true)]);
    }
}
