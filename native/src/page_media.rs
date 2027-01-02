//! Pictures and videos in a project's pages: a line that is only `![name](path)`, with `path` a file of the project
//! (as pasting or dropping one into a segment writes it, `taskproxy::services::page_media`), shows the picture, or
//! plays the video with Fabric Media's player, as Files does (`files_video`): read only once Play is pressed, one at a
//! a time, its sound in step, its frames decoded on a thread of their own (`files_video::Frames`). A video it can't
//! play, or another kind of file, says so with Open in Files, where it plays in the isolated web view. Pictures are
//! read and decoded off the window's thread, kept as textures by path, and freed when the page changes.

use crate::files::preview::{Preview, read_image};
use crate::files::video::{Clip, Frames, clock_position, may_play_natively};
use fabric_media::fabric_audio::{Format, Player, State};
use fabric_ui::{Color, Rect, TextureId, Ui, vec2};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use taskproxy::app::AppCtx;
use taskproxy::services::page_media::{MediaKind, kind_of};
use taskproxy::services::web_media::{self, is_web_address};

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

/// A picture or video a page shows on a line of its own: `![alt](address "settings")`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Media {
    pub alt: String,
    /// A path from the project's root, or an https address.
    pub path: String,
    /// At most this wide, in points (`width: 960`).
    pub width: Option<f32>,
    /// What a video shows until Play: the one given (`poster: clip.jpg`), else the same name as the video's with
    /// `.jpg`, when there is one.
    pub poster: Option<String>,
}

impl Media {
    /// Whether it's from the web.
    pub fn is_web(&self) -> bool {
        is_web_address(&self.path)
    }

    /// Its name: its alt text, else its file's name.
    pub fn label(&self) -> String {
        if self.alt.is_empty() { file_name(&self.path).to_string() } else { self.alt.clone() }
    }

    /// What's shown under it in a gallery: its alt text, unless that's only its file's name, as a pasted picture's is.
    fn caption(&self) -> Option<&str> {
        let (alt, file) = (self.alt.trim(), file_name(&self.path));
        let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        (!alt.is_empty() && alt != file && alt != stem).then_some(alt)
    }

    /// Whether it's a picture or a video, by its file's extension.
    pub fn kind(&self) -> MediaKind {
        kind_of(file_name(&self.path))
    }
}

/// An address's file name, without a query or fragment.
fn file_name(address: &str) -> &str {
    let address = address.split(['?', '#']).next().unwrap_or(address);
    address.rsplit('/').next().unwrap_or(address)
}

/// An address in a page (from the page's file, or https) as a path from the project's root or the web address; None
/// for one out of the project, from the computer's root, or of another kind (`data:`, `http:`).
fn resolve(address: &str) -> Option<String> {
    if is_web_address(address) {
        return Some(address.to_string());
    }
    if address.is_empty() || address.contains(':') || address.starts_with('/') || address.starts_with('\\') {
        return None;
    }
    from_root(address)
}

/// The settings after an address (`"width: 960; poster: clip.jpg"`), by name.
fn settings(title: &str) -> Vec<(String, String)> {
    title
        .split([';', ','])
        .filter_map(|part| part.split_once(':'))
        .map(|(name, value)| (name.trim().to_lowercase(), value.trim().to_string()))
        .collect()
}

/// A line that's only a picture or video of the project or the web: its name, address and settings.
pub fn media_line(line: &str) -> Option<Media> {
    let line = line.trim();
    let rest = line.strip_prefix("![")?;
    let (alt, rest) = rest.split_once("](")?;
    let inner = rest.strip_suffix(')')?;
    if alt.contains(']') {
        return None;
    }
    // (`<path with spaces>`, and a `"title"` after the path, as markdown has them)
    let (address, title) = match inner.strip_prefix('<') {
        Some(quoted) => quoted.split_once('>')?,
        None => inner.trim().split_once(char::is_whitespace).unwrap_or((inner.trim(), "")),
    };
    let title = title.trim().trim_matches(|c| c == '"' || c == '\'');
    let path = resolve(address.trim())?;
    let found = settings(title);
    let get = |name: &str| found.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
    let width = get("width").and_then(|w| w.trim_end_matches("px").trim().parse::<f32>().ok()).filter(|w| *w >= 16.0);
    let mut media = Media { alt: alt.to_string(), path, width, poster: None };
    match media.kind() {
        MediaKind::Other => return None,
        MediaKind::Image => {}
        MediaKind::Video => {
            media.poster = match get("poster") {
                Some(poster) => resolve(poster),
                None => {
                    let (stem, after) = match media.path.find(['?', '#']) {
                        Some(at) => media.path.split_at(at),
                        None => (media.path.as_str(), ""),
                    };
                    stem.rsplit_once('.').map(|(stem, _)| format!("{stem}.jpg{after}"))
                }
            };
        }
    }
    Some(media)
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
    /// A file included, read, with its size and last change when it was.
    Include(String, Result<String, String>, Option<Stamp>),
    /// A file included, its size and last change now.
    Checked(String, Option<Stamp>),
    Video(String, Result<Clip, String>),
}

pub struct PageMedia {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Loaded>>>,
    /// Pictures (and videos' posters) by path or address.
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
    /// A web address to open in the browser (a picture's or video's not loaded from the web).
    pub open_url: Option<String>,
    /// The picture or video opened larger, in a dialog.
    pub large: Option<Media>,
    /// The gallery the one opened larger is in, and its place there (empty: it's in none).
    among: (Vec<Media>, usize),
    /// Why a picture couldn't be copied.
    copy_notes: Arc<Mutex<Vec<String>>>,
    /// Project files included in the page (`taskproxy-include`), by path.
    includes: HashMap<String, Included>,
}

/// A file's size and last change.
type Stamp = (u64, Option<std::time::SystemTime>);

/// A project file included in the page, read again when it changes (a script writing results the page shows).
struct Included {
    /// What was read: None until it first is. Kept while it's read again.
    text: Option<Result<String, String>>,
    /// Its size and last change when read.
    stamp: Option<Stamp>,
    /// When it was last read or looked at.
    checked: Instant,
    /// Whether it's being read or looked at now.
    busy: bool,
}

/// A file included, as it's shown.
fn read_included(app: &AppCtx, path: &str) -> Result<String, String> {
    let bytes = taskproxy::shell_view::project_file_bytes(app, path, MOST_INCLUDED)?;
    String::from_utf8(bytes).map(|text| text.replace('\r', "")).map_err(|_| String::from("It isn't text."))
}

/// How often a file included is looked at for a change, while the page shows it.
const CHECK_INCLUDED: std::time::Duration = std::time::Duration::from_secs(1);

/// The most of a file included in a page.
const MOST_INCLUDED: u64 = 1024 * 1024;

/// How wide a gallery's thumbnails are, unless its pictures say.
pub const THUMBNAIL: f32 = 200.0;

impl PageMedia {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> PageMedia {
        PageMedia { app, wake, inbox: Arc::default(), images: HashMap::new(), video: None, player: None, unused: Vec::new(), note: None, open_in_files: None, open_url: None, large: None, among: Default::default(), copy_notes: Arc::default(), includes: HashMap::new() }
    }

    /// Lets every picture and video go (another page, or another project): freed on the next frame.
    pub fn clear(&mut self) {
        for preview in self.images.drain().map(|(_, p)| p) {
            if let Preview::Shown { texture, .. } = preview {
                self.unused.push(texture);
            }
        }
        self.large = None;
        self.includes.clear();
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
                Loaded::Include(path, result, stamp) => {
                    if let Some(included) = self.includes.get_mut(&path) {
                        included.text = Some(result);
                        included.stamp = stamp;
                        included.checked = Instant::now();
                        included.busy = false;
                    }
                }
                Loaded::Checked(path, stamp) => {
                    let Some(included) = self.includes.get_mut(&path) else { continue };
                    if stamp == included.stamp {
                        included.checked = Instant::now();
                        included.busy = false;
                    } else {
                        self.read_include(path);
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

    /// Whether the open project shows pictures, videos and websites from the web.
    pub fn web_allowed(&self) -> bool {
        web_media::allowed(&self.app)
    }

    /// Turns the open project's choice to show pictures and videos from the web on or off.
    pub fn allow_web(&self, on: bool) {
        let Some((id, _)) = taskproxy::shell_view::project_value(&self.app, web_media::CHOICE) else { return };
        let (app, wake) = (self.app.clone(), self.wake.clone());
        let notes = self.copy_notes.clone();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let args = taskproxy::commands::Args::new(serde_json::json!({ "id": id, "patch": { "set": { web_media::CHOICE: on } }, "screen": "native-pages" }));
            let result = match args {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            if let (Err(err), Ok(mut notes)) = (result, notes.lock()) {
                notes.push(format!("The choice couldn't be kept: {err}"));
            }
            wake();
        });
    }

    /// The picture or video `media` names, on a line of its own.
    pub fn ui(&mut self, ui: &mut Ui, media: &Media) {
        if media.is_web() && !self.web_allowed() {
            self.not_loaded_ui(ui, media);
            return;
        }
        match media.kind() {
            MediaKind::Image => {
                let most = media.width.unwrap_or(f32::INFINITY).min(ui.available_width());
                if let Some(r) = self.picture_ui(ui, media, vec2(most, f32::INFINITY)) {
                    self.picture_menu(ui, &r, media);
                }
            }
            _ => self.video_ui(ui, media),
        }
    }

    /// A `taskproxy-include` block (`src: ../docs/steps.md`, or one of Web UI's documents at
    /// `https://cdn.myfi.ws/d/...`): the markdown file it names drawn in its place, as the page's own prose is, and
    /// read again when a project file changes (looked at once a second). A link clicked in it, for the page to follow.
    pub fn include_ui(&mut self, ui: &mut Ui, settings: &str, key: &str) -> Option<String> {
        // (Ids of its own: two includes drawn together never share what's kept of their blocks)
        ui.push_id(("include", key), |ui| self.include_in(ui, settings, key))
    }

    fn include_in(&mut self, ui: &mut Ui, settings: &str, key: &str) -> Option<String> {
        let src = crate::site_view::block_settings(settings).get("src").cloned().unwrap_or_default();
        let src = src.trim();
        if taskproxy::services::cdn_docs::doc_name(src).is_some() {
            return crate::webui_md::ui(ui, key, &[crate::webui_md::Block::Remote(src.to_string())]);
        }
        let Some(path) = resolve(src).filter(|p| !is_web_address(p)) else {
            crate::widgets::alert(ui, "This include block needs a src: setting with a markdown file of the project (from this page's file, as ../../docs/steps.md), or one of Web UI's documents at https://cdn.myfi.ws/d/.", "warning", false);
            return None;
        };
        match self.includes.get(&path) {
            None => {
                self.includes.insert(path.clone(), Included { text: None, stamp: None, checked: Instant::now(), busy: true });
                self.read_include(path.clone());
            }
            // Changed since (a script writing what the page shows): looked at once a second, off the window's thread
            Some(included) if !included.busy && included.checked.elapsed() >= CHECK_INCLUDED => self.check_include(path.clone()),
            Some(_) => {}
        }
        ui.ctx().request_repaint_after(CHECK_INCLUDED.as_secs_f64());
        let mut ticked = None;
        let link = match self.includes.get(&path).and_then(|i| i.text.as_ref()) {
            // (Drawn from what's kept, never a copy of it each frame: a file included can be a megabyte)
            Some(Ok(text)) => {
                // (Its links are from its own folder)
                let base = crate::pages::links::base_of(&path);
                let reading = crate::webui_md::Reading { base: Some(&base), ..crate::webui_md::Reading::WEB };
                let (link, task) = crate::webui_md::with_tasks(|| crate::webui_md::prose_ui(ui, &format!("{key}#{path}"), text, reading));
                ticked = task;
                link
            }
            Some(Err(err)) => {
                crate::widgets::alert(ui, &format!("{path} can't be included: {err}"), "warning", false);
                None
            }
            _ => {
                ui.weak(&format!("Reading {path}…"));
                None
            }
        };
        if let Some(ticked) = ticked {
            self.tick_include(path, ticked.task);
        }
        link
    }

    /// Ticks (or unticks) task number `task` of the file included, in the file itself: shown at once, and read again
    /// when it can't be written. A file changed since it was shown isn't written: it's shown as it is now.
    fn tick_include(&mut self, path: String, task: usize) {
        use taskproxy::services::whole_files;
        let Some(included) = self.includes.get_mut(&path) else { return };
        let Some(Ok(shown)) = included.text.clone() else { return };
        let Some(now) = crate::webui_md::toggle_prose_task(&shown, task, crate::webui_md::Reading::WEB) else { return };
        included.text = Some(Ok(now));
        // (Not looked at until it's written: it would show as it was)
        included.busy = true;
        let (app, inbox, wake, notes) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), self.copy_notes.clone());
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let write = async {
                let bytes = taskproxy::shell_view::project_file_bytes(&app, &path, MOST_INCLUDED)?;
                let base = whole_files::hash_of(&bytes);
                let text = String::from_utf8(bytes).map_err(|_| String::from("It isn't text."))?;
                if text.replace('\r', "") != shown {
                    return Err(format!("{path} changed since it was shown, so the box wasn't changed. It's shown as it is now."));
                }
                // (In the file's own text, its line endings kept)
                let read = |text: &str| crate::webui_md::prose_tasks(&text.replace('\r', ""), crate::webui_md::Reading::WEB);
                let contents = fabric_ui::widgets::toggle_task_read(&text, task, read).ok_or_else(|| format!("The box couldn't be found in {path}."))?;
                let args = taskproxy::commands::Args::new(serde_json::json!({ "filePath": path, "contents": contents, "base": base }))?;
                taskproxy::commands::from_window(&app, crate::host::WINDOW, "save_project_file", args).await.map_err(|err| format!("{path} couldn't be saved: {err}"))
            };
            if let (Err(err), Ok(mut notes)) = (write.await, notes.lock()) {
                notes.push(err);
            }
            // (Read as it is now, written or not)
            let stamp = taskproxy::shell_view::project_file_stamp(&app, &path).ok();
            let result = read_included(&app, &path);
            PageMedia::push(&inbox, &wake, Loaded::Include(path, result, stamp));
        });
    }

    /// Reads a file included, off the window's thread: its size and last change first, so a change made while it's
    /// read is seen at the next look.
    fn read_include(&mut self, path: String) {
        if let Some(included) = self.includes.get_mut(&path) {
            included.busy = true;
        }
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn_blocking(move || {
            let stamp = taskproxy::shell_view::project_file_stamp(&app, &path).ok();
            let result = read_included(&app, &path);
            PageMedia::push(&inbox, &wake, Loaded::Include(path, result, stamp));
        });
    }

    /// Looks at whether a file included changed since it was read, off the window's thread. The window is woken only
    /// for a change: an unchanged file is noted at the next frame, which the page asks for each `CHECK_INCLUDED`, so
    /// pages side by side never redraw the window once more each for nothing.
    fn check_include(&mut self, path: String) {
        let Some(included) = self.includes.get_mut(&path) else { return };
        included.busy = true;
        let read = included.stamp;
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn_blocking(move || {
            let stamp = taskproxy::shell_view::project_file_stamp(&app, &path).ok();
            let changed = stamp != read;
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Loaded::Checked(path, stamp));
            }
            if changed {
                wake();
            }
        });
    }

    /// Pictures and videos on lines next to each other: a grid of thumbnails the same size, each with its caption
    /// under it, opened larger when clicked.
    pub fn gallery_ui(&mut self, ui: &mut Ui, items: &[Media]) {
        let allowed = self.web_allowed();
        // (Every one as much room under it as the tallest caption takes, so the rows line up)
        let (size, gap, widest) = (ui.theme().text_size, 4.0, ui.available_width().max(48.0));
        let under = items
            .iter()
            .filter_map(|media| Some(ui.layout_text(media.caption()?, size, Some(media.width.unwrap_or(THUMBNAIL).min(widest))).size.y + gap * 2.0))
            .fold(0.0, f32::max);
        ui.horizontal_wrapped(|ui| {
            for (at, media) in items.iter().enumerate() {
                let side = media.width.unwrap_or(THUMBNAIL).min(widest);
                ui.push_id(("gallery", at), |ui| {
                    if media.is_web() && !allowed {
                        ui.vertical(|ui| self.not_loaded_ui(ui, media));
                        return;
                    }
                    let shows = match media.kind() {
                        MediaKind::Image => Some(media.path.clone()),
                        _ => self.poster(media, allowed).map(String::from),
                    };
                    let cell = ui.allocate(vec2(side, side + under));
                    let rect = Rect::from_min_size(cell.min, vec2(side, side));
                    if let Some(caption) = media.caption() {
                        let room = Rect::from_min_max(vec2(rect.min.x, rect.max.y + gap), cell.max);
                        ui.child_ui(room, fabric_ui::Direction::Vertical).wrapped_label(caption);
                    }
                    let id = ui.make_id(("thumb", &media.path));
                    let r = ui.interact(rect, id, fabric_ui::Sense::CLICK);
                    ui.paint_rect(rect, ui.theme().group_bg, ui.theme().radius);
                    if let Some(shows) = shows
                        && let Some((texture, width, height)) = self.texture(ui, &shows)
                    {
                        let scale = (side / width).min(side / height);
                        let size = vec2(width * scale, height * scale);
                        let at = Rect::from_min_size(rect.center() - size * 0.5, size);
                        ui.paint_image(texture, at, Color::WHITE);
                    } else if media.kind() == MediaKind::Image {
                        let reading = matches!(self.images.get(&media.path), Some(Preview::Reading) | None);
                        let text = if reading { format!("Reading {}…", media.label()) } else { format!("{} can't be shown", media.label()) };
                        let (size, weak) = (ui.theme().text_size * 0.85, ui.theme().weak_text);
                        let galley = ui.layout_text(&text, size, Some(side - 16.0));
                        ui.paint_galley(rect.min + vec2(8.0, 8.0), &galley, weak);
                    }
                    if media.kind() == MediaKind::Video {
                        let play = Rect::from_min_size(rect.center() - vec2(20.0, 20.0), vec2(40.0, 40.0));
                        crate::icons::paint(ui, "play|fill", play, Color::WHITE);
                    }
                    let name = format!("Open {} larger", media.label());
                    ui.access(&r, fabric_ui::Role::Button, &name);
                    ui.tooltip(&r, &name);
                    if r.hovered {
                        ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
                    }
                    if r.clicked() {
                        self.large = Some(media.clone());
                        self.among = (items.to_vec(), at);
                    }
                    if media.kind() == MediaKind::Image {
                        self.picture_menu(ui, &r, media);
                    }
                });
            }
        });
    }

    /// The picture or video opened larger, in a dialog over the page; one of a gallery with its caption, its place in
    /// it, and Previous and Next (the Left and Right keys too).
    pub fn large_ui(&mut self, ui: &mut Ui) {
        let Some(media) = self.large.clone() else { return };
        let (items, at) = self.among.clone();
        let gallery = items.len() > 1;
        let mut open = true;
        // (One title for all of a gallery: a dialog is told apart by its title, so one titled for each picture would
        // close and open again at each)
        let title = if gallery { String::from("Gallery") } else { media.label() };
        let window = ui.ctx().window_rect().map_or(800.0, |r| r.height());
        let mut to = None;
        fabric_ui::widgets::Dialog::new(&title).width(1400.0).show(ui, &mut open, |ui| {
            let mut room = vec2(ui.available_width(), ui.available_width() * 0.7);
            if gallery {
                // (Short enough for what's under it to show too, and as tall for each picture as the tallest of them,
                // so Next stays under the pointer)
                room.y = room.y.min(window - 260.0).max(120.0);
                let (mut tallest, allowed) = (0.0_f32, self.web_allowed());
                for item in items.iter().filter(|item| item.kind() == MediaKind::Image && (!item.is_web() || allowed)) {
                    if let Some((_, width, height)) = self.texture(ui, &item.path) {
                        tallest = tallest.max(height * (room.x / width).min(room.y / height).min(1.0));
                    }
                }
                room.y = if tallest > 0.0 { tallest } else { room.y };
            }
            match media.kind() {
                MediaKind::Image if gallery => {
                    let area = ui.allocate(room);
                    let wide = self.texture(ui, &media.path).map_or(room.x, |(_, width, height)| width * (room.x / width).min(room.y / height).min(1.0));
                    let start = vec2(area.min.x + (room.x - wide) * 0.5, area.min.y);
                    let mut c = ui.child_ui(Rect::from_min_max(start, area.max), fabric_ui::Direction::Vertical);
                    if let Some(r) = self.picture_ui(&mut c, &media, room) {
                        self.picture_menu(&mut c, &r, &media);
                    }
                }
                MediaKind::Image => {
                    if let Some(r) = self.picture_ui(ui, &media, room) {
                        self.picture_menu(ui, &r, &media);
                    }
                }
                _ => ui.push_id(("large", &media.path), |ui| self.video_ui(ui, &media)),
            }
            if !gallery {
                if crate::widgets::button(ui, "Close", "primary").clicked() {
                    ui.close_dialog();
                }
                return;
            }
            ui.wrapped_label(&media.label());
            ui.horizontal(|ui| {
                if crate::widgets::button(ui, "Close", "secondary").clicked() {
                    ui.close_dialog();
                }
                let place = format!("{} of {}", at + 1, items.len());
                let gap = ui.theme().item_spacing.x;
                let size = ui.theme().text_size;
                let w = crate::widgets::icon_buttons_width(ui, &["Previous", "Next"], gap) + ui.layout_text(&place, size, None).size.x + gap;
                ui.add_space((ui.available_width() - w).max(0.0));
                if ui.add_enabled(at > 0, |ui| crate::widgets::icon_button(ui, "arrow|rotate:180", "Previous", "primary")).clicked() {
                    to = at.checked_sub(1);
                }
                crate::widgets::row_label(ui, &place);
                if ui.add_enabled(at + 1 < items.len(), |ui| crate::widgets::icon_button(ui, "arrow", "Next", "primary")).clicked() {
                    to = Some(at + 1);
                }
            });
            // (After what's in the dialog, so a control that uses the keys itself has them first)
            if ui.consume_plain_key(fabric_ui::Key::Left) {
                to = at.checked_sub(1);
            }
            if ui.consume_plain_key(fabric_ui::Key::Right) {
                to = Some(at + 1);
            }
        });
        let next = to.and_then(|to| Some((to, items.get(to)?.clone())));
        if next.is_none() && open {
            return;
        }
        if self.video.as_ref().is_some_and(|(p, _)| *p == media.path) {
            self.stop();
        }
        match next.filter(|_| open) {
            Some((to, media)) => {
                self.large = Some(media);
                self.among.1 = to;
                ui.request_repaint();
            }
            None => {
                self.large = None;
                self.among = Default::default();
            }
        }
    }

    /// A picture or video from the web the project doesn't load: its name and address, with Load from the Web.
    fn not_loaded_ui(&mut self, ui: &mut Ui, media: &Media) {
        ui.weak(&media.label());
        if crate::widgets::link(ui, &media.path).clicked() {
            self.open_url = Some(media.path.clone());
        }
        let r = crate::widgets::button(ui, "Load from the Web", "secondary");
        ui.tooltip(&r, "Show this project's pictures and videos from the web. Loading one tells its server this computer's address.");
        if r.clicked() {
            self.allow_web(true);
        }
    }

    /// A video's poster to show: none from the web while the project doesn't load from it (asked anyway, its refusal
    /// was kept, and the poster never showed once the web was allowed, 2026-12-10).
    fn poster<'a>(&self, media: &'a Media, web_allowed: bool) -> Option<&'a str> {
        media.poster.as_deref().filter(|poster| web_allowed || !is_web_address(poster))
    }

    /// Starts reading the picture at `path` (of the project, or the web) once.
    fn read_picture(&mut self, path: &str) {
        if self.images.contains_key(path) {
            return;
        }
        self.images.insert(path.to_string(), Preview::Reading);
        let (app, inbox, wake, path) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), path.to_string());
        if is_web_address(&path) {
            taskproxy::app::spawn(async move {
                let result = match web_media::fetch(&app, &path, web_media::MOST_PICTURE_BYTES).await {
                    Ok(bytes) => taskproxy::app::spawn_blocking(move || crate::files::preview::decode_image(&bytes)).await.unwrap_or_else(|err| Err(err.to_string())),
                    Err(err) => Err(err),
                };
                PageMedia::push(&inbox, &wake, Loaded::Image(path, result));
            });
        } else {
            taskproxy::app::spawn_blocking(move || {
                let result = read_image(&app, &path);
                PageMedia::push(&inbox, &wake, Loaded::Image(path, result));
            });
        }
    }

    /// The picture at `path` as a texture with its size, once it's read; reading it the first time.
    fn texture(&mut self, ui: &mut Ui, path: &str) -> Option<(TextureId, f32, f32)> {
        self.read_picture(path);
        let preview = self.images.get_mut(path)?;
        if let Preview::Decoded(image) = preview {
            let image = std::mem::replace(image, fabric_ui::images::DecodedImage { width: 0, height: 0, rgba: Vec::new() });
            let (width, height, see_through) = (image.width, image.height, crate::files::preview::see_through(&image));
            *preview = match ui.ctx().load_image(width, height, image.rgba) {
                Some(texture) => Preview::Shown { texture, width, height, see_through },
                None => Preview::Failed(String::from("This picture has no pixels to show.")),
            };
        }
        match preview {
            Preview::Shown { texture, width, height, .. } => Some((*texture, *width as f32, *height as f32)),
            _ => None,
        }
    }

    /// A picture fitted within `room` and never drawn larger than it is, clicked to open larger; or why it can't
    /// show.
    fn picture_ui(&mut self, ui: &mut Ui, media: &Media, room: fabric_ui::Vec2) -> Option<fabric_ui::Response> {
        let label = media.label();
        match self.texture(ui, &media.path) {
            Some((texture, width, height)) => {
                let scale = (room.x / width).min(room.y / height).min(1.0);
                let r = ui.image_labeled(texture, vec2(width * scale, height * scale), &label);
                let r = ui.interact(r.rect, ui.make_id(("picture", &media.path)), fabric_ui::Sense::CLICK);
                if self.large.as_ref() != Some(media) {
                    ui.tooltip(&r, "Open the picture larger");
                    if r.clicked() {
                        self.large = Some(media.clone());
                        self.among = Default::default();
                    }
                }
                Some(r)
            }
            None => {
                match self.images.get(&media.path) {
                    Some(Preview::Failed(err)) => {
                        let err = err.clone();
                        self.cant_show(ui, media, &format!("{label} can't be shown: {err}"));
                    }
                    _ => {
                        ui.weak(&format!("Reading {label}…"));
                    }
                }
                None
            }
        }
    }

    /// A picture's right-click menu: Copy image, as the web page's pictures offered.
    fn picture_menu(&mut self, ui: &mut Ui, r: &fabric_ui::Response, media: &Media) {
        if ui.context_menu(r, |ui| ui.menu_item("Copy image").clicked()) == Some(true) {
            self.copy_image(&media.path);
        }
    }

    /// Copies the picture at `path` (of the project, or the web) to the clipboard.
    fn copy_image(&self, path: &str) {
        let (app, wake, path) = (self.app.clone(), self.wake.clone(), path.to_string());
        let notes = self.copy_notes.clone();
        taskproxy::app::spawn(async move {
            let read = if is_web_address(&path) {
                web_media::fetch(&app, &path, web_media::MOST_PICTURE_BYTES).await
            } else {
                let (app, path) = (app.clone(), path.clone());
                taskproxy::app::spawn_blocking(move || taskproxy::shell_view::project_file_bytes(&app, &path, crate::files::preview::MOST_IMAGE_BYTES)).await.map_err(|err| err.to_string()).and_then(|r| r)
            };
            let result = match read.and_then(crate::files::preview::copyable_picture) {
                Ok(bytes) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "copy_image", taskproxy::commands::Args::raw(bytes, HashMap::new())).await.map(|_| ()),
                Err(err) => Err(err),
            };
            if let (Err(err), Ok(mut notes)) = (result, notes.lock()) {
                notes.push(err);
            }
            wake();
        });
    }

    /// Says why a picture or video can't show here: with Open in Files for the project's, and its address for the
    /// web's.
    fn cant_show(&mut self, ui: &mut Ui, media: &Media, why: &str) {
        crate::widgets::alert(ui, why, "warning", false);
        if media.is_web() {
            if crate::widgets::link(ui, &media.path).clicked() {
                self.open_url = Some(media.path.clone());
            }
        } else if crate::widgets::link(ui, "Open in Files").clicked() {
            self.open_in_files = Some(media.path.clone());
        }
    }

    fn read_video(&self, path: &str) {
        let (app, inbox, wake, path) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), path.to_string());
        taskproxy::app::spawn(async move {
            let result = if is_web_address(&path) {
                match web_media::fetch(&app, &path, web_media::MOST_VIDEO_BYTES).await {
                    Ok(bytes) => taskproxy::app::spawn_blocking(move || crate::files::video::read_clip(&bytes)).await.unwrap_or_else(|err| Err(err.to_string())),
                    Err(err) => Err(err),
                }
            } else {
                // (A project's own, of any size, is read from its file as it plays)
                let (app, path) = (app.clone(), path.clone());
                taskproxy::app::spawn_blocking(move || crate::files::video::read_clip_file(&app, &path)).await.unwrap_or_else(|err| Err(err.to_string()))
            };
            PageMedia::push(&inbox, &wake, Loaded::Video(path, result));
        });
    }

    fn video_ui(&mut self, ui: &mut Ui, media: &Media) {
        let (label, path) = (media.label(), media.path.as_str());
        if !may_play_natively(file_name(path)) {
            let why = format!("Task Proxy can't play {label} here: it plays WebM, Matroska, MP4, MOV and IVF videos in VP8, VP9, AV1, H.264 or HEVC.");
            self.cant_show(ui, media, &why);
            return;
        }
        let room = media.width.unwrap_or(960.0).min(ui.available_width());
        let active = self.video.as_ref().is_some_and(|(p, _)| p == path);
        if !active {
            // Not read until it's played: its poster, else a box the video's place, with Play
            let width = room.min(640.0);
            let allowed = self.web_allowed();
            let poster = self.poster(media, allowed).map(String::from).and_then(|poster| self.texture(ui, &poster));
            let rect = match poster {
                Some((texture, w, h)) => {
                    let scale = (room / w).min(1.0);
                    let rect = ui.allocate(vec2(w * scale, h * scale));
                    ui.paint_image(texture, rect, Color::WHITE);
                    rect
                }
                None => {
                    let rect = ui.allocate(vec2(width, width * 9.0 / 16.0));
                    ui.paint_rect(rect, Color::BLACK.alpha(0.85), ui.theme().radius);
                    rect
                }
            };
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
                let why = format!("{label} can't be played here: {err}");
                self.cant_show(ui, media, &why);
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
        let scale = (room / width).min(1.0);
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
        if ui.push_id(("video-position", path), |ui| crate::files::sound::position_bar(ui, &mut at, duration)).changed() {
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

/// The pieces of markdown outside a page (a task's fields, a markdown editor's preview): its prose, and the pictures
/// and videos on lines of their own (outside code blocks), in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Prose(String),
    Media(Media),
}

/// `text` split into its prose and its pictures and videos (`media_line`), lines in code blocks left as prose.
pub fn pieces(text: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut prose: Vec<&str> = Vec::new();
    let mut fence: Option<&str> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        match fence {
            Some(f) if trimmed.starts_with(f) => fence = None,
            Some(_) => {}
            None if trimmed.starts_with("```") => fence = Some("```"),
            None if trimmed.starts_with("~~~") => fence = Some("~~~"),
            None => {
                if let Some(media) = media_line(line) {
                    if !prose.is_empty() {
                        out.push(Piece::Prose(prose.join("\n")));
                        prose.clear();
                    }
                    out.push(Piece::Media(media));
                    continue;
                }
            }
        }
        prose.push(line);
    }
    if !prose.is_empty() {
        out.push(Piece::Prose(prose.join("\n")));
    }
    out
}

thread_local! {
    /// The pictures and videos shown by `markdown_ui` on this thread, with the project they're from: let go when
    /// another opens.
    static SHOWN: std::cell::RefCell<Option<(String, PageMedia)>> = const { std::cell::RefCell::new(None) };
}

/// The prose in `found`.
fn prose_of(found: &[Piece]) -> impl Iterator<Item = &str> {
    found.iter().filter_map(|piece| match piece {
        Piece::Prose(prose) => Some(prose.as_str()),
        Piece::Media(_) => None,
    })
}

/// `text`, markdown `markdown_ui` draws, with its task number `task` (`webui_md::with_tasks`) ticked or unticked.
pub fn toggle_task(text: &str, task: usize) -> Option<String> {
    fabric_ui::widgets::toggle_task_read(text, task, tasks)
}

/// Whether each task in `text` is done, in order, as `markdown_ui` numbers them.
pub fn tasks(text: &str) -> Vec<bool> {
    prose_of(&pieces(text)).flat_map(|prose| crate::webui_md::markdown_tasks(prose, crate::webui_md::Reading::WEB)).collect()
}

/// Markdown outside a page drawn as `webui_md::markdown_ui` draws it, with its pictures and videos on lines of their
/// own shown and played as a page's are (files dropped into a task's fields, `.taskproxy/files`): a link clicked, or
/// `/files` when Open in Files was pressed for a file it can't show (opened there).
pub fn markdown_ui(ui: &mut Ui, app: &AppCtx, text: &str) -> Option<String> {
    let found = pieces(text);
    if !found.iter().any(|p| matches!(p, Piece::Media(_))) {
        return crate::webui_md::markdown_ui(ui, text);
    }
    let project = taskproxy::shell_view::open_project(app).map(|p| p.path).unwrap_or_default();
    let count = |prose: &str| crate::webui_md::markdown_tasks(prose, crate::webui_md::Reading::WEB).len();
    crate::webui_md::with_tasks_of(text, prose_of(&found), count, || SHOWN.with(|shown| {
        let mut shown = shown.borrow_mut();
        if shown.as_ref().is_none_or(|(p, _)| *p != project) {
            if let Some((_, mut was)) = shown.take() {
                was.clear();
            }
            // (Woken by the services' host, which draws the window again on anything it's told)
            let host = app.clone();
            let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || host.host().emit(crate::ui::REDRAW, &serde_json::Value::Null, None));
            *shown = Some((project.clone(), PageMedia::new(app.clone(), wake)));
        }
        let (_, media) = shown.as_mut()?;
        media.tick(ui);
        let mut link = None;
        for (at, piece) in found.iter().enumerate() {
            match piece {
                Piece::Prose(prose) => link = ui.push_id(("prose", at), |ui| crate::webui_md::markdown_ui(ui, prose)).or(link),
                Piece::Media(m) => ui.push_id(("media", at, &m.path), |ui| media.ui(ui, m)),
            }
        }
        media.large_ui(ui);
        if let Some(note) = media.note.take() {
            crate::widgets::alert(ui, &note, "warning", false);
        }
        if let Some(url) = media.open_url.take() {
            link = Some(url);
        }
        if let Some(path) = media.open_in_files.take() {
            crate::files::open_in_files(app, &path);
            link = Some(String::from("/files"));
        }
        link
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};

    #[test]
    fn a_line_of_only_a_projects_picture_or_video_is_media() {
        // (From the page's file in .taskproxy/pages, as the web app read them)
        let at = |line: &str| media_line(line).map(|m| (m.alt, m.path));
        assert_eq!(at("![Shot](../media/shot.png)"), Some((String::from("Shot"), String::from(".taskproxy/media/shot.png"))));
        assert_eq!(at("  ![](../../docs/clip.webm \"A clip\")  "), Some((String::new(), String::from("docs/clip.webm"))));
        assert_eq!(at("![a](<../../my media/a b.png>)"), Some((String::from("a"), String::from("my media/a b.png"))));
        assert_eq!(at("![a](./b.png)"), Some((String::from("a"), String::from(".taskproxy/pages/b.png"))));
        // From the web: https only, with its width, and a video's poster given or beside it
        let web = media_line("![Site](https://example.com/shots/a.webp \"width: 960\")").unwrap();
        assert_eq!((web.path.as_str(), web.width), ("https://example.com/shots/a.webp", Some(960.0)));
        let clip = media_line("![Clip](https://example.com/v/clip.mp4?x=1)").unwrap();
        assert_eq!(clip.poster.as_deref(), Some("https://example.com/v/clip.jpg?x=1"));
        let clip = media_line("![Clip](../media/clip.webm \"poster: ../media/still.png; width: 300px\")").unwrap();
        assert_eq!((clip.poster.as_deref(), clip.width), (Some(".taskproxy/media/still.png"), Some(300.0)));
        assert_eq!(media_line("![a](../media/a.png \"A picture\")").unwrap().width, None, "a title that isn't settings sets nothing");
        for not in ["![x](http://example.com/a.png)", "![x](https://example.com/notes.pdf)", "![x](data:image/png;base64,AA)", "![x](../../../outside.png)", "![x](/etc/a.png)", "Text ![x](a.png)", "![x](../media/notes.pdf)", "[x](a.png)"] {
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
            m.ui(ui, &media_line("![Shot](../../.taskproxy/media/shot.png)").unwrap());
            m.ui(ui, &media_line("![Clip](../../.taskproxy/media/clip.webm)").unwrap());
            m.ui(ui, &media_line("![Old](../../.taskproxy/media/old.avi)").unwrap());
        });
        h.set_size(vec2(900.0, 1200.0)).step();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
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
            m.ui(ui, &media_line("![Clip](../../.taskproxy/media/clip.mp4)").unwrap());
        });
        h.set_size(vec2(900.0, 1200.0)).step();
        h.click(Role::Button, "Play Clip").step();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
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
        assert!(h.query(Role::Slider, "Position").is_some());
    }

    /// A picture from the web loads only once the project allows it (a trusted project does until switched off),
    /// downloaded through the computer; pictures on lines next to each other are a gallery, and a picture clicked
    /// opens larger.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_picture_from_the_web_loads_once_allowed_and_a_gallery_opens_one_larger() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let played = taskproxy::os::play(&app);
        let png: &[u8] = &[
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0, 244, 34, 127, 138, 0, 0, 0, 16, 73, 68, 65, 84, 120, 156, 99, 96, 96, 248, 255, 255, 63, 144, 0, 0, 15, 249, 3,
            253, 29, 51, 51, 112, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ];
        for name in ["a", "b", "c"] {
            played.answer(&format!("https://example.com/{name}.png"), 200, png.to_vec());
        }
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let parts = crate::pages::parts("![A](https://example.com/a.png)\n\n![B](https://example.com/b.png)\n![C](https://example.com/c.png)");
        assert!(matches!(&parts[..], [crate::pages::Part::Media(_), crate::pages::Part::Gallery(items)] if items.len() == 2), "{parts:?}");
        let media = std::rc::Rc::new(std::cell::RefCell::new(PageMedia::new(app.clone(), Arc::new(|| {}))));
        let drawn = media.clone();
        let mut h = Harness::new(move |ui| {
            let mut m = drawn.borrow_mut();
            m.tick(ui);
            m.large_ui(ui);
            for part in &parts {
                match part {
                    crate::pages::Part::Media(one) => m.ui(ui, one),
                    crate::pages::Part::Gallery(items) => m.gallery_ui(ui, items),
                    _ => {}
                }
            }
        });
        h.set_size(vec2(900.0, 1200.0)).step();
        // (Not trusted: nothing asked of the web until Load from the Web)
        assert!(played.asked().is_empty(), "nothing asked of the web before it's allowed");
        assert!(!media.borrow().shown("https://example.com/a.png"));
        h.click(Role::Button, "Load from the Web").step();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !(media.borrow().shown("https://example.com/a.png") && media.borrow().shown("https://example.com/c.png")) {
                h.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the pictures shown: {}", h.tree().dump()));
        h.step();
        assert!(h.query(Role::Image, "A").is_some());
        h.click(Role::Button, "Open C larger").step();
        h.get(Role::Dialog, "Gallery");
        h.get_label("2 of 2");
        h.click(Role::Button, "Close").steps(2);
        assert!(media.borrow().large.is_none());
        h.click(Role::Image, "A").step();
        h.get(Role::Dialog, "A");
        assert!(h.query(Role::Button, "Next").is_none(), "a picture on its own has no others beside it");
        h.click(Role::Button, "Close").steps(2);
        // Kept: read again from the data folder with the server gone
        played.answer("https://example.com/a.png", 404, Vec::new());
        assert!(web_media::fetch(&app, "https://example.com/a.png", web_media::MOST_PICTURE_BYTES).await.is_ok());
    }

    /// A gallery's pictures have their captions under them (none for a name that's only the file's), and one opened
    /// larger goes to the next and back, by the buttons and the keys, stopping at each end, in the same dialog.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_gallery_shows_captions_and_goes_from_one_picture_to_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let lines = "![Dwarf](../media/one.png)\n![pasted-2](../media/pasted-2.png)\n![High Elves](../media/three.png)";
        let parts = crate::pages::parts(lines);
        let [crate::pages::Part::Gallery(items)] = &parts[..] else { panic!("one gallery: {parts:?}") };
        let items = items.clone();
        assert_eq!(items.iter().map(Media::caption).collect::<Vec<_>>(), [Some("Dwarf"), None, Some("High Elves")]);
        let media = std::rc::Rc::new(std::cell::RefCell::new(PageMedia::new(app, Arc::new(|| {}))));
        let drawn = media.clone();
        let mut h = Harness::new(move |ui| {
            let mut m = drawn.borrow_mut();
            m.large_ui(ui);
            m.gallery_ui(ui, &items);
        });
        h.set_size(vec2(900.0, 800.0)).step();
        h.get_label("Dwarf");
        h.get_label("High Elves");
        assert!(!h.all(Role::Label).iter().any(|n| n.label == "pasted-2"));
        // (Where a row has no room for another, it goes on the next as large, 2026-12-16: it shrank to what was left)
        h.set_size(vec2(500.0, 800.0)).step();
        let thumbs: Vec<Rect> = ["Dwarf", "pasted-2", "High Elves"].iter().map(|name| h.get(Role::Button, &format!("Open {name} larger")).rect).collect();
        assert!(thumbs.iter().all(|r| r.size() == thumbs[0].size()) && thumbs[2].min.y > thumbs[0].max.y, "{thumbs:?}");
        h.set_size(vec2(900.0, 800.0)).step();
        h.click(Role::Button, "Open Dwarf larger").steps(2);
        let at = || media.borrow().large.as_ref().map(Media::label).unwrap_or_default();
        h.get_label("1 of 3");
        h.press(fabric_ui::Key::Left).steps(2);
        assert_eq!(at(), "Dwarf", "nothing before the first");
        h.click(Role::Button, "Next").steps(2);
        assert_eq!(at(), "pasted-2");
        h.press(fabric_ui::Key::Right).steps(2);
        assert_eq!(at(), "High Elves");
        h.get_label("3 of 3");
        h.press(fabric_ui::Key::Right).steps(2);
        assert_eq!(at(), "High Elves", "nothing after the last");
        h.click(Role::Button, "Previous").steps(2);
        assert_eq!(at(), "pasted-2");
        h.get(Role::Dialog, "Gallery");
        h.press(fabric_ui::Key::Escape).steps(2);
        assert!(media.borrow().large.is_none());
    }

    /// A `taskproxy-include` block draws the markdown file it names: a file of the project, from the page's file, or
    /// one of Web UI's documents at cdn.myfi.ws (read through the computer and kept); anything else says what it needs.
    /// A project file changed while shown (a script writing results the page shows) is drawn as it is now.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_include_block_draws_the_file_it_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/steps.md"), "## Shared Steps\r\n\r\nRun the tests. See [more](more.md).\r\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let played = taskproxy::os::play(&app);
        played.answer("https://cdn.myfi.ws/d/content/test-guide.md", 200, b"## Test Guide\n\nEvery test passes every time.".to_vec());
        crate::webui_md::init(&app, Arc::new(|| {}));
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let media = std::rc::Rc::new(std::cell::RefCell::new(PageMedia::new(app, Arc::new(|| {}))));
        let drawn = media.clone();
        let mut h = Harness::new(move |ui| {
            let mut m = drawn.borrow_mut();
            m.tick(ui);
            m.include_ui(ui, "src: ../../docs/steps.md", "a");
            m.include_ui(ui, "src: https://cdn.myfi.ws/d/content/test-guide.md", "b");
            m.include_ui(ui, "src: https://example.com/x.md", "c");
        });
        h.set_size(vec2(900.0, 1200.0)).step();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while h.query(Role::Heading, "Shared Steps").is_none() || h.query(Role::Heading, "Test Guide").is_none() {
                h.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("both included: {}", h.tree().dump()));
        let tree = h.tree().dump();
        assert!(h.query(Role::Link, "more").is_some(), "its links to files are links: {tree}");
        assert!(tree.contains("Run the tests.") && tree.contains("Every test passes every time."), "{tree}");
        assert!(tree.contains("This include block needs a src:"), "a web address elsewhere isn't read: {tree}");

        std::fs::write(root.join("docs/steps.md"), "## Steps Changed\n\nRun the benchmarks again.\n").unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while h.query(Role::Heading, "Steps Changed").is_none() {
                h.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("read again once changed: {}", h.tree().dump()));
        let tree = h.tree().dump();
        assert!(tree.contains("Run the benchmarks again.") && !tree.contains("Shared Steps"), "{tree}");
    }

    /// A task ticked in a file a page includes is ticked in that file, its line endings kept, each of two ticked at
    /// once.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_task_ticked_in_an_included_file_is_written_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        let file = root.join("docs/steps.md");
        std::fs::write(&file, "- [ ] One\r\n- [x] Two\r\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let media = std::rc::Rc::new(std::cell::RefCell::new(PageMedia::new(app, Arc::new(|| {}))));
        let drawn = media.clone();
        let mut h = Harness::new(move |ui| {
            let mut m = drawn.borrow_mut();
            m.tick(ui);
            m.include_ui(ui, "src: ../../docs/steps.md", "a");
        });
        h.set_size(vec2(900.0, 600.0)).step();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while h.query(Role::CheckBox, "Two").is_none() {
                h.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("included: {}", h.tree().dump()));
        h.click(Role::CheckBox, "One").step();
        h.click(Role::CheckBox, "Two").step();
        assert_eq!(h.query(Role::CheckBox, "One").unwrap().toggled, Some(true.into()), "shown at once");
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while std::fs::read_to_string(&file).unwrap() != "- [x] One\r\n- [ ] Two\r\n" {
                h.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("written: {:?}, {:?}", std::fs::read_to_string(&file), media.borrow().note));
    }

    /// Tasks around a picture are numbered through the whole text, and ticked where they're written.
    #[test]
    fn tasks_around_pictures_are_numbered_through_the_text() {
        let text = "- [ ] One\n\n![A](.taskproxy/files/a.png)\n\n- [x] Two";
        assert_eq!(pieces(text).len(), 3);
        assert_eq!(tasks(text), vec![false, true]);
        assert_eq!(toggle_task(text, 1), Some(text.replace("[x]", "[ ]")));
        let found = pieces(text);
        let mut h = Harness::new_state(
            move |ui, seen: &mut Vec<usize>| {
                let count = |prose: &str| crate::webui_md::markdown_tasks(prose, crate::webui_md::Reading::WEB).len();
                let (_, ticked) = crate::webui_md::with_tasks(|| {
                    crate::webui_md::with_tasks_of(text, prose_of(&found), count, || {
                        for prose in prose_of(&found) {
                            crate::webui_md::markdown_ui(ui, prose);
                        }
                    })
                });
                seen.extend(ticked.map(|t| t.task));
            },
            Vec::new(),
        );
        h.step();
        h.click(Role::CheckBox, "Two").step();
        assert_eq!(h.state(), &vec![1]);
    }

    /// A project's video with a poster from the web shows no poster while the project doesn't load from the web, and
    /// shows it once it does (2026-12-10: it was asked for anyway, refused, and the refusal kept, so it never showed).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_videos_poster_from_the_web_shows_once_the_web_is_allowed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let played = taskproxy::os::play(&app);
        let png: &[u8] = &[
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0, 244, 34, 127, 138, 0, 0, 0, 16, 73, 68, 65, 84, 120, 156, 99, 96, 96, 248, 255, 255, 63, 144, 0, 0, 15, 249, 3,
            253, 29, 51, 51, 112, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ];
        played.answer("https://example.com/still.png", 200, png.to_vec());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let media = std::rc::Rc::new(std::cell::RefCell::new(PageMedia::new(app.clone(), Arc::new(|| {}))));
        let drawn = media.clone();
        let clip = media_line("![Clip](../media/clip.webm \"poster: https://example.com/still.png\")").unwrap();
        let mut h = Harness::new(move |ui| {
            let mut m = drawn.borrow_mut();
            m.tick(ui);
            m.ui(ui, &clip);
        });
        h.set_size(vec2(900.0, 1200.0));
        crate::ui::settle(&mut h);
        assert!(!media.borrow().images.contains_key("https://example.com/still.png"), "not asked for while the web is off");
        media.borrow().allow_web(true);
        crate::ui::settle(&mut h);
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !media.borrow().shown("https://example.com/still.png") {
                h.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the poster shown once allowed: {}", h.tree().dump()));
    }
}
