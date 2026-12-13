//! Saves a page exported in the window (`native/src/pages_bar.rs`) to a file the user chooses, or copies it as a file.
//!
//! The window sends the file's bytes as the request's body, with the page's title and the kind of file in headers, so
//! the path is only ever chosen here, in the desktop's own save dialog.

use crate::app::AppCtx;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The folder in the app-local data dir that holds the one file last copied, which stays there for pasting.
const COPY_DIR: &str = "exports";
/// The most characters of a page's title used in a file's name.
const MAX_NAME: usize = 100;

/// A kind of file's extension and the name its save dialog filter shows.
fn kind(name: &str) -> Result<(&'static str, &'static str), String> {
    match name {
        "pdf" => Ok(("pdf", "PDF document")),
        "html" => Ok(("html", "Web page")),
        "md" => Ok(("md", "Markdown")),
        "txt" => Ok(("txt", "Text")),
        "csv" => Ok(("csv", "Comma-separated values")),
        "json" => Ok(("json", "JSON")),
        "env" => Ok(("env", "Environment file")),
        _ => Err(format!("A page can't be exported as {name}.")),
    }
}

/// A file name from a page's title, with what no system allows in a name replaced. Never empty.
pub(crate) fn file_name(title: &str, extension: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    let base: String = if trimmed.is_empty() { "Page" } else { trimmed }
        .chars()
        .take(MAX_NAME)
        .collect();
    format!("{}.{extension}", base.trim_end())
}

/// Text the window sent through encodeURIComponent, since a header holds only ASCII.
pub(crate) fn decode_component(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = bytes
            .get(index + 1..index + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[index], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                index += 3;
            }
            (byte, _) => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The file's bytes, the page's title, and the kind of file, from the request's body and headers.
fn read(
    bytes: Option<Vec<u8>>,
    headers: &HashMap<String, String>,
) -> Result<(Vec<u8>, String, String), String> {
    let Some(bytes) = bytes else {
        return Err("The page was not sent.".to_string());
    };
    let header = |name: &str| {
        headers
            .get(name)
            .map(|value| decode_component(value))
            .unwrap_or_default()
    };
    Ok((bytes, header("x-export-title"), header("x-export-kind")))
}

/// Writes the file to copy in `dir`, removing any copied before, since only the last one copied can be pasted.
pub(crate) fn store_copy(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    if dir.exists() {
        fs::remove_dir_all(dir).map_err(|err| format!("The file could not be copied: {err}"))?;
    }
    fs::create_dir_all(dir).map_err(|err| format!("The file could not be copied: {err}"))?;
    let path = dir.join(name);
    fs::write(&path, bytes).map_err(|err| format!("The file could not be copied: {err}"))?;
    Ok(path)
}

/// `path` as it really is: its folder's links followed as far as it exists, the rest as given.
fn real(path: &Path) -> PathBuf {
    let mut existing = path;
    let mut rest = Vec::new();
    while fs::canonicalize(existing).is_err() {
        let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else { return path.to_path_buf() };
        rest.push(name.to_os_string());
        existing = parent;
    }
    let mut real = fs::canonicalize(existing).unwrap_or_else(|_| existing.to_path_buf());
    real.extend(rest.iter().rev());
    real
}

/// The project `path` is in, links followed, of the open project and every saved one: an environment file is said
/// never to go into one (it holds the variables' values, and a project's files are committed).
fn project_holding(app: &AppCtx, path: &Path) -> Option<String> {
    let open = app.state::<crate::datatypes::CurrentProject>().lock().map(|p| p.path.clone()).unwrap_or_default();
    let saved: Vec<String> = app.state::<crate::datatypes::SharedProjects>().lock().map(|l| l.iter().map(|p| p.path.clone()).collect()).unwrap_or_default();
    let file = real(path);
    std::iter::once(open).chain(saved).filter(|p| !p.trim().is_empty()).find(|root| file.starts_with(real(Path::new(root))))
}

/// Asks where to save the page and saves it there. Resolves to the file's name, or nothing when no file was chosen.
/// An environment file is never saved inside a project (`project_holding`).
pub async fn export_save(
    app: AppCtx,
    bytes: Option<Vec<u8>>,
    headers: &HashMap<String, String>,
) -> Result<Option<String>, String> {
    let (bytes, title, kind_name) = read(bytes, headers)?;
    let (extension, label) = kind(&kind_name)?;
    let name = file_name(&title, extension);
    let Some(path) = app
        .host()
        .save_file(name, (label.to_string(), vec![extension.to_string()]))
        .await
    else {
        return Ok(None);
    };
    if extension == "env"
        && let Some(root) = project_holding(&app, &path)
    {
        return Err(format!("An environment file isn't saved inside a project ({root}): its values would be committed with it. Choose a folder outside the project."));
    }
    fs::write(&path, &bytes).map_err(|err| format!("The page could not be saved: {err}"))?;
    Ok(Some(
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
    ))
}

/// Copies the page as a file, to paste where files go, such as a folder, an email, or a chat.
pub async fn export_copy_file(
    app: AppCtx,
    bytes: Option<Vec<u8>>,
    headers: &HashMap<String, String>,
) -> Result<(), String> {
    let (bytes, title, kind_name) = read(bytes, headers)?;
    let (extension, _) = kind(&kind_name)?;
    let dir = app.data_dir()?.join(COPY_DIR);
    let name = file_name(&title, extension);
    let os = crate::os::of(&app);
    crate::app::spawn_blocking(move || {
        let path = store_copy(&dir, &name, &bytes)?;
        crate::services::clipboard::copy_files(os.as_ref(), vec![path])
    })
    .await
    .map_err(|err| err.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An environment file (Variables' Save as .env, which promises it never goes into the project) is refused
    /// inside the open project's folder or any saved project's, links followed; outside them it's written.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_env_file_is_never_saved_in_a_project() {
        let dir = tempfile::tempdir().unwrap();
        let (app, host) = crate::app::tests::test_app(&dir.path().join("data"));
        let (open, saved, away) = (dir.path().join("open"), dir.path().join("saved"), dir.path().join("away"));
        for folder in [&open, &saved, &away] {
            fs::create_dir_all(folder).unwrap();
        }
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = open.to_string_lossy().into_owned();
        app.state::<crate::datatypes::SharedProjects>().lock().unwrap().push(crate::datatypes::Project::new("Saved", &saved.to_string_lossy()));
        // (A folder outside that's a link into a project is the project)
        std::os::unix::fs::symlink(&saved, dir.path().join("into")).unwrap();
        let headers = HashMap::from([(String::from("x-export-title"), String::from("Prod")), (String::from("x-export-kind"), String::from("env"))]);
        for inside in [open.join(".env"), saved.join("config/.env"), dir.path().join("into/.env")] {
            *host.save_to.lock().unwrap() = Some(inside.clone());
            let refused = export_save(app.clone(), Some(b"KEY=secret".to_vec()), &headers).await.expect_err(&inside.display().to_string());
            assert!(refused.contains("project"), "{refused}");
            assert!(!inside.exists() && !saved.join(".env").exists(), "{} written", inside.display());
        }
        *host.save_to.lock().unwrap() = Some(away.join("prod.env"));
        assert_eq!(export_save(app.clone(), Some(b"KEY=secret".to_vec()), &headers).await.unwrap().as_deref(), Some("prod.env"));
        // (Another kind may go anywhere)
        let page = HashMap::from([(String::from("x-export-title"), String::from("Notes")), (String::from("x-export-kind"), String::from("md"))]);
        *host.save_to.lock().unwrap() = Some(open.join("notes.md"));
        assert!(export_save(app, Some(b"# Notes".to_vec()), &page).await.is_ok());
    }

    #[test]
    fn names_a_file_after_the_page_title() {
        assert_eq!(file_name("Release Notes", "pdf"), "Release Notes.pdf");
        assert_eq!(file_name("A/B: what? <now>", "md"), "A-B- what- -now-.md");
        assert_eq!(file_name("  ..  ", "html"), "Page.html");
        assert_eq!(file_name("", "txt"), "Page.txt");
        assert_eq!(file_name(&"x".repeat(300), "pdf").len(), MAX_NAME + 4);
    }

    #[test]
    fn decodes_what_encode_uri_component_wrote() {
        assert_eq!(decode_component("Caf%C3%A9%20%2F%20Notes"), "Café / Notes");
        assert_eq!(decode_component("100%"), "100%");
        assert_eq!(decode_component("%zz"), "%zz");
    }

    #[test]
    fn keeps_only_the_last_file_copied() {
        let dir = std::env::temp_dir().join(format!("tp-export-{}", uuid::Uuid::now_v7()));
        let first = store_copy(&dir, "One.pdf", b"one").unwrap();
        let second = store_copy(&dir, "Two.md", b"two").unwrap();
        assert!(!first.exists());
        assert_eq!(fs::read(&second).unwrap(), b"two");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn exports_only_known_kinds() {
        assert_eq!(kind("pdf").unwrap().0, "pdf");
        assert!(kind("exe").is_err());
    }
}
