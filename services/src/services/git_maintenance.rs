//! The Git Controller's Maintenance tab: a repository made smaller by taking old history and large files out of it.
//!
//! - **What takes the room**: every file kept in the history of every branch and tag, by its path: how many versions,
//!   their size together and the largest, and whether the files checked out still have it (`git_big_files`).
//! - **Removing files from history**: the files chosen taken out of every commit of every local branch, and the tags
//!   on them, as if never added (`git_remove_from_history`).
//! - **Starting history again**: the branch checked out made one commit holding its files now
//!   (`git_squash_history`).
//! - **Compacting**: what nothing refers to any more let go of (`git_compact`: git's own `reflog expire` and `gc`,
//!   which libgit2 can't do), so the folder shrinks.
//! - **Force push**: the rewritten branches (and tags) sent over the remote's (`git_force_push`), which everyone else
//!   working on it must then fetch afresh.
//!
//! Rewriting is refused with changes not committed, and writes what each branch was beforehand to
//! `.git/taskproxy-rewrite.log`, so a branch can be put back (`git branch -f name <commit>`) until it's compacted.

use crate::app::AppCtx;
use git2::{ObjectType, Oid, Repository, Sort};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The most commits looked through for what takes the room.
const MOST_COMMITS: usize = 100_000;
/// The most paths listed.
const MOST_PATHS: usize = 300;

/// Every file in the history of every branch and tag of `repo`, by path: its versions, their size together, the
/// largest, and whether the files checked out (HEAD) have it; largest first, at most `MOST_PATHS`.
pub fn big_files(repo: &Repository) -> Result<Vec<Value>, String> {
    let mut walk = repo.revwalk().map_err(|e| e.to_string())?;
    walk.push_glob("refs/heads/*").map_err(|e| e.to_string())?;
    let _ = walk.push_glob("refs/tags/*");
    let odb = repo.odb().map_err(|e| e.to_string())?;
    // (Each tree and blob once: history repeats most of them)
    let mut seen_trees: HashSet<Oid> = HashSet::new();
    let mut seen_blobs: HashSet<Oid> = HashSet::new();
    let mut by_path: HashMap<String, (u64, u64, usize)> = HashMap::new();
    fn walk_tree(repo: &Repository, odb: &git2::Odb, tree: &git2::Tree, prefix: &str, seen_trees: &mut HashSet<Oid>, seen_blobs: &mut HashSet<Oid>, by_path: &mut HashMap<String, (u64, u64, usize)>) {
        for entry in tree.iter() {
            let name = entry.name().unwrap_or_default();
            let path = if prefix.is_empty() { name.to_string() } else { format!("{prefix}/{name}") };
            match entry.kind() {
                Some(ObjectType::Tree) => {
                    if seen_trees.insert(entry.id())
                        && let Ok(sub) = repo.find_tree(entry.id())
                    {
                        walk_tree(repo, odb, &sub, &path, seen_trees, seen_blobs, by_path);
                    }
                }
                Some(ObjectType::Blob) if seen_blobs.insert(entry.id()) => {
                    let size = odb.read_header(entry.id()).map(|(s, _)| s as u64).unwrap_or(0);
                    let e = by_path.entry(path).or_insert((0, 0, 0));
                    e.0 += size;
                    e.1 = e.1.max(size);
                    e.2 += 1;
                }
                _ => {}
            }
        }
    }
    for oid in walk.take(MOST_COMMITS).flatten() {
        let Ok(commit) = repo.find_commit(oid) else { continue };
        let Ok(tree) = commit.tree() else { continue };
        if seen_trees.insert(tree.id()) {
            walk_tree(repo, &odb, &tree, "", &mut seen_trees, &mut seen_blobs, &mut by_path);
        }
    }
    let head = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
    let mut list: Vec<(String, (u64, u64, usize))> = by_path.into_iter().collect();
    list.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.cmp(&b.0)));
    Ok(list
        .into_iter()
        .take(MOST_PATHS)
        .map(|(path, (total, largest, versions))| {
            let current = head.as_ref().is_some_and(|t| t.get_path(Path::new(&path)).is_ok());
            json!({ "path": path, "total": total, "largest": largest, "versions": versions, "current": current })
        })
        .collect())
}

/// Refuses while the repository has changes not committed: rewriting would leave them muddled.
pub(crate) fn require_clean(repo: &Repository) -> Result<(), String> {
    let mut options = git2::StatusOptions::new();
    options.include_untracked(false).include_ignored(false);
    let statuses = repo.statuses(Some(&mut options)).map_err(|e| e.to_string())?;
    if statuses.iter().any(|s| s.status() != git2::Status::CURRENT) {
        return Err(String::from("Commit or stash the changes first: rewriting history needs a clean working tree."));
    }
    Ok(())
}

/// Notes what each local branch and tag points at in `.git/taskproxy-rewrite.log`, before a rewrite, which is refused
/// when the note can't be written (2026-12-09: a failed write was dropped, and history was rewritten with no record to
/// put a branch back from). Added to the end, so an earlier note is never lost to a read that failed.
pub(crate) fn note_before(repo: &Repository, what: &str) -> Result<(), String> {
    let mut lines = vec![format!("{} {what}", chrono::Utc::now().to_rfc3339())];
    if let Ok(refs) = repo.references() {
        for r in refs.flatten() {
            if let (Ok(name), Some(target)) = (r.name(), r.target())
                && (name.starts_with("refs/heads/") || name.starts_with("refs/tags/"))
            {
                lines.push(format!("  {name} {target}"));
            }
        }
    }
    let file = repo.path().join("taskproxy-rewrite.log");
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
        .and_then(|mut log| std::io::Write::write_all(&mut log, format!("{}\n", lines.join("\n")).as_bytes()))
        .map_err(|err| format!("History wasn't changed: what it was couldn't be noted in {} ({err}).", file.display()))
}

/// `tree` without `paths` (files or folders), as a new tree, or None when it had none of them.
fn without(repo: &Repository, tree: &git2::Tree, paths: &[String]) -> Result<Option<Oid>, String> {
    let present: Vec<&String> = paths.iter().filter(|p| tree.get_path(Path::new(p.as_str())).is_ok()).collect();
    if present.is_empty() {
        return Ok(None);
    }
    let mut update = git2::build::TreeUpdateBuilder::new();
    for p in present {
        update.remove(p.as_str()).map_err(|e| e.to_string())?;
    }
    update.create_updated(repo, tree).map(Some).map_err(|e| e.to_string())
}

/// Takes `paths` out of every commit of every local branch (and the tags on them), keeping each commit's message,
/// author and time. How many commits changed. The branch checked out is reset to its new tip, its files left as they
/// are (the files removed stay on disk, no longer tracked).
pub fn remove_from_history(repo: &Repository, paths: &[String]) -> Result<usize, String> {
    let paths: Vec<String> = paths.iter().map(|p| p.trim().trim_matches('/').to_string()).filter(|p| crate::common::safe_relative_path(p).is_ok() && !p.is_empty()).collect();
    if paths.is_empty() {
        return Err(String::from("Choose the files to take out of the history."));
    }
    require_clean(repo)?;
    note_before(repo, &format!("remove from history: {}", paths.join(", ")))?;
    let mut walk = repo.revwalk().map_err(|e| e.to_string())?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::REVERSE).map_err(|e| e.to_string())?;
    walk.push_glob("refs/heads/*").map_err(|e| e.to_string())?;
    let _ = walk.push_glob("refs/tags/*");
    let mut moved: HashMap<Oid, Oid> = HashMap::new();
    let mut changed = 0;
    for oid in walk.flatten() {
        let commit = repo.find_commit(oid).map_err(|e| e.to_string())?;
        let tree = commit.tree().map_err(|e| e.to_string())?;
        let new_tree = without(repo, &tree, &paths)?;
        let parents: Vec<Oid> = commit.parent_ids().map(|p| *moved.get(&p).unwrap_or(&p)).collect();
        let same_parents = parents.iter().zip(commit.parent_ids()).all(|(a, b)| *a == b);
        if new_tree.is_none() && same_parents {
            continue;
        }
        let tree = match new_tree {
            Some(t) => repo.find_tree(t).map_err(|e| e.to_string())?,
            None => tree,
        };
        let new = recommit(repo, &commit, tree.id(), &parents)?;
        moved.insert(oid, new);
        changed += 1;
    }
    move_refs(repo, &moved)?;
    // The files taken out stay on disk, no longer tracked: the index (clean before, so as HEAD was) follows HEAD's new
    // tree, else they'd show as staged to be added again.
    if let Ok(head) = repo.head().and_then(|h| h.peel_to_tree()) {
        let mut index = repo.index().map_err(|e| e.to_string())?;
        index.read_tree(&head).map_err(|e| e.to_string())?;
        index.write().map_err(|e| e.to_string())?;
    }
    Ok(changed)
}

/// `commit` made again with `tree` and `parents`, everything else as it was, byte for byte: its author and committer,
/// its message whatever its encoding, and its other headers (the `encoding` one among them). Only its signature is
/// left out, which the change makes untrue. Written as an object, not through `Repository::commit`, which takes its
/// message as UTF-8: a message in another encoding was rewritten as an empty one.
pub(crate) fn recommit(repo: &Repository, commit: &git2::Commit, tree: Oid, parents: &[Oid]) -> Result<Oid, String> {
    let mut raw: Vec<u8> = Vec::new();
    // (A header's value runs on over the lines after it that start with a space)
    let mut left_out = false;
    for line in commit.raw_header_bytes().split(|byte| *byte == b'\n') {
        if line.first() == Some(&b' ') {
            if !left_out {
                raw.extend_from_slice(line);
                raw.push(b'\n');
            }
            continue;
        }
        left_out = false;
        if line.starts_with(b"tree ") {
            raw.extend_from_slice(format!("tree {tree}\n").as_bytes());
            for parent in parents {
                raw.extend_from_slice(format!("parent {parent}\n").as_bytes());
            }
        } else if line.starts_with(b"gpgsig") {
            left_out = true;
        } else if !line.is_empty() && !line.starts_with(b"parent ") {
            raw.extend_from_slice(line);
            raw.push(b'\n');
        }
    }
    raw.push(b'\n');
    raw.extend_from_slice(commit.message_raw_bytes());
    repo.odb().and_then(|odb| odb.write(ObjectType::Commit, &raw)).map_err(|e| e.to_string())
}

/// Points every local branch and tag at the commit its commit became (annotated tags made again, as they were).
pub(crate) fn move_refs(repo: &Repository, moved: &HashMap<Oid, Oid>) -> Result<(), String> {
    let refs: Vec<(String, Oid)> = repo.references().map_err(|e| e.to_string())?.flatten().filter_map(|r| Some((r.name().ok()?.to_string(), r.target()?))).collect();
    for (name, target) in refs {
        if name.starts_with("refs/heads/") {
            if let Some(new) = moved.get(&target) {
                repo.reference(&name, *new, true, "Task Proxy: history rewritten").map_err(|e| e.to_string())?;
            }
        } else if name.starts_with("refs/tags/") {
            if let Some(new) = moved.get(&target) {
                repo.reference(&name, *new, true, "Task Proxy: history rewritten").map_err(|e| e.to_string())?;
            } else if let Ok(tag) = repo.find_tag(target)
                && let Some(new) = moved.get(&tag.target_id())
            {
                let retagged = retag(repo, &tag, *new)?;
                repo.reference(&name, retagged, true, "Task Proxy: history rewritten").map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

/// Annotated tag `tag` made again pointing at commit `target`, everything else as it was, byte for byte: its name,
/// tagger and message whatever its encoding. Only a signature at its message's end is left out, which the change makes
/// untrue. Written as an object, not through `Repository::tag`, which takes its message as UTF-8: a message in another
/// encoding was made again as an empty one.
fn retag(repo: &Repository, tag: &git2::Tag, target: Oid) -> Result<Oid, String> {
    let mut raw: Vec<u8> = format!("object {target}\ntype commit\ntag ").into_bytes();
    raw.extend_from_slice(tag.name_bytes());
    raw.push(b'\n');
    if let Some(tagger) = tag.tagger() {
        let when = tagger.when();
        let offset = when.offset_minutes().unsigned_abs();
        raw.extend_from_slice(b"tagger ");
        raw.extend_from_slice(tagger.name_bytes());
        raw.extend_from_slice(b" <");
        raw.extend_from_slice(tagger.email_bytes());
        raw.extend_from_slice(format!("> {} {}{:02}{:02}\n", when.seconds(), when.sign(), offset / 60, offset % 60).as_bytes());
    }
    raw.push(b'\n');
    let mut message = tag.message_bytes().unwrap_or_default();
    for mark in [&b"-----BEGIN PGP SIGNATURE-----"[..], b"-----BEGIN SSH SIGNATURE-----", b"-----BEGIN SIGNED MESSAGE-----"] {
        if let Some(at) = message.windows(mark.len()).position(|w| w == mark).filter(|at| *at == 0 || message[at - 1] == b'\n') {
            message = &message[..at];
        }
    }
    raw.extend_from_slice(message);
    repo.odb().and_then(|odb| odb.write(ObjectType::Tag, &raw)).map_err(|e| e.to_string())
}

/// Makes the branch checked out one commit holding its files now, `message` its message (the latest commit's author).
/// The other branches are left as they are.
pub fn squash_history(repo: &Repository, message: &str) -> Result<String, String> {
    require_clean(repo)?;
    let head = repo.head().map_err(|e| e.to_string())?;
    let name = head.name().map_err(|_| "The branch checked out has no name.")?.to_string();
    if !name.starts_with("refs/heads/") {
        return Err(String::from("Check out a branch first: HEAD is detached."));
    }
    let commit = head.peel_to_commit().map_err(|e| e.to_string())?;
    note_before(repo, &format!("start history again: {name}"))?;
    let tree = commit.tree().map_err(|e| e.to_string())?;
    let message = if message.trim().is_empty() { "History started again" } else { message.trim() };
    let new = repo.commit(None, &commit.author(), &commit.committer(), message, &tree, &[]).map_err(|e| e.to_string())?;
    repo.reference(&name, new, true, "Task Proxy: history started again").map_err(|e| e.to_string())?;
    Ok(name.trim_start_matches("refs/heads/").to_string())
}

/// The size of the files under `dir`.
fn folder_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            match e.metadata() {
                Ok(m) if m.is_dir() => stack.push(e.path()),
                Ok(m) => total += m.len(),
                Err(_) => {}
            }
        }
    }
    total
}

/// The repositories a maintenance action is running in now, by their real paths: two at once in one repository (a
/// rewrite while compacting, or a push of half-rewritten branches) could lose its history.
static WORKING: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// A repository held for one maintenance action, let go when dropped.
struct Working(PathBuf);

impl Working {
    fn take(path: &Path) -> Result<Working, String> {
        let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mut working = WORKING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if working.contains(&real) {
            return Err(String::from("A maintenance action is already running in this repository."));
        }
        working.push(real.clone());
        Ok(Working(real))
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        let mut working = WORKING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        working.retain(|held| held != &self.0);
    }
}

/// Holds the repository at `path` for one maintenance action (a rewrite from elsewhere, such as the Secrets tab's),
/// refused while another runs in it; let go when dropped.
pub(crate) fn hold(path: &Path) -> Result<impl Send + 'static, String> {
    Working::take(path)
}

fn repo_path(app: &AppCtx, repo: &str) -> Result<std::path::PathBuf, String> {
    crate::services::git_controller::repo_path_of(app, repo)
}

pub(crate) async fn git_big_files(app: AppCtx, repo: String) -> Result<Vec<Value>, String> {
    let path = repo_path(&app, &repo)?;
    tokio::task::spawn_blocking(move || big_files(&crate::common::open_repo(&path).map_err(|e| e.to_string())?)).await.map_err(|e| e.to_string())?
}

pub(crate) async fn git_remove_from_history(app: AppCtx, repo: String, paths: Vec<String>) -> Result<String, String> {
    let path = repo_path(&app, &repo)?;
    let held = Working::take(&path)?;
    let changed = tokio::task::spawn_blocking(move || {
        let _held = held;
        remove_from_history(&crate::common::open_repo(&path).map_err(|e| e.to_string())?, &paths)
    })
    .await.map_err(|e| e.to_string())??;
    Ok(format!("Rewrote {changed} commit{}. Compact the repository to free the room, and force push to send it.", if changed == 1 { "" } else { "s" }))
}

pub(crate) async fn git_squash_history(app: AppCtx, repo: String, message: String) -> Result<String, String> {
    let path = repo_path(&app, &repo)?;
    let held = Working::take(&path)?;
    let branch = tokio::task::spawn_blocking(move || {
        let _held = held;
        squash_history(&crate::common::open_repo(&path).map_err(|e| e.to_string())?, &message)
    })
    .await.map_err(|e| e.to_string())??;
    Ok(format!("{branch} is one commit now. Compact the repository to free the room, and force push to send it."))
}

/// Lets go of what nothing refers to (git's `reflog expire` and `gc --prune=now`), saying the `.git` folder's size
/// before and after.
///
/// Only in a trusted project: git runs the programs a repository's own settings name (`gc.recentObjectsHook`,
/// `core.fsmonitor`), and a project copied with its `.git` brings those settings (2026-12-22).
pub(crate) async fn git_compact(app: AppCtx, repo: String) -> Result<String, String> {
    if !crate::shell_view::open_project_trusted(&app) {
        return Err(String::from("Trust this project before compacting it: git runs the programs its repository's settings name."));
    }
    let path = repo_path(&app, &repo)?;
    let held = Working::take(&path)?;
    let os = crate::os::of(&app);
    let vars = super::project_env::for_open_project(&app);
    let (before, after) = tokio::task::spawn_blocking(move || -> Result<(u64, u64), String> {
        let _held = held;
        let git_dir = crate::common::open_repo(&path).map_err(|e| e.to_string())?.path().to_path_buf();
        let before = folder_size(&git_dir);
        let dir = path;
        for args in [vec!["reflog", "expire", "--expire=now", "--all"], vec!["gc", "--prune=now", "--quiet"]] {
            let spec = crate::os::Spec::new("git").args(args.iter().map(|a| a.to_string())).cwd(&dir).start_env(crate::os::StartEnv::User).project_vars(&vars);
            let out = os.run(&spec, Some(std::time::Duration::from_secs(30 * 60))).map_err(|err| format!("git couldn't be started ({err}): compacting needs git installed."))?;
            if !out.success() {
                return Err(format!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
            }
        }
        Ok((before, folder_size(&git_dir)))
    })
    .await
    .map_err(|e| e.to_string())??;
    let mb = |b: u64| format!("{:.1} MB", b as f64 / 1_048_576.0);
    Ok(format!("Compacted: {} before, {} now.", mb(before), mb(after)))
}

/// Pushes every local branch and tag over the remote's (`origin`), as rewritten history needs.
pub(crate) async fn git_force_push(app: AppCtx, repo: String) -> Result<String, String> {
    let path = repo_path(&app, &repo)?;
    let token = crate::services::git_controller::credentials_for(app.clone(), None);
    let held = Working::take(&path)?;
    tokio::task::spawn_blocking(move || -> Result<String, String> {
        let _held = held;
        let repository = crate::common::open_repo(&path).map_err(|e| e.to_string())?;
        let mut remote = repository.find_remote("origin").map_err(|_| String::from("This repository has no remote named origin."))?;
        let mut specs = Vec::new();
        for r in repository.references().map_err(|e| e.to_string())?.flatten() {
            if let Ok(name) = r.name()
                && (name.starts_with("refs/heads/") || name.starts_with("refs/tags/"))
            {
                specs.push(format!("+{name}:{name}"));
            }
        }
        for spec in &specs {
            crate::services::git_controller::push_refspec(&mut remote, spec, &token)?;
        }
        Ok(format!("Force pushed {} branch{} and tag{}.", specs.len(), if specs.len() == 1 { "" } else { "es" }, if specs.len() == 1 { "" } else { "s" }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use git2::Signature;

    #[test]
    fn a_second_maintenance_action_in_one_repository_is_refused_until_the_first_ends() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let held = Working::take(dir.path()).unwrap();
        let refused = Working::take(&dir.path().join(".")).err().unwrap();
        assert_eq!(refused, "A maintenance action is already running in this repository.");
        let elsewhere = Working::take(other.path()).unwrap();
        drop(held);
        Working::take(dir.path()).unwrap();
        drop(elsewhere);
    }

    fn sig() -> Signature<'static> {
        Signature::new("Pat", "pat@example.com", &git2::Time::new(1_000, 0)).unwrap()
    }

    fn commit(repo: &Repository, files: &[(&str, &[u8])], gone: &[&str], message: &str) -> Oid {
        let workdir = repo.workdir().unwrap().to_path_buf();
        let mut index = repo.index().unwrap();
        for (path, bytes) in files {
            let full = workdir.join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(&full, bytes).unwrap();
            index.add_path(Path::new(path)).unwrap();
        }
        for path in gone {
            let _ = std::fs::remove_file(workdir.join(path));
            index.remove_path(Path::new(path)).unwrap();
        }
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let parents: Vec<git2::Commit> = repo.head().ok().and_then(|h| h.peel_to_commit().ok()).into_iter().collect();
        let parents: Vec<&git2::Commit> = parents.iter().collect();
        repo.commit(Some("HEAD"), &sig(), &sig(), message, &tree, &parents).unwrap()
    }

    fn repo() -> (tempfile::TempDir, Repository) {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path()).unwrap();
        commit(&repo, &[("README.md", b"hi"), ("assets/video.bin", &[7u8; 50_000])], &[], "Add a video");
        commit(&repo, &[("assets/video.bin", &[8u8; 60_000])], &[], "A new video");
        commit(&repo, &[("src/main.rs", b"fn main() {}")], &["assets/video.bin"], "Drop the video");
        (dir, repo)
    }

    #[test]
    fn what_takes_the_room_is_every_version_of_each_file_in_history() {
        let (_dir, repo) = repo();
        let list = big_files(&repo).unwrap();
        assert_eq!(list[0]["path"], "assets/video.bin");
        assert_eq!(list[0]["versions"], 2);
        assert_eq!(list[0]["total"], 110_000);
        assert_eq!(list[0]["largest"], 60_000);
        assert_eq!(list[0]["current"], false, "deleted since, still in history");
        assert!(list.iter().any(|f| f["path"] == "src/main.rs" && f["current"] == true));
    }

    #[test]
    fn a_file_removed_from_history_is_in_no_commit_and_the_rest_is_kept() {
        let (dir, repo) = repo();
        let tag_target = repo.head().unwrap().peel_to_commit().unwrap();
        repo.tag("v2.0.0", tag_target.as_object(), &sig(), "Release", false).unwrap();
        let changed = remove_from_history(&repo, &[String::from("assets/video.bin")]).unwrap();
        assert_eq!(changed, 3);
        assert!(big_files(&repo).unwrap().iter().all(|f| f["path"] != "assets/video.bin"), "in no commit");
        let messages: Vec<String> = {
            let mut walk = repo.revwalk().unwrap();
            walk.push_head().unwrap();
            walk.flatten().map(|o| repo.find_commit(o).unwrap().message().unwrap().to_string()).collect()
        };
        assert_eq!(messages, ["Drop the video", "A new video", "Add a video"], "messages kept");
        // The tag moved with its commit, annotated still
        let tag = repo.find_reference("refs/tags/v2.0.0").unwrap().peel_to_tag().unwrap();
        assert_eq!(tag.target_id(), repo.head().unwrap().target().unwrap());
        assert!(std::fs::read_to_string(dir.path().join(".git/taskproxy-rewrite.log")).unwrap().contains("refs/heads/"), "what it was is noted");
    }

    /// A commit rewritten keeps its message byte for byte, whatever its encoding, and its encoding header; only its
    /// signature goes (a message that isn't UTF-8 was rewritten as an empty one).
    #[test]
    fn a_rewritten_commit_keeps_a_message_that_isnt_utf8_and_its_encoding() {
        let (_dir, repo) = repo();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        let mut raw = format!("tree {}\nparent {}\nauthor Pat <pat@example.com> 2000 +0000\ncommitter Pat <pat@example.com> 2000 +0000\nencoding ISO-8859-1\ngpgsig -----BEGIN-----\n line two\n -----END-----\n\n", head.tree_id(), head.id()).into_bytes();
        raw.extend_from_slice(b"Caf\xE9 opened\n");
        let latin = repo.odb().unwrap().write(ObjectType::Commit, &raw).unwrap();
        let branch = repo.head().unwrap().name().unwrap().to_string();
        repo.reference(&branch, latin, true, "test").unwrap();
        assert_eq!(remove_from_history(&repo, &[String::from("assets/video.bin")]).unwrap(), 4);
        let now = repo.head().unwrap().peel_to_commit().unwrap();
        assert_ne!(now.id(), latin);
        assert_eq!(now.message_raw_bytes(), b"Caf\xE9 opened\n");
        assert_eq!(now.message_encoding().ok().flatten(), Some("ISO-8859-1"));
        assert_eq!(now.author().name_bytes(), b"Pat");
        assert_eq!(now.time().seconds(), 2000);
        assert!(!String::from_utf8_lossy(now.raw_header_bytes()).contains("gpgsig"), "the signature it no longer matches is left out");
        assert_eq!(now.parent_count(), 1);
        assert_eq!(now.parent(0).unwrap().message().ok(), Some("Drop the video"));
    }

    /// An annotated tag moved with its commit keeps its message byte for byte, whatever its encoding, and its tagger;
    /// only the signature at its end goes (a message that isn't UTF-8 was made again as an empty one).
    #[test]
    fn a_moved_tag_keeps_a_message_that_isnt_utf8_and_its_tagger() {
        let (_dir, repo) = repo();
        let head = repo.head().unwrap().target().unwrap();
        let mut raw = format!("object {head}\ntype commit\ntag v2.0.0\ntagger Ren\u{e9} <ren@example.com> 3000 -0130\n\n").into_bytes();
        raw.extend_from_slice(b"Caf\xE9 release\n-----BEGIN PGP SIGNATURE-----\nabc\n-----END PGP SIGNATURE-----\n");
        let tag = repo.odb().unwrap().write(ObjectType::Tag, &raw).unwrap();
        repo.reference("refs/tags/v2.0.0", tag, true, "test").unwrap();
        remove_from_history(&repo, &[String::from("assets/video.bin")]).unwrap();
        let moved = repo.find_reference("refs/tags/v2.0.0").unwrap().peel_to_tag().unwrap();
        assert_eq!(moved.target_id(), repo.head().unwrap().target().unwrap(), "moved with its commit");
        assert_eq!(moved.message_bytes(), Some(&b"Caf\xE9 release\n"[..]));
        assert_eq!(moved.name_bytes(), b"v2.0.0");
        let tagger = moved.tagger().unwrap();
        assert_eq!((tagger.name().ok(), tagger.email().ok(), tagger.when().seconds(), tagger.when().offset_minutes()), (Some("Ren\u{e9}"), Some("ren@example.com"), 3000, -90));
    }

    /// History isn't rewritten when the note of what it was can't be written.
    #[test]
    fn a_rewrite_is_refused_when_what_it_was_cant_be_noted() {
        let (dir, repo) = repo();
        std::fs::create_dir(dir.path().join(".git/taskproxy-rewrite.log")).unwrap();
        let head = repo.head().unwrap().target();
        let err = remove_from_history(&repo, &[String::from("assets/video.bin")]).unwrap_err();
        assert!(err.starts_with("History wasn't changed"), "{err}");
        let err = squash_history(&repo, "Again").unwrap_err();
        assert!(err.starts_with("History wasn't changed"), "{err}");
        assert_eq!(repo.head().unwrap().target(), head, "nothing rewritten");
    }

    #[test]
    fn a_file_checked_out_and_removed_from_history_stays_on_disk_untracked() {
        let (dir, repo) = repo();
        remove_from_history(&repo, &[String::from("README.md")]).unwrap();
        assert!(dir.path().join("README.md").exists(), "left on disk");
        let mut options = git2::StatusOptions::new();
        options.include_untracked(true);
        let statuses = repo.statuses(Some(&mut options)).unwrap();
        let readme = statuses.iter().find(|s| s.path().ok() == Some("README.md")).map(|s| s.status());
        assert_eq!(readme, Some(git2::Status::WT_NEW), "untracked, not staged to be added again");
        assert_eq!(statuses.iter().count(), 1, "nothing else changed");
    }

    #[test]
    fn rewriting_is_refused_with_changes_not_committed_and_a_path_outside_isnt_taken() {
        let (dir, repo) = repo();
        std::fs::write(dir.path().join("README.md"), "changed").unwrap();
        assert!(remove_from_history(&repo, &[String::from("README.md")]).unwrap_err().contains("clean"));
        assert!(squash_history(&repo, "").is_err());
        std::fs::write(dir.path().join("README.md"), "hi").unwrap();
        assert!(remove_from_history(&repo, &[String::from("../etc/passwd")]).is_err());
    }

    #[test]
    fn history_started_again_is_one_commit_of_the_files_now() {
        let (_dir, repo) = repo();
        let before = repo.head().unwrap().peel_to_tree().unwrap().id();
        assert_eq!(squash_history(&repo, "Fresh start").unwrap(), repo.head().unwrap().shorthand().unwrap());
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        assert_eq!(head.parent_count(), 0);
        assert_eq!(head.message().ok(), Some("Fresh start"));
        assert_eq!(head.tree().unwrap().id(), before, "the same files");
    }

    #[tokio::test]
    async fn compacting_runs_gits_own_reflog_expire_and_gc_in_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let repo = Repository::init(&root).unwrap();
        commit(&repo, &[("a.txt", b"a")], &[], "Start");
        {
            let mut open = app.state::<crate::datatypes::CurrentProject>().lock().unwrap();
            open.id = String::from("p1");
            open.path = root.to_string_lossy().into_owned();
        }
        let played = crate::os::play(&app);
        played.program("git", |_| 0);
        // (Not until the project is trusted: git runs what the repository's settings name)
        assert!(git_compact(app.clone(), String::new()).await.unwrap_err().starts_with("Trust this project"));
        assert!(played.calls_of("git").is_empty());
        let trusted = json!([root.to_string_lossy()]);
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.insert(crate::services::page_scripts::TRUSTED_PROJECTS.into(), trusted);
        let said = git_compact(app.clone(), String::new()).await.unwrap();
        assert!(said.starts_with("Compacted:"), "{said}");
        let calls = played.calls_of("git");
        assert_eq!(calls.iter().map(|c| c.args.join(" ")).collect::<Vec<_>>(), ["reflog expire --expire=now --all", "gc --prune=now --quiet"]);
        assert_eq!(calls[0].cwd.as_deref(), Some(root.as_path()));
    }
}
