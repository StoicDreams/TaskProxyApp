//! Files' previews of images (PNG, JPEG, GIF and WebP), as the web Files shows them: read whole through the
//! services' checks (`shell_view::project_file_bytes`), decoded off the window's thread by Fabric UI's own decoders,
//! scaled down when larger than a texture may be, and given to the context with `load_image`, freed when the tab
//! closes or the screen starts again for another project.

use super::{Files, Incoming};
use fabric_ui::images::DecodedImage;
use fabric_ui::widgets::{Icon, RichText};
use fabric_ui::{TextureId, Ui, vec2};
use std::sync::{Arc, Mutex};

/// The largest image file read to preview.
pub const MOST_IMAGE_BYTES: u64 = 50 * 1024 * 1024;
/// The largest side an image is given to the GPU with: every device takes textures this large.
const MOST_SIDE: u32 = 4096;

/// A tab's image, from being read to being shown.
#[derive(Debug)]
pub enum Preview {
    Reading,
    /// Decoded, waiting for the next frame to give it to the context.
    Decoded(DecodedImage),
    Shown {
        texture: TextureId,
        width: u32,
        height: u32,
        /// Some of it can be seen through, so it's shown on a checkerboard.
        see_through: bool,
    },
    Failed(String),
}

/// Whether a file is a video or audio, by its name, as `isMediaFile` in app.js has them.
pub fn media_kind(path: &str) -> Option<&'static str> {
    let ext = path.rsplit_once('.')?.1.to_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi" | "wmv" | "mpg" | "mpeg" | "ogv" | "3gp" | "3g2" => Some("video"),
        "mp3" | "m4a" | "wav" | "flac" | "aac" | "ogg" | "oga" | "opus" | "weba" | "aif" | "aiff" => Some("audio"),
        _ => None,
    }
}

/// Whether `path` is a PDF, shown by the isolated web view's own viewer.
pub fn is_pdf(path: &str) -> bool {
    path.to_lowercase().ends_with(".pdf")
}

/// A file's address on the local file server, as `projectFileUrl` in app.js makes it.
pub fn file_url(base: &str, path: &str) -> String {
    format!("{base}/{}", url::form_urlencoded::byte_serialize(path.replace('\\', "/").as_bytes()).collect::<String>().replace('+', "%20"))
}

/// A page that plays a video or audio file from `url` with the player's own controls, for the isolated web view
/// (which runs no scripts in a preview). Until the media library plays them natively.
pub fn media_page(url: &str, kind: &str) -> String {
    let src = url.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"></head><body style=\"margin:0;background:#111;display:flex;align-items:center;justify-content:center;height:100vh\"><{kind} controls src=\"{src}\" style=\"max-width:100%;max-height:100vh\"></{kind}></body></html>"
    )
}

/// A text file Files can draw (Raw | Preview), by its name: markdown, an SVG, a Web UI icon, or HTML (in the
/// isolated web view, with no scripts and going nowhere).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drawn {
    Markdown,
    Svg,
    WebUiIcon,
    Html,
}

pub fn drawn_kind(path: &str) -> Option<Drawn> {
    let lower = path.to_lowercase();
    if lower.ends_with(".md") || lower.ends_with(".markdown") {
        Some(Drawn::Markdown)
    } else if lower.ends_with(".svg") {
        Some(Drawn::Svg)
    } else if lower.ends_with(".webui") {
        Some(Drawn::WebUiIcon)
    } else if lower.ends_with(".html") || lower.ends_with(".htm") {
        Some(Drawn::Html)
    } else {
        None
    }
}

/// A text file drawn, with the text it was drawn from, so it's made again only when that changes.
pub struct Drawing {
    text: String,
    made: Made,
    /// Where its picture is (an SVG's, an icon's), as last drawn.
    shown: Option<fabric_ui::Rect>,
}

impl Drawing {
    /// The picture it shows, when one is uploaded (freed when the drawing goes).
    pub fn texture(&self) -> Option<fabric_ui::TextureId> {
        match &self.made {
            Made::Picture(Svg::Ready(Ok(picture))) => picture.texture,
            _ => None,
        }
    }
}

/// An SVG's picture: drawn off the window's thread (a large or hostile file takes a while at `SVG_PREVIEW_PX`), then
/// ready, or why it can't be.
enum Svg {
    Drawing(Arc<Mutex<Option<Result<Picture, String>>>>),
    Ready(Result<Picture, String>),
}

impl Svg {
    /// Starts drawing `text` off the window's thread.
    fn start(text: &str) -> Svg {
        let slot: Arc<Mutex<Option<Result<Picture, String>>>> = Arc::default();
        let (given, text) = (slot.clone(), text.to_string());
        drop(taskproxy::app::spawn_blocking(move || {
            let made = unpanicked(|| svg_picture(&text));
            if let Ok(mut slot) = given.lock() {
                *slot = Some(made);
            }
        }));
        Svg::Drawing(slot)
    }

    /// Ready once its drawing has come.
    fn poll(&mut self) {
        if let Svg::Drawing(slot) = self
            && let Some(made) = slot.lock().ok().and_then(|mut slot| slot.take())
        {
            *self = Svg::Ready(made);
        }
    }
}

#[cfg(test)]
thread_local! {
    /// SVG pictures drawn on this thread (a test's window thread draws none).
    static RASTERIZED_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// An SVG drawn in full colour, as a browser draws it: the pixels until they're uploaded, then the texture.
struct Picture {
    pixels: Option<DecodedImage>,
    texture: Option<fabric_ui::TextureId>,
    size: (u32, u32),
    see_through: bool,
}

/// How many pixels an SVG preview is drawn at, across its longer side.
const SVG_PREVIEW_PX: f32 = 1024.0;

/// `text`, an SVG, drawn in full colour at its own shape, `SVG_PREVIEW_PX` across its longer side.
fn svg_picture(text: &str) -> Result<Picture, String> {
    #[cfg(test)]
    RASTERIZED_HERE.with(|n| n.set(n.get() + 1));
    let (w, h) = fabric_ui::svg::size(text).map_err(|err| format!("{err:?}"))?;
    let scale = SVG_PREVIEW_PX / w.max(h).max(1.0);
    let size = (((w * scale).round() as u32).max(1), ((h * scale).round() as u32).max(1));
    let pixels = fabric_ui::svg::rasterize(text, size.0, size.1).map_err(|err| format!("{err:?}"))?;
    Ok(Picture { see_through: see_through(&pixels), pixels: Some(pixels), texture: None, size })
}

enum Made {
    Rich(RichText),
    Icon(Result<Icon, String>),
    Picture(Svg),
    /// The HTML, shared with the web view's request each frame rather than copied.
    Html(std::sync::Arc<str>),
}

/// Where a link in a markdown file at `from` leads: a web address as it is, or a file of the project from the
/// file's folder (without its `#part`). None for a link out of the project or to nowhere.
pub fn link_target(from: &str, url: &str) -> Option<Result<String, String>> {
    // (A link to a file of the project, as Fabric UI resolved it from the file's place, or as the file wrote it on
    // the scheme itself: read from the project's top like any other, so `..` can't climb out of it, 2026-12-10)
    let url = match url.strip_prefix(FILE_SCHEME).and_then(|rest| rest.strip_prefix(":///")) {
        Some(path) => format!("/{path}"),
        None if ["https://", "http://", "mailto:"].iter().any(|scheme| url.starts_with(scheme)) => {
            return Some(Ok(url.to_string()));
        }
        None => url.to_string(),
    };
    let path = taskproxy::services::page_import::percent_decode(url.split(['#', '?']).next().unwrap_or("")).replace('\\', "/");
    // (A page's link to another page is that page's file, beside it)
    let from_page = crate::files::markdown::is_page(from) && crate::shell::is_page_path(&path);
    let path = if from_page { format!("{}.md", &path[1..]) } else { path };
    if path.is_empty() || path.contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = if path.starts_with('/') {
        Vec::new()
    } else {
        from.rsplit_once('/')
            .map(|(dir, _)| dir.split('/').collect())
            .unwrap_or_default()
    };
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| Err(parts.join("/")))
}

/// The scheme a markdown file's links to the project's files resolve on.
const FILE_SCHEME: &str = "taskproxy-file";

/// Whether a file is an image Files previews, by its name.
pub fn is_image(path: &str) -> bool {
    let lower = path.to_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// `image` scaled down (nearest pixel) to fit `MOST_SIDE` a side, keeping its shape.
pub fn fit(image: DecodedImage) -> DecodedImage {
    let side = image.width.max(image.height);
    if side <= MOST_SIDE {
        return image;
    }
    let scale = MOST_SIDE as f64 / side as f64;
    let width = ((image.width as f64 * scale).round() as u32).max(1);
    let height = ((image.height as f64 * scale).round() as u32).max(1);
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        let from_y = ((y as f64 + 0.5) / scale) as u32;
        let row = from_y.min(image.height - 1) as usize * image.width as usize;
        for x in 0..width {
            let from_x = (((x as f64 + 0.5) / scale) as u32).min(image.width - 1) as usize;
            let at = (row + from_x) * 4;
            rgba.extend_from_slice(&image.rgba[at..at + 4]);
        }
    }
    DecodedImage {
        width,
        height,
        rgba,
    }
}

/// Draws `text`, a file at `path` of `kind` (Raw | Preview's Preview), made again only when the text changes
/// (`drawing` keeps it): markdown as rich text, an SVG or Web UI icon as its picture, HTML in the isolated web view
/// (`key`, with no scripts and going nowhere). The link clicked in markdown, as written, when one is.
pub fn draw_text(ui: &mut Ui, sites: &mut crate::site_view::Sites, key: &str, path: &str, kind: Drawn, text: &str, drawing: &mut Option<Drawing>) -> Option<String> {
    if drawing.as_ref().is_none_or(|d| d.text != text) {
        if let Some(texture) = drawing.as_ref().and_then(Drawing::texture) {
            ui.ctx().free_image(texture);
        }
        let made = match kind {
            // (Links to the project's files are from the file's own place, on a scheme of their own)
            Drawn::Markdown => {
                let base = format!("{FILE_SCHEME}:///{path}");
                let links = fabric_ui::widgets::MarkdownLinks {
                    base: Some(&base),
                    schemes: &["https", "http", "mailto", FILE_SCHEME],
                };
                Made::Rich(fabric_ui::widgets::markdown_with(text, &links).selectable(true))
            }
            // (In full colour, gradients and filters included, as a browser shows it)
            Drawn::Svg => Made::Picture(Svg::start(text)),
            Drawn::WebUiIcon => Made::Icon(Icon::from_webui(text).map_err(|err| err.to_string())),
            Drawn::Html => Made::Html(std::sync::Arc::from(text)),
        };
        *drawing = Some(Drawing { text: text.to_string(), made, shown: None });
    }
    let name = path.rsplit('/').next().unwrap_or_default().to_string();
    let mut clicked = None;
    let mut shown = None;
    if let Some(Drawing { made: Made::Picture(svg), .. }) = drawing.as_mut() {
        svg.poll();
        if let Svg::Ready(Ok(picture)) = svg
            && let Some(pixels) = picture.pixels.take()
        {
            picture.texture = ui.ctx().load_image(pixels.width, pixels.height, pixels.rgba);
        }
    }
    match drawing.as_ref().map(|d| &d.made) {
        // HTML in the isolated web view, as tall as the room there is
        Some(Made::Html(html)) => {
            let height = ui.available_height().max(120.0);
            sites.html_ui(ui, key, html.clone(), height, "previews");
        }
        Some(Made::Rich(rich)) => {
            ui.scroll_area(("preview", path), f32::INFINITY, |ui| {
                clicked = ui.rich_label(rich).clicked_link;
            });
        }
        Some(Made::Icon(Ok(icon))) => {
            let size = ui.available_width().min(ui.available_height()).clamp(16.0, 512.0);
            shown = Some(ui.icon_labeled(icon, size, &name).rect);
        }
        Some(Made::Picture(Svg::Ready(Ok(Picture { texture: Some(texture), size: (w, h), see_through, .. })))) => {
            let room = ui.available_width().min(ui.available_height()).clamp(16.0, 512.0);
            let scale = room / (*w).max(*h).max(1) as f32;
            shown = Some(picture_on_checks(ui, *texture, vec2(*w as f32 * scale, *h as f32 * scale), &name, *see_through));
        }
        Some(Made::Picture(Svg::Ready(Ok(_)))) => {}
        // (Looked at again a moment later: the drawing wakes nothing)
        Some(Made::Picture(Svg::Drawing(_))) => {
            ui.weak("Drawing…");
            ui.ctx().request_repaint_after(0.05);
        }
        Some(Made::Icon(Err(err))) | Some(Made::Picture(Svg::Ready(Err(err)))) => {
            ui.wrapped_label(&format!("This can't be drawn: {err}"));
        }
        None => {}
    }
    if let Some(drawing) = drawing {
        drawing.shown = shown;
    }
    clicked
}

/// Reads an image file of the open project and decodes it, fitted to what a texture may be (off the window's thread).
pub fn read_image(app: &taskproxy::app::AppCtx, path: &str) -> Result<DecodedImage, String> {
    taskproxy::shell_view::project_file_bytes(app, path, MOST_IMAGE_BYTES).and_then(|bytes| decode_image(&bytes))
}

/// An image file's bytes decoded, or an SVG drawn, fitted to what a texture may be (off the window's thread).
pub fn decode_image(bytes: &[u8]) -> Result<DecodedImage, String> {
    unpanicked(|| {
        if let Some(text) = svg_text(bytes) {
            return svg_at_own_size(text).map_err(|err| format!("This image couldn't be read: {err}"));
        }
        fabric_ui::images::decode(bytes)
            .map(fit)
            .map_err(|err| format!("This image couldn't be read: {err:?}"))
    })
}

/// A file's text, when it's an SVG.
fn svg_text(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?.trim_start_matches('\u{feff}').trim_start();
    (text.starts_with('<') && text.contains("<svg")).then_some(text)
}

/// `text`, an SVG, drawn as wide as its `width` says, as a browser shows it in a page; one with no width in pixels,
/// which a browser stretches to its room, is drawn large.
fn svg_at_own_size(text: &str) -> Result<DecodedImage, String> {
    let (w, h) = fabric_ui::svg::size(text).map_err(|err| format!("{err:?}"))?;
    let root = text.split_once("<svg").and_then(|(_, rest)| rest.split_once('>')).map_or("", |(root, _)| root);
    let width = root
        .split_ascii_whitespace()
        .find_map(|attr| attr.strip_prefix("width="))
        .and_then(|value| value.trim_matches(['"', '\'', '/']).trim_end_matches("px").parse::<f32>().ok())
        .filter(|width| width.is_finite() && *width > 0.0);
    let scale = width.map_or(SVG_PREVIEW_PX / w.max(h), |width| width / w).min(MOST_SIDE as f32 / w.max(h));
    let side = |units: f32| ((units * scale).round() as u32).max(1);
    fabric_ui::svg::rasterize(text, side(w), side(h)).map_err(|err| format!("{err:?}"))
}

/// A picture file's bytes as the clipboard takes them: an SVG drawn into a PNG, any other as it is.
pub fn copyable_picture(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    if svg_text(&bytes).is_none() {
        return Ok(bytes);
    }
    let image = decode_image(&bytes)?;
    taskproxy::services::png_of(image.width, image.height, image.rgba)
}

/// Runs a decoder on a file's bytes, off the window's thread: a decoder that panics on a file it doesn't expect gives
/// a reason, so what waits for it says so rather than "Reading…" for good.
pub fn unpanicked<T>(decode: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(decode)).unwrap_or_else(|panic| Err(format!("This file couldn't be read{}.", panic_reason(&*panic))))
}

/// What a caught panic said, as " (its message)", or nothing when it said nothing readable.
pub fn panic_reason(panic: &(dyn std::any::Any + Send)) -> String {
    let why = panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_default();
    if why.is_empty() { String::new() } else { format!(" ({why})") }
}

/// Whether any of an image's pixels can be seen through.
pub fn see_through(image: &DecodedImage) -> bool {
    image.rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[3] < 255)
}

/// A picture named `name`, on a checkerboard when some of it can be seen through, as image editors show one: a faint or
/// dark picture straight on the page looked like nothing was drawn (2026-12-26: a shadow on a dark theme). Where it is.
pub fn picture_on_checks(ui: &mut Ui, texture: TextureId, size: fabric_ui::Vec2, name: &str, see_through: bool) -> fabric_ui::Rect {
    if see_through {
        let at = fabric_ui::Rect::from_min_size(ui.cursor(), size);
        checks(ui, at);
    }
    ui.image_labeled(texture, size, name).rect
}

/// The most squares a checkerboard has along a side.
const MOST_CHECKS: f32 = 48.0;

/// A checkerboard of two greys over `rect`, which both dark and light pictures show on.
fn checks(ui: &mut Ui, rect: fabric_ui::Rect) {
    let grey = |g: f32| fabric_ui::Color::rgb(g, g, g);
    ui.paint_rect(rect, grey(0.78), 0.0);
    let side = (rect.width().max(rect.height()) / MOST_CHECKS).max(8.0);
    let (across, down) = ((rect.width() / side).ceil() as usize, (rect.height() / side).ceil() as usize);
    for y in 0..down {
        for x in (y % 2..across).step_by(2) {
            let min = rect.min + vec2(x as f32 * side, y as f32 * side);
            let max = vec2((min.x + side).min(rect.max.x), (min.y + side).min(rect.max.y));
            ui.paint_rect(fabric_ui::Rect::from_min_max(min, max), grey(0.59), 0.0);
        }
    }
}

/// An image (`preview`, as read) fitted to the room there is and never drawn larger than it is, named `name`.
/// Where its picture is, once shown.
pub fn image_ui(ui: &mut Ui, preview: &mut Option<Preview>, name: &str) -> Option<fabric_ui::Rect> {
    if let Some(Preview::Decoded(image)) = preview {
        let image = std::mem::replace(image, DecodedImage { width: 0, height: 0, rgba: Vec::new() });
        let (width, height, see_through) = (image.width, image.height, see_through(&image));
        *preview = Some(match ui.ctx().load_image(image.width, image.height, image.rgba) {
            Some(texture) => Preview::Shown { texture, width, height, see_through },
            None => Preview::Failed(String::from("This image has no pixels to show.")),
        });
    }
    match preview {
        Some(Preview::Reading) | Some(Preview::Decoded(_)) => {
            ui.weak("Reading…");
        }
        Some(Preview::Failed(err)) => {
            ui.wrapped_label(err);
        }
        Some(Preview::Shown { texture, width, height, see_through }) => {
            let see_through = *see_through;
            let (texture, width, height) = (*texture, *width as f32, *height as f32);
            ui.weak(&format!("{width} × {height} pixels"));
            let (room_w, room_h) = (ui.available_width(), ui.available_height());
            let scale = (room_w / width).min(room_h / height).min(1.0);
            return Some(picture_on_checks(ui, texture, vec2(width * scale, height * scale), name, see_through));
        }
        None => {}
    }
    None
}

impl Files {
    /// A markdown file, an SVG or a Web UI icon drawn from its text as it is in the editor.
    pub(super) fn drawn_ui(&mut self, ui: &mut Ui, at: usize, kind: Drawn) {
        let tab = &mut self.tabs[at];
        let Some(text) = tab.text_now() else {
            return;
        };
        let path = tab.path.clone();
        let clicked = draw_text(ui, &mut self.sites, &format!("files:{path}"), &path, kind, &text, &mut tab.drawing);
        if let Some(rect) = tab.drawing.as_ref().and_then(|d| d.shown) {
            self.picture_ui(ui, &path, rect);
        }
        match clicked.and_then(|url| link_target(&path, &url)) {
            Some(Ok(url)) => {
                self.call(
                    "open_url",
                    serde_json::json!({ "url": url }),
                    |result| match result {
                        Ok(_) => Incoming::Wake,
                        Err(err) => Incoming::Failed(err),
                    },
                )
            }
            Some(Err(file)) => self.open(&file),
            None => {}
        }
    }

    /// Reads and decodes an image file for its tab.
    pub(super) fn read_image(&self, path: &str) {
        let (app, answers, path) = (self.app.clone(), self.answers(), path.to_string());
        taskproxy::app::spawn_blocking(move || {
            let result = read_image(&app, &path);
            answers.push(Incoming::Decoded { path, result });
        });
    }

    /// The tab's image, fitted to the room there is and never drawn larger than it is.
    pub(super) fn image_ui(&mut self, ui: &mut Ui, at: usize) {
        let name = self.tabs[at].path.rsplit('/').next().unwrap_or_default().to_string();
        if let Some(rect) = image_ui(ui, &mut self.tabs[at].image, &name) {
            let path = self.tabs[at].path.clone();
            self.picture_ui(ui, &path, rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A decoder that panics on a file (on a thread off the window's) gives a reason, so the image, sound or video
    /// waiting for it says it can't be read rather than "Reading…" for good.
    #[test]
    fn a_decoder_that_panics_gives_a_reason() {
        let failed: Result<(), String> = unpanicked(|| panic!("index out of bounds"));
        assert_eq!(failed, Err(String::from("This file couldn't be read (index out of bounds).")));
        let failed: Result<(), String> = unpanicked(|| std::panic::panic_any(7));
        assert_eq!(failed, Err(String::from("This file couldn't be read.")));
        assert_eq!(unpanicked(|| Ok(2)), Ok(2));
    }

    /// A page's SVG picture was refused as unreadable, though Files drew the same file (2027-01-01).
    #[test]
    fn an_svg_picture_is_drawn_at_its_width_and_copied_as_a_png() {
        let sized = br##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 20" width="30" height="60"><rect width="10" height="20" fill="#ff0000"/></svg>"##;
        let image = decode_image(sized).unwrap();
        assert_eq!((image.width, image.height, &image.rgba[..4]), (30, 60, &[255, 0, 0, 255][..]));
        let unsized_ = decode_image(br##"<svg viewBox="0 0 2 1" stroke-width="3"><path d="M0 0h2v1H0z"/></svg>"##).unwrap();
        assert_eq!((unsized_.width, unsized_.height), (1024, 512));
        let png = copyable_picture(sized.to_vec()).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        assert_eq!(copyable_picture(png.clone()).unwrap(), png);
        assert!(decode_image(b"<svg").is_err());
    }

    #[test]
    fn a_markdown_files_links_lead_to_the_web_or_to_files_of_the_project_from_its_folder() {
        assert_eq!(drawn_kind("docs/README.MD"), Some(Drawn::Markdown));
        assert_eq!(drawn_kind("art/logo.svg"), Some(Drawn::Svg));
        assert_eq!(drawn_kind("icons/plug.webui"), Some(Drawn::WebUiIcon));
        assert_eq!(drawn_kind("index.html"), Some(Drawn::Html));
        assert_eq!(media_kind("clip.MP4"), Some("video"));
        assert_eq!(media_kind("song.flac"), Some("audio"));
        assert_eq!(media_kind("notes.txt"), None);
        assert_eq!(file_url("http://127.0.0.1:9/t", "a b/c&d.mp4"), "http://127.0.0.1:9/t/a%20b%2Fc%26d.mp4");
        assert!(media_page("http://x/\"><script>", "video").contains("src=\"http://x/&quot;>&lt;script>\""));
        let to = |url: &str| link_target("docs/guide/README.md", url);
        assert_eq!(
            to("https://example.com/a"),
            Some(Ok("https://example.com/a".into()))
        );
        assert_eq!(
            to("setup.md#install"),
            Some(Err("docs/guide/setup.md".into()))
        );
        assert_eq!(to("../../src/./main.rs"), Some(Err("src/main.rs".into())));
        assert_eq!(to("/LICENSE"), Some(Err("LICENSE".into())));
        assert_eq!(to("../../../outside.md"), None);
        assert_eq!(to("#top"), None);
        assert_eq!(to("My%20File.md"), Some(Err("docs/guide/My File.md".into())));
        assert_eq!(to("javascript:alert(1)"), None);
        assert_eq!(
            link_target("a.md", "taskproxy-file:///docs/b.md#top"),
            Some(Err("docs/b.md".into()))
        );
    }

    /// A page's link to another page opens that page's file, beside it.
    #[test]
    fn a_link_to_a_page_is_its_file() {
        let id = "3b8e5d21-7c4f-4a90-b6e2-9d1f0a5c8e47";
        let link = format!("taskproxy-file:///{id}");
        assert_eq!(link_target(".taskproxy/pages/p.md", &link), Some(Err(format!(".taskproxy/pages/{id}.md"))));
        assert_eq!(link_target("docs/a.md", &link), Some(Err(id.to_string())), "only from a page");
    }

    /// A link a file writes on the project's own scheme is read from the project's top like any other: `..` can't
    /// climb out of the project, nor a drive or a backslash lead elsewhere (2026-12-10: it was taken as written).
    #[test]
    fn a_link_on_the_projects_scheme_stays_in_the_project() {
        let to = |url: &str| link_target("docs/README.md", url);
        assert_eq!(to("taskproxy-file:///../../etc/passwd"), None);
        assert_eq!(to("taskproxy-file:///docs/../../outside.md"), None);
        assert_eq!(to("taskproxy-file:///docs/./a/../b.md?x"), Some(Err("docs/b.md".into())));
        assert_eq!(to("taskproxy-file:///C:/Windows/win.ini"), None);
        assert_eq!(to("..\\..\\outside.md"), None);
        assert_eq!(to("taskproxy-file:///"), None);
    }

    /// An SVG file's preview is its picture in full colour, at its own shape, as a browser shows it: a red square
    /// on a wide blue one comes out red and blue, twice as wide as tall (not one colour, square).
    #[test]
    fn an_svg_is_previewed_in_its_own_colours_and_shape() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><rect width="200" height="100" fill="#0000ff"/><rect x="20" y="20" width="40" height="40" fill="#ff0000"/></svg>"##;
        let picture = svg_picture(svg).unwrap();
        assert_eq!(picture.size, (1024, 512));
        let pixels = picture.pixels.unwrap();
        let at = |x: u32, y: u32| {
            let i = ((y * pixels.width + x) * 4) as usize;
            [pixels.rgba[i], pixels.rgba[i + 1], pixels.rgba[i + 2]]
        };
        assert_eq!(at(200, 200), [255, 0, 0]);
        assert_eq!(at(800, 400), [0, 0, 255]);
        // Drawn in Preview as an image named by the file, its picture drawn off the window's thread (2026-12-10: a
        // large or hostile SVG drawn at 1024 pixels held the window)
        let mut sites = crate::site_view::Sites::default();
        let mut drawing = None;
        let before = RASTERIZED_HERE.with(|n| n.get());
        let mut harness = fabric_ui::Harness::new(move |ui| {
            draw_text(ui, &mut sites, "k", "art/logo.svg", Drawn::Svg, svg, &mut drawing);
        });
        crate::ui::settle(&mut harness);
        assert!(harness.query(fabric_ui::Role::Image, "logo.svg").is_some(), "{}", harness.tree().dump());
        assert_eq!(RASTERIZED_HERE.with(|n| n.get()), before, "drawn on the window's thread");
    }

    /// A picture that's nearly all see-through and dark is seen on a dark page, an image's and an SVG's alike: it's on
    /// a checkerboard, where a solid one has none (2026-12-26: straight on the page, it looked like no picture at all).
    #[test]
    fn a_faint_dark_picture_is_seen_on_a_dark_page() {
        // The brightest pixel drawn over black, once the picture is shown
        let brightest = |mut harness: fabric_ui::Harness<'_>| {
            crate::ui::settle(&mut harness);
            let picture = harness.query(fabric_ui::Role::Image, "a").expect("the picture").rect;
            assert!(picture.width() >= 40.0, "{picture:?}");
            let out = harness.output().clone();
            let mut renderer = fabric_ui::SoftwareRenderer::new([600, 600], fabric_ui::ImageFormat::Rgba8);
            let pixels = renderer.render(&mut harness.ctx().fonts, &out, 1.0, fabric_ui::Color::BLACK).unwrap().to_vec();
            let (cx, cy) = (picture.center().x as usize, picture.center().y as usize);
            (cy - 10..cy + 10).flat_map(|y| (cx - 10..cx + 10).map(move |x| (y * 600 + x) * 4)).map(|i| pixels[i]).max().unwrap()
        };
        let image = |alpha: u8| {
            let mut preview = Some(Preview::Decoded(DecodedImage { width: 40, height: 40, rgba: [0, 0, 0, alpha].repeat(1600) }));
            brightest(fabric_ui::Harness::new(move |ui| {
                image_ui(ui, &mut preview, "a");
            }))
        };
        assert!(image(100) > 60, "a faint image can't be told from the page");
        assert_eq!(image(255), 0, "a solid one covers what's under it");
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40"><rect width="40" height="40" fill="#000" fill-opacity="0.4"/></svg>"##;
        let (mut sites, mut drawing) = (crate::site_view::Sites::default(), None);
        let drawn = brightest(fabric_ui::Harness::new(move |ui| {
            draw_text(ui, &mut sites, "k", "a", Drawn::Svg, svg, &mut drawing);
        }));
        assert!(drawn > 60, "a faint SVG can't be told from the page");
    }

    #[test]
    fn images_are_told_by_name_and_a_large_one_is_scaled_to_fit_keeping_its_shape() {
        assert!(is_image("art/Logo.PNG") && is_image("a.jpeg") && is_image("b.webp"));
        assert!(!is_image("notes.md") && !is_image("png"));
        let wide = DecodedImage {
            width: 8192,
            height: 2,
            rgba: (0..8192 * 2)
                .flat_map(|i| [(i % 256) as u8, 0, 0, 255])
                .collect(),
        };
        let fitted = fit(wide);
        assert_eq!((fitted.width, fitted.height), (4096, 1));
        assert_eq!(fitted.rgba.len(), 4096 * 4);
        let small = DecodedImage {
            width: 2,
            height: 1,
            rgba: vec![1, 2, 3, 4, 5, 6, 7, 8],
        };
        assert_eq!(fit(small.clone()), small);
    }
}
