//! Web UI's shared documents for the native app (`https://cdn.myfi.ws/d/...md`, which the app's About, Contact,
//! Privacy and Terms pages include), read as `webui-content` reads them: from the CDN, kept in the app-local data
//! folder's `docs/` so they show offline after the first time, and read again after a day.

use crate::prelude::*;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const ROOT: &str = "https://cdn.myfi.ws/d/";
const MOST: usize = 1024 * 1024;
const FRESH: Duration = Duration::from_secs(24 * 60 * 60);

/// The document's name in `url` when it's one of Web UI's shared documents (`about-stoic-dreams.md`), else None.
pub fn doc_name(url: &str) -> Option<&str> {
    let name = url.strip_prefix(ROOT)?;
    // (In folders too, as `content/test-guide.md`, each part a plain name)
    let plain = name.split('/').all(|part| !part.is_empty() && !part.starts_with('.') && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.'));
    (name.ends_with(".md") && name.len() <= 100 && plain && !name.contains("..")).then_some(name)
}

fn kept_path(app: &AppCtx, name: &str) -> Result<PathBuf, String> {
    Ok(app.data_dir()?.join("docs").join(name))
}

/// The document at `url` (one of Web UI's shared documents): kept, or read from the CDN when there's none or it's a
/// day old. The copy kept when the CDN can't be reached.
pub async fn cdn_doc(app: &AppCtx, url: &str) -> Result<String, String> {
    let name = doc_name(url).ok_or_else(|| format!("Not one of Web UI's documents: {url}"))?;
    let path = kept_path(app, name)?;
    let kept = std::fs::read_to_string(&path).ok();
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|at| SystemTime::now().duration_since(at).ok())
        .is_some_and(|age| age <= FRESH);
    if let Some(text) = &kept
        && fresh
    {
        return Ok(text.clone());
    }
    match crate::plugins::catalog::download_limited(crate::os::of(app).as_ref(), &format!("{ROOT}{name}"), MOST).await {
        Ok(bytes) => {
            let text = String::from_utf8(bytes).map_err(|_| format!("{name} isn't text."))?.replace('\r', "");
            let _ = crate::common::write_atomic(&path, text.as_bytes());
            Ok(text)
        }
        Err(err) => kept.ok_or(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_uis_documents_are_read() {
        assert_eq!(doc_name("https://cdn.myfi.ws/d/privacy.md"), Some("privacy.md"));
        assert_eq!(doc_name("https://cdn.myfi.ws/d/content/test-guide.md"), Some("content/test-guide.md"));
        for bad in ["https://cdn.myfi.ws/d/../x.md", "https://cdn.myfi.ws/d/a/../x.md", "https://cdn.myfi.ws/d//x.md", "https://cdn.myfi.ws/d/.a/x.md", "https://cdn.myfi.ws/icons/x.md", "https://evil.example/d/x.md", "https://cdn.myfi.ws/d/x.js"] {
            assert_eq!(doc_name(bad), None, "{bad}");
        }
    }

    #[tokio::test]
    async fn a_kept_document_is_read_without_the_cdn() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        crate::common::write_atomic(&kept_path(&app, "terms.md").unwrap(), b"## Terms").unwrap();
        assert_eq!(cdn_doc(&app, "https://cdn.myfi.ws/d/terms.md").await.unwrap(), "## Terms");
        assert!(cdn_doc(&app, "https://example.com/terms.md").await.is_err());
    }
}
