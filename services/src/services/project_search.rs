//! One search of the open project, from the header's Search: the page shown, every page, the file shown, every file
//! (as Files searched them: ignored files, `.git`, non-UTF-8 and files over 5 MB left out), and the pending changes'
//! changed lines in the selected repository. Several at once, with Match Case, Whole Word and Pattern, and patterns of
//! files to search or leave out. Results come grouped by where they were found, each with its place to open.
//!
//! Every known secret value is masked before anything is searched, so a secret is never found nor shown.

use crate::services::secrets::Masker;
use crate::app::AppCtx;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

/// What to search: the text, where (`page`, `pages`, `file`, `files`, `changes`), how, and the page and file shown.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Ask {
    pub text: String,
    pub scopes: Vec<String>,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    /// Patterns of files to search (`src/**`, `*.rs`; empty: every file) and to leave out, comma separated.
    pub include: String,
    pub exclude: String,
    /// The page shown, by its id, and the file shown, from the project's folder.
    pub page: Option<String>,
    pub file: Option<String>,
    /// Who asks, when each search of theirs replaces the one before (empty: none does).
    pub asker: String,
}

/// The most matches a search gives in all, and the text kept around each.
const MOST: usize = 2_000;
const BEFORE: usize = 40;
const AFTER: usize = 120;
/// Files larger than this are left out, as Files' search left them out.
const MOST_FILE: u64 = 5 * 1024 * 1024;

/// The finder a search asks for: the text as written (else a pattern), whole words only, case aside unless asked.
pub fn finder(ask: &Ask) -> Result<regex::Regex, String> {
    let pattern = if ask.regex { ask.text.clone() } else { regex::escape(&ask.text) };
    let pattern = if ask.whole_word { format!(r"\b(?:{pattern})\b") } else { pattern };
    regex::RegexBuilder::new(&pattern)
        .case_insensitive(!ask.case_sensitive)
        .size_limit(1 << 22)
        .build()
        .map_err(|err| format!("That isn't a pattern that can be searched with: {err}"))
}

/// Whether `path` is one to search: matching an include pattern (none: every file) and no exclude pattern.
pub fn wanted(path: &str, include: &str, exclude: &str) -> bool {
    let list = |text: &str| text.split(',').map(str::trim).filter(|p| !p.is_empty()).map(String::from).collect::<Vec<_>>();
    let fits = |pattern: &String| super::triggers::path_matches(pattern, path);
    let (include, exclude) = (list(include), list(exclude));
    (include.is_empty() || include.iter().any(fits)) && !exclude.iter().any(fits)
}

/// The matches on one line of text: `{line, ch, endCh, before, text, after}`, `ch` in UTF-16 units as editors count.
fn line_matches(finder: &regex::Regex, line_no: usize, content: &str, out: &mut Vec<Value>, left: &mut usize) {
    for found in finder.find_iter(content) {
        if found.start() == found.end() || *left == 0 {
            continue;
        }
        *left -= 1;
        let before: String = {
            let text = &content[..found.start()];
            let count = text.chars().count();
            text.chars().skip(count.saturating_sub(BEFORE)).collect()
        };
        let ch = content[..found.start()].encode_utf16().count();
        out.push(json!({
            "line": line_no,
            "ch": ch,
            "endCh": ch + found.as_str().encode_utf16().count(),
            "before": before,
            "text": found.as_str().chars().take(AFTER).collect::<String>(),
            "after": content[found.end()..].chars().take(AFTER).collect::<String>(),
        }));
    }
}

/// The segment of a page file a line falls in (from 0): the `<!-- segment -->` lines before it, after the front matter.
pub fn segment_of(text: &str, line: usize) -> usize {
    text.lines()
        .take(line)
        .filter(|l| {
            #[cfg(test)]
            SEGMENT_LINES_READ.with(|read| read.set(read.get() + 1));
            l.trim() == super::page_format::SEPARATOR
        })
        .count()
}

// How many lines this thread has read to place matches in their segments, for the test that a page is read once.
#[cfg(test)]
thread_local! {
    static SEGMENT_LINES_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A page's group: its title and id, and its matches, each with its segment.
fn page_group(root: &Path, id: &str, label: Option<&str>, finder: &regex::Regex, secrets: &Masker, left: &mut usize) -> Option<Value> {
    // (Inside the project once links are followed: a repository can bring its pages folder as a link to anywhere)
    let file = root.join(".taskproxy/pages").join(format!("{id}.md"));
    crate::common::ensure_inside_root(root, &file).ok()?;
    let text = std::fs::read_to_string(file).ok()?;
    let title = super::page_format::parse(&text).title;
    let mut matches = Vec::new();
    // (Each line's segment counted as the lines go: counted again from the top for each match, a long page of many
    // matches took time by its lines times its matches)
    let mut segment = 0;
    // (Every secret value masked, so a search never finds one)
    let secrets = secrets.within(&text);
    for (n, line) in text.lines().enumerate() {
        let start = matches.len();
        line_matches(finder, n, &secrets.mask(line), &mut matches, left);
        for m in &mut matches[start..] {
            m["segment"] = json!(segment);
        }
        if line.trim() == super::page_format::SEPARATOR {
            segment += 1;
        }
    }
    let shown = label.map(String::from).unwrap_or_else(|| if title.is_empty() { id.to_string() } else { title });
    (!matches.is_empty()).then(|| json!({ "scope": "page", "label": shown, "page": id, "matches": matches }))
}

/// A file's group: its path and its matches; none for a file too big, not text, or outside the project.
fn file_group(root: &Path, path: &str, scope: &str, label: Option<&str>, finder: &regex::Regex, secrets: &Masker, left: &mut usize) -> Option<Value> {
    let full = crate::common::safe_relative_path(path).ok().map(|p| root.join(p))?;
    crate::common::ensure_inside_root(root, &full).ok()?;
    if std::fs::metadata(&full).ok()?.len() > MOST_FILE {
        return None;
    }
    let text = String::from_utf8(std::fs::read(&full).ok()?).ok()?;
    let mut matches = Vec::new();
    let secrets = secrets.within(&text);
    for (n, line) in text.lines().enumerate() {
        line_matches(finder, n, &secrets.mask(line), &mut matches, left);
    }
    (!matches.is_empty()).then(|| json!({ "scope": scope, "label": label.unwrap_or(path), "path": path, "matches": matches }))
}

/// The changed lines (added or changed, as they are now) of the selected repository's pending changes: one group a
/// file, each match at its line in the file now.
fn change_groups(root: &Path, selected: Option<String>, finder: &regex::Regex, secrets: &Masker, ask: &Ask, left: &mut usize) -> Vec<Value> {
    let repos = super::git_controller::find_git_repos(root);
    let Some(repo_rel) = selected.filter(|s| repos.contains(s)).or_else(|| repos.first().cloned()) else { return Vec::new() };
    // (`""`: the project's own repository)
    let repo_path = if repo_rel.is_empty() { root.to_path_buf() } else {
        let Some(path) = crate::common::safe_relative_path(&repo_rel).ok().map(|p| root.join(p)) else { return Vec::new() };
        path
    };
    let Ok(repo) = crate::common::open_repo(&repo_path) else { return Vec::new() };
    let head = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
    let mut options = git2::DiffOptions::new();
    options.include_untracked(true).recurse_untracked_dirs(true).show_untracked_content(true);
    let Ok(diff) = repo.diff_tree_to_workdir_with_index(head.as_ref(), Some(&mut options)) else { return Vec::new() };
    // (Each by its path from the project's folder, and from its repository's, as the Git Controller names changes)
    let mut by_file: Vec<(String, String, Vec<Value>)> = Vec::new();
    let _ = diff.foreach(
        &mut |_, _| true,
        None,
        None,
        Some(&mut |delta, _, line| {
            if line.origin() != '+' || *left == 0 {
                return true;
            }
            let Some(file) = delta.new_file().path().map(|p| p.to_string_lossy().replace('\\', "/")) else { return true };
            let path = if repo_rel.is_empty() { file.clone() } else { format!("{repo_rel}/{file}") };
            if !wanted(&path, &ask.include, &ask.exclude) {
                return true;
            }
            let content = String::from_utf8_lossy(line.content());
            let mut found = Vec::new();
            line_matches(finder, line.new_lineno().map_or(0, |n| n as usize - 1), &secrets.mask(content.trim_end_matches(['\n', '\r'])), &mut found, left);
            if !found.is_empty() {
                match by_file.iter_mut().find(|(p, _, _)| *p == path) {
                    Some((_, _, list)) => list.extend(found),
                    None => by_file.push((path, file, found)),
                }
            }
            true
        }),
    );
    by_file.into_iter().map(|(path, file, matches)| json!({ "scope": "changes", "label": path, "path": path, "file": file, "matches": matches })).collect()
}

/// Searches the project at `root` as `ask` says: `{groups: [{scope, label, page?, path?, matches}], truncated}`.
pub fn search(root: &Path, ask: &Ask, selected_repo: Option<String>, secrets: &[String]) -> Result<Value, String> {
    search_unless(root, ask, selected_repo, secrets, || false)
}

/// `search`, given up once `stopped`, looked at before each file.
fn search_unless(root: &Path, ask: &Ask, selected_repo: Option<String>, secrets: &[String], stopped: impl Fn() -> bool) -> Result<Value, String> {
    let secrets = &Masker::new(secrets);
    let over = || Err(String::from("A newer search took its place."));
    if ask.text.is_empty() {
        return Ok(json!({ "groups": [], "truncated": false }));
    }
    let finder = finder(ask)?;
    let mut left = MOST;
    let mut groups = Vec::new();
    let on = |scope: &str| ask.scopes.iter().any(|s| s == scope);
    let page_id = ask.page.as_deref().filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    if on("page")
        && let Some(id) = page_id
        && let Some(group) = page_group(root, id, Some("This Page"), &finder, secrets, &mut left)
    {
        groups.push(group);
    }
    if on("pages") {
        let mut ids: Vec<String> = std::fs::read_dir(root.join(".taskproxy/pages"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
            .filter_map(|e| e.path().file_stem().map(|s| s.to_string_lossy().to_string()))
            .collect();
        ids.sort();
        for id in ids.iter().filter(|id| !(on("page") && Some(id.as_str()) == page_id)) {
            if stopped() {
                return over();
            }
            if let Some(group) = page_group(root, id, None, &finder, secrets, &mut left) {
                groups.push(group);
            }
        }
    }
    let shown_file = ask.file.as_deref().filter(|f| !f.is_empty());
    if on("file")
        && let Some(path) = shown_file
        && let Some(group) = file_group(root, path, "file", Some("This File"), &finder, secrets, &mut left)
    {
        groups.push(group);
    }
    if on("files") {
        let mut paths = Vec::new();
        crate::common::walk_project_files(root, &[".git"], |file| {
            if let Ok(rel) = file.strip_prefix(root) {
                paths.push(rel.to_string_lossy().replace('\\', "/"));
            }
        });
        paths.sort_by_key(|p| p.to_lowercase());
        // (Pages are All Pages' when that's on too, by their titles: never found twice)
        let pages_too = on("pages");
        for path in paths.iter().filter(|p| wanted(p, &ask.include, &ask.exclude) && !(on("file") && Some(p.as_str()) == shown_file) && !(pages_too && p.starts_with(".taskproxy/pages/"))) {
            if left == 0 {
                break;
            }
            if stopped() {
                return over();
            }
            if let Some(group) = file_group(root, path, "files", None, &finder, secrets, &mut left) {
                groups.push(group);
            }
        }
    }
    if on("changes") {
        groups.extend(change_groups(root, selected_repo, &finder, secrets, ask, &mut left));
    }
    Ok(json!({ "groups": groups, "truncated": left == 0 }))
}

/// The newest search of each asker (`Ask::asker`), by number.
#[derive(Default)]
pub struct Searches(std::sync::Mutex<std::collections::HashMap<String, u64>>);

/// Numbers a search of `asker` as its newest: whether another took its place since is then `superseded`.
fn begin(app: &AppCtx, asker: &str) -> u64 {
    let Ok(mut all) = app.state::<Searches>().0.lock() else { return 0 };
    let newest = all.entry(asker.to_string()).or_default();
    *newest += 1;
    *newest
}

fn superseded(app: &AppCtx, asker: &str, number: u64) -> bool {
    !asker.is_empty() && app.state::<Searches>().0.lock().is_ok_and(|all| all.get(asker).is_some_and(|newest| *newest != number))
}

/// The open project searched (`project_search`): off the window's thread, every known secret masked first. A search
/// whose asker has asked again since is given up (2026-12-22: each letter typed left a search of the whole project
/// going).
pub async fn project_search(app: AppCtx, ask: Ask) -> Result<Value, String> {
    let root = super::logs::root(&app)?;
    let secrets = crate::services::secrets::known_values_now(&app);
    let selected = app.state::<crate::datatypes::CurrentProject>().lock().ok().and_then(|p| super::git_controller::selected_repo(&p.data));
    let number = begin(&app, &ask.asker);
    crate::app::spawn_blocking(move || search_unless(&root, &ask, selected, &secrets, || superseded(&app, &ask.asker, number))).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests;
