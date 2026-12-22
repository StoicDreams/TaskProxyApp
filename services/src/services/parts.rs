//! A project's parts (its apps, forms, services...), listed in `.taskproxy/parts.json` and committed with it, so one view
//! shows everything about one part: its code, its tag in the logs, its docs pages, its tickets and its scripts. A
//! long list can be written by a script of the project's own (from its ORM definitions or a folder of forms), since
//! the file is plain JSON.
//!
//! `parts_commits` gives the recent commits that touched a part's code, from whichever repository holds each of its
//! paths (a project's nested repositories included).

use crate::app::AppCtx;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

/// Where a project lists its parts.
pub const PARTS_FILE: &str = ".taskproxy/parts.json";
/// The most commits walked looking for a part's.
const MOST_WALKED: usize = 5_000;

/// A link of a part's: a name and where it goes (an app route such as `/plugin/jira/search?jql=…`, or a web
/// address).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PartLink {
    pub name: String,
    pub to: String,
}

/// One part of a project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Part {
    pub id: String,
    pub name: String,
    /// What it's listed under (Apps, Forms...).
    pub group: String,
    pub description: String,
    /// Its code: files, folders, or patterns (`site/forms/contact*`), from the project's folder.
    pub code: Vec<String>,
    /// Its entries in the logs: a search of the Logs page's (`form=contact`, `app:shop`).
    pub logs: String,
    /// Its docs: the project's pages, by their route (`/` and the page's id).
    pub docs: Vec<String>,
    /// Its tickets: a search or label in a ticket plugin, or a web address.
    pub tickets: Vec<PartLink>,
    /// Its common scripts: the project's `.ps1` files.
    pub scripts: Vec<String>,
    /// Its open tickets: a search of the ticket plugins' (everyone's, not only yours), listed in its view.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ticket_search: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Parts {
    pub parts: Vec<Part>,
}

use super::project_paths::inside;
use super::whole_files::{Base, Read};

/// The open project's parts (none listed: none).
pub fn parts_list(app: &AppCtx) -> Result<Parts, String> {
    read_parts(&super::logs::root(app)?)
}

/// The open project's parts with the hash of the file they were read from, which a save is sent with (`parts_save`).
pub fn parts_read(app: &AppCtx) -> Result<Read<Parts>, String> {
    let (value, hash) = super::whole_files::read_json(&super::logs::root(app)?, PARTS_FILE)?;
    Ok(Read { value, hash })
}

/// The parts listed in the project at `root` (none listed: none). Only its own file: one that's a link out of the
/// project (a repository can bring one to anywhere) is refused, never read.
fn read_parts(root: &Path) -> Result<Parts, String> {
    super::whole_files::read_json(root, PARTS_FILE).map(|(parts, _)| parts)
}

/// Saves the open project's parts, each named, with an id of its own and its paths inside the project, unless the file
/// changed since `base` was read (`whole_files`). The new hash.
pub fn parts_save(app: &AppCtx, parts: Parts, base: &Base) -> Result<String, String> {
    let mut ids = std::collections::HashSet::new();
    for part in &parts.parts {
        if part.id.trim().is_empty() || !ids.insert(part.id.clone()) {
            return Err(String::from("Each part needs an id of its own."));
        }
        if part.name.trim().is_empty() {
            return Err(String::from("Each part needs a name."));
        }
        if let Some(bad) = part.code.iter().chain(&part.scripts).find(|p| !inside(p)) {
            return Err(format!("{}'s {bad} isn't a path inside the project.", part.name));
        }
        if let Some(bad) = part.scripts.iter().find(|s| !s.to_lowercase().ends_with(".ps1")) {
            return Err(format!("{}'s script {bad} isn't a PowerShell script (.ps1).", part.name));
        }
    }
    super::whole_files::save_json(&super::logs::root(app)?, PARTS_FILE, &parts, base)
}

/// The recent commits (newest first, at most `limit`) that touched any of `code` (paths or patterns from `root`), in
/// whichever repositories hold them.
pub fn commits_touching(root: &Path, code: &[String], limit: usize) -> Result<Vec<Value>, String> {
    // Each path's repository, and the path from that repository's folder
    let mut by_repo: Vec<(std::path::PathBuf, Vec<String>)> = Vec::new();
    for path in code.iter().map(|p| p.trim().replace('\\', "/")).filter(|p| inside(p)) {
        // (The folder holding the path, or the deepest part of it there is before a pattern)
        let fixed: Vec<&str> = path.split('/').take_while(|s| !s.contains(['*', '?', '['])).collect();
        let mut look = root.join(fixed.join("/"));
        while !look.exists() && look != root {
            look = look.parent().map(Path::to_path_buf).unwrap_or_else(|| root.to_path_buf());
        }
        let Ok(repo) = git2::Repository::discover(&look) else { continue };
        let Some(workdir) = repo.workdir().map(Path::to_path_buf) else { continue };
        let Ok(within) = root.join(&path).strip_prefix(&workdir).map(|p| p.to_string_lossy().replace('\\', "/")) else { continue };
        match by_repo.iter_mut().find(|(w, _)| *w == workdir) {
            Some((_, paths)) => paths.push(within),
            None => by_repo.push((workdir, vec![within])),
        }
    }
    let mut found: Vec<(i64, Value)> = Vec::new();
    for (workdir, paths) in by_repo {
        let repo = git2::Repository::open(&workdir).map_err(|e| e.to_string())?;
        let repo_name = workdir.strip_prefix(root).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        for (time, commit) in repo_commits(&repo, &paths, limit)? {
            let mut commit = commit;
            commit["repo"] = Value::String(repo_name.clone());
            found.push((time, commit));
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    Ok(found.into_iter().take(limit).map(|(_, c)| c).collect())
}

/// `repo`'s commits from HEAD that changed any of `paths` (patterns as git takes them), newest first.
fn repo_commits(repo: &git2::Repository, paths: &[String], limit: usize) -> Result<Vec<(i64, Value)>, String> {
    let mut walk = repo.revwalk().map_err(|e| e.to_string())?;
    if walk.push_head().is_err() {
        return Ok(Vec::new());
    }
    walk.set_sorting(git2::Sort::TIME).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for oid in walk.take(MOST_WALKED).flatten() {
        let Ok(commit) = repo.find_commit(oid) else { continue };
        let tree = commit.tree().ok();
        let parent = commit.parent(0).ok().and_then(|p| p.tree().ok());
        let mut options = git2::DiffOptions::new();
        for p in paths {
            options.pathspec(p).map_err(|e| e.to_string())?;
        }
        let Ok(diff) = repo.diff_tree_to_tree(parent.as_ref(), tree.as_ref(), Some(&mut options)) else { continue };
        if diff.deltas().len() == 0 {
            continue;
        }
        let files: Vec<String> = diff.deltas().filter_map(|d| d.new_file().path().or(d.old_file().path()).map(|p| p.to_string_lossy().replace('\\', "/"))).take(20).collect();
        let time = commit.time().seconds();
        out.push((
            time,
            json!({
                "id": oid.to_string(),
                "short": oid.to_string()[..7].to_string(),
                "summary": commit.summary().unwrap_or_default(),
                "author": commit.author().name().unwrap_or_default(),
                "time": time,
                "files": files,
            }),
        ));
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

/// The recent commits that touched part `id`'s code.
pub fn parts_commits(app: &AppCtx, id: String, limit: Option<usize>) -> Result<Vec<Value>, String> {
    let root = super::logs::root(app)?;
    let parts = parts_list(app)?;
    let part = parts.parts.into_iter().find(|p| p.id == id).ok_or_else(|| String::from("That part isn't in this project's parts."))?;
    commits_touching(&root, &part.code, limit.unwrap_or(20).min(200))
}

/// A part's name from its folder's: its last part's words, each capitalised (`site/contact_form` → `Contact Form`).
pub fn name_for_folder(folder: &str) -> String {
    let last = folder.trim().trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = last.split('.').next().unwrap_or(last);
    let mut name = String::new();
    let mut prev: Option<char> = None;
    for c in stem.chars() {
        let new_word = matches!(c, '-' | '_' | ' ') || (c.is_uppercase() && prev.is_some_and(|p| p.is_lowercase()));
        if matches!(c, '-' | '_' | ' ') {
            prev = Some(' ');
            continue;
        }
        if (new_word || prev == Some(' ')) && !name.is_empty() && !name.ends_with(' ') {
            name.push(' ');
        }
        if name.is_empty() || name.ends_with(' ') {
            name.extend(c.to_uppercase());
        } else {
            name.push(c);
        }
        prev = Some(c);
    }
    name
}

/// Whether `text` (lowercased) holds `word` (lowercased) as a word of its own, not inside another.
fn holds_word(text: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    text.match_indices(word).any(|(at, _)| edge(text[..at].chars().next_back()) && edge(text[at + word.len()..].chars().next()))
}

/// What a part made from code folder `folder` probably has, to offer (never added by itself): a name from the
/// folder's, the scripts inside it, and the project's pages naming the folder or that name (`{name, scripts,
/// docs: [{route, title}]}`).
pub fn suggest_for_folder(root: &Path, folder: &str) -> Result<Value, String> {
    let folder = folder.trim().trim_end_matches('/').replace('\\', "/");
    if !inside(&folder) || !root.join(&folder).is_dir() {
        return Err(format!("{folder} isn't a folder of the project."));
    }
    let name = name_for_folder(&folder);
    let query = super::project_paths::PathQuery { dir: folder.clone(), folders: false, extensions: vec![String::from(".ps1")], limit: Some(50), ..Default::default() };
    let scripts: Vec<String> = super::project_paths::paths_in(root, &query)?.iter().filter_map(|p| p["path"].as_str()).map(String::from).collect();
    let last = folder.rsplit('/').next().unwrap_or_default().to_lowercase();
    let mut docs: Vec<(String, String)> = Vec::new();
    for (id, path) in super::page_format::page_files(root) {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let lower = text.to_lowercase();
        let named = lower.contains(&folder.to_lowercase()) || (last.chars().count() >= 3 && holds_word(&lower, &last)) || (name.contains(' ') && holds_word(&lower, &name.to_lowercase()));
        if named {
            docs.push((format!("/{id}"), super::page_format::parse(&text).title));
        }
    }
    docs.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then_with(|| a.0.cmp(&b.0)));
    Ok(json!({ "name": name, "scripts": scripts, "docs": docs.into_iter().map(|(route, title)| json!({ "route": route, "title": title })).collect::<Vec<_>>() }))
}

/// What a part with code folder `folder` probably has (`suggest_for_folder`), in the open project.
pub fn parts_suggest(app: &AppCtx, folder: String) -> Result<Value, String> {
    let root = super::logs::root(app)?;
    suggest_for_folder(&root, &folder)
}

// ---- The AI Guide: suggesting the project's parts ----

/// The project's folders among `files`, at most three deep, each with how many files are under it.
fn folders_of(files: &[String]) -> Vec<(String, usize)> {
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for file in files.iter().filter(|f| !f.starts_with(".taskproxy/") && !f.starts_with(".github/")) {
        let parts: Vec<&str> = file.split('/').collect();
        for depth in 1..parts.len().min(4) {
            *counts.entry(parts[..depth].join("/")).or_insert(0) += 1;
        }
    }
    counts.into_iter().collect()
}

/// Whether a file probably says the project's routes or screens (`routes.ts`, `urls.py`, a controller).
fn says_routes(path: &str) -> bool {
    let lower = path.to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    name.contains("route") || name == "urls.py" || name == "app.razor" || lower.contains("controller")
}

/// The project's pages: their route and title.
fn pages_of(root: &Path) -> Vec<(String, String)> {
    // (Only pages inside the project: these go to AI)
    let mut pages: Vec<(String, String)> = super::page_format::page_files(root)
        .into_iter()
        .filter_map(|(id, path)| {
            let text = std::fs::read_to_string(path).ok()?;
            Some((format!("/{id}"), super::page_format::parse(&text).title))
        })
        .collect();
    pages.sort();
    pages
}

/// What AI is sent about the project's parts, read from `root` (`files` its files), every one of `secrets` masked:
/// its folders, files that route, its pages, its logs' sources and formats, its scripts, and the parts listed now.
pub fn guide_context(root: &Path, files: &[String], secrets: &[String]) -> String {
    use super::ai_guide::{cut, read_cut};
    let mut text = String::from("### The project's folders, with how many files each holds\n\n");
    for (folder, count) in folders_of(files).into_iter().take(200) {
        text.push_str(&format!("- {folder} ({count})\n"));
    }
    let routes: Vec<&String> = files.iter().filter(|f| says_routes(f)).take(60).collect();
    if !routes.is_empty() {
        text.push_str(&format!("\n### Files that route or control screens\n\n{}\n", routes.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n")));
        for path in routes.iter().filter(|f| f.to_lowercase().contains("route")).take(6) {
            if let Some(read) = read_cut(root, path, 1_500, secrets) {
                text.push_str(&format!("\n### File: {path}\n\n{read}\n"));
            }
        }
    }
    let pages = pages_of(root);
    text.push_str(&format!("\n### The project's pages (route: title)\n\n{}\n", if pages.is_empty() { String::from("None.") } else { pages.iter().take(150).map(|(r, t)| format!("- {r}: {t}")).collect::<Vec<_>>().join("\n") }));
    for path in [".taskproxy/logs/sources.json", ".taskproxy/logs/formats.json"] {
        if let Some(read) = read_cut(root, path, 1_500, secrets) {
            text.push_str(&format!("\n### The project's log {}: {path}\n\n{read}\n", if path.ends_with("sources.json") { "sources" } else { "formats (their fields)" }));
        }
    }
    let scripts = super::ai_guide::scripts_in(files);
    text.push_str(&format!("\n### The project's PowerShell scripts\n\n{}\n", if scripts.is_empty() { String::from("None.") } else { scripts.iter().map(|s| format!("- {s}")).collect::<Vec<_>>().join("\n") }));
    let listed: Vec<String> = read_parts(root).unwrap_or_default().parts.iter().map(|p| format!("- {} ({}): {}", p.name, p.id, p.code.join(", "))).collect();
    text.push_str(&format!("\n### The parts listed now in {PARTS_FILE}\n\n{}\n", if listed.is_empty() { String::from("None.") } else { listed.join("\n") }));
    cut(&text, super::ai_guide::MOST_CONTEXT)
}

/// What AI is asked for the project's parts.
pub fn guide_request() -> String {
    format!(
        r#"Propose the project's parts for Task Proxy's Parts page ({PARTS_FILE}): its apps, forms, screens, services or modules, each one thing a developer looks into as a whole, from the project's folders and files above.

Reply with only a JSON array. Each item is one part:
{{"id": "checkout", "name": "Checkout", "group": "Apps", "description": "one line of what it is", "code": ["site/checkout"], "docs": ["/<a page's route from the list above>"], "logs": "a search of its entries in the logs, such as app:checkout", "scripts": ["a .ps1 listed above"], "reason": "one line saying why"}}
- "code": its folders or files, or patterns such as site/forms/contact*, by their paths above. Every part has code.
- "docs", "scripts" and "logs" only when the lists above show them; "logs" only from the log formats' fields.
Keep the parts listed now while the files still show them."#
    )
}

/// One part of AI's answer as one that can be saved: its code paths in the project (there, or a pattern), its docs
/// the project's pages, its scripts the project's. None when it can't be one.
pub fn guide_part(root: &Path, item: &Value, pages: &[String], scripts: &[String]) -> Option<super::ai_guide::Suggested> {
    use super::ai_guide::{MOST_REASON, one_line, project_path, script_named, slug, text_of, texts_of};
    let name = one_line(&text_of(item, "name"), 60);
    let code: Vec<String> = texts_of(item, "code").iter().filter_map(|c| project_path(c)).filter(|c| c.contains('*') || root.join(c).exists()).take(10).collect();
    if name.is_empty() || code.is_empty() {
        return None;
    }
    let id = slug(&text_of(item, "id"));
    let part = Part {
        id: if id.is_empty() { slug(&name) } else { id },
        name,
        group: one_line(&text_of(item, "group"), 40),
        description: one_line(&text_of(item, "description"), 300),
        code,
        logs: one_line(&text_of(item, "logs"), 120),
        docs: texts_of(item, "docs").into_iter().map(|d| if d.starts_with('/') { d } else { format!("/{d}") }).filter(|d| pages.contains(d)).collect(),
        tickets: Vec::new(),
        scripts: texts_of(item, "scripts").iter().filter_map(|s| script_named(scripts, s)).collect(),
        ticket_search: String::new(),
    };
    if part.id.is_empty() {
        return None;
    }
    Some(super::ai_guide::Suggested { item: serde_json::to_value(&part).ok()?, reason: one_line(&text_of(item, "reason"), MOST_REASON) })
}

/// The parts in AI's answer, each read by `guide_part` and named once. None when the answer holds no list.
pub fn guide_answer(root: &Path, answer: &str, pages: &[String], scripts: &[String]) -> Option<Vec<super::ai_guide::Suggested>> {
    let items = super::ai_guide::json_list_in(answer, "parts")?;
    let mut read: Vec<super::ai_guide::Suggested> = Vec::new();
    for item in &items {
        if let Some(s) = guide_part(root, item, pages, scripts)
            && !read.iter().any(|r| r.item["id"] == s.item["id"])
        {
            read.push(s);
        }
    }
    Some(read)
}

/// The AI Guide's Suggest the Project's Parts: the project's folders, routes, pages, logs and scripts (secrets masked)
/// sent to AI, and its answer compared with the parts listed now. Only in a trusted project with the AI Guide on.
/// Saves nothing: the window saves what's chosen with `parts_save`.
pub async fn parts_guide(app: AppCtx) -> Result<super::ai_guide::Proposal, String> {
    let root = super::ai_guide::ready(&app)?;
    let Read { value: current, hash } = parts_read(&app)?;
    let secrets = super::secrets::known_values_now(&app);
    let gather_root = root.clone();
    let (context, scripts, pages) = crate::app::spawn_blocking(move || {
        let files = super::ai_guide::files_in(&gather_root);
        let pages: Vec<String> = pages_of(&gather_root).into_iter().map(|(route, _)| route).collect();
        (guide_context(&gather_root, &files, &secrets), super::ai_guide::scripts_in(&files), pages)
    })
    .await
    .map_err(|err| err.to_string())?;
    let answer = super::ai_guide::write(&app, &guide_request(), &context).await?;
    let suggested = guide_answer(&root, &answer, &pages, &scripts).ok_or_else(|| String::from(super::ai_guide::UNREAD))?;
    let whole = serde_json::to_value(&current).map_err(|err| err.to_string())?;
    Ok(super::ai_guide::compare(whole, "parts", suggested, super::ai_guide::same_named, |p| {
        let code: Vec<&str> = p["code"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let group = p["group"].as_str().filter(|g| !g.is_empty()).map(|g| format!("{g}: ")).unwrap_or_default();
        format!("{group}{}", code.join(", "))
    })
    .based(hash))
}

#[cfg(test)]
mod tests {
    use super::*;
    use git2::{Repository, Signature};

    fn project(dir: &Path) -> AppCtx {
        let (app, _) = crate::app::tests::test_app(dir);
        let root = dir.join("repo");
        std::fs::create_dir_all(&root).unwrap();
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = root.to_string_lossy().into_owned();
        app
    }

    /// The parts file and pages are only the project's own: a parts file or pages folder that's a link out of it is
    /// never read, for the Parts page, its suggestions or what AI is sent.
    #[cfg(unix)]
    #[test]
    fn parts_and_pages_through_links_out_of_the_project_are_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let root = dir.path().join("repo");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(outside.join("pages")).unwrap();
        std::fs::write(outside.join("parts.json"), r#"{"parts":[{"id":"away","name":"Away","code":["x"]}]}"#).unwrap();
        std::fs::write(outside.join("pages/p1.md"), "---\ntitle: \"Forms away\"\n---\n\nThe forms folder.\n").unwrap();
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::create_dir_all(root.join("site/forms")).unwrap();
        std::os::unix::fs::symlink(outside.join("parts.json"), root.join(PARTS_FILE)).unwrap();
        std::os::unix::fs::symlink(outside.join("pages"), root.join(".taskproxy/pages")).unwrap();
        assert!(parts_list(&app).unwrap_err().contains("outside the project"));
        assert!(pages_of(&root).is_empty());
        assert_eq!(suggest_for_folder(&root, "site/forms").unwrap()["docs"], serde_json::json!([]));
        let context = guide_context(&root, &[], &[]);
        assert!(!context.contains("Away") && !context.contains("Forms away"), "{context}");
    }

    /// Every save of a project's own `.taskproxy` file refuses one a repository brought as a link out of the project,
    /// writing nothing there.
    #[cfg(unix)]
    #[tokio::test]
    async fn saves_into_a_taskproxy_link_out_of_the_project_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.path().join("repo/.taskproxy")).unwrap();
        let saves = [
            ("parts_save", serde_json::json!({ "parts": { "parts": [] }, "base": "none" })),
            ("triggers_save", serde_json::json!({ "triggers": { "triggers": [] }, "base": "none" })),
            ("project_services_save", serde_json::json!({ "services": { "services": [] }, "base": "none" })),
            ("servers_save", serde_json::json!({ "servers": { "servers": [] }, "base": "none" })),
            ("setup_save", serde_json::json!({ "setup": { "requirements": [] }, "base": "none" })),
            ("logs_save_settings", serde_json::json!({ "settings": { "sources": [] }, "base": "none" })),
            ("logs_save_formats", serde_json::json!({ "formats": [], "base": "none" })),
            ("logs_save_reports", serde_json::json!({ "reports": { "reports": [] }, "base": "none" })),
            ("databases_save", serde_json::json!({ "databases": { "connections": [] }, "base": "none" })),
        ];
        for (name, args) in saves {
            let said = crate::commands::from_window(&app, "taskproxy", name, crate::commands::Args::new(args).unwrap()).await;
            let refused = said.expect_err(name);
            assert!(refused.contains("outside the project"), "{name}: {refused}");
        }
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0, "nothing written through the link");
    }

    /// Commits `files` (path, text) to `repo` with `message`, at `time` seconds.
    fn commit(repo: &Repository, files: &[(&str, &str)], message: &str, time: i64) {
        let workdir = repo.workdir().unwrap().to_path_buf();
        let mut index = repo.index().unwrap();
        for (path, text) in files {
            let full = workdir.join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(&full, text).unwrap();
            index.add_path(Path::new(path)).unwrap();
        }
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let sig = Signature::new("Pat", "pat@example.com", &git2::Time::new(time, 0)).unwrap();
        let parents: Vec<git2::Commit> = repo.head().ok().and_then(|h| h.peel_to_commit().ok()).into_iter().collect();
        let parents: Vec<&git2::Commit> = parents.iter().collect();
        repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parents).unwrap();
    }

    #[test]
    fn parts_are_saved_in_the_project_and_checked() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        assert_eq!(parts_list(&app).unwrap(), Parts::default());
        let part = Part { id: String::from("contact"), name: String::from("Contact form"), code: vec![String::from("site/forms/contact*")], scripts: vec![String::from("scripts/Deploy.ps1")], ..Default::default() };
        parts_save(&app, Parts { parts: vec![part.clone()] }, &crate::services::whole_files::Base::unchecked()).unwrap();
        assert_eq!(parts_list(&app).unwrap().parts, std::slice::from_ref(&part));
        let outside = Part { code: vec![String::from("../other")], ..part.clone() };
        assert!(parts_save(&app, Parts { parts: vec![outside] }, &crate::services::whole_files::Base::unchecked()).is_err(), "code stays inside the project");
        let whole = Part { scripts: vec![String::from("/etc/x.ps1")], ..part.clone() };
        assert!(parts_save(&app, Parts { parts: vec![whole] }, &crate::services::whole_files::Base::unchecked()).is_err());
        let twice = Parts { parts: vec![part.clone(), part] };
        assert!(parts_save(&app, twice, &crate::services::whole_files::Base::unchecked()).is_err(), "ids are unique");
    }

    #[test]
    fn a_parts_commits_are_those_touching_its_code_in_the_repository_holding_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let root = dir.path().join("repo");
        let outer = Repository::init(&root).unwrap();
        commit(&outer, &[("README.md", "a")], "Start", 1_000);
        commit(&outer, &[("site/forms/contact.cfm", "1"), ("site/forms/order.cfm", "1")], "Add the forms", 2_000);
        commit(&outer, &[("site/forms/order.cfm", "2")], "Fix the order form", 3_000);
        commit(&outer, &[("site/forms/contact.cfm", "2")], "Fix the contact form", 4_000);
        // A nested repository of its own
        let inner = Repository::init(root.join("api")).unwrap();
        commit(&inner, &[("contact/handler.cs", "1")], "Contact handler", 3_500);
        let part = Part { id: String::from("contact"), name: String::from("Contact"), code: vec![String::from("site/forms/contact*"), String::from("api/contact")], ..Default::default() };
        parts_save(&app, Parts { parts: vec![part] }, &crate::services::whole_files::Base::unchecked()).unwrap();
        let commits = parts_commits(&app, String::from("contact"), None).unwrap();
        let summaries: Vec<&str> = commits.iter().map(|c| c["summary"].as_str().unwrap()).collect();
        assert_eq!(summaries, ["Fix the contact form", "Contact handler", "Add the forms"]);
        assert_eq!(commits[1]["repo"], "api");
        assert_eq!(commits[0]["files"], json!(["site/forms/contact.cfm"]));
        assert_eq!(parts_commits(&app, String::from("contact"), Some(1)).unwrap().len(), 1);
    }

    #[test]
    fn a_folder_suggests_a_name_its_scripts_and_the_pages_naming_it() {
        assert_eq!(name_for_folder("site/contact_form/"), "Contact Form");
        assert_eq!(name_for_folder("apps/orderHistory"), "Order History");
        assert_eq!(name_for_folder("shop"), "Shop");
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for (file, text) in [
            ("site/checkout/pay.cfm", "x"),
            ("site/checkout/tools/Reset.ps1", "x"),
            ("scripts/Deploy.ps1", "x"),
            (".taskproxy/pages/p1.md", "---\ntitle: \"Paying\"\n---\n\nThe checkout takes cards."),
            (".taskproxy/pages/p2.md", "---\ntitle: \"Layout\"\n---\n\nSee site/checkout/pay.cfm."),
            (".taskproxy/pages/p3.md", "---\ntitle: \"Other\"\n---\n\nThe checkouts list (not the word alone)."),
        ] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), text).unwrap();
        }
        let got = suggest_for_folder(root, "site/checkout").unwrap();
        assert_eq!(got["name"], "Checkout");
        assert_eq!(got["scripts"], json!(["site/checkout/tools/Reset.ps1"]));
        assert_eq!(got["docs"], json!([{ "route": "/p2", "title": "Layout" }, { "route": "/p1", "title": "Paying" }]));
        assert!(suggest_for_folder(root, "../elsewhere").is_err());
        assert!(suggest_for_folder(root, "site/checkout/pay.cfm").is_err(), "only folders");
    }
    #[test]
    fn the_guides_context_lists_folders_routes_pages_and_logs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let w = super::super::ai_guide::tests::write_file;
        w(root, "site/checkout/pay.cfm", "x");
        w(root, "site/checkout/cart.cfm", "x");
        w(root, "src/app.routes.ts", "{ path: 'checkout' } token hunter2-very-secret");
        w(root, ".taskproxy/pages/p1.md", "---\ntitle: \"Paying\"\n---\n\nText.");
        w(root, ".taskproxy/logs/formats.json", r#"[{ "id": "app", "columns": ["time", "app", "form"] }]"#);
        w(root, "scripts/Reset.ps1", "x");
        let files = super::super::ai_guide::files_in(root);
        let context = guide_context(root, &files, &[String::from("hunter2-very-secret")]);
        assert!(context.contains("- site/checkout (2)") && context.contains("- src/app.routes.ts") && context.contains("path: 'checkout'"), "{context}");
        assert!(context.contains("- /p1: Paying") && context.contains("\"form\"") && context.contains("- scripts/Reset.ps1") && !context.contains("hunter2"), "{context}");
    }

    #[test]
    fn the_guides_answer_is_read_as_parts_that_can_be_saved() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        super::super::ai_guide::tests::write_file(root, "site/checkout/pay.cfm", "x");
        let pages = vec![String::from("/p1")];
        let scripts = vec![String::from("scripts/Reset.ps1")];
        let answer = r#"{"parts": [
            { "name": "Checkout", "group": "Apps", "code": ["./site/checkout/", "../elsewhere", "site/forms/contact*"], "docs": ["p1", "/invented"], "scripts": ["scripts/reset.ps1", "x.ps1"], "logs": "app:checkout", "reason": "its own folder" },
            { "name": "Nothing", "code": ["missing/folder"] },
            { "name": "", "code": ["site"] }
        ]}"#;
        let read = guide_answer(root, answer, &pages, &scripts).unwrap();
        assert_eq!(read.len(), 1);
        let part: Part = serde_json::from_value(read[0].item.clone()).unwrap();
        assert_eq!(part, Part { id: String::from("checkout"), name: String::from("Checkout"), group: String::from("Apps"), code: vec![String::from("site/checkout"), String::from("site/forms/contact*")], docs: vec![String::from("/p1")], scripts: vec![String::from("scripts/Reset.ps1")], logs: String::from("app:checkout"), ..Default::default() });
        // Saved as Parts saves it
        let app = project(dir.path());
        parts_save(&app, Parts { parts: vec![part] }, &crate::services::whole_files::Base::unchecked()).unwrap();
        assert_eq!(guide_answer(root, "I can't tell.", &pages, &scripts), None);
    }

}
