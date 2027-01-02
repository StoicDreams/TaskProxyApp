//! `taskproxy-native --record <folder> [--videos <folder>] [--only <name>]`: records TaskProxy.com's media from the
//! native app (`screenshots.ps1` runs it on each publish): the short loops that stand in for screenshots (`LOOPS`),
//! into `--record`'s folder, and the narrated tutorial videos with captions (`VIDEOS`), into `--videos`'. `--only`
//! records the one of that name. Each is the demo project (`demo.rs`, made for real in a folder of its own, with a
//! data folder of its own, never the app's or the keychain) driven as a user would through Fabric UI's harness, with
//! a pointer drawn over it, every frame drawn offscreen and encoded by `ffmpeg`: 1440 by 900, scaled to 1280 wide,
//! 30 frames a second, H.264, and the last frame as a WebP poster. Files are written as `<folder>/<name>.mp4` and
//! `.webp`; a name with a folder in it (`jira/issue`) goes in that folder. Nothing a recording does reaches an
//! outside service or shows this computer's own data (`shell_view::testing`'s stand-ins).
//!
//! Frames run at the pace of real time (the services answer in their own time); time spent waiting for a screen to
//! settle before a recording starts isn't recorded. `RECORD_DEBUG=1` shows what was on screen when a step finds
//! nothing to act on.

use crate::shell::Shell;
use fabric_ui::offscreen::Layer;
use fabric_ui::widgets::Icon;
use fabric_ui::{AccessNode, Color, Context, Harness, ImageFormat, OffscreenRenderer, Rect, Role, UiInput, Vec2, vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;

const W: u32 = 1440;
const H: u32 = 900;
/// The harness's frames are a sixtieth of a second; every other one is recorded.
const FRAME: Duration = Duration::from_micros(16_667);
/// The pointer drawn over the frames.
const POINTER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 22 22"><path d="M2 1 L2 18 L6.5 14 L9.5 21 L12.5 19.8 L9.6 13 L16 13 Z" fill="#fff"/></svg>"##;

/// Whether `args` ask for recordings.
pub fn asked(args: &[String]) -> bool {
    args.iter().any(|a| a == "--record")
}

fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2).find(|pair| pair[0] == name).map(|pair| pair[1].as_str())
}

/// How a loop is encoded: 30 frames a second, scaled to 1280 wide, H.264 at quality 24.
pub fn loop_video() -> fabric_recorder::Video {
    fabric_recorder::Video { size: [W, H], pixels: fabric_recorder::Pixels::Rgba, fps: 30.0, encode: fabric_recorder::Encode::Web { width: 1280, crf: 24 } }
}

/// Where the pointer is `t` (0 to 1) of the way from `from` to `to`, eased in and out as a hand moves.
pub fn eased(from: Vec2, to: Vec2, t: f32) -> Vec2 {
    let t = t.clamp(0.0, 1.0);
    let e = t * t * (3.0 - 2.0 * t);
    from + (to - from) * e
}

/// The app driven and drawn for one loop.
pub struct Recorder<'a> {
    harness: Harness<'a, ()>,
    pub shell: Rc<RefCell<Shell>>,
    pub app: AppCtx,
    woke: Arc<AtomicBool>,
    image: OffscreenRenderer,
    pointer_ctx: Context,
    pointer_icon: Option<Icon>,
    pointer: Vec2,
    /// The widget the pointer was last moved to, which a click then has to reach (None: a point on the screen).
    aimed: Option<AccessNode>,
    pressed: bool,
    /// Frames since the last recorded one, and the encoder while recording.
    odd: bool,
    encoder: Option<fabric_recorder::Encoder>,
    last_frame: Vec<u8>,
    /// A narrated video's caption over the bottom of the screen, whether it's shown, and how far it has faded in.
    caption: String,
    caption_on: bool,
    caption_alpha: f32,
}

impl<'a> Recorder<'a> {
    pub fn new(app: &AppCtx) -> Result<Recorder<'a>, String> {
        let woke = Arc::new(AtomicBool::new(true));
        let shell = {
            let woke = woke.clone();
            Rc::new(RefCell::new(Shell::new(app.clone(), Arc::new(move || woke.store(true, Ordering::SeqCst)))))
        };
        let drawn = shell.clone();
        let size = vec2(W as f32, H as f32);
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        // (The system's fonts, as the app draws with: the harness leaves them out so tests draw the same everywhere,
        // which leaves code with no monospaced font and symbols such as ✓ with none to fall back to)
        harness.ctx().fonts.set_system_fonts(true);
        harness.set_size(size);
        let image = OffscreenRenderer::headless([W, H], ImageFormat::Rgba8).map_err(|err| format!("No GPU to draw with: {err:?}"))?;
        Ok(Recorder {
            app: app.clone(),
            harness,
            shell,
            woke,
            image,
            pointer_ctx: Context::new(),
            pointer_icon: Icon::from_svg(POINTER).ok(),
            pointer: vec2(W as f32 * 0.6, H as f32 * 0.7),
            aimed: None,
            pressed: false,
            odd: false,
            encoder: None,
            last_frame: Vec::new(),
            caption: String::new(),
            caption_on: false,
            caption_alpha: 0.0,
        })
    }

    /// One frame at real time's pace, recorded when recording: `input` given to the app.
    fn frame(&mut self, mut input: UiInput) -> Result<(), String> {
        let started = Instant::now();
        // (The button stays down between its press and its release)
        if self.pressed && !input.primary.pressed && !input.primary.released {
            input.primary.down = true;
        }
        self.harness.run(UiInput { pointer: Some(self.pointer), ..input });
        // (A caption fades in and out over a quarter of a second)
        let fade = FRAME.as_secs_f32() / 0.25;
        self.caption_alpha = if self.caption_on { (self.caption_alpha + fade).min(1.0) } else { (self.caption_alpha - fade).max(0.0) };
        self.odd = !self.odd;
        if self.encoder.is_some() && self.odd {
            self.draw()?;
            if let Some(encoder) = &mut self.encoder {
                encoder.write(&self.last_frame)?;
            }
        }
        if let Some(rest) = FRAME.checked_sub(started.elapsed()) {
            std::thread::sleep(rest);
        }
        Ok(())
    }

    /// Draws the last frame with the pointer over it into `last_frame`.
    fn draw(&mut self) -> Result<(), String> {
        let at = self.pointer;
        let (icon, pressed) = (self.pointer_icon.clone(), self.pressed);
        let (caption, alpha) = (self.caption.clone(), self.caption_alpha);
        let pointer = self.pointer_ctx.run(UiInput::default(), Rect::from_min_size(Vec2::ZERO, vec2(W as f32, H as f32)), |ui| {
            if alpha > 0.0 && !caption.is_empty() {
                caption_ui(ui, &caption, alpha);
            }
            if pressed {
                ui.paint_rect(Rect::from_min_size(at - vec2(20.0, 20.0), vec2(40.0, 40.0)), Color::rgba(0.3, 0.55, 1.0, 0.3), 20.0);
            }
            if let Some(icon) = &icon {
                // (An outline under the arrow)
                ui.paint_icon(icon, Rect::from_min_size(at - vec2(1.5, 1.5), vec2(25.0, 25.0)), Color::rgb(0.07, 0.07, 0.07));
                ui.paint_icon(icon, Rect::from_min_size(at, vec2(22.0, 22.0)), Color::WHITE);
            }
        });
        let (fonts, output) = self.harness.frame_to_draw();
        let rgba = self
            .image
            .render_layers(&mut [Layer::new(fonts, output), Layer::new(&mut self.pointer_ctx.fonts, &pointer)], 1.0, Color::BLACK)
            .map_err(|err| format!("A frame wasn't drawn: {err:?}"))?;
        self.last_frame.clear();
        self.last_frame.extend_from_slice(rgba);
        Ok(())
    }

    /// Shows `text` over the bottom of the screen (hidden when empty, fading out), then waits `hold` milliseconds,
    /// as a narrated video's steps are told.
    pub fn caption(&mut self, text: &str, hold: u64) -> Result<(), String> {
        self.caption_on = !text.is_empty();
        if self.caption_on {
            self.caption = text.to_string();
        }
        self.wait(hold)
    }

    /// Frames until nothing new arrives for a while (the screens' answers in), at most `most`; not recorded.
    pub fn settle(&mut self, most: Duration) -> Result<(), String> {
        let recording = self.encoder.take();
        let started = Instant::now();
        let mut quiet = Instant::now();
        while started.elapsed() < most {
            if self.woke.swap(false, Ordering::SeqCst) {
                quiet = Instant::now();
            }
            self.frame(UiInput::default())?;
            if quiet.elapsed() > Duration::from_millis(600) {
                break;
            }
        }
        self.encoder = recording;
        Ok(())
    }

    /// Frames for `ms` milliseconds, nothing done.
    pub fn wait(&mut self, ms: u64) -> Result<(), String> {
        for _ in 0..(ms as f64 / 16.667).round() as usize {
            self.frame(UiInput::default())?;
        }
        Ok(())
    }

    /// The widget with `role` and `label` once it shows (up to 10 seconds of frames).
    pub fn find(&mut self, role: Role, label: &str) -> Result<AccessNode, String> {
        for _ in 0..600 {
            if let Some(node) = self.harness.query(role, label) {
                return Ok(node);
            }
            self.frame(UiInput::default())?;
        }
        // (RECORD_DEBUG shows what did, to fix a loop's steps)
        let shown = if std::env::var_os("RECORD_DEBUG").is_some() { format!("\n{}", self.harness.tree().dump()) } else { String::new() };
        Err(format!("No {role:?} {label:?} showed.{shown}"))
    }

    /// The widget with `role` whose label starts with `start` once it shows (a row, labelled by everything in it).
    pub fn find_starting(&mut self, role: Role, start: &str) -> Result<AccessNode, String> {
        for _ in 0..600 {
            if let Some(node) = self.harness.all(role).into_iter().find(|n| n.label.trim_start().starts_with(start)) {
                return Ok(node);
            }
            self.frame(UiInput::default())?;
        }
        let shown = if std::env::var_os("RECORD_DEBUG").is_some() { format!("\n{}", self.harness.tree().dump()) } else { String::new() };
        Err(format!("No {role:?} starting {start:?} showed.{shown}"))
    }

    /// Waits until the widget with `role` and `label` holds a value starting with `start` (up to 30 seconds of
    /// frames), as a draft written with AI arrives.
    pub fn wait_for_value(&mut self, role: Role, label: &str, start: &str) -> Result<(), String> {
        for _ in 0..1800 {
            if self.harness.query(role, label).and_then(|n| n.value).is_some_and(|v| v.starts_with(start)) {
                return Ok(());
            }
            self.frame(UiInput::default())?;
        }
        let shown = if std::env::var_os("RECORD_DEBUG").is_some() { format!("\n{}", self.harness.tree().dump()) } else { String::new() };
        Err(format!("No {role:?} {label:?} came to hold {start:?}.{shown}"))
    }

    /// Moves to the widget with `role` whose label starts with `start`, scrolling it into view first as `move_to` does
    /// (2026-12-21: Stop with children was below what its process's details showed, and the click landed on the help).
    pub fn move_to_starting(&mut self, role: Role, start: &str) -> Result<(), String> {
        let node = self.find_starting(role, start)?;
        self.move_to_node(&node)
    }

    /// Moves to the widget with `role` whose label starts with `start`, and clicks it.
    pub fn click_starting(&mut self, role: Role, start: &str, after: u64) -> Result<(), String> {
        self.move_to_starting(role, start)?;
        self.click_here()?;
        self.wait(after)
    }

    /// Drags `node` from `from`, a point on it, to `to` as a hand does: pressed, moved over about half a second, let go.
    pub fn drag(&mut self, node: &AccessNode, from: Vec2, to: Vec2) -> Result<(), String> {
        self.move_to_point(from)?;
        self.check_reached(node)?;
        self.pressed = true;
        let mut down = UiInput::default();
        down.primary.change(true);
        self.frame(down)?;
        self.wait(150)?;
        self.move_to_point(to)?;
        self.wait(100)?;
        let mut up = UiInput::default();
        up.primary.down = true;
        up.primary.change(false);
        self.frame(up)?;
        self.pressed = false;
        self.wait(150)
    }

    /// Drags the slider named `label` from `from` to `to`, each a share of its track (0 to 1).
    pub fn drag_slider(&mut self, label: &str, from: f32, to: f32) -> Result<(), String> {
        // Scrolled into view first, as a hand would, or the drag happens where nobody watching can see it
        let node = self.scroll_into_view(Role::Slider, label)?;
        let rect = node.rect;
        let at = |share: f32| vec2(rect.min.x + 8.0 + (rect.width() - 16.0) * share, rect.center().y);
        self.drag(&node, at(from), at(to))
    }

    /// Moves the pointer to `to` over about half a second.
    pub fn move_to_point(&mut self, to: Vec2) -> Result<(), String> {
        self.aimed = None;
        let from = self.pointer;
        let frames = ((from - to).length() / 40.0).clamp(12.0, 36.0) as usize;
        for i in 1..=frames {
            self.pointer = eased(from, to, i as f32 / frames as f32);
            self.frame(UiInput::default())?;
        }
        Ok(())
    }

    /// Moves the pointer to the widget with `role` and `label`, scrolling it into view first when it's out of it.
    pub fn move_to(&mut self, role: Role, label: &str) -> Result<(), String> {
        self.find(role, label)?;
        self.move_to_nth(role, label, 0)
    }

    /// Moves the pointer to the `n`th widget (from 0) with `role` and `label`, as `move_to` does.
    pub fn move_to_nth(&mut self, role: Role, label: &str, n: usize) -> Result<(), String> {
        let node = self.scroll_into_view_nth(role, label, n)?;
        self.move_to_node(&node)
    }

    /// Moves the pointer to `node`, scrolling it into view first when it's out of it, and followed when it moves
    /// meanwhile. Fails when it's gone, or when something else is over it (2026-12-22: a button that couldn't scroll
    /// clear of Help opened Help, and one gone while scrolling was clicked where it had been).
    pub fn move_to_node(&mut self, node: &AccessNode) -> Result<(), String> {
        let mut node = self.bring_into_view(node)?;
        self.uncover(node.rect)?;
        for _ in 0..4 {
            node = self.fresh(&node)?;
            self.move_to_point(node.rect.center())?;
            node = self.fresh(&node)?;
            if node.rect.contains(self.pointer) {
                break;
            }
        }
        self.check_reached(&node)?;
        self.aimed = Some(node);
        Ok(())
    }

    /// `node` as it's drawn now, or why it can't be pointed at.
    fn fresh(&self, node: &AccessNode) -> Result<AccessNode, String> {
        drawn_now(self.harness.tree(), node).ok_or_else(|| format!("{:?} {:?} went away before it could be pointed at.", node.role, node.label))
    }

    /// Whether the pointer is on `node` with nothing over it, or what's there instead.
    fn check_reached(&mut self, node: &AccessNode) -> Result<(), String> {
        reached(&mut self.harness, node, self.pointer).map_err(|err| {
            let shown = if std::env::var_os("RECORD_DEBUG").is_some() { format!("\n{}", self.harness.tree().dump()) } else { String::new() };
            format!("{err} It is at {:?}, and the pointer at {:?}.{shown}", node.rect, self.pointer)
        })
    }

    /// Before a press: the widget the pointer was moved to is still under it, moved to again when it has moved.
    fn aim_again(&mut self) -> Result<(), String> {
        let Some(node) = self.aimed.take() else { return Ok(()) };
        let node = self.fresh(&node)?;
        if node.rect.contains(self.pointer) { self.check_reached(&node) } else { self.move_to_node(&node) }
    }

    /// Dismisses the alerts over `rect`, as a person would before clicking what's under one (2026-12-21: Setup's notice
    /// covered Add Trigger, at the page's top right, and the click never reached it).
    fn uncover(&mut self, rect: Rect) -> Result<(), String> {
        for alert in self.harness.all(Role::Status).into_iter().map(|n| n.rect).filter(|r| r.intersect(&rect).is_positive()) {
            let dismiss = self.harness.all(Role::Button).into_iter().find(|b| b.label == "Dismiss" && alert.contains(b.rect.center()));
            if let Some(dismiss) = dismiss {
                self.move_to_point(dismiss.rect.center())?;
                self.aimed = Some(dismiss);
                self.click_here()?;
                self.wait(400)?;
            }
        }
        Ok(())
    }

    /// The widget with `role` and `label`, scrolled into view as a hand would: the pointer over its column, the wheel
    /// turned a notch at a time until it shows above the favorites bar.
    pub fn scroll_into_view(&mut self, role: Role, label: &str) -> Result<AccessNode, String> {
        self.scroll_into_view_nth(role, label, 0)
    }

    /// The `n`th widget (from 0) with `role` and `label`, scrolled into view as `scroll_into_view` does.
    pub fn scroll_into_view_nth(&mut self, role: Role, label: &str, n: usize) -> Result<AccessNode, String> {
        self.find(role, label)?;
        let node = self.harness.all(role).into_iter().filter(|node| node.label == label).nth(n);
        self.bring_into_view(&node.ok_or_else(|| format!("No {role:?} {label:?} number {} showed.", n + 1))?)
    }

    /// `node` scrolled into view, as it's drawn once it's there.
    fn bring_into_view(&mut self, node: &AccessNode) -> Result<AccessNode, String> {
        let mut node = self.fresh(node)?;
        let mut rect = node.rect;
        // Shown only within every scroll area it's in, as well as below the header and above the favorites bar: a
        // tab's own scroll area can start well down the window, and a widget above it is clipped, so a click there
        // reaches whatever is drawn over it (2026-12-09: Settings' AI tab, under the Start With One Job card)
        let (mut top, mut bottom) = (60.0f32, H as f32 - 70.0);
        let tree = self.harness.tree();
        let mut parent = node.parent;
        while let Some(id) = parent {
            let Some(up) = tree.get(id) else { break };
            if scrolls(up.role) {
                top = top.max(up.rect.min.y + 8.0);
                bottom = bottom.min(up.rect.max.y - 8.0);
            }
            parent = up.parent;
        }
        // Clear of the Help bubble floating over the bottom right too, which a click there opens instead (2026-12-09:
        // Tasks' Save Item, which then left Help over Choose This Solution)
        if let Some(help) = tree.find(Role::Button, "Help").filter(|_| !(node.role == Role::Button && node.label == "Help"))
            && rect.max.x > help.rect.min.x
            && rect.min.x < help.rect.max.x
        {
            bottom = bottom.min(help.rect.min.y - 8.0);
        }
        if rect.min.y >= top && rect.max.y <= bottom {
            return Ok(node);
        }
        // (The wheel turned over the middle of the area it scrolls)
        self.move_to_point(vec2(rect.center().x.clamp(220.0, W as f32 - 40.0), (top + bottom) * 0.5))?;
        let mut still = 0;
        for _ in 0..80 {
            if rect.min.y >= top && rect.max.y <= bottom {
                break;
            }
            // (A negative turn scrolls down, to what's below)
            let notch = if rect.max.y > bottom { -(60.0f32.min(rect.max.y - bottom + 20.0)) } else { 60.0f32.min(top - rect.min.y + 20.0) };
            self.frame(UiInput { wheel: vec2(0.0, notch), ..Default::default() })?;
            self.wait(30)?;
            node = self.fresh(&node)?;
            if node.rect == rect {
                // Nothing scrolled under the pointer (a few notches: the area under it is known from the frame before):
                // it can't be brought nearer
                still += 1;
                if still > 3 {
                    break;
                }
            } else {
                still = 0;
            }
            rect = node.rect;
        }
        self.wait(200)?;
        // Measured again once it has settled: a scroll still easing moved it on, and a click where it was misses
        let node = self.fresh(&node)?;
        // (One a scroll area still hides fails the loop: pointed at anyway, the loop recorded a click on whatever was
        // there, and said it was recorded, 2026-12-21)
        if hidden_by_scrolling(self.harness.tree(), node.id) {
            return Err(format!("{:?} {:?} is out of sight, and scrolling doesn't bring it into view.", node.role, node.label));
        }
        Ok(node)
    }

    /// Clicks where the pointer is, held as a hand would.
    pub fn click_here(&mut self) -> Result<(), String> {
        self.aim_again()?;
        self.pressed = true;
        let mut down = UiInput::default();
        down.primary.change(true);
        self.frame(down)?;
        self.wait(80)?;
        let mut up = UiInput::default();
        up.primary.down = true;
        up.primary.change(false);
        self.frame(up)?;
        self.pressed = false;
        self.wait(120)
    }

    /// Clicks the secondary button where the pointer is: the context menu of what's there.
    pub fn right_click_here(&mut self) -> Result<(), String> {
        self.aim_again()?;
        let mut down = UiInput::default();
        down.secondary.change(true);
        self.frame(down)?;
        self.wait(80)?;
        let mut up = UiInput::default();
        up.secondary.down = true;
        up.secondary.change(false);
        self.frame(up)?;
        self.wait(120)
    }

    /// Drops `files` where the pointer is, as a file manager's drag lets go of them.
    pub fn drop_here(&mut self, files: &[std::path::PathBuf]) -> Result<(), String> {
        let at = Some(self.pointer);
        self.frame(UiInput { events: vec![fabric_ui::InputEvent::Dropped { files: files.to_vec(), at }], ..Default::default() })
    }

    /// Moves to the widget and clicks it, then waits `after` milliseconds.
    /// Opens the Tools drawer, clicking Tools only while it's closed: Tools closes the drawer when it's open, as it
    /// is when the demo project kept a tool shown (2026-12-11: every loop that opened a tool found it closed).
    pub fn open_tools(&mut self, after: u64) -> Result<(), String> {
        self.frame(UiInput::default())?;
        if self.harness.query(Role::ToggleButton, "Theme").is_some() {
            return self.wait(after);
        }
        self.click(Role::Button, "Tools", after)
    }

    pub fn click(&mut self, role: Role, label: &str, after: u64) -> Result<(), String> {
        self.move_to(role, label)?;
        self.click_here()?;
        self.wait(after)
    }

    /// Types `text` into what has focus, a character every `delay` milliseconds.
    pub fn type_text(&mut self, text: &str, delay: u64) -> Result<(), String> {
        for c in text.chars() {
            let event = if c == '\n' { fabric_ui::InputEvent::Key(fabric_ui::Key::Enter) } else { fabric_ui::InputEvent::Text(c.to_string()) };
            self.frame(UiInput { events: vec![event], ..Default::default() })?;
            self.wait(delay.saturating_sub(17))?;
        }
        Ok(())
    }

    /// Presses `key`, with `modifiers` held, then waits `after` milliseconds.
    pub fn press(&mut self, key: fabric_ui::Key, modifiers: fabric_ui::Modifiers, after: u64) -> Result<(), String> {
        self.frame(UiInput { events: vec![fabric_ui::InputEvent::Key(key)], modifiers, ..Default::default() })?;
        self.wait(after)
    }

    /// The pointer pressed and let go where it is, as a click shows, with nothing clicked: for a step the recording
    /// plays itself (a script's run, which `play_test_run` gives), not one the app should do.
    pub fn show_click(&mut self) -> Result<(), String> {
        self.pressed = true;
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(120) {
            self.frame_plain()?;
        }
        self.pressed = false;
        self.wait(120)
    }

    /// A frame with the pointer where it is and nothing pressed, whatever `pressed` shows.
    fn frame_plain(&mut self) -> Result<(), String> {
        let was = std::mem::replace(&mut self.pressed, false);
        let result = self.frame(UiInput::default());
        self.pressed = was;
        result
    }

    /// Plays the test script's run (`demo::TEST_RUN`) in the open project's terminal for it, at its pace, as the web
    /// capture plays its output: nothing runs.
    pub fn play_test_run(&mut self, app: &AppCtx) -> Result<(), String> {
        self.play(app, ".taskproxy/scripts/test.ps1", "./.taskproxy/scripts/test.ps1 -Suite e2e -Filter checkout", crate::demo::TEST_RUN, Some(0)).map(|_| ())
    }

    /// Plays a run of `terminal` (`script` shown as what it ran) with Terminals open on it: `output` at its pace, then
    /// its end with `code`, or left running. Nothing runs.
    pub fn play(&mut self, app: &AppCtx, terminal: &str, script: &str, output: &[(u64, &str)], code: Option<i32>) -> Result<(String, u64), String> {
        let (project, run) = taskproxy::shell_view::testing::play_run(app, terminal, script)?;
        self.shell.borrow_mut().open_screen("terminals", Some(terminal), Some(&project));
        self.play_more(app, (&project, run), terminal, output, code)?;
        Ok((project, run))
    }

    /// More of a run `play` started (its project and run): `output` at its pace, then its end with `code`, or left
    /// running.
    pub fn play_more(&mut self, app: &AppCtx, (project, run): (&str, u64), terminal: &str, output: &[(u64, &str)], code: Option<i32>) -> Result<(), String> {
        for (pause, text) in output {
            self.wait(*pause)?;
            taskproxy::shell_view::testing::play_output(app, project, terminal, run, text);
            self.frame(UiInput::default())?;
        }
        if let Some(code) = code {
            self.wait(300)?;
            taskproxy::shell_view::testing::play_end(app, project, terminal, run, code);
        }
        Ok(())
    }

    /// Clicks in a field and types `text` into it.
    pub fn type_into(&mut self, role: Role, label: &str, text: &str, delay: u64) -> Result<(), String> {
        self.move_to(role, label)?;
        self.click_here()?;
        self.type_text(text, delay)
    }

    /// Records `action` as `name` in `folder`, the screen settled first, `held` milliseconds before it starts and
    /// after it ends (a loop's result held: its poster).
    pub fn record_held(&mut self, folder: &std::path::Path, name: &str, held: (u64, u64), action: impl FnOnce(&mut Recorder) -> Result<(), String>) -> Result<(), String> {
        self.settle(Duration::from_secs(8))?;
        // Setup's notice of the demo project closed, or it floats over what's recorded, the pointer back where it was
        let at = self.pointer;
        for alert in self.harness.all(Role::Status).into_iter().filter(|n| n.label.contains("Setup doesn't list yet")) {
            self.uncover(alert.rect)?;
        }
        self.pointer = at;
        // (Written under another name until it's whole, so a loop that fails leaves the one there as it was; a name
        // with a folder in it, such as jira/issue, goes in that folder)
        let video = folder.join(format!("{name}.part.mp4"));
        if let Some(parent) = video.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        self.encoder = Some(fabric_recorder::Encoder::start(&video, loop_video(), false)?);
        // A moment before it starts, and the result held at the end (the poster)
        let result = self.wait(held.0).and_then(|_| action(self)).and_then(|_| self.wait(held.1));
        let encoded = self.encoder.take().is_some_and(fabric_recorder::Encoder::finish);
        // (The poster under another name too, so a loop and its poster are replaced together or not at all: one
        // written after the video took its place could fail, leaving the new video with the old poster)
        let poster = folder.join(format!("{name}.part.webp"));
        let whole = result
            .and_then(|_| if encoded { Ok(()) } else { Err(String::from("ffmpeg didn't finish the video: it stopped early or couldn't write the file.")) })
            .and_then(|_| if fabric_recorder::poster(&self.last_frame, [W, H], 1280, &poster) { Ok(()) } else { Err(String::from("The poster wasn't written.")) })
            .and_then(|_| std::fs::rename(&video, folder.join(format!("{name}.mp4"))).map_err(|err| format!("The video couldn't take its place: {err}")))
            .and_then(|_| std::fs::rename(&poster, folder.join(format!("{name}.webp"))).map_err(|err| format!("The poster couldn't take its place: {err}")));
        if whole.is_err() {
            let _ = std::fs::remove_file(&video);
            let _ = std::fs::remove_file(&poster);
        }
        whole
    }
}

/// A caption: white 22 point text, centred 28
/// points above the bottom on a dark rounded box, at most 80% of the width, `alpha` of the way faded in.
fn caption_ui(ui: &mut fabric_ui::Ui, text: &str, alpha: f32) {
    let (pad_x, pad_y) = (22.0, 12.0);
    let most = W as f32 * 0.8 - pad_x * 2.0;
    // Lines of as many words as fit, each centred, as `text-align: center` lays them
    let mut lines: Vec<fabric_ui::Galley> = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let longer = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
        if !line.is_empty() && ui.layout_text(&longer, 22.0, None).size.x > most {
            lines.push(ui.layout_text(&line, 22.0, None));
            line = word.to_string();
        } else {
            line = longer;
        }
    }
    lines.push(ui.layout_text(&line, 22.0, None));
    let line_h = 22.0 * 1.35;
    let width = lines.iter().map(|g| g.size.x).fold(0.0, f32::max);
    let size = vec2(width + pad_x * 2.0, lines.len() as f32 * line_h + pad_y * 2.0);
    let rect = Rect::from_min_size(vec2((W as f32 - size.x) / 2.0, H as f32 - 28.0 - size.y), size);
    ui.paint_rect(rect.translate(vec2(0.0, 4.0)).expand(4.0), Color::rgba(0.0, 0.0, 0.0, 0.18 * alpha), 14.0);
    ui.paint_rect(rect, Color::rgba(10.0 / 255.0, 14.0 / 255.0, 30.0 / 255.0, 0.88 * alpha), 10.0);
    let ink = Color::rgba(1.0, 1.0, 1.0, alpha);
    for (i, g) in lines.iter().enumerate() {
        let at = vec2(W as f32 / 2.0 - g.size.x / 2.0, rect.min.y + pad_y + i as f32 * line_h + (line_h - g.size.y) / 2.0);
        // (Semi-bold, as the web's 600: drawn twice, a little apart)
        ui.paint_galley(at, g, ink);
        ui.paint_galley(at + vec2(0.5, 0.0), g, ink);
    }
}

/// A fresh app with the demo project open in it: its own data folder and project folder, kept until it's dropped.
pub struct Demo {
    pub app: AppCtx,
    _dir: tempfile::TempDir,
}

pub fn demo(runtime: &tokio::runtime::Runtime) -> Result<Demo, String> {
    let dir = tempfile::tempdir().map_err(|err| err.to_string())?;
    let data = dir.path().join("data");
    let root = dir.path().join("acme-storefront");
    crate::demo::make(&root)?;
    // (A key of its own, so nothing here reads or writes the OS keychain)
    taskproxy::shell_view::testing::use_throwaway_key();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(data.clone()), crate::host::NativeHost::default());
    // PowerShell on the played computer, or Terminals shows its note that scripts run with Proxy Terminal over every played run
    // (2026-12-09: every terminal loop showed it). Runs are played by the loops themselves, so a real one does nothing.
    taskproxy::os::play(&app).pwsh(|_| 0);
    // Icons from the app's own kept copies, so a loop needn't wait for the CDN
    if let Ok(kept) = crate::data_dir().map(|dir| dir.join("icons"))
        && let Ok(entries) = std::fs::read_dir(kept)
    {
        let to = data.join("icons");
        let _ = std::fs::create_dir_all(&to);
        for entry in entries.flatten() {
            let _ = std::fs::copy(entry.path(), to.join(entry.file_name()));
        }
    }
    let path = root.to_string_lossy().replace('\\', "/");
    // Made-up processes in Processes: a recording never shows (or stops) the computer's
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    taskproxy::shell_view::testing::show_processes(&app, crate::demo::processes(now, &path))?;
    // CI results made up too: a recording never asks GitHub (its remote is a folder beside it, so fetches stay here)
    taskproxy::shell_view::testing::show_ci(&app, crate::demo::ci_results(&path, &[]))?;
    let call = |name: &str, args: serde_json::Value| runtime.block_on(async { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, taskproxy::commands::Args::new(args)?).await });
    // The app's data loaded first, as the app does as it starts (else the first screen to read it loads the file over
    // what's set here)
    call("get_app_data", serde_json::json!({}))?;
    call("get_project_data", serde_json::json!({ "project": { "name": crate::demo::NAME, "path": path } }))?;
    {
        let _entered = runtime.enter();
        taskproxy::shell_view::testing::remember_project(&app, crate::demo::NAME, &path);
    }
    let id = taskproxy::shell_view::open_project(&app).map(|p| p.id).unwrap_or_default();
    call("patch_project_data", serde_json::json!({ "id": id, "patch": { "set": crate::demo::project_data() }, "screen": "record" }))?;
    call("patch_app_data", serde_json::json!({ "patch": { "set": { "app-current-project": { "display": crate::demo::NAME, "value": path }, "app-git-autosync": true } }, "screen": "record" }))?;
    // The global secrets the web demo has (made-up values, hidden as secrets are)
    call("patch_app_data", serde_json::json!({ "patch": { "fields": { "variables": ["github_pat|secret|", "deployToken|secret|"] }, "set": { "github_pat": "ghp_demoTokenValue1234567890", "deployToken": "demo-deploy-token-0000" } }, "screen": "record" }))?;
    Ok(Demo { app, _dir: dir })
}

/// A loop's setup (what shows before it starts) or its action.
type Loop = fn(&mut Recorder) -> Result<(), String>;

/// The demo's Team Onboarding page.
fn onboarding(r: &mut Recorder) -> Result<(), String> {
    r.shell.borrow_mut().go(&format!("/{}", crate::demo::ONBOARDING));
    r.find(Role::Heading, "Team Onboarding")?;
    r.settle(Duration::from_secs(8))
}

/// A route of the app, once it has settled.
/// Git Across Repos on every project of the team's, each naming the API's old address in `config/api.json`.
fn search_across_setup(r: &mut Recorder) -> Result<(), String> {
    let app = r.app.clone();
    let root = taskproxy::shell_view::open_project_path(&app).unwrap_or_default();
    let others = crate::demo::make_others(std::path::Path::new(&root))?;
    for (name, path) in &others {
        taskproxy::shell_view::testing::remember_project(&app, name, path);
    }
    let paths: Vec<String> = others.into_iter().map(|(_, path)| path).collect();
    crate::demo::share_old_api(&paths)?;
    route(r, "/repos")?;
    r.find(Role::Heading, "Git Across Repos")?;
    r.settle(Duration::from_secs(8))
}

fn route(r: &mut Recorder, path: &str) -> Result<(), String> {
    r.shell.borrow_mut().go(path);
    r.settle(Duration::from_secs(8))
}

/// Whether a widget with `role` scrolls what it holds: a scroll area, or a table's rows (2026-12-21: a process's
/// details, under its row in the Processes table, hid Stop with children).
fn scrolls(role: Role) -> bool {
    matches!(role, Role::ScrollView | Role::Table)
}

/// Whether the middle of widget `id` is past the edge of a scroll area it's in, so a click there reaches something else.
fn hidden_by_scrolling(tree: &fabric_ui::AccessTree, id: fabric_ui::Id) -> bool {
    let Some(node) = tree.get(id) else { return true };
    let middle = node.rect.center();
    let mut parent = node.parent;
    while let Some(up) = parent.and_then(|id| tree.get(id)) {
        // (A menu, a choice's list or a dialog opened from inside a scroll area is drawn over it, past its edges too)
        if matches!(up.role, Role::Menu | Role::ListBox | Role::Dialog | Role::AlertDialog) {
            return false;
        }
        if scrolls(up.role) && !up.rect.expand(1.0).contains(middle) {
            return true;
        }
        parent = up.parent;
    }
    false
}

/// `node` as `tree` has it now: the widget with its id and label, else the nearest of its role and label (an automatic
/// id counts the widgets above, so it changes when one appears there), else the one with its id (a label that counts).
fn drawn_now(tree: &fabric_ui::AccessTree, node: &AccessNode) -> Option<AccessNode> {
    let same = tree.get(node.id).filter(|now| now.role == node.role);
    if let Some(now) = same.filter(|now| now.label == node.label) {
        return Some(now.clone());
    }
    let away = |n: &AccessNode| (n.rect.center() - node.rect.center()).length();
    let nearest = tree.all(node.role).into_iter().filter(|n| n.label == node.label).min_by(|a, b| away(a).total_cmp(&away(b)));
    nearest.or(same).cloned()
}

/// Whether the pointer, at `at` in the last frame, is on `node` with nothing over it, or what's there instead.
fn reached(h: &mut Harness, node: &AccessNode, at: Vec2) -> Result<(), String> {
    let missed = |why: String| Err(format!("{:?} {:?} can't be pointed at: {why}.", node.role, node.label));
    if !node.rect.contains(at) {
        return missed(String::from("it moved from under the pointer"));
    }
    let Some(hit) = h.ctx().pointer_target() else {
        // (Text, or a button that's off, takes no press itself)
        return if node.clickable && !node.disabled { missed(String::from("a press there reaches nothing")) } else { Ok(()) };
    };
    if hit == node.id {
        return Ok(());
    }
    let tree = h.tree();
    let over = tree.get(hit);
    // (Text in a row or a card: the press is that row's, all round the text)
    let passive = !node.clickable || node.disabled;
    if passive && over.is_none_or(|o| o.rect.expand(1.0).contains(node.rect.min) && o.rect.expand(1.0).contains(node.rect.max)) {
        return Ok(());
    }
    missed(over.map_or_else(|| String::from("something else is over it"), |o| format!("{:?} {:?} is over it", o.role, o.label)))
}

/// The page's own Save (the topmost: the title bar along the window's bottom has a Save too, 2026-12-21).
fn page_save(r: &mut Recorder) -> Result<AccessNode, String> {
    r.find(Role::Button, "Save")?;
    let saves = r.harness.all(Role::Button).into_iter().filter(|n| n.label == "Save").map(|n| n.rect.min.y);
    let topmost = saves.enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |(n, _)| n);
    r.scroll_into_view_nth(Role::Button, "Save", topmost)
}

/// Tools open on its Settings tab, the quick settings (the last button of that name: the nav has a Settings too).
fn settings_tool(r: &mut Recorder) -> Result<(), String> {
    r.open_tools(900)?;
    let tab = r.harness.all(Role::ToggleButton).into_iter().filter(|n| n.label == "Settings").max_by(|a, b| a.rect.min.x.total_cmp(&b.rect.min.x)).ok_or("No Settings tab in Tools")?;
    r.move_to_node(&tab)?;
    r.click_here()?;
    r.wait(900)
}

/// Files with `path` open in it.
fn files_on(r: &mut Recorder, path: &str) -> Result<(), String> {
    r.shell.borrow_mut().go("/files");
    r.find(Role::TreeItem, "README.md")?;
    r.settle(Duration::from_secs(8))?;
    r.shell.borrow_mut().files.open(path);
    r.settle(Duration::from_secs(8))
}

/// The onboarding page's script that writes the API address.
const RUN: &str = "Run script: The API address comes from the apiBaseUrl variable, so switching environments on the Variables tab changes what this script writes.";

const CTRL: fabric_ui::Modifiers = fabric_ui::Modifiers::COMMAND;

/// AI set up as the demo has it (`demo::ai_settings`), the project trusted (a command provider runs in it), then
/// `then`.
fn with_ai(r: &mut Recorder, then: impl FnOnce(&mut Recorder) -> Result<(), String>) -> Result<(), String> {
    let app = r.app.clone();
    // (A folder of the demo's own data, which the played PowerShell never reads: the command only names it)
    let answers = app.data_dir()?.join("ai-answers");
    let (providers, app_data) = crate::demo::ai_settings(&answers.to_string_lossy());
    crate::demo::play_ai(&app);
    let path = taskproxy::shell_view::open_project_path(&app).unwrap_or_default();
    let call = |name: &str, args: serde_json::Value| taskproxy::app::block_on(async { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, taskproxy::commands::Args::new(args)?).await });
    call("ai_save_settings", serde_json::json!({ "settings": providers }))?;
    let mut set = app_data;
    set["app-trusted-projects"] = serde_json::json!([path]);
    call("patch_app_data", serde_json::json!({ "patch": { "set": set }, "screen": "record" }))?;
    then(r)
}

/// A command sent as the window sends it.
/// Another computer's screen as it sends it, for the Your Computers loop: a made-up window, never this computer's.
fn studio_screen() -> String {
    use base64::Engine;
    let mut ctx = fabric_ui::Context::new();
    ctx.fonts.set_system_fonts(true);
    let size = fabric_ui::vec2(1100.0, 640.0);
    let out = ctx.run(fabric_ui::UiInput::default(), Rect::from_min_size(Vec2::ZERO, size), |ui| {
        let bg = ui.theme().panel_bg;
        ui.paint_rect(Rect::from_min_size(Vec2::ZERO, size), bg, 0.0);
        ui.add_space(16.0);
        ui.heading("Studio PC");
        ui.wrapped_label("Task Proxy on another of your computers, shown here at the level it gave this one.");
        ui.add_space(8.0);
        ui.heading("Projects");
        for (name, what) in [("storefront", "main, 2 files changed"), ("ui-kit", "main, up to date"), ("render-farm", "release, build running")] {
            ui.horizontal(|ui| {
                crate::widgets::strong(ui, name);
                ui.label(what);
            });
        }
        ui.add_space(8.0);
        ui.heading("Local Models");
        ui.wrapped_label("Ollama is running: qwen2.5-coder:7b loaded.");
    });
    let bytes = fabric_ui::remote::FrameEncoder::new().encode(&out, &mut ctx.fonts, [size.x, size.y], 1.0).unwrap_or_default();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn call(app: &AppCtx, name: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
    taskproxy::app::block_on(async { taskproxy::commands::from_window(app, crate::host::WINDOW, name, taskproxy::commands::Args::new(args)?).await })
}

/// The theme packages in TaskProxyPlugins' `themes/`, each with its website page and loop.
const THEME_PACKAGES: [&str; 7] = ["arcade", "developer", "art", "seasons", "workspace", "gems", "biomes"];

/// The onboarding page, with theme package `id` installed.
fn theme_package(r: &mut Recorder, id: &str) -> Result<(), String> {
    crate::demo::install_theme_package(&r.app, id)?;
    onboarding(r)
}

/// Opens the Theme tool and chooses each theme, by its category's tab.
fn choose_themes(r: &mut Recorder, themes: &[(&str, &str)]) -> Result<(), String> {
    r.open_tools(900)?;
    r.click(Role::ToggleButton, "Theme", 1200)?;
    for (category, theme) in themes {
        r.click(Role::Tab, category, 700)?;
        r.click(Role::ToggleButton, theme, 1600)?;
    }
    Ok(())
}

/// Home with no projects: the demo project taken off the list and closed, as before the first is added.
fn no_projects(r: &mut Recorder) -> Result<(), String> {
    let app = r.app.clone();
    let path = taskproxy::shell_view::open_project_path(&app).unwrap_or_default();
    call(&app, "remove_project", serde_json::json!({ "path": path }))?;
    call(&app, "patch_app_data", serde_json::json!({ "patch": { "set": { "app-current-project": null } }, "screen": "record" }))?;
    route(r, "/")
}

/// A Jira page, its screens the plugin's demo's (`demo::show_jira`).
fn jira(r: &mut Recorder, path: &str) -> Result<(), String> {
    crate::demo::show_jira(&r.app)?;
    route(r, path)
}

/// A GitHub page, its screens the plugin's demo's (`demo::show_github`).
fn github(r: &mut Recorder, path: &str) -> Result<(), String> {
    crate::demo::show_github(&r.app)?;
    route(r, path)
}

/// The reply box of the review thread on line 81 (the first after its title), scrolled into view.
fn thread_reply(r: &mut Recorder) -> Result<AccessNode, String> {
    let title = r.scroll_into_view(Role::Link, "▾ Line 81 · priya-shah")?;
    let reply = r.harness.all(Role::MultilineTextInput).into_iter().filter(|n| n.rect.min.y > title.rect.max.y).min_by(|a, b| a.rect.min.y.total_cmp(&b.rect.min.y)).ok_or("No reply box under the thread")?;
    if reply.rect.max.y <= H as f32 - 70.0 {
        return Ok(reply);
    }
    r.bring_into_view(&reply)
}

/// Processes open in Tools, on the dashboard.
fn processes(r: &mut Recorder) -> Result<(), String> {
    route(r, "/")?;
    r.shell.borrow_mut().open_screen("processes", None, None);
    r.settle(Duration::from_secs(8))
}

fn git_page(r: &mut Recorder) -> Result<(), String> {
    r.shell.borrow_mut().go("/git-controller");
    r.find(Role::Button, "Refresh")?;
    r.settle(Duration::from_secs(8))
}

/// A workspace of three repositories opened as the project, as another window would: this one goes with it at its next
/// frame.
fn open_workspace(app: &AppCtx) -> Result<(), String> {
    let root = taskproxy::shell_view::open_project_path(app).unwrap_or_default();
    let path = crate::demo::make_workspace(std::path::Path::new(&root))?;
    taskproxy::shell_view::testing::remember_project(app, "Acme Platform", &path);
    call(app, "get_project_data", serde_json::json!({ "project": { "name": "Acme Platform", "path": path } }))?;
    call(app, "patch_app_data", serde_json::json!({ "patch": { "set": { "app-current-project": { "display": "Acme Platform", "value": path } } }, "screen": "record" }))?;
    Ok(())
}

/// The project trusted (its log sources read a server), with the demo's ColdFusion logs as its sources
/// (`demo::log_sources`), read from a played server (`demo::play_log_server`), and Logs open.
fn logs_page(r: &mut Recorder) -> Result<(), String> {
    let app = r.app.clone();
    let root = taskproxy::shell_view::open_project_path(&app).unwrap_or_default();
    crate::demo::play_log_server(&app);
    let file = std::path::Path::new(&root).join(taskproxy::services::logs::SETTINGS_FILE);
    std::fs::create_dir_all(file.parent().ok_or("No folder for the log sources")?).map_err(|err| err.to_string())?;
    std::fs::write(&file, serde_json::to_string_pretty(&crate::demo::log_sources()).unwrap_or_default()).map_err(|err| err.to_string())?;
    call(&app, "patch_app_data", serde_json::json!({ "patch": { "set": { "app-trusted-projects": [root] } }, "screen": "record" }))?;
    route(r, "/logs")?;
    r.find(Role::ComboBox, "Log source").map(|_| ())
}

/// The demo's tasks (`demo::make_tasks`), and Tasks open on its dashboard.
fn tasks_page(r: &mut Recorder) -> Result<(), String> {
    let root = taskproxy::shell_view::open_project_path(&r.app).unwrap_or_default();
    crate::demo::make_tasks(std::path::Path::new(&root))?;
    // (Private, as tasks made in the app are)
    call(&r.app, "tasks_make_private", serde_json::json!({}))?;
    route(r, "/tasks")?;
    r.find(Role::ToggleButton, "Problem Cart total rounds the wrong way").map(|_| ())
}

/// The Task Story plugin's page, its screens the plugin's demo's (`demo::show_task_story`).
fn task_story(r: &mut Recorder, path: &str) -> Result<(), String> {
    crate::demo::show_task_story(&r.app)?;
    route(r, path)
}

/// The open project trusted (its scripts, triggers, servers and services run only then); its folder.
fn trust(r: &Recorder) -> Result<String, String> {
    let root = taskproxy::shell_view::open_project_path(&r.app).unwrap_or_default();
    call(&r.app, "patch_app_data", serde_json::json!({ "patch": { "set": { "app-trusted-projects": [root.clone()] } }, "screen": "record" }))?;
    Ok(root)
}

/// Writes `text` to `path` in the open project, its folder made.
fn write_in_project(r: &Recorder, path: &str, text: &str) -> Result<(), String> {
    let root = taskproxy::shell_view::open_project_path(&r.app).unwrap_or_default();
    let file = std::path::Path::new(&root).join(path);
    std::fs::create_dir_all(file.parent().ok_or("No folder")?).map_err(|err| err.to_string())?;
    std::fs::write(&file, text).map_err(|err| err.to_string())
}

/// The project trusted, with the demo's orders database (`demo::ORDERS_SQL`) made in it through the app's own query
/// command; its connection kept only with `keep` (the databases loop makes it on screen).
fn orders_db(r: &mut Recorder, keep: bool) -> Result<(), String> {
    let app = r.app.clone();
    trust(r)?;
    // (An empty file is an empty SQLite database)
    write_in_project(r, crate::demo::ORDERS_DB, "")?;
    write_in_project(r, taskproxy::services::databases::DATABASES_FILE, &crate::demo::orders_connection().to_string())?;
    call(&app, "db_query", serde_json::json!({ "query": crate::demo::ORDERS_SQL, "changes": true }))?;
    if !keep {
        let root = taskproxy::shell_view::open_project_path(&app).unwrap_or_default();
        std::fs::remove_file(std::path::Path::new(&root).join(taskproxy::services::databases::DATABASES_FILE)).map_err(|err| err.to_string())?;
    }
    Ok(())
}

/// The loops, by the name of the file each writes: what's set up before, and what's recorded.
/// The notice the Dependencies loop opens: lodash's, in `demo::dependency_rows`.
const DEPENDENCY_NOTICE: &str = "GHSA-35jh-r3h4-6jhm";

pub const LOOPS: &[(&str, Loop, Loop)] = &[
    ("git-changes", git_page, |r| {
        r.click(Role::ToggleButton, "Modify README.md", 1200)?;
        r.click(Role::ToggleButton, "Modify cart.js src", 1500)
    }),
    ("git-commit-ready", git_page, |r| {
        r.move_to(Role::MultilineTextInput, "Commit Message")?;
        r.click_here()?;
        r.type_text("Apply cart discounts\nFeature: Discounts lower the cart total, never below zero\nBug: Quantities were left out of the cart total", 22)?;
        r.move_to(Role::Button, "Commit")
    }),
    ("git-branches", git_page, |r| {
        r.click(Role::Tab, "Branches", 900)?;
        r.move_to(Role::Button, "Switch to main")
    }),
    ("git-auth", git_page, |r| {
        r.click(Role::Tab, "Auth", 900)?;
        let field = r.find(Role::TextInput, "Personal Access Token (PAT)")?;
        r.move_to_node(&field)?;
        r.click_here()?;
        r.type_text("ghp_example_token_for_this_demo", 35)
    }),
    ("theme", onboarding, |r| {
        r.open_tools(900)?;
        r.click(Role::ToggleButton, "Theme", 1600)?;
        for (category, theme) in [("Ocean", "Seafoam"), ("Space", "Nebula"), ("Organic", "Forest")] {
            r.click(Role::Tab, category, 700)?;
            r.click(Role::ToggleButton, theme, 1600)?;
        }
        Ok(())
    }),
    // Theme packages: each package's themes chosen in the Theme tool (themes/<package>), and the Themes tab
    ("theme-packages", |r| {
        for id in THEME_PACKAGES {
            crate::demo::install_theme_package(&r.app, id)?;
        }
        onboarding(r)
    }, |r| {
        r.open_tools(900)?;
        r.click(Role::ToggleButton, "Plugins", 900)?;
        r.click(Role::Tab, "Themes", 1400)?;
        r.click(Role::ToggleButton, "Synthwave", 1600)?;
        r.scroll_into_view(Role::ToggleButton, "Solarized Dark")?;
        r.click(Role::ToggleButton, "Solarized Dark", 1600)
    }),
    ("themes/arcade", |r| theme_package(r, "arcade"), |r| choose_themes(r, &[("Arcade", "Vector"), ("Arcade", "High Score"), ("Retro", "CRT Phosphor"), ("Retro", "Handheld")])),
    ("themes/developer", |r| theme_package(r, "developer"), |r| choose_themes(r, &[("Developer", "Solarized Dark"), ("Developer", "Nord"), ("Developer", "Catppuccin Latte"), ("Developer", "Dracula")])),
    ("themes/art", |r| theme_package(r, "art"), |r| choose_themes(r, &[("Art", "Bauhaus"), ("Art", "Synthwave"), ("Art", "Ukiyo-e")])),
    ("themes/seasons", |r| theme_package(r, "seasons"), |r| choose_themes(r, &[("Seasons", "Spring Bloom"), ("Seasons", "Halloween"), ("Seasons", "Winter Frost")])),
    ("themes/workspace", |r| theme_package(r, "workspace"), |r| choose_themes(r, &[("Classic", "Chalkboard"), ("Classic", "Notebook"), ("Classic", "Graph Paper")])),
    ("themes/gems", |r| theme_package(r, "gems"), |r| choose_themes(r, &[("Gems & Metals", "Sapphire"), ("Gems & Metals", "Gold"), ("Gems & Metals", "Emerald")])),
    ("themes/biomes", |r| theme_package(r, "biomes"), |r| choose_themes(r, &[("Organic", "Rainforest"), ("Earth", "Desert"), ("Ocean", "Coral Atoll")])),
    ("page-onboarding", onboarding, |r| {
        r.move_to(Role::Button, "Run script: Installs the packages the storefront needs. Run it again whenever package.json changes.")?;
        r.wait(900)?;
        r.move_to(Role::Button, RUN)?;
        r.wait(900)
    }),
    ("page-script-confirm", onboarding, |r| {
        r.click(Role::Button, RUN, 1100)?;
        r.move_to(Role::Button, "Trust Project & Run")
    }),
    ("page-convert-proxy", onboarding, |r| {
        // The environment script's PWSH label clicked: its Proxy Terminal version beside it, then Convert to Proxy,
        // leaving the page to be saved
        let label = r.harness.all(Role::Button).into_iter().filter(|n| n.label == "Convert to Proxy Terminal").nth(1).ok_or("No second PowerShell block to convert")?;
        r.move_to_node(&label)?;
        r.click_here()?;
        r.wait(1400)?;
        r.click(Role::Button, "Convert to Proxy", 1200)?;
        r.wait(600)
    }),
    ("page-edit-segment", |r| route(r, &format!("/{}", crate::demo::RELEASE)), |r| {
        let edit = r.harness.all(Role::Button).into_iter().filter(|n| n.label == "Edit segment").nth(1).ok_or("No second segment to edit")?;
        r.move_to_node(&edit)?;
        r.click_here()?;
        r.wait(900)?;
        r.move_to(Role::MultilineTextInput, "Segment content")?;
        r.click_here()?;
        r.press(fabric_ui::Key::End, CTRL, 100)?;
        r.type_text("\n\nTag the release once every check passes.", 30)?;
        r.wait(600)
    }),
    ("nav-manager", |r| route(r, "/nav-manager"), |r| {
        r.click(Role::Button, "Add Page", 800)?;
        r.move_to(Role::TextInput, "Name")?;
        r.click_here()?;
        r.press(fabric_ui::Key::A, CTRL, 100)?;
        r.type_text("Database Reset", 60)?;
        r.wait(500)?;
        let save = page_save(r)?;
        r.move_to_node(&save)
    }),
    ("page-picture", |r| route(r, &format!("/{}", crate::demo::RELEASE)), |r| {
        // A screenshot dropped onto a segment from the file manager: kept in .taskproxy/media and shown in the page
        // (from the demo's own data folder, gone with it: it was left in the system's temporary folder)
        let shot = r.app.data_dir()?.join("dropped").join("Release Board.png");
        std::fs::create_dir_all(shot.parent().ok_or("No folder for the picture")?).map_err(|err| err.to_string())?;
        std::fs::write(&shot, crate::shell::LOGO).map_err(|err| err.to_string())?;
        let edit = r.harness.all(Role::Button).into_iter().filter(|n| n.label == "Edit segment").nth(1).ok_or("No second segment to edit")?;
        r.move_to_node(&edit)?;
        r.click_here()?;
        r.wait(700)?;
        r.move_to(Role::MultilineTextInput, "Segment content")?;
        r.wait(300)?;
        r.drop_here(&[shot])?;
        r.find(Role::Image, "Release-Board")?;
        r.wait(900)?;
        r.press(fabric_ui::Key::S, CTRL, 900)
    }),
    ("page-new", |r| route(r, &format!("/{}", crate::demo::RELEASE)), |r| {
        // New Page from a page's menu in the navigation, named, then shown
        r.move_to(Role::ToggleButton, "Release Checklist")?;
        r.right_click_here()?;
        r.wait(500)?;
        r.click(Role::MenuItem, "New Page After", 500)?;
        r.type_text("Database Reset", 60)?;
        r.wait(400)?;
        r.click(Role::Button, "Make Page", 300)?;
        r.find(Role::Heading, "Database Reset")?;
        r.wait(900)
    }),
    ("files-script",|r| files_on(r, ".taskproxy/scripts/test.ps1"), |r| {
        r.type_into(Role::TextInput, "Suite", "e2e", 90)?;
        r.type_into(Role::TextInput, "Filter", "checkout", 80)?;
        r.move_to(Role::Button, "Run")
    }),
    ("files-markdown", |r| files_on(r, "README.md"), |r| {
        r.move_to(Role::Code, "Contents of README.md")?;
        r.click_here()?;
        r.press(fabric_ui::Key::End, CTRL, 100)?;
        r.type_text("\n\n## Support\n\nAsk in **#storefront** on chat.", 35)?;
        r.click(Role::RadioButton, "Preview", 1800)
    }),
    ("files", |r| {
        route(r, "/files")?;
        r.find(Role::TreeItem, "src").map(|_| ())
    }, |r| {
        r.click(Role::TreeItem, "src", 500)?;
        r.click(Role::TreeItem, "cart.js", 1000)?;
        r.move_to(Role::Code, "Contents of src/cart.js")?;
        r.click_here()?;
        r.press(fabric_ui::Key::End, CTRL, 100)?;
        r.type_text("\nexport const FREE_SHIPPING = 50;", 35)?;
        r.wait(500)?;
        r.press(fabric_ui::Key::F, CTRL, 200)?;
        r.type_text("total", 60)?;
        r.wait(900)?;
        r.press(fabric_ui::Key::Enter, fabric_ui::Modifiers::NONE, 700)?;
        r.click(Role::Button, "Save", 1500)
    }),
    ("files-search", |r| route(r, "/files"), |r| {
        // (Files' Search Every File opens the header's Search on All Files: a match opens in Files, marked)
        r.click(Role::Button, "Search Every File", 700)?;
        r.find(Role::TextInput, "Search the project")?;
        if r.harness.query(Role::ToggleButton, "All Files").and_then(|n| n.selected) != Some(true) {
            r.click(Role::ToggleButton, "All Files", 500)?;
        }
        r.type_into(Role::TextInput, "Search the project", "cartTotal", 80)?;
        let found = r.find_starting(Role::ToggleButton, "1  export function cartTotal")?;
        r.wait(1200)?;
        r.move_to_node(&found)?;
        r.click_here()?;
        r.find(Role::Code, "Contents of src/cart.js")?;
        r.wait(1200)?;
        r.press(fabric_ui::Key::Escape, fabric_ui::Modifiers::NONE, 1500)
    }),
    ("variables-project", onboarding, |r| {
        r.open_tools(900)?;
        r.click(Role::ToggleButton, "Variables", 1400)?;
        r.click(Role::Tab, "Project", 600)?;
        r.click(Role::ComboBox, "Environment:", 500)?;
        r.click(Role::ListBoxOption, "staging", 1500)?;
        r.click(Role::ComboBox, "Environment:", 500)?;
        r.click(Role::ListBoxOption, "dev", 800)
    }),
    ("variables-global", onboarding, |r| {
        r.open_tools(900)?;
        r.click(Role::ToggleButton, "Variables", 1400)?;
        r.click(Role::Tab, "Global", 1500)
    }),
    ("variables-sync", |r| {
        // (Another computer approved for sync, played: nothing reaches it or the network)
        taskproxy::shell_view::testing::play_sync_computer(&r.app, "Studio PC")?;
        onboarding(r)?;
        r.open_tools(600)?;
        r.click(Role::ToggleButton, "Variables", 900)?;
        r.click(Role::Tab, "Global", 900)
    }, |r| {
        r.click(Role::Switch, "Sync every global variable with your computers", 1200)?;
        // The same token changed on the Studio PC before the two synced: both kept, and one chosen
        let app = r.app.clone();
        taskproxy::app::block_on(taskproxy::shell_view::testing::play_sync_change(&app, "Studio PC", "deployToken", Some("demo-deploy-token-1111"), true))?;
        r.find(Role::Button, "Keep dem***111 (Studio PC's)")?;
        r.wait(1400)?;
        r.click(Role::Button, "Keep dem***111 (Studio PC's)", 1200)?;
        r.move_to(Role::Button, "Stop Syncing deployToken")?;
        r.wait(1600)
    }),
    ("terminal-output", |r| files_on(r, ".taskproxy/scripts/test.ps1"), |r| {
        r.type_into(Role::TextInput, "Suite", "e2e", 60)?;
        r.move_to(Role::Button, "Run")?;
        r.show_click()?;
        r.wait(400)?;
        let app = r.app.clone();
        r.play_test_run(&app)?;
        r.find(Role::Terminal, "Terminal output")?;
        r.wait(800)
    }),
    ("terminal-finished", |r| {
        files_on(r, ".taskproxy/scripts/test.ps1")?;
        let app = r.app.clone();
        let saved = r.encoder.take();
        r.play_test_run(&app)?;
        r.encoder = saved;
        r.shell.borrow_mut().open_screen("terminals", None, None);
        r.settle(Duration::from_secs(8))
    }, |r| {
        r.click(Role::ToggleButton, "Finished", 1200)?;
        r.wait(800)
    }),
    ("git-file-preview", git_page, |r| {
        r.click(Role::ToggleButton, "Modify README.md", 1200)?;
        r.click(Role::RadioButton, "Preview", 1800)
    }),
    ("processes", processes, |r| {
        r.click(Role::ComboBox, "Filter", 600)?;
        r.click(Role::ListBoxOption, "Orphaned", 900)?;
        r.click_starting(Role::Row, "node 1300", 1200)?;
        r.move_to_starting(Role::Button, "Stop with children")?;
        r.wait(800)
    }),
    ("processes-search", processes, |r| {
        r.click(Role::ComboBox, "Filter", 600)?;
        r.click(Role::ListBoxOption, "All my processes", 600)?;
        r.type_into(Role::TextInput, "Search name, command, folder, PID, or port", "5173", 140)?;
        r.wait(900)?;
        r.click_starting(Role::Row, "node 1220", 1600)
    }),
    ("processes-tree", |r| {
        processes(r)?;
        // (Flat to start with, the projects' processes shown)
        if r.find(Role::ToggleButton, "Tree").is_ok() && r.harness.query(Role::ToggleButton, "Tree").and_then(|n| n.selected) == Some(true) {
            r.click(Role::ToggleButton, "Tree", 300)?;
        }
        r.click(Role::ComboBox, "Filter", 300)?;
        r.click(Role::ListBoxOption, "In my projects", 300)?;
        r.settle(Duration::from_secs(4))
    }, |r| {
        r.click(Role::ToggleButton, "Tree", 1400)?;
        let row = r.find_starting(Role::Row, "└ esbuild 1230")?;
        r.move_to_node(&row)?;
        r.wait(900)
    }),
    ("processes-stop", processes, |r| {
        r.click(Role::ComboBox, "Filter", 600)?;
        r.click(Role::ListBoxOption, "Orphaned", 900)?;
        r.click_starting(Role::Row, "node 1300", 1000)?;
        r.click_starting(Role::Button, "Stop with children", 1000)?;
        r.find(Role::Dialog, "Stop Process")?;
        let confirm = r.harness.all(Role::Button).into_iter().rfind(|b| b.label == "Stop").ok_or("No Stop in the question")?;
        r.move_to_node(&confirm)?;
        r.wait(1200)
    }),
    ("settings", |r| route(r, "/"), |r| {
        // Its tabs, then the quick settings, Tools' Settings tab (never a check for updates: a recording has no network,
        // and the loop ended on the error, 2026-12-21)
        r.click(Role::Tab, "Keymap", 1200)?;
        r.click(Role::Tab, "Projects", 900)?;
        settings_tool(r)?;
        r.find(Role::Heading, "Application Updates")?;
        r.wait(1200)
    }),
    ("screen-saver", |r| route(r, "/").and_then(|_| settings_tool(r)), |r| {
        r.move_to(Role::Image, "Preview of Rainbow Shimmer")?;
        r.wait(2400)?;
        for saver in ["Drifting Stars", "Drifting Clock"] {
            r.click(Role::ComboBox, "Screen saver", 700)?;
            r.click(Role::ListBoxOption, saver, 2200)?;
        }
        r.click(Role::CheckBox, "Start when this computer is idle", 900)?;
        r.move_to(Role::Button, "Start Now")
    }),
    ("script-performance", |r| route(r, "/").and_then(|_| settings_tool(r)), |r| {
        // Performance is one of the quick settings, a card under its heading on Tools' Settings tab
        r.move_to(Role::Heading, "Performance")?;
        r.wait(700)?;
        r.click(Role::RadioButton, "Low", 900)?;
        r.click(Role::RadioButton, "Lowest", 900)?;
        // The note under the slider in view too, so the thread count beside it is clear of the Help bubble
        r.scroll_into_view(Role::Label, "Tools that size themselves to the computer, such as cargo, see only these threads and start fewer jobs.")?;
        r.drag_slider("CPU threads scripts may use", 1.0, 0.45)?;
        r.move_to_point(vec2(700.0, 420.0))?;
        r.wait(600)
    }),
    ("accessibility", onboarding, |r| {
        r.open_tools(900)?;
        r.click(Role::ToggleButton, "Accessibility", 1200)?;
        r.drag_slider("Text size", 0.25, 0.625)?;
        r.wait(1200)?;
        r.click(Role::CheckBox, "Underline links", 1000)?;
        r.move_to_point(vec2(700.0, 300.0))
    }),
    ("ai-commit-message", |r| with_ai(r, git_page), |r| {
        r.move_to(Role::MultilineTextInput, "Commit Message")?;
        r.wait(500)?;
        r.click(Role::Button, "Write with AI", 400)?;
        r.wait_for_value(Role::MultilineTextInput, "Commit Message", "Apply discounts")?;
        r.wait(600)?;
        r.move_to(Role::Button, "Commit")
    }),
    ("git-review", |r| with_ai(r, git_page), |r| {
        r.click(Role::Tab, "Review", 700)?;
        r.type_into(Role::MultilineTextInput, "What to look for this time", "edge cases in the cart total", 40)?;
        r.click(Role::Button, "Review", 400)?;
        r.find(Role::Heading, "Summary")?;
        r.wait(800)
    }),
    ("ai-page-draft", |r| with_ai(r, |r| route(r, &format!("/{}", crate::demo::RELEASE))), |r| {
        let edit = r.harness.all(Role::Button).into_iter().filter(|n| n.label == "Edit segment").nth(1).ok_or("No second segment to edit")?;
        r.move_to_node(&edit)?;
        r.click_here()?;
        r.wait(900)?;
        r.type_into(Role::TextInput, "What should this part of the page say? Describe it, or how to change what is there now.", "Add the steps to tag and publish the release after these checks", 30)?;
        // (The segment's own Write with AI, after the page's)
        let write = r.harness.all(Role::Button).into_iter().rfind(|b| b.label == "Write with AI").ok_or("No Write with AI for the segment")?;
        r.move_to_node(&write)?;
        r.click_here()?;
        r.wait_for_value(Role::MultilineTextInput, "Segment content", "Check these")?;
        r.wait(600)
    }),
    ("first-run-security-key", |r| {
        // (No projects and no key, as on a first run, the keychain never read)
        no_projects(r)?;
        taskproxy::shell_view::testing::forget_key();
        route(r, "/")?;
        r.find(Role::Button, "Generate Key").map(|_| ())
    }, |r| {
        r.click(Role::Button, "Generate Key", 1200)?;
        r.move_to(Role::Button, "Save Key")
    }),
    ("add-first-project", no_projects, |r| {
        r.type_into(Role::TextInput, "Project Name", "Acme Storefront", 70)?;
        r.wait(400)?;
        r.move_to(Role::Button, "Select Project Folder")
    }),
    ("processes-filter", processes, |r| {
        r.click(Role::ComboBox, "Filter", 600)?;
        r.click(Role::ListBoxOption, "Listening on a port", 900)?;
        r.click(Role::Button, "Filter rules", 900)?;
        r.click(Role::Button, "Copy to Custom", 800)?;
        r.click(Role::Button, "Add Rule", 600)?;
        r.click(Role::ComboBox, "Field 2", 500)?;
        r.click(Role::ListBoxOption, "Project", 500)?;
        r.type_into(Role::TextInput, "Value", "Acme", 120)?;
        r.wait(600)?;
        r.type_into(Role::TextInput, "Name to save it as", "Storefront servers", 60)?;
        r.click(Role::Button, "Save Filter", 1400)
    }),
    ("favorites", |r| {
        let app = r.app.clone();
        let path = taskproxy::shell_view::open_project_path(&app).unwrap_or_default();
        call(&app, "patch_app_data", serde_json::json!({ "patch": { "set": { "app-trusted-projects": [path.clone()], "app-favorite-scripts": crate::demo::favorites(&path) } }, "screen": "record" }))?;
        onboarding(r)
    }, |r| {
        r.click(Role::Button, "Manage favorite scripts", 1000)?;
        r.click(Role::Button, "Add Script", 1000)?;
        let add = r.find_starting(Role::Button, "Add Start")?;
        r.move_to_node(&add)?;
        r.click_here()?;
        r.wait(1200)?;
        r.move_to(Role::TextInput, "Name")?;
        r.wait(800)?;
        // The new favorite, last in the bar, clicked: its run played
        let icon = r.harness.all(Role::Button).into_iter().rfind(|b| b.rect.min.y > H as f32 - 80.0).ok_or("No favorite in the bar")?;
        r.move_to_node(&icon)?;
        r.show_click()?;
        let app = r.app.clone();
        r.play(&app, "favorite-dev", "npm run dev", crate::demo::DEV_RUN, None)?;
        r.wait(1200)
    }),
    ("project-tiles", |r| {
        let app = r.app.clone();
        let root = taskproxy::shell_view::open_project_path(&app).unwrap_or_default();
        let others = crate::demo::make_others(std::path::Path::new(&root))?;
        {
            for (name, path) in &others {
                taskproxy::shell_view::testing::remember_project(&app, name, path);
            }
        }
        taskproxy::shell_view::testing::show_ci(&app, crate::demo::ci_results(&root, &others))?;
        onboarding(r)
    }, |r| {
        r.click(Role::ComboBox, "Project", 900)?;
        for name in ["Acme Mobile", "Design System", "Payments API"] {
            r.move_to(Role::ListBoxOption, name)?;
            r.wait(700)?;
        }
        Ok(())
    }),
    ("project-icon", |r| {
        // (No icon yet, as the web loop starts)
        let app = r.app.clone();
        let path = taskproxy::shell_view::open_project_path(&app).unwrap_or_default();
        call(&app, "set_project_icon", serde_json::json!({ "project": path, "icon": null }))?;
        route(r, "/")
    }, |r| {
        let icon = r.find_starting(Role::Button, "Acme Storefront's icon")?;
        r.move_to_node(&icon)?;
        r.click_here()?;
        r.wait(900)?;
        r.move_to(Role::Button, "storefront-mono.svg")?;
        r.wait(500)?;
        r.click(Role::Button, "storefront-logo.svg", 1200)?;
        r.move_to(Role::ComboBox, "Project")
    }),
    ("ai-providers", |r| {
        // (Ollama's models made up: a recording never asks it, or shows this computer's)
        taskproxy::shell_view::testing::show_models(&r.app, &["qwen2.5-coder:7b", "llama3.2:3b", "gemma3:4b"])?;
        route(r, "/")?;
        r.click(Role::Tab, "AI", 900)
    }, |r| {
        r.click(Role::Button, "Add Provider", 900)?;
        r.move_to(Role::RadioButton, "Claude Code, with a Claude subscription")?;
        r.wait(500)?;
        r.click(Role::RadioButton, "Ollama, free models on your computer", 1000)?;
        r.move_to(Role::Button, "Run")?;
        r.wait(900)?;
        r.click(Role::Button, "Save Providers", 600)?;
        r.move_to(Role::CheckBox, "qwen2.5-coder:7b")?;
        r.wait(400)
    }),
    ("local-models", |r| {
        // (Ollama, its models and this computer made up: a recording never asks Ollama, or shows this computer)
        taskproxy::shell_view::testing::show_ollama(&r.app, serde_json::json!({
            "installed": true, "running": true, "version": "0.13.1",
            "models": [
                { "name": "llama3.2:3b", "size": 2019393189u64, "family": "llama", "parameters": "3.2B", "quantization": "Q4_K_M", "contextLength": 131072 },
                { "name": "qwen2.5-coder:7b", "size": 4683087332u64, "family": "qwen2", "parameters": "7.6B", "quantization": "Q4_K_M", "contextLength": 32768 }
            ],
            "loaded": [{ "name": "qwen2.5-coder:7b", "size": 5600000000u64, "sizeVram": 5600000000u64, "expiresAt": "2999-01-01T00:00:00Z" }],
            "computer": { "memory": 34359738368u64, "gpus": [{ "name": "NVIDIA GeForce RTX 4070", "memory": 12884901888u64, "kind": "nvidia" }] }
        }))?;
        route(r, "/")?;
        r.click(Role::Tab, "Local Models", 900)
    }, |r| {
        r.click(Role::Tab, "Choose a Model", 1400)?;
        // Gemma 3 12B, the seventh model not pulled yet
        let pull = r.scroll_into_view_nth(Role::Button, "Pull", 6)?;
        r.wait(900)?;
        r.move_to_node(&pull)?;
        r.click_here()?;
        r.wait(3600)?;
        r.click(Role::Tab, "Installed Models", 1800)
    }),
    ("git-repos", |r| {
        open_workspace(&r.app)?;
        // (The window goes to the project's page as it opens, so to the Git Controller only after: 2027-01-01, it went
        // first, and was left on Settings)
        r.frame(UiInput::default())?;
        git_page(r)
    }, |r| {
        r.click(Role::ComboBox, "Repo", 900)?;
        for repo in ["storefront", "ui-kit"] {
            r.move_to(Role::ListBoxOption, repo)?;
            r.wait(800)?;
        }
        Ok(())
    }),
    ("git-across-repos", |r| {
        // The team's other projects saved beside the storefront, with their CI, and Git Across Repos on every project
        let app = r.app.clone();
        let root = taskproxy::shell_view::open_project_path(&app).unwrap_or_default();
        let others = crate::demo::make_others(std::path::Path::new(&root))?;
        for (name, path) in &others {
            taskproxy::shell_view::testing::remember_project(&app, name, path);
        }
        taskproxy::shell_view::testing::show_ci(&app, crate::demo::ci_results(&root, &others))?;
        // (A git hosting plugin played, opening each pull request without reaching a server)
        let numbers = std::sync::Mutex::new(41);
        taskproxy::shell_view::testing::show_plugins(
            &app,
            vec![serde_json::json!({ "id": "github", "name": "GitHub", "version": "2.3.0", "apiVersion": 1, "description": "", "category": "source-control", "icon": "github", "permissions": {}, "pages": [{ "id": "new-pull", "name": "New pull request", "icon": "code-merge" }], "contributes": ["pullRequests"] })],
            |_, _, _| serde_json::Value::Null,
            move |_, request| {
                let mut number = numbers.lock().map(|mut n| { *n += 1; *n }).unwrap_or(42);
                if request.get("openPull").is_none() {
                    number = 0;
                }
                serde_json::json!({ "number": number.to_string(), "title": "Link the shared header", "url": format!("https://github.com/example/site/pull/{number}") })
            },
            |_| Vec::new(),
            serde_json::json!([]),
        )?;
        route(r, "/repos")?;
        r.find(Role::Heading, "Git Across Repos")?;
        r.settle(Duration::from_secs(8))
    }, |r| {
        r.wait(900)?;
        r.click(Role::Tab, "Branch", 700)?;
        r.type_into(Role::TextInput, "Branch", "feature/shared-header", 60)?;
        r.click(Role::Button, "Check Out in Each", 2200)?;
        r.click(Role::Tab, "Commit", 700)?;
        r.type_into(Role::MultilineTextInput, "Commit message", "Docs: Link the shared header", 50)?;
        r.click(Role::Button, "Review Changes", 1400)?;
        r.click(Role::Link, "Diff", 1800)?;
        let commit = r.find_starting(Role::Button, "Commit in ")?;
        r.move_to_node(&commit)?;
        r.click_here()?;
        r.wait(2600)?;
        r.click(Role::Tab, "Pull Requests", 700)?;
        r.type_into(Role::TextInput, "Title", "Link the shared header", 50)?;
        let open = r.find_starting(Role::Button, "Open ")?;
        r.move_to_node(&open)?;
        r.click_here()?;
        r.click(Role::Button, "Open Them", 2600)
    }),
    ("remote-connections", |r| {
        // (MyFi played, signed in; this computer named for the recording)
        taskproxy::shell_view::testing::play_myfi(Some("Sam Rivera"));
        taskproxy::shell_view::testing::play_computer_name(&r.app, "Sam's Workstation")?;
        route(r, "/")?;
        r.open_tools(600)?;
        r.click(Role::ToggleButton, "Account", 900)
    }, |r| {
        r.click(Role::Button, "Turn On", 1200)?;
        // (A browser signed in to the account connects without asking, and is listed)
        taskproxy::shell_view::testing::play_browser_asking(&r.app, "Chrome on Pixel 8")?;
        let browser = r.find_starting(Role::Label, "Chrome on Pixel 8")?;
        r.move_to_node(&browser)?;
        r.wait(1000)?;
        r.move_to(Role::Button, "Disconnect").or_else(|_| r.move_to(Role::Button, "Remove"))
    }),
    ("your-computers", |r| {
        // (MyFi played, signed in; this computer and another of the account's played, nothing reaching the network)
        taskproxy::shell_view::testing::play_myfi(Some("Sam Rivera"));
        taskproxy::shell_view::testing::play_computer_name(&r.app, "Sam's Laptop")?;
        let screen = studio_screen();
        taskproxy::shell_view::testing::play_peer(&r.app, "studio", "Studio PC", "work", move |cmd, args| match cmd {
            "remote_screen_open" => Ok(serde_json::json!({ "id": 1, "frames": fabric_ui::remote::VERSION })),
            "remote_screen_frame" if args["since"] == 0 => Ok(serde_json::json!({ "seq": 1, "frame": screen, "asks": [] })),
            // (Nothing new: the far side holds a frame request open a while, as it would)
            "remote_screen_frame" => {
                std::thread::sleep(Duration::from_millis(250));
                Ok(serde_json::json!({ "seq": args["since"], "frame": null, "asks": [] }))
            }
            _ => Ok(serde_json::Value::Null),
        })?;
        route(r, "/")?;
        r.open_tools(600)?;
        r.click(Role::ToggleButton, "Account", 900)?;
        r.click(Role::Button, "Turn On", 900)
    }, |r| {
        r.scroll_into_view(Role::Button, "Connect to Studio PC")?;
        r.click(Role::Switch, "Allow Studio PC to connect to this computer", 1800)?;
        r.click(Role::Button, "Allow", 1200)?;
        r.click(Role::Button, "Connect to Studio PC", 1500)?;
        r.click(Role::Button, "Open Studio PC's screen", 2500)?;
        r.move_to(Role::Image, "Studio PC's screen")?;
        r.wait(1500)
    }),
    ("account", |r| {
        taskproxy::shell_view::testing::play_myfi(None);
        onboarding(r)
    }, |r| {
        r.open_tools(900)?;
        r.click(Role::ToggleButton, "Account", 1200)?;
        r.click(Role::Button, "Sign in to Stoic Dreams", 800)?;
        r.move_to(Role::Button, "K7Q-42M")?;
        r.wait(2200)?;
        taskproxy::shell_view::testing::approve_myfi("Sam Rivera");
        let signed_in = r.find_starting(Role::Button, "Signed in as Sam Rivera").or_else(|_| r.find_starting(Role::Label, "Signed in as Sam Rivera"))?;
        r.move_to_node(&signed_in)?;
        r.wait(600)
    }),
    ("page-import", |r| with_ai(r, |r| {
        route(r, "/")?;
        r.click(Role::Tab, "Import", 900)
    }), |r| {
        r.click(Role::ComboBox, "Folder", 700)?;
        let docs = r.find_starting(Role::ListBoxOption, "docs (")?;
        r.move_to_node(&docs)?;
        r.click_here()?;
        r.wait(800)?;
        r.click(Role::Button, "Suggest with AI", 400)?;
        r.find(Role::Button, "Clear Suggestions")?;
        r.wait(1000)?;
        r.click(Role::Button, "Import Pages", 1200)?;
        r.click(Role::Button, "docs", 900)
    }),
    ("jira/my-issues", |r| jira(r, "/plugin/jira/issues"), |r| {
        r.click(Role::Button, "Filters", 1400)?;
        r.wait(600)?;
        r.click(Role::Button, "Filters", 600)?;
        r.wait(500)
    }),
    ("jira/change-in-place", |r| jira(r, "/plugin/jira/issues"), |r| {
        r.click(Role::Button, "In Progress ▾", 900)?;
        let options = r.harness.all(Role::ListBoxOption);
        let (first, second) = (options.first().ok_or("No status options")?, options.get(1).ok_or("One status option")?);
        r.move_to_node(first)?;
        r.wait(400)?;
        r.move_to_node(second)?;
        r.wait(500)?;
        r.press(fabric_ui::Key::Escape, fabric_ui::Modifiers::NONE, 400)
    }),
    ("jira/all-issues", |r| jira(r, "/plugin/jira/all"), |r| {
        r.click(Role::Button, "Filters", 1200)?;
        r.wait(800)?;
        r.click(Role::Button, "Filters", 600)
    }),
    ("jira/issue", |r| jira(r, "/plugin/jira/issues"), |r| {
        r.click(Role::Link, "ATL-142", 1600)?;
        r.find_starting(Role::Heading, "ATL-142").or_else(|_| r.find_starting(Role::Label, "ATL-142 Show CI"))?;
        let section = r.find_starting(Role::Link, "▾").or_else(|_| r.find_starting(Role::Link, "▸"))?;
        r.move_to_node(&section)?;
        r.wait(800)?;
        r.click(Role::Button, "Close", 600)
    }),
    ("jira/issue-parents", |r| jira(r, "/plugin/jira/issue?key=ATL-142"), |r| {
        let first = r.find_starting(Role::Link, "▾").or_else(|_| r.find_starting(Role::Link, "▸"))?;
        r.move_to_node(&first)?;
        r.click_here()?;
        r.wait(900)?;
        for at in 1..3 {
            if let Some(next) = r.harness.all(Role::Link).into_iter().filter(|b| b.label.starts_with('▸') || b.label.starts_with('▾')).nth(at) {
                r.move_to_node(&next)?;
                r.wait(600)?;
            }
        }
        Ok(())
    }),
    ("jira/views", |r| jira(r, "/plugin/jira/views"), |r| {
        let row = r.find(Role::Label, "Team view")?;
        r.move_to_node(&row)?;
        r.wait(500)?;
        let edit = r.harness.all(Role::Link).into_iter().filter(|l| l.label == "Edit").find(|l| (l.rect.center().y - row.rect.center().y).abs() < 20.0).ok_or("No Edit on Team view's row")?;
        r.move_to_node(&edit)
    }),
    ("jira/create-issue", |r| jira(r, "/plugin/jira/create?project=ATL"), |r| {
        r.type_into(Role::TextInput, "Summary", "Show deploy status beside CI", 45)?;
        let description = r.find_starting(Role::MultilineTextInput, "Markdown:")?;
        r.move_to_node(&description)?;
        r.click_here()?;
        r.type_text("Teams want to see **deploys** next to builds.", 30)?;
        r.move_to(Role::Button, "Create issue")
    }),
    ("jira/comments", |r| jira(r, "/plugin/jira/issues"), |r| {
        r.click_starting(Role::Link, "Sam Lee: Icons are in.", 1000)?;
        r.find_starting(Role::Paragraph, "Design is in the Release Visibility doc").or_else(|_| r.find_starting(Role::Label, "Design is in the Release Visibility doc"))?;
        let body = r.harness.all(Role::MultilineTextInput).into_iter().last().ok_or("No comment box")?;
        r.move_to_node(&body)?;
        r.click_here()?;
        r.type_text("Ready for review @pr", 60)?;
        r.find_starting(Role::ListBoxOption, "Priya").or_else(|_| r.harness.all(Role::ListBoxOption).first().cloned().ok_or_else(|| String::from("No mention suggested")))?;
        r.wait(700)?;
        r.press(fabric_ui::Key::Enter, fabric_ui::Modifiers::NONE, 200)?;
        r.type_text("can you take a look?", 60)?;
        r.wait(900)?;
        r.press(fabric_ui::Key::Escape, fabric_ui::Modifiers::NONE, 500)
    }),
    ("jira/git-controller-card", |r| {
        // Nothing uncommitted (the Git Controller won't switch over uncommitted work), and a branch named for the issue
        let root = taskproxy::shell_view::open_project(&r.app).map(|p| p.path).unwrap_or_default();
        crate::demo::commit_all(std::path::Path::new(&root), "Feature: Discounts")?;
        crate::demo::branch(std::path::Path::new(&root), "ATL-142-show-ci-status-on-the-dashboard")?;
        crate::demo::show_jira(&r.app)?;
        git_page(r)
    }, |r| {
        r.click(Role::Tab, "Branches", 600)?;
        r.click(Role::Button, "Switch to ATL-142-show-ci-status-on-the-dashboard", 1500)?;
        r.move_to(Role::Link, "ATL-142")
    }),
    ("plugins-drawer", |r| {
        crate::demo::show_jira(&r.app)?;
        let app = r.app.clone();
        call(&app, "plugin_save_settings", serde_json::json!({ "id": "jira", "values": { "jira_site": "https://atlas-team.atlassian.net", "jira_email": "sam@atlas.test", "jira_api_token": "demo-token-not-a-secret" } }))?;
        route(r, "/plugin/jira/issues")
    }, |r| {
        r.open_tools(900)?;
        r.click(Role::ToggleButton, "Plugins", 1400)?;
        r.type_into(Role::TextInput, "Email", "", 0)?;
        r.press(fabric_ui::Key::A, CTRL, 100)?;
        r.type_text("sam.lee@atlas.test", 45)?;
        r.move_to(Role::Button, "Save settings")?;
        r.wait(1200)?;
        r.click(Role::Tab, "Available", 1200)?;
        r.click(Role::Tab, "Installed (1)", 800)
    }),
    ("jira/view-editor", |r| jira(r, "/plugin/jira/views?edit=1"), |r| {
        // The Grandparent layer's own field list and Add, the third of each
        let field = r.scroll_into_view_nth(Role::ComboBox, "Add a field", 2)?;
        r.move_to_node(&field)?;
        r.click_here()?;
        r.wait(400)?;
        r.click(Role::ListBoxOption, "Status", 500)?;
        let add = r.scroll_into_view_nth(Role::Button, "Add", 2)?;
        r.move_to_node(&add)?;
        r.click_here()?;
        r.wait(1200)?;
        let added = r.harness.all(Role::Label).into_iter().rfind(|l| l.label == "Status").ok_or("No Status row")?;
        r.move_to_node(&added)
    }),
    ("task-story/sync", |r| task_story(r, "/plugin/task-story/sync"), |r| {
        r.click(Role::Button, "Choose What to Keep", 1800)?;
        r.move_to(Role::Button, "Keep Task Story's")?;
        r.wait(900)?;
        r.click(Role::Button, "Keep Task Proxy's", 1800)
    }),
    ("task-story/connect", |r| task_story(r, "/plugin/task-story/connect"), |r| {
        r.click(Role::Button, "See What Would Change", 1400)?;
        r.click_starting(Role::Link, "▸ Added to Task Story", 1600)?;
        r.click(Role::Button, "Start Syncing", 2000)
    }),
    ("github/issues", |r| github(r, "/plugin/github/issues"), |r| {
        // (Over the issues, then a label added to one in place)
        for issue in ["#12", "#18", "#21"] {
            r.move_to(Role::Label, issue)?;
            r.wait(400)?;
        }
        r.click(Role::Button, "bug ▾", 700)?;
        r.move_to(Role::ListBoxOption, "docs")?;
        r.wait(300)?;
        r.click(Role::ListBoxOption, "enhancement", 900)?;
        r.move_to(Role::Button, "bug, enhancement ▾")
    }),
    ("github/issue", |r| github(r, "/plugin/github/issues"), |r| {
        // (A row opens its issue beside the list)
        let row = r.find(Role::Label, "#12")?;
        r.move_to_node(&row)?;
        r.click_here()?;
        r.wait(1200)?;
        r.move_to(Role::TextInput, "Branch name")?;
        r.wait(500)?;
        r.move_to(Role::Button, "Create branch")?;
        r.wait(700)?;
        r.move_to(Role::Button, "Fixes #12")
    }),
    ("github/pull", |r| github(r, "/plugin/github/pull?repo=lumen-labs/beacon&number=31"), |r| {
        r.move_to(Role::Paragraph, "Files changed (2)")?;
        r.wait(500)?;
        r.move_to(Role::Link, "▾ Line 81 · priya-shah")?;
        r.wait(700)?;
        let reply = thread_reply(r)?;
        r.move_to_node(&reply)?;
        r.click_here()?;
        r.type_text("Done: 0 now means the default, 30 seconds.", 40)?;
        r.move_to(Role::Button, "Reply")
    }),
    ("github/new-pull", |r| github(r, "/plugin/github/new-pull"), |r| {
        r.type_into(Role::TextInput, "Write with AI", "Mention that bug reports name the build", 35)?;
        r.click(Role::Button, "Write with AI", 1400)?;
        r.find(Role::Button, "Clear the draft")?;
        let description = r.find_starting(Role::MultilineTextInput, "Markdown.")?;
        r.move_to_node(&description)?;
        r.wait(900)?;
        r.move_to(Role::Button, "Open pull request")
    }),
    ("github/git-controller", |r| {
        // On the branch of the demo's pull request, its file with review comments changed and nothing else
        let root = taskproxy::shell_view::open_project(&r.app).map(|p| p.path).unwrap_or_default();
        crate::demo::github_branch(std::path::Path::new(&root))?;
        crate::demo::show_github(&r.app)?;
        git_page(r)
    }, |r| {
        // (The file is shown already, the only one changed)
        r.move_to(Role::Link, "#31 Wait up to 30 seconds for a login")?;
        r.wait(700)?;
        r.move_to(Role::ToggleButton, "Modify login.rs crates/auth/src")?;
        r.wait(500)?;
        r.move_to(Role::Link, "▾ Line 81 · priya-shah")?;
        r.wait(600)?;
        let reply = thread_reply(r)?;
        r.move_to_node(&reply)
    }),
    ("github/actions", |r| github(r, "/plugin/github/actions"), |r| {
        // (A row opens its run beside the list, and Show log its failed job's log in the run's place)
        let row = r.find_starting(Role::Label, "Wait up to 30 seconds for a login #412")?;
        r.move_to_node(&row)?;
        r.click_here()?;
        r.wait(1000)?;
        r.click(Role::Button, "Show log", 1200)?;
        r.find(Role::Link, "▾ Run cargo test --workspace")?;
        r.wait(600)?;
        r.type_into(Role::TextInput, "Search the log", "login", 80)?;
        // (The log's own Search, on its field's row, not the header's)
        let field = r.find(Role::TextInput, "Search the log")?;
        let search = r.harness.all(Role::Button).into_iter().find(|b| b.label == "Search" && b.rect.min.x >= field.rect.max.x && b.rect.min.y < field.rect.max.y && b.rect.max.y > field.rect.min.y).ok_or("No Search beside the log's field")?;
        r.move_to_node(&search)?;
        r.click_here()?;
        r.wait(1000)?;
        let found = r.find_starting(Role::Paragraph, "4 lines contain 'login'")?;
        r.move_to_node(&found)
    }),
    ("tools-drawer", onboarding, |r| {
        r.open_tools(1000)?;
        for tool in ["Terminals", "Processes", "Variables", "Theme"] {
            r.click(Role::ToggleButton, tool, 1500)?;
        }
        Ok(())
    }),
    // TaskProxy.com's Fewer Steps page: a team's jobs done by hand, each in Task Proxy
    ("logs-server", logs_page, |r| {
        r.click(Role::ComboBox, "Log source", 500)?;
        r.click(Role::ListBoxOption, "forms1: application.log", 0)?;
        r.find_starting(Role::Label, "error: ")?;
        r.wait(2200)?;
        // (The saved filter: the upload errors, as they arrive)
        r.click(Role::ToggleButton, "Upload errors", 3500)?;
        r.move_to(Role::Button, "Copy Shown")?;
        r.wait(800)
    }),
    ("logs-search", logs_page, |r| {
        r.click(Role::Tab, "Search and Reports", 1200)?;
        r.type_into(Role::TextInput, "Search: words, field:value, field=value, -word", "to:dana.ortiz@acme.test", 45)?;
        r.find_starting(Role::Label, "15 entries")?;
        r.wait(1200)?;
        r.click(Role::ComboBox, "Over time", 500)?;
        r.click(Role::ListBoxOption, "By day", 1500)?;
        r.click(Role::ComboBox, "Count by", 500)?;
        r.click(Role::ListBoxOption, "Count by subject", 2500)
    }),
    ("docs-stale", |r| {
        // The deploy script the Deploy page names, changed after the page was (a second later, as git keeps times)
        let root = taskproxy::shell_view::open_project_path(&r.app).unwrap_or_default();
        let root = std::path::Path::new(&root);
        std::thread::sleep(Duration::from_millis(1100));
        let script = root.join("scripts/deploy.ps1");
        std::fs::create_dir_all(script.parent().ok_or("No scripts folder")?).map_err(|err| err.to_string())?;
        std::fs::write(&script, "param([string]$Environment = 'dev', [string]$Region = 'us-east', [string]$Token)\n./tools/publish.ps1 -Target $Environment -Region $Region -Token $Token\n").map_err(|err| err.to_string())?;
        crate::demo::commit_all(root, "Feature: Deploy to one region at a time")?;
        route(r, &format!("/{}", crate::demo::DEPLOY))?;
        r.find(Role::Button, "It's Still Right").map(|_| ())
    }, |r| {
        r.wait(2200)?;
        r.move_to(Role::Button, "Suggest an Edit")?;
        r.wait(1200)?;
        r.click(Role::Button, "It's Still Right", 2000)
    }),
    ("commit-ticket", |r| {
        crate::demo::show_teamdynamix(&r.app)?;
        git_page(r)
    }, |r| {
        r.type_into(Role::MultilineTextInput, "Commit Message", "Count item quantities in the cart total", 28)?;
        r.wait(400)?;
        r.click(Role::Button, "Tickets", 900)?;
        r.click(Role::Button, "TDX#48213 Cart total leaves out item quantities", 900)?;
        r.click(Role::ComboBox, "Once pushed, move TDX#48213 to", 500)?;
        r.click(Role::ListBoxOption, "Resolved", 900)?;
        r.click(Role::Button, "Time 48213", 1500)?;
        r.click(Role::Button, "Commit", 0)?;
        // (Committed and synced for real, with the demo's remote beside it; the ticket's note is the played plugin's)
        r.find_starting(Role::Label, "Commit and Sync successful")?;
        r.wait(1800)
    }),
    ("search-across-repos", search_across_setup, |r| {
        r.wait(900)?;
        r.click(Role::Tab, crate::repos::search::TAB, 700)?;
        r.type_into(Role::TextInput, "Find", crate::demo::OLD_API, 45)?;
        r.click(Role::Button, "Search", 2400)?;
        r.type_into(Role::TextInput, "Replace with", "api.acme.test", 45)?;
        r.click(Role::Button, "Preview Replace", 1600)?;
        r.click(Role::Link, "Changes", 1800)?;
        let replace = r.find_starting(Role::Button, "Replace in ")?;
        r.move_to_node(&replace)?;
        r.click_here()?;
        r.wait(1600)?;
        r.type_into(Role::MultilineTextInput, "Commit message", "Feature: Use the API's new address", 40)?;
        r.click(Role::Button, "Commit", 2400)
    }),
    ("search-everywhere", onboarding, |r| {
        r.click(Role::Button, "Search", 700)?;
        r.type_into(Role::TextInput, "Search the project", "deploy", 90)?;
        r.wait(1800)?;
        // (Pages and files at first; then the pages alone, then the page shown)
        r.click(Role::ToggleButton, "All Files", 2500)?;
        r.click(Role::ToggleButton, "All Pages", 2200)
    }),
    ("runbook", |r| {
        let root = taskproxy::shell_view::open_project_path(&r.app).unwrap_or_default();
        let page = std::path::Path::new(&root).join(format!(".taskproxy/pages/{}.md", crate::demo::RUNBOOK));
        std::fs::write(&page, crate::demo::RUNBOOK_PAGE).map_err(|err| err.to_string())?;
        route(r, &format!("/{}", crate::demo::RUNBOOK))?;
        r.find(Role::Button, "Start Runbook").map(|_| ())
    }, |r| {
        r.click(Role::Button, "Start Runbook", 900)?;
        r.type_into(Role::MultilineTextInput, "Notes for step 1", "Last mail sent at 9:42, none since", 35)?;
        r.click(Role::CheckBox, "Step 1 done", 700)?;
        r.click(Role::CheckBox, "Step 2 done", 700)?;
        r.click(Role::CheckBox, "Step 3 done", 700)?;
        r.click(Role::Button, "Finish Runbook", 2200)
    }),
    ("tasks", tasks_page, |r| {
        r.click(Role::ToggleButton, "Problem Search misses product codes", 1400)?;
        r.click(Role::Tab, "Who", 900)?;
        r.type_into(Role::MultilineTextInput, "Who is having this problem?", "Staff looking a product up by the code on its label.", 30)?;
        r.click(Role::Button, "Save Item", 1200)?;
        // (Its proposal chosen, then a task for the work on it)
        r.click(Role::RadioButton, "Solutions", 1000)?;
        r.click(Role::ToggleButton, "Solution Index product codes as words", 1400)?;
        r.click(Role::Button, crate::tasks::CHOOSE, 1400)?;
        r.click(Role::Button, crate::tasks::ADD_TASK, 900)?;
        r.type_into(Role::TextInput, "Name", "Split codes at their dashes", 40)?;
        r.click(Role::Button, "Add Item", 1400)?;
        // (Dragged to the top: it's the priority now)
        r.click(Role::RadioButton, "Tasks", 1000)?;
        let from = r.find(Role::ToggleButton, "Task Renew the staging certificate")?;
        let to = r.find(Role::ToggleButton, "Task Sort codes by when they apply")?;
        r.drag(&from, from.rect.center(), vec2(to.rect.center().x, to.rect.min.y + 4.0))?;
        r.wait(1800)
    }),
    ("tasks-story", tasks_page, |r| {
        r.click(Role::ToggleButton, "Problem Cart total rounds the wrong way", 1400)?;
        r.click(Role::Button, "Publish Story", 600)?;
        r.find(Role::Button, "Publish")?;
        r.wait(2200)?;
        r.click(Role::Button, "Publish", 1200)?;
        r.click(Role::Tab, "Stories", 900)?;
        r.click(Role::ToggleButton, "Story Cart total rounds the wrong way", 2400)
    }),
    // TaskProxy.com's tutorials: each page's steps, done
    ("setup", |r| {
        // (Written before the first frame: Setup checks a project once, as it opens)
        write_in_project(r, taskproxy::services::setup_checks::SETUP_FILE, r#"{ "requirements": [{ "tool": "node", "min": "22" }, { "tool": "docker" }, { "tool": "git" }] }"#)?;
        crate::demo::play_setup(&r.app);
        // (Checked again: the page checked the project as the app opened, before its file was written)
        r.shell.borrow_mut().setup.check();
        route(r, "/setup")?;
        r.find(Role::Button, "Install All")?;
        // (The first check's alert of what's missing gone from the corner)
        r.wait(6000)
    }, |r| {
        r.move_to(Role::Button, "Update Node.js")?;
        r.wait(700)?;
        r.move_to(Role::Button, "Install Docker")?;
        r.wait(700)?;
        r.click(Role::Button, "Install All", 4500)?;
        r.click(Role::Button, "Close Tools", 900)?;
        r.click(Role::Button, "Check Again", 0)?;
        r.find_starting(Role::Label, "3 of 3 ready")?;
        r.wait(1200)
    }),
    // Setup's requirements found from the project's own files (no AI), applied as checked, a configure step's script,
    // then the whole setup written as one script in the project
    ("setup-detect", |r| {
        write_in_project(r, "package.json", r#"{ "name": "shop", "engines": { "node": ">=22" }, "packageManager": "pnpm@9.15.0", "scripts": { "build": "trunk build" } }"#)?;
        write_in_project(r, ".env.example", "API_URL=http://localhost:5173\nAPI_TOKEN=\n")?;
        write_in_project(r, taskproxy::services::setup_checks::SETUP_FILE, r#"{ "requirements": [{ "tool": "node", "min": "20" }, { "tool": "git" }] }"#)?;
        crate::demo::play_setup(&r.app);
        // (Checked again: the page checked the project as the app opened, before its files were written)
        r.shell.borrow_mut().setup.check();
        route(r, "/setup")?;
        r.find(Role::Button, crate::setup::DETECT)?;
        r.wait(6000)
    }, |r| {
        r.click(Role::Button, crate::setup::DETECT, 1200)?;
        r.find(Role::Dialog, crate::setup::DETECTED_TITLE)?;
        r.wait(2400)?;
        r.click(Role::Button, "Apply", 1400)?;
        r.find_starting(Role::Label, "Requirements saved")?;
        r.move_to(Role::Button, "Run Create .env from .env.example")?;
        r.wait(1600)?;
        r.click(Role::Button, crate::setup::WRITE_SCRIPT, 900)?;
        r.find_starting(Role::Label, "Wrote PowerShell/Setup.ps1")?;
        r.wait(1800)
    }),
    ("tests", |r| {
        // (Vitest found by its config; PowerShell played, so nothing runs)
        write_in_project(r, "vitest.config.js", crate::demo::VITEST_CONFIG)?;
        crate::demo::play_tests(&r.app, true);
        trust(r)?;
        route(r, "/tests")?;
        r.find(Role::Button, crate::tests_page::FIND).map(|_| ())
    }, |r| {
        r.click(Role::Button, crate::tests_page::FIND, 1200)?;
        r.find(Role::TreeItem, "tests/checkout.test.js")?;
        r.click(Role::TreeItem, "tests/checkout.test.js", 900)?;
        r.click(Role::Button, crate::tests_page::RUN_ALL, 2600)?;
        r.click(Role::TreeItem, crate::demo::FAILING_TEST, 1400)?;
        r.find(Role::Link, "tests/checkout.test.js:9")?;
        r.click(Role::Link, "tests/checkout.test.js:9", 1800)
    }),
    ("tests-coverage", |r| {
        // (Vitest and its coverage package found; PowerShell played, so nothing runs)
        write_in_project(r, "vitest.config.js", crate::demo::VITEST_CONFIG)?;
        write_in_project(r, "package.json", crate::demo::VITEST_PACKAGE_JSON)?;
        crate::demo::play_tests(&r.app, true);
        trust(r)?;
        route(r, "/tests")?;
        r.click(Role::Button, crate::tests_page::FIND, 0)?;
        r.find(Role::TreeItem, "tests/checkout.test.js")?;
        r.click(Role::Tab, "Coverage", 0)?;
        r.find(Role::Button, crate::demo::RUN_WITH_COVERAGE).map(|_| ())
    }, |r| {
        r.click(Role::Button, crate::demo::RUN_WITH_COVERAGE, 2600)?;
        r.move_to(Role::CheckBox, crate::tests_page::SHOW_IN_FILES)?;
        r.wait(900)?;
        r.click(Role::Tab, "Files", 900)?;
        r.find_starting(Role::Row, "src/discounts.js")?;
        r.click_starting(Role::Row, "src/cart.js", 2400)
    }),
    ("dependencies", |r| {
        write_in_project(r, "package.json", crate::demo::PACKAGE_JSON)?;
        route(r, "/dependencies")
    }, |r| {
        // (The check played: npm and osv.dev are never asked)
        r.move_to(Role::Button, "Check Dependencies")?;
        r.show_click()?;
        r.shell.borrow_mut().dependencies.checking = true;
        r.wait(1600)?;
        {
            let mut shell = r.shell.borrow_mut();
            shell.dependencies.listed = Some(Ok(crate::demo::dependency_rows()));
            shell.dependencies.checking = false;
        }
        r.wait(1500)?;
        r.click(Role::ToggleButton, "Vulnerable", 1200)?;
        // (A notice's badge is a button opening the notice)
        r.click(Role::Button, DEPENDENCY_NOTICE, 2400)?;
        r.click(Role::Button, "Close", 600)
    }),
    ("triggers-add", |r| {
        trust(r)?;
        write_in_project(r, "scripts/install.ps1", "npm ci\n")?;
        write_in_project(r, "package.json", crate::demo::PACKAGE_JSON)?;
        write_in_project(r, "package-lock.json", "{\n  \"name\": \"acme-storefront\",\n  \"lockfileVersion\": 3,\n  \"packages\": {}\n}\n")?;
        route(r, "/triggers")?;
        r.find(Role::Button, "Add Trigger").map(|_| ())
    }, |r| {
        r.click(Role::Button, "Add Trigger", 900)?;
        r.type_into(Role::TextInput, "Name", "Install packages", 45)?;
        r.wait(300)?;
        r.click(Role::Button, "Choose a Script", 900)?;
        r.click(Role::TreeItem, "install.ps1", 700)?;
        r.click(Role::Button, "Choose", 700)?;
        r.click(Role::CheckBox, "pull", 700)?;
        r.click(Role::Button, "Choose a File or Folder: Only when these files changed", 900)?;
        r.click(Role::TreeItem, "package-lock.json", 700)?;
        r.click(Role::Button, "Choose", 900)?;
        // (On here already: a trigger made here starts on, so the dialog's On here is shown, and the switch it set,
        // never clicked, which turned it off)
        r.move_to(Role::CheckBox, "On here: it runs on this computer")?;
        r.wait(700)?;
        r.click(Role::Button, "Save Trigger", 1400)?;
        r.move_to(Role::Switch, "Run Install packages on this computer")?;
        r.wait(1500)
    }),
    ("servers", |r| {
        trust(r)?;
        // (ssh played through PowerShell: nothing reaches a server)
        taskproxy::os::play(&r.app).pwsh(|mut call| {
            for (pause, text) in [(500, "\x1b[2mdeploy@web1.acme.test\x1b[0m $ sudo systemctl restart web\r\n"), (900, "\x1b[32m●\x1b[0m web.service - Acme storefront\r\n     Active: \x1b[32mactive (running)\x1b[0m since just now\r\n"), (300, "Connection to web1.acme.test closed.\r\n")] {
                std::thread::sleep(Duration::from_millis(pause));
                call.print(text);
            }
            0
        });
        route(r, "/servers")?;
        r.find(Role::Button, "Add Server").map(|_| ())
    }, |r| {
        r.click(Role::Button, "Add Server", 900)?;
        r.type_into(Role::TextInput, "Name", "Web 1", 60)?;
        r.type_into(Role::TextInput, "Host", "web1.acme.test", 45)?;
        r.type_into(Role::TextInput, "User", "deploy", 60)?;
        r.click(Role::Button, "Add Command", 700)?;
        r.type_into(Role::TextInput, "Name of command 1", "Restart web", 50)?;
        r.type_into(Role::TextInput, "Command 1", "sudo systemctl restart web", 35)?;
        r.wait(400)?;
        r.click(Role::Button, "Save Server", 1400)?;
        r.click(Role::Button, "Restart web", 3000)
    }),
    ("services", |r| {
        trust(r)?;
        write_in_project(r, taskproxy::services::project_services::SERVICES_FILE, crate::demo::SERVICES_JSON)?;
        crate::demo::play_services(&r.app);
        // (Read again: the page read the project's services as the app opened, before the file was written)
        taskproxy::shell_view::testing::send_event(&r.app, "services-changed", serde_json::json!({}));
        route(r, "/services")?;
        r.find(Role::Button, "Start All").map(|_| ())
    }, |r| {
        r.wait(600)?;
        r.click(Role::Button, "Start All", 4500)?;
        // (Database, then the API once it's healthy, then Web: a check a second)
        r.find_starting(Role::Label, "3 of 3 healthy")?;
        r.wait(1200)?;
        r.click(Role::Button, "Show Web's Output", 400)?;
        // (Off Terminals as it opens, so no tooltip covers its output)
        r.move_to_point(vec2(640.0, 560.0))?;
        r.wait(2000)
    }),
    // A database on the project's SQLite file: PostgreSQL and the others can't be played, as nothing answers them
    ("databases", |r| {
        orders_db(r, false)?;
        route(r, "/databases")?;
        r.find(Role::Button, "New Connection").map(|_| ())
    }, |r| {
        r.click(Role::Button, "New Connection", 900)?;
        r.type_into(Role::TextInput, "Name", "Orders", 70)?;
        r.click(Role::ComboBox, "Kind", 500)?;
        r.click(Role::ListBoxOption, "SQLite", 900)?;
        r.move_to(Role::ComboBox, "Database file")?;
        r.wait(700)?;
        r.click(Role::Button, "Save Connection", 1200)?;
        r.click(Role::Button, "Test Orders", 0)?;
        let tested = r.find_starting(Role::Label, "Connected: ")?;
        r.move_to_node(&tested)?;
        r.wait(1200)
    }),
    ("page-query", |r| {
        orders_db(r, true)?;
        write_in_project(r, &format!(".taskproxy/pages/{}.md", crate::demo::QUERY), crate::demo::QUERY_PAGE)?;
        route(r, &format!("/{}", crate::demo::QUERY))?;
        r.find(Role::Button, "Run query: Recent orders").map(|_| ())
    }, |r| {
        r.click(Role::Button, "Run query: Recent orders", 0)?;
        r.find(Role::ColumnHeader, "total")?;
        r.wait(1500)?;
        // (Up, then down: the largest first)
        r.click(Role::ColumnHeader, "total", 700)?;
        r.click(Role::ColumnHeader, "total", 1500)
    }),
    ("vpn", |r| {
        // (A secret for the password, made up)
        call(&r.app, "patch_app_data", serde_json::json!({ "patch": { "fields": { "variables": ["github_pat|secret|", "deployToken|secret|", "vpn_password|secret|"] }, "set": { "vpn_password": "demo-vpn-password" } }, "screen": "record" }))?;
        route(r, "/vpn")?;
        r.find(Role::Button, "Import Profile").map(|_| ())
    }, |r| {
        let app = r.app.clone();
        // Imported as choosing the demo's profile in the file dialog does: the desktop's dialog never opens in a recording
        r.move_to(Role::Button, "Import Profile")?;
        r.show_click()?;
        let status = taskproxy::app::block_on(taskproxy::services::vpn::import_text(&app, crate::demo::VPN_PROFILE_NAME, crate::demo::VPN_PROFILE))?;
        taskproxy::shell_view::testing::send_event(&app, taskproxy::services::vpn::CHANGED, status);
        r.wait(1200)?;
        r.type_into(Role::TextInput, "Username", "sam.rivera@acme.test", 45)?;
        r.click(Role::ComboBox, "Password from", 500)?;
        r.click(Role::ListBoxOption, "vpn_password", 800)?;
        r.click(Role::Button, "Save Sign In", 1200)?;
        // Connecting played: the demo's server is never reached, so its state is sent as the VPN sends it
        r.move_to(Role::Button, "Connect")?;
        r.show_click()?;
        let mut status = call(&app, "vpn_status", serde_json::json!({}))?;
        status["state"] = serde_json::json!("connecting");
        taskproxy::shell_view::testing::send_event(&app, taskproxy::services::vpn::CHANGED, status.clone());
        r.wait(1400)?;
        status["state"] = serde_json::json!("connected");
        status["since"] = serde_json::json!(chrono::Utc::now().to_rfc3339());
        status["address"] = serde_json::json!("10.20.0.38/27");
        status["routes"] = serde_json::json!(["10.20.0.0/16", "172.31.0.0/16"]);
        status["everything"] = serde_json::json!(false);
        status["dns"] = serde_json::json!(["10.20.0.2"]);
        status["domains"] = serde_json::json!(["acme.internal"]);
        taskproxy::shell_view::testing::send_event(&app, taskproxy::services::vpn::CHANGED, status);
        let connected = r.find_starting(Role::Label, "Connected for ")?;
        r.move_to_node(&connected)?;
        r.wait(1200)
    }),
    ("agents", |r| with_ai(r, |r| {
        crate::demo::play_agent(&r.app, crate::demo::AGENT_STEPS);
        route(r, "/agents")?;
        r.find(Role::Button, "New Agent").map(|_| ())
    }), |r| {
        r.click(Role::Button, "New Agent", 900)?;
        r.type_into(Role::TextInput, "Name", "Release notes", 60)?;
        r.type_into(Role::MultilineTextInput, "Instructions", "Read the newest commits and the README, and sum up what changed since the last release.", 20)?;
        r.click(Role::CheckBox, "git_log", 500)?;
        r.click(Role::CheckBox, "read_file", 700)?;
        r.click(Role::Button, "Save Agent", 1200)?;
        r.click(Role::Button, "Run Release notes", 0)?;
        let running = r.find(Role::Label, "Running")?;
        r.move_to_node(&running)?;
        r.find(Role::Label, "Done")?;
        r.wait(800)?;
        r.click_starting(Role::Button, "Steps (", 1800)
    }),
    ("agents-approve", |r| with_ai(r, |r| {
        let app = r.app.clone();
        crate::demo::play_agent(&app, crate::demo::CHANGELOG_STEPS);
        write_in_project(r, ".taskproxy/agents/changelog.json", crate::demo::CHANGELOG_AGENT)?;
        // (Read again: the page listed the project's agents as the app opened, before the file was written)
        taskproxy::shell_view::testing::send_event(&app, "agent-jobs-changed", serde_json::json!({}));
        route(r, "/agents")?;
        r.find(Role::Button, "Run Changelog")?;
        call(&app, "agent_run", serde_json::json!({ "id": "changelog" }))?;
        r.find(Role::Label, "Waiting for you").map(|_| ())
    }), |r| {
        let asked = r.find_starting(Role::Label, "It wants to use write_file")?;
        r.move_to_node(&asked)?;
        r.wait(1800)?;
        r.click(Role::Button, "Approve", 0)?;
        r.find(Role::Label, "Done")?;
        r.wait(600)?;
        r.click_starting(Role::Button, "Steps (", 1800)
    }),
    ("ai-guide", |r| with_ai(r, |r| {
        route(r, "/parts")?;
        r.find(Role::Button, "Add Part").map(|_| ())
    }), |r| {
        r.open_tools(700)?;
        r.click(Role::ToggleButton, "AI", 1400)?;
        r.click(Role::Button, "Suggest the project's parts", 300)?;
        r.find(Role::Dialog, "Suggest Parts with AI")?;
        r.wait(1600)?;
        // (Left out: only what's ticked is saved)
        r.click(Role::CheckBox, "Navigation", 900)?;
        r.click(Role::Button, "Apply", 0)?;
        r.find(Role::Label, "Parts saved.")?;
        // (Tools closed once the dialog, which covers it, is done, so the list shows whole)
        r.click(Role::Button, "Close Tools", 0)?;
        r.wait(1200)
    }),
    ("ai-chats", |r| with_ai(r, |r| {
        // (Claude Code as itself, so the chat runs it as a conversation; played, `demo::play_ai`)
        let answers = r.app.data_dir()?.join("ai-answers");
        let (mut providers, _) = crate::demo::ai_settings(&answers.to_string_lossy());
        for provider in providers["providers"].as_array_mut().into_iter().flatten().filter(|p| p["id"] == "claude") {
            provider["command"] = serde_json::json!(crate::demo::CHAT_COMMAND);
        }
        call(&r.app, "ai_save_settings", serde_json::json!({ "settings": providers }))?;
        route(r, "/parts")?;
        r.open_tools(0)?;
        r.click(Role::ToggleButton, "AI", 0)?;
        r.find(Role::Button, crate::ai_chat::NEW_CHAT).map(|_| ())
    }), |r| {
        r.click(Role::Button, crate::ai_chat::NEW_CHAT, 700)?;
        r.type_into(Role::TextInput, "Name", "Cart total", 45)?;
        r.wait(500)?;
        r.click(Role::Button, "Start Chat", 900)?;
        r.click(Role::Button, "Add Files", 700)?;
        r.click(Role::TreeItem, "src", 500)?;
        r.click(Role::TreeItem, "cart.js", 600)?;
        r.click(Role::Button, "Add", 700)?;
        r.type_into(Role::MultilineTextInput, crate::ai_chat::MESSAGE_HINT, "The total is NaN for some items. Find out why and fix it.", 28)?;
        r.wait(400)?;
        r.click(Role::Button, "Send", 0)?;
        r.find(Role::Button, "Allow")?;
        r.wait(1500)?;
        r.click(Role::Button, "Allow", 0)?;
        r.find(Role::Button, "Send")?;
        r.wait(2200)
    }),
    ("parts", |r| {
        let app = r.app.clone();
        let root = trust(r)?;
        let dir = std::path::Path::new(&root);
        // The contact form's code, in two commits a second apart (git keeps times in seconds)
        write_in_project(r, "forms/contact.cfm", "<cfform action=\"contact.cfm\">\n  <cfinput name=\"message\">\n</cfform>\n")?;
        crate::demo::commit_all(dir, "Feature: The contact form")?;
        std::thread::sleep(Duration::from_millis(1100));
        write_in_project(r, "forms/contact.cfm", "<cfform action=\"contact.cfm\" enctype=\"multipart/form-data\">\n  <cfinput name=\"message\">\n  <cfinput type=\"file\" name=\"attachment\">\n</cfform>\n<cfif structKeyExists(form, \"message\")>\n  <cffile action=\"upload\" fileField=\"FILEUPLOAD\" destination=\"#uploads#\">\n</cfif>\n")?;
        write_in_project(r, "forms/contact-upload.cfc", "component {\n  function save(file) {}\n}\n")?;
        crate::demo::commit_all(dir, "Feature: Attach a file to the contact form")?;
        let parts = serde_json::json!({ "parts": [
            { "id": "contact-form", "name": "Contact form", "group": "Forms", "description": "The site's contact form: a message, and a file to attach.",
              "code": ["forms/contact.cfm", "forms/contact-upload.cfc"], "logs": "file:contact.cfm",
              "docs": [format!("/{}", crate::demo::HEALTH), format!("/{}", crate::demo::DEPLOY)],
              "tickets": [{ "name": "FORMS board", "to": "https://acme.atlassian.test/jira/software/projects/FORMS/boards/3" }],
              "scripts": [".taskproxy/scripts/deploy.ps1"] },
            { "id": "cart", "name": "Cart", "group": "Storefront", "code": ["src/cart.js", "src/discounts.js"], "docs": [format!("/{}", crate::demo::RELEASE)], "scripts": [".taskproxy/scripts/test.ps1"] }
        ] });
        write_in_project(r, ".taskproxy/parts.json", &serde_json::to_string_pretty(&parts).unwrap_or_default())?;
        // The demo's logs from the played server, read into the index as the app does when a project opens
        crate::demo::play_log_server(&app);
        write_in_project(r, taskproxy::services::logs::SETTINGS_FILE, &serde_json::to_string_pretty(&crate::demo::log_sources()).unwrap_or_default())?;
        let offset = crate::clock::now().offset().local_minus_utc() as i64 / 60;
        call(&app, "logs_index", serde_json::json!({ "offset": offset }))?;
        route(r, "/parts")?;
        r.find(Role::Button, "Open Contact form").map(|_| ())
    }, |r| {
        r.click(Role::Button, "Open Contact form", 600)?;
        r.find(Role::Heading, "Contact form")?;
        // (Its errors once the index answers)
        for _ in 0..600 {
            if r.harness.all(Role::Label).iter().any(|n| n.label.ends_with(" errors")) {
                break;
            }
            r.wait(17)?;
        }
        r.wait(1500)?;
        r.move_to(Role::Button, "Open in Files")?;
        r.wait(1500)?;
        r.click(Role::Button, "Open in Logs", 2500)
    }),
    ("files-language", |r| {
        let app = r.app.clone();
        // The JavaScript pack installed, and its server played on a computer of its own (PowerShell kept for terminals)
        let data = app.data_dir()?.join("languages");
        std::fs::create_dir_all(&data).map_err(|e| e.to_string())?;
        std::fs::write(data.join("javascript.json"), crate::demo::language_pack().to_string()).map_err(|e| e.to_string())?;
        let played = taskproxy::os::play(&app);
        played.pwsh(|_| 0);
        crate::demo::play_language_server(&played);
        // (The installed packs read again from this app's data folder, as removing one does)
        call(&app, "language_remove", serde_json::json!({ "id": "none" }))?;
        files_on(r, "src/cart.js")?;
        r.find(Role::Button, "Trust and Start").map(|_| ())
    }, |r| {
        r.wait(800)?;
        r.click(Role::Button, "Trust and Start", 700)?;
        r.click(Role::Button, "Trust", 0)?;
        r.find_starting(Role::RadioButton, "Problems (1)")?;
        r.wait(1500)?;
        // (The problem chosen: the editor goes to it)
        r.click_starting(Role::ToggleButton, "4:31", 1800)
    }),
    ("keymap", |r| {
        // (Start With One Job put away, as once a first job is chosen, so the tab has the page)
        let id = taskproxy::shell_view::open_project(&r.app).map(|p| p.id).unwrap_or_default();
        call(&r.app, "patch_project_data", serde_json::json!({ "id": id, "patch": { "set": { "_startHereDone": true } }, "screen": "record" }))?;
        route(r, "/")?;
        r.click(Role::Tab, "Keymap", 900)
    }, |r| {
        r.click(Role::ComboBox, "Ready-made set", 500)?;
        r.click(Role::ListBoxOption, "JetBrains", 700)?;
        r.click(Role::Button, "Use This Set", 1200)?;
        r.type_into(Role::TextInput, "Find an action or key", "Files", 70)?;
        r.wait(700)?;
        // Replace's Ctrl+R pressed as Ctrl+F, which Find has
        r.click(Role::Button, "Ctrl+R", 500)?;
        r.press(fabric_ui::Key::F, CTRL, 600)?;
        // (Done is in the table's last column, out of view to the right until the wheel, turned sideways over the
        // row, scrolls the table's columns there)
        let row = r.find_starting(Role::Row, "Replace")?;
        let table = r.find(Role::Table, "Keyboard shortcuts")?;
        r.move_to_point(vec2(row.rect.min.x + 120.0, row.rect.center().y))?;
        for _ in 0..30 {
            if r.harness.query(Role::Button, "Done").is_some_and(|n| n.rect.min.x > table.rect.min.x && n.rect.max.x < table.rect.max.x - 24.0) {
                break;
            }
            r.frame(UiInput { wheel: vec2(-60.0, 0.0), ..Default::default() })?;
            r.wait(40)?;
        }
        r.wait(300)?;
        r.click(Role::Button, "Done", 0)?;
        r.find(Role::AlertDialog, "Key Already Used")?;
        r.wait(1800)?;
        r.click(Role::Button, "Swap", 900)?;
        // (Scrolled back to the actions' names, to show which has which key now: over the row, where it was)
        r.move_to_point(vec2(row.rect.min.x + 120.0, row.rect.center().y))?;
        for _ in 0..30 {
            r.frame(UiInput { wheel: vec2(60.0, 0.0), ..Default::default() })?;
            r.wait(30)?;
        }
        r.wait(1200)
    }),
    ("page-request", |r| {
        let app = r.app.clone();
        trust(r)?;
        write_in_project(r, &format!(".taskproxy/pages/{}.md", crate::demo::ORDERS), crate::demo::ORDERS_PAGE)?;
        let played = taskproxy::os::play(&app);
        played.pwsh(|_| 0);
        played.reply("https://dev.api.acme.test/orders?status=open&limit=3", taskproxy::os::HttpReply { status: 200, headers: vec![(String::from("Content-Type"), String::from("application/json"))], body: crate::demo::ORDERS_JSON.as_bytes().to_vec() });
        route(r, &format!("/{}", crate::demo::ORDERS))?;
        r.find(Role::Button, "Send request: Recent orders").map(|_| ())
    }, |r| {
        r.wait(600)?;
        r.click(Role::Button, "Send request: Recent orders", 0)?;
        let status = r.find_starting(Role::Label, "200 OK")?;
        r.move_to_node(&status)?;
        r.wait(1500)?;
        r.move_to(Role::RadioButton, "Tree")?;
        r.wait(1500)
    }),
    ("team-notifications", |r| {
        // The webhook's address a project value, and the webhook played: nothing reaches Slack
        let app = r.app.clone();
        let hook = "https://hooks.slack.com/services/T0ACME/B0STORE/demo";
        let id = taskproxy::shell_view::open_project(&app).map(|p| p.id).unwrap_or_default();
        // (Start With One Job put away, as once a first job is chosen, so the tab has the page)
        call(&app, "patch_project_data", serde_json::json!({ "id": id, "patch": { "set": { "slack_hook": hook, "_startHereDone": true } }, "screen": "record" }))?;
        taskproxy::os::play(&app).pwsh(|_| 0).reply(hook, taskproxy::os::HttpReply { status: 200, ..Default::default() });
        route(r, "/")?;
        r.click(Role::Tab, "Team Notifications", 900)
    }, |r| {
        r.click(Role::Switch, "Send from this computer", 600)?;
        r.click(Role::ComboBox, "Service", 500)?;
        r.click(Role::ListBoxOption, "Slack", 600)?;
        r.click(Role::ComboBox, "Webhook address (a variable)", 500)?;
        r.click(Role::ListBoxOption, "slack_hook", 700)?;
        r.click(Role::Switch, "Commits pushed", 400)?;
        r.click(Role::Switch, "Scripts failing", 600)?;
        r.click(Role::Button, "Send a Test", 0)?;
        r.find_starting(Role::Label, "Sent. Look for it")?;
        r.wait(1400)?;
        r.click(Role::Button, "Messages", 900)?;
        r.type_into(Role::MultilineTextInput, "Commit pushed", ":rocket: ", 60)?;
        r.click(Role::Button, "Add {branch} to Commit pushed", 500)?;
        r.click(Role::Button, "Add {message} to Commit pushed", 900)?;
        r.click(Role::Button, "Save Messages", 0)?;
        r.find(Role::Label, "The messages' wording is saved.")?;
        let saved = r.scroll_into_view(Role::Label, "The messages' wording is saved.")?;
        r.move_to_node(&saved)?;
        r.wait(600)
    }),
    ("jira/start-timer", |r| {
        crate::demo::show_jira_with(&r.app, true)?;
        route(r, "/plugin/jira/issue?key=ATL-142")
    }, |r| {
        r.click(Role::Button, "Start Timer", 900)?;
        // (The header's timer running on the issue)
        let timer = r.find_starting(Role::Button, "ATL-142 0:")?;
        r.move_to_node(&timer)?;
        r.wait(3500)?;
        r.click(Role::Button, "Stop the ticket's timer", 900)?;
        r.move_to(Role::TextInput, "Minutes")?;
        r.click_here()?;
        r.press(fabric_ui::Key::A, CTRL, 100)?;
        r.type_text("25", 90)?;
        r.type_into(Role::MultilineTextInput, "What was done", "Added the CI status column to the dashboard", 30)?;
        // (On unless turned off: shown, not clicked)
        r.move_to(Role::CheckBox, "Lower the remaining estimate")?;
        r.wait(900)?;
        // (Logged by the played plugin; said in the corner's alert)
        r.click(Role::Button, "Log Time", 2200)
    }),
    ("logs-add-source", |r| {
        let root = taskproxy::shell_view::open_project_path(&r.app).unwrap_or_default();
        crate::demo::make_app_logs(std::path::Path::new(&root))?;
        route(r, "/logs")?;
        r.find(Role::Button, "Add Log Source").map(|_| ())
    }, |r| {
        r.click(Role::Button, "Add Log Source", 900)?;
        r.type_into(Role::TextInput, "Name", "Web app", 60)?;
        r.click(Role::RadioButton, "A folder's newest file", 900)?;
        r.click(Role::Button, "Choose a Log Folder", 900)?;
        r.click(Role::TreeItem, "logs", 700)?;
        r.click(Role::Button, "Choose", 900)?;
        r.click(Role::ToggleButton, "*.log", 700)?;
        r.click(Role::ComboBox, "Format", 500)?;
        r.click(Role::ListBoxOption, "JSON lines", 700)?;
        r.click(Role::CheckBox, "Index for searches and reports", 900)?;
        r.click(Role::Button, "Save Source", 1500)?;
        // (Its lines shown, once chosen)
        r.click(Role::ComboBox, "Log source", 500)?;
        r.click(Role::ListBoxOption, "Web app", 1800)
    }),
    ("git-maintenance", |r| {
        let root = taskproxy::shell_view::open_project_path(&r.app).unwrap_or_default();
        crate::demo::make_large_history(std::path::Path::new(&root))?;
        git_page(r)
    }, |r| {
        r.click(Role::Tab, "Maintenance", 1200)?;
        r.find_starting(Role::CheckBox, "assets/promo-video.mp4")?;
        r.wait(900)?;
        r.click_starting(Role::CheckBox, "assets/promo-video.mp4", 900)?;
        r.click(Role::Button, "Remove from History", 900)?;
        r.find(Role::AlertDialog, "Remove from History")?;
        // (Stopped on the question: nothing is rewritten)
        r.move_to(Role::Button, "Remove")?;
        r.wait(600)
    }),
    ("git-secrets", |r| {
        // A made-up token in a deploy script, put together here so this file holds nothing shaped like a key
        let token = format!("{}{}_{}", "gh", "p", "DemoOnly0Storefront1Deploy2Token3abc");
        write_in_project(r, "scripts/deploy.ps1", &format!("$token = '{token}'\nInvoke-RestMethod -Uri $api -Headers @{{ Authorization = \"Bearer $token\" }}\n"))?;
        git_page(r)
    }, |r| {
        r.click(Role::Tab, "Secrets", 900)?;
        r.click(Role::Button, "Check Now", 0)?;
        r.find(Role::Label, "scripts/deploy.ps1:1  a GitHub token")?;
        r.wait(1500)?;
        r.click(Role::Button, "Use a Variable", 900)?;
        r.find(Role::Label, "$token = '$env:TOKEN'")?;
        r.wait(1200)?;
        // (Stopped before Replace: the file is left as it was)
        r.move_to(Role::Button, "Replace")?;
        r.wait(900)
    }),
    ("git-release", |r| {
        // The storefront's first pages released as v2.3.0, so the draft is of the discounts since
        let root = taskproxy::shell_view::open_project_path(&r.app).unwrap_or_default();
        let repo = git2::Repository::open(&root).map_err(|err| err.to_string())?;
        let first = repo.revparse_single("main").and_then(|o| o.peel_to_commit()).map_err(|err| err.to_string())?;
        repo.tag_lightweight("v2.3.0", first.as_object(), false).map_err(|err| err.to_string())?;
        git_page(r)
    }, |r| {
        r.click(Role::Tab, "Release", 900)?;
        r.find(Role::TextInput, "Version")?;
        r.wait(2200)?;
        r.click(Role::CheckBox, "A section of CHANGELOG.md, above the releases before", 700)?;
        r.click(Role::CheckBox, "The tag v2.4.0 on the commit checked out, the notes its message", 700)?;
        // (Stopped before Save Release: nothing is written)
        r.move_to(Role::Button, "Save Release")?;
        r.wait(900)
    }),
];

/// The narrated videos, by the name of the file each writes:
/// what's set up before, and what's recorded, with captions.
pub const VIDEOS: &[(&str, Loop, Loop)] = &[
    ("git-commit-sync", git_page, |r| {
        r.caption("Every changed file is listed, with its changes beside it", 2200)?;
        r.click(Role::ToggleButton, "Modify README.md", 1400)?;
        r.caption("Use the arrow keys to step through the files", 0)?;
        r.press(fabric_ui::Key::Down, fabric_ui::Modifiers::NONE, 1200)?;
        r.press(fabric_ui::Key::Down, fabric_ui::Modifiers::NONE, 1600)?;
        r.caption("Leave a file out of this commit with Exclude", 0)?;
        r.click(Role::ComboBox, "Include src/nav.json", 400)?;
        r.click(Role::ListBoxOption, "Exclude", 1500)?;
        r.caption("Write a message, then Commit", 0)?;
        r.type_into(Role::MultilineTextInput, "Commit Message", "Apply cart discounts\nFeature: Discounts lower the cart total\nBug: Quantities were left out of the total", 28)?;
        r.wait(500)?;
        r.caption("With Sync after commit on, your commit is pulled and pushed straight away", 0)?;
        r.move_to(Role::Switch, "Sync after commit")?;
        r.wait(1500)?;
        r.click(Role::Button, "Commit", 0)?;
        // (Committed and synced for real, with the demo's remote beside it)
        r.find(Role::Label, "Files to Commit: 0 of 1")?;
        r.wait(1500)?;
        r.caption("Committed and synced. Only the excluded file is left", 3000)
    }),
    ("page-script-environment", onboarding, |r| {
        r.caption("Team pages hold the steps, and the scripts that do them", 2400)?;
        let run = r.scroll_into_view(Role::Button, RUN)?;
        r.move_to_point(run.rect.center() + vec2(0.0, 40.0))?;
        r.caption("This script uses the apiBaseUrl variable", 2200)?;
        r.caption("Open the Variables tab of Tools to choose an environment", 0)?;
        r.open_tools(900)?;
        r.click(Role::ToggleButton, "Variables", 1500)?;
        r.click(Role::Tab, "Project", 600)?;
        r.click(Role::ComboBox, "Environment:", 500)?;
        r.click(Role::ListBoxOption, "staging", 0)?;
        r.caption("Switching to staging changes every value at once", 2600)?;
        // (Its own close button, since the open panel lies over the header's Tools)
        r.click(Role::Button, "Close Tools", 1200)?;
        r.caption("Run the script from the page", 0)?;
        r.click(Role::Button, RUN, 1000)?;
        r.caption("Task Proxy shows what will run, with secrets masked, before it runs", 2400)?;
        r.click(Role::Button, "Trust Project & Run", 2500)?;
        r.caption("The script ran with the staging address", 3000)
    }),
    ("script-prompt", |r| {
        route(r, "/files")?;
        r.find(Role::TreeItem, ".taskproxy").map(|_| ())
    }, |r| {
        r.caption("Open any PowerShell script of your project in Files", 2200)?;
        r.click(Role::TreeItem, ".taskproxy", 300)?;
        r.click(Role::TreeItem, "scripts", 300)?;
        r.click(Role::TreeItem, "deploy.ps1", 0)?;
        r.find(Role::TextInput, "Environment")?;
        r.wait(800)?;
        r.caption("Each parameter gets its own input", 0)?;
        r.type_into(Role::TextInput, "Environment", "staging", 70)?;
        r.click(Role::CheckBox, "SkipBuild", 1200)?;
        r.caption("Run it, then open the Terminals tab of Tools", 0)?;
        r.move_to(Role::Button, "Run")?;
        r.show_click()?;
        r.wait(600)?;
        // (Played: nothing runs)
        let app = r.app.clone();
        let terminal = ".taskproxy/scripts/deploy.ps1";
        let (project, run) = r.play(&app, terminal, "./.taskproxy/scripts/deploy.ps1 -Environment staging -SkipBuild", &[(300, "Deploy the current branch to staging? [y/N]: ")], None)?;
        r.wait(1500)?;
        r.caption("When a script asks a question, click the terminal and type your answer", 0)?;
        r.click(Role::Terminal, "Terminal output", 600)?;
        r.wait(200)?;
        // (The answer and Enter played as the terminal shows them: the run is played, so nothing takes keys)
        r.play_more(&app, (&project, run), terminal, &[(0, "y")], None)?;
        r.wait(500)?;
        let mut rest: Vec<(u64, &str)> = vec![(0, "\r\n\x1b[36mDeploying to staging\x1b[0m\r\n"), (500, "Uploading build 1.4.3 ")];
        rest.extend(std::iter::repeat_n((120, "\x1b[32m█\x1b[0m"), 12));
        rest.extend([(0, " done\r\n"), (0, "\x1b[32m✔ Published to https://staging.acme.test\x1b[0m\r\n")]);
        r.play_more(&app, (&project, run), terminal, &rest, Some(0))?;
        r.wait(2000)?;
        r.caption("Colors and progress bars show just as they do in your own terminal", 3000)
    }),
    ("build-a-page", |r| route(r, "/nav-manager"), |r| {
        r.caption("Add a page to the project's navigation", 0)?;
        r.click(Role::Button, "Add Page", 900)?;
        r.caption("Name it, pick an icon, and save", 0)?;
        r.move_to(Role::TextInput, "Name")?;
        r.click_here()?;
        r.press(fabric_ui::Key::A, CTRL, 100)?;
        r.type_text("Database Reset", 60)?;
        r.wait(400)?;
        r.type_into(Role::TextInput, "Search / Filter Icons", "database", 70)?;
        r.wait(1500)?;
        r.click_starting(Role::Button, "database", 800)?;
        let save = page_save(r)?;
        r.move_to_node(&save)?;
        r.click_here()?;
        r.wait(1500)?;
        r.caption("Open the new page and add content", 0)?;
        r.click(Role::ToggleButton, "Database Reset", 1800)?;
        r.caption("Click the header to give the page a title", 0)?;
        r.click(Role::Button, "Edit Title", 700)?;
        r.type_into(Role::TextInput, "Page Title", "Database Reset", 60)?;
        r.click(Role::Button, "Done", 900)?;
        r.caption("Add segments for headings and steps", 0)?;
        r.click(Role::Button, "Add", 900)?;
        r.click(Role::RadioButton, "H3", 300)?;
        r.type_into(Role::TextInput, "Heading text", "Reset your local database", 22)?;
        r.wait(700)?;
        r.click(Role::Button, "Edit segment", 900)?;
        // (The Add under the segments: the one above them puts the steps before their heading, 2026-12-21)
        let last = r.harness.all(Role::Button).iter().filter(|n| n.label == "Add").count().saturating_sub(1);
        let add = r.scroll_into_view_nth(Role::Button, "Add", last)?;
        r.move_to_node(&add)?;
        r.click_here()?;
        r.wait(900)?;
        r.caption("Write steps in markdown. A pwsh block becomes a script with a Run button", 0)?;
        r.type_into(Role::MultilineTextInput, "Segment content", "Drops and reseeds the local database. Your data is lost.\n\n```pwsh\n$ErrorActionPreference = 'Stop'\n$databaseName = 'acme_dev'\nif (-not (Get-Command npm -ErrorAction SilentlyContinue)) { throw 'npm was not found. Install Node.js first.' }\nnpm run db:reset -- --database $databaseName\nif ($LASTEXITCODE -ne 0) { throw \"The reset failed with exit code $LASTEXITCODE.\" }\n```", 22)?;
        r.wait(700)?;
        let edit = r.harness.all(Role::Button).into_iter().filter(|n| n.label == "Edit segment").nth(1).ok_or("No second segment")?;
        r.move_to_node(&edit)?;
        r.click_here()?;
        r.wait(1200)?;
        r.caption("Save, and commit the page to share it with your team", 0)?;
        let save = page_save(r)?;
        r.move_to_node(&save)?;
        r.click_here()?;
        r.wait(2500)?;
        r.caption("", 0)
    }),
];

/// The loop or video `--only` names, none when it isn't given, or why it names none that would be recorded: a name
/// given empty, or no loop's, or a video's without `--videos` (2026-12-09: a name mistyped recorded nothing and said
/// the media was updated, and an empty one recorded everything).
fn only_of(args: &[String], videos: bool) -> Result<Option<&str>, String> {
    if !args.iter().any(|a| a == "--only") {
        return Ok(None);
    }
    let Some(name) = arg(args, "--only").map(str::trim).filter(|name| !name.is_empty() && !name.starts_with("--")) else {
        return Err(String::from("--only needs the name of a loop or video."));
    };
    let is_video = VIDEOS.iter().any(|video| video.0 == name);
    if LOOPS.iter().any(|l| l.0 == name) || (videos && is_video) {
        return Ok(Some(name));
    }
    if is_video {
        return Err(format!("{name} is a video, which is recorded only with --videos."));
    }
    Err(format!("No loop or video is named {name}."))
}

/// What's said last when some weren't recorded, among the many that were, and how to record only those.
fn not_recorded(failed: &[&str]) -> Option<String> {
    let each: Vec<String> = failed.iter().map(|name| format!("./PowerShell/screenshots.ps1 -Only {name}")).collect();
    (!failed.is_empty()).then(|| format!("Not recorded: {}. The rest are. Once what stopped it is fixed, record only what's missing:\n  {}", failed.join(", "), each.join("\n  ")))
}

pub fn run(args: &[String]) -> i32 {
    let Some(folder) = arg(args, "--record").map(std::path::PathBuf::from) else {
        eprintln!("--record needs a folder to write the loops to.");
        return 2;
    };
    let videos = arg(args, "--videos").map(std::path::PathBuf::from);
    let only = match only_of(args, videos.is_some()) {
        Ok(only) => only,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("No runtime for the recordings: {err}");
            return 1;
        }
    };
    taskproxy::app::set_runtime(runtime.handle().clone());
    let mut failed = Vec::new();
    // Loops into --record's folder, videos into --videos' (each only when it's given)
    let lists = [(Some(&folder), LOOPS, (400, 1200)), (videos.as_ref(), VIDEOS, (0, 600))];
    for (into, list, held) in lists {
        let Some(into) = into else { continue };
        for (name, setup, action) in list {
            if only.is_some_and(|o| *name != o) {
                continue;
            }
            // (Each in a demo of its own, as it was before anything was done to it)
            let result = demo(&runtime).and_then(|demo| {
                let _entered = runtime.enter();
                let mut r = Recorder::new(&demo.app)?;
                setup(&mut r)?;
                r.record_held(into, name, held, action)
            });
            match result {
                Ok(()) => println!("Recorded {name}"),
                Err(err) => {
                    failed.push(*name);
                    eprintln!("{name} wasn't recorded: {err}");
                }
            }
        }
    }
    if let Some(said) = not_recorded(&failed) {
        eprintln!("{said}");
    }
    i32::from(!failed.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loops_are_encoded_as_the_web_captures_were_and_the_pointer_moves_as_a_hand() {
        let args = fabric_recorder::ffmpeg_args("out.mp4", loop_video(), false);
        assert!(args.windows(2).any(|w| w[0] == "-s" && w[1] == "1440x900"));
        assert!(args.windows(2).any(|w| w[0] == "-crf" && w[1] == "24"));
        assert_eq!(args.last().map(String::as_str), Some("file:out.mp4"));
        let (a, b) = (vec2(0.0, 0.0), vec2(100.0, 50.0));
        assert_eq!((eased(a, b, 0.0), eased(a, b, 1.0), eased(a, b, 0.5)), (a, b, vec2(50.0, 25.0)));
        assert!(eased(a, b, 0.1).x < 10.0);
        let mut names: Vec<&str> = LOOPS.iter().chain(VIDEOS).map(|l| l.0).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), LOOPS.len() + VIDEOS.len());
    }

    /// `--only` names a loop or video that's recorded, and says why not of a name mistyped, a video's without
    /// `--videos`, or none.
    #[test]
    fn only_names_a_loop_or_video_that_is_recorded() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let (a_loop, a_video) = (LOOPS[0].0, VIDEOS[0].0);
        assert_eq!(only_of(&args(&["--record", "out"]), false), Ok(None));
        assert_eq!(only_of(&args(&["--record", "out", "--only", a_loop]), false), Ok(Some(a_loop)));
        assert_eq!(only_of(&args(&["--record", "out", "--videos", "v", "--only", a_video]), true), Ok(Some(a_video)));
        assert_eq!(only_of(&args(&["--record", "out", "--only", a_video]), false), Err(format!("{a_video} is a video, which is recorded only with --videos.")));
        assert_eq!(only_of(&args(&["--record", "out", "--only", "dependancies"]), false), Err(String::from("No loop or video is named dependancies.")));
        for empty in [&["--record", "out", "--only", " "][..], &["--record", "out", "--only"], &["--only", "--record", "out"]] {
            assert_eq!(only_of(&args(empty), false), Err(String::from("--only needs the name of a loop or video.")), "{empty:?}");
        }
    }

    /// A widget past the edge of the scroll area it's in is known to be out of sight until it's scrolled to.
    #[test]
    fn a_widget_scrolled_out_of_sight_is_known() {
        let mut h = Harness::new(|ui| {
            ui.scroll_area("list", 200.0, |ui| {
                ui.button("First");
                ui.add_space(400.0);
                ui.button("Last");
            });
        });
        h.set_size(vec2(300.0, 600.0)).steps(2);
        let hidden = |h: &Harness, label: &str| hidden_by_scrolling(h.tree(), h.get(Role::Button, label).id);
        assert!(!hidden(&h, "First") && hidden(&h, "Last"), "{}", h.tree().dump());
        h.scroll_at(vec2(100.0, 100.0), vec2(0.0, -2000.0)).steps(3);
        assert!(hidden(&h, "First") && !hidden(&h, "Last"), "{}", h.tree().dump());
    }

    /// A button under one that floats over it isn't reached, though it's in sight, and one clear of it is.
    #[test]
    fn a_widget_covered_by_another_is_not_reached() {
        let mut h = Harness::new(|ui| {
            ui.button("Save");
            ui.add_space(100.0);
            ui.button("Cancel");
            ui.label("Saved just now");
            ui.floating_area("help", Rect::from_min_size(vec2(0.0, 0.0), vec2(200.0, 60.0)), |ui| ui.button("Help"));
        });
        h.set_size(vec2(400.0, 400.0)).steps(2);
        let mut to = |role: Role, label: &str| {
            let node = h.get(role, label);
            h.hover_at(node.rect.center());
            reached(&mut h, &node, node.rect.center())
        };
        assert_eq!(to(Role::Button, "Cancel"), Ok(()));
        assert_eq!(to(Role::Label, "Saved just now"), Ok(()));
        assert_eq!(to(Role::Button, "Save"), Err(String::from("Button \"Save\" can't be pointed at: Button \"Help\" is over it.")));
    }

    /// A widget looked for again is found where it is now, whatever was added above it, and one that's gone isn't.
    #[test]
    fn a_widget_that_moved_or_went_is_known() {
        let mut h = Harness::new_state(|ui, shown: &mut (bool, bool)| {
            if shown.0 {
                ui.button("Notice");
            }
            if shown.1 {
                ui.button("Save");
            }
        }, (false, true));
        h.set_size(vec2(400.0, 400.0)).step();
        let save = h.get(Role::Button, "Save");
        h.state_mut().0 = true;
        h.step();
        let now = drawn_now(h.tree(), &save).unwrap();
        assert!(now.label == "Save" && now.rect.min.y > save.rect.min.y, "{now:?}");
        h.state_mut().1 = false;
        h.step();
        assert!(drawn_now(h.tree(), &save).is_none_or(|n| n.label != "Save"));
    }

    /// A dialog opened from inside a scroll area is drawn over it, so its buttons aren't hidden by it.
    #[test]
    fn a_dialog_opened_from_a_scroll_area_is_in_sight() {
        let mut h = Harness::new(|ui| {
            ui.scroll_area("page", 60.0, |ui| {
                let mut open = true;
                crate::layout::DialogForm::new("Choose a File", &[crate::widgets::Action::new("Choose", "primary")]).show(ui, &mut open, |ui| {
                    ui.add_space(200.0);
                });
            });
        });
        h.set_size(vec2(600.0, 600.0)).steps(3);
        let choose = h.get(Role::Button, "Choose");
        assert!(choose.rect.min.y > 60.0, "past the scroll area's edge");
        assert!(!hidden_by_scrolling(h.tree(), choose.id), "{}", h.tree().dump());
    }

    /// The Dependencies loop's notice is a button on the Vulnerable list, and opens the notice (2026-12-09: the
    /// badges became buttons and the loop, looking for a label, failed the website's media).
    #[test]
    fn the_dependencies_loops_notice_opens_from_its_button() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let demo = demo(&runtime).unwrap();
        let _entered = runtime.enter();
        let shell = Rc::new(RefCell::new(Shell::new(demo.app.clone(), Arc::new(|| {}))));
        let drawn = shell.clone();
        let size = vec2(W as f32, H as f32);
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        harness.set_size(size);
        shell.borrow_mut().go("/dependencies");
        shell.borrow_mut().dependencies.listed = Some(Ok(crate::demo::dependency_rows()));
        harness.steps(3);
        harness.click(Role::ToggleButton, "Vulnerable").steps(3);
        harness.click(Role::Button, DEPENDENCY_NOTICE).steps(3);
        let all = harness.tree().dump();
        assert!(all.contains("Command injection in lodash's template"), "{all}");
    }

    /// The Git Controller's Repo list shows the workspace's repos (2027-01-01: the window follows a project opened
    /// elsewhere to its page, which left the loop on Settings and failed the website's media).
    #[test]
    fn the_git_repos_loop_shows_the_workspaces_repos() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let demo = demo(&runtime).unwrap();
        let _entered = runtime.enter();
        let shell = Rc::new(RefCell::new(Shell::new(demo.app.clone(), Arc::new(|| {}))));
        let drawn = shell.clone();
        let size = vec2(W as f32, H as f32);
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        harness.set_size(size).steps(2);
        open_workspace(&demo.app).unwrap();
        harness.step();
        shell.borrow_mut().go("/git-controller");
        let started = std::time::Instant::now();
        while harness.query(Role::ComboBox, "Repo").is_none() {
            assert!(started.elapsed() < Duration::from_secs(60), "{}", harness.tree().dump());
            std::thread::sleep(Duration::from_millis(5));
            harness.step();
        }
        harness.click(Role::ComboBox, "Repo").steps(2);
        for repo in ["storefront", "ui-kit"] {
            assert!(harness.query(Role::ListBoxOption, repo).is_some(), "{repo}: {}", harness.tree().dump());
        }
    }

    #[test]
    fn what_wasnt_recorded_is_said_with_how_to_record_it() {
        assert_eq!(not_recorded(&[]), None);
        let said = not_recorded(&["git-repos", "jira/issue"]).unwrap();
        assert!(said.starts_with("Not recorded: git-repos, jira/issue.") && said.ends_with("-Only git-repos\n  ./PowerShell/screenshots.ps1 -Only jira/issue"), "{said}");
    }

    /// The Tests loop's demo: Vitest's played list finds the storefront's tests, and its played run fails the discount
    /// test, whose line the loop opens in Files.
    #[test]
    fn the_tests_loops_demo_lists_and_runs_the_storefronts_tests() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let demo = demo(&runtime).unwrap();
        let _entered = runtime.enter();
        let root = taskproxy::shell_view::open_project_path(&demo.app).unwrap();
        std::fs::write(std::path::Path::new(&root).join("vitest.config.js"), crate::demo::VITEST_CONFIG).unwrap();
        crate::demo::play_tests(&demo.app, false);
        let call = |name: &str, args: serde_json::Value| runtime.block_on(taskproxy::commands::from_window(&demo.app, crate::host::WINDOW, name, taskproxy::commands::Args::new(args).unwrap()));
        call("patch_app_data", serde_json::json!({ "patch": { "set": { "app-trusted-projects": [root] } }, "screen": "test" })).unwrap();
        std::fs::write(std::path::Path::new(&root).join("package.json"), crate::demo::VITEST_PACKAGE_JSON).unwrap();
        let shell = Rc::new(RefCell::new(Shell::new(demo.app.clone(), Arc::new(|| {}))));
        shell.borrow_mut().go("/tests");
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().screen_ui(ui));
        harness.set_size(vec2(1000.0, 1400.0));
        let until = |h: &mut Harness, what: &str, done: &dyn Fn(&Harness) -> bool| {
            let started = std::time::Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        until(&mut harness, "shown", &|h| h.query(Role::Button, crate::tests_page::FIND).is_some());
        harness.click(Role::Button, crate::tests_page::FIND);
        until(&mut harness, "found", &|h| h.query(Role::TreeItem, "tests/checkout.test.js").is_some());
        harness.click(Role::TreeItem, "tests/checkout.test.js");
        crate::ui::settle(&mut harness);
        harness.click(Role::Button, crate::tests_page::RUN_ALL);
        until(&mut harness, "ran", &|h| h.tree().dump().contains("1 passed, 1 failed, 0 skipped."));
        harness.click(Role::TreeItem, crate::demo::FAILING_TEST);
        until(&mut harness, "its failure", &|h| h.query(Role::Link, "tests/checkout.test.js:9").is_some());
        // The coverage loop's: Vitest's run with coverage lists the storefront's files, and one opens in Files
        harness.click(Role::Tab, "Coverage");
        until(&mut harness, "ready", &|h| h.query(Role::Button, crate::demo::RUN_WITH_COVERAGE).is_some_and(|b| !b.disabled));
        harness.click(Role::Button, crate::demo::RUN_WITH_COVERAGE);
        harness.click(Role::Tab, "Files");
        let row = |h: &Harness, start: &str| h.all(Role::Row).into_iter().find(|r| r.label.starts_with(start));
        until(&mut harness, "covered", &|h| row(h, "src/discounts.js").is_some() && row(h, "src/cart.js").is_some());
        assert!(row(&harness, "src/cart.js").unwrap().label.contains("Vitest 4 1 0 100.0%"), "{}", harness.tree().dump());
        let at = row(&harness, "src/cart.js").unwrap().rect.center();
        harness.click_at(at);
        crate::ui::settle(&mut harness);
        assert_eq!(shell.borrow().native_page, Some(crate::shell::NativePage::Files));
        // Its lines coloured: covered, and the discount's line partly
        let tones = |shell: &Shell| shell.files.tabs.iter().find(|t| t.path == "src/cart.js").and_then(|t| t.editor.as_ref()).map(|e| e.line_tones().iter().map(|(l, t)| (*l, *t)).collect::<Vec<_>>()).unwrap_or_default();
        until(&mut harness, "coloured", &|_| !tones(&shell.borrow()).is_empty());
        use fabric_ui::widgets::LineTone::{Success, Warning};
        assert_eq!(tones(&shell.borrow()), vec![(0, Success), (1, Success), (2, Success), (3, Success), (5, Warning)]);
    }
}
