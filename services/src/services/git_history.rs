//! The Git Controller's History tab: the commits a pull would bring in, as last fetched, and the branch's own history
//! (`git_history`), what a commit changed (`git_commit_changes`), and a file it changed as the Commit tab shows a
//! pending one (`git_commit_file`). Nothing here changes the repository.
//!
//! A commit is compared with its first parent, so a merge shows what it brought into the branch; with `base` it's
//! compared with that commit instead, as every incoming commit together is with where the branches parted.

use super::projects::TEXT_MAX_BYTES;
use crate::app::AppCtx;
use base64::Engine;
use git2::{Delta, ObjectType, Oid, Repository, Sort, Tree};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::Path;

/// The most incoming commits listed (all of them are counted).
const MOST_INCOMING: usize = 1_000;
/// The most commits of the branch's history given at once.
const MOST_AT_ONCE: usize = 10_000;
/// The largest picture given to show.
const MOST_PICTURE_BYTES: usize = 50 * 1024 * 1024;

async fn in_repo<T: Send + 'static>(app: &AppCtx, repo: &str, work: impl FnOnce(&Repository) -> Result<T, String> + Send + 'static) -> Result<T, String> {
    let path = super::git_controller::repo_path_of(app, repo)?;
    tokio::task::spawn_blocking(move || work(&crate::common::open_repo(&path).map_err(|e| e.to_string())?)).await.map_err(|e| e.to_string())?
}

/// The commits of `repo` whose message, author or id has `find` in it: those incoming, and `take` of the history.
pub(crate) async fn git_history(app: AppCtx, repo: String, find: String, take: usize) -> Result<Value, String> {
    in_repo(&app, &repo, move |repository| history(repository, &find, take)).await
}

pub(crate) async fn git_commit_changes(app: AppCtx, repo: String, commit: String, base: Option<String>) -> Result<Value, String> {
    in_repo(&app, &repo, move |repository| commit_changes(repository, &commit, base.as_deref())).await
}

/// `file` as `commit` left it, and its diff; `from` is what it was called before, when it was renamed.
pub(crate) async fn git_commit_file(app: AppCtx, repo: String, commit: String, base: Option<String>, file: String, from: Option<String>) -> Result<Value, String> {
    in_repo(&app, &repo, move |repository| commit_file(repository, &commit, base.as_deref(), &file, from.as_deref())).await
}

/// The commit checked out, and the one its branch's tracking branch was at when last fetched.
fn ends(repository: &Repository) -> (Option<Oid>, Option<Oid>) {
    let Ok(head) = repository.head() else { return (None, None) };
    let upstream = head
        .is_branch()
        .then(|| git2::Branch::wrap(repository.find_reference(head.name().unwrap_or_default()).ok()?).upstream().ok()?.get().peel_to_commit().ok())
        .flatten();
    (head.peel_to_commit().ok().map(|c| c.id()), upstream.map(|c| c.id()))
}

/// The commits reached from `from` and not from `without`, newest first.
fn walk(repository: &Repository, from: Oid, without: Option<Oid>) -> Result<impl Iterator<Item = Oid> + '_, String> {
    let mut walk = repository.revwalk().map_err(|e| e.to_string())?;
    walk.set_sorting(Sort::TIME).map_err(|e| e.to_string())?;
    walk.push(from).map_err(|e| e.to_string())?;
    if let Some(without) = without {
        walk.hide(without).map_err(|e| e.to_string())?;
    }
    Ok(walk.flatten())
}

fn history(repository: &Repository, find: &str, take: usize) -> Result<Value, String> {
    let find = find.trim().to_lowercase();
    let (head, upstream) = ends(repository);
    // (Lossy: an old commit's message may not be UTF-8)
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
    let matching = |id: Oid| {
        let commit = repository.find_commit(id).ok()?;
        let (message, author) = (text(commit.message_bytes()), text(commit.author().name_bytes()));
        let sha = id.to_string();
        if !(find.is_empty() || message.to_lowercase().contains(&find) || author.to_lowercase().contains(&find) || sha.starts_with(&find)) {
            return None;
        }
        Some(json!({
            "id": sha,
            "message": message,
            "author": author,
            "time": commit.time().seconds(),
            "merge": commit.parent_count() > 1,
        }))
    };
    let (mut incoming, mut count, mut all) = (Vec::new(), 0, Value::Null);
    if let Some(upstream) = upstream {
        for commit in walk(repository, upstream, head)?.filter_map(&matching) {
            count += 1;
            if incoming.len() < MOST_INCOMING {
                incoming.push(commit);
            }
        }
        let base = head.and_then(|head| repository.merge_base(head, upstream).ok());
        if let (Some(base), true) = (base, count > 1 && find.is_empty()) {
            all = json!({ "base": base.to_string(), "tip": upstream.to_string() });
        }
    }
    let (mut commits, mut more) = (Vec::new(), false);
    if let Some(head) = head {
        let not_pushed: HashSet<Oid> = match upstream {
            Some(upstream) => walk(repository, head, Some(upstream))?.collect(),
            None => HashSet::new(),
        };
        let take = take.clamp(1, MOST_AT_ONCE);
        for id in walk(repository, head, None)? {
            let Some(mut commit) = matching(id) else { continue };
            if commits.len() == take {
                more = take < MOST_AT_ONCE;
                break;
            }
            commit["notPushed"] = json!(not_pushed.contains(&id));
            commits.push(commit);
        }
    }
    Ok(json!({ "tracking": upstream.is_some(), "incoming": incoming, "incomingCount": count, "all": all, "commits": commits, "more": more }))
}

/// What `commit` is compared with (nothing for a first commit), and what it left.
fn trees<'r>(repository: &'r Repository, commit: &str, base: Option<&str>) -> Result<(Option<Tree<'r>>, Tree<'r>), String> {
    let find = |id: &str| {
        Oid::from_str(id).and_then(|id| repository.find_commit(id)).map_err(|_| format!("Commit {id} isn't in this repository."))
    };
    let commit = find(commit)?;
    let old = match base {
        Some(base) => Some(find(base)?),
        // (A shallow clone's last commit names a parent it doesn't have: refused, not shown as adding every file)
        None if commit.parent_count() > 0 => Some(commit.parent(0).map_err(|_| String::from("The commit before this one isn't on this computer (a shallow clone), so its changes can't be shown."))?),
        None => None,
    };
    let old = old.map(|c| c.tree()).transpose().map_err(|e| e.to_string())?;
    Ok((old, commit.tree().map_err(|e| e.to_string())?))
}

fn commit_changes(repository: &Repository, commit: &str, base: Option<&str>) -> Result<Value, String> {
    let (old, new) = trees(repository, commit, base)?;
    let mut diff = repository.diff_tree_to_tree(old.as_ref(), Some(&new), None).map_err(|e| e.to_string())?;
    let mut find = git2::DiffFindOptions::new();
    find.renames(true);
    diff.find_similar(Some(&mut find)).map_err(|e| e.to_string())?;
    let odb = repository.odb().map_err(|e| e.to_string())?;
    let size = |id: Oid| odb.read_header(id).ok().filter(|(_, kind)| *kind == ObjectType::Blob).map(|(size, _)| size);
    let name = |file: git2::DiffFile| file.path().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    let files: Vec<Value> = diff
        .deltas()
        .map(|delta| {
            let (was, is) = (delta.old_file(), delta.new_file());
            let kind = match delta.status() {
                Delta::Added => "add",
                Delta::Deleted => "delete",
                _ => "modify",
            };
            let path = if kind == "delete" { name(was) } else { name(is) };
            let from = (delta.status() == Delta::Renamed).then(|| name(delta.old_file()));
            json!({ "kind": kind, "path": path, "from": from, "size": size(delta.new_file().id()), "savedSize": size(delta.old_file().id()) })
        })
        .collect();
    let stats = diff.stats().map_err(|e| e.to_string())?;
    Ok(json!({ "files": files, "additions": stats.insertions(), "deletions": stats.deletions() }))
}

fn commit_file(repository: &Repository, commit: &str, base: Option<&str>, file: &str, from: Option<&str>) -> Result<Value, String> {
    let (old, new) = trees(repository, commit, base)?;
    // (None where the commit doesn't have the file)
    let read = |tree: Option<&Tree>, path: &str| -> Result<Option<Vec<u8>>, String> {
        let Some(entry) = tree.and_then(|tree| tree.get_path(Path::new(path)).ok()) else { return Ok(None) };
        if entry.kind() == Some(ObjectType::Commit) {
            return Err(String::from("A submodule: the commit changed which of its commits is used."));
        }
        let odb = repository.odb().map_err(|e| e.to_string())?;
        if odb.read_header(entry.id()).is_ok_and(|(size, _)| size as u64 > TEXT_MAX_BYTES.max(MOST_PICTURE_BYTES as u64)) {
            return Err(String::from("This file is too large to show here."));
        }
        repository.find_blob(entry.id()).map(|blob| Some(blob.content().to_vec())).map_err(|e| e.to_string())
    };
    let was_called = from.unwrap_or(file);
    let (old, new) = (read(old.as_ref(), was_called)?, read(Some(&new), file)?);
    if old.is_none() && new.is_none() {
        return Err(format!("{file} isn't in this commit."));
    }
    let empty = Vec::new();
    let mut patch = git2::Patch::from_buffers(old.as_ref().unwrap_or(&empty), Some(Path::new(was_called)), new.as_ref().unwrap_or(&empty), Some(Path::new(file)), None).map_err(|e| e.to_string())?;
    let shown = new.as_ref().or(old.as_ref()).unwrap_or(&empty);
    if patch.delta().flags().is_binary() || shown.contains(&0) {
        let picture = (shown.len() <= MOST_PICTURE_BYTES).then(|| base64::engine::general_purpose::STANDARD.encode(shown));
        return Ok(json!({ "binary": true, "bytes": picture }));
    }
    if shown.len() as u64 > TEXT_MAX_BYTES {
        return Err(String::from("This file is too large to show here."));
    }
    let diff = patch.to_buf().map_err(|e| e.to_string())?;
    Ok(json!({ "binary": false, "diff": String::from_utf8_lossy(&diff), "text": new.as_ref().map(|text| String::from_utf8_lossy(text).into_owned()) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn commit(repo: &Repository, message: &str, files: &[(&str, Option<&[u8]>)]) -> String {
        let root = repo.workdir().unwrap();
        let mut index = repo.index().unwrap();
        for (file, contents) in files {
            match contents {
                Some(contents) => {
                    fs::write(root.join(file), contents).unwrap();
                    index.add_path(Path::new(file)).unwrap();
                }
                None => {
                    fs::remove_file(root.join(file)).unwrap();
                    index.remove_path(Path::new(file)).unwrap();
                }
            }
        }
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let parent = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
        // (Each a second after the one before, so newest first is the order made)
        let time = parent.as_ref().map_or(1_700_000_000, |p| p.time().seconds() + 1);
        let by = git2::Signature::new("Robin", "robin@example.com", &git2::Time::new(time, 0)).unwrap();
        repo.commit(Some("HEAD"), &by, &by, message, &tree, &parent.iter().collect::<Vec<_>>()).unwrap().to_string()
    }

    fn messages(list: &Value) -> Vec<&str> {
        list.as_array().unwrap().iter().map(|c| c["message"].as_str().unwrap()).collect()
    }

    /// A clone at "first" of a repo that has gone on two commits, fetched.
    fn behind(dir: &Path) -> (Repository, Repository) {
        let upstream = Repository::init(dir.join("upstream")).unwrap();
        commit(&upstream, "first", &[("a.txt", Some(b"one\ntwo\n"))]);
        let local = Repository::clone(dir.join("upstream").to_str().unwrap(), dir.join("local")).unwrap();
        commit(&upstream, "second", &[("a.txt", Some(b"one\n2\n"))]);
        commit(&upstream, "third", &[("b.txt", Some(b"new\n"))]);
        local.find_remote("origin").unwrap().fetch(&["+refs/heads/*:refs/remotes/origin/*"], None, None).unwrap();
        (upstream, local)
    }

    /// What a pull would bring in is listed before it's pulled, apart from the branch's own history, and all of it
    /// together is what changed since the branches parted, not what's changed here.
    #[test]
    fn incoming_commits_are_listed_and_shown_before_a_pull() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = behind(dir.path());
        commit(&local, "mine", &[("mine.txt", Some(b"mine\n"))]);
        let listed = history(&local, "", 100).unwrap();
        assert_eq!(messages(&listed["incoming"]), ["third", "second"]);
        assert_eq!(listed["incomingCount"], 2);
        assert_eq!(messages(&listed["commits"]), ["mine", "first"]);
        assert_eq!((&listed["commits"][0]["notPushed"], &listed["commits"][1]["notPushed"]), (&json!(true), &json!(false)));
        let (base, tip) = (listed["all"]["base"].as_str(), listed["all"]["tip"].as_str().unwrap());
        let all = commit_changes(&local, tip, base).unwrap();
        let files: Vec<(&str, &str)> = all["files"].as_array().unwrap().iter().map(|f| (f["kind"].as_str().unwrap(), f["path"].as_str().unwrap())).collect();
        assert_eq!(files, [("modify", "a.txt"), ("add", "b.txt")]);
        assert_eq!((&all["additions"], &all["deletions"]), (&json!(2), &json!(1)));
        let file = commit_file(&local, tip, base, "a.txt", None).unwrap();
        assert_eq!(file["text"], "one\n2\n");
        assert!(file["diff"].as_str().unwrap().contains("-two\n+2\n"), "{file}");
    }

    #[test]
    fn history_is_found_by_message_author_and_id_a_page_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path()).unwrap();
        assert_eq!(history(&repo, "", 10).unwrap()["commits"], json!([]), "none yet");
        let first = commit(&repo, "Add the parser", &[("a.txt", Some(b"1"))]);
        commit(&repo, "Fix the lexer", &[("a.txt", Some(b"2"))]);
        let page = history(&repo, "", 1).unwrap();
        assert_eq!((messages(&page["commits"]), &page["more"], &page["tracking"]), (vec!["Fix the lexer"], &json!(true), &json!(false)));
        for find in ["PARSER", &first[..10]] {
            let found = history(&repo, find, 10).unwrap();
            assert_eq!((messages(&found["commits"]), &found["more"]), (vec!["Add the parser"], &json!(false)), "{find}");
        }
        assert_eq!(messages(&history(&repo, "robin", 10).unwrap()["commits"]).len(), 2);
    }

    #[test]
    fn a_commits_files_are_shown_as_it_left_them() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path()).unwrap();
        let long = b"one\ntwo\nthree\nfour\nfive\n";
        let first = commit(&repo, "first", &[("old.txt", Some(long)), ("gone.txt", Some(b"bye\n"))]);
        let second = commit(&repo, "second", &[("old.txt", None), ("new.txt", Some(b"one\ntwo\n3\nfour\nfive\n")), ("gone.txt", None), ("p.png", Some(b"\0png"))]);
        commit(&repo, "later", &[("new.txt", Some(b"changed since"))]);
        // The first commit adds everything
        let added = commit_changes(&repo, &first, None).unwrap();
        assert!(added["files"].as_array().unwrap().iter().all(|f| f["kind"] == "add"), "{added}");
        let changed = commit_changes(&repo, &second, None).unwrap();
        let of = |path: &str| changed["files"].as_array().unwrap().iter().find(|f| f["path"] == path).unwrap().clone();
        assert_eq!((of("gone.txt")["kind"].clone(), of("gone.txt")["size"].clone(), of("gone.txt")["savedSize"].clone()), (json!("delete"), Value::Null, json!(4)));
        assert_eq!((of("new.txt")["kind"].clone(), of("new.txt")["from"].clone()), (json!("modify"), json!("old.txt")));
        // A renamed file is compared with what it was called
        let file = commit_file(&repo, &second, None, "new.txt", Some("old.txt")).unwrap();
        assert_eq!(file["text"], "one\ntwo\n3\nfour\nfive\n");
        assert!(file["diff"].as_str().unwrap().contains("-three\n+3\n"));
        let gone = commit_file(&repo, &second, None, "gone.txt", None).unwrap();
        assert!(gone["text"].is_null() && gone["diff"].as_str().unwrap().contains("-bye"));
        assert_eq!(commit_file(&repo, &second, None, "p.png", None).unwrap(), json!({ "binary": true, "bytes": "AHBuZw==" }));
        assert!(commit_file(&repo, &second, None, "none.txt", None).is_err());
        assert!(commit_changes(&repo, "not a commit", None).is_err());
    }

    /// A merge shows what it brought into the branch.
    #[test]
    fn a_merge_shows_what_it_brought_in() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = behind(dir.path());
        let mine = commit(&local, "mine", &[("mine.txt", Some(b"mine\n"))]);
        let (mine, theirs) = (local.find_commit(Oid::from_str(&mine).unwrap()).unwrap(), local.find_commit(ends(&local).1.unwrap()).unwrap());
        let tree = local.find_tree(local.merge_commits(&mine, &theirs, None).unwrap().write_tree_to(&local).unwrap()).unwrap();
        let by = mine.author();
        let merge = local.commit(Some("HEAD"), &by, &by, "Merge", &tree, &[&mine, &theirs]).unwrap().to_string();
        let files = commit_changes(&local, &merge, None).unwrap()["files"].clone();
        assert_eq!(files.as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect::<Vec<_>>(), ["a.txt", "b.txt"]);
        assert!(history(&local, "", 10).unwrap()["commits"].as_array().unwrap().iter().any(|c| c["message"] == "Merge" && c["merge"] == true));
    }
}
