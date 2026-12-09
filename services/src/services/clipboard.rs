//! Copies images and text to the system clipboard.
//!
//! WebKitGTK's own Copy Image, and the Clipboard API in the page, report success on Wayland but leave nothing other
//! apps can paste, so the window sends what it copies here on every platform. The clipboard lives on its own thread for the
//! life of the app: on Linux the app that copied serves the image to whoever pastes, so it must stay alive.

use crate::os::{Clip, Os, Pasted};
use std::borrow::Cow;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// The largest image downloaded for copying.
const MAX_DOWNLOAD: usize = 50 * 1024 * 1024;

type Job = (Clip, Sender<Result<(), String>>);

static CLIPBOARD: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();

fn clipboard() -> Sender<Job> {
    CLIPBOARD
        .get_or_init(|| {
            let (send, receive) = channel::<Job>();
            std::thread::spawn(move || {
                let mut clipboard = None;
                for (content, reply) in receive {
                    if clipboard.is_none() {
                        clipboard = arboard::Clipboard::new().ok();
                    }
                    let result = match (clipboard.as_mut(), content) {
                        (Some(clipboard), Clip::Image { width, height, rgba }) => clipboard
                            .set_image(arboard::ImageData { width, height, bytes: Cow::Owned(rgba) })
                            .map_err(|err| format!("The image could not be copied: {err}")),
                        (Some(clipboard), Clip::Text(text)) => clipboard
                            .set_text(text)
                            .map_err(|err| format!("The text could not be copied: {err}")),
                        (Some(clipboard), Clip::Html { html, text }) => clipboard
                            .set_html(html, Some(text))
                            .map_err(|err| format!("The page could not be copied: {err}")),
                        (Some(clipboard), Clip::Files(files)) => clipboard
                            .set()
                            .file_list(&files)
                            .map_err(|err| format!("The file could not be copied: {err}")),
                        (None, _) => Err("The clipboard could not be reached.".to_string()),
                    };
                    let _ = reply.send(result);
                }
            });
            Mutex::new(send)
        })
        .lock()
        .map(|send| send.clone())
        .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
}

/// An image file's pixels, from PNG, JPEG, WebP, or GIF bytes.
pub(crate) fn decode(bytes: &[u8]) -> Result<arboard::ImageData<'static>, String> {
    let image = image::load_from_memory(bytes)
        .map_err(|err| format!("The image could not be read: {err}"))?
        .to_rgba8();
    let (width, height) = image.dimensions();
    Ok(arboard::ImageData {
        width: width as usize,
        height: height as usize,
        bytes: Cow::Owned(image.into_raw()),
    })
}

/// An image file's bytes as what goes on the clipboard.
fn image_clip(bytes: &[u8]) -> Result<Clip, String> {
    let image = decode(bytes)?;
    Ok(Clip::Image {
        width: image.width,
        height: image.height,
        rgba: image.bytes.into_owned(),
    })
}

/// Puts `clip` on this computer's clipboard (`Os::clipboard_put` on this computer). The clipboard lives on a thread
/// of its own for the life of the app.
pub(crate) fn put_here(clip: Clip) -> Result<(), String> {
    let (reply, result) = channel();
    clipboard()
        .send((clip, reply))
        .map_err(|_| "The clipboard could not be reached.".to_string())?;
    result
        .recv()
        .map_err(|_| "The clipboard could not be reached.".to_string())?
}

/// This computer's clipboard's text (`Os::clipboard_text`).
pub(crate) fn text_here() -> Result<String, String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|err| format!("The clipboard could not be reached: {err}"))?;
    Ok(clipboard.get_text().unwrap_or_default())
}

/// What this computer's clipboard holds for a page (`Os::clipboard_media`): a picture (as PNG) or files copied in a
/// file manager, but only when it holds no text, which the text field pastes itself.
pub(crate) fn media_here() -> Result<Pasted, String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|err| format!("The clipboard could not be reached: {err}"))?;
    if clipboard.get_text().is_ok_and(|text| !text.trim().is_empty()) {
        return Ok(Pasted::Nothing);
    }
    if let Ok(files) = clipboard.get().file_list()
        && !files.is_empty()
    {
        return Ok(Pasted::Files(files));
    }
    match clipboard.get_image() {
        Ok(image) => png_of(image.width as u32, image.height as u32, image.bytes.into_owned()).map(Pasted::Image),
        Err(_) => Ok(Pasted::Nothing),
    }
}

/// Whether an image address may be downloaded for copying: any https site, or a file this app's own file server
/// serves. Nothing else on this computer is asked.
pub(crate) fn may_download(url: &str, file_server_base: Option<&str>) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    file_server_base.is_some_and(|base| url.starts_with(&format!("{base}/")))
}

/// Runs `work` with the computer `app` uses, on a thread that may wait.
async fn with_os<T: Send + 'static>(
    os: Arc<dyn Os>,
    work: impl FnOnce(&dyn Os) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    crate::app::spawn_blocking(move || work(os.as_ref()))
        .await
        .map_err(|err| err.to_string())?
}

/// The clipboard's text (empty when it holds none), for a window that pastes it itself (the winit window's Ctrl+V).
pub async fn read_text(app: &crate::app::AppCtx) -> Result<String, String> {
    with_os(crate::os::of(app), |os| os.clipboard_text()).await
}

/// What the clipboard holds for a page (`page_media`).
pub(crate) async fn read_media(os: Arc<dyn Os>) -> Result<Pasted, String> {
    with_os(os, |os| os.clipboard_media()).await
}

/// RGBA pixels as a PNG file's bytes.
pub(crate) fn png_of(width: u32, height: u32, rgba: Vec<u8>) -> Result<Vec<u8>, String> {
    let image = image::RgbaImage::from_raw(width, height, rgba).ok_or_else(|| String::from("The pasted picture could not be read."))?;
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).map_err(|err| format!("The pasted picture could not be kept: {err}"))?;
    Ok(bytes.into_inner())
}

/// Copies text, such as the sign-in code.
pub async fn copy_text(app: &crate::app::AppCtx, text: String) -> Result<(), String> {
    with_os(crate::os::of(app), move |os| os.clipboard_put(Clip::Text(text))).await
}

/// Copies formatted text as HTML, with `text` for apps that only paste plain text.
pub async fn copy_html(app: &crate::app::AppCtx, html: String, text: String) -> Result<(), String> {
    with_os(crate::os::of(app), move |os| os.clipboard_put(Clip::Html { html, text })).await
}

/// Puts files on the clipboard, to paste where files go, such as a folder or an email.
pub(crate) fn copy_files(os: &dyn Os, files: Vec<std::path::PathBuf>) -> Result<(), String> {
    os.clipboard_put(Clip::Files(files))
}

/// Copies an image the window sends as the request's raw bytes.
pub async fn copy_image(app: &crate::app::AppCtx, bytes: Option<Vec<u8>>) -> Result<(), String> {
    let Some(bytes) = bytes else {
        return Err("The image was not sent.".to_string());
    };
    with_os(crate::os::of(app), move |os| os.clipboard_put(image_clip(&bytes)?)).await
}

/// Copies an image the window can't read itself, such as one from another website.
pub async fn copy_image_url(app: &crate::app::AppCtx, url: String) -> Result<(), String> {
    let base = crate::services::file_server::get_file_server_base().ok();
    if !may_download(&url, base.as_deref()) {
        return Err("Only images from https websites or this project can be copied.".to_string());
    }
    let os = crate::os::of(app);
    let answer = os
        .http_get(crate::os::HttpGet {
            url: url.clone(),
            headers: Vec::new(),
            most: MAX_DOWNLOAD,
            // (An https image never redirects to plain http, which could reach this computer's own services)
            https_only: url.starts_with("https://"),
            timeout: Duration::from_secs(30),
        })
        .await
        .map_err(|err| {
            if err.contains("larger than") {
                "The image is too large to copy.".to_string()
            } else {
                format!("The image could not be downloaded: {err}")
            }
        })?;
    if !answer.is_success() {
        return Err(format!("The image could not be downloaded: the server answered {}.", answer.status));
    }
    with_os(os, move |os| os.clipboard_put(image_clip(&answer.body)?)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 30, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn decodes_a_png_to_its_pixels() {
        let image = decode(&png(4, 3)).unwrap();
        assert_eq!((image.width, image.height), (4, 3));
        assert_eq!(image.bytes.len(), 4 * 3 * 4);
        assert_eq!(&image.bytes[..4], &[200, 30, 30, 255]);
    }

    /// A picture pasted is kept as a PNG of the same pixels.
    #[test]
    fn a_pasted_picture_is_kept_as_a_png_of_its_pixels() {
        let rgba = [1u8, 2, 3, 255, 4, 5, 6, 255].to_vec();
        let image = decode(&png_of(2, 1, rgba.clone()).unwrap()).unwrap();
        assert_eq!((image.width, image.height, image.bytes.into_owned()), (2, 1, rgba));
        assert!(png_of(3, 3, vec![0; 4]).is_err(), "too few pixels");
    }

    #[test]
    fn refuses_bytes_that_are_not_an_image() {
        assert!(decode(b"not an image").is_err());
    }

    #[test]
    fn downloads_only_https_and_this_apps_files() {
        let base = Some("http://127.0.0.1:4000/token");
        assert!(may_download("https://example.com/a.png", base));
        assert!(may_download(
            "http://127.0.0.1:4000/token/img%2Fa.png",
            base
        ));
        assert!(!may_download("http://127.0.0.1:4000/other/a.png", base));
        assert!(!may_download("http://127.0.0.1:4000/tokenx/a.png", base));
        assert!(!may_download("http://example.com/a.png", base));
        assert!(!may_download("file:///etc/passwd", base));
        assert!(!may_download("http://127.0.0.1:4000/token/a.png", None));
    }

    #[tokio::test]
    async fn text_pages_and_images_go_to_the_computers_clipboard() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let played = crate::os::play(&app);
        copy_text(&app, String::from("ABCD-1234")).await.unwrap();
        assert_eq!(played.clipboard(), Some(Clip::Text(String::from("ABCD-1234"))));
        assert_eq!(read_text(&app).await.unwrap(), "ABCD-1234");
        copy_html(&app, String::from("<b>Hi</b>"), String::from("Hi")).await.unwrap();
        assert_eq!(read_text(&app).await.unwrap(), "Hi");
        copy_image(&app, Some(png(2, 1))).await.unwrap();
        let Some(Clip::Image { width, height, rgba }) = played.clipboard() else { panic!("no image") };
        assert_eq!((width, height, &rgba[..4]), (2, 1, &[200u8, 30, 30, 255][..]));
        assert!(copy_image(&app, None).await.is_err());
        // An image from a website is downloaded through the computer, never by a test from the internet
        played.answer("https://example.com/a.png", 200, png(3, 3));
        copy_image_url(&app, String::from("https://example.com/a.png")).await.unwrap();
        assert!(matches!(played.clipboard(), Some(Clip::Image { width: 3, height: 3, .. })));
        assert!(copy_image_url(&app, String::from("https://example.com/missing.png")).await.is_err());
        assert!(copy_image_url(&app, String::from("http://example.com/a.png")).await.is_err());
    }

    /// An image from an https website is downloaded over https only, so a redirect can't lead it to plain http.
    #[tokio::test]
    async fn an_https_image_is_downloaded_over_https_only() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let played = crate::os::play(&app);
        played.answer("https://example.com/a.png", 200, png(1, 1));
        copy_image_url(&app, String::from("https://example.com/a.png")).await.unwrap();
        let asked = played.asked();
        assert_eq!(asked.len(), 1);
        assert!(asked[0].https_only, "{:?}", asked[0].url);
    }
}
