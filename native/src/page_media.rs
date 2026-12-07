//! Pictures and videos in a project's pages: a line that is only `![name](path)`, with `path` a file of the project
//! (as pasting or dropping one into a segment writes it, `taskproxy::services::page_media`), shows the picture, or
//! plays the video with Fabric Media's player, as Files does (`files_video`): read only once Play is pressed, one at a
//! a time, its sound in step, its frames decoded on a thread of their own (`files_video::Frames`). A video it can't
//! play, or another kind of file, says so with Open in Files, where it plays in the isolated web view. Pictures are
//! read and decoded off the window's thread, kept as textures by path, and freed when the page changes.

use crate::files::preview::{Preview, read_image};
use crate::files::video::{Clip, Frames, MOST_VIDEO_BYTES, clock_position, may_play_natively};
use fabric_media::fabric_audio::{Format, Player, State};
use fabric_ui::{Color, Rect, TextureId, Ui, vec2};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use taskproxy::app::AppCtx;
use taskproxy::services::page_media::{MediaKind, kind_of};

/// Where a page's own file is, which its pictures' addresses are from.
const PAGES_DIR: &str = ".taskproxy/pages";

/// `path` (from the page's file in `.taskproxy/pages`, as the web app and a repository read a page's pictures) as a
/// path from the project's root; None when it leaves the project.
pub fn from_root(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = PAGES_DIR.split('/').collect();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// A line that's only a picture or video of the project: its name and its path from the project's root. A web
/// address, a `data:` one, one from the computer's root, or one out of the project isn't.
pub fn media_line(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    let rest = line.strip_prefix("![")?;
    let (alt, rest) = rest.split_once("](")?;
    let inner = rest.strip_suffix(')')?;
    // (`<path with spaces>`, and a `"title"` after the path, as markdown has them)
    let path = match inner.strip_prefix('<') {
        Some(quoted) => quoted.split_once('>')?.0,
        None => inner.split_whitespace().next().unwrap_or_default(),
    };
    let path = path.trim();
    if path.is_empty() || path.contains(':') || path.starts_with('/') || path.starts_with('\\') || alt.contains(']') {
        return None;
    }
    let path = from_root(path)?;
    (kind_of(&path) != MediaKind::Other).then(|| (alt.to_string(), path))
}

/// A video, from being read to being played.
enum Video {
    Reading,
    Ready(Box<Playing>),
    Failed(String),
}

struct Playing {
    video: Arc<fabric_media::video::Video>,
    /// Its frames, decoded on a thread of their own (never the window's: H.264's decoder may take a dozen frames
    /// before it gives the first).
    frames: Frames,
    sound: Option<(Format, Arc<Vec<f32>>)>,
    /// The picture drawn, and which frame it is.
    texture: Option<(TextureId, usize)>,
    /// Without sound: where it was when paused or sought, and since when it has played on from there.
    at: f64,
    since: Option<Instant>,
}

enum Loaded {
    Image(String, Result<fabric_ui::images::DecodedImage, String>),
    Video(String, Result<Clip, String>),
}

pub struct PageMedia {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Loaded>>>,
    /// Pictures by path.
    images: HashMap<String, Preview>,
    /// The one video read, by its path.
    video: Option<(String, Video)>,
    player: Option<Player>,
    /// Textures to free (the page changed).
    unused: Vec<TextureId>,
    /// Why a video can't play here (another computer's screen).
    pub note: Option<String>,
    /// A file to open in Files (Open in Files pressed).
    pub open_in_files: Option<String>,
    /// Why a picture couldn't be copied.
    copy_notes: Arc<Mutex<Vec<String>>>,
}

impl PageMedia {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> PageMedia {
        PageMedia { app, wake, inbox: Arc::default(), images: HashMap::new(), video: None, player: None, unused: Vec::new(), note: None, open_in_files: None, copy_notes: Arc::default() }
    }

    /// Lets every picture and video go (another page, or another project): freed on the next frame.
    pub fn clear(&mut self) {
        for preview in self.images.drain().map(|(_, p)| p) {
            if let Preview::Shown { texture, .. } = preview {
                self.unused.push(texture);
            }
        }
        self.stop();
    }

    /// Stops the video playing, and forgets it.
    fn stop(&mut self) {
        if let Some((_, Video::Ready(playing))) = self.video.take()
            && let Some((texture, _)) = playing.texture
        {
            self.unused.push(texture);
        }
        self.player = None;
    }

    /// Whether a picture or video is shown or read (for tests).
    #[cfg(test)]
    pub fn shown(&self, path: &str) -> bool {
        matches!(self.images.get(path), Some(Preview::Shown { .. })) || self.video.as_ref().is_some_and(|(p, v)| p == path && matches!(v, Video::Ready(_)))
    }

    /// What was read since the last frame, and textures let go.
    pub fn tick(&mut self, ui: &mut Ui) {
        if let Some(err) = self.copy_notes.lock().ok().and_then(|mut n| n.pop()) {
            self.note = Some(err);
        }
        for texture in self.unused.drain(..) {
            ui.ctx().free_image(texture);
        }
        let loaded = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in loaded {
            match item {
                Loaded::Image(path, result) => {
                    if self.images.contains_key(&path) {
                        self.images.insert(path, match result {
                            Ok(image) => Preview::Decoded(image),
                            Err(err) => Preview::Failed(err),
                        });
                    }
                }
                Loaded::Video(path, result) => {
                    if self.video.as_ref().is_some_and(|(p, _)| *p == path) {
                        let video = match result {
                            Ok(clip) => Video::Ready(Box::new(Playing {
                                sound: clip.audio.map(|a| (Format { sample_rate: a.sample_rate, channels: a.channels }, Arc::new(a.samples))),
                                frames: Frames::start(clip.video.clone(), self.wake.clone()),
                                video: clip.video,
                                texture: None,
                                at: 0.0,
                                since: None,
                            })),
                            Err(err) => Video::Failed(err),
                        };
                        self.video = Some((path, video));
                    }
                }
            }
        }
    }

    fn push(inbox: &Arc<Mutex<Vec<Loaded>>>, wake: &Arc<dyn Fn() + Send + Sync>, item: Loaded) {
        if let Ok(mut inbox) = inbox.lock() {
            inbox.push(item);
        }
        wake();
    }

    /// The picture or video at `path`, named `alt`.
    pub fn ui(&mut self, ui: &mut Ui, alt: &str, path: &str) {
        match kind_of(path) {
            MediaKind::Image => self.image_ui(ui, alt, path),
            _ => self.video_ui(ui, alt, path),
        }
    }

    fn image_ui(&mut self, ui: &mut Ui, alt: &str, path: &str) {
        if !self.images.contains_key(path) {
            self.images.insert(path.to_string(), Preview::Reading);
            let (app, inbox, wake, path) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), path.to_string());
            taskproxy::app::spawn_blocking(move || {
                let result = read_image(&app, &path);
                PageMedia::push(&inbox, &wake, Loaded::Image(path, result));
            });
        }
        let Some(preview) = self.images.get_mut(path) else { return };
        if let Preview::Decoded(image) = preview {
            let image = std::mem::replace(image, fabric_ui::images::DecodedImage { width: 0, height: 0, rgba: Vec::new() });
            let (width, height) = (image.width, image.height);
            *preview = match ui.ctx().load_image(width, height, image.rgba) {
                Some(texture) => Preview::Shown { texture, width, height },
                None => Preview::Failed(String::from("This picture has no pixels to show.")),
            };
        }
        let label = if alt.is_empty() { path } else { alt };
        match preview {
            Preview::Shown { texture, width, height } => {
                let (texture, width, height) = (*texture, *width as f32, *height as f32);
                let scale = (ui.available_width() / width).min(1.0);
                let r = ui.image_labeled(texture, vec2(width * scale, height * scale), label);
                // Right-clicked: Copy image, as the web page's pictures offered
                if ui.context_menu(&r, |ui| ui.menu_item("Copy image").clicked()) == Some(true) {
                    self.copy_image(path);
                }
            }
            Preview::Failed(err) => {
                let err = err.clone();
                self.cant_show(ui, path, &format!("{label} can't be shown: {err}"));
            }
            _ => {
                ui.weak(&format!("Reading {label}…"));
            }
        }
    }

    /// Copies the picture at `path` to the clipboard.
    fn copy_image(&self, path: &str) {
        let (app, wake, path) = (self.app.clone(), self.wake.clone(), path.to_string());
        let notes = self.copy_notes.clone();
        taskproxy::app::spawn(async move {
            let read = {
                let (app, path) = (app.clone(), path.clone());
                taskproxy::app::spawn_blocking(move || taskproxy::shell_view::project_file_bytes(&app, &path, crate::files::preview::MOST_IMAGE_BYTES)).await
            };
            let result = match read.map_err(|err| err.to_string()).and_then(|r| r) {
                Ok(bytes) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "copy_image", taskproxy::commands::Args::raw(bytes, HashMap::new())).await.map(|_| ()),
                Err(err) => Err(err),
            };
            if let (Err(err), Ok(mut notes)) = (result, notes.lock()) {
                notes.push(err);
            }
            wake();
        });
    }

    /// Says why a file can't show here, with Open in Files.
    fn cant_show(&mut self, ui: &mut Ui, path: &str, why: &str) {
        crate::widgets::alert(ui, why, "warning", false);
        if crate::widgets::link(ui, "Open in Files").clicked() {
            self.open_in_files = Some(path.to_string());
        }
    }

    fn read_video(&self, path: &str) {
        let (app, inbox, wake, path) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), path.to_string());
        taskproxy::app::spawn_blocking(move || {
            let result = taskproxy::shell_view::project_file_bytes(&app, &path, MOST_VIDEO_BYTES).and_then(|bytes| {
                let video = crate::media_codecs::read_video(&bytes)?;
                let audio = match crate::media_codecs::decode_audio(&bytes) {
                    Ok(audio) => Some(audio),
                    Err(err) if err == fabric_media::NO_SOUND => None,
                    Err(err) => return Err(err),
                };
                Ok(Clip { video: Arc::new(video), audio })
            });
            PageMedia::push(&inbox, &wake, Loaded::Video(path, result));
        });
    }

    fn video_ui(&mut self, ui: &mut Ui, alt: &str, path: &str) {
        let label = if alt.is_empty() { path.to_string() } else { alt.to_string() };
        if !may_play_natively(path) {
            self.cant_show(ui, path, &format!("Task Proxy can't play {label} here: it plays WebM, Matroska, MP4, MOV and IVF videos in VP8, VP9, AV1, H.264 or HEVC."));
            return;
        }
        let active = self.video.as_ref().is_some_and(|(p, _)| p == path);
        if !active {
            // Not read until it's played: a box the video's place, with Play
            let width = ui.available_width().min(640.0);
            let rect = ui.allocate(vec2(width, width * 9.0 / 16.0));
            ui.paint_rect(rect, Color::BLACK.alpha(0.85), ui.theme().radius);
            let id = ui.make_id(("video", path));
            let side = 56.0;
            let play = Rect::from_min_size(rect.center() - vec2(side / 2.0, side / 2.0), vec2(side, side));
            let r = ui.interact(play, id, fabric_ui::Sense::CLICK);
            crate::icons::paint(ui, "play|fill", play, Color::WHITE);
            let name = format!("Play {label}");
            ui.access(&r, fabric_ui::Role::Button, &name);
            ui.tooltip(&r, &name);
            if r.hovered {
                ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
            }
            if r.clicked() && !crate::remote_screens::sound_refused(&mut self.note) {
                self.stop();
                self.video = Some((path.to_string(), Video::Reading));
                self.read_video(path);
            }
            return;
        }
        let Some((_, video)) = self.video.as_mut() else { return };
        let playing = match video {
            Video::Reading => {
                ui.weak(&format!("Reading {label}…"));
                return;
            }
            Video::Failed(err) => {
                let err = err.clone();
                self.cant_show(ui, path, &format!("{label} can't be played here: {err}"));
                return;
            }
            Video::Ready(playing) => playing,
        };
        let duration = playing.video.duration;
        let state = match (&playing.sound, &self.player) {
            (Some(_), Some(player)) => player.state(),
            (Some(_), None) => State::Stopped,
            (None, _) if playing.since.is_some() => {
                if clock_position(playing.at, playing.since.map(|s| s.elapsed().as_secs_f64()), duration) >= duration {
                    (playing.at, playing.since) = (duration, None);
                    State::Ended
                } else {
                    State::Playing
                }
            }
            (None, _) if playing.at > 0.0 => State::Paused,
            (None, _) => State::Stopped,
        };
        let position = match &playing.sound {
            Some(_) => self.player.as_ref().map_or(0.0, |p| p.seconds()),
            None => clock_position(playing.at, playing.since.map(|s| s.elapsed().as_secs_f64()), duration),
        };
        let (width, height) = (playing.video.width.max(1) as f32, playing.video.height.max(1) as f32);
        // The picture for this moment, decoded off the window's thread and drawn once it comes
        playing.frames.ask_at(&playing.video, position);
        let (shown, failed) = playing.frames.take();
        if let Some(shown) = shown
            && playing.texture.is_none_or(|(_, at)| at != shown.index)
            && let Some(texture) = ui.ctx().load_image(shown.width, shown.height, shown.rgba)
            && let Some((old, _)) = playing.texture.replace((texture, shown.index))
        {
            ui.ctx().free_image(old);
        }
        if let Some(failed) = failed {
            ui.wrapped_label(&failed);
        }
        let scale = (ui.available_width().min(960.0) / width).min(1.0);
        match playing.texture {
            Some((texture, _)) => {
                ui.image_labeled(texture, vec2(width * scale, height * scale), &label);
            }
            None => {
                ui.allocate(vec2(width * scale, height * scale));
            }
        }
        let mut seek_to = None;
        ui.horizontal_wrapped(|ui| {
            let (text, theme) = if state == State::Playing { ("Pause", "warning") } else { ("Play", "success") };
            if crate::widgets::button(ui, text, theme).clicked() {
                match (&playing.sound, state) {
                    (Some(_), State::Playing) => self.player.as_ref().map_or((), |p| p.pause()),
                    (Some(_), State::Paused) => self.player.as_ref().map_or((), |p| p.resume()),
                    (Some((format, samples)), _) => {
                        if self.player.as_ref().is_none_or(|p| p.format() != *format) {
                            self.player = match crate::media_codecs::open_player(*format) {
                                Ok(player) => Some(player),
                                Err(err) => {
                                    self.note = Some(err.to_string());
                                    None
                                }
                            };
                        }
                        if let Some(player) = &self.player {
                            player.play(samples.clone());
                        }
                    }
                    (None, State::Playing) => (playing.at, playing.since) = (position, None),
                    (None, State::Ended) | (None, State::Stopped) => (playing.at, playing.since) = (0.0, Some(Instant::now())),
                    (None, State::Paused) => playing.since = Some(Instant::now()),
                }
            }
            if ui.add_enabled(matches!(state, State::Playing | State::Paused), |ui| crate::widgets::button(ui, "Stop", "secondary")).clicked() {
                match &playing.sound {
                    Some(_) => self.player.as_ref().map_or((), |p| p.stop()),
                    None => (playing.at, playing.since) = (0.0, None),
                }
                seek_to = Some(0.0);
            }
            ui.label(&format!("{} / {}", crate::files::sound::clock(position), crate::files::sound::clock(duration)));
        });
        let mut at = position as f32;
        if ui.push_id(("video-position", path), |ui| ui.slider(&mut at, 0.0..=duration.max(0.001) as f32, "Position")).changed() {
            seek_to = Some(f64::from(at));
        }
        if let Some(to) = seek_to {
            match (&playing.sound, &self.player) {
                (Some((format, _)), Some(player)) => player.seek((to * f64::from(format.sample_rate)) as u64),
                (None, _) => {
                    playing.at = to;
                    if playing.since.is_some() {
                        playing.since = Some(Instant::now());
                    }
                }
                _ => {}
            }
        }
        if let Some(player) = &self.player
            && let Some(err) = player.take_error()
        {
            self.note = Some(err.to_string());
        }
        // While it plays, drawn again for its next frame
        if state == State::Playing {
            ui.ctx().request_repaint_after(0.015);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};

    #[test]
    fn a_line_of_only_a_projects_picture_or_video_is_media() {
        // (From the page's file in .taskproxy/pages, as the web app read them)
        assert_eq!(media_line("![Shot](../media/shot.png)"), Some((String::from("Shot"), String::from(".taskproxy/media/shot.png"))));
        assert_eq!(media_line("  ![](../../docs/clip.webm \"A clip\")  "), Some((String::new(), String::from("docs/clip.webm"))));
        assert_eq!(media_line("![a](<../../my media/a b.png>)"), Some((String::from("a"), String::from("my media/a b.png"))));
        assert_eq!(media_line("![a](./b.png)"), Some((String::from("a"), String::from(".taskproxy/pages/b.png"))));
        for not in ["![x](https://example.com/a.png)", "![x](data:image/png;base64,AA)", "![x](../../../outside.png)", "![x](/etc/a.png)", "Text ![x](a.png)", "![x](../media/notes.pdf)", "[x](a.png)"] {
            assert_eq!(media_line(not), None, "{not}");
        }
    }

    /// A page's picture is read off the window's thread and shown; a video waits for Play; one it can't play says
    /// so, with Open in Files.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_picture_shows_a_video_waits_for_play_and_one_it_cannot_play_offers_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/media")).unwrap();
        // A PNG two pixels wide: blue, then red
        let png: &[u8] = &[
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0, 244, 34, 127, 138, 0, 0, 0, 16, 73, 68, 65, 84, 120, 156, 99, 96, 96, 248, 255, 255, 63, 144, 0, 0, 15, 249, 3,
            253, 29, 51, 51, 112, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ];
        std::fs::write(root.join(".taskproxy/media/shot.png"), png).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let media = std::rc::Rc::new(std::cell::RefCell::new(PageMedia::new(app, Arc::new(|| {}))));
        let drawn = media.clone();
        let mut h = Harness::new(move |ui| {
            let mut m = drawn.borrow_mut();
            m.tick(ui);
            m.ui(ui, "Shot", ".taskproxy/media/shot.png");
            m.ui(ui, "Clip", ".taskproxy/media/clip.webm");
            m.ui(ui, "Old", ".taskproxy/media/old.avi");
        });
        h.set_size(vec2(900.0, 1200.0)).step();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !media.borrow().shown(".taskproxy/media/shot.png") {
                h.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the picture shown");
        h.step();
        assert!(h.query(Role::Image, "Shot").is_some());
        assert!(h.query(Role::Button, "Play Clip").is_some(), "the video waits for Play");
        assert!(media.borrow().video.is_none(), "not read before Play");
        assert!(h.tree().dump().contains("can't play Old here"));
        h.click(Role::Link, "Open in Files").step();
        assert_eq!(media.borrow_mut().open_in_files.take().as_deref(), Some(".taskproxy/media/old.avi"));
    }

    /// A page's H.264 video, once Play is pressed, is read and its frames decoded off the window's thread (2026-12-07:
    /// a page's video decoded its frames on the window's), its first frame drawn. (Its own Play isn't pressed: a test
    /// makes no sound.)
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pages_video_is_decoded_off_the_windows_thread() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/media")).unwrap();
        std::fs::write(root.join(".taskproxy/media/clip.mp4"), include_bytes!("../tests/fixtures/clip-h264.mp4")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let media = std::rc::Rc::new(std::cell::RefCell::new(PageMedia::new(app, Arc::new(|| {}))));
        let drawn = media.clone();
        let mut h = Harness::new(move |ui| {
            let mut m = drawn.borrow_mut();
            m.tick(ui);
            m.ui(ui, "Clip", ".taskproxy/media/clip.mp4");
        });
        h.set_size(vec2(900.0, 1200.0)).step();
        h.click(Role::Button, "Play Clip").step();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while h.query(Role::Image, "Clip").is_none() {
                h.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("its first frame drawn: {}", h.tree().dump()));
        assert!(media.borrow().shown(".taskproxy/media/clip.mp4"));
        assert_eq!(crate::files::video::FRAMES_DECODED_HERE.with(|n| n.get()), 0, "a frame was decoded on the window's thread");
        assert!(h.query(Role::Button, "Play").is_some());
    }
}
