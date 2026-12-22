//! Docs that say when they're stale: a project page naming the project's files (in code spans, links or plain paths,
//! as `scripts/deploy.ps1`) that changed in git after the page last did, so what it says may no longer be so. Read
//! from the project's history (`git2`), the newest `MOST_WALKED` commits; a page with changes not committed yet
//! counts as changed now.

use crate::app::AppCtx;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The most commits looked through.
const MOST_WALKED: usize = 2_000;

/// The project's files a page's text names: code spans, link targets and plain paths that are files of the project.
pub fn named_files(root: &Path, text: &str) -> BTreeSet<String> {
    static NAMED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"`([^`\n]+)`|\]\(([^)\s]+)\)|(?:^|[\s(])((?:\.?/)?[\w.-]+(?:/[\w.-]+)+\.\w+)").expect("a name"));
    let mut out = BTreeSet::new();
    for c in NAMED.captures_iter(text) {
        let Some(found) = c.get(1).or(c.get(2)).or(c.get(3)) else { continue };
        let path = found.as_str().trim().trim_start_matches("./").trim_start_matches('/').replace('\\', "/");
        if path.is_empty() || path.contains("://") || path.starts_with("..") {
            continue;
        }
        // (A file of the project's once links are followed, not one a link in it leads to elsewhere)
        if crate::common::safe_relative_path(&path).is_ok() && root.join(&path).is_file() && crate::common::ensure_inside_root(root, &root.join(&path)).is_ok() {
            out.insert(path);
        }
    }
    out
}

/// When each of `paths` (from the repository's folder) last changed in its history, newest commits first: seconds
/// since 1970.
fn last_changes(repo: &git2::Repository, paths: &BTreeSet<String>) -> BTreeMap<String, i64> {
    let mut found = BTreeMap::new();
    let Ok(mut walk) = repo.revwalk() else { return found };
    if walk.push_head().is_err() || walk.set_sorting(git2::Sort::TIME).is_err() {
        return found;
    }
    for oid in walk.take(MOST_WALKED).flatten() {
        if found.len() == paths.len() {
            break;
        }
        let Ok(commit) = repo.find_commit(oid) else { continue };
        let tree = commit.tree().ok();
        let parent = commit.parent(0).ok().and_then(|p| p.tree().ok());
        let mut options = git2::DiffOptions::new();
        // (A path git can't take is in no commit)
        for p in paths.iter().filter(|p| !found.contains_key(*p)) {
            let _ = options.pathspec(p);
        }
        options.disable_pathspec_match(true);
        let Ok(diff) = repo.diff_tree_to_tree(parent.as_ref(), tree.as_ref(), Some(&mut options)) else { continue };
        for delta in diff.deltas() {
            if let Some(path) = delta.new_file().path().or(delta.old_file().path()) {
                found.entry(path.to_string_lossy().replace('\\', "/")).or_insert(commit.time().seconds());
            }
        }
    }
    found
}

/// The project's pages naming files changed since the page did: `[{id, title, changed: [{path, at}]}]` (`at` in
/// seconds since 1970).
pub fn stale_pages(root: &Path) -> Vec<Value> {
    let Ok(repo) = git2::Repository::discover(root) else { return Vec::new() };
    let Some(workdir) = repo.workdir().map(Path::to_path_buf) else { return Vec::new() };
    let in_repo = |path: &str| root.join(path).strip_prefix(&workdir).map(|p| p.to_string_lossy().replace('\\', "/")).ok();
    // (Only pages inside the project: a repository can bring its pages folder, or a page, as a link to anywhere)
    let pages: Vec<(String, String, String, BTreeSet<String>)> = super::page_format::page_files(root)
        .into_iter()
        .filter_map(|(id, path)| {
            let text = std::fs::read_to_string(path).ok()?;
            let title = super::page_format::parse(&text).title;
            Some((id.clone(), title, format!(".taskproxy/pages/{id}.md"), named_files(root, &text)))
        })
        .filter(|(_, _, _, named)| !named.is_empty())
        .collect();
    let mut wanted = BTreeSet::new();
    for (_, _, file, named) in &pages {
        wanted.extend(in_repo(file));
        wanted.extend(named.iter().filter_map(|n| in_repo(n)));
    }
    let changes = last_changes(&repo, &wanted);
    // (A page with changes not committed counts as changed now)
    let changed_here = |file: &str| in_repo(file).and_then(|p| repo.status_file(Path::new(&p)).ok()).is_some_and(|s| !s.is_empty() && !s.is_ignored());
    let mut out = Vec::new();
    for (id, title, file, named) in pages {
        if changed_here(&file) {
            continue;
        }
        let page_at = in_repo(&file).and_then(|p| changes.get(&p).copied()).unwrap_or(0);
        let changed: Vec<Value> = named
            .iter()
            .filter_map(|n| in_repo(n).and_then(|p| changes.get(&p).copied()).filter(|at| *at > page_at).map(|at| json!({ "path": n, "at": at })))
            .collect();
        if !changed.is_empty() {
            out.push(json!({ "id": id, "title": title, "changed": changed }));
        }
    }
    out
}

/// The most of a diff sent with a stale page, for a model to read.
const MOST_DIFF: usize = 60_000;

/// What changed in the files page `id` names since the page last changed in git: a unified diff of them from that
/// commit to HEAD, cut at `MOST_DIFF`; empty when none of them changed.
pub fn changes_since_page(root: &Path, id: &str) -> Result<String, String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(String::from("That isn't one of the project's pages."));
    }
    let file = format!(".taskproxy/pages/{id}.md");
    // (Inside the project once links are followed, as `page_format::page_files` lists them)
    crate::common::ensure_inside_root(root, &root.join(&file)).map_err(|_| String::from("That isn't one of the project's pages."))?;
    let text = std::fs::read_to_string(root.join(&file)).map_err(|_| String::from("That isn't one of the project's pages."))?;
    let named = named_files(root, &text);
    let repo = git2::Repository::discover(root).map_err(|_| String::from("The project isn't in a git repository."))?;
    let workdir = repo.workdir().map(Path::to_path_buf).ok_or_else(|| String::from("The repository has no working folder."))?;
    let in_repo = |path: &str| root.join(path).strip_prefix(&workdir).map(|p| p.to_string_lossy().replace('\\', "/")).ok();
    let page_path = in_repo(&file).ok_or_else(|| String::from("The page isn't in the repository."))?;
    // (The newest commit that changed the page)
    let mut walk = repo.revwalk().map_err(|e| e.to_string())?;
    // (No commits at all: the page isn't committed either)
    walk.push_head().map_err(|_| String::from("The page isn't committed yet."))?;
    walk.set_sorting(git2::Sort::TIME).map_err(|e| e.to_string())?;
    let mut page_commit = None;
    for oid in walk.take(MOST_WALKED).flatten() {
        let Ok(commit) = repo.find_commit(oid) else { continue };
        let tree = commit.tree().ok();
        let parent = commit.parent(0).ok().and_then(|p| p.tree().ok());
        let mut options = git2::DiffOptions::new();
        options.pathspec(&page_path).map_err(|e| e.to_string())?.disable_pathspec_match(true);
        if repo.diff_tree_to_tree(parent.as_ref(), tree.as_ref(), Some(&mut options)).is_ok_and(|d| d.deltas().len() > 0) {
            page_commit = Some(commit);
            break;
        }
    }
    let page_commit = page_commit.ok_or_else(|| String::from("The page isn't committed yet."))?;
    let head = repo.head().and_then(|h| h.peel_to_tree()).map_err(|e| e.to_string())?;
    let named: Vec<String> = named.iter().filter_map(|n| in_repo(n)).collect();
    // (Naming none of the project's files now, it has no changes: a diff with no paths would be every file's)
    if named.is_empty() {
        return Ok(String::new());
    }
    let mut options = git2::DiffOptions::new();
    for path in &named {
        options.pathspec(path).map_err(|e| e.to_string())?;
    }
    options.disable_pathspec_match(true);
    let diff = repo.diff_tree_to_tree(page_commit.tree().ok().as_ref(), Some(&head), Some(&mut options)).map_err(|e| e.to_string())?;
    let mut out = String::new();
    let _ = diff.print(git2::DiffFormat::Patch, |_, _, line| {
        if out.len() < MOST_DIFF {
            if matches!(line.origin(), '+' | '-' | ' ') {
                out.push(line.origin());
            }
            out.push_str(&String::from_utf8_lossy(line.content()));
        }
        true
    });
    if out.len() >= MOST_DIFF {
        out.push_str("\n… (cut)");
    }
    Ok(out)
}

/// What changed in a stale page's named files since it last did, for Suggest an Edit.
pub async fn docs_stale_changes(app: AppCtx, page: String) -> Result<String, String> {
    let root = super::logs::root(&app)?;
    crate::app::spawn_blocking(move || changes_since_page(&root, &page)).await.map_err(|e| e.to_string())?
}

/// The open project's pages naming files changed since they did.
pub async fn docs_stale(app: AppCtx) -> Result<Value, String> {
    let root = super::logs::root(&app)?;
    crate::app::spawn_blocking(move || Value::Array(stale_pages(&root))).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(repo: &git2::Repository, message: &str, time: i64) {
        let sig = git2::Signature::new("Test", "test@example.com", &git2::Time::new(time, 0)).unwrap();
        let mut index = repo.index().unwrap();
        index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let parents: Vec<git2::Commit> = repo.head().ok().and_then(|h| h.peel_to_commit().ok()).into_iter().collect();
        let parents: Vec<&git2::Commit> = parents.iter().collect();
        repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parents).unwrap();
    }

    #[test]
    fn a_pages_named_files_are_the_projects_files_it_names() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("scripts")).unwrap();
        std::fs::write(dir.path().join("scripts/deploy.ps1"), "").unwrap();
        std::fs::write(dir.path().join("README.md"), "").unwrap();
        let text = "Run `scripts/deploy.ps1`, see [the readme](README.md) and ./scripts/deploy.ps1, not `missing.ps1` or https://x.y/a.b";
        assert_eq!(named_files(dir.path(), text).into_iter().collect::<Vec<_>>(), ["README.md", "scripts/deploy.ps1"]);
    }

    /// A page naming a script changed after the page is stale; once the page is changed after it, it isn't.
    #[test]
    fn a_page_naming_a_file_changed_since_is_stale() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let repo = git2::Repository::init(root).unwrap();
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/deploy.ps1"), "v1").unwrap();
        std::fs::write(root.join(".taskproxy/pages/p1.md"), "---\ntitle: \"Deploying\"\n---\n\nRun `scripts/deploy.ps1`.\n").unwrap();
        commit(&repo, "Start", 1_000);
        assert!(stale_pages(root).is_empty());
        std::fs::write(root.join("scripts/deploy.ps1"), "v2").unwrap();
        commit(&repo, "Change the script", 2_000);
        let stale = stale_pages(root);
        assert_eq!(stale.len(), 1);
        assert_eq!((stale[0]["title"].as_str(), stale[0]["changed"][0]["path"].as_str(), stale[0]["changed"][0]["at"].as_i64()), (Some("Deploying"), Some("scripts/deploy.ps1"), Some(2_000)));
        std::fs::write(root.join(".taskproxy/pages/p1.md"), "---\ntitle: \"Deploying\"\n---\n\nRun `scripts/deploy.ps1` (now v2).\n").unwrap();
        assert!(stale_pages(root).is_empty(), "being edited counts as changed now");
        commit(&repo, "Update the page", 3_000);
        assert!(stale_pages(root).is_empty());
    }

    /// What changed in a page's named files since the page last did: their diff, from the page's commit to HEAD.
    #[test]
    fn a_stale_pages_changes_are_its_named_files_diff_since_it_changed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let repo = git2::Repository::init(root).unwrap();
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/deploy.ps1"), "Deploy-Site -Slot blue\n").unwrap();
        std::fs::write(root.join("other.txt"), "a\n").unwrap();
        assert!(changes_since_page(root, "p1").is_err(), "no such page");
        std::fs::write(root.join(".taskproxy/pages/p1.md"), "Run `scripts/deploy.ps1`.\n").unwrap();
        assert!(changes_since_page(root, "p1").unwrap_err().contains("isn't committed"));
        commit(&repo, "Start", 1_000);
        assert_eq!(changes_since_page(root, "p1").unwrap(), "", "nothing changed since");
        std::fs::write(root.join("scripts/deploy.ps1"), "Deploy-Site -Slot green\n").unwrap();
        std::fs::write(root.join("other.txt"), "b\n").unwrap();
        commit(&repo, "Green", 2_000);
        let diff = changes_since_page(root, "p1").unwrap();
        assert!(diff.contains("-Deploy-Site -Slot blue") && diff.contains("+Deploy-Site -Slot green"), "{diff}");
        assert!(!diff.contains("other.txt"), "only the files it names");
        assert!(changes_since_page(root, "../secret").is_err());
    }

    /// Pages through a link out of the project are never read for staleness or their changes, and a file a page names
    /// through a link out of it isn't one of its files (a repository can point its pages folder, or a path, anywhere).
    #[cfg(unix)]
    #[test]
    fn pages_and_files_through_links_out_of_the_project_are_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(outside.join("notes")).unwrap();
        std::fs::write(outside.join("p1.md"), "---\ntitle: \"Away\"\n---\n\nRun `scripts/deploy.ps1`.\n").unwrap();
        std::fs::write(outside.join("notes/private.txt"), "x").unwrap();
        let repo = git2::Repository::init(&root).unwrap();
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/deploy.ps1"), "v1").unwrap();
        std::os::unix::fs::symlink(&outside, root.join(".taskproxy/pages")).unwrap();
        std::os::unix::fs::symlink(outside.join("notes"), root.join("notes")).unwrap();
        commit(&repo, "Start", 1_000);
        std::fs::write(root.join("scripts/deploy.ps1"), "v2").unwrap();
        commit(&repo, "Change the script", 2_000);
        assert!(stale_pages(&root).is_empty(), "{:?}", stale_pages(&root));
        assert_eq!(changes_since_page(&root, "p1").unwrap_err(), "That isn't one of the project's pages.");
        assert!(named_files(&root, "See `notes/private.txt` and `scripts/deploy.ps1`.").into_iter().eq([String::from("scripts/deploy.ps1")]));
    }

    /// A page whose named files are all gone has no changes to show, never the diff of every other file.
    #[test]
    fn a_page_naming_no_file_now_has_no_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let repo = git2::Repository::init(root).unwrap();
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/deploy.ps1"), "Deploy-Site\n").unwrap();
        std::fs::write(root.join("secrets.txt"), "a\n").unwrap();
        std::fs::write(root.join(".taskproxy/pages/p1.md"), "Run `scripts/deploy.ps1`.\n").unwrap();
        commit(&repo, "Start", 1_000);
        std::fs::remove_file(root.join("scripts/deploy.ps1")).unwrap();
        std::fs::write(root.join("secrets.txt"), "b\n").unwrap();
        commit(&repo, "Remove the script", 2_000);
        assert_eq!(changes_since_page(root, "p1").unwrap(), "");
    }
}
