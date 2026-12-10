//! Pictures and videos a page shows from a web address (`![alt](https://...)`): downloaded over https only, through
//! the computer (`Os::download`), refused past a size, and kept in the data folder's `web-media/` by the address's
//! SHA-256, so a page opened again doesn't download them again. The cache is kept under `MOST_CACHE`, the files
//! written longest ago going first.
//!
//! Loading one tells its server this computer's address, so each project has a choice, "Load pictures and videos
//! from the web" (`_webMedia` in its data): on for a trusted project until switched off, off for one not trusted
//! until switched on.

use crate::app::AppCtx;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The largest picture downloaded.
pub const MOST_PICTURE_BYTES: usize = 10 * 1024 * 1024;
/// The largest video downloaded.
pub const MOST_VIDEO_BYTES: usize = 200 * 1024 * 1024;
/// How much the cache keeps before it lets the oldest go.
const MOST_CACHE: u64 = 2 * 1024 * 1024 * 1024;
/// The project data key of the choice.
pub const CHOICE: &str = "_webMedia";

/// Whether `address` is one a page may show from the web: https, with a host.
pub fn is_web_address(address: &str) -> bool {
    address
        .strip_prefix("https://")
        .is_some_and(|rest| rest.split(['/', '?', '#']).next().is_some_and(|host| !host.is_empty() && !host.contains(char::is_whitespace)))
}

/// Whether the open project shows pictures and videos from the web: its choice, else whether it's trusted.
pub fn allowed(app: &AppCtx) -> bool {
    match crate::shell_view::project_value(app, CHOICE) {
        Some((_, Value::Bool(on))) => on,
        Some(_) => crate::shell_view::open_project_trusted(app),
        None => false,
    }
}

/// Where `address` is kept in the cache folder `dir`.
fn cached_at(dir: &Path, address: &str) -> PathBuf {
    dir.join(hex::encode(Sha256::digest(address.as_bytes())))
}

/// Why nothing is loaded from the web for the open project.
pub const OFF: &str = "Pictures and videos from the web are off for this project.";

/// The bytes at `address` (at most `most`), from the cache when kept, else downloaded and kept; only while the open
/// project shows media from the web ([`allowed`]), checked here so no caller can miss it (a video's web poster did).
pub async fn fetch(app: &AppCtx, address: &str, most: usize) -> Result<Vec<u8>, String> {
    if !is_web_address(address) {
        return Err(String::from("Only https addresses are loaded from the web."));
    }
    if !allowed(app) {
        return Err(String::from(OFF));
    }
    let dir = app.data_dir()?.join("web-media");
    let at = cached_at(&dir, address);
    // (Off the runtime's threads, as the write below is: a kept video can be 200 MB, 2026-12-09)
    let kept_at = at.clone();
    if let Ok(Some(bytes)) = crate::app::spawn_blocking(move || std::fs::read(&kept_at).ok().filter(|bytes| bytes.len() <= most)).await {
        return Ok(bytes);
    }
    let bytes = crate::os::of(app).download(address, most).await.map_err(|err| {
        if err.contains("larger than") {
            format!("It's larger than {} MB, the most loaded from the web.", most / (1024 * 1024))
        } else {
            err
        }
    })?;
    let kept = bytes.clone();
    let _ = crate::app::spawn_blocking(move || {
        if std::fs::create_dir_all(&dir).is_ok() && crate::common::write_atomic(&at, &kept).is_ok() {
            prune(&dir, MOST_CACHE);
        }
    })
    .await;
    Ok(bytes)
}

/// Lets the files written longest ago in `dir` go until what's left is at most `most` bytes.
fn prune(dir: &Path, most: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort_by_key(|f| f.0);
    for (_, size, path) in files {
        if total <= most {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= size;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_addresses_with_a_host_are_from_the_web() {
        assert!(is_web_address("https://www.example.com/a.png"));
        assert!(is_web_address("https://cdn.example.com?x=1"));
        for not in ["http://example.com/a.png", "https:///a.png", "file:///a.png", "../media/a.png", "data:image/png;base64,AA", "https://exa mple.com/a.png"] {
            assert!(!is_web_address(not), "{not}");
        }
    }

    /// (2026-12-09) A kept copy is read off the runtime's threads: on a runtime of one thread, other work goes on
    /// while it's read. The copy is a pipe, which a read waits on until it's written.
    #[cfg(unix)]
    #[test]
    fn a_kept_copy_is_read_off_the_runtimes_threads() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let _played = crate::os::play(&app);
        {
            let mut project = app.state::<crate::datatypes::CurrentProject>().lock().unwrap();
            project.id = String::from("p1");
            project.path = dir.path().join("repo").to_string_lossy().into_owned();
            project.data.insert(String::from(CHOICE), serde_json::json!(true));
        }
        let cache = app.data_dir().unwrap().join("web-media");
        std::fs::create_dir_all(&cache).unwrap();
        let at = cached_at(&cache, "https://example.com/a.png");
        let path = std::ffi::CString::new(at.to_string_lossy().as_bytes()).unwrap();
        // SAFETY: `path` is a valid C string for the call's length, and mkfifo keeps no pointer to it.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0, "the pipe is made");
        let (other_ran, heard) = std::sync::mpsc::channel::<()>();
        let writer = std::thread::spawn(move || {
            let ran = heard.recv_timeout(std::time::Duration::from_secs(60)).is_ok();
            // (Written either way, so a read on the runtime's thread ends and the test fails rather than hangs)
            std::fs::write(&at, b"picture").unwrap();
            ran
        });
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let got = runtime.block_on(async {
            let other = async {
                let _ = other_ran.send(());
            };
            tokio::join!(fetch(&app, "https://example.com/a.png", 100), other).0
        });
        assert!(writer.join().unwrap(), "other work went on while the kept copy was read");
        assert_eq!(got.unwrap(), b"picture");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_picture_is_downloaded_once_and_then_read_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let played = crate::os::play(&app);
        played.answer("https://example.com/a.png", 200, b"picture".to_vec());
        {
            let mut project = app.state::<crate::datatypes::CurrentProject>().lock().unwrap();
            project.id = String::from("p1");
            project.path = dir.path().join("repo").to_string_lossy().into_owned();
        }
        // (Off for the project: nothing asked of the web)
        assert_eq!(fetch(&app, "https://example.com/a.png", 100).await.unwrap_err(), OFF);
        assert!(played.asked().is_empty(), "nothing asked of the web");
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().data.insert(String::from(CHOICE), serde_json::json!(true));
        assert_eq!(fetch(&app, "https://example.com/a.png", 100).await.unwrap(), b"picture");
        // (The server gone, the kept copy is read)
        played.answer("https://example.com/a.png", 404, Vec::new());
        assert_eq!(fetch(&app, "https://example.com/a.png", 100).await.unwrap(), b"picture");
        assert!(fetch(&app, "http://example.com/a.png", 100).await.is_err(), "never plain http");
        played.answer("https://example.com/big.png", 200, vec![0u8; 101]);
        let err = fetch(&app, "https://example.com/big.png", 100).await.unwrap_err();
        assert!(err.contains("larger than"), "{err}");
    }

    #[test]
    fn the_cache_lets_the_oldest_files_go_past_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        for (name, age) in [("a", old), ("b", std::time::SystemTime::now())] {
            let path = dir.path().join(name);
            std::fs::write(&path, [0u8; 10]).unwrap();
            std::fs::File::options().write(true).open(&path).unwrap().set_modified(age).unwrap();
        }
        prune(dir.path(), 15);
        assert!(!dir.path().join("a").exists() && dir.path().join("b").exists());
    }
}
