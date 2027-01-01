//! Another computer's screen (Computer to Computer), at `/computer/{desktopId}`: that computer's own window, shown
//! here as TaskProxy.com's remote viewer shows it in a browser. Its frames come from `remote_screen_frame` (sent on
//! through `peer_request`), each read with FabricUI's `remote::FrameDecoder` and drawn into an image by an
//! `OffscreenRenderer` on a thread of its own, then shown on the page. What's done on the image goes back as
//! `remote_screen_input`, one batch at a time, in the viewer's form (keys named by `remote::to_web_key`). Links and
//! copied text it asks for are opened and copied here, only web and mail links.
//!
//! It shows only what that computer lets this one do there: its screen runs at the level it gave this computer.

use fabric_ui::remote::{FrameDecoder, to_web_key};
use fabric_ui::{FrameOutput, InputEvent, Modifiers, Ui, UiInput, Vec2, vec2};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// Draws a decoded frame into RGBA pixels `size_px` big.
pub trait Painter: Send {
    fn paint(&mut self, updates: &[fabric_ui::AtlasUpdate], output: &FrameOutput, size_px: [u32; 2], ppp: f32) -> Result<Vec<u8>, String>;
}

/// The GPU, through an offscreen renderer made on the drawing thread when the first frame comes (in a test, Fabric
/// UI's renderer on the CPU, so no GPU is needed).
#[derive(Default)]
struct Offscreen(Option<Box<dyn fabric_ui::FrameRenderer + Send>>);

/// A renderer `size_px` big: the GPU's, or in a test the CPU's.
fn renderer(size_px: [u32; 2]) -> Result<Box<dyn fabric_ui::FrameRenderer + Send>, String> {
    #[cfg(test)]
    return Ok(Box::new(fabric_ui::SoftwareRenderer::new(size_px, fabric_ui::ImageFormat::Rgba8)));
    #[cfg(not(test))]
    fabric_ui::OffscreenRenderer::headless(size_px, fabric_ui::ImageFormat::Rgba8)
        .map(|made| Box::new(made) as Box<dyn fabric_ui::FrameRenderer + Send>)
        .map_err(|err| format!("The other computer's screen can't be drawn here: {err}"))
}

impl Painter for Offscreen {
    fn paint(&mut self, updates: &[fabric_ui::AtlasUpdate], output: &FrameOutput, size_px: [u32; 2], ppp: f32) -> Result<Vec<u8>, String> {
        if self.0.is_none() {
            self.0 = Some(renderer(size_px)?);
        }
        let renderer = self.0.as_mut().ok_or_else(|| String::from("No renderer."))?;
        renderer.set_size(size_px);
        renderer.render_with_updates(updates, output, ppp, fabric_ui::Color::BLACK).map(<[u8]>::to_vec).map_err(|err| err.to_string())
    }
}

/// A frame drawn: its pixels, and its size in points.
struct Picture {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    points: [f32; 2],
}

/// How many frames in a row that can't be drawn end the asking for more: each failure asks for a whole frame again, so
/// one that always fails (2026-12-09) asked for whole frames as fast as the network carried them, for as long as the
/// screen was open.
const BAD_FRAMES_TO_STOP: u32 = 3;

/// What the drawing thread hands the page.
#[derive(Default)]
struct Shared {
    picture: Option<Picture>,
    note: Option<String>,
    /// Why a link or copy the other computer asked for couldn't be done here, kept until closed (a frame drawn clears
    /// `note`, and the same answer brings one).
    asked: Option<String>,
    frames: u64,
}

/// The viewer's modifiers: 1 Shift, 2 Ctrl, 4 Alt, 8 Meta.
pub fn modifiers(m: Modifiers) -> u8 {
    u8::from(m.shift) | (u8::from(m.ctrl) << 1) | (u8::from(m.alt) << 2) | (u8::from(m.command && !m.ctrl) << 3)
}

/// The viewer's input events for this frame's input over the screen shown at `origin`, scaled by `scale` (shown
/// points to the other screen's points): the pointer when it moved, buttons, the wheel, and while `keys`, keys and
/// typed text. `last` is the pointer as last sent.
pub fn events(input: &UiInput, origin: Vec2, scale: f32, keys: bool, last: &mut Option<Vec2>) -> Vec<Value> {
    let m = modifiers(input.modifiers);
    let mut out = Vec::new();
    let at = input.pointer.map(|p| (p - origin) * (1.0 / scale));
    if at != *last {
        match at {
            Some(p) => out.push(json!({ "t": "move", "x": p.x, "y": p.y, "m": m })),
            None => out.push(json!({ "t": "leave", "m": m })),
        }
        *last = at;
    }
    if let Some(p) = at {
        for (button, state) in [(0, &input.primary), (2, &input.secondary)] {
            if state.pressed {
                out.push(json!({ "t": "button", "b": button, "down": true, "x": p.x, "y": p.y, "m": m }));
            }
            if state.released {
                out.push(json!({ "t": "button", "b": button, "down": false, "x": p.x, "y": p.y, "m": m }));
            }
        }
        if input.wheel != Vec2::ZERO {
            out.push(json!({ "t": "wheel", "dx": -input.wheel.x / scale, "dy": -input.wheel.y / scale, "x": p.x, "y": p.y, "m": m }));
        }
    }
    if keys {
        for (index, event) in input.events.iter().enumerate() {
            match event {
                InputEvent::Key(key) => out.push(json!({ "t": "key", "key": to_web_key(*key), "repeat": input.key_repeats.contains(&index), "m": m })),
                InputEvent::Text(text) => out.push(json!({ "t": "text", "text": text, "m": m })),
                InputEvent::Paste(text) => out.push(json!({ "t": "paste", "text": text, "m": m })),
                _ => {}
            }
        }
    }
    out
}

/// The most pixels a side of another computer's frame is drawn with (its frames are made for a screen).
const MOST_SIDE: u32 = 16384;

/// The pixels a frame `points` big at `ppp` is drawn with, or why it isn't: a size the other computer sent that no
/// screen has (too big, or not a number) would ask the renderer for more memory than there is.
pub fn frame_pixels(points: [f32; 2], ppp: f32) -> Result<[u32; 2], String> {
    let side = |p: f32| (p * ppp).round().max(1.0);
    let (w, h) = (side(points[0]), side(points[1]));
    if !points.iter().all(|p| p.is_finite()) || !ppp.is_finite() || w > MOST_SIDE as f32 || h > MOST_SIDE as f32 {
        return Err(String::from("A frame from the other computer was too big to draw here."));
    }
    Ok([w as u32, h as u32])
}

/// Only web and mail links are opened from another computer's screen.
pub fn opens(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

/// Sends a command on to the computer `peer`.
async fn ask(app: &AppCtx, peer: &str, cmd: &str, args: Value) -> Result<Value, String> {
    let args = Args::new(json!({ "peer": peer, "cmd": cmd, "args": args }))?;
    taskproxy::commands::from_window(app, crate::host::WINDOW, "peer_request", args).await
}

/// The page showing another computer's screen.
pub struct PeerScreen {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub desktop_id: String,
    pub name: String,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    input: Option<UnboundedSender<Value>>,
    texture: Option<(fabric_ui::TextureId, [f32; 2])>,
    /// Frees the frame's texture in the context it was loaded in, once the screen shown closes or this goes.
    freer: Option<fabric_ui::ImageFreer>,
    last_pointer: Option<Vec2>,
    /// The size and pixels per point the screen was opened at, or last sent.
    sent: Option<([f32; 2], f32)>,
    /// Shift+Escape gave the keys back here while its screen still has focus.
    released: bool,
    /// Its screen has focus here, as of the last frame drawn: only then are the links it opens opened here and the
    /// text it copies copied here, as someone working on it asked. Otherwise that computer could open pages and
    /// fill this one's clipboard whenever it liked.
    focused: Arc<AtomicBool>,
    /// Makes what draws frames, on the drawing thread (the GPU, or a test's).
    pub painter: fn() -> Box<dyn Painter>,
}

impl Drop for PeerScreen {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.let_go_of_frame();
    }
}

impl PeerScreen {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> PeerScreen {
        PeerScreen {
            app,
            wake,
            desktop_id: String::new(),
            name: String::new(),
            shared: Arc::default(),
            stop: Arc::new(AtomicBool::new(false)),
            input: None,
            texture: None,
            freer: None,
            last_pointer: None,
            sent: None,
            released: false,
            focused: Arc::new(AtomicBool::new(false)),
            painter: || Box::new(Offscreen::default()),
        }
    }

    /// The route of a computer's screen.
    pub fn path(desktop_id: &str) -> String {
        format!("/computer/{desktop_id}")
    }

    /// The computer a route shows, when it's a computer's screen.
    pub fn parse(path: &str) -> Option<&str> {
        path.strip_prefix("/computer/").filter(|id| !id.is_empty() && !id.contains('/'))
    }

    /// Shows the computer `desktop_id`'s screen, ending the one shown before.
    pub fn open(&mut self, desktop_id: &str, name: &str) {
        if self.desktop_id == desktop_id && !self.stop.load(Ordering::SeqCst) && self.sent.is_some() {
            return;
        }
        self.close();
        self.desktop_id = desktop_id.to_string();
        self.name = name.to_string();
    }

    /// Ends the screen shown: the drawing thread closes it on the other computer.
    pub fn close(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.stop = Arc::new(AtomicBool::new(false));
        self.shared = Arc::default();
        self.input = None;
        self.sent = None;
        self.last_pointer = None;
        self.released = false;
        self.focused = Arc::new(AtomicBool::new(false));
        // (Its last frame goes with it: kept, it showed under the next computer's name until that one's first frame)
        self.let_go_of_frame();
    }

    /// Frees the frame shown, which no longer shows.
    fn let_go_of_frame(&mut self) {
        if let (Some((texture, _)), Some(freer)) = (self.texture.take(), &self.freer) {
            freer.free(texture);
        }
    }

    /// Opens the screen on the other computer `size` points big, and starts asking for its frames.
    fn start(&mut self, size: [f32; 2], ppp: f32) {
        self.sent = Some((size, ppp));
        let (app, peer, shared, stop, wake, painter, focused) = (self.app.clone(), self.desktop_id.clone(), self.shared.clone(), self.stop.clone(), self.wake.clone(), self.painter, self.focused.clone());
        let (sender, mut receiver) = unbounded_channel::<Value>();
        self.input = Some(sender);
        let note = {
            let (shared, wake) = (shared.clone(), wake.clone());
            move |text: String| {
                if let Ok(mut s) = shared.lock() {
                    s.note = Some(text);
                }
                wake();
            }
        };
        let asked = {
            let (shared, wake) = (shared.clone(), wake.clone());
            move |text: String| {
                if let Ok(mut s) = shared.lock() {
                    s.asked = Some(text);
                }
                wake();
            }
        };
        let spawned = std::thread::Builder::new().name(String::from("another computer's screen")).spawn(move || {
            let opened = taskproxy::app::block_on(ask(&app, &peer, "remote_screen_open", json!({ "width": size[0], "height": size[1], "pixelsPerPoint": ppp })));
            let id = match opened {
                Ok(opened) if opened["frames"].as_u64() == Some(u64::from(fabric_ui::remote::VERSION)) => opened["id"].clone(),
                Ok(_) => return note(String::from("The other computer's Task Proxy draws its screens in another version. Update both to the same version.")),
                Err(err) => return note(err),
            };
            // What's done here goes in order, one batch at a time, as a browser sends it
            {
                let (app, peer, id, stop) = (app.clone(), peer.clone(), id.clone(), stop.clone());
                taskproxy::app::spawn(async move {
                    while let Some(input) = receiver.recv().await {
                        if stop.load(Ordering::SeqCst) {
                            break;
                        }
                        let _ = ask(&app, &peer, "remote_screen_input", json!({ "id": id, "input": input })).await;
                    }
                });
            }
            let mut decoder = FrameDecoder::new();
            let mut painter = painter();
            let mut since = 0u64;
            let mut bad_in_a_row = 0u32;
            while !stop.load(Ordering::SeqCst) {
                let answer = match taskproxy::app::block_on(ask(&app, &peer, "remote_screen_frame", json!({ "id": id, "since": since, "packed": true }))) {
                    Ok(answer) => answer,
                    Err(err) => {
                        if !stop.load(Ordering::SeqCst) {
                            note(err);
                        }
                        break;
                    }
                };
                since = answer["seq"].as_u64().unwrap_or(since);
                for ask_of in answer["asks"].as_array().into_iter().flatten() {
                    // (Only for someone working on its screen here: see `focused`)
                    if !focused.load(Ordering::SeqCst) {
                        if ask_of["openUrl"].is_string() {
                            asked(String::from("The other computer asked to open a link here while its screen wasn't in use, so it wasn't opened."));
                        }
                        if ask_of["copyText"].is_string() {
                            asked(String::from("The other computer asked to copy text here while its screen wasn't in use, so it wasn't copied."));
                        }
                        continue;
                    }
                    // (Said when it can't be done: 2026-12-09, a link that didn't open or text not copied said nothing)
                    if let Some(url) = ask_of["openUrl"].as_str().filter(|url| opens(url))
                        && let Err(err) = taskproxy::app::block_on(taskproxy::commands::from_window(&app, crate::host::WINDOW, "open_url", Args::new(json!({ "url": url })).unwrap_or_default()))
                    {
                        asked(format!("The link the other computer opened couldn't be opened here: {err}"));
                    }
                    if let Some(text) = ask_of["copyText"].as_str()
                        && let Err(err) = taskproxy::app::block_on(taskproxy::commands::from_window(&app, crate::host::WINDOW, "copy_text", Args::new(json!({ "text": text })).unwrap_or_default()))
                    {
                        asked(format!("The text the other computer copied couldn't be copied here: {err}"));
                    }
                }
                let Some(bytes) = taskproxy::remote::screens::frame_bytes(&answer).transpose() else { continue };
                let drawn = match bytes.and_then(|bytes| decoder.decode(&bytes).map_err(|err| err.to_string())) {
                    Ok(decoded) => {
                        let (points, ppp) = (decoded.state.size, decoded.state.pixels_per_point.max(0.1));
                        frame_pixels(points, ppp).and_then(|px| painter.paint(&decoded.atlas_updates, decoded.output, px, ppp).map(|rgba| Picture { width: px[0], height: px[1], rgba, points }))
                    }
                    Err(err) => Err(format!("A frame from the other computer couldn't be read: {err}.")),
                };
                match drawn {
                    Ok(picture) => {
                        bad_in_a_row = 0;
                        if let Ok(mut s) = shared.lock() {
                            s.picture = Some(picture);
                            s.frames += 1;
                            s.note = None;
                        }
                        wake();
                    }
                    Err(err) => {
                        bad_in_a_row += 1;
                        if bad_in_a_row >= BAD_FRAMES_TO_STOP {
                            note(format!("{err} It stopped asking for frames: close the screen and open it again to try again."));
                            break;
                        }
                        note(err);
                        // (Everything again, from a frame read whole)
                        decoder = FrameDecoder::new();
                        since = 0;
                    }
                }
            }
            let _ = taskproxy::app::block_on(ask(&app, &peer, "remote_screen_close", json!({ "id": id })));
        });
        if let Err(err) = spawned {
            self.shared.lock().map(|mut s| s.note = Some(format!("The screen couldn't start: {err}"))).ok();
        }
    }

    /// How many frames were drawn since the screen opened.
    #[cfg(test)]
    pub fn frames(&self) -> u64 {
        self.shared.lock().map(|s| s.frames).unwrap_or(0)
    }

    /// Whether keys pressed now go to the other computer: its screen has focus, and they weren't given back.
    pub fn takes_keys(&self) -> bool {
        self.focused.load(Ordering::SeqCst) && !self.released
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        // (The keymap's actions, as bound now, for drawing on its own too)
        crate::keys::apply(ui, &self.app);
        // Its name and Close on one line
        let mut closed = false;
        ui.horizontal_wrapped(|ui| {
            crate::widgets::strong(ui, &format!("{}'s screen", if self.name.is_empty() { "Another computer" } else { &self.name }));
            closed = crate::widgets::icon_button(ui, "close", "Close Screen", "secondary").clicked();
        });
        if closed {
            self.close();
            self.desktop_id.clear();
            return;
        }
        let keys = ui.ctx().keymap.label("remote.releaseKeys").unwrap_or_else(|| String::from("Give the Keys Back (no key set in Settings, Keymap)"));
        ui.small(&format!("What you do here is done on that computer, at the level it gave this one. While its screen has focus, keys go to it, Tab included; {keys} gives them back, so Tab moves on from it."));
        let note = self.shared.lock().ok().and_then(|s| s.note.clone());
        if let Some(note) = &note {
            crate::widgets::alert(ui, note, "warning", false);
        }
        let asked = self.shared.lock().ok().and_then(|s| s.asked.clone());
        if let Some(asked) = &asked
            && crate::widgets::alert(ui, asked, "warning", true)
            && let Ok(mut s) = self.shared.lock()
        {
            s.asked = None;
        }
        // (The rest of the page: in the shell's page scroll area the height left goes on far past the pane)
        let room = vec2(ui.available_width().max(200.0), crate::layout::rest_of_page(ui, 200.0).max(200.0));
        let ppp = ui.ctx().pixels_per_point();
        let size = [room.x.floor(), room.y.floor()];
        match self.sent {
            None if !self.desktop_id.is_empty() => self.start(size, ppp),
            Some((sent, sent_ppp)) if (sent != size || sent_ppp != ppp) && self.input.is_some() => {
                self.sent = Some((size, ppp));
                if let Some(input) = &self.input {
                    let _ = input.send(json!({ "size": size, "ppp": ppp, "events": [] }));
                }
            }
            _ => {}
        }
        // The newest frame, given to the context once it changes
        self.freer.get_or_insert_with(|| ui.ctx().image_freer());
        let picture = self.shared.lock().ok().and_then(|mut s| s.picture.take());
        if let Some(picture) = picture
            && let Some(texture) = ui.ctx().load_image(picture.width, picture.height, picture.rgba)
            && let Some((old, _)) = self.texture.replace((texture, picture.points))
        {
            ui.ctx().free_image(old);
        }
        if self.texture.is_none() && note.is_none() {
            ui.weak("Opening its screen…");
        }
        let room = vec2(room.x, crate::layout::rest_of_page(ui, 200.0).max(200.0));
        let rect = ui.allocate(room);
        let id = ui.next_id();
        let r = ui.interact(rect, id, fabric_ui::Sense::FOCUS);
        self.focused.store(r.has_focus, Ordering::SeqCst);
        ui.access(&r, fabric_ui::Role::Image, &format!("{}'s screen", self.name));
        let shown = match self.texture {
            Some((texture, points)) => {
                let scale = (room.x / points[0]).min(room.y / points[1]).clamp(0.01, 1.0);
                let at = fabric_ui::Rect::from_min_size(rect.min, vec2(points[0] * scale, points[1] * scale));
                ui.paint_image(texture, at, fabric_ui::Color::WHITE);
                Some(scale)
            }
            None => None,
        };
        // Keys go to the other computer while its screen has focus, Tab and Shift+Tab included, until Shift+Escape
        // gives them back here (then Tab moves focus on, as anywhere else). Focus coming back starts it again.
        if !r.has_focus || r.clicked() {
            self.released = false;
        }
        let mut input = ui.ctx().input().clone();
        // (Give the Keys Back, Shift+Escape unless changed in the keymap)
        let release = crate::keys::pressed_in(&ui.ctx().keymap, "remote.releaseKeys", &input);
        if r.has_focus && !self.released && let Some(key) = release {
            self.released = true;
            ui.ctx().consume_key(key);
            input.events.retain(|e| *e != InputEvent::Key(key));
        }
        let keys = r.has_focus && !self.released;
        if keys {
            // (Taken from here, so focus stays on the screen)
            while ui.ctx().consume_key(fabric_ui::Key::Tab) {}
        }
        let Some(scale) = shown else { return };
        let over = input.pointer.is_some_and(|p| rect.contains(p));
        let input = if over { input } else { UiInput { pointer: None, ..input } };
        let events = events(&input, rect.min, scale, keys, &mut self.last_pointer);
        if !events.is_empty()
            && let (Some(sender), Some((size, ppp))) = (&self.input, self.sent)
        {
            let _ = sender.send(json!({ "size": size, "ppp": ppp, "events": events }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use fabric_ui::{Context, Harness, Rect};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    /// Draws nothing, and says how many quads each frame had.
    struct Counted;

    static QUADS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

    impl Painter for Counted {
        fn paint(&mut self, _updates: &[fabric_ui::AtlasUpdate], output: &FrameOutput, size_px: [u32; 2], _ppp: f32) -> Result<Vec<u8>, String> {
            QUADS.lock().unwrap().push(output.quads.len());
            Ok(vec![255; size_px[0] as usize * size_px[1] as usize * 4])
        }
    }

    #[test]
    fn keys_go_as_a_browser_names_them_and_points_in_the_other_screens_points() {
        let mut last = None;
        let mut input = UiInput { pointer: Some(vec2(110.0, 60.0)), events: vec![InputEvent::Key(fabric_ui::Key::A), InputEvent::Text(String::from("a"))], ..Default::default() };
        input.primary.pressed = true;
        input.modifiers = Modifiers { ctrl: true, command: true, ..Default::default() };
        let sent = events(&input, vec2(10.0, 10.0), 0.5, true, &mut last);
        assert_eq!(sent[0], json!({ "t": "move", "x": 200.0, "y": 100.0, "m": 2 }));
        assert_eq!(sent[1]["t"], "button");
        assert_eq!((sent[1]["b"].clone(), sent[1]["down"].clone()), (json!(0), json!(true)));
        assert_eq!(sent[2], json!({ "t": "key", "key": "a", "repeat": false, "m": 2 }));
        assert_eq!(sent[3]["text"], "a");
        // Not typing into it, its keys stay here; the pointer not moved isn't sent again
        let quiet = events(&input, vec2(10.0, 10.0), 0.5, false, &mut last);
        assert!(quiet.iter().all(|e| e["t"] != "key" && e["t"] != "move"));
        assert_eq!(modifiers(Modifiers { shift: true, alt: true, command: true, ctrl: false }), 1 | 4 | 8);
    }

    /// A frame size the other computer sent that no screen has was drawn as asked, asking the renderer for gigabytes.
    #[test]
    fn a_frame_too_big_for_any_screen_is_not_drawn() {
        assert_eq!(frame_pixels([400.0, 300.0], 2.0), Ok([800, 600]));
        assert!(frame_pixels([1.0e7, 300.0], 1.0).is_err());
        assert!(frame_pixels([400.0, f32::NAN], 1.0).is_err());
        assert!(frame_pixels([400.0, 300.0], f32::INFINITY).is_err());
    }

    #[test]
    fn only_web_and_mail_links_open_and_routes_name_the_computer() {
        assert!(opens("https://example.com") && opens("mailto:a@b.c") && opens("HTTP://x"));
        assert!(!opens("file:///etc/passwd") && !opens("javascript:alert(1)"));
        assert_eq!(PeerScreen::parse(&PeerScreen::path("d1")), Some("d1"));
        assert_eq!(PeerScreen::parse("/computer/"), None);
        assert_eq!(PeerScreen::parse("/files"), None);
    }

    /// The painter another computer's screen is drawn with draws a frame it sent into pixels of its size (a test's
    /// on the CPU).
    #[test]
    fn a_frame_from_the_other_computer_is_drawn_into_pixels_of_its_size() {
        let bytes = STANDARD.decode(frame_bytes()).unwrap();
        let mut decoder = FrameDecoder::new();
        let decoded = decoder.decode(&bytes).unwrap();
        let rgba = Offscreen::default().paint(&decoded.atlas_updates, decoded.output, [400, 300], 1.0).unwrap();
        assert_eq!(rgba.len(), 400 * 300 * 4);
        assert!(rgba.chunks(4).any(|p| p[..3] != [0, 0, 0]), "the button drawn over the black");
    }

    /// A frame of a window with a button, as the other computer sends it.
    fn frame_bytes() -> String {
        let mut ctx = Context::new();
        ctx.fonts.set_system_fonts(false);
        let out = ctx.run(UiInput::default(), Rect::from_min_size(vec2(0.0, 0.0), vec2(400.0, 300.0)), |ui| {
            ui.button("On the other computer");
        });
        STANDARD.encode(fabric_ui::remote::FrameEncoder::new().encode(&out, &mut ctx.fonts, [400.0, 300.0], 1.0).unwrap())
    }

    /// Another computer's screen shown, its first frame drawn: what was sent to it, and what holds its next frame
    /// request open until dropped.
    struct Opened {
        _dir: tempfile::TempDir,
        screen: Rc<RefCell<PeerScreen>>,
        harness: Harness<'static>,
        sent: Arc<Mutex<Vec<(String, Value)>>>,
        hold: std::sync::mpsc::Sender<()>,
    }

    async fn opened() -> Opened {
        opened_with(None).await.0
    }

    /// `opened`, its second frame's answer bringing `asks` (what the other computer asks this one to do) once the
    /// sender returned is sent to (or dropped), so the test can give its screen focus first, or not.
    async fn opened_asking(asks: Value) -> (Opened, std::sync::mpsc::Sender<()>) {
        let (opened, go) = opened_with(Some(asks)).await;
        (opened, go.expect("asks to send"))
    }

    async fn opened_with(asks: Option<Value>) -> (Opened, Option<std::sync::mpsc::Sender<()>>) {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::shell_view::testing::use_throwaway_key();
        let (frame, sent) = (frame_bytes(), Arc::new(Mutex::new(Vec::<(String, Value)>::new())));
        // Its first frame, then (with asks) an answer bringing them once let go, then nothing new until the test ends
        // (the far side holds a frame request open)
        let (hold, held) = std::sync::mpsc::channel::<()>();
        let held = Mutex::new(held);
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let kept = sent.clone();
        let asked_for = Mutex::new(0);
        let with_asks = asks.is_some();
        taskproxy::shell_view::testing::play_peer(&app, "d1", "Studio", "work", move |cmd, args| {
            kept.lock().unwrap().push((cmd.to_string(), args.clone()));
            let n = if cmd == "remote_screen_frame" {
                let mut n = asked_for.lock().unwrap();
                *n += 1;
                *n
            } else {
                0
            };
            match (cmd, &asks) {
                ("remote_screen_open", _) => Ok(json!({ "id": 4, "frames": fabric_ui::remote::VERSION })),
                ("remote_screen_frame", _) if n == 1 => Ok(json!({ "seq": 1, "frame": frame, "asks": [] })),
                ("remote_screen_frame", Some(asks)) if n == 2 => {
                    let _ = gate.lock().unwrap().recv();
                    Ok(json!({ "seq": 2, "frame": null, "asks": asks }))
                }
                ("remote_screen_frame", _) => {
                    let _ = held.lock().unwrap().recv();
                    Err(String::from("Closed."))
                }
                _ => Ok(Value::Null),
            }
        })
        .unwrap();
        let args = Args::new(json!({ "desktopId": "d1" })).unwrap();
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "peer_connect", args).await.unwrap();
        let screen = Rc::new(RefCell::new(PeerScreen::new(app.clone(), Arc::new(|| {}))));
        {
            let mut s = screen.borrow_mut();
            s.painter = || Box::new(Counted);
            s.open("d1", "Studio");
        }
        let drawn = screen.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(900.0, 700.0)).step();
        until(&mut harness, || screen.borrow().frames() > 0).await;
        (Opened { _dir: dir, screen, harness, sent, hold }, with_asks.then_some(go))
    }

    /// The events sent in `remote_screen_input`, in order.
    fn sent_events(sent: &Mutex<Vec<(String, Value)>>) -> Vec<Value> {
        sent.lock().unwrap().iter().filter(|(cmd, _)| cmd == "remote_screen_input").flat_map(|(_, args)| args["input"]["events"].as_array().cloned().unwrap_or_default()).collect()
    }

    /// Draws until `done`, failing after 60 s: frames are asked for on a thread of the screen's own, which `settle`
    /// doesn't count, so this waits on what it shows; the limit only ends a test that would hang.
    async fn until(harness: &mut Harness<'_>, mut done: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        loop {
            harness.step();
            if done() {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "never happened");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        crate::ui::settled(harness).await;
    }

    /// Frames that can never be drawn end the asking after a few in a row, the note saying why, rather than asking for
    /// whole frames again as fast as they come.
    #[tokio::test(flavor = "multi_thread")]
    async fn frames_that_never_draw_stop_the_asking() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::shell_view::testing::use_throwaway_key();
        let sent = Arc::new(Mutex::new(Vec::<String>::new()));
        let kept = sent.clone();
        taskproxy::shell_view::testing::play_peer(&app, "d1", "Studio", "work", move |cmd, _| {
            kept.lock().unwrap().push(cmd.to_string());
            match cmd {
                "remote_screen_open" => Ok(json!({ "id": 4, "frames": fabric_ui::remote::VERSION })),
                "remote_screen_frame" => Ok(json!({ "seq": 1, "frame": STANDARD.encode(b"not a frame"), "asks": [] })),
                _ => Ok(Value::Null),
            }
        })
        .unwrap();
        let args = Args::new(json!({ "desktopId": "d1" })).unwrap();
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "peer_connect", args).await.unwrap();
        let screen = Rc::new(RefCell::new(PeerScreen::new(app.clone(), Arc::new(|| {}))));
        {
            let mut s = screen.borrow_mut();
            s.painter = || Box::new(Counted);
            s.open("d1", "Studio");
        }
        let drawn = screen.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(900.0, 700.0)).step();
        until(&mut harness, || sent.lock().unwrap().iter().any(|cmd| cmd == "remote_screen_close")).await;
        let asked = sent.lock().unwrap().iter().filter(|cmd| *cmd == "remote_screen_frame").count();
        assert_eq!(asked, BAD_FRAMES_TO_STOP as usize, "it stopped asking");
        let note = screen.borrow().shared.lock().unwrap().note.clone().unwrap_or_default();
        assert!(note.contains("stopped asking for frames"), "{note}");
        screen.borrow_mut().close();
    }

    /// A link the other computer asks to open that can't be opened here says why, and stays said after the frame that
    /// brought it is drawn, until closed (2026-12-09: the answer was dropped without a word).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_link_the_other_computer_opened_that_cant_open_here_says_why() {
        let (Opened { _dir, screen, mut harness, sent: _, hold }, go) = opened_asking(json!([{ "openUrl": "http://" }])).await;
        // (Opened from someone working on its screen here)
        let at = harness.get(fabric_ui::Role::Image, "Studio's screen").rect.center();
        harness.click_at(at).step();
        go.send(()).unwrap();
        until(&mut harness, || screen.borrow().shared.lock().unwrap().asked.is_some()).await;
        assert_eq!(screen.borrow().frames(), 1, "the frame was drawn");
        harness.step();
        let said = screen.borrow().shared.lock().unwrap().asked.clone().unwrap();
        assert!(said.contains("couldn't be opened here") && said.contains("isn't a web address"), "{said}");
        harness.click(fabric_ui::Role::Button, "Close").step();
        assert!(screen.borrow().shared.lock().unwrap().asked.is_none(), "closed");
        screen.borrow_mut().close();
        drop(hold);
    }

    /// A link opened or text copied on the other computer's screen while nobody works on it here (its screen without
    /// focus) is neither opened nor copied here, and that's said: before, that computer could open pages and fill
    /// this one's clipboard whenever it liked.
    #[tokio::test(flavor = "multi_thread")]
    async fn links_and_copies_the_other_computer_asks_for_unasked_are_refused() {
        let (Opened { _dir, screen, mut harness, sent: _, hold }, go) = opened_asking(json!([{ "openUrl": "http://" }, { "copyText": "pasted later" }])).await;
        assert_eq!(harness.focused().map(|n| n.label), None, "nobody works on its screen here");
        go.send(()).unwrap();
        until(&mut harness, || screen.borrow().shared.lock().unwrap().asked.is_some()).await;
        let said = screen.borrow().shared.lock().unwrap().asked.clone().unwrap();
        assert!(said.contains("while its screen wasn't in use"), "{said}");
        // (The copy, after the link)
        until(&mut harness, || screen.borrow().shared.lock().unwrap().asked.as_deref().is_some_and(|said| said.contains("so it wasn't copied"))).await;
        screen.borrow_mut().close();
        drop(hold);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn another_computers_screen_draws_its_frames_and_sends_what_is_done_on_it() {
        let Opened { _dir, screen, mut harness, sent, hold } = opened().await;
        assert_eq!(screen.borrow().frames(), 1, "the frame was drawn");
        assert!(QUADS.lock().unwrap().iter().any(|quads| *quads > 0), "decoded with what it draws");
        let open = sent.lock().unwrap().iter().find(|(cmd, _)| cmd == "remote_screen_open").cloned().unwrap();
        assert!(open.1["width"].as_f64().unwrap() > 100.0);
        // A click on its screen goes to the other computer
        harness.step();
        let at = harness.get(fabric_ui::Role::Image, "Studio's screen").rect.center();
        harness.click_at(at);
        until(&mut harness, || sent.lock().unwrap().iter().any(|(cmd, args)| cmd == "remote_screen_input" && args["input"]["events"].as_array().is_some_and(|e| e.iter().any(|e| e["t"] == "button")))).await;
        let input = sent.lock().unwrap().iter().find(|(cmd, args)| cmd == "remote_screen_input" && args["input"]["events"].as_array().is_some_and(|e| e.iter().any(|e| e["t"] == "button"))).cloned();
        let input = input.expect("the click was sent");
        assert_eq!(input.1["id"], 4);
        screen.borrow_mut().close();
        drop(hold);
    }

    /// Another computer's screen opened in place of one shown kept the last frame of the one before, shown under the
    /// new one's name until its own first frame (and never freed).
    #[tokio::test(flavor = "multi_thread")]
    async fn opening_another_computers_screen_lets_go_of_the_last_ones_frame() {
        let Opened { _dir, screen, mut harness, hold, .. } = opened().await;
        harness.step();
        assert!(screen.borrow().texture.is_some(), "Studio's frame shown");
        assert_eq!(harness.output().images.len(), 1);
        screen.borrow_mut().open("d2", "Laptop");
        harness.step();
        assert!(screen.borrow().texture.is_none(), "Studio's frame no longer shown");
        assert!(harness.output().images.is_empty(), "and freed");
        screen.borrow_mut().close();
        drop(hold);
    }

    /// Tab and Shift+Tab go to the other computer's screen while it has focus, rather than moving focus here, and
    /// Shift+Escape gives the keys back, so Tab leaves it again without a mouse (2026-12-06: Tab moved focus off it).
    #[tokio::test(flavor = "multi_thread")]
    async fn tab_goes_to_the_other_computers_screen_and_shift_escape_gives_the_keys_back() {
        let Opened { _dir, screen, mut harness, sent, hold } = opened().await;
        let at = harness.get(fabric_ui::Role::Image, "Studio's screen").rect.center();
        harness.click_at(at).step();
        assert_eq!(harness.focused().map(|n| n.label), Some(String::from("Studio's screen")));
        harness.press(fabric_ui::Key::Tab).step();
        assert_eq!(harness.focused().map(|n| n.label), Some(String::from("Studio's screen")), "Tab stayed on its screen");
        harness.shortcut(Modifiers { shift: true, ..Default::default() }, fabric_ui::Key::Tab).step();
        assert_eq!(harness.focused().map(|n| n.label), Some(String::from("Studio's screen")), "Shift+Tab stayed on its screen");
        let tabs = |sent: &Mutex<Vec<(String, Value)>>| sent_events(sent).iter().filter(|e| e["t"] == "key" && e["key"] == "Tab").map(|e| e["m"].as_u64().unwrap_or(0)).collect::<Vec<_>>();
        until(&mut harness, || tabs(&sent).len() == 2).await;
        assert_eq!(tabs(&sent), vec![0, 1], "Tab, then Shift+Tab");
        // Shift+Escape gives the keys back: it isn't sent, and Tab moves focus here again
        harness.shortcut(Modifiers { shift: true, ..Default::default() }, fabric_ui::Key::Escape).step();
        harness.press(fabric_ui::Key::Tab).step();
        assert_ne!(harness.focused().map(|n| n.label), Some(String::from("Studio's screen")), "Tab left its screen");
        harness.step();
        assert_eq!(tabs(&sent).len(), 2, "that Tab stayed here");
        assert!(!sent_events(&sent).iter().any(|e| e["key"] == "Escape"));
        screen.borrow_mut().close();
        drop(hold);
    }
}
