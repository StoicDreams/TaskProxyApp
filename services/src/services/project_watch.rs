//! Watches the open project's `.taskproxy/` folder for changes made outside Task Proxy, as through git, an editor,
//! or Claude, and says which files changed (`project-files-changed`), so the page shown, the navigation and the
//! variables are read again without leaving the page. The folder is small, so it is looked at once a second rather
//! than through the system's file events, which differ on each platform.
//!
//! The files open in Files are looked at with it, wherever in the project they are, so one changed elsewhere shows as it
//! is now without the window losing focus (`open-files-changed`). So is what's checked out in the repo each Git
//! Controller shows, so a branch made by a plugin, a terminal or another git app shows there (`git-head-changed`).

use crate::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::SystemTime;

/// How often the folder is looked at.
const EVERY: Duration = Duration::from_secs(1);
/// The event saying which files changed.
pub(crate) const CHANGED: &str = "project-files-changed";

/// The event saying which of the files open in Files changed.
pub(crate) const OPEN_CHANGED: &str = "open-files-changed";

/// The files each Files screen has open, by the screen's event listener.
#[derive(Default)]
pub(crate) struct OpenFiles(Mutex<HashMap<u64, Vec<String>>>);

/// Says which files the Files screen with event listener `screen` has open (none: it has gone).
pub(crate) fn set_open_files(app: &AppCtx, screen: u64, files: Vec<String>) {
    if let Ok(mut open) = app.state::<OpenFiles>().0.lock() {
        if files.is_empty() {
            open.remove(&screen);
        } else {
            open.insert(screen, files);
        }
    }
}

/// The event saying that what's checked out in a repo a Git Controller shows changed: another branch, or its commit.
pub(crate) const HEAD_CHANGED: &str = "git-head-changed";

/// A repo a Git Controller shows: its folder, its name in the project, and what was checked out when last looked at
/// (None: not looked at yet).
#[derive(Clone)]
struct ShownRepo {
    folder: PathBuf,
    repo: String,
    head: Option<String>,
}

/// The repo each Git Controller shows, by the screen's event listener.
#[derive(Default)]
pub(crate) struct ShownRepos(Mutex<HashMap<u64, ShownRepo>>);

/// Says which repo the Git Controller with event listener `screen` shows (none: it has gone). What's checked out is
/// read at once, off this thread, for the looks after to compare with.
pub(crate) fn set_shown_repo(app: &AppCtx, screen: u64, shown: Option<(PathBuf, String)>) {
    {
        let state = app.state::<ShownRepos>();
        let Ok(mut repos) = state.0.lock() else { return };
        match shown {
            None => {
                repos.remove(&screen);
                return;
            }
            Some((folder, repo)) => repos.insert(screen, ShownRepo { folder, repo, head: None }),
        };
    }
    let app = app.clone();
    crate::app::spawn(async move { look_at_heads(&app).await });
}

/// What's checked out in a repo: its branch, that branch's commit, and the commit of the branch it
/// tracks, as last fetched. None when it can't be read, as while git is writing it.
pub(crate) fn head_of(repository: &git2::Repository) -> Option<String> {
    let head = repository.find_reference("HEAD").ok()?;
    let branch = head.symbolic_target().ok().flatten().unwrap_or_default().to_string();
    let commit = head.resolve().ok().and_then(|at| at.target());
    let upstream = repository.branch_upstream_name(&branch).ok().and_then(|name| repository.refname_to_id(name.as_str().ok()?).ok());
    Some(format!("{branch} {commit:?} {upstream:?}"))
}

/// One look at the repos Git Controllers show: each with something else checked out than at the look before is sent.
async fn look_at_heads(app: &AppCtx) {
    let shown: Vec<(u64, ShownRepo)> = match app.state::<ShownRepos>().0.lock() {
        Ok(repos) if !repos.is_empty() => repos.iter().map(|(screen, repo)| (*screen, repo.clone())).collect(),
        _ => return,
    };
    let read = task::spawn_blocking(move || shown.into_iter().filter_map(|(screen, repo)| crate::common::open_repo(&repo.folder).ok().and_then(|repository| head_of(&repository)).map(|head| (screen, repo, head))).collect::<Vec<_>>()).await;
    let mut changed = BTreeSet::new();
    if let Ok(mut repos) = app.state::<ShownRepos>().0.lock() {
        for (screen, was, head) in read.unwrap_or_default() {
            // (Another repo chosen while this one was read, or a look at the same time that finished first: left alone)
            let Some(repo) = repos.get_mut(&screen).filter(|repo| repo.folder == was.folder && repo.head == was.head) else { continue };
            if repo.head.as_ref().is_some_and(|before| *before != head) {
                changed.insert(repo.repo.clone());
            }
            repo.head = Some(head);
        }
    }
    for repo in changed {
        crate::events::send(app, HEAD_CHANGED, serde_json::json!({ "repo": repo }));
    }
}

/// The size and time of each file open in Files. One that can't be looked at, as when it's deleted, is left out.
fn open_snapshot(app: &AppCtx) -> Snapshot {
    let open: BTreeSet<String> = match app.state::<OpenFiles>().0.lock() {
        Ok(open) => open.values().flatten().cloned().collect(),
        Err(_) => return Snapshot::new(),
    };
    open.into_iter()
        .filter_map(|path| crate::shell_view::project_file_stamp(app, &path).ok().map(|stamp| (path, stamp)))
        .collect()
}

/// Each file under `.taskproxy/`, by its path from the project's root with forward slashes, and its size and time.
pub(crate) type Snapshot = BTreeMap<String, (u64, Option<SystemTime>)>;

/// What `.taskproxy/` holds in the project at `root`. Empty when it has none, or when it's a link leading out of the
/// project: a repository can bring it as one to any folder, which was then walked whole every second.
pub(crate) fn snapshot(root: &Path) -> Snapshot {
    fn visit(dir: &Path, root: &Path, out: &mut Snapshot) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                visit(&path, root, out);
            } else if let Ok(relative) = path.strip_prefix(root) {
                out.insert(
                    relative.to_string_lossy().replace('\\', "/"),
                    (meta.len(), meta.modified().ok()),
                );
            }
        }
    }
    let mut out = Snapshot::new();
    let folder = root.join(".taskproxy");
    if crate::common::ensure_inside_root(root, &folder).is_ok() {
        visit(&folder, root, &mut out);
    }
    out
}

/// The files added, removed or changed between two snapshots, in order.
pub(crate) fn changes(before: &Snapshot, after: &Snapshot) -> Vec<String> {
    let mut changed: Vec<String> = after
        .iter()
        .filter(|(path, stamp)| before.get(*path) != Some(stamp))
        .map(|(path, _)| path.clone())
        .collect();
    changed.extend(
        before
            .keys()
            .filter(|path| !after.contains_key(*path))
            .cloned(),
    );
    changed.sort();
    changed
}

fn open_root(app: &AppCtx) -> Option<String> {
    let project = app.try_state::<CurrentProject>()?.lock().ok()?;
    (!project.id.is_empty() && !project.path.is_empty()).then(|| project.path.clone())
}

/// Looks at the open project's `.taskproxy/` folder once a second for as long as the app runs.
pub(crate) async fn watch(app: AppCtx) {
    let mut last: Option<(String, Snapshot)> = None;
    let mut last_open = Snapshot::new();
    loop {
        sleep(EVERY).await;
        look(&app, &mut last).await;
        look_at_open(&app, &mut last_open).await;
        look_at_heads(&app).await;
    }
}

/// One look at the open project's `.taskproxy/` folder: what changed since `last`, the look before (none for a
/// project just opened), is sent, and this look kept in its place.
async fn look(app: &AppCtx, last: &mut Option<(String, Snapshot)>) {
    let Some(root) = open_root(app) else {
        *last = None;
        return;
    };
    let scanned = {
        let root = root.clone();
        task::spawn_blocking(move || snapshot(Path::new(&root))).await
    };
    let Ok(now) = scanned else {
        return;
    };
    // A project just opened has nothing to compare with yet.
    if let Some((was_root, before)) = last.as_ref()
        && *was_root == root
    {
        let files = changes(before, &now);
        if !files.is_empty() {
            crate::events::send(
                app,
                CHANGED,
                serde_json::json!({ "root": root.replace('\\', "/"), "files": files }),
            );
        }
    }
    *last = Some((root, now));
}

/// One look at the files open in Files: those changed since `last`, the look before, are sent. So is one just opened, for
/// a change between its being read and this look.
async fn look_at_open(app: &AppCtx, last: &mut Snapshot) {
    let Some(root) = open_root(app) else {
        last.clear();
        return;
    };
    let scanned = {
        let app = app.clone();
        task::spawn_blocking(move || open_snapshot(&app)).await
    };
    let Ok(now) = scanned else {
        return;
    };
    let files: Vec<String> = changes(last, &now).into_iter().filter(|path| now.contains_key(path)).collect();
    if !files.is_empty() {
        crate::events::send(app, OPEN_CHANGED, serde_json::json!({ "root": root.replace('\\', "/"), "files": files }));
    }
    *last = now;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn added_changed_and_removed_files_are_named_and_files_outside_taskproxy_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        fs::write(root.join(".taskproxy/Navigation.json"), "[]").unwrap();
        fs::write(root.join(".taskproxy/pages/a.md"), "a").unwrap();
        fs::write(root.join("README.md"), "x").unwrap();
        let before = snapshot(root);
        assert_eq!(
            before.keys().cloned().collect::<Vec<_>>(),
            vec![".taskproxy/Navigation.json", ".taskproxy/pages/a.md"]
        );
        assert!(changes(&before, &snapshot(root)).is_empty());
        fs::write(root.join(".taskproxy/Navigation.json"), "[{}]").unwrap();
        fs::write(root.join(".taskproxy/pages/b.md"), "b").unwrap();
        fs::remove_file(root.join(".taskproxy/pages/a.md")).unwrap();
        fs::write(root.join("README.md"), "changed").unwrap();
        assert_eq!(
            changes(&before, &snapshot(root)),
            vec![
                ".taskproxy/Navigation.json",
                ".taskproxy/pages/a.md",
                ".taskproxy/pages/b.md"
            ]
        );
    }

    #[test]
    fn a_project_without_taskproxy_has_nothing_to_watch() {
        let dir = tempfile::tempdir().unwrap();
        assert!(snapshot(dir.path()).is_empty());
    }

    /// A `.taskproxy` that's a link out of the project is never walked (a repository could point it at any folder,
    /// walked whole every second).
    #[cfg(unix)]
    #[test]
    fn a_taskproxy_folder_linked_out_of_the_project_isnt_watched() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let outside = dir.path().join("elsewhere");
        fs::create_dir_all(outside.join("deep")).unwrap();
        fs::create_dir_all(&root).unwrap();
        fs::write(outside.join("deep/file.txt"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, root.join(".taskproxy")).unwrap();
        assert!(snapshot(&root).is_empty());
    }

    #[test]
    fn a_change_of_the_same_size_is_seen_by_its_time() {
        let mut before = Snapshot::new();
        let then = SystemTime::UNIX_EPOCH;
        before.insert(".taskproxy/pages/a.md".into(), (1, Some(then)));
        let mut after = before.clone();
        after.insert(
            ".taskproxy/pages/a.md".into(),
            (1, Some(then + Duration::from_secs(1))),
        );
        assert_eq!(changes(&before, &after), vec![".taskproxy/pages/a.md"]);
    }

    /// A file open in Files is told of when it changes, wherever it is in the project, and no longer once it's closed.
    #[tokio::test]
    async fn a_file_open_in_files_is_told_of_when_it_changes_until_it_closes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), "a").unwrap();
        fs::write(root.join("b.txt"), "b").unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = "1".into();
            project.path = root.to_string_lossy().into_owned();
        }
        let (heard, mut hear) = tokio::sync::mpsc::unbounded_channel();
        crate::events::listen(&app, move |event, payload| {
            if event == OPEN_CHANGED {
                let _ = heard.send(payload["files"].clone());
            }
        });
        let mut last = Snapshot::new();
        set_open_files(&app, 7, vec!["a.txt".into(), "../outside.txt".into()]);
        fs::write(dir.path().join("outside.txt"), "x").unwrap();
        look_at_open(&app, &mut last).await;
        assert_eq!(hear.try_recv().unwrap(), serde_json::json!(["a.txt"]), "just opened, and only in the project");
        look_at_open(&app, &mut last).await;
        assert!(hear.try_recv().is_err(), "nothing changed");
        fs::write(root.join("a.txt"), "a now").unwrap();
        fs::write(root.join("b.txt"), "b now").unwrap();
        look_at_open(&app, &mut last).await;
        assert_eq!(hear.try_recv().unwrap(), serde_json::json!(["a.txt"]));
        fs::remove_file(root.join("a.txt")).unwrap();
        look_at_open(&app, &mut last).await;
        assert!(hear.try_recv().is_err(), "a deleted file has nothing to read");
        fs::write(root.join("a.txt"), "back").unwrap();
        set_open_files(&app, 7, Vec::new());
        look_at_open(&app, &mut last).await;
        assert!(hear.try_recv().is_err(), "closed");
    }

    /// A branch made, a commit, and a fetch elsewhere are each told of once, for the repo shown, until its screen goes.
    #[tokio::test]
    async fn another_branch_or_commit_checked_out_elsewhere_is_told_of_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let (app, _host) = crate::app::tests::test_app(dir.path());
        let repository = git2::Repository::init(&root).unwrap();
        let who = git2::Signature::now("Test", "test@example.com").unwrap();
        let commit = |text: &str| {
            let tree = repository.find_tree(repository.index().unwrap().write_tree().unwrap()).unwrap();
            let parent = repository.head().ok().and_then(|head| head.peel_to_commit().ok());
            repository.commit(Some("HEAD"), &who, &who, text, &tree, &parent.iter().collect::<Vec<_>>()).unwrap()
        };
        commit("First");
        let (heard, mut hear) = tokio::sync::mpsc::unbounded_channel();
        crate::events::listen(&app, move |event, payload| {
            if event == HEAD_CHANGED {
                let _ = heard.send(payload.clone());
            }
        });
        // (As `set_shown_repo` adds it, looked at here rather than on a thread of its own)
        app.state::<ShownRepos>().0.lock().unwrap().insert(7, ShownRepo { folder: root.clone(), repo: "sub".into(), head: None });
        look_at_heads(&app).await;
        look_at_heads(&app).await;
        assert!(hear.try_recv().is_err(), "nothing changed since it was shown");
        crate::services::git_controller::create_branch(&repository, "feature", "").unwrap();
        look_at_heads(&app).await;
        assert_eq!(hear.try_recv().unwrap(), serde_json::json!({ "repo": "sub" }), "a branch at the same commit");
        look_at_heads(&app).await;
        assert!(hear.try_recv().is_err(), "told of once");
        commit("Second");
        look_at_heads(&app).await;
        assert!(hear.try_recv().is_ok(), "a commit");
        set_shown_repo(&app, 7, None);
        commit("Third");
        look_at_heads(&app).await;
        assert!(hear.try_recv().is_err(), "its screen has gone");
    }

    #[tokio::test]
    async fn a_change_to_the_open_project_is_sent_to_the_app_and_browsers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        let (app, host) = crate::app::tests::test_app(dir.path());
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = "1".into();
            project.path = root.to_string_lossy().into_owned();
        }
        let (heard, mut hear) = tokio::sync::mpsc::unbounded_channel();
        crate::events::listen(&app, move |event, payload| {
            if event == CHANGED {
                let _ = heard.send(payload.clone());
            }
        });
        // The first look finds what is there and sends nothing; a file written after it is a change, which the next
        // look sends (looked at directly: waiting on the watch's clock made the test depend on time)
        let mut last = None;
        look(&app, &mut last).await;
        assert!(hear.try_recv().is_err(), "nothing sent for the first look");
        fs::write(root.join(".taskproxy/pages/p.md"), "page").unwrap();
        look(&app, &mut last).await;
        let payload = hear.try_recv().expect("a change to the open project's pages was sent");
        assert_eq!(
            payload["files"],
            serde_json::json!([".taskproxy/pages/p.md"])
        );
        assert_eq!(
            payload["root"],
            serde_json::json!(root.to_string_lossy().replace('\\', "/"))
        );
        assert!(crate::events::BROWSER_EVENTS.contains(&CHANGED));
        assert!(
            host.events
                .lock()
                .unwrap()
                .iter()
                .any(|(event, _, _)| event == CHANGED)
        );
    }
}
