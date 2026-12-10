//! Watches the open project's `.taskproxy/` folder for changes made outside Task Proxy, as through git, an editor,
//! or Claude, and says which files changed (`project-files-changed`), so the page shown, the navigation and the
//! variables are read again without leaving the page. The folder is small, so it is looked at once a second rather
//! than through the system's file events, which differ on each platform.

use crate::prelude::*;
use std::collections::BTreeMap;
use std::time::SystemTime;

/// How often the folder is looked at.
const EVERY: Duration = Duration::from_secs(1);
/// The event saying which files changed.
pub(crate) const CHANGED: &str = "project-files-changed";

/// Each file under `.taskproxy/`, by its path from the project's root with forward slashes, and its size and time.
pub(crate) type Snapshot = BTreeMap<String, (u64, Option<SystemTime>)>;

/// What `.taskproxy/` holds in the project at `root`. Empty when it has none.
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
    visit(&root.join(".taskproxy"), root, &mut out);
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
    loop {
        sleep(EVERY).await;
        let Some(root) = open_root(&app) else {
            last = None;
            continue;
        };
        let scanned = {
            let root = root.clone();
            task::spawn_blocking(move || snapshot(Path::new(&root))).await
        };
        let Ok(now) = scanned else {
            continue;
        };
        // A project just opened has nothing to compare with yet.
        if let Some((was_root, before)) = &last
            && *was_root == root
        {
            let files = changes(before, &now);
            if !files.is_empty() {
                crate::events::send(
                    &app,
                    CHANGED,
                    serde_json::json!({ "root": root.replace('\\', "/"), "files": files }),
                );
            }
        }
        last = Some((root, now));
    }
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
        tokio::spawn(watch(app.clone()));
        // The first look finds what is there, and a file written after it is a change: written again until one is
        // heard (one written before the first look isn't), within one limit that only ends a test that would hang.
        let page = root.join(".taskproxy/pages/p.md");
        let payload = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                fs::write(&page, format!("{:?}", SystemTime::now())).unwrap();
                tokio::select! {
                    heard = hear.recv() => break heard,
                    () = tokio::time::sleep(Duration::from_millis(500)) => {}
                }
            }
        })
        .await
        .expect("a change to the open project's pages was never sent")
        .unwrap();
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
