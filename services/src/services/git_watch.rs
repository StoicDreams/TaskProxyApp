//! Keeps every saved project's git status as shown (the project picker, Home) in step with its repo (2026-12-28: they
//! were read again every 30 seconds at best, so a commit's files stayed counted long after it). Each project's chosen
//! repo is looked at once a second, cheaply: what's checked out, what it tracks and its index, which a commit, push,
//! pull, fetch or stage by anything changes, and its status is read again at once when they do. Files edited change
//! none of those, so statuses are also read in turn: the open project's most often, the others' as often as a small
//! share of the time allows. A status is sent (`project-git-status`) only when it isn't what was last sent.

use super::git_controller::{PROJECT_GIT_STATUS, ProjectGitStatus, chosen_repo, ignored_files, repo_git_status, saved_project_values, selected_repo};
use crate::prelude::*;
use std::collections::HashSet;
use std::time::Instant;

/// How often each repo is looked at.
const EVERY: Duration = Duration::from_secs(1);
/// How much of each look reading statuses for edited files may take, over time: a read that takes longer is paid back
/// before the next.
const SHARE: Duration = Duration::from_millis(40);
/// How long a project that isn't open rests between reads for edited files, however few there are.
const REST: Duration = Duration::from_secs(5);
/// The open project is read again once it rested this many times what its last read took, and at least a look.
const OPEN_REST: u32 = 10;

/// The status last sent for each project, by its path: by the watch, or as every project's was read for a screen.
#[derive(Default)]
pub(crate) struct SentStatuses(Mutex<HashMap<String, Option<ProjectGitStatus>>>);

/// Sends a project's status, kept as the last sent. With `changed`, only when it isn't already that (nor when one that
/// can't be read was never sent).
pub(crate) fn send(app: &AppCtx, path: &str, status: Option<ProjectGitStatus>, changed: bool) {
    // (Sent while held, so two at once are kept in the order they're sent)
    let sent = app.state::<SentStatuses>();
    let Ok(mut sent) = sent.0.lock() else { return };
    if changed && sent.get(path).cloned().flatten() == status {
        return;
    }
    crate::events::send(app, PROJECT_GIT_STATUS, serde_json::json!({ "path": path, "status": status }));
    sent.insert(path.to_string(), status);
}

/// What's known of a project from its last read.
struct Known {
    /// Its chosen repo's folder, and how that looked just before it was read (None: no repo, or it couldn't be).
    folder: Option<PathBuf>,
    look: Option<String>,
    read: Instant,
    took: Duration,
}

/// The watch's own memory: each project's last read, and how much of its share is left.
struct Watching {
    known: HashMap<String, Known>,
    left: i128,
}

impl Default for Watching {
    fn default() -> Self {
        Watching { known: HashMap::new(), left: SHARE.as_micros() as i128 }
    }
}

/// How a repo looks without reading its files: what's checked out, what that tracks, and its index's size and time.
fn look_of(folder: &Path) -> Option<String> {
    let repository = crate::common::open_repo(folder).ok()?;
    let index = fs::metadata(repository.path().join("index")).ok().map(|m| (m.len(), m.modified().ok()));
    Some(format!("{} {index:?}", super::project_watch::head_of(&repository)?))
}

/// Watches for as long as the app runs.
pub(crate) async fn watch(app: AppCtx) {
    let mut watching = Watching::default();
    loop {
        sleep(EVERY).await;
        look(&app, &mut watching).await;
    }
}

/// One look: the projects whose repos look different are read, then those due for edited files, while the share lasts.
async fn look(app: &AppCtx, watching: &mut Watching) {
    let projects: Vec<String> = app.state::<SharedProjects>().lock().map(|all| all.iter().map(|p| p.path.clone()).collect()).unwrap_or_default();
    let listed: HashSet<&String> = projects.iter().collect();
    watching.known.retain(|path, _| listed.contains(path));
    let looks: Vec<(String, PathBuf, Option<String>)> = watching.known.iter().filter_map(|(path, known)| Some((path.clone(), known.folder.clone()?, known.look.clone()))).collect();
    let changed = task::spawn_blocking(move || {
        // (One that can't be looked at, as while git is writing it, is looked at again next time)
        looks.into_iter().filter(|(_, folder, before)| look_of(folder).is_some_and(|now| Some(now) != *before)).map(|(path, ..)| path).collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    for path in &changed {
        read(app, watching, path).await;
    }
    let open = app.state::<CurrentProject>().lock().map(|p| p.path.replace('\\', "/")).unwrap_or_default();
    if let Some(path) = projects.iter().find(|p| p.replace('\\', "/") == open)
        && !changed.contains(path)
        && watching.known.get(path).is_none_or(|k| k.read.elapsed() >= k.took * OPEN_REST)
    {
        read(app, watching, path).await;
    }
    let share = SHARE.as_micros() as i128;
    watching.left = (watching.left + share).min(share);
    let mut others: Vec<(Option<Instant>, &String)> = projects
        .iter()
        .filter(|p| p.replace('\\', "/") != open)
        .map(|p| (watching.known.get(p).map(|k| k.read), p))
        .filter(|(read, _)| read.is_none_or(|at| at.elapsed() >= REST))
        .collect();
    others.sort();
    for (_, path) in others {
        if watching.left <= 0 {
            break;
        }
        let took = read(app, watching, path).await;
        watching.left -= took.as_micros() as i128;
    }
}

/// Reads a project's status and sends it when it changed. How long that took.
async fn read(app: &AppCtx, watching: &mut Watching, path: &str) -> Duration {
    let slashed = path.replace('\\', "/");
    // The open project's choices can be newer than what is saved
    let open = app.state::<CurrentProject>().lock().ok().filter(|p| p.path.replace('\\', "/") == slashed).map(|p| (selected_repo(&p.data), ignored_files(&p.data)));
    let (selected, ignored) = match open {
        Some(choices) => choices,
        None => {
            let data = saved_project_values(app, &slashed).await;
            (data.as_deref().and_then(selected_repo), data.as_deref().map(ignored_files).unwrap_or_default())
        }
    };
    let started = Instant::now();
    let answer = task::spawn_blocking(move || {
        let root = PathBuf::from(&slashed);
        let Some(repo) = chosen_repo(&root, selected.as_deref()) else { return (None, None, None) };
        let folder = root.join(&repo);
        // (Looked at first: a change while its status is read is seen by the next look)
        let look = look_of(&folder);
        (Some(folder), look, repo_git_status(&root, &repo, &ignored))
    })
    .await;
    let took = started.elapsed();
    let (folder, look, status) = answer.unwrap_or_default();
    watching.known.insert(path.to_string(), Known { folder, look, read: Instant::now(), took });
    send(app, path, status, true);
    took
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datatypes::Project;

    fn commit(repository: &git2::Repository) {
        let who = git2::Signature::now("Test", "test@example.com").unwrap();
        let mut index = repository.index().unwrap();
        index.add_all(["*"], git2::IndexAddOption::DEFAULT, None).unwrap();
        index.write().unwrap();
        let tree = repository.find_tree(index.write_tree().unwrap()).unwrap();
        let parent = repository.head().ok().and_then(|head| head.peel_to_commit().ok());
        repository.commit(Some("HEAD"), &who, &who, "A commit", &tree, &parent.iter().collect::<Vec<_>>()).unwrap();
    }

    /// A commit is told of by the next look, in a project that isn't open too and with no share left for reading files
    /// (2026-12-28: the project picker kept counting the files committed for 30 seconds or more). A file edited is once
    /// there's a share, and a status that's the same isn't sent again.
    #[tokio::test]
    async fn a_commit_in_any_project_is_told_of_by_the_next_look() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
        let path = |name: &str| dir.path().join(name).to_string_lossy().replace('\\', "/");
        let repos: Vec<git2::Repository> = ["open", "other"].iter().map(|name| {
            let repository = git2::Repository::init(path(name)).unwrap();
            fs::write(dir.path().join(name).join("a.txt"), "a").unwrap();
            app.state::<SharedProjects>().lock().unwrap().push(Project::new(name, &path(name)));
            repository
        }).collect();
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            (project.id, project.path) = (String::from("1"), path("open"));
        }
        let (heard, mut hear) = tokio::sync::mpsc::unbounded_channel();
        crate::events::listen(&app, move |event, payload| {
            if event == PROJECT_GIT_STATUS {
                let name = payload["path"].as_str().unwrap().rsplit('/').next().unwrap().to_string();
                let _ = heard.send((name, payload["status"]["changes"].as_u64()));
            }
        });
        let mut told = move || {
            let mut all: Vec<(String, Option<u64>)> = std::iter::from_fn(|| hear.try_recv().ok()).collect();
            all.sort();
            all
        };
        let says = |name: &str, changes: u64| (name.to_string(), Some(changes));
        let mut watching = Watching::default();
        look(&app, &mut watching).await;
        assert_eq!(told(), [says("open", 1), says("other", 1)]);
        watching.left = i128::MIN / 2;
        look(&app, &mut watching).await;
        assert_eq!(told(), [], "nothing changed");
        for repository in &repos {
            commit(repository);
        }
        look(&app, &mut watching).await;
        assert_eq!(told(), [says("open", 0), says("other", 0)]);
        // Another file changed in the project that isn't open: read in its turn
        fs::write(dir.path().join("other/b.txt"), "b").unwrap();
        look(&app, &mut watching).await;
        assert_eq!(told(), [], "no share left");
        watching.left = 0;
        watching.known.get_mut(&path("other")).unwrap().read -= REST;
        look(&app, &mut watching).await;
        assert_eq!(told(), [says("other", 1)]);
    }

    /// A project that can no longer be read is told of once, so its count goes, and one that never could isn't.
    #[tokio::test]
    async fn a_status_is_sent_once_until_it_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (app, host) = crate::app::tests::test_app(dir.path());
        let sent = || host.events.lock().unwrap().iter().filter(|(event, ..)| event == PROJECT_GIT_STATUS).count();
        send(&app, "/a", None, true);
        assert_eq!(sent(), 0);
        let status = ProjectGitStatus { changes: 1, ..Default::default() };
        send(&app, "/a", Some(status.clone()), true);
        send(&app, "/a", Some(status.clone()), true);
        assert_eq!(sent(), 1);
        send(&app, "/a", Some(status), false);
        assert_eq!(sent(), 2, "read for a screen that opened");
        send(&app, "/a", None, true);
        send(&app, "/a", None, true);
        assert_eq!(sent(), 3);
    }
}
