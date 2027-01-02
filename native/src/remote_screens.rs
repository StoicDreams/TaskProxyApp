//! Remote screens (the Native UI Plan's Phase 5): the app's own window, run here for a remote browser and shown in
//! it by the remote viewer TaskProxy.com serves (the TaskProxy website's `remote-view/`). Each screen is a `Shell` on a thread of its own, on the browser's app context
//! (`AppCtx::for_browser`), so what it does and reads is what the browser may: its commands run at the browser's
//! level and its values come with secrets hidden. Its frames go to the browser as FabricUI's remote frames
//! (`fabric_ui::remote`), each made when the browser asks for the next (`frame`), so a slow connection gets fewer
//! frames, never a backlog. What the browser does comes back as input events (`input`), in the order they happened.
//!
//! On a screen's thread, `is_remote` is true: sound plays and websites show on the computer only, and the desktop's
//! own controls (updates) are left out.

use fabric_ui::remote::{FrameEncoder, web_key};
use fabric_ui::{Context, InputEvent, InputQueue, Modifiers, Rect, Ui, UiInput, Vec2, vec2};
use serde_json::Value;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::{AppCtx, BoxFuture, BrowserAsk};
use taskproxy::remote::screens::{ScreenFrame, Screens};

thread_local! {
    static REMOTE: Cell<bool> = const { Cell::new(false) };
}

/// How many remote screens are open here now (browsers' and other computers'), for the screen saver.
static OPEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many screens other computers and browsers have open here now.
pub fn open_count() -> usize {
    OPEN.load(Ordering::SeqCst)
}

/// Counts a screen open while it's held.
struct Counted;

impl Counted {
    fn new() -> Counted {
        OPEN.fetch_add(1, Ordering::SeqCst);
        Counted
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Whether this thread draws a remote browser's screen.
pub fn is_remote() -> bool {
    REMOTE.with(Cell::get)
}

/// Marks this thread as drawing a remote browser's screen, for another module's tests.
#[cfg(test)]
pub fn testing_mark_remote() {
    REMOTE.with(|r| r.set(true));
}

/// In a remote browser's screen, sound would play on the computer: says so in `note`, and true, there.
pub fn sound_refused(note: &mut Option<String>) -> bool {
    if is_remote() {
        *note = Some(String::from("Sound and video play on the computer only. Open the file there to play it."));
    }
    is_remote()
}

/// How long a frame request waits for something new before it's answered with nothing.
const POLL_WAIT: Duration = Duration::from_secs(20);
/// A screen nobody asked a frame of for this long is closed.
const IDLE: Duration = Duration::from_secs(60);
/// The most a screen draws a second while something animates.
const FRAME: Duration = Duration::from_millis(33);
/// The most a browser's paste gives a screen, in bytes: more is cut (at a character's start).
const MOST_PASTED: usize = 1024 * 1024;

/// `text`, cut to at most `most` bytes at a character's start.
fn cut_to(text: &str, most: usize) -> &str {
    if text.len() <= most {
        return text;
    }
    let end = (0..=most).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0);
    &text[..end]
}

/// Where a frame request's answer goes.
type Reply = tokio::sync::oneshot::Sender<Result<ScreenFrame, String>>;

enum Message {
    Input(Value),
    Frame(u64, Reply),
    Wake,
    Close,
}

/// The app's remote screens.
pub struct NativeScreens {
    app: AppCtx,
    next: AtomicU64,
    /// Each open screen's way in, let go of when its thread ends (closed, or nobody asked a frame for `IDLE`).
    screens: Arc<Mutex<HashMap<u64, Sender<Message>>>>,
}

impl NativeScreens {
    pub fn new(app: AppCtx) -> NativeScreens {
        NativeScreens { app, next: AtomicU64::new(1), screens: Arc::default() }
    }

    fn send(&self, id: u64, message: Message) -> Result<(), String> {
        let screens = self.screens.lock().map_err(|_| String::from("The screens are unavailable."))?;
        let sender = screens.get(&id).ok_or_else(|| String::from("That screen isn't open."))?;
        sender.send(message).map_err(|_| String::from("That screen closed."))
    }
}

impl Screens for NativeScreens {
    fn frame_version(&self) -> u8 {
        fabric_ui::remote::VERSION
    }


    fn open(&self, app: AppCtx, size: [f32; 2], pixels_per_point: f32) -> Result<u64, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = channel();
        let wake = {
            let sender = sender.clone();
            Arc::new(move || {
                let _ = sender.send(Message::Wake);
            }) as Arc<dyn Fn() + Send + Sync>
        };
        let runtime = tokio::runtime::Handle::try_current().ok();
        let desktop = self.app.clone();
        // (Held before the thread starts, so a screen ending at once is still let go of)
        let mut open = self.screens.lock().map_err(|_| String::from("The screens are unavailable."))?;
        let screens = self.screens.clone();
        std::thread::Builder::new()
            .name(format!("remote screen {id}"))
            .spawn(move || {
                let _entered = runtime.as_ref().map(|r| r.enter());
                let _open = Counted::new();
                REMOTE.with(|r| r.set(true));
                run(app, size, pixels_per_point, receiver, wake);
                if let Ok(mut screens) = screens.lock() {
                    screens.remove(&id);
                }
                taskproxy::remote::screens::closed(&desktop, id);
            })
            .map_err(|err| format!("The screen couldn't start: {err}"))?;
        open.insert(id, sender);
        Ok(id)
    }

    fn input(&self, id: u64, input: Value) -> Result<(), String> {
        self.send(id, Message::Input(input))
    }

    fn frame(&self, id: u64, since: u64) -> BoxFuture<'_, Result<ScreenFrame, String>> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let sent = self.send(id, Message::Frame(since, reply));
        Box::pin(async move {
            sent?;
            answer.await.map_err(|_| String::from("That screen closed."))?
        })
    }

    fn close(&self, id: u64) {
        let _ = self.send(id, Message::Close);
        if let Ok(mut screens) = self.screens.lock() {
            screens.remove(&id);
        }
    }
}

/// One screen's state on its thread.
struct Screen {
    ctx: Context,
    queue: InputQueue,
    held: UiInput,
    size: [f32; 2],
    encoder: FrameEncoder,
    /// The last frame sent's number, and whether a frame drawn since differs from it.
    seq: u64,
    changed: bool,
    started: Instant,
    /// Draw again then (something animates, or waits to be tried).
    again: Option<Instant>,
    out: Option<fabric_ui::FrameOutput>,
}

/// The browser's input events (the viewer's `input`): `{size, ppp, events: [...]}`, each event `{t, ...}` with its
/// modifiers as `m` (1 Shift, 2 Ctrl, 4 Alt, 8 Meta).
fn apply_input(s: &mut Screen, input: &Value) {
    apply(&mut s.queue, &mut s.held, &mut s.ctx, &mut s.size, input);
}

fn apply(queue: &mut InputQueue, held: &mut UiInput, ctx: &mut Context, size: &mut [f32; 2], input: &Value) {
    if let (Some(w), Some(h)) = (input["size"][0].as_f64(), input["size"][1].as_f64())
        && w > 0.0
        && h > 0.0
        && w < 16_384.0
        && h < 16_384.0
    {
        *size = [w as f32, h as f32];
    }
    if let Some(ppp) = input["ppp"].as_f64().filter(|p| *p > 0.0 && *p <= 8.0) {
        ctx.set_pixels_per_point(ppp as f32);
    }
    let point = |e: &Value| match (e["x"].as_f64(), e["y"].as_f64()) {
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Some(vec2(x as f32, y as f32)),
        _ => None,
    };
    for e in input["events"].as_array().into_iter().flatten().take(512) {
        let m = e["m"].as_u64().unwrap_or(0);
        let (ctrl, meta) = (m & 2 != 0, m & 8 != 0);
        let modifiers = Modifiers { shift: m & 1 != 0, command: ctrl || meta, alt: m & 4 != 0, ctrl };
        held.modifiers = modifiers;
        match e["t"].as_str().unwrap_or_default() {
            "move" => held.pointer = point(e),
            "leave" => held.pointer = None,
            "button" => {
                let at = point(e);
                if at.is_some() {
                    held.pointer = at;
                }
                match e["b"].as_u64() {
                    Some(0) => queue.button(true, e["down"].as_bool().unwrap_or(false), modifiers, at),
                    Some(2) => queue.button(false, e["down"].as_bool().unwrap_or(false), modifiers, at),
                    _ => queue.other_press(),
                }
            }
            "wheel" => {
                let (dx, dy) = (e["dx"].as_f64().unwrap_or(0.0) as f32, e["dy"].as_f64().unwrap_or(0.0) as f32);
                if dx.is_finite() && dy.is_finite() {
                    queue.wheel(vec2(dx, dy), modifiers, point(e));
                }
            }
            "key" => {
                if let Some(key) = e["key"].as_str().and_then(web_key) {
                    if e["repeat"].as_bool().unwrap_or(false) {
                        queue.key_repeat(key, modifiers);
                    } else {
                        queue.key(key, modifiers);
                    }
                }
            }
            "text" => {
                if let Some(text) = e["text"].as_str().filter(|t| !t.is_empty()) {
                    queue.text(text.chars().take(4096).collect(), modifiers);
                }
            }
            "paste" => {
                if let Some(text) = e["text"].as_str() {
                    queue.push(InputEvent::Paste(cut_to(text, MOST_PASTED).to_string()));
                }
            }
            "blur" => {
                for primary in [true, false] {
                    queue.button(primary, false, modifiers, None);
                }
            }
            _ => {}
        }
    }
}

impl Screen {
    fn new(size: [f32; 2], pixels_per_point: f32) -> Screen {
        let mut ctx = Context::new();
        // The system's fonts, as the window has them (a test's screen draws with the bundled ones only: the same on
        // every computer)
        ctx.fonts.set_system_fonts(!cfg!(test));
        ctx.set_pixels_per_point(pixels_per_point);
        Screen {
            ctx,
            queue: InputQueue::new(),
            held: UiInput::default(),
            size,
            encoder: FrameEncoder::new(),
            seq: 0,
            changed: true,
            started: Instant::now(),
            again: None,
            out: None,
        }
    }

    /// Draws a frame of `ui` with what waits, noting when the next is due: true when that's at once, as input waits
    /// for a frame of its own, or this one had some (`crate::ui::had_input`).
    fn draw(&mut self, ui: &mut dyn FnMut(&mut Ui, Vec2)) -> bool {
        self.held.time = self.started.elapsed().as_secs_f64();
        let input = self.queue.take(&mut self.held);
        let at_once = crate::ui::had_input(&input) || self.queue.has_events();
        let size = vec2(self.size[0], self.size[1]);
        let mut out = self.ctx.run(input, Rect::from_min_size(Vec2::ZERO, size), |u| ui(u, size));
        self.held.end_frame();
        let now = Instant::now();
        self.again = if at_once {
            Some(now)
        } else if out.needs_repaint {
            Some(now + FRAME)
        } else {
            out.repaint_delay().map(|wait| now + wait)
        };
        // A link opened or text copied in a frame the browser never had goes with the next
        if let Some(unsent) = self.out.take() {
            out.open_url = out.open_url.or(unsent.open_url);
            out.copied_text = out.copied_text.or(unsent.copied_text);
        }
        self.out = Some(out);
        self.changed = true;
        at_once
    }

    /// Draws until what was done shows whole, so the browser gets that and not the frames on the way, for no longer
    /// than a few frames' time: the rest goes on after what else the browser asks.
    fn draw_settled(&mut self, ui: &mut dyn FnMut(&mut Ui, Vec2)) {
        let by = Instant::now() + FRAME * 3;
        while self.draw(ui) && Instant::now() < by {}
    }

    /// Draws once more in a frame's time: what a service answered is taken in by the part showing it, which may be
    /// drawn after another that shows it too.
    fn draw_again_soon(&mut self) {
        let soon = Instant::now() + FRAME;
        self.again = Some(self.again.map_or(soon, |again| again.min(soon)));
    }

    /// The next frame for a browser that has every one up to `since`: the frame's bytes (all of it when the browser
    /// has another than the last sent), and what the screen asked of the browser. None while nothing is new.
    fn next(&mut self, since: u64, asks: Vec<BrowserAsk>) -> Option<ScreenFrame> {
        if since != self.seq {
            // The browser missed a frame (or is new): it gets everything again
            self.encoder = FrameEncoder::new();
            self.changed = true;
        }
        let ppp = self.ctx.pixels_per_point();
        let frame = match (&self.out, self.changed) {
            (Some(out), true) => self.encoder.encode(out, &mut self.ctx.fonts, self.size, ppp),
            _ => None,
        };
        // (One sent may not hold every picture drawn: the next ask gets more of them, or nothing once all have gone)
        self.changed = frame.is_some();
        // (Said once: not again with a later frame, or this one sent whole again)
        if let Some(out) = &mut self.out {
            out.open_url = None;
            out.copied_text = None;
        }
        if frame.is_none() && asks.is_empty() {
            return None;
        }
        self.seq += 1;
        Some(ScreenFrame { seq: self.seq, frame, asks })
    }
}

fn run(app: AppCtx, size: [f32; 2], pixels_per_point: f32, receiver: Receiver<Message>, wake: Arc<dyn Fn() + Send + Sync>) {
    let mut s = Screen::new(size, pixels_per_point);
    let mut shell = crate::shell::Shell::new(app.clone(), wake);
    shell.open_remote();
    let mut ui = |ui: &mut Ui, size: Vec2| shell.window_ui(ui, size);
    s.draw(&mut ui);
    // The request waiting for a frame: the frame the browser has, where the answer goes, and when to answer anyway
    let mut waiting: Option<(u64, Reply, Instant)> = None;
    let mut asked = Instant::now();
    loop {
        // Wait for what the browser does, a frame asked for, the screen woken, or the next frame it wants
        let now = Instant::now();
        let mut until = now + Duration::from_secs(1);
        if let Some(again) = s.again {
            until = until.min(again.max(now));
        }
        if let Some((_, _, by)) = &waiting {
            until = until.min(*by);
        }
        let (mut dirty, mut woken) = (false, false);
        match receiver.recv_timeout(until.saturating_duration_since(now)) {
            Ok(Message::Input(input)) => {
                apply_input(&mut s, &input);
                dirty = true;
            }
            Ok(Message::Frame(since, reply)) => {
                asked = Instant::now();
                // A request answered by a newer one: the older says nothing new
                if let Some((seq, old, _)) = waiting.take() {
                    let _ = old.send(Ok(ScreenFrame { seq, frame: None, asks: Vec::new() }));
                }
                waiting = Some((since, reply, Instant::now() + POLL_WAIT));
            }
            Ok(Message::Wake) => woken = true,
            Ok(Message::Close) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        // Everything waiting is taken in before drawing
        while let Ok(message) = receiver.try_recv() {
            match message {
                Message::Input(input) => {
                    apply_input(&mut s, &input);
                    dirty = true;
                }
                Message::Wake => woken = true,
                Message::Frame(since, reply) => {
                    asked = Instant::now();
                    if let Some((seq, old, _)) = waiting.take() {
                        let _ = old.send(Ok(ScreenFrame { seq, frame: None, asks: Vec::new() }));
                    }
                    waiting = Some((since, reply, Instant::now() + POLL_WAIT));
                }
                Message::Close => return,
            }
        }
        if dirty || woken || s.again.is_some_and(|again| again <= Instant::now()) {
            s.draw_settled(&mut ui);
            if woken {
                s.draw_again_soon();
            }
        }
        if let Some((since, reply, by)) = waiting.take() {
            match s.next(since, app.take_browser_asks()) {
                Some(frame) => {
                    let _ = reply.send(Ok(frame));
                }
                None if by <= Instant::now() => {
                    let _ = reply.send(Ok(ScreenFrame { seq: s.seq, frame: None, asks: Vec::new() }));
                }
                None => waiting = Some((since, reply, by)),
            }
        }
        if waiting.is_none() && asked.elapsed() > IDLE {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::remote::FrameDecoder;
    use serde_json::json;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_browsers_screen_sends_frames_that_draw_back_and_takes_its_input() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let screens = NativeScreens::new(app.clone());
        let id = screens.open(app.for_browser("phone"), [900.0, 700.0], 1.0).unwrap();
        // The first frame: everything, the atlas whole
        let first = screens.frame(id, 0).await.unwrap();
        assert_eq!(first.seq, 1);
        // (Counted while open, for the screen saver: other tests' screens may be open too)
        assert!(open_count() >= 1);
        let mut decoder = FrameDecoder::new();
        {
            let d = decoder.decode(first.frame.as_deref().unwrap()).unwrap();
            assert!(d.output.quads.len() > 10, "the window drawn");
            assert!(d.atlas_updates.first().is_some_and(|u| u.is_whole()));
            assert_eq!(d.state.size, [900.0, 700.0]);
        }
        // What the browser does reaches it: a larger window draws a larger frame
        screens.input(id, json!({ "size": [1200, 800], "events": [{ "t": "move", "x": 300, "y": 300 }] })).unwrap();
        let second = screens.frame(id, 1).await.unwrap();
        assert_eq!(second.seq, 2);
        assert_eq!(decoder.decode(second.frame.as_deref().unwrap()).unwrap().state.size, [1200.0, 800.0]);
        // A browser that missed a frame gets all of it again
        screens.input(id, json!({ "events": [{ "t": "move", "x": 310, "y": 300 }] })).unwrap();
        let again = screens.frame(id, 0).await.unwrap();
        let d = FrameDecoder::new().decode(again.frame.as_deref().unwrap()).map(|d| d.atlas_updates.first().is_some_and(|u| u.is_whole())).unwrap();
        assert!(d, "the atlas whole again");
        screens.close(id);
        assert!(screens.input(id, json!({})).is_err());
    }

    /// A screen over a button that counts its presses, with the count shown above it, and the button's middle.
    fn counting(count: &mut u32) -> impl FnMut(&mut Ui, Vec2) {
        move |ui, _| {
            ui.label(&format!("Pressed {count}"));
            if ui.button("Press").clicked() {
                *count += 1;
            }
        }
    }

    fn shows(s: &Screen, label: &str) -> bool {
        s.out.as_ref().is_some_and(|out| out.access.find_label(label).is_some())
    }

    /// Clicks sent together, and what they changed above the button that took them, are in the frame the browser gets
    /// (2026-12-29: a choice made in a browser didn't show until something else was clicked).
    #[test]
    fn what_a_click_changes_shows_without_another() {
        let mut s = Screen::new([300.0, 200.0], 1.0);
        let mut count = 0;
        let mut ui = counting(&mut count);
        s.draw_settled(&mut ui);
        assert!(shows(&s, "Pressed 0"));
        assert!(s.next(0, Vec::new()).is_some());
        let at = s.out.as_ref().unwrap().access.find_label("Press").unwrap().rect.center();
        let button = |down: bool| json!({ "t": "button", "b": 0, "down": down, "x": at.x, "y": at.y });
        apply_input(&mut s, &json!({ "events": [button(true), button(false), button(true), button(false), { "t": "leave" }] }));
        // (A finger lifted leaves with its tap, which still clicks. Each draw_settled stops after a few frames' time on a slow computer, asking to go on at once)
        s.draw_settled(&mut ui);
        while s.again.is_some_and(|again| again <= Instant::now()) {
            s.draw_settled(&mut ui);
        }
        assert!(shows(&s, "Pressed 2"), "{}", s.out.as_ref().unwrap().access.dump());
        assert!(s.next(1, Vec::new()).is_some_and(|f| f.frame.is_some()));
    }

    /// A frame asked for in a while is due that long after the frame that asked, however long the screen has been open
    /// (2026-12-29: counted from its start, it was always due, so the screen drew without pause).
    #[test]
    fn a_frame_asked_for_later_waits() {
        let mut s = Screen::new([300.0, 200.0], 1.0);
        s.started = Instant::now().checked_sub(Duration::from_secs(900)).unwrap_or(s.started);
        let began = Instant::now();
        assert!(!s.draw(&mut |ui, _| ui.ctx().request_repaint_after(600.0)));
        assert!(s.again.is_some_and(|again| again >= began + Duration::from_secs(600)));
        // Woken by a service, it draws once more soon
        s.draw_again_soon();
        assert!(s.again.is_some_and(|again| again <= Instant::now() + FRAME));
    }

    /// A link opened in a frame drawn over before the browser asked for one still opens there, once.
    #[test]
    fn a_link_opened_reaches_the_browser_once() {
        let mut s = Screen::new([300.0, 200.0], 1.0);
        let mut ui = |ui: &mut Ui, _: Vec2| {
            ui.label("Text");
        };
        s.draw(&mut ui);
        s.out.as_mut().unwrap().open_url = Some(String::from("https://example.com"));
        s.draw(&mut ui);
        let mut decoder = FrameDecoder::new();
        let first = s.next(0, Vec::new()).unwrap();
        assert_eq!(decoder.decode(&first.frame.unwrap()).unwrap().state.open_url.as_deref(), Some("https://example.com"));
        // (Sent whole again, as to a browser that missed it)
        let again = s.next(0, Vec::new()).unwrap();
        assert_eq!(FrameDecoder::new().decode(&again.frame.unwrap()).unwrap().state.open_url, None);
    }

    /// A screen that ended by itself (nobody asked for its frames) stayed in the list of open screens for good.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_screen_that_ends_is_let_go_of() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let screens = NativeScreens::new(app.clone());
        let id = screens.open(app.for_browser("phone"), [600.0, 400.0], 1.0).unwrap();
        // (Ended on its own thread, as one nobody polls ends, not through `close`)
        screens.send(id, Message::Close).unwrap();
        let started = Instant::now();
        while screens.screens.lock().unwrap().contains_key(&id) {
            assert!(started.elapsed() < Duration::from_secs(60), "still listed");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[test]
    fn sound_plays_on_the_computer_only_from_its_own_window() {
        let mut note = None;
        assert!(!sound_refused(&mut note), "the computer's own window plays it");
        assert_eq!(note, None);
        // On a remote browser's screen's thread, Play says where it plays instead
        std::thread::spawn(|| {
            REMOTE.with(|r| r.set(true));
            let mut note = None;
            assert!(sound_refused(&mut note));
            assert!(note.is_some_and(|n| n.contains("on the computer only")));
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_browsers_input_events_become_the_uis() {
        let mut queue = InputQueue::new();
        let mut held = UiInput::default();
        let mut ctx = Context::new();
        ctx.fonts.set_system_fonts(false);
        let mut size = [10.0, 10.0];
        apply(&mut queue, &mut held, &mut ctx, &mut size, &json!({ "size": [640, 480], "ppp": 2, "events": [
            { "t": "button", "b": 0, "down": true, "x": 5, "y": 6 },
            { "t": "button", "b": 0, "down": false, "x": 5, "y": 6 },
            { "t": "key", "key": "a", "m": 2 },
            { "t": "text", "text": "é" },
            { "t": "paste", "text": "pasted" },
        ] }));
        assert_eq!((size, ctx.pixels_per_point()), ([640.0, 480.0], 2.0));
        let mut events = Vec::new();
        let mut clicks = 0;
        while queue.has_events() {
            let frame = queue.take(&mut held);
            clicks += usize::from(frame.primary.pressed);
            events.extend(frame.events);
        }
        assert_eq!(clicks, 1);
        assert_eq!(held.pointer, Some(vec2(5.0, 6.0)));
        assert!(events.contains(&InputEvent::Key(fabric_ui::Key::A)));
        assert!(events.contains(&InputEvent::Text(String::from("é"))));
        assert!(events.contains(&InputEvent::Paste(String::from("pasted"))));
    }

    /// A browser's paste is cut to `MOST_PASTED` bytes, at a character's start, so a huge one can't fill the screen's
    /// memory.
    #[test]
    fn a_browsers_paste_is_cut_to_a_most() {
        assert_eq!(cut_to("héllo", 2), "h", "never inside a character");
        assert_eq!(cut_to("héllo", 3), "hé");
        assert_eq!(cut_to("short", 99), "short");
        let mut queue = InputQueue::new();
        let mut held = UiInput::default();
        let mut ctx = Context::new();
        ctx.fonts.set_system_fonts(false);
        let mut size = [10.0, 10.0];
        let huge = "é".repeat(MOST_PASTED);
        apply(&mut queue, &mut held, &mut ctx, &mut size, &json!({ "events": [{ "t": "paste", "text": huge }] }));
        let mut pasted = Vec::new();
        while queue.has_events() {
            pasted.extend(queue.take(&mut held).events.into_iter().filter_map(|e| if let InputEvent::Paste(text) = e { Some(text) } else { None }));
        }
        assert_eq!(pasted.len(), 1);
        assert_eq!(pasted[0].len(), MOST_PASTED);
    }
}
