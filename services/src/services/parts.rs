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
use std::path::{Component, Path};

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
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Parts {
    pub parts: Vec<Part>,
}

/// A path of the project's as a part names it: inside the project, never whole or climbing out.
fn inside(path: &str) -> bool {
    let p = Path::new(path.trim());
    !path.trim().is_empty() && p.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// The open project's parts (none listed: none).
pub fn parts_list(app: &AppCtx) -> Result<Parts, String> {
    let root = super::logs::root(app)?;
    match std::fs::read_to_string(root.join(PARTS_FILE)) {
        Ok(text) => serde_json::from_str(&text).map_err(|err| format!("{PARTS_FILE} can't be read: {err}")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Parts::default()),
        Err(err) => Err(format!("{PARTS_FILE} can't be read: {err}")),
    }
}

/// Saves the open project's parts, each named, with an id of its own and its paths inside the project.
pub fn parts_save(app: &AppCtx, parts: Parts) -> Result<(), String> {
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
    let root = super::logs::root(app)?;
    let text = serde_json::to_string_pretty(&parts).map_err(|err| err.to_string())? + "\n";
    crate::common::write_atomic(&root.join(PARTS_FILE), text.as_bytes()).map_err(|err| format!("{PARTS_FILE} can't be saved: {err}"))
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
            options.pathspec(p);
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
        parts_save(&app, Parts { parts: vec![part.clone()] }).unwrap();
        assert_eq!(parts_list(&app).unwrap().parts, std::slice::from_ref(&part));
        let outside = Part { code: vec![String::from("../other")], ..part.clone() };
        assert!(parts_save(&app, Parts { parts: vec![outside] }).is_err(), "code stays inside the project");
        let whole = Part { scripts: vec![String::from("/etc/x.ps1")], ..part.clone() };
        assert!(parts_save(&app, Parts { parts: vec![whole] }).is_err());
        let twice = Parts { parts: vec![part.clone(), part] };
        assert!(parts_save(&app, twice).is_err(), "ids are unique");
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
        parts_save(&app, Parts { parts: vec![part] }).unwrap();
        let commits = parts_commits(&app, String::from("contact"), None).unwrap();
        let summaries: Vec<&str> = commits.iter().map(|c| c["summary"].as_str().unwrap()).collect();
        assert_eq!(summaries, ["Fix the contact form", "Contact handler", "Add the forms"]);
        assert_eq!(commits[1]["repo"], "api");
        assert_eq!(commits[0]["files"], json!(["site/forms/contact.cfm"]));
        assert_eq!(parts_commits(&app, String::from("contact"), Some(1)).unwrap().len(), 1);
    }
}
