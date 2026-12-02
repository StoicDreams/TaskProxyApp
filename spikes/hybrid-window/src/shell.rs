//! What both window backends share: the native UI drawn with FabricUI, the messages to and from the page, and the
//! automatic checks run by `--check`.

use crate::probe::Probe;
use fabric_ui::{Color, Direction, Id, InputEvent, Key, Rect, Ui, Vec2, vec2};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// The native nav's width and the header's height, in points. The page fills the rest of the window.
pub const NAV_W: f32 = 230.0;
pub const HEADER_H: f32 = 48.0;
/// The menu opened from the nav, drawn over the nav's edge and into the page.
pub const MENU_POS: Vec2 = vec2(NAV_W - 50.0, HEADER_H + 70.0);
pub const MENU_SIZE: Vec2 = vec2(220.0, 150.0);

pub fn page_rect(window: Vec2) -> Rect {
    Rect::from_min_max(vec2(NAV_W, HEADER_H), window.max(vec2(NAV_W + 1.0, HEADER_H + 1.0)))
}

/// What the window backend does for the shell.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Run this script in the page.
    Eval(String),
    /// Give the page keyboard focus, then focus its first or last control.
    FocusPage { last: bool },
    /// Take keyboard focus back from the page to the native UI.
    FocusNative,
    /// Resize the window to this inner size in points (`--check`).
    Resize(Vec2),
    /// Show or hide the menu over the page.
    Menu(bool),
    /// End, with this exit code (`--check`).
    Exit(i32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    pub w: f32,
    pub h: f32,
    pub dpr: f32,
}

pub struct Shell {
    pub backend: &'static str,
    pub saves: u32,
    pub last_save: String,
    pub field: String,
    /// What the page last said its size is, in CSS pixels.
    pub page_size: Option<PageSize>,
    /// The page area the native UI leaves, in points.
    pub page_expected: Vec2,
    pub ppp: f32,
    pub page_ready: bool,
    pub page_has_focus: bool,
    pub menu_open: bool,
    /// Frames drawn in the menu since it opened (the backend counts them).
    pub menu_frames: u32,
    pub log: VecDeque<String>,
    pub commands: Vec<Command>,
    field_id: Option<Id>,
    focus_field: bool,
    pub check: Option<Check>,
    /// The widgets the last frame drew, for the headless tests.
    pub probe: Probe,
}

impl Shell {
    pub fn new(backend: &'static str, check: bool) -> Shell {
        Shell {
            backend,
            saves: 0,
            last_save: String::new(),
            field: String::new(),
            page_size: None,
            page_expected: Vec2::ZERO,
            ppp: 1.0,
            page_ready: false,
            page_has_focus: false,
            menu_open: false,
            menu_frames: 0,
            log: VecDeque::new(),
            commands: Vec::new(),
            field_id: None,
            focus_field: false,
            check: check.then(Check::new),
            probe: Probe::default(),
        }
    }

    pub fn note(&mut self, text: impl Into<String>) {
        let text = text.into();
        println!("[{}] {text}", self.backend);
        self.log.push_front(text);
        self.log.truncate(9);
    }

    pub fn save(&mut self, from: &str) {
        self.saves += 1;
        self.last_save = from.to_string();
        self.note(format!("Ctrl+S from the {from}"));
    }

    /// The native side has keyboard focus again (the page let it go, or the user clicked the native UI).
    pub fn native_focused(&mut self) {
        if self.page_has_focus {
            self.page_has_focus = false;
            self.note("focus is on the native UI");
        }
    }

    /// A message the page posted through IPC.
    pub fn page_message(&mut self, body: &str) {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(body) else { return };
        match message["t"].as_str().unwrap_or_default() {
            "ready" => {
                self.page_ready = true;
                self.note("page loaded");
            }
            "size" => {
                let size = PageSize {
                    w: message["w"].as_f64().unwrap_or(0.0) as f32,
                    h: message["h"].as_f64().unwrap_or(0.0) as f32,
                    dpr: message["dpr"].as_f64().unwrap_or(0.0) as f32,
                };
                self.page_size = Some(size);
            }
            "save" => self.save("page"),
            "focus" => {
                if !self.page_has_focus {
                    self.page_has_focus = true;
                    self.note("focus is in the page");
                }
            }
            "tab-out" => {
                let back = message["dir"].as_str() == Some("prev");
                self.note(format!("{} from the page's {} control", if back { "Shift+Tab" } else { "Tab" }, if back { "first" } else { "last" }));
                self.page_has_focus = false;
                self.focus_field = true;
                self.commands.push(Command::FocusNative);
            }
            "typed" => {
                let value = message["v"].as_str().unwrap_or_default().to_string();
                self.note(format!("typed in the page: {value}"));
            }
            "nav" => self.note(format!("the page's link asks for the native {} screen", message["to"].as_str().unwrap_or("?"))),
            _ => {}
        }
    }

    /// Whether the page's reported size matches the area left for it, to a pixel.
    pub fn page_matches(&self) -> bool {
        match self.page_size {
            Some(size) => (size.w - self.page_expected.x).abs() <= 1.0 && (size.h - self.page_expected.y).abs() <= 1.0,
            None => false,
        }
    }

    /// The native UI, filling the window. The page area is left for the webview.
    pub fn ui(&mut self, ui: &mut Ui, window: Vec2) {
        self.probe.clear();
        self.page_expected = page_rect(window).size();
        let theme = ui.theme().clone();
        ui.paint_rect(Rect::from_min_size(Vec2::ZERO, window), theme.panel_bg, 0.0);
        // The page area, in a color that shows if the webview doesn't cover it.
        ui.paint_rect(page_rect(window), Color::rgb(0.85, 0.2, 0.6), 0.0);
        {
            let header = Rect::from_min_size(Vec2::ZERO, vec2(window.x, HEADER_H));
            let mut ui = ui.child_ui(header.expand(-10.0), Direction::Horizontal { wrap: false });
            self.probe.heading(&mut ui, "Task Proxy hybrid window");
            self.probe.label(&mut ui, &format!("{} backend", self.backend));
        }
        let nav = Rect::from_min_max(vec2(0.0, HEADER_H), vec2(NAV_W, window.y));
        let mut ui = ui.child_ui(nav.expand(-10.0), Direction::Vertical);
        if self.probe.button(&mut ui, "Show page A").clicked() {
            self.commands.push(Command::Eval("hybrid.show('a')".into()));
        }
        if self.probe.button(&mut ui, "Show page B").clicked() {
            self.commands.push(Command::Eval("hybrid.show('b')".into()));
        }
        let menu_label = if self.menu_open { "Close the menu" } else { "Open a menu over the page" };
        if self.probe.button(&mut ui, menu_label).clicked() {
            self.set_menu(!self.menu_open);
        }
        self.probe.label(&mut ui, "Native field (Tab goes to the page):");
        let tabbed = ui.ctx().input().events.contains(&InputEvent::Key(Key::Tab));
        let shift = ui.ctx().input().modifiers.shift;
        let field = self.probe.text_edit(&mut ui, &mut self.field, "Type here, IME too");
        self.field_id = Some(field.id);
        if self.focus_field {
            self.focus_field = false;
            ui.ctx().request_focus(field.id);
        }
        if field.lost_focus {
            self.note(format!("native field holds: {}", self.field));
        }
        if field.lost_focus && tabbed {
            self.note(format!("{} from the native field", if shift { "Shift+Tab" } else { "Tab" }));
            self.commands.push(Command::FocusPage { last: shift });
            self.page_has_focus = true;
        }
        ui.separator();
        self.probe.label(&mut ui, &format!("Saves: {}{}", self.saves, if self.saves > 0 { format!(", last from the {}", self.last_save) } else { String::new() }));
        let page = match self.page_size {
            Some(size) => format!("Page says {} x {} at {}x", size.w, size.h, size.dpr),
            None => "Page hasn't said its size".to_string(),
        };
        self.probe.label(&mut ui, &page);
        self.probe.label(&mut ui, &format!("Left for it: {} x {} at {}x", self.page_expected.x, self.page_expected.y, self.ppp));
        let matched = if self.page_matches() { "Page and native agree" } else { "Page and native DON'T agree" };
        self.probe.label(&mut ui, matched);
        self.probe.label(&mut ui, if self.page_has_focus { "Keys go to the page" } else { "Keys go to the native UI" });
        ui.separator();
        if let Some(check) = &self.check {
            self.probe.label(&mut ui, &format!("Check: {}", check.status()));
        }
        let log: Vec<String> = self.log.iter().cloned().collect();
        for line in log {
            self.probe.weak(&mut ui, &line);
        }
    }

    /// The menu drawn over the page, filling its own surface.
    pub fn menu_ui(&mut self, ui: &mut Ui, size: Vec2) {
        let theme = ui.theme().clone();
        let area = Rect::from_min_size(Vec2::ZERO, size);
        ui.paint_rect(area, theme.panel_bg, 6.0);
        ui.paint_stroke(area.expand(-1.0), Color::rgb(0.3, 0.55, 0.95), 6.0, 2.0);
        let mut ui = ui.child_ui(area.expand(-10.0), Direction::Vertical);
        ui.label("A native menu over the page");
        for item in ["Copy", "Paste"] {
            if ui.button(item).clicked() {
                self.note(format!("menu: {item}"));
                self.set_menu(false);
            }
        }
        if ui.button("Close").clicked() {
            self.set_menu(false);
        }
    }

    pub fn set_menu(&mut self, open: bool) {
        if self.menu_open != open {
            self.menu_open = open;
            self.menu_frames = 0;
            self.commands.push(Command::Menu(open));
        }
    }

    /// Runs the next step of `--check`, if it's on.
    pub fn tick(&mut self) {
        self.tick_at(Instant::now());
    }

    /// The next step of `--check`, as at `now`.
    pub fn tick_at(&mut self, now: Instant) {
        let Some(mut check) = self.check.take() else { return };
        check.step(self, now);
        self.check = Some(check);
    }
}

/// The automatic checks of `--check`, one step at a time. What needs a person (real keys, IME, a second monitor,
/// how it looks) is on the spike's page in Task Proxy.
pub struct Check {
    step: usize,
    since: Instant,
    /// When the window was last asked for a size.
    asked: Instant,
    results: Vec<(String, bool)>,
    /// How long the menu is held open (SPIKE_HOLD_SECS, or a second), so a screenshot can show it.
    hold: Duration,
}

const STEPS: [&str; 6] = [
    "the page loads, and its size is the area left for it",
    "after a resize to 800 x 480, the page fills its area",
    "after a resize to 640 x 400, the page fills its area",
    "Ctrl+S in the page reaches the native side",
    "a native menu is drawn over the page",
    "the native nav switches the page",
];

impl Check {
    fn new() -> Check {
        let now = Instant::now();
        Check { step: 0, since: now, asked: now, results: Vec::new(), hold: hold() }
    }

    fn status(&self) -> String {
        match STEPS.get(self.step) {
            Some(step) => format!("{} of {}: {step}", self.step + 1, STEPS.len()),
            None => format!("done, {} of {} passed", self.results.iter().filter(|(_, ok)| *ok).count(), STEPS.len()),
        }
    }

    fn pass(&mut self, shell: &mut Shell, ok: bool, now: Instant) {
        let name = STEPS[self.step];
        shell.note(format!("{} {name}", if ok { "PASS" } else { "FAIL" }));
        self.results.push((name.to_string(), ok));
        self.step += 1;
        self.since = now;
        self.asked = now;
        match self.step {
            1 => shell.commands.push(Command::Resize(vec2(800.0, 480.0))),
            2 => shell.commands.push(Command::Resize(vec2(640.0, 400.0))),
            3 => shell.commands.push(Command::Eval("hybrid.pressSave()".into())),
            4 => shell.set_menu(true),
            5 => {
                shell.set_menu(false);
                shell.commands.push(Command::Eval("hybrid.show('b'); window.ipc.postMessage(JSON.stringify({ t: 'typed', v: document.getElementById('title').textContent }))".into()));
            }
            _ => {
                let passed = self.results.iter().filter(|(_, ok)| *ok).count();
                println!("\n{passed} of {} checks passed", self.results.len());
                for (name, ok) in &self.results {
                    println!("  {} {name}", if *ok { "PASS" } else { "FAIL" });
                }
                shell.commands.push(Command::Exit(if passed == self.results.len() { 0 } else { 1 }));
            }
        }
    }

    fn step(&mut self, shell: &mut Shell, now: Instant) {
        // Give a resize a moment to settle before reading the page's size, so a size from before can't pass it.
        let since = now.saturating_duration_since(self.since);
        let settled = since > Duration::from_millis(400);
        let timed_out = since > Duration::from_secs(15);
        let ok = match self.step {
            0 => shell.page_ready && shell.page_matches(),
            // The window took the size asked for, and the page fills what that leaves.
            1 | 2 => {
                let asked = if self.step == 1 { vec2(800.0, 480.0) } else { vec2(640.0, 400.0) };
                let left = page_rect(asked).size();
                let sized = (shell.page_expected.x - left.x).abs() <= 1.0 && (shell.page_expected.y - left.y).abs() <= 1.0;
                // A window manager can put back a size it remembers after the one asked for (KWin does on X11):
                // ask again, and say so.
                if settled && !sized && now.saturating_duration_since(self.asked) > Duration::from_secs(1) {
                    shell.note(format!("the window manager changed the size: asked again (it is {:?})", shell.page_expected));
                    shell.commands.push(Command::Resize(asked));
                    self.asked = now;
                }
                settled && sized && shell.page_matches()
            }
            3 => shell.saves > 0 && shell.last_save == "page",
            // Held a second (or SPIKE_HOLD_SECS), so a screenshot can show it.
            4 => shell.menu_frames > 0 && since > self.hold,
            5 => shell.log.iter().any(|line| line == "typed in the page: Page B"),
            _ => return,
        };
        if ok || timed_out {
            self.pass(shell, ok, now);
        }
    }
}

fn hold() -> Duration {
    Duration::from_secs(std::env::var("SPIKE_HOLD_SECS").ok().and_then(|secs| secs.parse().ok()).unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_fills_what_the_nav_and_header_leave() {
        let r = page_rect(vec2(900.0, 600.0));
        assert_eq!((r.min, r.max), (vec2(NAV_W, HEADER_H), vec2(900.0, 600.0)));
        // A window smaller than the nav still leaves the page a point
        assert!(page_rect(vec2(10.0, 10.0)).width() >= 1.0);
    }

    #[test]
    fn the_pages_messages_are_read_and_bad_ones_ignored() {
        let mut s = Shell::new("test", false);
        s.page_message(r#"{"t":"ready"}"#);
        s.page_message(r#"{"t":"size","w":670,"h":552,"dpr":1.5}"#);
        s.page_message(r#"{"t":"save"}"#);
        s.page_message(r#"{"t":"typed","v":"hi"}"#);
        s.page_message(r#"{"t":"nav","to":"settings"}"#);
        s.page_message("not json");
        s.page_message(r#"{"t":"unknown"}"#);
        assert!(s.page_ready);
        assert_eq!(s.page_size, Some(PageSize { w: 670.0, h: 552.0, dpr: 1.5 }));
        assert_eq!((s.saves, s.last_save.as_str()), (1, "page"));
        assert!(s.log.iter().any(|l| l == "typed in the page: hi"));
        assert!(s.log.iter().any(|l| l.contains("native settings screen")));
    }

    #[test]
    fn focus_moves_with_the_pages_messages() {
        let mut s = Shell::new("test", false);
        s.page_message(r#"{"t":"focus"}"#);
        assert!(s.page_has_focus);
        s.page_message(r#"{"t":"tab-out","dir":"next"}"#);
        assert!(!s.page_has_focus);
        assert_eq!(s.commands, vec![Command::FocusNative]);
        s.native_focused();
        assert!(!s.page_has_focus);
    }

    #[test]
    fn the_page_and_its_area_agree_to_a_pixel() {
        let mut s = Shell::new("test", false);
        s.page_expected = vec2(670.0, 552.0);
        assert!(!s.page_matches(), "no size yet");
        s.page_size = Some(PageSize { w: 670.5, h: 551.2, dpr: 1.0 });
        assert!(s.page_matches());
        s.page_size = Some(PageSize { w: 668.0, h: 552.0, dpr: 1.0 });
        assert!(!s.page_matches());
    }

    #[test]
    fn the_menu_opens_and_closes_once_each() {
        let mut s = Shell::new("test", false);
        s.set_menu(true);
        s.set_menu(true);
        s.set_menu(false);
        assert_eq!(s.commands, vec![Command::Menu(true), Command::Menu(false)]);
    }

    #[test]
    fn the_log_keeps_the_latest_nine() {
        let mut s = Shell::new("test", false);
        for i in 0..12 {
            s.note(format!("line {i}"));
        }
        assert_eq!(s.log.len(), 9);
        assert_eq!(s.log.front().map(String::as_str), Some("line 11"));
    }

    /// The checks, run as a window would answer them, with time passed in.
    #[test]
    fn the_checks_step_through_and_exit_with_how_they_went() {
        let mut s = Shell::new("test", true);
        s.check.as_mut().unwrap().hold = Duration::from_secs(1);
        let start = Instant::now();
        let at = |secs: f32| start + Duration::from_secs_f32(secs);
        let answer = |s: &mut Shell, size: Vec2| {
            s.page_expected = page_rect(size).size();
            s.page_size = Some(PageSize { w: s.page_expected.x, h: s.page_expected.y, dpr: 1.0 });
        };
        s.page_ready = true;
        answer(&mut s, vec2(1100.0, 720.0));
        s.tick_at(at(0.1));
        assert_eq!(s.commands.pop(), Some(Command::Resize(vec2(800.0, 480.0))));
        // Too soon after the resize: not read yet
        answer(&mut s, vec2(800.0, 480.0));
        s.tick_at(at(0.2));
        assert!(s.commands.is_empty());
        s.tick_at(at(0.6));
        assert_eq!(s.commands.pop(), Some(Command::Resize(vec2(640.0, 400.0))));
        // The window manager put the old size back: asked again
        s.tick_at(at(1.8));
        assert_eq!(s.commands.pop(), Some(Command::Resize(vec2(640.0, 400.0))));
        answer(&mut s, vec2(640.0, 400.0));
        s.tick_at(at(2.0));
        assert_eq!(s.commands.pop(), Some(Command::Eval("hybrid.pressSave()".into())));
        s.page_message(r#"{"t":"save"}"#);
        s.tick_at(at(2.1));
        assert_eq!(s.commands.pop(), Some(Command::Menu(true)));
        s.menu_frames = 1;
        s.tick_at(at(2.5));
        assert!(s.commands.is_empty(), "the menu is held a second");
        s.tick_at(at(3.2));
        assert!(s.commands.contains(&Command::Menu(false)));
        s.commands.clear();
        s.page_message(r#"{"t":"typed","v":"Page B"}"#);
        s.tick_at(at(3.3));
        assert_eq!(s.commands, vec![Command::Exit(0)]);
    }

    #[test]
    fn a_check_that_never_passes_fails_after_its_time_and_the_exit_says_so() {
        let mut s = Shell::new("test", true);
        let start = Instant::now();
        // The page never loads
        s.tick_at(start + Duration::from_secs(16));
        assert!(s.log.iter().any(|l| l.starts_with("FAIL the page loads")));
        for k in 1..=5 {
            s.tick_at(start + Duration::from_secs(16 * (k + 1)));
        }
        assert_eq!(s.commands.last(), Some(&Command::Exit(1)));
    }
}
