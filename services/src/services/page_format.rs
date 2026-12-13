//! Task Proxy pages as markdown that reads well outside Task Proxy (decided 2026-12-04, the Native UI Plan):
//!
//! ````markdown
//! ---
//! title: "Setup"
//! subtitle: "Getting the project running"
//! ---
//!
//! ## Install
//!
//! <!-- segment -->
//!
//! Run this once:
//!
//! ```powershell
//! npm install
//! ```
//! ````
//!
//! - **The title and subtitle** are YAML front matter.
//! - **Every part of a page is a segment,** separated from the next by a `<!-- segment -->` line, which markdown
//!   viewers don't show. A heading on its own and a rule (`---`) are segments too.
//! - **Features beyond markdown** are fenced blocks with a `taskproxy-` language and `key: value` settings.
//!
//! Pages in the format before (`<webui-data>` for the title, `<webui-page-segment>` around each segment, headings
//! and `<webui-line>` rules between them) are read too, and always written in this one. The web app keeps that
//! older form in memory: `read_page_file` gives it a page in it, and `save_page_file` writes what it sends in this
//! format, so both apps edit the same files while both exist.

use crate::prelude::*;
use crate::services::projects::{current_project_path, read_project_file};
use regex::Regex;
use std::sync::LazyLock;

/// The line between two segments.
pub const SEPARATOR: &str = "<!-- segment -->";

/// A page: its title and subtitle, and its segments' markdown, in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub title: String,
    pub subtitle: String,
    /// Front matter fields other than the title and subtitle, in order (a legacy page's other `data-` attributes).
    pub fields: Vec<(String, String)>,
    pub segments: Vec<String>,
}

/// A front matter value: double quoted, as YAML and JSON both read it.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| String::from("\"\""))
}

/// A front matter value as written: double quoted (JSON's escapes), single quoted (`''` for a quote), or plain.
fn unquoted(text: &str) -> String {
    let text = text.trim();
    if text.starts_with('"')
        && let Ok(value) = serde_json::from_str::<String>(text)
    {
        return value;
    }
    if let Some(inner) = text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        return inner.replace("''", "'");
    }
    text.to_string()
}

/// Front matter at the start of `text`: its `key: value` lines, and what comes after it. None when there is none.
fn front_matter(text: &str) -> Option<(Vec<(String, String)>, &str)> {
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let mut fields = Vec::new();
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        at += line.len();
        let trimmed = line.trim_end();
        if trimmed == "---" {
            return Some((fields, &rest[at..]));
        }
        if let Some((key, value)) = trimmed.split_once(':') {
            fields.push((key.trim().to_string(), unquoted(value)));
        }
    }
    None
}

/// Splits `body` at `<!-- segment -->` lines outside fenced code, each segment trimmed, empty ones left out.
fn split_segments(body: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let flush = |current: &mut Vec<&str>, segments: &mut Vec<String>| {
        let text = current.join("\n").trim().to_string();
        if !text.is_empty() {
            segments.push(text);
        }
        current.clear();
    };
    for line in body.lines() {
        let trimmed = line.trim_start();
        let run = |mark: char| trimmed.chars().take_while(|c| *c == mark).count();
        match fence {
            Some((mark, len)) => {
                if run(mark) >= len && trimmed[run(mark)..].trim().is_empty() {
                    fence = None;
                }
            }
            None => {
                for mark in ['`', '~'] {
                    if run(mark) >= 3 {
                        fence = Some((mark, run(mark)));
                    }
                }
                if fence.is_none() && line.trim() == SEPARATOR {
                    flush(&mut current, &mut segments);
                    continue;
                }
            }
        }
        current.push(line);
    }
    flush(&mut current, &mut segments);
    segments
}

static LEGACY_DATA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)^\s*<webui-data\b([^>]*)>\s*</webui-data>").unwrap());
static LEGACY_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*<webui-line\s*>\s*</webui-line>\s*$").unwrap());

/// Whether `text` is a page in the format before: a `<webui-data>` tag or `<webui-page-segment>` tags.
pub fn is_legacy(text: &str) -> bool {
    // (Front matter is this format's, whatever its segments hold)
    if text.starts_with("---\n") || text.starts_with("---\r\n") {
        return false;
    }
    if LEGACY_DATA.is_match(text) {
        return true;
    }
    let mut fence: Option<(char, usize)> = None;
    for line in text.lines() {
        match fence {
            Some((mark, len)) => {
                let t = line.trim_start();
                let n = t.chars().take_while(|c| *c == mark).count();
                if n >= len && t[n..].trim().is_empty() {
                    fence = None;
                }
            }
            None => {
                if let Some(open) = fence_open(line) {
                    fence = Some(open);
                } else if line
                    .trim_start()
                    .to_lowercase()
                    .starts_with("<webui-page-segment")
                {
                    return true;
                }
            }
        }
    }
    false
}

/// A `data-` attribute of a legacy `<webui-data>` tag: its name after `data-`, and its value. (A static, as pages are
/// read on the window's thread: 2026-12-09, a regex was made per tag and per attribute.)
static LEGACY_ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bdata-([a-z0-9-]+)\s*=\s*"([^"]*)""#).unwrap());

// How many attributes this thread has read from legacy tags, for the test that a tag's are each read once.
#[cfg(test)]
thread_local! {
    static ATTRIBUTES_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A legacy tag's `data-` attributes, in order: each one's name after `data-`, and its value as written.
fn legacy_attributes(attributes: &str) -> impl Iterator<Item = (&str, &str)> {
    LEGACY_ATTRIBUTE.captures_iter(attributes).filter_map(|found| {
        #[cfg(test)]
        ATTRIBUTES_READ.with(|read| read.set(read.get() + 1));
        Some((found.get(1)?.as_str(), found.get(2)?.as_str()))
    })
}

/// An attribute's value with its character references read.
fn legacy_value(written: &str) -> String {
    written
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// A legacy `<webui-data>` tag's `data-` attributes other than the title and subtitle, in order, as front matter
/// fields (`data-theme` as `theme`), each with the value of the first given by that name, case aside. Read in one
/// pass: looking each one's first up through the whole tag again took time by the square of the attributes, and a
/// page's file can hold a great many.
fn legacy_fields(attributes: &str) -> Vec<(String, String)> {
    let mut first: HashMap<String, String> = HashMap::new();
    legacy_attributes(attributes)
        .filter_map(|(name, written)| {
            let lower = name.to_ascii_lowercase();
            if lower == "page-title" || lower == "page-subtitle" {
                return None;
            }
            let value = first.entry(lower).or_insert_with(|| legacy_value(written)).clone();
            Some((name.to_string(), value))
        })
        .collect()
}

/// An attribute of a legacy `<webui-data>` tag (`data-` and its name), its character references read: the first
/// given, case aside.
fn legacy_attribute(attributes: &str, name: &str) -> String {
    let name = name.strip_prefix("data-").unwrap_or(name);
    legacy_attributes(attributes)
        .find(|(found, _)| found.eq_ignore_ascii_case(name))
        .map(|(_, written)| legacy_value(written))
        .unwrap_or_default()
}

/// A legacy segment's closing tag.
const SEGMENT_END: &str = "</webui-page-segment>";

/// Where `tag` (ASCII) is in `text`, case aside, as a place in `text` itself: lower-casing `text` first can move what
/// follows a letter whose lower case is longer (`İ`), and slicing there would cut a character.
fn find_tag(text: &str, tag: &str) -> Option<usize> {
    text.as_bytes().windows(tag.len()).position(|w| w.eq_ignore_ascii_case(tag.as_bytes()))
}

/// Whether `line` opens a fenced code block, with its mark and length.
fn fence_open(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    ['`', '~'].into_iter().find_map(|mark| {
        let n = trimmed.chars().take_while(|c| *c == mark).count();
        (n >= 3).then_some((mark, n))
    })
}

/// A page in the format before, read as `splitMarkdownSegments` in `wc/page-handler.js` reads it: each heading and
/// `<webui-line>` its own segment, each `<webui-page-segment>` one (its tags taken off), and text between them one.
fn parse_legacy(text: &str) -> Page {
    let text = text.replace("\r\n", "\n");
    let (title, subtitle, fields, body) = match LEGACY_DATA.captures(&text) {
        Some(c) => {
            let end = c.get(0).map_or(0, |m| m.end());
            (
                legacy_attribute(&c[1], "data-page-title"),
                legacy_attribute(&c[1], "data-page-subtitle"),
                legacy_fields(&c[1]),
                text[end..].to_string(),
            )
        }
        None => (String::new(), String::new(), Vec::new(), text.clone()),
    };
    let lines: Vec<&str> = body.lines().collect();
    let mut segments = Vec::new();
    let mut loose: Vec<&str> = Vec::new();
    let flush = |loose: &mut Vec<&str>, segments: &mut Vec<String>| {
        let t = loose.join("\n").trim().to_string();
        if !t.is_empty() {
            segments.push(t);
        }
        loose.clear();
    };
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if let Some((mark, len)) = fence_open(line) {
            // (A fence's lines are text, whatever they hold)
            loose.push(line);
            i += 1;
            while i < lines.len() {
                loose.push(lines[i]);
                let t = lines[i].trim_start();
                let n = t.chars().take_while(|c| *c == mark).count();
                i += 1;
                if n >= len && t[n..].trim().is_empty() {
                    break;
                }
            }
            continue;
        }
        let heading = trimmed.starts_with('#') && {
            let hashes = trimmed.chars().take_while(|c| *c == '#').count();
            hashes <= 6 && trimmed[hashes..].starts_with([' ', '\t'])
        };
        if heading && !line.starts_with(' ') {
            flush(&mut loose, &mut segments);
            segments.push(line.trim_end().to_string());
            i += 1;
            continue;
        }
        if LEGACY_LINE.is_match(line) {
            flush(&mut loose, &mut segments);
            segments.push(String::from("---"));
            i += 1;
            continue;
        }
        let lower = trimmed.to_lowercase();
        if lower.starts_with("<webui-page-segment") {
            flush(&mut loose, &mut segments);
            let mut inside: Vec<&str> = Vec::new();
            let first = trimmed.split_once('>').map_or("", |(_, rest)| rest);
            // (One line: `<webui-page-segment>text</webui-page-segment>`)
            if let Some(end) = find_tag(first, SEGMENT_END) {
                segments.push(first[..end].trim().to_string());
                i += 1;
                continue;
            }
            if !first.trim().is_empty() {
                inside.push(first);
            }
            i += 1;
            let mut fence: Option<(char, usize)> = None;
            while i < lines.len() {
                let l = lines[i];
                i += 1;
                match fence {
                    Some((mark, len)) => {
                        let t = l.trim_start();
                        let n = t.chars().take_while(|c| *c == mark).count();
                        if n >= len && t[n..].trim().is_empty() {
                            fence = None;
                        }
                    }
                    None => {
                        if let Some(open) = fence_open(l) {
                            fence = Some(open);
                        } else if let Some(end) = find_tag(l, SEGMENT_END) {
                            inside.push(&l[..end]);
                            break;
                        }
                    }
                }
                inside.push(l);
            }
            let t = inside.join("\n").trim().to_string();
            if !t.is_empty() {
                segments.push(t);
            }
            continue;
        }
        loose.push(line);
        i += 1;
    }
    flush(&mut loose, &mut segments);
    Page {
        title,
        subtitle,
        fields,
        segments,
    }
}

/// A page, in either format.
pub fn parse(text: &str) -> Page {
    if is_legacy(text) {
        return parse_legacy(text);
    }
    let text = text.replace("\r\n", "\n");
    let (fields, body) = match front_matter(&text) {
        Some((fields, body)) => (fields, body.to_string()),
        None => (Vec::new(), text.clone()),
    };
    let field = |name: &str| {
        fields
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let others = fields
        .iter()
        .filter(|(k, _)| k != "title" && k != "subtitle")
        .cloned()
        .collect();
    Page {
        title: field("title"),
        subtitle: field("subtitle"),
        fields: others,
        segments: split_segments(&body),
    }
}

/// A page written in this format.
pub fn write(page: &Page) -> String {
    let mut out = format!(
        "---\ntitle: {}\nsubtitle: {}\n",
        quoted(&page.title),
        quoted(&page.subtitle)
    );
    for (key, value) in &page.fields {
        out.push_str(&format!("{key}: {}\n", quoted(value)));
    }
    out.push_str("---\n");
    let segments: Vec<&str> = page
        .segments
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if !segments.is_empty() {
        out.push('\n');
        out.push_str(&segments.join(&format!("\n\n{SEPARATOR}\n\n")));
        out.push('\n');
    }
    out
}

/// Whether a segment is only a heading.
fn is_heading(segment: &str) -> bool {
    !segment.contains('\n') && {
        let hashes = segment.chars().take_while(|c| *c == '#').count();
        (1..=6).contains(&hashes) && segment[hashes..].starts_with([' ', '\t'])
    }
}

/// The page in the form the web app keeps in memory (the format before): a `<webui-data>` tag, then each segment
/// as a heading, a `<webui-line>`, or wrapped in `<webui-page-segment>` tags.
pub fn to_web(page: &Page) -> String {
    let escape = |t: &str| {
        t.replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    // (Only a field whose name can be an attribute's, as the legacy form reads them back: a name is written as it is,
    // and one from a page's file with `"` or `>` in it wrote attributes and tags of its own into the tag)
    let others: String = page
        .fields
        .iter()
        .filter(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .map(|(k, v)| format!(r#" data-{k}="{}""#, escape(v)))
        .collect();
    let mut parts = vec![format!(
        r#"<webui-data data-page-title="{}" data-page-subtitle="{}"{others}></webui-data>"#,
        escape(&page.title),
        escape(&page.subtitle)
    )];
    for segment in &page.segments {
        parts.push(if is_heading(segment) {
            segment.clone()
        } else if segment.trim() == "---" {
            String::from("<webui-line></webui-line>")
        } else {
            format!("<webui-page-segment>\n\n{segment}\n\n</webui-page-segment>")
        });
    }
    parts.join("\n\n")
}

/// A page of the open project for the web app, in the form it keeps in memory (`to_web`): in either format on disk.
/// Errors are `get_project_file`'s, so a page not made yet still reads as "File not found". With `with_hash`,
/// `{text, hash}`: the hash of the file's bytes as read, which a save is sent with (`save_page_file`'s `base`).
pub(crate) async fn read_page_file(
    state: &CurrentProject,
    file_path: String,
    with_hash: bool,
) -> Result<Value, String> {
    let root = current_project_path(&state, "Get File")?;
    let text = tokio::task::spawn_blocking(move || read_project_file(&root, &file_path))
        .await
        .map_err(|err| err.to_string())??;
    let shown = to_web(&parse(&text));
    Ok(if with_hash { serde_json::json!({ "text": shown, "hash": super::whole_files::hash_of(text.as_bytes()) }) } else { Value::String(shown) })
}

/// Said when a page save names a file that isn't a page.
const NOT_A_PAGE: &str = "Only a page (a .md file in .taskproxy/pages) is saved as a page.";

/// Whether `file_path` is a page of the project at `root`: a `.md` file under `.taskproxy/pages` (its folders
/// included), as it really is once links are followed, so a page that's a link to another of the project's files
/// isn't written through.
fn page_path(root: &Path, file_path: &str) -> Result<(), String> {
    let relative = crate::common::safe_relative_path(file_path).map_err(|_| String::from(NOT_A_PAGE))?;
    let is_page = |path: &Path| {
        let parts: Vec<_> = path.components().collect();
        parts.len() > 2
            && parts[0].as_os_str() == ".taskproxy"
            && parts[1].as_os_str() == "pages"
            && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("md"))
    };
    if !is_page(&relative) {
        return Err(String::from(NOT_A_PAGE));
    }
    match crate::common::real_relative(root, &root.join(&relative)) {
        Some(real) if is_page(&real) => Ok(()),
        _ => Err(String::from(NOT_A_PAGE)),
    }
}

/// Writes a page the web app sends (in either format) in this format, as `save_project_file` writes a file: only a
/// page (`page_path`). Refused when the file changed since it was read (`base`, the hash `read_page_file` gave, or
/// `whole_files::NO_FILE` for a page not made yet), unless `force` (`whole_files`). The file's new hash.
pub(crate) async fn save_page_file(
    state: &CurrentProject,
    file_path: String,
    contents: String,
    base: String,
    force: bool,
) -> Result<String, String> {
    let root = current_project_path(&state, "Save Project File Failed")?;
    let mut text = write(&parse(&contents));
    if !text.ends_with('\n') {
        text.push('\n');
    }
    tokio::task::spawn_blocking(move || {
        page_path(&root, &file_path)?;
        let base = super::whole_files::Base::new(base, force);
        let relative = crate::common::safe_relative_path(&file_path)?;
        super::whole_files::save_bytes(&root, &relative.to_string_lossy(), text.as_bytes(), &base)
    })
    .await
    .map_err(|err| err.to_string())?
}

/// The project's page files in `.taskproxy/pages` (not its folders), each with its id, by id: only those inside the
/// project once links are followed. A repository can bring the pages folder, or a page, as a link to anywhere, and
/// what's read from pages reaches browsers and AI.
pub(crate) fn page_files(root: &Path) -> Vec<(String, PathBuf)> {
    let pages = root.join(".taskproxy").join("pages");
    if crate::common::ensure_inside_root(root, &pages).is_err() {
        return Vec::new();
    }
    let mut files: Vec<(String, PathBuf)> = std::fs::read_dir(&pages)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "md") || crate::common::ensure_inside_root(root, &path).is_err() || !path.is_file() {
                return None;
            }
            Some((path.file_stem()?.to_string_lossy().to_string(), path))
        })
        .collect();
    files.sort();
    files
}

/// Writes every page in the format before under `root`'s `.taskproxy/pages` (its folders included) in this one, as
/// saving it would, leaving pages already in this format untouched. Gives back the pages written, and the ones that
/// couldn't be, with why.
pub(crate) fn convert_pages_in(root: &Path) -> (Vec<String>, Vec<String>) {
    let (mut written, mut failed) = (Vec::new(), Vec::new());
    let pages = root.join(".taskproxy").join("pages");
    // (A pages folder that's a link out of the project isn't read: the folders inside it are never links, as below)
    if crate::common::ensure_inside_root(root, &pages).is_err() {
        return (Vec::new(), Vec::new());
    }
    let mut folders = vec![pages.clone()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            // (A link is left alone, so nothing outside the project is written)
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                folders.push(path);
                continue;
            }
            if !kind.is_file() || path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("md")) {
                continue;
            }
            let shown = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            let Ok(text) = std::fs::read_to_string(&path) else {
                failed.push(format!("{shown}: it isn't text that can be read"));
                continue;
            };
            if !is_legacy(&text) {
                continue;
            }
            match crate::common::write_in_project(root, &path, write(&parse(&text)).as_bytes()) {
                Ok(()) => written.push(shown),
                Err(err) => failed.push(format!("{shown}: {err}")),
            }
        }
    }
    written.sort();
    (written, failed)
}

/// Writes every saved project's pages in this format (`convert_pages_in`), each project on a thread of its own a few at
/// a time. Answers `{projects: [{name, written: [path], failed: [reason]}]}` for the projects with pages written or
/// failed, and `pages`, how many were written in all.
pub(crate) async fn convert_all_pages(projects: &SharedProjects) -> Result<Value, String> {
    let known = projects.lock().map_err(|err| format!("State failure: {}", err))?.clone();
    let names: HashMap<String, String> = known.iter().map(|p| (p.path.clone(), p.name.clone())).collect();
    let jobs: Vec<_> = known
        .into_iter()
        .map(|project| {
            let root = PathBuf::from(&project.path);
            (project.path, move || Some(convert_pages_in(&root)))
        })
        .collect();
    let done = crate::services::git_controller::run_together(jobs).await;
    let mut list: Vec<Value> = done
        .into_iter()
        .filter(|(_, (written, failed))| !written.is_empty() || !failed.is_empty())
        .map(|(path, (written, failed))| {
            serde_json::json!({ "name": names.get(&path).cloned().unwrap_or_else(|| path.clone()), "path": path, "written": written, "failed": failed })
        })
        .collect();
    list.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let pages: usize = list.iter().map(|p| p["written"].as_array().map_or(0, Vec::len)).sum();
    Ok(serde_json::json!({ "pages": pages, "projects": list }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `save_page_file` (which a remote browser can send) writes only a page under `.taskproxy/pages`, links
    /// followed: any other file of the project is refused and left as it was.
    #[tokio::test]
    async fn only_a_page_file_is_saved_as_a_page() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages/more")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        app.state::<CurrentProject>().lock().unwrap().path = root.to_string_lossy().into_owned();
        let save = |path: &str| {
            let (app, path) = (app.clone(), path.to_string());
            async move { crate::commands::from_window(&app, "taskproxy", "save_page_file", crate::commands::Args::new(serde_json::json!({ "filePath": path, "contents": "# Hi", "base": super::super::whole_files::NO_FILE })).unwrap()).await }
        };
        let others = ["src/main.rs", "README.md", ".taskproxy/Navigation.json", ".taskproxy/pages/../Variables.json", ".taskproxy/pages.md", ".taskproxy/pages/notes.txt", "../outside.md"];
        for path in others {
            if let Some(parent) = root.join(path).parent().filter(|p| p.starts_with(&root)) {
                std::fs::create_dir_all(parent).unwrap();
            }
            if root.join(path).starts_with(&root) && !path.contains("..") {
                std::fs::write(root.join(path), "kept").unwrap();
            }
            let refused = save(path).await.expect_err(path);
            assert!(refused.contains("page"), "{path}: {refused}");
            if root.join(path).starts_with(&root) && !path.contains("..") {
                assert_eq!(std::fs::read_to_string(root.join(path)).unwrap(), "kept", "{path}");
            }
        }
        #[cfg(unix)]
        {
            // (A page that's a link to another of the project's files writes nothing there)
            std::fs::write(root.join("src/lib.md"), "kept").unwrap();
            std::os::unix::fs::symlink(root.join("src/lib.md"), root.join(".taskproxy/pages/linked.md")).unwrap();
            assert!(save(".taskproxy/pages/linked.md").await.is_err());
            assert_eq!(std::fs::read_to_string(root.join("src/lib.md")).unwrap(), "kept");
        }
        let id = "0a1b2c3d-0000-4000-8000-00000000abcd";
        save(&format!(".taskproxy/pages/{id}.md")).await.unwrap();
        save(".taskproxy/pages/more/page.md").await.unwrap();
        assert!(std::fs::read_to_string(root.join(format!(".taskproxy/pages/{id}.md"))).unwrap().contains("# Hi"));
    }

    /// A page saved with the hash it was read with is refused once its file changed since, and left as it was;
    /// saved with the hash it has now, it's written and its new hash answered.
    #[tokio::test]
    async fn a_page_saved_against_an_older_read_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        app.state::<CurrentProject>().lock().unwrap().path = root.to_string_lossy().into_owned();
        let call = |name: &'static str, args: serde_json::Value| {
            let app = app.clone();
            async move { crate::commands::from_window(&app, "taskproxy", name, crate::commands::Args::new(args).unwrap()).await }
        };
        let file = ".taskproxy/pages/0a1b2c3d-0000-4000-8000-00000000abcd.md";
        std::fs::write(root.join(file), "---\ntitle: \"Ours\"\n---\n\nText\n").unwrap();
        let read = call("read_page_file", serde_json::json!({ "filePath": file, "withHash": true })).await.unwrap();
        assert!(read["text"].as_str().unwrap().contains("Ours"));
        let theirs = "---\ntitle: \"Theirs\"\n---\n\nText\n";
        std::fs::write(root.join(file), theirs).unwrap();
        let refused = call("save_page_file", serde_json::json!({ "filePath": file, "contents": "# Mine", "base": read["hash"] })).await.unwrap_err();
        assert!(super::super::whole_files::is_conflict(&refused), "{refused}");
        assert_eq!(std::fs::read_to_string(root.join(file)).unwrap(), theirs);
        let now = call("read_page_file", serde_json::json!({ "filePath": file, "withHash": true })).await.unwrap();
        let saved = call("save_page_file", serde_json::json!({ "filePath": file, "contents": "# Mine", "base": now["hash"] })).await.unwrap();
        assert_eq!(saved.as_str(), Some(super::super::whole_files::hash_of(&std::fs::read(root.join(file)).unwrap()).as_str()));
    }

    /// A page save sent without the hash it was read with is refused, never written over the page as it is now (one
    /// sent without it wrote over a page a pull had changed); a new page is saved against `NO_FILE`, refused once one
    /// is there.
    #[tokio::test]
    async fn a_page_save_without_its_base_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        app.state::<CurrentProject>().lock().unwrap().path = root.to_string_lossy().into_owned();
        let save = |args: serde_json::Value| {
            let app = app.clone();
            async move { crate::commands::from_window(&app, "taskproxy", "save_page_file", crate::commands::Args::new(args).unwrap()).await }
        };
        let file = ".taskproxy/pages/0a1b2c3d-0000-4000-8000-00000000abcd.md";
        let theirs = "---\ntitle: \"Theirs\"\n---\n\nText\n";
        std::fs::write(root.join(file), theirs).unwrap();
        assert!(save(serde_json::json!({ "filePath": file, "contents": "# Mine" })).await.is_err());
        assert_eq!(std::fs::read_to_string(root.join(file)).unwrap(), theirs);
        let new = ".taskproxy/pages/0a1b2c3d-0000-4000-8000-00000000abce.md";
        save(serde_json::json!({ "filePath": new, "contents": "# New", "base": super::super::whole_files::NO_FILE })).await.unwrap();
        let again = save(serde_json::json!({ "filePath": new, "contents": "# Other", "base": super::super::whole_files::NO_FILE })).await.unwrap_err();
        assert!(super::super::whole_files::is_conflict(&again), "{again}");
    }

    /// Every page in the format before, in every saved project and the pages' folders, is written in this one, as
    /// saving it would be; a page already in it, and other files, are left as they are.
    #[tokio::test(flavor = "multi_thread")]
    async fn every_projects_legacy_pages_are_written_in_this_format() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
        let current = "---\ntitle: \"New\"\n---\n\nAlready\n";
        for name in ["one", "two"] {
            let pages = dir.path().join(name).join(".taskproxy/pages/more");
            std::fs::create_dir_all(&pages).unwrap();
            std::fs::write(pages.join("../a.md"), LEGACY).unwrap();
            std::fs::write(pages.join("b.md"), LEGACY).unwrap();
            std::fs::write(pages.join("../c.md"), current).unwrap();
            std::fs::write(pages.join("../notes.txt"), LEGACY).unwrap();
            let path = dir.path().join(name).to_string_lossy().to_string();
            app.state::<SharedProjects>().lock().unwrap().push(crate::datatypes::Project::new(name, &path));
        }
        let report = convert_all_pages(app.state()).await.unwrap();
        assert_eq!(report["pages"], 4, "{report}");
        assert_eq!(report["projects"][0]["name"], "one");
        assert_eq!(report["projects"][0]["written"], serde_json::json!([".taskproxy/pages/a.md", ".taskproxy/pages/more/b.md"]));
        let pages = dir.path().join("two/.taskproxy/pages");
        let a = std::fs::read_to_string(pages.join("a.md")).unwrap();
        assert!(!is_legacy(&a), "{a}");
        assert_eq!(a, write(&parse(LEGACY)));
        assert_eq!(std::fs::read_to_string(pages.join("c.md")).unwrap(), current);
        assert_eq!(std::fs::read_to_string(pages.join("notes.txt")).unwrap(), LEGACY);
        // Run again, there's nothing left to write
        assert_eq!(convert_all_pages(app.state()).await.unwrap()["pages"], 0);
    }

    const LEGACY: &str = "<webui-data data-page-title=\"Setup &amp; Run\" data-page-subtitle=\"How &quot;we&quot; start\"></webui-data>\n\n## Install\n\n<webui-page-segment>\n\nRun this once:\n\n```powershell\n# not a heading\n<webui-page-segment>\nnpm install\n```\n\n</webui-page-segment>\n\n<webui-line></webui-line>\n\nLoose text\n\n<webui-page-segment>Inline</webui-page-segment>\n";

    #[test]
    fn a_page_before_is_read_as_its_segments_and_written_in_the_new_format() {
        let page = parse(LEGACY);
        assert_eq!(page.title, "Setup & Run");
        assert_eq!(page.subtitle, "How \"we\" start");
        assert_eq!(
            page.segments,
            vec![
                "## Install",
                "Run this once:\n\n```powershell\n# not a heading\n<webui-page-segment>\nnpm install\n```",
                "---",
                "Loose text",
                "Inline",
            ]
        );
        let written = write(&page);
        assert_eq!(
            parse("<webui-data data-page-title=\"T\" data-theme=\"dark\"></webui-data>\n\nBody")
                .fields,
            vec![("theme".to_string(), "dark".to_string())]
        );
        assert!(written.starts_with("---\ntitle: \"Setup & Run\"\nsubtitle: \"How \\\"we\\\" start\"\n---\n\n## Install\n\n<!-- segment -->\n\nRun this once:"));
        assert!(!is_legacy(&written));
        assert_eq!(parse(&written), page, "read back the same");
    }

    /// (2026-12-09) A legacy tag's attributes read from one pattern made once: any case, spaces round `=`, the
    /// first of a name given twice, character references read, and the title and subtitle kept out of the fields.
    #[test]
    fn a_legacy_tags_attributes_are_read_as_before() {
        let page = parse("<webui-data DATA-Page-Title = \"A &lt;b&gt;\" data-theme=\"dark\" data-page-subtitle=\"S\" Data-Theme=\"light\" data-note=\"it&#39;s\"></webui-data>\n\nBody");
        assert_eq!(page.title, "A <b>");
        assert_eq!(page.subtitle, "S");
        assert_eq!(
            page.fields,
            vec![
                ("theme".to_string(), "dark".to_string()),
                ("Theme".to_string(), "dark".to_string()),
                ("note".to_string(), "it's".to_string()),
            ]
        );
    }

    /// Only pages inside the project are listed, and converted: a pages folder or a page that's a link out of it isn't
    /// read (a repository can point either anywhere).
    #[cfg(unix)]
    #[test]
    fn pages_through_links_out_of_the_project_are_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("away.md"), LEGACY).unwrap();
        // The whole pages folder a link out
        let linked = dir.path().join("linked");
        std::fs::create_dir_all(linked.join(".taskproxy")).unwrap();
        std::os::unix::fs::symlink(&outside, linked.join(".taskproxy/pages")).unwrap();
        assert!(page_files(&linked).is_empty());
        assert_eq!(convert_pages_in(&linked), (Vec::new(), Vec::new()));
        assert_eq!(std::fs::read_to_string(outside.join("away.md")).unwrap(), LEGACY);
        // One page a link out, beside one that isn't
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::write(root.join(".taskproxy/pages/own.md"), "---\ntitle: \"Own\"\n---\n").unwrap();
        std::os::unix::fs::symlink(outside.join("away.md"), root.join(".taskproxy/pages/away.md")).unwrap();
        assert_eq!(page_files(&root).into_iter().map(|(id, _)| id).collect::<Vec<_>>(), ["own"]);
    }

    /// A front matter field whose name can't be an attribute's is left out of the web form's tag, never written into
    /// it as it is (a name with `"` or `>` in it added attributes and tags of its own); others go as they did.
    #[test]
    fn a_field_name_that_cant_be_an_attribute_never_writes_into_the_web_tag() {
        let page = parse("---\ntitle: \"T\"\ntheme: \"dark\"\nx\" onmouseover=\"alert(1): \"v\"\nb><img src=x onerror=alert(2)>: \"w\"\n---\n\nBody\n");
        assert_eq!(page.fields.len(), 3, "{:?}", page.fields);
        let web = to_web(&page);
        let tag = web.lines().next().unwrap();
        assert_eq!(tag, r#"<webui-data data-page-title="T" data-page-subtitle="" data-theme="dark"></webui-data>"#);
        assert!(!web.contains("onmouseover") && !web.contains("<img"), "{web}");
    }

    /// A legacy tag's attributes are each read once for its fields, however many it has (each one's value was looked
    /// up through the whole tag again, so a tag of many took time by their square on the window's thread).
    #[test]
    fn a_legacy_tag_of_many_attributes_is_read_once_through() {
        let many = 400;
        let attributes: String = (0..many).map(|n| format!(" data-field-{n}=\"v{n}\"")).collect();
        ATTRIBUTES_READ.with(|read| read.set(0));
        let fields = legacy_fields(&attributes);
        let read = ATTRIBUTES_READ.with(|read| read.get());
        assert_eq!(fields.len(), many);
        assert_eq!(fields[399], (String::from("field-399"), String::from("v399")));
        assert_eq!(read, many, "each attribute read once");
    }

    /// A legacy segment holding a letter whose lower case is longer (`İ`) ends at its closing tag, never cut mid-letter.
    #[test]
    fn a_legacy_segment_with_letters_longer_in_lower_case_ends_at_its_tag() {
        let page = parse("<webui-page-segment>İİ x</WEBUI-page-segment>\n\n<webui-page-segment>\nİstanbul\nİİ</webui-page-segment>");
        assert_eq!(page.segments, vec!["İİ x", "İstanbul\nİİ"]);
    }

    #[test]
    fn separators_inside_code_are_code_and_front_matter_may_be_plain_or_quoted() {
        let text = "---\ntitle: Plain title\nsubtitle: 'It''s here'\n---\nOne\n\n<!-- segment -->\n\n```md\n<!-- segment -->\n```\n<!-- segment -->\n\n<!-- segment -->\nTwo\n";
        let page = parse(text);
        assert_eq!(
            (page.title.as_str(), page.subtitle.as_str()),
            ("Plain title", "It's here")
        );
        assert_eq!(
            page.segments,
            vec!["One", "```md\n<!-- segment -->\n```", "Two"]
        );
        // A page without front matter is all segments, untitled
        assert_eq!(parse("Just text").segments, vec!["Just text"]);
        assert_eq!(
            write(&Page::default()),
            "---\ntitle: \"\"\nsubtitle: \"\"\n---\n"
        );
    }

    #[test]
    fn the_web_apps_form_goes_there_and_back_unchanged() {
        let page = parse(LEGACY);
        let web = to_web(&page);
        assert!(web.starts_with("<webui-data data-page-title=\"Setup &amp; Run\" data-page-subtitle=\"How &quot;we&quot; start\"></webui-data>\n\n## Install\n\n<webui-page-segment>\n\nRun this once:"));
        assert!(web.contains("<webui-line></webui-line>"));
        assert_eq!(parse(&web), page);
    }

    #[tokio::test]
    async fn the_web_app_reads_a_page_in_its_form_and_its_saves_are_written_in_the_new_format() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        std::fs::create_dir_all(dir.path().join(".taskproxy/pages")).unwrap();
        std::fs::write(dir.path().join(".taskproxy/pages/a.md"), LEGACY).unwrap();
        app.state::<CurrentProject>().lock().unwrap().path =
            dir.path().to_string_lossy().replace('\\', "/");
        let state = app.state::<CurrentProject>();
        let web = read_page_file(state, ".taskproxy/pages/a.md".into(), false)
            .await
            .unwrap();
        let web = web.as_str().unwrap().to_string();
        assert!(web.starts_with("<webui-data"));
        let base = super::super::whole_files::hash_of(LEGACY.as_bytes());
        save_page_file(state, ".taskproxy/pages/a.md".into(), web, base, false)
            .await
            .unwrap();
        let saved = std::fs::read_to_string(dir.path().join(".taskproxy/pages/a.md")).unwrap();
        assert!(saved.starts_with("---\ntitle: \"Setup & Run\""));
        assert_eq!(parse(&saved), parse(LEGACY));
        assert!(read_page_file(state, "../outside.md".into(), false).await.is_err());
    }
}
