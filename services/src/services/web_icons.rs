//! Web UI's icons for the native app. Every icon on cdn.myfi.ws when the app was built is in it
//! (`resources/icons/webui-icons.json`, which `PowerShell/UpdateIcons.ps1` writes before each commit), so they show
//! with no network. An icon added to the CDN since is read from there, as `webui-icon` loads it, and kept in the
//! app-local data folder's `icons/`: read again after a week, and kept as it was when that fails.

use crate::prelude::*;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const ROOT: &str = "https://cdn.myfi.ws/icons/";
/// The icons the app is built with: `{list: [{name, tags}], icons: {name: definition}}`.
const BUNDLE: &str = include_str!("../../resources/icons/webui-icons.json");

/// The bundled icons, read once.
fn bundle() -> &'static Value {
    static READ: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::from_str(BUNDLE).unwrap_or(Value::Null));
    &READ
}

/// A bundled icon's definition.
fn bundled(name: &str) -> Option<&'static str> {
    bundle()["icons"][name].as_str().filter(|text| is_definition(text))
}

/// Whether icon `name` is one the app is built with (on cdn.myfi.ws when it was built).
pub fn is_bundled(name: &str) -> bool {
    bundled(name).is_some()
}
/// The largest icon file read: Web UI's own are a few kilobytes.
const MOST: usize = 256 * 1024;
const FRESH: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Whether `name` can be an icon's name: letters, digits, `-` and `_`, as Web UI's are (and nothing that leaves the
/// icons folder or the CDN's).
pub fn is_icon_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 80 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether `text` is a Web UI icon file.
fn is_definition(text: &str) -> bool {
    text.starts_with("WEBUI-ICON-")
}

fn kept_path(app: &AppCtx, name: &str) -> Result<PathBuf, String> {
    Ok(app.data_dir()?.join("icons").join(format!("{name}.webui")))
}

/// The kept copy of icon `name`, and whether it's older than a week.
fn kept(app: &AppCtx, name: &str) -> Option<(String, bool)> {
    let path = kept_path(app, name).ok()?;
    let text = std::fs::read_to_string(&path).ok().filter(|t| is_definition(t))?;
    let old = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|at| SystemTime::now().duration_since(at).ok())
        .is_none_or(|age| age > FRESH);
    Some((text, old))
}

/// Icon `name`'s `.webui` text: the kept copy, or read from the CDN (and kept) when there's none or it's a week old.
/// An error when it's neither kept nor on the CDN.
pub async fn icon_definition(app: &AppCtx, name: &str) -> Result<String, String> {
    if !is_icon_name(name) {
        return Err(format!("Not an icon name: {name}"));
    }
    if let Some(text) = bundled(name) {
        return Ok(text.to_string());
    }
    let kept = kept(app, name);
    if let Some((text, false)) = &kept {
        return Ok(text.clone());
    }
    match fetch(crate::os::of(app).as_ref(), name).await {
        Ok(text) => {
            if let Ok(path) = kept_path(app, name) {
                // (Kept for next time: a copy that can't be written is read again then)
                let _ = crate::common::write_atomic(&path, text.as_bytes());
            }
            Ok(text)
        }
        Err(err) => kept.map(|(text, _)| text).ok_or(err),
    }
}

/// Every Web UI icon, as the icon search lists them (`icons/all.json`): each one's name and the words it's found by.
/// Kept in the data folder, and read from the CDN again after a day (the kept list when it can't be reached).
pub async fn icon_list(app: &AppCtx) -> Result<Vec<(String, String)>, String> {
    // (The bundled list, with any the CDN has added since, once a day)
    let bundled: Vec<(String, String)> = bundle()["list"].as_array().map(|list| list_of(&Value::Array(list.clone()).to_string()).unwrap_or_default()).unwrap_or_default();
    let mut online = icon_list_online(app).await.unwrap_or_default();
    if bundled.is_empty() {
        return if online.is_empty() { Err(String::from("The icon list couldn't be read.")) } else { Ok(online) };
    }
    online.retain(|(name, _)| !bundled.iter().any(|(b, _)| b == name));
    let mut all = bundled;
    all.extend(online);
    Ok(all)
}

/// The CDN's icon list, kept and read again after a day.
async fn icon_list_online(app: &AppCtx) -> Result<Vec<(String, String)>, String> {
    let path = app.data_dir()?.join("icons").join("all.json");
    let kept = std::fs::read_to_string(&path).ok();
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|at| SystemTime::now().duration_since(at).ok())
        .is_some_and(|age| age <= Duration::from_secs(24 * 60 * 60));
    let text = match (&kept, fresh) {
        (Some(text), true) => text.clone(),
        _ => match crate::plugins::catalog::download_limited(crate::os::of(app).as_ref(), &format!("{ROOT}all.json"), 4 * 1024 * 1024).await {
            Ok(bytes) => {
                let text = String::from_utf8(bytes).map_err(|_| String::from("The icon list isn't text."))?;
                let _ = crate::common::write_atomic(&path, text.as_bytes());
                text
            }
            Err(err) => kept.ok_or(err)?,
        },
    };
    list_of(&text)
}

/// The icons `all.json` lists, by name, with their words.
fn list_of(text: &str) -> Result<Vec<(String, String)>, String> {
    let list: Vec<Value> = serde_json::from_str(text).map_err(|_| String::from("The icon list couldn't be read."))?;
    Ok(list
        .iter()
        .filter_map(|icon| {
            let name = icon["name"].as_str().filter(|n| is_icon_name(n))?;
            Some((name.to_string(), icon["tags"].as_str().unwrap_or_default().to_string()))
        })
        .collect())
}

async fn fetch(os: &dyn crate::os::Os, name: &str) -> Result<String, String> {
    let bytes = crate::plugins::catalog::download_limited(os, &format!("{ROOT}{name}.webui"), MOST).await?;
    let text = String::from_utf8(bytes).map_err(|_| format!("Icon {name} isn't text."))?.replace('\r', "");
    if is_definition(&text) { Ok(text) } else { Err(format!("Icon {name} isn't on the CDN.")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_bundled_icon_is_read_with_no_network_and_none_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        let list = bundle()["list"].as_array().expect("the bundle lists its icons");
        assert!(list.len() > 100, "{}", list.len());
        for icon in list {
            let name = icon["name"].as_str().unwrap();
            assert!(bundled(name).is_some(), "{name} is listed but not bundled");
        }
        let first = list[0]["name"].as_str().unwrap();
        assert!(icon_definition(&app, first).await.unwrap().starts_with("WEBUI-ICON-"));
        assert!(!kept_path(&app, first).unwrap().exists(), "read from the bundle, not the CDN");
    }

    #[test]
    fn only_plain_names_are_icon_names() {
        assert!(is_icon_name("circle-check"));
        assert!(is_icon_name("emoji_x"));
        for bad in ["", "../secret", "a/b", "a.b", "a b", &"x".repeat(81)] {
            assert!(!is_icon_name(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn a_kept_icon_is_read_without_the_cdn_and_a_bad_name_never_reaches_it() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        // (One added to the CDN after the app was built, so not in its bundle)
        let path = kept_path(&app, "zz-newer-icon").unwrap();
        crate::common::write_atomic(&path, b"WEBUI-ICON-NEWER\nM0 0L1 1").unwrap();
        assert_eq!(icon_definition(&app, "zz-newer-icon").await.unwrap(), "WEBUI-ICON-NEWER\nM0 0L1 1");
        assert!(icon_definition(&app, "../bell").await.unwrap_err().starts_with("Not an icon name"));
    }

    #[test]
    fn the_icon_list_is_read_with_each_ones_words() {
        let list = list_of(r#"[{"name":"anchor","tags":"ship"},{"name":"../x"},{"name":"bell"}]"#).unwrap();
        assert_eq!(list, vec![(String::from("anchor"), String::from("ship")), (String::from("bell"), String::new())]);
        assert!(list_of("not json").is_err());
    }

    #[tokio::test]
    async fn an_icon_newer_than_the_app_is_read_from_the_cdn_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        let played = crate::os::play(&app);
        played.answer(&format!("{ROOT}zz-from-cdn.webui"), 200, "WEBUI-ICON-CDN\r\nM0 0L1 1");
        assert_eq!(icon_definition(&app, "zz-from-cdn").await.unwrap(), "WEBUI-ICON-CDN\nM0 0L1 1");
        assert!(kept_path(&app, "zz-from-cdn").unwrap().exists());
        // One that isn't on the CDN is an error, never a request anywhere else
        assert!(icon_definition(&app, "zz-nowhere").await.is_err());
        assert!(played.asked().iter().all(|asked| asked.url.starts_with(ROOT)));
    }

    #[tokio::test]
    async fn a_kept_file_that_isnt_an_icon_is_not_used() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        crate::common::write_atomic(&kept_path(&app, "x").unwrap(), b"<html>").unwrap();
        assert_eq!(kept(&app, "x"), None);
    }
}
