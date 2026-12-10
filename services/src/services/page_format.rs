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
use crate::services::projects::{current_project_path, read_project_file, save_project_file};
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

/// A legacy `<webui-data>` tag's `data-` attributes other than the title and subtitle, in order, as front matter
/// fields (`data-theme` as `theme`).
fn legacy_fields(attributes: &str) -> Vec<(String, String)> {
    LEGACY_ATTRIBUTE
        .captures_iter(attributes)
        .filter(|c| !["page-title", "page-subtitle"].contains(&c[1].to_lowercase().as_str()))
        .map(|c| {
            (
                c[1].to_string(),
                legacy_attribute(attributes, &format!("data-{}", &c[1])),
            )
        })
        .collect()
}

/// An attribute of a legacy `<webui-data>` tag (`data-` and its name), its character references read: the first
/// given, case aside.
fn legacy_attribute(attributes: &str, name: &str) -> String {
    let name = name.strip_prefix("data-").unwrap_or(name);
    LEGACY_ATTRIBUTE
        .captures_iter(attributes)
        .find(|c| c[1].eq_ignore_ascii_case(name))
        .map(|c| {
            c[2].replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&")
        })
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
    let others: String = page
        .fields
        .iter()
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
/// Errors are `get_project_file`'s, so a page not made yet still reads as "File not found".
pub(crate) async fn read_page_file(
    state: &CurrentProject,
    file_path: String,
) -> Result<String, String> {
    let root = current_project_path(&state, "Get File")?;
    let text = tokio::task::spawn_blocking(move || read_project_file(&root, &file_path))
        .await
        .map_err(|err| err.to_string())??;
    Ok(to_web(&parse(&text)))
}

/// Writes a page the web app sends (in either format) in this format, as `save_project_file` writes a file.
pub(crate) async fn save_page_file(
    state: &CurrentProject,
    file_path: String,
    contents: String,
) -> Result<String, String> {
    save_project_file(state, file_path, write(&parse(&contents))).await
}

/// Writes every page in the format before under `root`'s `.taskproxy/pages` (its folders included) in this one, as
/// saving it would, leaving pages already in this format untouched. Gives back the pages written, and the ones that
/// couldn't be, with why.
pub(crate) fn convert_pages_in(root: &Path) -> (Vec<String>, Vec<String>) {
    let (mut written, mut failed) = (Vec::new(), Vec::new());
    let pages = root.join(".taskproxy").join("pages");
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
        let web = read_page_file(state, ".taskproxy/pages/a.md".into())
            .await
            .unwrap();
        assert!(web.starts_with("<webui-data"));
        save_page_file(state, ".taskproxy/pages/a.md".into(), web)
            .await
            .unwrap();
        let saved = std::fs::read_to_string(dir.path().join(".taskproxy/pages/a.md")).unwrap();
        assert!(saved.starts_with("---\ntitle: \"Setup & Run\""));
        assert_eq!(parse(&saved), parse(LEGACY));
        assert!(read_page_file(state, "../outside.md".into()).await.is_err());
    }
}
