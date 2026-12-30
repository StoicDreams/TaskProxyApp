//! The native Git Controller (the Hybrid Native UI Plan's Phase 3), drawn in the page's place as the web one
//! (`wc/git-manager.js`) is: the project's repos, the remote's state with Fetch, Pull, Force Pull, Push and Sync,
//! Revert All, Stash and Pop Stash, and tabs: Commit (the message, the changed files to include, exclude or always
//! leave out, each file's diff, and Commit through Rust's commit queue), Branches, Ignore, Auth and Queue. It keeps
//! the web one's project data (`selectedGitRepo`, `_gitCommitMessages`, `_gitIgnoreFiles`, `_gitBeforeCommit`,
//! `_gitTab`) and app data (`app-git-queue`, `app-git-autosync`), so either app picks up where the other left off.

use crate::git_model::{self, Change, ChangeKind, Inclusion, Sides};
use fabric_ui::{Color, Direction, Rect, Ui, Variant, vec2};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

#[path = "git_tabs.rs"]
mod tabs;
#[path = "git_maintenance.rs"]
mod maintenance;
#[path = "git_tickets.rs"]
mod tickets;
#[path = "git_secrets.rs"]
pub mod secrets;
#[path = "git_history.rs"]
pub mod history;
#[path = "git_release.rs"]
pub mod release;

/// How long typing in the message pauses before it's kept in the project's data, as the web one waits.
const MESSAGE_DELAY: Duration = Duration::from_millis(500);
/// How often the remote is fetched quietly while changes load, at most.
const FETCH_EVERY: Duration = Duration::from_secs(60);
/// How long after a CI run was seen going it's checked again.
const CI_AGAIN: Duration = Duration::from_secs(60);
/// Web UI's `--padding`: the space between the page's parts, and inside the status box.
const PAD: f32 = 8.0;
/// The changed files' share of the commit panes (the web one's `minmax(320px, 2fr) 3fr`), and the least they take.
const LIST_SHARE: f32 = 0.4;
const LIST_MIN: f32 = 320.0;
/// The least the chosen file's changes take beside them: with less, the two show one at a time.
const DIFF_MIN: f32 = 200.0;
/// The least height the changed files are given, below the message, tickets and Commit.
const FILES_MIN_H: f32 = 160.0;
/// The repo picker's least width beside the toolbar's buttons (narrower, the buttons go under it), and its most.
const REPO_MIN_W: f32 = 240.0;
const REPO_MOST_W: f32 = 560.0;

/// A changed file's lines added and removed, and its sizes, as `get_git_change_stats` gives them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub additions: u64,
    pub deletions: u64,
    pub binary: bool,
    pub size: Option<u64>,
    pub saved_size: Option<u64>,
}

/// The tabs, in order (Review shows only while its AI integration is on).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Commit,
    History,
    Review,
    Secrets,
    Branches,
    Release,
    Ignore,
    Auth,
    Queue,
    Maintenance,
}

impl Tab {
    /// Its id, as the web one keeps it in `_gitTab`.
    fn id(self) -> &'static str {
        match self {
            Tab::Commit => "tab-commit",
            Tab::History => "tab-history",
            Tab::Review => "tab-review",
            Tab::Secrets => "tab-secrets",
            Tab::Branches => "tab-branches",
            Tab::Release => "tab-release",
            Tab::Ignore => "tab-ignore",
            Tab::Auth => "tab-remote",
            Tab::Queue => "tab-queue",
            Tab::Maintenance => "tab-maintenance",
        }
    }

    fn of(id: &str) -> Option<Tab> {
        [
            Tab::Commit,
            Tab::History,
            Tab::Review,
            Tab::Secrets,
            Tab::Branches,
            Tab::Release,
            Tab::Ignore,
            Tab::Auth,
            Tab::Queue,
            Tab::Maintenance,
        ]
        .into_iter()
        .find(|tab| tab.id() == id)
    }
}

/// A git action that changes the repo, run from a button (after a confirmation where one is asked).
#[derive(Clone, Debug, PartialEq)]
pub enum Confirm {
    RevertAll,
    ForcePull,
    RevertFile(String),
    DeleteFile(String),
    Merge(String),
    /// A branch, and whether it's a remote's (deleted from the remote for everyone).
    DeleteBranch(String, bool),
    /// The branch couldn't be deleted unmerged: the error, to delete it anyway.
    DeleteUnmerged(String, String),
    NewBranch(String),
    DeleteToken,
}

pub(super) enum Incoming {
    /// Another branch or commit is checked out in this repo (`git-head-changed`).
    HeadChanged(String),
    Repos(Result<Vec<String>, String>),
    RepoStatus(Value),
    /// Each of these is for the ask numbered `load`: an answer to an older ask than the newest is let go, since it
    /// can come after the newer one's (2026-12-10: the changes read before a commit, landing after those read after
    /// it, showed the files committed as still changed).
    Changes {
        repo: String,
        load: u64,
        result: Result<Vec<String>, String>,
        excluded: BTreeSet<String>,
    },
    Stats {
        repo: String,
        load: u64,
        result: Result<Value, String>,
    },
    Remote {
        repo: String,
        load: u64,
        result: Result<Value, String>,
    },
    Diff {
        repo: String,
        path: String,
        load: u64,
        sides: Result<Sides, String>,
    },
    /// An action finished: its message, and what to load again.
    Done {
        result: Result<String, String>,
        reload: Reload,
    },
    /// A stash finished, made with `message` in `repo`.
    Stashed {
        repo: String,
        message: String,
        result: Result<String, String>,
    },
    Jobs(Value),
    Enqueued(Result<Value, String>),
    Cancelled(Result<Value, String>),
    Tab(tabs::Incoming),
    /// Plugins' cards about the current branch (`plugin_branch_info`), for the load that asked.
    Cards(u64, Result<Value, String>),
    /// Plugins' notes about a file shown (`plugin_file_notes`), for the load that asked.
    Notes(u64, Result<Value, String>),
    /// The commit messages as another screen or a plugin changed them (`_gitCommitMessages`).
    Messages(Value),
    /// A changed image, read to preview.
    Image { path: String, result: Result<fabric_ui::images::DecodedImage, String> },
    /// The project is trusted: the commit that waited for it goes on.
    Trusted(Result<Value, String>),
    Wake,
}

/// What an action's end loads again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reload {
    Nothing,
    Remote,
    Changes,
    Branches,
}

/// Two sides lined up, the rows of them shown (None where rows are left out between), and what the diff's drawing
/// needs of them all, worked out once with them rather than every frame (2026-12-10: every frame went through every
/// row of a long file, making a text of each line's number, to size the gutter).
struct LinedUp {
    pairs: Vec<git_model::Pair>,
    rows: Vec<Option<usize>>,
    /// Whether any row has an old line, and any a new one (a file only added or only removed shows one side).
    has_old: bool,
    has_new: bool,
    /// The most digits a line's number has.
    digits: usize,
}

impl LinedUp {
    fn new(pairs: Vec<git_model::Pair>, rows: Vec<Option<usize>>) -> LinedUp {
        #[cfg(test)]
        MEASURED.with(|n| n.set(n.get() + 1));
        let has_old = pairs.iter().any(|p| p.old.is_some());
        let has_new = pairs.iter().any(|p| p.new.is_some());
        let most = pairs.iter().filter_map(|p| p.new.as_ref().or(p.old.as_ref())).map(|(n, _)| *n).max().unwrap_or(0);
        let digits = most.checked_ilog10().map_or(1, |d| d as usize + 1);
        LinedUp { pairs, rows, has_old, has_new, digits }
    }
}

#[cfg(test)]
thread_local! {
    /// How many times a diff's rows were measured for drawing on this thread.
    static MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub struct Git {
    /// The diff shows the whole file, not only the changes and the lines round them.
    pub full_file: bool,
    pub(super) app: AppCtx,
    pub(super) inbox: Arc<Mutex<Vec<Incoming>>>,
    /// What AI wrote: the messages and reviews asked for, each with its own project and repo. Kept apart from `inbox`,
    /// which goes with its project, so one still being written when another project opens isn't lost.
    ai_inbox: Arc<Mutex<Vec<Incoming>>>,
    pub(super) wake: Arc<dyn Fn() + Send + Sync>,
    listener: u64,
    /// The project shown: another opened starts everything again.
    pub project: Option<String>,
    pub repos: Option<Vec<String>>,
    pub repo: Option<String>,
    /// The Maintenance tab.
    maintenance: maintenance::Maintenance,
    /// The Secrets tab: what the next commit would take that looks like a secret, and the branch's history.
    pub secrets: secrets::Secrets,
    /// The History tab: incoming commits and the branch's, and what each changed.
    pub history: history::History,
    /// The Release tab: a release's notes drafted from its commits.
    pub release: release::Release,
    /// The tickets chosen for the next commit.
    pub tickets: tickets::Tickets,
    /// Each repo's changes, ahead and behind, and CI, for the repo picker.
    pub repo_status: Value,
    pub changes: Vec<Change>,
    /// The repo `changes` are of (None: still loading).
    pub changes_repo: Option<String>,
    pub stats: Option<Result<BTreeMap<String, Stats>, String>>,
    pub filter: String,
    pub selected: Option<String>,
    pub sides: Option<Result<Sides, String>>,
    /// `sides` lined up, and the rows shown of them, for Show Full File as it was when they were (None: not yet).
    diff: Option<(bool, std::rc::Rc<LinedUp>)>,
    /// The changed file's text Preview draws (its old side for a deleted one), made once for the sides read, not every
    /// frame (None: not yet).
    previewed: Option<(bool, std::rc::Rc<String>)>,
    /// What a search result found in a pending change: its line scrolled to and the text marked on it, until Escape
    /// or another result (`Shell::clear_found`).
    pub found: Option<DiffFound>,
    pub remote: Option<Result<Value, String>>,
    pub message: String,
    message_changed: Option<Instant>,
    /// How wide the Queue and Sync after commit switches drew last, to place them just left of Commit.
    switches_w: f32,
    /// A changed file was chosen since the last frame: where only one pane fits, its changes show.
    show_changes: bool,
    /// The newest ask for the changes, their line counts, the remote's state and the file's sides (`Incoming::Changes`).
    changes_load: u64,
    stats_load: u64,
    remote_load: u64,
    diff_load: u64,
    pub tab: Tab,
    /// The commit queue's jobs, as `commit_jobs` and `commit-jobs-changed` give them.
    pub jobs: Value,
    /// A commit's Run Before Commit script just started in the repo shown: its terminal and project, for Terminals to
    /// show, as the web Git Controller opened it.
    pub started: Option<(String, String)>,
    pub note: Option<(String, Variant)>,
    pub confirm: Option<Confirm>,
    /// The name typed for a new branch.
    pub branch_name: String,
    last_fetch: BTreeMap<String, Instant>,
    pub(super) tabs: tabs::State,
    /// Open in Files was asked for, for the window to show Files.
    pub open_files: bool,
    /// A line of the diff was clicked, for the window to show in Files: its file (in the project) and its line there,
    /// from 0.
    pub open_line: Option<(String, usize)>,
    /// The press on the diff, to tell a click on a line from text being selected.
    diff_press: DiffPress,
    /// Run Before Commit waits for the project to be trusted, which the user is asked to do.
    pub trust: bool,
    /// Run Before Commit in a protected environment waits for the question; once answered, the commit is sent
    /// `confirmed`.
    pub confirm_env: crate::protect::Confirm<()>,
    env_confirmed: bool,
    /// When CI is checked again, while a run is going.
    ci_again: Option<Instant>,
    /// Plugins' cards about the current branch (the Jira issue it's for), under the status, as the web one's; the
    /// load asked for last.
    pub cards: Vec<crate::plugin_page::PluginPage>,
    cards_load: u64,
    /// The card load last answered (`cards_load` once the cards shown are the newest asked for).
    cards_answered: u64,
    /// Plugins' notes about the file shown (`gitFileNotes`), drawn over its diff; the load asked for last.
    pub notes: Vec<crate::plugin_page::PluginPage>,
    notes_load: u64,
    /// The message as last kept or read from the project's data, so a change made elsewhere is told from typing here.
    kept_message: String,
    /// What a card asked the window for: a page to open, and alerts.
    pub navigate: Option<String>,
    pub alerts: Vec<(String, String)>,
    /// Raw | Preview of a file that can be drawn (markdown, HTML, SVG, a Web UI icon), as the web one's toggle, for
    /// every file; what's drawn, made again when the file changes; a changed image read to preview (by its path);
    /// and the isolated web view HTML and media previews show in.
    pub render_preview: bool,
    drawing: Option<crate::files::preview::Drawing>,
    image: Option<(String, Option<crate::files::preview::Preview>)>,
    pub sites: crate::site_view::Sites,
    /// A changed sound or video file's player, as Files plays them (Fabric Media); others play in `sites`.
    pub media: crate::files::media::Media,
    /// A file the arrow keys moved to: it takes focus once drawn, and its row is brought into sight.
    step_to: Option<(String, usize)>,
}

impl Drop for Git {
    fn drop(&mut self) {
        taskproxy::shell_view::watch_shown_repo(&self.app, self.listener, None);
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

#[cfg(test)]
thread_local! {
    /// How many times a changed file's Preview text was made on this thread.
    static PREVIEW_TEXT_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Commit messages AI wrote for a project that wasn't open when they came, by `path|repo`, kept in app data (as the
/// web Git Controller keeps them) until that project opens.
pub const PENDING_DRAFTS: &str = "app-ai-pending-commit-messages";
pub const CHANGED_WHILE_WRITING: &str = "The commit message changed while AI was writing, so the draft wasn't used, to keep your changes. Write with AI again to replace it.";

/// One side of a diff row: its line (number and text), its tint and number colours, and what it's read as.
type DiffSide<'a> = (&'a Option<(usize, String)>, fabric_ui::Color, fabric_ui::Color, &'a str);

/// The drafts kept for projects not open, as last written, by the app's data folder: saving them is a patch that
/// lands later, so two drafts kept close together, or drafts applied on one frame and asked for again on the next,
/// read what was written, not the app data from before it (2026-12-04: one draft of two was lost, and one applied
/// was applied again, said as changed while writing).
static PENDING: Mutex<BTreeMap<String, Value>> = Mutex::new(BTreeMap::new());

fn pending_key(app: &AppCtx) -> String {
    app.data_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The drafts kept, as last written here, or as the app's data has them.
fn pending(app: &AppCtx) -> serde_json::Map<String, Value> {
    let kept = PENDING.lock().ok().and_then(|p| p.get(&pending_key(app)).cloned());
    kept.unwrap_or_else(|| taskproxy::shell_view::app_value(app, PENDING_DRAFTS)).as_object().cloned().unwrap_or_default()
}

/// Writes the drafts kept: here at once, and to the app's data, each save sending what's kept when it runs, so saves
/// that run out of order still leave the last.
fn set_pending(app: &AppCtx, all: serde_json::Map<String, Value>) {
    let key = pending_key(app);
    if let Ok(mut p) = PENDING.lock() {
        p.insert(key.clone(), Value::Object(all));
    }
    let app = app.clone();
    taskproxy::app::spawn_ordered(app.turns(), async move {
        // (One save at a time, so the one reading the latest is the one that lands last)
        let _saving = SAVING_PENDING.lock().await;
        let all = PENDING.lock().ok().and_then(|p| p.get(&key).cloned()).unwrap_or_default();
        let patch = if all.as_object().is_none_or(|a| a.is_empty()) { json!({ "set": {}, "remove": [PENDING_DRAFTS] }) } else { json!({ "set": { PENDING_DRAFTS: all }, "remove": [] }) };
        if let Ok(args) = taskproxy::commands::Args::new(json!({ "patch": patch, "screen": "native-git" })) {
            let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await;
        }
    });
}

/// Keeps a draft for a project that isn't open, until it is.
pub fn defer_draft(app: &AppCtx, path: &str, repo: &str, draft: &str, before: &str) {
    let _one = PENDING_WRITE.lock();
    let mut all = pending(app);
    all.insert(format!("{path}|{repo}"), json!({ "path": path, "repo": repo, "draft": draft, "before": before }));
    set_pending(app, all);
}

static SAVING_PENDING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// One change to the drafts kept at a time.
static PENDING_WRITE: Mutex<()> = Mutex::new(());

/// Keeps a review AI finished for a project that isn't open, until it is.
pub fn defer_review(app: &AppCtx, path: &str, repo: &str, review: Value) {
    let _one = PENDING_WRITE.lock();
    let mut all = pending(app);
    all.insert(format!("review|{path}|{repo}"), json!({ "path": path, "repo": repo, "review": review }));
    set_pending(app, all);
}

/// Notes for drafts and reviews whose patch failed, for the next alerts, by the app's data folder.
static PENDING_FAILED: Mutex<BTreeMap<String, Vec<String>>> = Mutex::new(BTreeMap::new());

/// The project (its data's id) whose drafts failed to go in, not tried again while it stays open (forgotten once
/// another project, or none, is open): a patch that keeps failing would otherwise be tried, and alerted, every frame.
static PENDING_HELD: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// Puts the drafts kept for the open project in its repos' messages (each only when its message is still what it
/// was), and forgets them once that lands. What wasn't used, or couldn't be put in, for the alerts.
pub fn apply_pending_drafts(app: &AppCtx) -> Vec<String> {
    let _one = PENDING_WRITE.lock();
    let failed = PENDING_FAILED.lock().ok().and_then(|mut f| f.remove(&pending_key(app))).unwrap_or_default();
    let open_id = taskproxy::shell_view::project_value(app, "_gitCommitMessages").map(|(id, _)| id);
    if let Ok(mut held) = PENDING_HELD.lock()
        && let Some(was) = held.get(&pending_key(app))
    {
        if open_id.as_ref() == Some(was) {
            return failed;
        }
        held.remove(&pending_key(app));
    }
    let all = pending(app);
    if all.is_empty() {
        return failed;
    }
    let all = &all;
    let Some(open) = taskproxy::shell_view::open_project(app).map(|p| p.path.replace('\\', "/")) else { return failed };
    let mut notes = failed;
    let Some((id, mut messages)) = taskproxy::shell_view::project_value(app, "_gitCommitMessages").map(|(id, v)| (id, v.as_object().cloned().unwrap_or_default())) else { return notes };
    let mut reviews = taskproxy::shell_view::project_value(app, "_aiReviews").and_then(|(_, v)| v.as_object().cloned()).unwrap_or_default();
    let mut rest = all.clone();
    let mut placed = false;
    let mut reviewed = false;
    // What the patch puts in, kept again when it doesn't land
    let mut taken: Vec<(String, Value)> = Vec::new();
    for (key, entry) in all {
        if entry["path"].as_str() != Some(open.as_str()) {
            continue;
        }
        rest.remove(key);
        let repo = entry["repo"].as_str().unwrap_or_default();
        // A review finished while another project was open
        if let Some(review) = entry.get("review") {
            reviews.insert(repo.to_string(), review.clone());
            reviewed = true;
            taken.push((key.clone(), entry.clone()));
            continue;
        }
        if git_model::place_draft(&mut messages, repo, entry["before"].as_str().unwrap_or_default(), entry["draft"].as_str().unwrap_or_default()) {
            placed = true;
            taken.push((key.clone(), entry.clone()));
        } else {
            notes.push(format!("{}: {CHANGED_WHILE_WRITING}", repo_name(repo)));
        }
    }
    if rest.len() == all.len() {
        return notes;
    }
    if placed || reviewed {
        let mut set = serde_json::Map::new();
        if placed {
            set.insert(String::from("_gitCommitMessages"), Value::Object(messages));
        }
        if reviewed {
            set.insert(String::from("_aiReviews"), Value::Object(reviews));
        }
        // (Taken from those kept at once, so the next frame doesn't put them in again, and kept again when the patch
        // fails or lands in no project, the one open having closed meanwhile: before, they were forgotten whatever
        // the patch answered, and drafts and reviews were lost without a word, 2026-12-09)
        let app2 = app.clone();
        taskproxy::app::spawn_ordered(app2.turns(), async move {
            let result = match taskproxy::commands::Args::new(json!({ "id": id.clone(), "patch": { "set": set }, "screen": "native-git" })) {
                Ok(args) => taskproxy::commands::from_window(&app2, crate::host::WINDOW, "patch_project_data", args).await,
                Err(err) => Err(err),
            };
            let err = match result {
                Ok(rev) if rev.as_u64().is_some_and(|rev| rev > 0) => return,
                Ok(_) => String::from("the project closed before they went in"),
                Err(err) => err,
            };
            let _one = PENDING_WRITE.lock();
            let mut all = pending(&app2);
            for (key, entry) in &taken {
                all.entry(key.clone()).or_insert_with(|| entry.clone());
            }
            set_pending(&app2, all);
            let key = pending_key(&app2);
            if let Ok(mut held) = PENDING_HELD.lock() {
                held.insert(key.clone(), id);
            }
            if let Ok(mut failed) = PENDING_FAILED.lock() {
                failed.entry(key).or_default().push(format!("The AI drafts kept for this project couldn't be put in, and are kept for when it opens again: {err}"));
            }
        });
    }
    set_pending(app, rest);
    notes
}

/// Whether a `data-changed` payload changed the commit messages, from a screen other than this one.
fn messages_changed(payload: &Value) -> bool {
    payload["scope"] == "project"
        && payload["screen"] != "native-git"
        && (payload["set"].get("_gitCommitMessages").is_some()
            || payload["remove"].as_array().is_some_and(|r| r.iter().any(|k| k == "_gitCommitMessages")))
}

/// The repo picker's name for a repo: Root for the project's own.
pub fn repo_name(repo: &str) -> String {
    if repo.is_empty() {
        String::from("Root")
    } else {
        repo.rsplit('/').next().unwrap_or(repo).to_string()
    }
}

/// A repo's name in a question: the project's for its own.
pub fn repo_called(app: &AppCtx, repo: &str) -> String {
    if repo.is_empty() { crate::trust::project_name(app) } else { repo_name(repo) }
}

/// One project's git status (`project-git-status`) or CI result (`project-ci-status`), as the services send each
/// while reading them all: which of the two, the project's path, and the value.
pub fn project_status_event(event: &str, payload: &Value) -> Option<(bool, String, Value)> {
    let ci = match event {
        "project-git-status" => false,
        "project-ci-status" => true,
        _ => return None,
    };
    Some((ci, payload["path"].as_str()?.to_string(), payload["status"].clone()))
}

/// Keeps one project's value in a map by path (`status` or `ci`), which starts as `null`.
pub fn set_project_value(map: &mut Value, path: String, value: Value) {
    if !map.is_object() {
        *map = Value::Object(Default::default());
    }
    if let Some(map) = map.as_object_mut() {
        map.insert(path, value);
    }
}

/// Every project's status read for a screen, kept for the projects it has none for yet: each was also sent as it was
/// read, and one sent since is newer than this answer.
pub fn fill_project_values(map: &mut Value, all: Value) {
    if let Value::Object(all) = all {
        for (path, value) in all {
            if map.get(&path).is_none() {
                set_project_value(map, path, value);
            }
        }
    }
}

/// A repo's markers in the picker, as the web one's badges say them: CI, changes, behind, ahead.
pub fn repo_markers(status: &Value, ci: &Value) -> String {
    let mut marks = Vec::new();
    match ci["state"].as_str() {
        Some("running") => marks.push(String::from("CI running")),
        Some("success") => marks.push(String::from("CI passed")),
        Some("failure") => marks.push(String::from("CI failed")),
        _ => {}
    }
    for (key, what) in [
        ("changes", "changed"),
        ("behind", "behind"),
        ("ahead", "ahead"),
    ] {
        if let Some(n) = status[key].as_u64().filter(|n| *n > 0) {
            marks.push(format!("{n} {what}"));
        }
    }
    marks.join(", ")
}

/// A remote's address without the name and token some carry (`https://user:token@host/...`).
pub fn shown_url(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let (host, path) = rest.split_once('/').map_or((rest, ""), |(h, p)| (h, p));
            let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
            if path.is_empty() {
                format!("{scheme}://{host}")
            } else {
                format!("{scheme}://{host}/{path}")
            }
        }
        None => url.to_string(),
    }
}

/// What the remote's state reads as: its badge text and how it's drawn.
pub fn sync_status(remote: &Value) -> (String, Variant) {
    if !remote["hasUpstream"].as_bool().unwrap_or(false) {
        return (
            String::from("No remote tracking branch set. Publish this branch to synchronize."),
            Variant::Error,
        );
    }
    let (ahead, behind) = (
        remote["ahead"].as_u64().unwrap_or(0),
        remote["behind"].as_u64().unwrap_or(0),
    );
    match (ahead, behind) {
        (0, 0) => (String::from("Up to date with remote"), Variant::Success),
        (a, 0) => (ahead_text(a), Variant::Info),
        (0, b) => (
            behind_text(b),
            Variant::Warning,
        ),
        (a, b) => (
            format!("{}, {}", ahead_text(a), behind_text(b)),
            Variant::Warning,
        ),
    }
}

impl Git {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Git {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                let item = match event {
                    "commit-jobs-changed" => Incoming::Jobs(payload.clone()),
                    "git-head-changed" => Incoming::HeadChanged(payload["repo"].as_str().unwrap_or_default().to_string()),
                    // The messages changed by another screen or a plugin (`git.commitMessage`); this screen's own are
                    // what it has
                    "data-changed" if messages_changed(payload) => Incoming::Messages(payload["set"]["_gitCommitMessages"].clone()),
                    _ => return,
                };
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(item);
                }
                wake();
            })
        };
        let media = crate::files::media::Media::new(app.clone(), wake.clone());
        Git {
            full_file: false,
            app,
            inbox,
            ai_inbox: Arc::default(),
            wake,
            listener,
            project: None,
            repos: None,
            repo: None,
            maintenance: maintenance::Maintenance::default(),
            secrets: secrets::Secrets::default(),
            history: history::History::default(),
            release: release::Release::default(),
            tickets: tickets::Tickets::default(),
            repo_status: Value::Null,
            changes: Vec::new(),
            changes_repo: None,
            stats: None,
            filter: String::new(),
            selected: None,
            sides: None,
            diff: None,
            previewed: None,
            found: None,
            remote: None,
            message: String::new(),
            message_changed: None,
            switches_w: 0.0,
            show_changes: false,
            changes_load: 0,
            stats_load: 0,
            remote_load: 0,
            diff_load: 0,
            tab: Tab::Commit,
            jobs: Value::Null,
            started: None,
            note: None,
            confirm: None,
            branch_name: String::new(),
            last_fetch: BTreeMap::new(),
            tabs: tabs::State::default(),
            open_files: false,
            open_line: None,
            diff_press: DiffPress::default(),
            trust: false,
            confirm_env: crate::protect::Confirm::default(),
            env_confirmed: false,
            ci_again: None,
            cards: Vec::new(),
            cards_load: 0,
            cards_answered: 0,
            notes: Vec::new(),
            notes_load: 0,
            kept_message: String::new(),
            navigate: None,
            alerts: Vec::new(),
            render_preview: false,
            drawing: None,
            image: None,
            sites: crate::site_view::Sites::default(),
            media,
            step_to: None,
        }
    }

    pub(super) fn call(
        &self,
        name: &str,
        args: Value,
        then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static,
    ) {
        self.call_into(&self.inbox, name, args, then);
    }

    /// `call` for what AI writes, its answer kept whatever project is open when it comes.
    pub(super) fn call_ai(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        self.call_into(&self.ai_inbox, name, args, then);
    }

    fn call_into(&self, inbox: &Arc<Mutex<Vec<Incoming>>>, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (
            self.app.clone(),
            inbox.clone(),
            self.wake.clone(),
            name.to_string(),
        );
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => {
                    taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await
                }
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    fn wake_after(&self, delay: Duration) {
        let (inbox, wake) = (self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            tokio::time::sleep(delay).await;
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Wake);
            }
            wake();
        });
    }

    /// A value of the open project's data.
    pub(super) fn data(&self, key: &str) -> Value {
        taskproxy::shell_view::project_value(&self.app, key)
            .map(|(_, value)| value)
            .unwrap_or(Value::Null)
    }

    /// Sets values of the open project's data.
    pub(super) fn set_data(&self, values: Value) {
        let Some(project) = self.project.clone() else {
            return;
        };
        self.call(
            "patch_project_data",
            json!({ "id": project, "patch": { "set": values }, "screen": "native-git" }),
            |result| match result {
                Ok(_) => Incoming::Wake,
                Err(err) => Incoming::Done {
                    result: Err(err),
                    reload: Reload::Nothing,
                },
            },
        );
    }

    /// Starts again for the project open now.
    fn load_project(&mut self) {
        let id = taskproxy::shell_view::open_project(&self.app).map(|project| project.id);
        if id == self.project {
            return;
        }
        let (app, wake) = (self.app.clone(), self.wake.clone());
        // (Nothing of the project left goes on playing, and its video's picture is freed)
        let unused = self.media.release();
        // (What AI is still writing for it goes on, to be kept for when it opens again)
        let (ai_inbox, writing, reviewing) = (self.ai_inbox.clone(), std::mem::take(&mut self.tabs.writing), std::mem::take(&mut self.tabs.reviewing));
        *self = Git::new(app, wake);
        self.ai_inbox = ai_inbox;
        (self.tabs.writing, self.tabs.reviewing) = (writing, reviewing);
        self.media.adopt(unused);
        self.project = id;
        if self.project.is_none() {
            return;
        }
        self.tab = self
            .data("_gitTab")
            .as_str()
            .and_then(Tab::of)
            .unwrap_or(Tab::Commit);
        self.read_repos();
    }

    /// Reads the project's repos and the commit queue's jobs.
    fn read_repos(&mut self) {
        self.call("get_git_repos", json!({}), |result| {
            Incoming::Repos(result.map(|list| {
                list.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| r.as_str().map(String::from))
                    .collect()
            }))
        });
        self.call("commit_jobs", json!({}), |result| {
            Incoming::Jobs(result.unwrap_or(Value::Null))
        });
    }

    /// Reads everything shown again (Refresh), keeping what the user did here: what AI is writing goes on, the files
    /// left out of the commit stay out, and what's typed stays. (Started again as for another project, all of it was
    /// lost: 2026-12-15.)
    pub fn refresh(&mut self) {
        let open = taskproxy::shell_view::open_project(&self.app).map(|project| project.id);
        if open != self.project || open.is_none() {
            self.load_project();
            return;
        }
        if self.message_changed.is_some() {
            self.keep_message();
        }
        self.note = None;
        self.last_fetch.clear();
        self.tabs_refresh();
        self.secrets.refresh();
        self.release.refresh();
        self.maintenance.refresh();
        self.tickets.refresh();
        self.read_repos();
    }

    /// Takes what AI finished writing, into its own project and repo, or kept for it while another is open. The window
    /// asks each frame, so it's kept even when this screen isn't shown again before the app closes.
    pub fn take_ai(&mut self) {
        let written = self.ai_inbox.lock().map(|mut inbox| std::mem::take(&mut *inbox)).unwrap_or_default();
        if written.is_empty() {
            return;
        }
        self.load_project();
        for item in written {
            self.receive(item);
        }
    }

    /// Shows `repo`: its message, its changes, its remote and its branches.
    pub fn choose_repo(&mut self, repo: &str) {
        self.repo = Some(repo.to_string());
        taskproxy::shell_view::watch_shown_repo(&self.app, self.listener, Some(repo));
        self.set_data(json!({ "selectedGitRepo": repo }));
        self.message = self.data("_gitCommitMessages")[repo]
            .as_str()
            .unwrap_or_default()
            .to_string();
        self.kept_message = self.message.clone();
        self.message_changed = None;
        self.selected = None;
        self.diff = None;
        self.previewed = None;
        self.sides = None;
        self.history.repo_chosen();
        self.load_changes(BTreeSet::new());
        self.tabs_repo_chosen();
    }

    /// The full paths (`repo/file`) always left out of commits.
    fn ignored(&self) -> Vec<String> {
        self.data("_gitIgnoreFiles")
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f.as_str().map(String::from))
            .collect()
    }

    /// Opens a web address from a preview in the browser, saying in the screen's note when it can't be (2026-12-09:
    /// the failure was dropped, and the link did nothing, as pages say why).
    fn open_link(&mut self, url: &str) {
        self.call("open_url", json!({ "url": url }), |result| match result {
            Ok(_) => Incoming::Wake,
            Err(err) => Incoming::Done { result: Err(err), reload: Reload::Nothing },
        });
    }

    /// Loads the repo's changes again, keeping `excluded` left out.
    pub fn load_changes(&mut self, excluded: BTreeSet<String>) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        self.stats = None;
        let (r, ex) = (repo.clone(), excluded);
        self.changes_load += 1;
        let load = self.changes_load;
        self.call("get_git_changes", json!({ "path": repo }), move |result| {
            Incoming::Changes {
                repo: r,
                load,
                result: result.map(|list| {
                    list.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|l| l.as_str().map(String::from))
                        .collect()
                }),
                excluded: ex,
            }
        });
        let r = repo.clone();
        self.stats_load += 1;
        let load = self.stats_load;
        self.call(
            "get_git_change_stats",
            json!({ "repo": repo }),
            move |result| Incoming::Stats { repo: r, load, result },
        );
        self.load_remote();
        self.fetch_quietly();
        self.call("reload_project_files", json!({}), |_| Incoming::Wake);
    }

    /// Fetches the remote, at most once a minute, and reads its state again after.
    pub(super) fn fetch_quietly(&mut self) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let due = self
            .last_fetch
            .get(&repo)
            .is_none_or(|at| at.elapsed() >= FETCH_EVERY);
        if due {
            self.last_fetch.insert(repo.clone(), Instant::now());
            self.call("git_fetch", json!({ "repo": repo }), |_| Incoming::Done {
                result: Ok(String::new()),
                reload: Reload::Remote,
            });
        }
    }

    fn load_remote(&mut self) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        // (What says the remote or the branch moved says the history did)
        self.history.stale = true;
        let r = repo.clone();
        self.remote_load += 1;
        let load = self.remote_load;
        self.call(
            "get_git_remote_status",
            json!({ "repo": repo }),
            move |result| Incoming::Remote { repo: r, load, result },
        );
        self.call("get_git_repo_status", json!({}), |result| {
            Incoming::RepoStatus(result.unwrap_or(Value::Null))
        });
        self.call("get_git_repo_ci_status", json!({}), |result| {
            Incoming::RepoStatus(json!({ "ci": result.unwrap_or(Value::Null) }))
        });
    }

    fn receive(&mut self, item: Incoming) {
        match item {
            Incoming::Repos(Ok(repos)) => {
                let saved = self.data("selectedGitRepo");
                let saved = saved.as_str().or(saved["value"].as_str()).map(String::from);
                let repo = saved
                    .filter(|r| repos.contains(r))
                    .or_else(|| repos.first().cloned());
                // (Read again by Refresh: the repo shown stays, as it is here)
                let stays = self.repo.as_ref().is_some_and(|r| repos.contains(r));
                self.repos = Some(repos);
                if stays {
                    self.load_changes(self.excluded());
                    self.tabs_read();
                } else if let Some(repo) = repo {
                    self.choose_repo(&repo);
                }
            }
            Incoming::Repos(Err(err)) => {
                self.repos = Some(Vec::new());
                self.note = Some((err, Variant::Error));
            }
            Incoming::RepoStatus(value) => {
                if let Some(ci) = value.get("ci") {
                    self.repo_status["ci"] = ci.clone();
                    // While a run is going, CI is checked again in a minute
                    let running = ci
                        .as_object()
                        .is_some_and(|all| all.values().any(|c| c["state"] == "running"));
                    self.ci_again = running.then(|| Instant::now() + CI_AGAIN);
                    if running {
                        self.wake_after(CI_AGAIN);
                    }
                } else {
                    let ci = self.repo_status["ci"].take();
                    self.repo_status = json!({ "status": value, "ci": ci });
                }
            }
            Incoming::Changes {
                repo,
                load,
                result,
                excluded,
            } => {
                if Some(&repo) != self.repo.as_ref() || load != self.changes_load {
                    return;
                }
                match result {
                    Ok(lines) => {
                        let ignored = self.ignored();
                        // Left out as they are now, when these are the same repo's changes: one the user included or
                        // left out while the list was read counts as chosen last
                        let excluded = if self.changes_repo.as_ref() == Some(&repo) { self.excluded() } else { excluded };
                        self.changes = lines
                            .iter()
                            .filter_map(|line| git_model::parse_change(line))
                            .map(|mut change| {
                                if ignored.contains(&format!("{repo}/{}", change.path)) {
                                    change.include = Inclusion::Ignore;
                                } else if excluded.contains(&change.path) {
                                    change.include = Inclusion::Exclude;
                                }
                                change
                            })
                            .collect();
                        self.changes_repo = Some(repo);
                        // The file chosen stays chosen; gone, the first is
                        let keep = self
                            .selected
                            .clone()
                            .filter(|s| self.changes.iter().any(|c| &c.path == s));
                        match keep.or_else(|| self.changes.first().map(|c| c.path.clone())) {
                            Some(path) => self.select(&path),
                            None => {
                                self.selected = None;
                                self.diff = None;
                                self.previewed = None;
                                self.sides = None;
                            }
                        }
                    }
                    Err(err) => self.note = Some((err, Variant::Error)),
                }
            }
            Incoming::Stats { repo, load, result } => {
                if Some(&repo) != self.repo.as_ref() || load != self.stats_load {
                    return;
                }
                self.stats = Some(result.map(|list| {
                    list.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|s| {
                            Some((
                                s["path"].as_str()?.to_string(),
                                Stats {
                                    additions: s["additions"].as_u64().unwrap_or(0),
                                    deletions: s["deletions"].as_u64().unwrap_or(0),
                                    binary: s["binary"].as_bool().unwrap_or(false),
                                    size: s["size"].as_u64(),
                                    saved_size: s["savedSize"].as_u64(),
                                },
                            ))
                        })
                        .collect()
                }));
            }
            Incoming::Remote { repo, load, result } => {
                if Some(&repo) == self.repo.as_ref() && load == self.remote_load {
                    self.remote = Some(result);
                }
            }
            Incoming::Diff { repo, path, load, sides } => {
                if Some(&repo) == self.repo.as_ref() && Some(&path) == self.selected.as_ref() && load == self.diff_load {
                    self.diff = None;
                    self.previewed = None;
                    self.sides = Some(sides);
                }
            }
            Incoming::Done { result, reload } => {
                match result {
                    Ok(message) if !message.is_empty() => {
                        self.note = Some((message, Variant::Success))
                    }
                    Ok(_) => {}
                    // (A token missing or refused: the Auth tab, to give one)
                    Err(err) if err.contains("Credentials Missing/Invalid") => {
                        self.note = Some((
                            String::from(
                                "Your personal access token (PAT) is missing or invalid. Save one here, then try again.",
                            ),
                            Variant::Warning,
                        ));
                        self.tab = Tab::Auth;
                    }
                    // (The token can't see the repo: the Auth tab too, to give this project one that can)
                    Err(err) if err.starts_with("The Git token can't see this repo") => {
                        self.note = Some((err, Variant::Warning));
                        self.tab = Tab::Auth;
                    }
                    Err(err) => self.note = Some((err, Variant::Error)),
                }
                match reload {
                    Reload::Nothing => {}
                    Reload::Remote => self.load_remote(),
                    // (The files left out stay left out: read again with none, every one was included again after a
                    // revert, delete, stash, pull, sync or branch action, and the next commit took them, 2026-12-09)
                    Reload::Changes => self.load_changes(self.excluded()),
                    Reload::Branches => {
                        self.load_changes(self.excluded());
                        self.load_branches();
                    }
                }
            }
            Incoming::Stashed { repo, message, result } => {
                // (Unless it was changed or another repo chosen meanwhile, the message now belongs to the stash)
                if result.is_ok() && self.repo.as_deref() == Some(repo.as_str()) && self.message.trim() == message {
                    self.message.clear();
                    self.keep_message();
                }
                self.receive(Incoming::Done { result, reload: Reload::Changes });
            }
            // (Another branch or commit checked out, here or elsewhere: a plugin's Create Branch, a terminal)
            Incoming::HeadChanged(repo) => {
                if self.repo.as_ref() == Some(&repo) {
                    self.load_changes(self.excluded());
                    self.load_branches();
                }
            }
            Incoming::Jobs(jobs) => self.set_jobs(jobs),
            Incoming::Image { path, result } => {
                if let Some((shown, preview)) = &mut self.image
                    && *shown == path
                {
                    *preview = Some(match result {
                        Ok(image) => crate::files::preview::Preview::Decoded(image),
                        Err(err) => crate::files::preview::Preview::Failed(err),
                    });
                }
            }
            Incoming::Cards(load, result) => {
                if load == self.cards_load {
                    self.cards_answered = load;
                    let list = result.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
                    self.cards = list
                        .into_iter()
                        .filter(|item| item["card"].is_object())
                        .map(|item| crate::plugin_page::PluginPage::card(self.app.clone(), self.wake.clone(), item["id"].as_str().unwrap_or_default(), item["card"].clone()))
                        .collect();
                }
            }
            Incoming::Notes(load, result) => {
                if load == self.notes_load {
                    let answer = result.unwrap_or_default();
                    let input = answer["input"].as_object().cloned().unwrap_or_default();
                    self.notes = answer["notes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|item| item["card"].is_object())
                        .map(|item| {
                            let mut notes = crate::plugin_page::PluginPage::card(self.app.clone(), self.wake.clone(), item["id"].as_str().unwrap_or_default(), item["card"].clone());
                            // (Its actions go to the plugin as from `gitFileNotes`, with what it was asked about)
                            notes.page = String::from("gitFileNotes");
                            notes.params = input.clone();
                            notes
                        })
                        .collect();
                }
            }
            Incoming::Messages(messages) => {
                let Some(repo) = self.repo.clone() else { return };
                let theirs = messages[repo.as_str()].as_str().unwrap_or_default().to_string();
                let merged = git_model::merge_message(&self.message, &self.kept_message, &theirs);
                self.kept_message = theirs.clone();
                if merged != self.message {
                    self.message = merged;
                }
                // What's typed here, with what came in added, is kept once typing pauses
                if self.message != theirs && self.message_changed.is_none() {
                    self.message_changed = Some(Instant::now());
                    self.wake_after(MESSAGE_DELAY);
                }
            }
            Incoming::Enqueued(Err(err)) => self.note = Some((err, Variant::Error)),
            Incoming::Enqueued(Ok(_)) => {}
            Incoming::Cancelled(result) => {
                self.note = Some(match result {
                    Ok(Value::Bool(false)) => (
                        String::from(
                            "That commit was already being made or had finished, so there was nothing to cancel.",
                        ),
                        Variant::Info,
                    ),
                    Ok(_) => (
                        String::from(
                            "The commit was cancelled, so nothing will be committed.",
                        ),
                        Variant::Info,
                    ),
                    Err(err) => (err, Variant::Error),
                });
            }
            Incoming::Tab(item) => self.receive_tab(item),
            Incoming::Trusted(Ok(_)) => self.commit(),
            Incoming::Trusted(Err(err)) => self.note = Some((err, Variant::Error)),
            Incoming::Wake => {}
        }
    }

    /// The commit queue's jobs changed: an older answer than what's shown is passed over, and a job of this
    /// project that just ended says how, and reloads the changes when it committed.
    fn set_jobs(&mut self, jobs: Value) {
        if jobs["rev"].as_u64() < self.jobs["rev"].as_u64() {
            return;
        }
        let ended: Vec<Value> = jobs["finished"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|job| {
                let id = &job["id"];
                self.jobs["active"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|j| &j["id"] == id))
            })
            .cloned()
            .collect();
        let project_path = taskproxy::shell_view::open_project_path(&self.app);
        // A job of the repo shown that just went on to its script: Terminals shows it
        let was_script = |id: &Value| self.jobs["active"].as_array().is_some_and(|a| a.iter().any(|j| &j["id"] == id && j["state"] == "script"));
        let scripted = jobs["active"].as_array().into_iter().flatten().find(|job| {
            job["state"] == "script"
                && !was_script(&job["id"])
                && job["projectPath"].as_str() == project_path.as_deref()
                && job["repo"].as_str() == self.repo.as_deref()
        });
        if let Some(job) = scripted {
            self.started = Some((taskproxy::shell_view::BEFORE_COMMIT_TERMINAL.to_string(), job["projectId"].as_str().unwrap_or_default().to_string()));
        }
        self.jobs = jobs;
        for job in ended {
            if job["projectPath"].as_str() != project_path.as_deref() {
                continue;
            }
            let outcome = &job["outcome"];
            if outcome["state"] == "cancelled" {
                continue;
            }
            let variant = match outcome["theme"].as_str() {
                Some("success") => Variant::Success,
                Some("danger") => Variant::Error,
                Some("warning") => Variant::Warning,
                _ => Variant::Info,
            };
            self.note = Some((
                outcome["text"].as_str().unwrap_or_default().to_string(),
                variant,
            ));
            // Stopped for secrets: the Secrets tab shows them, to deal with each
            if let Some(findings) = job["findings"].as_array().filter(|f| !f.is_empty())
                && job["repo"].as_str() == self.repo.as_deref()
            {
                self.secrets.stopped(job["repo"].as_str().unwrap_or_default(), findings.clone());
                self.tab = Tab::Secrets;
                self.set_data(json!({ "_gitTab": self.tab.id() }));
            }
            if job["committed"].as_bool().unwrap_or(false) {
                // The message sent is cleared, unless it was changed since
                let repo = job["repo"].as_str().unwrap_or_default();
                if self.repo.as_deref() == Some(repo)
                    && self.message.trim() == job["message"].as_str().unwrap_or_default().trim()
                {
                    self.message.clear();
                    self.keep_message();
                }
            }
            if job["repo"].as_str() == self.repo.as_deref() {
                self.load_changes(self.excluded());
            }
        }
    }

    /// The files the next commit takes, as the list shows them (a folder's files are the commit's to find).
    pub fn included(&self) -> Vec<String> {
        self.changes.iter().filter(|c| c.include == Inclusion::Include).map(|c| c.path.clone()).collect()
    }

    /// The files shown left out of this commit.
    fn excluded(&self) -> BTreeSet<String> {
        self.changes
            .iter()
            .filter(|c| c.include == Inclusion::Exclude)
            .map(|c| c.path.clone())
            .collect()
    }

    /// The active job of this project and repo, when there is one.
    pub fn job(&self) -> Option<&Value> {
        let path = taskproxy::shell_view::open_project(&self.app)?.path;
        self.jobs["active"].as_array()?.iter().find(|job| {
            job["projectPath"].as_str() == Some(path.as_str())
                && job["repo"].as_str() == self.repo.as_deref()
        })
    }

    /// Keeps the message in the project's data, by repo.
    pub fn keep_message(&mut self) {
        self.tabs.instructions.flush();
        self.message_changed = None;
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let mut messages = self
            .data("_gitCommitMessages")
            .as_object()
            .cloned()
            .unwrap_or_default();
        if self.message.is_empty() {
            messages.remove(&repo);
        } else {
            messages.insert(repo, Value::String(self.message.clone()));
        }
        self.kept_message = self.message.clone();
        self.set_data(json!({ "_gitCommitMessages": messages }));
    }

    /// Chooses a changed file and reads its two sides.
    pub fn select(&mut self, path: &str) {
        let same = self.selected.as_deref() == Some(path);
        self.selected = Some(path.to_string());
        // (A sound or video plays only while its file shows)
        if !same {
            self.media.stop();
        }
        self.diff = None;
        self.previewed = None;
        self.sides = None;
        self.diff_load += 1;
        let load = self.diff_load;
        // (A file shown again, as after a refresh, keeps its notes while they're read again)
        if !same {
            self.notes.clear();
        }
        self.load_notes();
        let (Some(repo), Some(change)) = (
            self.repo.clone(),
            self.changes.iter().find(|c| c.path == path).cloned(),
        ) else {
            return;
        };
        // (A folder has no diff)
        if path.ends_with('/') {
            self.diff = None;
            self.previewed = None;
            self.sides = Some(Err(String::from(
                "A folder: choose a file in it to see its changes.",
            )));
            return;
        }
        let full = if repo.is_empty() {
            path.to_string()
        } else {
            format!("{repo}/{path}")
        };
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        let path = path.to_string();
        taskproxy::app::spawn(async move {
            let ask = |name: &'static str, args: Value| {
                let app = app.clone();
                async move {
                    match Args::new(args) {
                        Ok(args) => {
                            taskproxy::commands::from_window(&app, crate::host::WINDOW, name, args)
                                .await
                        }
                        Err(err) => Err(err),
                    }
                }
            };
            let diff = if change.kind == ChangeKind::Add {
                Ok(Value::String(String::new()))
            } else {
                ask("get_git_file_diff", json!({ "repo": repo, "file": path })).await
            };
            let text = if change.kind == ChangeKind::Delete {
                None
            } else {
                ask("get_project_file", json!({ "filePath": full }))
                    .await
                    .ok()
            };
            let sides = match (diff, &text) {
                (Err(err), _) => Err(err),
                // (Not text: a binary file, or one too large)
                (Ok(_), None) if change.kind != ChangeKind::Delete => Err(String::from(
                    "This file isn't text, so its changes can't be shown here. Open it in Files to see it.",
                )),
                (Ok(diff), text) => Ok(git_model::sides(
                    change.kind,
                    diff.as_str().unwrap_or_default(),
                    text.as_ref().and_then(Value::as_str),
                )),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Diff { repo, path, load, sides });
            }
            wake();
        });
    }

    /// Sets whether a file goes in the commit; Ignore is kept in the project's data.
    pub fn set_include(&mut self, path: &str, include: Inclusion) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let Some(change) = self.changes.iter_mut().find(|c| c.path == path) else {
            return;
        };
        let was = change.include;
        change.include = include;
        if (was == Inclusion::Ignore) != (include == Inclusion::Ignore) {
            let full = format!("{repo}/{path}");
            let mut ignored = self.ignored();
            ignored.retain(|f| *f != full);
            if include == Inclusion::Ignore {
                ignored.push(full);
            }
            self.set_data(json!({ "_gitIgnoreFiles": ignored }));
        }
    }

    /// The changes the filter shows, as indexes.
    pub fn shown(&self) -> Vec<usize> {
        let filter = self.filter.to_lowercase();
        (0..self.changes.len())
            .filter(|&i| filter.is_empty() || self.changes[i].path.to_lowercase().contains(&filter))
            .collect()
    }

    /// Why Commit can't be pressed now, when it can't.
    pub fn commit_blocked(&self) -> Option<&'static str> {
        if self.repo.is_none() {
            Some("No repo is set")
        } else if self.changes_repo != self.repo {
            Some("The changes are still loading")
        } else if self.message.trim().is_empty() {
            Some("Write a commit message to commit")
        } else if !self.changes.iter().any(|c| c.include == Inclusion::Include) {
            Some("Include at least one file to commit")
        } else {
            None
        }
    }

    /// Sends the commit to Rust's queue, after Run Before Commit's checks.
    pub fn commit(&mut self) {
        if let Some(why) = self.commit_blocked() {
            self.note = Some((format!("{why}."), Variant::Warning));
            return;
        }
        if self.job().is_some() {
            return;
        }
        let Some(project) = taskproxy::shell_view::open_project(&self.app) else {
            return;
        };
        let repo = self.repo.clone().unwrap_or_default();
        let Some(script) = self.before_commit_script() else {
            return;
        };
        // Run Before Commit in a protected environment: asked first
        if !script.is_null() && !self.env_confirmed && self.confirm_env.check(&self.app, ()).is_none() {
            return;
        }
        let files: Vec<&str> = self
            .changes
            .iter()
            .filter(|c| c.include == Inclusion::Include)
            .map(|c| c.path.as_str())
            .collect();
        let app_bool = |key: &str| {
            taskproxy::shell_view::app_value(&self.app, key)
                .as_bool()
                .unwrap_or(false)
        };
        let args = json!({
            "project": project.path,
            "repo": repo,
            "message": self.message.trim(),
            "files": files,
            "excluded": self.excluded(),
            "ignored": self.ignored(),
            "syncAfter": app_bool("app-git-autosync"),
            "script": script,
            "queue": app_bool("app-git-queue"),
            "tickets": self.tickets.for_commit(),
            "confirmed": self.env_confirmed,
        });
        self.note = None;
        // (Sent with this commit: the next starts with none)
        self.tickets.chosen.clear();
        self.call("commit_enqueue", args, Incoming::Enqueued);
    }

    /// Trusts the open project to run its scripts, then commits. Added to the trusted projects by the services, as
    /// they are when it lands (2026-12-09: the whole list as this screen last saw it was sent, dropping a project
    /// trusted meanwhile).
    fn trust_project(&mut self) {
        let Some(project) = taskproxy::shell_view::open_project(&self.app) else {
            return;
        };
        self.call("trust_project", json!({ "path": project.path, "screen": "native-git" }), Incoming::Trusted);
    }

    /// Cancels this repo's job: out of the queue, or its script stopped.
    pub fn cancel_job(&mut self, id: &str) {
        self.call("commit_cancel", json!({ "id": id }), Incoming::Cancelled);
    }

    /// Sets an app value (`app-git-queue`, `app-git-autosync`).
    fn set_app(&self, key: &str, value: Value) {
        self.call(
            "patch_app_data",
            json!({ "patch": { "set": { key: value } }, "screen": "native-git" }),
            |result| match result {
                Ok(_) => Incoming::Wake,
                Err(err) => Incoming::Done {
                    result: Err(err),
                    reload: Reload::Nothing,
                },
            },
        );
    }

    /// Runs a git action on the repo, then loads again what it changed.
    pub fn action(&mut self, command: &str, extra: Value, reload: Reload) {
        let Some(repo) = self.repo.clone() else {
            self.note = Some((String::from("No repo is set!"), Variant::Error));
            return;
        };
        let mut args = json!({ "repo": repo });
        if let (Some(args), Some(extra)) = (args.as_object_mut(), extra.as_object()) {
            args.extend(extra.clone());
        }
        self.note = None;
        self.call(command, args, move |result| Incoming::Done {
            result: result.map(|v| v.as_str().unwrap_or_default().to_string()),
            reload,
        });
    }

    /// Stashes the repo's changes under the commit message, which is cleared only once they're stashed (2026-12-09:
    /// it was cleared and kept cleared first, so a stash that failed, as with only untracked files, lost it).
    fn stash(&mut self) {
        let Some(repo) = self.repo.clone() else {
            self.note = Some((String::from("No repo is set!"), Variant::Error));
            return;
        };
        let message = self.message.trim().to_string();
        self.note = None;
        let args = json!({ "repo": repo, "message": message });
        self.call("git_stash", args, move |result| Incoming::Stashed {
            repo,
            message,
            result: result.map(|v| v.as_str().unwrap_or_default().to_string()),
        });
    }

    /// A confirmed action, run.
    fn confirmed(&mut self, what: Confirm) {
        match what {
            Confirm::RevertAll => {
                let repo = self.repo.clone().unwrap_or_default();
                let prefix = format!("{repo}/");
                let kept: Vec<String> = self
                    .ignored()
                    .iter()
                    .filter_map(|f| f.strip_prefix(&prefix).map(String::from))
                    .collect();
                self.action("git_restore_all", json!({ "kept": kept }), Reload::Changes);
            }
            Confirm::ForcePull => self.action("git_pull_overwrite", json!({}), Reload::Changes),
            Confirm::RevertFile(file) => {
                self.action("git_restore_file", json!({ "file": file }), Reload::Changes)
            }
            Confirm::DeleteFile(file) => {
                self.action("git_delete_file", json!({ "file": file }), Reload::Changes)
            }
            other => self.confirmed_tab(other),
        }
    }

    /// The screen, filling `ui`'s region.
    pub fn ui(&mut self, ui: &mut Ui) {
        self.load_project();
        self.take_ai();
        self.media.free_unused(ui);
        let incoming = self
            .inbox
            .lock()
            .map(|mut inbox| std::mem::take(&mut *inbox))
            .unwrap_or_default();
        for item in incoming {
            self.receive(item);
        }
        if self.ci_again.is_some_and(|at| Instant::now() >= at) {
            self.ci_again = None;
            self.call("get_git_repo_ci_status", json!({}), |result| {
                Incoming::RepoStatus(json!({ "ci": result.unwrap_or(Value::Null) }))
            });
        }
        if self
            .message_changed
            .is_some_and(|at| at.elapsed() >= MESSAGE_DELAY)
        {
            self.keep_message();
        }
        self.header_ui(ui);
        if self.project.is_none() {
            crate::layout::empty_state(ui, "No project open", "Open a project to commit, sync, branch and review its repos here. Git Across Repos works on many projects at once.", None);
            return;
        }
        self.top_ui(ui);
        gap(ui);
        self.status_ui(ui);
        gap(ui);
        self.cards_ui(ui);
        if let Some((note, variant)) = self.note.clone() {
            let variant = match variant {
                Variant::Success => "success",
                Variant::Error => "danger",
                Variant::Warning => "warning",
                _ => "info",
            };
            if crate::widgets::alert(ui, &note, variant, true) {
                self.note = None;
            }
        }
        self.confirm_ui(ui);
        let tabs = self.tabs_shown();
        let names: Vec<String> = tabs.iter().map(|tab| self.tab_name(*tab)).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut at = tabs.iter().position(|tab| *tab == self.tab).unwrap_or(0);
        if ui.tabs(&mut at, &names).changed() {
            self.tab = tabs[at];
            self.set_data(json!({ "_gitTab": self.tab.id() }));
            self.tab_opened();
        }
        // (Under the tabs, the rest of the page: the shell scrolls the page to it in a short window, so the header, the
        // status and the cards above never leave it no room)
        crate::layout::fill_rest(ui, crate::layout::PAGE_FILL_LEAST, |ui| self.tab_area_ui(ui));
    }

    /// The tab chosen, in the room under the tabs.
    fn tab_area_ui(&mut self, ui: &mut Ui) {
        if self.tab == Tab::Commit {
            self.commit_ui(ui);
            return;
        }
        if self.tab == Tab::History {
            let Some(repo) = self.repo.clone() else {
                ui.weak(if self.repos.is_none() { "Reading…" } else { "This project has no git repository." });
                return;
            };
            let remote = self.remote.as_ref().and_then(|r| r.as_ref().ok()).cloned().unwrap_or(Value::Null);
            let (app, wake) = (self.app.clone(), self.wake.clone());
            match self.history.ui(ui, &app, &wake, &repo, &remote, &mut self.sites) {
                Some(history::Link::Web(url)) => self.open_link(&url),
                Some(history::Link::File(file)) => self.open_in_files(&file),
                None => {}
            }
            return;
        }
        // The other tabs keep Web UI's padding from the page's right edge, so their last button isn't against it
        let start = ui.cursor();
        let edge = ui.max_rect().max;
        let inner = Rect::from_min_max(start, vec2((edge.x - crate::widgets::PADDING).max(start.x), edge.y));
        let used = {
            let mut child = ui.child_ui(inner, Direction::Vertical);
            // (Scrolled when taller than the room under the tabs, so nothing is cut off at the window's bottom; Review
            // scrolls its report itself)
            let tab = self.tab;
            let mut draw = |child: &mut Ui| match tab {
                Tab::Queue => self.queue_ui(child),
                Tab::Maintenance => {
                    let repo = self.repo.clone().unwrap_or_default();
                    let (app, wake) = (self.app.clone(), self.wake.clone());
                    self.maintenance.branch = self.branch_now();
                    self.maintenance.ui(child, &app, &wake, &repo);
                    if std::mem::take(&mut self.maintenance.rewritten) {
                        self.refresh();
                    }
                }
                Tab::Secrets => {
                    let repo = self.repo.clone().unwrap_or_default();
                    let (app, wake) = (self.app.clone(), self.wake.clone());
                    let files = self.included();
                    self.secrets.ui(child, &app, &wake, &repo, &files);
                    for file in std::mem::take(&mut self.secrets.leave_out) {
                        self.set_include(&file, Inclusion::Ignore);
                    }
                    if std::mem::take(&mut self.secrets.changed) {
                        self.load_changes(self.excluded());
                    }
                }
                Tab::Release => {
                    let repo = self.repo.clone().unwrap_or_default();
                    let (app, wake) = (self.app.clone(), self.wake.clone());
                    self.release.ui(child, &app, &wake, &repo);
                }
                tab => self.tab_ui(child, tab),
            };
            if tab == Tab::Review {
                draw(&mut child);
            } else {
                crate::layout::scroll_clear_of_help(&mut child, ("git-tab", tab.id()), f32::INFINITY, draw);
            }
            child.used_rect()
        };
        if used.height() > 0.0 {
            ui.reserve(Rect::from_min_max(start, vec2(edge.x, used.max.y)));
        }
    }

    /// "Git Controller" with its links at the right: the repo chosen opened in GitKraken or the project in VS Code (for
    /// a team that uses them, on this computer only), and Git Across Repos (the same pull, branch, commit, push or
    /// script in many projects at once).
    fn header_ui(&mut self, ui: &mut Ui) {
        use crate::widgets::Action;
        let tools = self.project.is_some() && !crate::remote_screens::is_remote();
        let mut actions = Vec::new();
        if tools {
            actions.push(Action::icon("Open in GitKraken", "git", "secondary"));
            actions.push(Action::icon("Open in VS Code", "code", "secondary"));
        }
        actions.push(Action::icon("Git Across Repos", "layers", "info"));
        let pressed = crate::layout::screen_header(ui, "Git Controller", Some("Commit, sync, branch and review this project's repos."), &actions);
        let across = pressed.last().expect("Git Across Repos");
        ui.tooltip(across, "Pull, branch, commit, push and run scripts in many projects at once");
        if across.clicked() {
            self.navigate = Some(String::from("/repos"));
        }
        if !tools {
            return;
        }
        let repo = self.repo.clone().unwrap_or_default();
        for (at, tool) in ["gitkraken", "vscode"].into_iter().enumerate() {
            if pressed[at].clicked() {
                let args = if tool == "gitkraken" { json!({ "tool": tool, "repo": repo }) } else { json!({ "tool": tool }) };
                self.call("open_in_tool", args, |result| Incoming::Done { result: result.map(|_| String::new()), reload: Reload::Nothing });
            }
        }
    }

    fn tab_name(&self, tab: Tab) -> String {
        match tab {
            Tab::Commit => String::from("Commit"),
            Tab::History => match self.remote.as_ref().and_then(|r| r.as_ref().ok()).and_then(|r| r["behind"].as_u64()) {
                None | Some(0) => String::from("History"),
                Some(n) => format!("History ({n} incoming)"),
            },
            Tab::Review => String::from("Review"),
            Tab::Branches => String::from("Branches"),
            Tab::Ignore => String::from("Ignore"),
            Tab::Auth => String::from("Auth"),
            Tab::Maintenance => String::from("Maintenance"),
            Tab::Release => String::from("Release"),
            Tab::Secrets => match self.secrets.count(self.repo.as_deref().unwrap_or_default()) {
                0 => String::from("Secrets"),
                n => format!("Secrets ({n})"),
            },
            Tab::Queue => match self.jobs["active"].as_array().map_or(0, Vec::len) {
                0 => String::from("Queue"),
                n => format!("Queue ({n})"),
            },
        }
    }

    /// The toolbar: "Repo" and the repo picker at the left, Refresh, Stash, Pop Stash and Revert All at the right
    /// (Revert All, which asks first, last); the buttons go under the picker, still at the right, when the row is too
    /// narrow for both, so nothing runs past the page's edge.
    fn top_ui(&mut self, ui: &mut Ui) {
        use crate::widgets::Action;
        let pending = !self.changes.is_empty();
        let actions = [
            Action::icon("Refresh", "refresh", "info"),
            Action::new("Stash", "warning").enabled(pending),
            Action::new("Pop Stash", "secondary"),
            Action::icon("Revert All", "undo", "danger").enabled(pending),
        ];
        let gap = ui.theme().item_spacing.x;
        let actions_w = actions.iter().map(|a| a.width(ui) + gap).sum::<f32>();
        let ((), pressed) = crate::layout::toolbar(
            ui,
            |ui| {
                crate::widgets::row_label(ui, "Repo");
                // The picker takes what the buttons leave, or the whole row when that's too little
                let room = ui.available_width();
                let width = if room - actions_w >= REPO_MIN_W { room - actions_w - PAD } else { room };
                let width = width.min(REPO_MOST_W);
                let start = ui.cursor();
                let used = {
                    let mut m = ui.child_ui(Rect::from_min_size(start, vec2(width, 1e5)), Direction::Vertical);
                    self.repo_picker_ui(&mut m);
                    m.used_rect()
                };
                ui.allocate(vec2(width, used.height().max(ui.theme().row_height)));
            },
            &actions,
        );
        if pressed[0].clicked() {
            self.refresh();
        }
        if pressed[1].clicked() {
            self.stash();
        }
        if pressed[2].clicked() {
            self.action("git_stash_pop", json!({}), Reload::Changes);
        }
        ui.tooltip(&pressed[3], "Discard every uncommitted change in this repo (asked first)");
        if pressed[3].clicked() {
            self.confirm = Some(Confirm::RevertAll);
        }
    }

    /// The project's repos, each with its git status as badges, as the web picker's.
    fn repo_picker_ui(&mut self, m: &mut Ui) {
        if let Some(repos) = self.repos.clone().filter(|r| !r.is_empty()) {
            let labels: Vec<String> = repos.iter().map(|repo| repo_name(repo)).collect();
            let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
            let titles: Vec<&str> = repos.iter().map(|repo| if repo.is_empty() { "The project folder" } else { repo.as_str() }).collect();
            let mut at = self.repo.as_ref().and_then(|r| repos.iter().position(|x| x == r)).unwrap_or(0);
            let status = self.repo_status.clone();
            let look = fabric_ui::TileSelect { titles: Some(&titles), ..Default::default() };
            let r = m.tile_select_with("", &mut at, &labels, look, |ui, i, part, row| match (part, repos.get(i)) {
                (fabric_ui::TilePart::Badge, Some(repo)) => crate::widgets::git_markers(ui, &status["status"][repo.as_str()], &status["ci"][repo.as_str()], row),
                _ => 0.0,
            });
            let said = repos.get(at).map(|repo| repo_markers(&status["status"][repo.as_str()], &status["ci"][repo.as_str()])).unwrap_or_default();
            m.access(&r, fabric_ui::Role::ComboBox, "Repo").description = (!said.is_empty()).then_some(said);
            m.tooltip(&r, "Repos");
            if r.changed() {
                let repo = repos[at].clone();
                self.choose_repo(&repo);
            }
        } else if self.repos.is_some() {
            m.weak("This project has no git repos.");
        } else {
            m.weak("Reading the repos…");
        }
    }

    /// Reads the plugins' cards about the current branch again.
    pub(super) fn load_cards(&mut self) {
        self.cards_load += 1;
        let load = self.cards_load;
        self.call("plugin_branch_info", json!({}), move |result| Incoming::Cards(load, result));
    }

    /// Reads the plugins' notes about the file shown again; an answer for another file, or an older one, is dropped.
    pub(super) fn load_notes(&mut self) {
        self.notes_load += 1;
        let (Some(repo), Some(path)) = (self.repo.clone(), self.selected.clone().filter(|p| !p.ends_with('/'))) else {
            self.notes.clear();
            return;
        };
        let load = self.notes_load;
        self.call("plugin_file_notes", json!({ "repo": repo, "path": path }), move |result| Incoming::Notes(load, result));
    }

    /// The plugins' notes about the file shown, each a card as the branch cards are.
    fn notes_ui(&mut self, ui: &mut Ui) {
        let mut again = false;
        for (i, notes) in self.notes.iter_mut().enumerate() {
            let (asks, refresh) = ui.push_id(("plugin-file-notes", i), |ui| notes.card_ui(ui));
            again |= refresh;
            self.alerts.extend(asks.alerts);
            if asks.navigate.is_some() {
                self.navigate = asks.navigate;
            }
            gap(ui);
        }
        if again {
            self.load_notes();
        }
    }

    fn cards_ui(&mut self, ui: &mut Ui) {
        let mut again = false;
        for (i, card) in self.cards.iter_mut().enumerate() {
            let (asks, refresh) = ui.push_id(("plugin-branch-card", i), |ui| card.card_ui(ui));
            again |= refresh;
            self.alerts.extend(asks.alerts);
            if asks.navigate.is_some() {
                self.navigate = asks.navigate;
            }
            gap(ui);
        }
        if again {
            self.load_cards();
        }
    }

    /// The remote's address, branch and state, what's changed, and the sync actions, in a box as the web one's.
    fn status_ui(&mut self, ui: &mut Ui) {
        let edge = crate::widgets::color(ui, "info").unwrap_or(ui.theme().accent);
        let start = ui.cursor();
        let width = ui.available_width();
        // As the web box: its padding all round, the two lines of status on the left and the sync buttons on the
        // right beside them, or under them when the box is too narrow for both
        let inner = Rect::from_min_max(start + vec2(PAD, PAD), vec2(start.x + width - PAD, ui.max_rect().max.y));
        let sync_w = sync_width(ui);
        let beside = inner.width() >= sync_w * 2.0 + PAD;
        let lines_rect = if beside { Rect::from_min_max(inner.min, vec2(inner.max.x - sync_w - PAD, inner.max.y)) } else { inner };
        let mut b = ui.child_ui(lines_rect, Direction::Vertical);
        // (Lines 0.25rem apart, as the web one's)
        let spacing = b.theme().item_spacing.y;
        b.ctx().theme.item_spacing.y = 4.0;
        self.status_lines_ui(&mut b);
        b.ctx().theme.item_spacing.y = spacing;
        let lines = b.used_rect();
        drop(b);
        let buttons_top = if beside { lines.center().y - ui.theme().row_height / 2.0 } else { lines.max.y + PAD };
        let buttons = Rect::from_min_max(vec2(inner.min.x, buttons_top), vec2(inner.max.x, inner.max.y));
        let mut s = ui.child_ui(buttons, Direction::Horizontal { wrap: true });
        s.add_space((s.available_width() - sync_w).max(0.0));
        self.sync_buttons_ui(&mut s);
        let used = s.used_rect();
        drop(s);
        let bottom = lines.max.y.max(used.max.y) + PAD;
        let frame = Rect::from_min_max(start, vec2(start.x + width, bottom));
        ui.paint_stroke(frame, edge, 4.0, 1.0);
        ui.reserve(frame);
    }

    /// The remote's address, branch and state; then the files and lines to commit.
    fn status_lines_ui(&mut self, b: &mut Ui) {
        // (Its parts 1.5rem apart, as the web one's)
        b.horizontal_wrapped(|ui| {
            match &self.remote {
                None => {
                    ui.weak("Checking remote sync status...");
                }
                Some(Err(_)) => {
                    crate::widgets::badge(ui, "Failed to retrieve remote status.", "danger");
                }
                Some(Ok(remote)) => {
                    let url = remote["remoteUrl"].as_str().unwrap_or_default();
                    crate::widgets::term(ui, "Remote URL:", &if url.is_empty() { String::from("No origin defined") } else { shown_url(url) });
                    ui.add_space(TERM_GAP);
                    if let Some(branch) = remote["branch"].as_str().filter(|b| !b.is_empty()) {
                        crate::widgets::term(ui, "Branch:", branch);
                        ui.add_space(TERM_GAP);
                    }
                    let branch = remote["upstreamName"].as_str().filter(|b| !b.is_empty()).unwrap_or("None");
                    crate::widgets::term(ui, "Tracking Branch:", branch);
                    ui.add_space(TERM_GAP);
                    // (The status and its badges wrap together, as the web one's span)
                    let badges: Vec<String> = if !remote["hasUpstream"].as_bool().unwrap_or(false) {
                        vec![sync_status(remote).0]
                    } else {
                        let (ahead, behind) = (remote["ahead"].as_u64().unwrap_or(0), remote["behind"].as_u64().unwrap_or(0));
                        let mut b = Vec::new();
                        if ahead == 0 && behind == 0 {
                            b.push(String::from("Up to date with remote"));
                        }
                        if ahead > 0 {
                            b.push(ahead_text(ahead));
                        }
                        if behind > 0 {
                            b.push(behind_text(behind));
                        }
                        b
                    };
                    let size = ui.theme().text_size;
                    let spacing = ui.theme().item_spacing.x;
                    let need = std::iter::once("Sync Status:".to_string()).chain(badges).map(|s| ui.layout_text(&s, size, None).size.x + 10.0 + spacing).sum::<f32>();
                    if ui.available_width() < need {
                        let rest = ui.available_width();
                        ui.allocate(vec2(rest, 0.0));
                    }
                    crate::widgets::term(ui, "Sync Status:", "");
                    if !remote["hasUpstream"].as_bool().unwrap_or(false) {
                        crate::widgets::badge(ui, &sync_status(remote).0, "danger");
                    } else {
                        let (ahead, behind) = (remote["ahead"].as_u64().unwrap_or(0), remote["behind"].as_u64().unwrap_or(0));
                        if ahead == 0 && behind == 0 {
                            crate::widgets::badge(ui, "Up to date with remote", "success");
                        }
                        if ahead > 0 {
                            crate::widgets::badge(ui, &ahead_text(ahead), "info");
                        }
                        if behind > 0 {
                            crate::widgets::badge(ui, &behind_text(behind), "warning");
                        }
                    }
                }
            }
        });
        b.horizontal_wrapped(|ui| {
            let included = self.changes.iter().filter(|c| c.include == Inclusion::Include).count();
            let files = if self.changes.is_empty() { String::from("No changes") } else { format!("{included} of {}", self.changes.len()) };
            let r = crate::widgets::term(ui, "Files to Commit:", &files);
            // (Read as one line, as the web one's)
            ui.access(&r, fabric_ui::Role::Label, &format!("Files to Commit: {files}"));
            ui.add_space(TERM_GAP);
            crate::widgets::term(ui, "Lines Changed:", "");
            match &self.stats {
                None => {
                    ui.weak("Counting");
                }
                Some(Err(_)) => {
                    ui.weak("Unavailable");
                }
                Some(Ok(stats)) => {
                    let (mut adds, mut dels, mut binary) = (0, 0, 0);
                    for change in self.changes.iter().filter(|c| c.include == Inclusion::Include) {
                        if let Some(s) = stats.get(&change.path) {
                            if s.binary {
                                binary += 1;
                            } else {
                                adds += s.additions;
                                dels += s.deletions;
                            }
                        }
                    }
                    crate::widgets::badge(ui, &format!("+{adds}"), "success");
                    crate::widgets::badge(ui, &format!("-{dels}"), "danger");
                    if binary > 0 {
                        ui.weak(&format!("({binary} binary {} not counted)", if binary == 1 { "file" } else { "files" }));
                    }
                }
            }
        });
    }

    /// Fetch, Pull, Force Pull, Push and Sync.
    fn sync_buttons_ui(&mut self, ui: &mut Ui) {
        if crate::widgets::button(ui, "Fetch", "info").clicked() {
            self.action("git_fetch", json!({}), Reload::Remote);
        }
        if crate::widgets::button(ui, "Pull", "tertiary").clicked() {
            self.action("git_pull", json!({}), Reload::Changes);
        }
        let r = crate::widgets::button(ui, "Force Pull", "danger");
        ui.tooltip(&r, "Pull and overwrite local changes");
        if r.clicked() {
            self.confirm = Some(Confirm::ForcePull);
        }
        if crate::widgets::button(ui, "Push", "secondary").clicked() {
            self.action("git_push", json!({}), Reload::Remote);
        }
        if crate::widgets::button(ui, "Sync", "success").clicked() {
            self.action("git_sync", json!({}), Reload::Changes);
        }
    }

    /// What's being confirmed, with Cancel on the left and the action on the right.
    /// The branch checked out, as last read.
    fn branch_now(&self) -> Option<String> {
        self.remote.as_ref()?.as_ref().ok()?["branch"].as_str().filter(|b| !b.is_empty()).map(String::from)
    }

    fn confirm_ui(&mut self, ui: &mut Ui) {
        let Some(what) = self.confirm.clone() else {
            return;
        };
        // (Named, so what's about to change is seen: 2026-12-28, they said "this repository" and "the current branch")
        let repo = repo_called(&self.app, self.repo.as_deref().unwrap_or_default());
        let branch = self.branch_now();
        let (question, warning, action) = match &what {
            Confirm::RevertAll => (
                match &branch {
                    Some(branch) => format!("Discard all uncommitted changes in {repo}, on {branch}?"),
                    None => format!("Discard all uncommitted changes in {repo}?"),
                },
                String::from("This can't be undone. Every changed tracked file and every new file is reverted or deleted. Files you always leave out of commits, and other repositories inside this one, are kept."),
                "Revert All",
            ),
            Confirm::ForcePull => (
                match &branch {
                    Some(branch) => format!("Pull {branch} in {repo} and overwrite all of its local changes?"),
                    None => format!("Pull {repo} and overwrite all of its local changes?"),
                },
                force_pull_warning(self.remote.as_ref().and_then(|r| r.as_ref().ok())),
                "Overwrite",
            ),
            Confirm::RevertFile(file) => (
                format!("Discard all uncommitted changes in {file}?"),
                String::from("This can't be undone."),
                "Revert",
            ),
            Confirm::DeleteFile(file) => (
                format!("Permanently delete {file}?"),
                String::from("This can't be undone."),
                "Delete",
            ),
            other => match self.confirm_text(other) {
                Some((question, warning, action)) => (question, warning.to_string(), action),
                None => return,
            },
        };
        // In a dialog, as the web one asked: the question, what can't be undone, Cancel at the left and the action at
        // the right in its colour
        let (title, theme) = match &what {
            Confirm::RevertAll => ("Revert All Changes?", "danger"),
            Confirm::ForcePull => ("Force Pull?", "danger"),
            Confirm::RevertFile(_) => ("Revert File?", "danger"),
            Confirm::DeleteFile(_) => ("Delete File?", "danger"),
            Confirm::Merge(_) => ("Merge Branch?", "warning"),
            Confirm::DeleteBranch(..) => ("Delete Branch?", "danger"),
            Confirm::DeleteUnmerged(..) => ("Delete Unmerged Branch?", "danger"),
            Confirm::NewBranch(_) => ("New Branch", "primary"),
            Confirm::DeleteToken => ("Delete Token?", "danger"),
        };
        // A new branch needs its name before Create is pressable
        let naming = matches!(what, Confirm::NewBranch(_));
        let ready = !naming || !self.branch_name.trim().is_empty();
        let hint = (!ready).then_some("Give the branch a name to create it.");
        let mut open = true;
        let answer = crate::layout::DialogForm::new(title, &[crate::widgets::Action::new(action, theme).enabled(ready)]).width(520.0).hint(hint).show(ui, &mut open, |ui| {
            ui.wrapped_label(&question);
            if !warning.is_empty() {
                crate::widgets::alert(ui, &warning, "danger", false);
            }
            if naming {
                crate::widgets::text_field_above(ui, "Branch name", &mut self.branch_name, "feature/my-change", false);
            }
        });
        let (cancel, act) = (answer.cancelled, answer.pressed == Some(0));
        if cancel || !open {
            self.confirm = None;
        }
        if act {
            self.confirm = None;
            self.confirmed(what);
        }
    }

    /// The message, Commit, the changed files and the chosen file's two sides.
    fn commit_ui(&mut self, ui: &mut Ui) {
        // (Below what's drawn above it: 2026-12-04, from the page's top, it was drawn over them)
        let area = Rect::from_min_max(ui.cursor(), ui.max_rect().max);
        ui.reserve(area);
        let show_changes = std::mem::take(&mut self.show_changes);
        if area.width() < LIST_MIN + PAD + DIFF_MIN {
            use fabric_ui::widgets::{SplitOptions, SplitPane};
            let mut both = ui.child_ui(area, Direction::Vertical);
            if show_changes {
                both.show_split_pane("commit-split", SplitPane::Second);
            }
            let options = SplitOptions::horizontal("The commit and the file's changes", LIST_MIN).min(LIST_MIN, DIFF_MIN).alone_first(SplitPane::First);
            let git = std::cell::RefCell::new(self);
            both.split_collapsing(
                "commit-split",
                options,
                ("Commit", "Changes"),
                true,
                |ui| {
                    let room = ui.max_rect().height();
                    ui.scroll_area("commit-side", room, |ui| git.borrow_mut().commit_side_ui(ui, room));
                },
                |ui| git.borrow_mut().preview_ui(ui),
            );
            return;
        }
        let list_w = ((area.width() - PAD) * LIST_SHARE).max(LIST_MIN).min(area.width());
        let list = Rect::from_min_max(area.min, vec2(area.min.x + list_w, area.max.y));
        let preview = Rect::from_min_max(vec2(list.max.x + PAD, area.min.y), area.max);
        // (Scrolled when the message, tickets and Commit leave the files less than `FILES_MIN_H`: 2026-12-08, Commit was
        // cut off at the window's bottom with the Tickets panel open, out of reach)
        let room = list.height();
        ui.child_ui(list, Direction::Vertical).scroll_area("commit-side", room, |ui| self.commit_side_ui(ui, room));
        self.preview_ui(&mut ui.child_ui(preview, Direction::Vertical));
    }

    /// The message, tickets, Commit and the changed files, in a column `room` high: the files fill what's left of it,
    /// at least `FILES_MIN_H`.
    fn commit_side_ui(&mut self, ui: &mut Ui, room: f32) {
        let top = ui.cursor().y;
        // As the web one (`webui-input-message theme="title"`): on paper under a bar in the title colour
        if crate::widgets::message_field(ui, &mut self.message, Some("Commit Message"), "Commit Message", 4, "title").changed() {
            self.message_changed = Some(Instant::now());
            self.wake_after(MESSAGE_DELAY);
        }
        self.ai_message_ui(ui);
        // The tickets it's for, from ticket plugins: each named in the message, and noted once it's pushed
        let (app, wake) = (self.app.clone(), self.wake.clone());
        if self.tickets.ui(ui, &app, &wake, &mut self.message) {
            self.message_changed = Some(Instant::now());
            self.wake_after(MESSAGE_DELAY);
        }
        self.before_commit_ui(ui);
        let job = self.job().cloned();
        // One row at the right: the switches, then Commit, or while a commit is made what it's doing and its Cancel in
        // Commit's place (2026-12-07: they showed on a row of their own at the left). Moved over by the width of what's
        // left of the button, as last drawn.
        let state = job.as_ref().map(|job| match job["state"].as_str() {
            Some("script") => format!("Running {}", job["script"]["path"].as_str().unwrap_or("the script")),
            Some("committing") => String::from("Processing Commit"),
            _ => match job["ahead"].as_u64() {
                Some(0) | None => String::from("Currently Queued, next"),
                Some(n) => format!("Currently Queued, {n} ahead of it"),
            },
        });
        let queued = job.as_ref().is_some_and(|job| job["state"] == "queued");
        let blocked = self.commit_blocked();
        let action = match &job {
            Some(_) => crate::widgets::Action::new(if queued { "Cancel Queue" } else { "Cancel" }, "warning"),
            None => crate::widgets::Action::new("Commit", "primary").enabled(blocked.is_none()),
        };
        let action_w = action.width(ui);
        // (What it's doing measured first, so it's placed on the row from its first frame)
        let state_w = state.as_ref().map_or(0.0, |state| ui.layout_text(state, ui.theme().text_size, None).size.x + ui.theme().item_spacing.x);
        let ((), pressed) = crate::widgets::action_row(
            ui,
            |ui| {
                let gap = ui.theme().item_spacing.x;
                let room = ui.available_width() - action_w - gap - self.switches_w - state_w;
                if self.switches_w > 0.0 && room > 0.0 {
                    ui.add_space(room);
                }
                let mut drawn: Option<fabric_ui::Rect> = None;
                for (key, label) in [("app-git-queue", "Queue"), ("app-git-autosync", "Sync after commit")] {
                    let mut on = taskproxy::shell_view::app_value(&self.app, key).as_bool().unwrap_or(false);
                    let toggle = ui.toggle(&mut on, label);
                    drawn = Some(drawn.map_or(toggle.rect, |d| d.union(&toggle.rect)));
                    if toggle.changed() {
                        self.set_app(key, Value::Bool(on));
                    }
                }
                if let Some(state) = &state {
                    ui.weak(state);
                }
                let width = drawn.map_or(0.0, |d| d.width());
                if (width - self.switches_w).abs() > 0.5 {
                    self.switches_w = width;
                    ui.request_repaint();
                }
            },
            &[action],
        );
        match &job {
            Some(job) => {
                if pressed[0].clicked() {
                    let id = job["id"].as_str().unwrap_or_default().to_string();
                    self.cancel_job(&id);
                }
            }
            None => {
                if let Some(why) = blocked {
                    ui.tooltip(&pressed[0], why);
                }
                if pressed[0].clicked() {
                    self.commit();
                }
            }
        }
        if self.trust {
            // Asked in a dialog: Cancel at the left, the action at the right
            let mut open = true;
            let answer = crate::layout::DialogForm::new("Trust This Project?", &[crate::widgets::Action::new("Trust Project and Commit", "primary")]).width(520.0).show(ui, &mut open, |ui| {
                ui.wrapped_label(&format!("Run Before Commit runs a script from {}, which can do anything your user account can. Only trust a project you know.", crate::trust::project_name(&self.app)));
            });
            if answer.cancelled {
                self.trust = false;
            }
            if answer.pressed == Some(0) {
                self.trust = false;
                self.trust_project();
            }
        }
        if self.confirm_env.ui(ui, "run Run Before Commit and commit").is_some() {
            self.env_confirmed = true;
            self.commit();
            self.env_confirmed = false;
        }
        let shown = self.shown();
        ui.horizontal_wrapped(|ui| {
            let any = shown
                .iter()
                .any(|&i| self.changes[i].include != Inclusion::Ignore);
            if ui
                .add_enabled(any, |ui| crate::widgets::button(ui, "Toggle All", "info"))
                .clicked()
            {
                git_model::toggle_all(&mut self.changes, &shown);
            }
            ui.text_edit(&mut self.filter, "Filter files");
        });
        let mut chosen = None;
        let mut include: Option<(String, Inclusion)> = None;
        let mut revert_change: Option<Change> = None;
        let stats = self.stats.as_ref().and_then(|s| s.as_ref().ok()).cloned();
        let selected = self.selected.clone();
        let mut selection = fabric_ui::widgets::Selection::default();
        let changes = &self.changes;
        // Up and down move through the files shown, from the one with focus, as the web one's
        let mut step: Option<usize> = None;
        let mut focus_to = self.step_to.as_ref().map(|(path, _)| path.clone());
        // (The Include choice as wide as its longest choice, in small text)
        let include_w = crate::widgets::small(ui, |ui| ui.layout_text("Exclude", ui.theme().text_size, None).size.x) + 34.0;
        let files_h = (room - (ui.cursor().y - top)).max(FILES_MIN_H);
        // (The list's rows as tall as what's drawn in them and the list's padding round it, 2 above and below: given the
        // theme's height, the rows' last pixels were cut off, the chosen row's outline and Revert's with them)
        let file_row_h = ui.theme().row_height + 2.0;
        let mut options = fabric_ui::widgets::ListOptions::new("Changed files", shown.len()).not_selectable().height(files_h).row_height(file_row_h + 4.0);
        if let Some((_, row)) = &self.step_to {
            options = options.reveal(*row);
        }
        ui.virtual_list(
            "changes",
            options,
            &mut selection,
            |ui, row| {
                let change = &changes[shown[row.index]];
                ui.push_id(&change.path, |ui| {
                    // Include, Exclude or Ignore, small; the change as a small badge in its colour, the file's name in
                    // bold, its folder and size, on a plain row (the chosen one marked); then Revert or Delete, last
                    let row_h = file_row_h;
                    let rect = ui.allocate(vec2(ui.available_width(), row_h));
                    let revert_w = row_h;
                    let mut state = match change.include {
                        Inclusion::Exclude => 0,
                        Inclusion::Include => 1,
                        Inclusion::Ignore => 2,
                    };
                    let theme = ["info", "success", "warning"][state];
                    {
                        let mut c = ui.child_ui(Rect::from_min_size(rect.min, vec2(include_w, row_h)), Direction::Vertical);
                        let r = crate::widgets::small(&mut c, |c| crate::widgets::themed_combo(c, &format!("Include {}", change.path), theme, include_w, &mut state, &["Exclude", "Include", "Ignore"]));
                        c.tooltip(&r, "Include: commit this file. Exclude: leave it out of this commit. Ignore: always leave it out.");
                        if r.changed() {
                            include = Some((change.path.clone(), [Inclusion::Exclude, Inclusion::Include, Inclusion::Ignore][state]));
                        }
                    }
                    let file = Rect::from_min_max(vec2(rect.min.x + include_w + 4.0, rect.min.y), vec2(rect.max.x - revert_w - 4.0, rect.max.y));
                    let fid = ui.make_id(("file", &change.path));
                    let fr = ui.interact(file, fid, fabric_ui::Sense::CLICK);
                    let is_selected = selected.as_deref() == Some(change.path.as_str());
                    let t = ui.theme().clone();
                    if is_selected {
                        ui.paint_rect(file, t.selection, t.radius);
                        ui.paint_stroke(file, t.accent, t.radius, 1.0);
                    } else if fr.hovered {
                        ui.paint_rect(file, t.field_bg_hovered, t.radius);
                    }
                    let size = stats.as_ref().and_then(|s| s.get(&change.path)).map(|s| git_model::size_text(s.size, s.saved_size)).unwrap_or_default();
                    changed_file_ui(ui, file, change, &size);
                    let label = format!("{} {} {}", change.kind.label(), change.name, change.folder);
                    ui.access(&fr, fabric_ui::Role::ToggleButton, label.trim()).selected = Some(is_selected);
                    ui.tooltip(&fr, &change.path);
                    if focus_to.as_deref() == Some(change.path.as_str()) {
                        focus_to = None;
                        ui.ctx().request_focus(fid);
                    }
                    if fr.clicked() {
                        chosen = Some(change.path.clone());
                        // (Focus stays on the file, as a button clicked keeps it, for the arrow keys)
                        ui.ctx().request_focus(fid);
                    }
                    if fr.has_focus {
                        if ui.consume_plain_key(fabric_ui::Key::Down) {
                            step = Some(row.index + 1);
                        } else if ui.consume_plain_key(fabric_ui::Key::Up) {
                            step = row.index.checked_sub(1);
                        }
                    }
                    let (what, tip, icon) = if change.kind == ChangeKind::Add {
                        ("Delete", "Delete new file", "trash")
                    } else {
                        ("Revert", "Revert changes to this file", "undo")
                    };
                    let revert = Rect::from_min_max(vec2(rect.max.x - revert_w, rect.min.y), rect.max);
                    let rid = ui.make_id(("revert", &change.path));
                    let rr = ui.interact(revert, rid, fabric_ui::Sense::CLICK);
                    let danger = crate::widgets::color(ui, "danger").unwrap_or(ui.theme().accent);
                    let ink = if rr.hovered {
                        ui.paint_rect(revert, danger, ui.theme().radius);
                        crate::widgets::text_on(danger)
                    } else {
                        ui.paint_stroke(revert, danger, ui.theme().radius, 1.0);
                        ui.theme().text
                    };
                    let side = row_h * 0.6;
                    crate::icons::paint(ui, icon, Rect::from_min_size(revert.center() - vec2(side, side) * 0.5, vec2(side, side)), ink);
                    ui.access(&rr, fabric_ui::Role::Button, &format!("{what} {}", change.name));
                    ui.tooltip(&rr, tip);
                    if rr.clicked() {
                        revert_change = Some(change.clone());
                    }
                });
            },
        );
        if let Some((path, to)) = include {
            self.set_include(&path, to);
        }
        // (Drawn and focused: brought into sight no longer)
        if focus_to.is_none() {
            self.step_to = None;
        }
        if let Some(row) = step.filter(|&row| row < shown.len()) {
            let path = self.changes[shown[row]].path.clone();
            self.step_to = Some((path.clone(), row));
            self.select(&path);
        }
        if let Some(path) = chosen {
            self.show_changes = true;
            self.select(&path);
        }
        if let Some(change) = revert_change {
            self.confirm = Some(if change.kind == ChangeKind::Add {
                Confirm::DeleteFile(change.path)
            } else {
                Confirm::RevertFile(change.path)
            });
        }
    }

    /// The chosen file's two sides, side by side, added lines marked on the new side and removed ones on the old.
    fn preview_ui(&mut self, ui: &mut Ui) {
        let Some(path) = self.selected.clone() else {
            ui.weak("Choose a changed file to see its changes.");
            return;
        };
        let deleted = self.changes.iter().any(|c| c.path == path && c.kind == ChangeKind::Delete);
        let drawn = crate::files::preview::drawn_kind(&path);
        let ready = matches!(self.sides, Some(Ok(_)));
        // The file's name, Open in Files, Raw | Preview and Show Full File on one row where they fit, wrapping where not
        ui.horizontal_wrapped(|ui| {
            ui.heading(&path);
            if !deleted && ui.small_button("Open in Files").clicked() {
                self.open_in_files(&path);
            }
            if ready && drawn.is_some() {
                let mut shown = usize::from(self.render_preview);
                if ui.segmented(&mut shown, &["Raw", "Preview"]).changed() {
                    self.render_preview = shown == 1;
                }
            }
            if ready && !(drawn.is_some() && self.render_preview) {
                ui.checkbox(&mut self.full_file, "Show Full File");
            }
        });
        self.notes_ui(ui);
        let full = match self.repo.as_deref() {
            Some(repo) if !repo.is_empty() => format!("{repo}/{path}"),
            _ => path.clone(),
        };
        match &self.sides {
            None => {
                ui.weak("Reading…");
                return;
            }
            Some(Err(err)) => {
                // A file that isn't text previewed as it is, as the web one's: an image drawn, a video or audio played
                let err = err.clone();
                if !deleted && self.not_text_ui(ui, &full) {
                    return;
                }
                ui.wrapped_label(&err);
                return;
            }
            Some(Ok(_)) => {}
        }
        // Raw | Preview, for a file that can be drawn: the new file (a deleted one as it was)
        if let Some(kind) = drawn
            && self.render_preview
        {
            if self.previewed.as_ref().is_none_or(|(old, _)| *old != deleted) {
                let Some(Ok(sides)) = &self.sides else { return };
                let lines = if deleted { &sides.old } else { &sides.new };
                #[cfg(test)]
                PREVIEW_TEXT_MADE.with(|n| n.set(n.get() + 1));
                self.previewed = Some((deleted, std::rc::Rc::new(lines.iter().map(|(_, line)| line.as_str()).collect::<Vec<_>>().join("\n"))));
            }
            let Some((_, text)) = self.previewed.clone() else { return };
            // (Markdown by the app's one markdown renderer, as Files previews it)
            let clicked = if kind == crate::files::preview::Drawn::Markdown {
                crate::files::markdown::preview_ui(ui, &format!("git:{full}"), &full, &text)
            } else {
                crate::files::preview::draw_text(ui, &mut self.sites, &format!("git:{full}"), &full, kind, &text, &mut self.drawing)
            };
            match clicked.and_then(|url| crate::files::preview::link_target(&full, &url)) {
                Some(Ok(url)) => self.open_link(&url),
                Some(Err(file)) => self.open_in_files(&file),
                None => {}
            }
            return;
        }
        // (Lined up once for the file read and the Show Full File chosen, not every frame: a long file's thousands of
        // lines were copied and lined up each frame)
        let full_file = self.full_file;
        if self.diff.as_ref().is_none_or(|(full, _)| *full != full_file) {
            let Some(Ok(sides)) = &self.sides else { return };
            let pairs = git_model::aligned(sides);
            let rows = git_model::shown_rows(&pairs, full_file, 3);
            self.diff = Some((full_file, std::rc::Rc::new(LinedUp::new(pairs, rows))));
        }
        let Some((_, diff)) = self.diff.clone() else { return };
        let found = self.found.as_mut().filter(|f| self.selected.as_deref() == Some(f.path.as_str()));
        let clicked = diff_ui(ui, &diff, found, &mut self.diff_press);
        // (A deleted file has no line to go to)
        if let Some(line) = clicked.filter(|_| !deleted) {
            self.open_line = Some((full, line));
        }
    }

    /// Opens search's result in a changed file: the line (from 0, in the file now) its diff is scrolled to, and what
    /// it `found` marked there. Call after `select`.
    pub fn show_found(&mut self, path: &str, line: usize, found: fabric_ui::widgets::Found) {
        self.show_changes = true;
        self.found = Some(DiffFound { path: path.to_string(), line, found, revealed: false, revealed_in: None, marked: 0 });
    }

    /// Previews a changed file that isn't text, at `full` in the project: an image read and drawn, sound or video played
    /// here when Fabric Media decodes it, else in the isolated web view from the local file server. False for another
    /// file.
    fn not_text_ui(&mut self, ui: &mut Ui, full: &str) -> bool {
        use crate::files::preview;
        if preview::is_image(full) {
            if self.image.as_ref().is_none_or(|(shown, _)| shown != full) {
                self.image = Some((full.to_string(), Some(preview::Preview::Reading)));
                let (app, inbox, wake, path) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), full.to_string());
                taskproxy::app::spawn_blocking(move || {
                    let result = preview::read_image(&app, &path);
                    if let Ok(mut inbox) = inbox.lock() {
                        inbox.push(Incoming::Image { path, result });
                    }
                    wake();
                });
            }
            let name = full.rsplit('/').next().unwrap_or_default().to_string();
            if let Some((_, image)) = &mut self.image {
                preview::image_ui(ui, image, &name);
            }
            return true;
        }
        // Sound and video Fabric Media decodes play here, as in Files; others in the isolated web view
        if crate::files::media::Media::may_play(full) {
            let played = self.media.ui(ui, full);
            if let Some(note) = self.media.note.take() {
                self.note = Some((note, Variant::Error));
            }
            if played {
                return true;
            }
        }
        // A PDF in the web view's own viewer, as in Files
        if let (true, Some(base)) = (preview::is_pdf(full), taskproxy::shell_view::file_server_base()) {
            let height = ui.available_height().max(120.0);
            self.sites.document_ui(ui, &format!("git:{full}"), &preview::file_url(&base, full), height, "previews");
            return true;
        }
        if let (Some(kind), Some(base)) = (preview::media_kind(full), taskproxy::shell_view::file_server_base()) {
            let html = preview::media_page(&preview::file_url(&base, full), kind);
            let height = ui.available_height().max(120.0);
            self.sites.html_ui(ui, &format!("git:{full}"), html, height, "previews");
            return true;
        }
        false
    }

    /// Opens a changed file in Files, as the web one's Open in Files does: through `_explorer`, then the page.
    pub(super) fn open_in_files(&mut self, path: &str) {
        let repo = self.repo.clone().unwrap_or_default();
        let full = if repo.is_empty() {
            path.to_string()
        } else {
            format!("{repo}/{path}")
        };
        let explorer = crate::files::explorer_opening(self.data("_explorer"), &full);
        self.set_data(json!({ "_explorer": explorer }));
        self.open_files = true;
    }

    /// The Queue tab, as the web one: the commits running and waiting, in every project and repo, then those that
    /// ended this session, each a table of what it commits and how it's going.
    fn queue_ui(&mut self, ui: &mut Ui) {
        let active: Vec<Value> = self.jobs["active"].as_array().cloned().unwrap_or_default();
        let finished: Vec<Value> = self.jobs["finished"].as_array().cloned().unwrap_or_default();
        ui.add_space(PAD);
        ui.heading("Queued and Running");
        let mut cancel = None;
        if active.is_empty() {
            ui.weak("No commits are queued or running. Turn on Queue beside Commit to queue them.");
        } else {
            cancel = queue_table(ui, "git-queue-active", "Queued and Running", "State", &active, false);
        }
        if let Some(id) = cancel {
            self.cancel_job(&id);
        }
        if !finished.is_empty() {
            ui.add_space(PAD);
            ui.heading("Finished");
            queue_table(ui, "git-queue-finished", "Finished", "Result", &finished, true);
        }
    }
}

/// How a job in the queue is going, as the web Queue says it.
fn job_state(job: &Value) -> String {
    match job["state"].as_str() {
        Some("script") => {
            let path = job["script"]["path"].as_str().unwrap_or("the script");
            format!("Running {}", path.rsplit(['/', '\\']).next().unwrap_or(path))
        }
        Some("committing") => String::from("Processing Commit"),
        _ => match job["place"].as_u64() {
            Some(1) => String::from("Queued, next"),
            Some(n) if n > 1 => format!("Queued, number {n}"),
            _ => String::from("Queued"),
        },
    }
}

/// A table of commit jobs (the web Queue's `queue-table`): project, repo, message, script, sync and how it's going or
/// went; jobs going end with their Cancel, those `finished` with the time they ended and what happened. The id of the
/// job whose Cancel was clicked.
fn queue_table(ui: &mut Ui, id: &str, label: &str, last: &str, jobs: &[Value], finished: bool) -> Option<String> {
    let t = ui.theme().clone();
    // (Within the rows' view, beside their scrollbar, so nothing scrolls sideways)
    let width = (ui.available_width() - t.scrollbar_width - 4.0).max(0.0);
    let action_w = crate::widgets::small(ui, |ui| crate::widgets::buttons_width(ui, &["Cancel Queue"])) + 16.0;
    let end_w = if finished { 110.0 } else { action_w };
    let (project_w, repo_w, script_w, sync_w, state_w) = (width * 0.14, width * 0.1, width * 0.16, 60.0, width * 0.2);
    let message_w = (width - project_w - repo_w - script_w - sync_w - state_w - end_w).max(120.0);
    let columns = [
        fabric_ui::widgets::Column::new("project", "Project", project_w).unsortable(),
        fabric_ui::widgets::Column::new("repo", "Repo", repo_w).unsortable(),
        fabric_ui::widgets::Column::new("message", "Message", message_w).unsortable(),
        fabric_ui::widgets::Column::new("script", "Run Before Commit", script_w).unsortable(),
        fabric_ui::widgets::Column::new("sync", "Sync", sync_w).unsortable(),
        fabric_ui::widgets::Column::new("state", last, state_w).unsortable(),
        fabric_ui::widgets::Column::new("end", if finished { "Ended" } else { "Actions" }, end_w).unsortable(),
    ];
    // (A finished job's row has room for what happened under its result)
    let row_h = if finished { t.row_height + t.small_text_size + 4.0 } else { t.row_height + 4.0 };
    let height = (jobs.len() as f32 + 1.0) * (row_h + 4.0) + 8.0;
    let mut sort = None;
    let mut selection = fabric_ui::widgets::Selection::new();
    let mut cancel = None;
    ui.table(
        id,
        fabric_ui::widgets::ListOptions::new(label, jobs.len()).height(height).row_height(row_h).not_selectable(),
        &columns,
        &mut sort,
        &mut selection,
        |ui, cell| {
            let Some(job) = jobs.get(cell.row) else { return };
            match cell.column {
                0 => {
                    ui.label(job["projectName"].as_str().unwrap_or_default());
                }
                1 => {
                    ui.label(&repo_name(job["repo"].as_str().unwrap_or_default()));
                }
                2 => {
                    let r = ui.label(&job_title(job));
                    ui.tooltip(&r, job["message"].as_str().unwrap_or_default());
                }
                3 => {
                    ui.label(job["script"]["path"].as_str().unwrap_or("None"));
                }
                4 => {
                    ui.label(if job["syncAfter"].as_bool().unwrap_or(false) { "Yes" } else { "No" });
                }
                5 if finished => {
                    ui.label(job["outcome"]["state"].as_str().unwrap_or_default());
                    let detail = job["outcome"]["text"].as_str().unwrap_or_default();
                    if !detail.is_empty() {
                        crate::widgets::weak_sized(ui, detail, ui.theme().small_text_size);
                    }
                }
                5 => {
                    ui.label(&job_state(job));
                }
                _ if finished => {
                    let ended = job["endedAt"].as_i64().and_then(chrono::DateTime::from_timestamp_millis);
                    if let Some(ended) = ended {
                        ui.weak(&crate::clock::local(&ended).format("%-I:%M:%S %p").to_string());
                    }
                }
                _ => {
                    let text = match job["state"].as_str() {
                        Some("script") => "Cancel",
                        Some("queued") | None => "Cancel Queue",
                        _ => return,
                    };
                    crate::widgets::small(ui, |ui| {
                        ui.horizontal(|ui| {
                            let r = crate::widgets::button(ui, text, "danger");
                            ui.access(&r, fabric_ui::Role::Button, &format!("Cancel {}", job_title(job)));
                            if r.clicked() {
                                cancel = job["id"].as_str().map(String::from);
                            }
                        });
                    });
                }
            }
        },
    );
    cancel
}

/// A job's message's first line.
fn job_title(job: &Value) -> String {
    job["message"]
        .as_str()
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default()
        .to_string()
}

/// The two sides of a file side by side, as the web compare (`webui-content-compare`) draws them: each row the old line
/// and the new, each with its number in a gutter, removed lines on a soft red and added ones on a soft green (with the
/// empty side of a change faintly tinted), long lines wrapped, and rows left out shown as "...". A file only added or
/// only removed shows its one side across the width.
/// What a search result found in a changed file, shown in its diff.
#[derive(Clone, Debug)]
pub struct DiffFound {
    /// The file, as `selected` names it, and the line (from 0) in the file now.
    pub path: String,
    pub line: usize,
    pub found: fabric_ui::widgets::Found,
    /// Its row was scrolled to.
    revealed: bool,
    /// Where the diff was when its row was scrolled to: moved or resized since (what's above it loaded after), the row
    /// is scrolled to again, until the person scrolls, clicks or types (2026-12-13: the line was left just past the pane's
    /// bottom).
    revealed_in: Option<Rect>,
    /// How many places on its line were marked when last drawn, for tests.
    pub marked: usize,
}

/// What Force Pull loses, said before it's done: it moves the branch to its remote's, so besides every uncommitted
/// change, the commits not pushed (`remote`'s `ahead`) are dropped from it (2026-12-10: it said only that it couldn't be
/// undone, and nothing of the commits).
fn force_pull_warning(remote: Option<&Value>) -> String {
    let commits = match remote.and_then(|r| r["ahead"].as_u64()) {
        Some(0) => String::from("The branch has no commits that aren't pushed, so none is lost."),
        Some(1) => String::from("The branch's 1 commit not pushed is dropped from it too, found again only through Git's reflog, and only for a while."),
        Some(n) => format!("The branch's {n} commits not pushed are dropped from it too, found again only through Git's reflog, and only for a while."),
        None => String::from("Any commits not pushed are dropped from the branch too, found again only through Git's reflog, and only for a while."),
    };
    format!("This can't be undone. Every uncommitted change to a tracked file is discarded, and the branch is moved to the remote's. {commits} Files git doesn't track are kept, unless the remote has a file of the same name.")
}

/// The sync buttons' labels.
const SYNC_LABELS: [&str; 5] = ["Fetch", "Pull", "Force Pull", "Push", "Sync"];

/// How wide the sync buttons are in a row, which the status lines leave free beside them.
fn sync_width(ui: &mut Ui) -> f32 {
    let theme = ui.theme().clone();
    let texts: f32 = SYNC_LABELS.iter().map(|l| ui.layout_text(l, theme.text_size, None).size.x + theme.button_padding.x * 2.0).sum();
    (texts + theme.item_spacing.x * (SYNC_LABELS.len() - 1) as f32).ceil() + 1.0
}
/// The space between the status lines' parts (the web one's `column-gap: 1.5rem`), less the spacing between widgets.
const TERM_GAP: f32 = 24.0 - 6.0;

/// Web UI's `--padding` between the page's parts, less the spacing a UI leaves between widgets.
fn gap(ui: &mut Ui) {
    let spacing = ui.theme().item_spacing.y;
    ui.add_space((PAD - spacing).max(0.0));
}

fn commits(n: u64) -> String {
    format!("{n} Commit{}", if n == 1 { "" } else { "s" })
}

/// The Sync Status of a branch with `n` commits to push.
fn ahead_text(n: u64) -> String {
    format!("{} Ahead (Pending Push)", commits(n))
}

/// The Sync Status of a branch with `n` commits to pull.
fn behind_text(n: u64) -> String {
    format!("{} Behind (Pending Pull)", commits(n))
}

/// A changed file's row in `file`: its change in a badge, its name in bold, its folder and its `size`.
fn changed_file_ui(ui: &mut Ui, file: Rect, change: &Change, size: &str) {
    let t = ui.theme().clone();
    let kind_theme = match change.kind {
        ChangeKind::Add => "success",
        ChangeKind::Delete => "danger",
        ChangeKind::Conflict => "warning",
        ChangeKind::Modify => "info",
    };
    let (badge_bg, badge_ink) = crate::widgets::filled(ui, kind_theme).unwrap_or((ui.theme().accent, Color::WHITE));
    let (text_size, small) = (t.text_size, t.small_text_size);
    let mut x = file.min.x + 6.0;
    let end = file.max.x - 6.0;
    let mut text_ui = ui.child_ui_clipped(file, Direction::Vertical);
    // The change in its badge
    let (g, _) = text_ui.layout_text_fitted(change.kind.label(), small, (end - x).max(0.0));
    let badge = Rect::from_min_size(vec2(x, file.center().y - g.size.y / 2.0 - 1.0), vec2(g.size.x + 8.0, g.size.y + 2.0));
    text_ui.paint_rect(badge, badge_bg, t.radius);
    text_ui.paint_galley(badge.min + vec2(4.0, 1.0), &g, badge_ink);
    x = badge.max.x + 8.0;
    // The name, its folder and its size, each ended with "…" where the row has no more room (the size
    // kept whole while there's room for it after the name)
    let size_w = if size.is_empty() { 0.0 } else { text_ui.layout_text(size, small, None).size.x + 8.0 };
    let parts = [(change.name.clone(), text_size, true), (change.folder.clone(), small, false), (size.to_string(), small, false)];
    for (i, (text, size, bold)) in parts.iter().enumerate() {
        if text.is_empty() || x >= end - 4.0 {
            continue;
        }
        // (The name and folder leave the size its room)
        let keep = if i < 2 { size_w } else { 0.0 };
        let room = (end - x - keep).max(40.0).min(end - x);
        let (g, _) = text_ui.layout_text_fitted(text, *size, room);
        let at = vec2(x, file.center().y - g.size.y / 2.0);
        let ink = if *bold { t.strong_text } else { t.weak_text };
        text_ui.paint_galley(at, &g, ink);
        if *bold {
            text_ui.paint_galley(at + vec2(0.6, 0.0), &g, ink);
        }
        x += g.size.x + 8.0;
    }
}

/// The primary button's press on a diff. Its lines are clicked to open them in Files and dragged over to select their
/// text, and a press with text selected takes the selection away, so only a press let go where it was, with nothing
/// selected, is a click.
#[derive(Clone, Copy, Debug, Default)]
struct DiffPress {
    at: Option<fabric_ui::Vec2>,
    /// It moved, or took a selection away.
    other: bool,
    /// Some of the diff's text was selected when last drawn.
    selected: bool,
}

impl DiffPress {
    /// How far the pointer moves from where it was pressed before it's a drag.
    const STILL: f32 = 4.0;

    fn follow(&mut self, pointer: Option<fabric_ui::Vec2>, pressed: bool) {
        if pressed {
            (self.at, self.other) = (pointer, self.selected);
        }
        if let (Some(from), Some(p)) = (self.at, pointer) {
            self.other |= (p - from).length() > Self::STILL;
        }
    }
}

/// The line (from 0) of the file as it is now for row `at` of a diff: its own, or for a line removed, the line now where
/// it was.
fn line_now(pairs: &[git_model::Pair], at: usize) -> Option<usize> {
    let new = |p: &git_model::Pair| p.new.as_ref().map(|(n, _)| n.saturating_sub(1));
    pairs[at..].iter().find_map(new).or_else(|| pairs[..at].iter().rev().find_map(new))
}

/// Draws a diff. Returns the line clicked, from 0, as it is in the file now.
fn diff_ui(ui: &mut Ui, lined: &LinedUp, mut found: Option<&mut DiffFound>, press: &mut DiffPress) -> Option<usize> {
    let (pairs, rows) = (&lined.pairs, &lined.rows);
    let theme = ui.theme().clone();
    // A search result's line: its row scrolled to once, the text found marked on it (the file as it is now)
    let found_number = found.as_ref().map(|f| f.line + 1);
    let marking = found.as_ref().map(|f| f.found.clone());
    let mut marked = 0;
    // (The web compare's colours, which suit every theme)
    let removed = fabric_ui::Color::rgba(248.0 / 255.0, 81.0 / 255.0, 73.0 / 255.0, 0.15);
    let added = fabric_ui::Color::rgba(46.0 / 255.0, 160.0 / 255.0, 67.0 / 255.0, 0.15);
    let removed_num = fabric_ui::Color::rgb(1.0, 0x7b as f32 / 255.0, 0x72 as f32 / 255.0);
    let added_num = fabric_ui::Color::rgb(0x7e as f32 / 255.0, 0xe7 as f32 / 255.0, 0x87 as f32 / 255.0);
    let muted = fabric_ui::Color::rgb(0x85 as f32 / 255.0, 0x85 as f32 / 255.0, 0x85 as f32 / 255.0);
    let (has_old, has_new, digits) = (lined.has_old, lined.has_new, lined.digits);
    let code = theme.code_font;
    let char_w = ui.ctx().fonts.layout("0", code, theme.text_size * 0.85, None).size.x.max(1.0);
    let gutter = (char_w * digits as f32).max(45.0) + 16.0;
    // (Between and below the rows: a shade off the page, as Web UI's compare mixes 9% of the page's text colour into
    // it; opaque, so nothing drawn under the pane shows through)
    let shade = theme.panel_bg.lerp(theme.text, 0.09);
    // (From where the rows start: the file's name and its buttons are above, already drawn)
    let full = ui.max_rect();
    let full = Rect::from_min_max(vec2(full.min.x, ui.cursor().y.max(full.min.y)), full.max);
    ui.paint_rect(full, shade, 0.0);
    let input = ui.ctx().input();
    let left_alone = input.wheel == vec2(0.0, 0.0) && !input.primary.pressed && input.events.is_empty();
    press.follow(input.pointer, input.primary.pressed);
    let released = input.primary.released;
    let mut any_selected = false;
    if let Some(f) = found.as_mut().filter(|f| f.revealed && !left_alone) {
        f.revealed_in = None;
    }
    let reveal = found.as_ref().filter(|f| !f.revealed || f.revealed_in.is_some_and(|was| was != full)).and_then(|_| rows.iter().position(|r| r.is_some_and(|at| pairs[at].new.as_ref().is_some_and(|(n, _)| Some(*n) == found_number))));
    let mut selection = fabric_ui::widgets::Selection::default();
    // (Each side's lines selected apart from the other's, down the rows)
    let regions = [ui.make_id("diff-side-old"), ui.make_id("diff-side-new")];
    let mut options = fabric_ui::widgets::ListOptions::new("Changes", rows.len()).not_selectable().measured();
    if let Some(row) = reveal {
        options = options.reveal(row);
    }
    let list = ui.virtual_list(
        "diff",
        options,
        &mut selection,
        |ui, row| {
            let top = row.rect.min.y;
            let Some(at) = rows[row.index] else {
                let g = ui.layout_text("...", theme.text_size, None);
                ui.paint_galley(vec2(row.rect.center().x - g.size.x / 2.0, top + 2.0), &g, muted);
                ui.reserve(Rect::from_min_size(vec2(row.rect.min.x, top), vec2(1.0, g.size.y + 4.0)));
                return;
            };
            let pair = &pairs[at];
            let sides: Vec<DiffSide> = [(&pair.old, removed, removed_num, "Removed: "), (&pair.new, added, added_num, "Added: ")]
                .into_iter()
                .zip([has_old, has_new])
                .filter(|(_, shown)| *shown || !(has_old || has_new))
                .map(|(side, _)| side)
                .collect();
            let count = sides.len().max(1) as f32;
            let width = (row.rect.width() - 2.0 * (count - 1.0)) / count;
            // Laid out first, to know the row's height
            let size = theme.text_size * 0.85;
            let mut laid = Vec::new();
            let mut height = size * 1.5 + 4.0;
            for (line, ..) in &sides {
                let galley = line.as_ref().map(|(_, text)| ui.ctx().fonts.layout(text, code, size, Some((width - gutter - 8.0).max(20.0))));
                if let Some(g) = &galley {
                    height = height.max(g.size.y.max(size * 1.5) + 4.0);
                }
                laid.push(galley);
            }
            for (k, ((line, tint, number_color, said), galley)) in sides.iter().zip(laid).enumerate() {
                let cell = Rect::from_min_size(vec2(row.rect.min.x + k as f32 * (width + 2.0), top), vec2(width, height));
                let bg = match (pair.changed, line.is_some()) {
                    (true, true) => *tint,
                    (true, false) => tint.alpha(0.05),
                    _ => theme.panel_bg,
                };
                if !pair.changed || line.is_none() {
                    ui.paint_rect(cell, theme.panel_bg, 0.0);
                }
                ui.paint_rect(cell, bg, 0.0);
                let Some((number, text)) = line else { continue };
                // The gutter: the line's number, right-aligned, and a line after it
                let numbers = if pair.changed { *number_color } else { muted };
                let n = ui.ctx().fonts.layout(&number.to_string(), code, size, None);
                ui.paint_galley(vec2(cell.min.x + gutter - 8.0 - n.size.x, top + 2.0), &n, numbers);
                ui.paint_rect(Rect::from_min_size(vec2(cell.min.x + gutter, top), vec2(1.0, height)), if pair.changed { numbers } else { theme.text.alpha(0.12) }, 0.0);
                if let Some(g) = &galley {
                    let at = vec2(cell.min.x + gutter + 8.0, top + 2.0);
                    // (What a search found, on its line as it is now, on the found tint under the text)
                    if let Some(found) = marking.as_ref().filter(|_| *said == "Added: " && Some(*number) == found_number) {
                        for r in found.char_ranges_in(text) {
                            for rect in g.selection_rects(r.start, r.end) {
                                ui.paint_rect(rect.translate(at), theme.found, 2.0);
                            }
                            marked += 1;
                        }
                    }
                }
                // (Colour alone shows what changed, which a screen reader can't see: it's said)
                let id = ui.make_id(("diff-cell", row.index, k));
                let r = ui.interact(cell, id, fabric_ui::Sense::HOVER);
                let selected = galley.map(|g| {
                    let at = vec2(cell.min.x + gutter + 8.0, top + 2.0);
                    let selected = ui.text_region_id(regions[k.min(1)], |ui| ui.select_painted(&r, at, &g, text));
                    any_selected |= selected.is_some();
                    ui.paint_galley(at, &g, theme.text);
                    selected
                });
                ui.access(&r, fabric_ui::Role::Label, &if pair.changed { format!("{said}{text}") } else { text.clone() }).text_selection = selected.flatten();
            }
            ui.reserve(Rect::from_min_size(vec2(row.rect.min.x, top), vec2(1.0, height + 2.0)));
        },
    );
    if let Some(f) = found.as_mut() {
        if reveal.is_some() {
            f.revealed = true;
            f.revealed_in = Some(full);
        }
        f.marked = marked;
    }
    press.selected = any_selected;
    // (A click asked for by a screen reader has no press)
    let row = list.clicked.filter(|_| !(released && press.other))?;
    line_now(pairs, rows[row]?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A project's status or CI result sent on its own is kept by its path beside the others, so its markers show
    /// before every project has been read.
    #[test]
    fn one_projects_status_sent_alone_is_kept_beside_the_others() {
        let mut status = Value::Null;
        let mut ci = Value::Null;
        for (event, path, value) in [
            ("project-git-status", "/a", json!({ "changes": 2 })),
            ("project-ci-status", "/a", json!({ "state": "failure" })),
            ("project-git-status", "/b", json!({ "behind": 1 })),
        ] {
            let (is_ci, path, value) = project_status_event(event, &json!({ "path": path, "status": value })).unwrap();
            set_project_value(if is_ci { &mut ci } else { &mut status }, path, value);
        }
        assert!(project_status_event("data-changed", &json!({ "path": "/a" })).is_none());
        assert_eq!(repo_markers(&status["/a"], &ci["/a"]), "CI failed, 2 changed");
        assert_eq!(repo_markers(&status["/b"], &ci["/b"]), "1 behind");
    }

    /// A project that is a git repo with one commit, then a file changed and one added.
    pub(super) async fn project() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        crate::repo_setup::TEST.init(&root).unwrap();
        std::fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        crate::repo_setup::TEST.commit_all(&root, "First").unwrap();
        std::fs::write(root.join("a.txt"), "one\n2\nthree\n").unwrap();
        std::fs::write(root.join("new.txt"), "new\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(
            Ok(dir.path().join("data")),
            crate::host::TestHost::default(),
        );
        let path = root.to_string_lossy().replace('\\', "/");
        let args = Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args)
            .await
            .unwrap();
        (app, dir)
    }

    /// A draft AI wrote for a project closed meanwhile is kept, and put in its repo's message when it opens.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_draft_for_a_closed_project_goes_in_when_it_opens_again() {
        let (app, dir) = project().await;
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let repo = format!("{path}/");
        defer_draft(&app, &path, &repo, "Feature: Kept", "");
        defer_draft(&app, "/other/project", "/other/project/", "Not this one", "");
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                if taskproxy::shell_view::app_value(&app, PENDING_DRAFTS).as_object().is_some_and(|a| a.len() == 2) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("kept");
        assert!(apply_pending_drafts(&app).is_empty());
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let messages = taskproxy::shell_view::project_value(&app, "_gitCommitMessages").map(|(_, v)| v).unwrap_or_default();
                let pending = taskproxy::shell_view::app_value(&app, PENDING_DRAFTS);
                if messages[&repo] == "Feature: Kept" && pending.as_object().is_some_and(|a| a.len() == 1 && a.contains_key("/other/project|/other/project/")) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("put in its repo, the other project's kept");
    }

    /// A draft whose patch lands in no project, the one it was put in having closed first, is kept for when it opens
    /// again and said in an alert (2026-12-09: drafts and reviews were forgotten whatever the patch answered).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_draft_that_couldnt_go_in_is_kept_and_said() {
        let (app, dir) = project().await;
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let repo = format!("{path}/");
        // The patches wait behind this until the project has closed
        let (open_gate, gate) = tokio::sync::oneshot::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = gate.await;
        });
        defer_draft(&app, &path, &repo, "Feature: Kept", "");
        assert!(apply_pending_drafts(&app).is_empty());
        let other = dir.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        let open = |path: String| {
            let app = app.clone();
            async move {
                let args = Args::new(json!({ "project": { "name": "Project", "path": path } })).unwrap();
                taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
            }
        };
        open(other.to_string_lossy().replace('\\', "/")).await;
        open_gate.send(()).unwrap();
        let mut notes = Vec::new();
        tokio::time::timeout(Duration::from_secs(60), async {
            while notes.is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
                notes = apply_pending_drafts(&app);
            }
        })
        .await
        .expect("said");
        assert!(notes[0].contains("couldn't be put in"), "{notes:?}");
        assert!(pending(&app).contains_key(&format!("{path}|{repo}")), "kept");
        // Open again, it goes in
        open(path.clone()).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                apply_pending_drafts(&app);
                let messages = taskproxy::shell_view::project_value(&app, "_gitCommitMessages").map(|(_, v)| v).unwrap_or_default();
                if messages[&repo] == "Feature: Kept" && pending(&app).is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("put in once open again");
    }

    /// A review AI finished after its project was closed is kept, and shown in that repo's Review once the project
    /// opens again, not put in the project open when it finished.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_review_for_a_closed_project_goes_in_when_it_opens_again() {
        let (app, dir) = project().await;
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let repo = format!("{path}/");
        defer_review(&app, &path, &repo, json!({ "markdown": "Looks good", "scope": "changes", "focus": "" }));
        defer_review(&app, "/other/project", "/other/project/", json!({ "markdown": "Not this one" }));
        tokio::time::timeout(Duration::from_secs(60), async {
            while taskproxy::shell_view::app_value(&app, PENDING_DRAFTS).as_object().is_none_or(|a| a.len() != 2) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("kept");
        assert!(apply_pending_drafts(&app).is_empty());
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let reviews = taskproxy::shell_view::project_value(&app, "_aiReviews").map(|(_, v)| v).unwrap_or_default();
                let pending = taskproxy::shell_view::app_value(&app, PENDING_DRAFTS);
                if reviews[&repo]["markdown"] == "Looks good" && pending.as_object().is_some_and(|a| a.len() == 1 && a.contains_key("review|/other/project|/other/project/")) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("put in its repo's review, the other project's kept");
    }

    /// Refresh while AI writes a commit message and a review leaves both going, and both come; what's typed and the
    /// files left out of the commit stay too (2026-12-15: Refresh started the screen again, so AI's answers went
    /// nowhere, and files left out were back in the next commit).
    #[tokio::test(flavor = "multi_thread")]
    async fn refresh_keeps_what_ai_is_writing_and_what_the_user_did() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        loaded(&git, &mut harness).await;
        let (repo, path) = (git.borrow().repo.clone().unwrap(), taskproxy::shell_view::open_project(&app).unwrap().path.replace('\\', "/"));
        let key = tabs::busy_key(&path, &repo);
        // (Where the answers of requests on their way go)
        let answers = git.borrow().ai_inbox.clone();
        {
            let mut g = git.borrow_mut();
            g.tabs.writing.insert(key.clone());
            g.tabs.reviewing.insert(key.clone());
            g.set_include("new.txt", Inclusion::Exclude);
            g.message = String::from("Typed just now");
            g.message_changed = Some(Instant::now());
        }
        std::fs::write(std::path::Path::new(&path).join("later.txt"), "later\n").unwrap();
        harness.click(Role::Button, "Refresh").step();
        until(&git, &mut harness, |g| g.changes.len() == 3).await;
        {
            let g = git.borrow();
            assert_eq!(g.message, "Typed just now");
            assert!(!g.included().contains(&String::from("new.txt")), "left out still");
            assert!(g.included().contains(&String::from("later.txt")), "what's new is read");
            assert!(g.tabs.writing.contains(&key) && g.tabs.reviewing.contains(&key), "still shown as going, to be cancelled");
        }
        answers.lock().unwrap().extend([
            Incoming::Tab(tabs::Incoming::Draft { path: path.clone(), repo: repo.clone(), before: String::from("Typed just now"), result: Ok(json!("Feature: Written by AI")) }),
            Incoming::Tab(tabs::Incoming::Review { path, repo: repo.clone(), scope: "changes", focus: String::new(), result: Ok(json!("Looks good")) }),
        ]);
        until(&git, &mut harness, |g| g.message == "Feature: Written by AI" && g.data("_aiReviews")[repo.as_str()]["markdown"] == "Looks good").await;
        assert!(git.borrow().tabs.writing.is_empty() && git.borrow().tabs.reviewing.is_empty());
    }

    /// A commit message AI finishes once another project is open is kept for its own, without the Git Controller
    /// being shown, and goes in when that project opens again (2026-12-15: opening another project threw away where
    /// its answer goes, so it was lost, though the draft would have been kept).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_ai_finishes_in_another_project_is_kept_for_its_own() {
        let (app, dir) = project().await;
        let (git, mut harness) = screen(&app);
        loaded(&git, &mut harness).await;
        let (repo, path) = (git.borrow().repo.clone().unwrap(), taskproxy::shell_view::open_project(&app).unwrap().path.replace('\\', "/"));
        let key = tabs::busy_key(&path, &repo);
        let answers = git.borrow().ai_inbox.clone();
        git.borrow_mut().tabs.writing.insert(key.clone());
        let open = |name: &str, path: String| {
            let app = app.clone();
            let args = Args::new(json!({ "project": { "name": name, "path": path } })).unwrap();
            async move { taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap() }
        };
        let other = dir.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        open("Other", other.to_string_lossy().replace('\\', "/")).await;
        until(&git, &mut harness, |g| g.repos.is_some() && g.repo != Some(repo.clone()) || g.repos.as_ref().is_some_and(Vec::is_empty)).await;
        answers.lock().unwrap().push(Incoming::Tab(tabs::Incoming::Draft { path: path.clone(), repo: repo.clone(), before: String::new(), result: Ok(json!("Feature: Written meanwhile")) }));
        git.borrow_mut().take_ai();
        assert!(pending(&app).contains_key(&key), "kept for its project");
        open("Repo", path).await;
        until(&git, &mut harness, |g| {
            apply_pending_drafts(&app);
            g.data("_gitCommitMessages")[repo.as_str()] == "Feature: Written meanwhile"
        })
        .await;
    }

    /// Each project's and repo's AI requests have ids of their own, so one started in another project never stops one
    /// here as "still running" (2026-12-07: every project's commit messages and reviews shared one id).
    #[test]
    fn ai_requests_in_different_projects_and_repos_have_ids_of_their_own() {
        let ids = [
            super::tabs::request_id("message", &super::tabs::busy_key("/a", "/a/")),
            super::tabs::request_id("message", &super::tabs::busy_key("/b", "/b/")),
            super::tabs::request_id("message", &super::tabs::busy_key("/a", "/a/lib")),
            super::tabs::request_id("review", &super::tabs::busy_key("/a", "/a/")),
        ];
        let unique: std::collections::HashSet<&String> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "{ids:?}");
    }

    /// A changed video Fabric Media decodes plays here, as in Files (H.264 by the computer's own decoder), and one it
    /// can't goes to the web view (2026-12-07: every video went to the web view).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_changed_video_plays_here_as_in_files_and_one_it_cant_decode_goes_to_the_web_view() {
        let (app, dir) = project().await;
        let root = dir.path().join("repo");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/clip.webm"), root.join("clip.webm")).unwrap();
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/clip-h264.mp4"), root.join("clip-h264.mp4")).unwrap();
        // (Bytes that aren't text, as a video's are: a file that reads as text shows its diff)
        std::fs::write(root.join("other.mkv"), [0x1a, 0x45, 0xdf, 0xa3, 0x00, 0xff, 0x00, 0x80, 0x00]).unwrap();
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| ["clip.webm", "clip-h264.mp4", "other.mkv"].iter().all(|f| g.changes.iter().any(|c| c.path == *f))).await;
        // (Named by its place in the project, as Files names it)
        let repo = git.borrow().repo.clone().unwrap_or_default();
        let full = |name: &str| if repo.is_empty() { name.to_string() } else { format!("{repo}/{name}") };
        git.borrow_mut().select("clip.webm");
        let clip = full("clip.webm");
        until(&git, &mut harness, |g| g.media.video_state(&clip) == Some((true, false))).await;
        assert!(harness.query(fabric_ui::Role::Button, "Play").is_some(), "its player shows");
        // H.264 with AAC, by the computer's own decoder (its stand-in in a test), plays here too
        git.borrow_mut().select("clip-h264.mp4");
        let h264 = full("clip-h264.mp4");
        until(&git, &mut harness, |g| g.media.video_state(&h264).is_some_and(|(drawn, web)| drawn || web)).await;
        assert_eq!(git.borrow().media.video_state(&h264), Some((true, false)), "played here, not in the web view");
        git.borrow_mut().select("other.mkv");
        let other = full("other.mkv");
        until(&git, &mut harness, |g| g.media.video_state(&other) == Some((false, true))).await;
        assert_eq!(git.borrow().media.video_state(&clip), None, "the first stopped when another file showed");
    }

    /// An answer to an older read of the changes, the line counts, the remote's state or a file's sides, coming after
    /// the newer one's, is let go (2026-12-10: the changes read before a commit, landing after those read after it,
    /// showed the files committed as still changed).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_older_answer_never_lands_over_a_newer_one() {
        let (app, _dir) = project().await;
        let mut git = Git::new(app, Arc::new(|| {}));
        git.repo = Some(String::new());
        (git.changes_load, git.stats_load, git.remote_load) = (2, 2, 2);
        let changes = |load, line: &str| Incoming::Changes { repo: String::new(), load, result: Ok(vec![line.to_string()]), excluded: BTreeSet::new() };
        git.receive(changes(2, " M new.rs"));
        git.receive(changes(1, " M old.rs"));
        assert_eq!(git.changes.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["new.rs"]);
        git.receive(Incoming::Stats { repo: String::new(), load: 2, result: Ok(json!([{ "path": "new.rs", "additions": 2 }])) });
        git.receive(Incoming::Stats { repo: String::new(), load: 1, result: Ok(json!([{ "path": "old.rs", "additions": 9 }])) });
        assert!(git.stats.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.contains_key("new.rs"))), "{:?}", git.stats);
        git.receive(Incoming::Remote { repo: String::new(), load: 2, result: Ok(json!({ "ahead": 0 })) });
        git.receive(Incoming::Remote { repo: String::new(), load: 1, result: Ok(json!({ "ahead": 3 })) });
        assert_eq!(git.remote.as_ref().and_then(|r| r.as_ref().ok()).map(|r| r["ahead"].clone()), Some(json!(0)));
        // (Choosing new.rs asked for its sides: an answer to an ask before that is let go)
        let load = git.diff_load;
        let diff = |load, said: &str| Incoming::Diff { repo: String::new(), path: String::from("new.rs"), load, sides: Err(said.to_string()) };
        git.receive(diff(load - 1, "older"));
        assert_eq!(git.sides, None);
        git.receive(diff(load, "newer"));
        assert_eq!(git.sides, Some(Err(String::from("newer"))));
    }

    /// Force Pull asks first, saying the commits not pushed are dropped as well as the uncommitted changes
    /// (2026-12-10: it said only that it couldn't be undone).
    #[test]
    fn force_pull_says_the_commits_not_pushed_are_lost() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let git = Rc::new(RefCell::new(Git::new(app, Arc::new(|| {}))));
        git.borrow_mut().remote = Some(Ok(json!({ "branch": "main", "hasUpstream": true, "ahead": 2, "behind": 1 })));
        git.borrow_mut().repo = Some(String::from("libs/ui"));
        git.borrow_mut().confirm = Some(Confirm::ForcePull);
        let drawn = git.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().confirm_ui(ui));
        harness.set_size(vec2(1000.0, 800.0));
        harness.pass_time(1.0).steps(2);
        harness.get(Role::Dialog, "Force Pull?");
        let dump = harness.tree().dump();
        assert!(dump.contains("The branch's 2 commits not pushed are dropped from it too"), "{dump}");
        assert!(dump.contains("Every uncommitted change to a tracked file is discarded"), "{dump}");
        // Every question names the repo and branch it's about (2026-12-28)
        harness.steps(2);
        harness.get_label("Pull main in ui and overwrite all of its local changes?");
        git.borrow_mut().confirm = Some(Confirm::RevertAll);
        harness.steps(2);
        harness.get_label("Discard all uncommitted changes in ui, on main?");
    }

    /// Choosing another repo chooses its own Run Before Commit at once: until the project's scripts were listed, a
    /// commit there ran the last repo's (2026-12-10).
    #[tokio::test(flavor = "multi_thread")]
    async fn another_repo_chosen_runs_its_own_script_before_commit() {
        let (app, _dir) = project().await;
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        let args = Args::new(json!({ "id": id, "patch": { "set": { "_gitBeforeCommit": { "scripts": { "": "checks.ps1" }, "values": {} } } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await.unwrap();
        let mut git = Git::new(app.clone(), Arc::new(|| {}));
        git.tabs.script = Some((String::from("libs/build.ps1"), Some(Vec::new())));
        git.repo = Some(String::new());
        git.tabs_repo_chosen();
        assert_eq!(git.tabs.script.as_ref().map(|(path, _)| path.as_str()), Some("checks.ps1"));
        // (Its parameters still being read: a commit now waits for them, rather than running without it)
        git.message = String::from("Change");
        assert_eq!(git.before_commit_script(), None);
    }

    /// A changed file's Preview is made from its sides once, and again only when they're read again (each frame joined
    /// all its lines into one text).
    #[test]
    fn a_changed_files_preview_text_is_made_once_for_the_sides_read() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let git = Rc::new(RefCell::new(Git::new(app, Arc::new(|| {}))));
        let sides = |text: &str| git_model::Sides { old: Vec::new(), new: text.lines().enumerate().map(|(n, l)| (n + 1, l.to_string())).collect(), added: Vec::new(), removed: Vec::new() };
        {
            let mut g = git.borrow_mut();
            g.repo = Some(String::new());
            g.selected = Some(String::from("README.md"));
            g.sides = Some(Ok(sides("# Storefront\n\nHello")));
            g.render_preview = true;
        }
        let drawn = git.clone();
        let before = PREVIEW_TEXT_MADE.with(|n| n.get());
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().preview_ui(ui));
        harness.set_size(vec2(1000.0, 600.0));
        harness.steps(5);
        assert_eq!(PREVIEW_TEXT_MADE.with(|n| n.get()) - before, 1, "made once for five frames");
        assert!(harness.query(Role::Heading, "Storefront").is_some(), "{}", harness.tree().dump());
        git.borrow_mut().receive(Incoming::Diff { repo: String::new(), path: String::from("README.md"), load: 0, sides: Ok(sides("# Checkout")) });
        harness.steps(3);
        assert_eq!(PREVIEW_TEXT_MADE.with(|n| n.get()) - before, 2, "made again for the sides read again");
        assert!(harness.query(Role::Heading, "Checkout").is_some(), "{}", harness.tree().dump());
    }

    /// A changed markdown file has Raw | Preview, as the web one's, and a changed image is drawn, not called text.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_changed_file_that_can_be_drawn_is_previewed_and_an_image_is_shown() {
        use base64::Engine;
        let (app, dir) = project().await;
        let root = dir.path().join("repo");
        std::fs::write(root.join("README.md"), "# Storefront\n\nHello\n").unwrap();
        let png = base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==").unwrap();
        std::fs::write(root.join("logo.png"), png).unwrap();
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| ["README.md", "logo.png"].iter().all(|f| g.changes.iter().any(|c| c.path == *f))).await;
        git.borrow_mut().select("README.md");
        until(&git, &mut harness, |g| matches!(g.sides, Some(Ok(_)))).await;
        harness.step();
        harness.click(fabric_ui::Role::RadioButton, "Preview").step();
        harness.step();
        assert!(git.borrow().render_preview);
        assert!(harness.query(fabric_ui::Role::Heading, "Storefront").is_some(), "the markdown drawn");
        assert!(harness.query(fabric_ui::Role::CheckBox, "Show Full File").is_none());
        git.borrow_mut().select("logo.png");
        until(&git, &mut harness, |g| g.sides.is_some()).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                harness.step();
                if harness.all(fabric_ui::Role::Label).iter().any(|n| n.label == "1 × 1 pixels") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the image shown");
    }

    /// A file's diff is lined up once when it's read, and again only when Show Full File changes, not every frame
    /// (2026-12-06: a long file's lines were copied and lined up every frame).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_diff_is_lined_up_once_not_every_frame() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.selected.is_some() && matches!(g.sides, Some(Ok(_)))).await;
        harness.step();
        let lined = crate::git_model::ALIGNED.with(|n| n.get());
        let measured = MEASURED.with(|n| n.get());
        for _ in 0..5 {
            harness.step();
        }
        assert_eq!(crate::git_model::ALIGNED.with(|n| n.get()), lined, "not lined up again while nothing changed");
        // (Nor its rows gone through again to size the line numbers' gutter: 2026-12-10, each frame did)
        assert_eq!(MEASURED.with(|n| n.get()), measured, "not measured again while nothing changed");
        harness.click(fabric_ui::Role::CheckBox, "Show Full File").step();
        harness.step();
        assert!(git.borrow().full_file);
        assert_eq!(crate::git_model::ALIGNED.with(|n| n.get()), lined + 1, "lined up again for the whole file");
    }

    /// A search result in a pending change scrolls the diff to its line, far down a long file, and marks the text
    /// found on it, in any case as the search was; it stays marked frame after frame.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_search_result_scrolls_the_diff_to_its_line_and_marks_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        crate::repo_setup::TEST.init(&root).unwrap();
        let mut lines: Vec<String> = (0..400).map(|n| format!("line {n}")).collect();
        std::fs::write(root.join("big.txt"), lines.join("\n")).unwrap();
        crate::repo_setup::TEST.commit_all(&root, "First").unwrap();
        lines[349] = String::from("the Rollout is here");
        std::fs::write(root.join("big.txt"), lines.join("\n")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        let args = Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes.iter().any(|c| c.path == "big.txt")).await;
        {
            let mut git = git.borrow_mut();
            git.full_file = true;
            git.select("big.txt");
            git.show_found("big.txt", 349, fabric_ui::widgets::Found::new("rollout", false));
        }
        until(&git, &mut harness, |g| matches!(g.sides, Some(Ok(_))) && g.found.as_ref().is_some_and(|f| f.revealed)).await;
        for _ in 0..5 {
            harness.step();
        }
        assert_eq!(git.borrow().found.as_ref().map(|f| f.marked), Some(1), "the text found marked on its line");
        let line = harness.get(fabric_ui::Role::Label, "Added: the Rollout is here").rect;
        assert!(line.min.y >= 0.0 && line.max.y <= 800.0, "scrolled to its line: {line:?}");
        // What's above the diff loading after, or a smaller window, leaves it in sight
        harness.set_size(vec2(1200.0, 700.0)).steps(5);
        let line = harness.get(fabric_ui::Role::Label, "Added: the Rollout is here").rect;
        assert!(line.max.y <= 700.0, "still in sight: {line:?}");
        // Scrolled away from by hand, it's left
        harness.scroll_at(line.center(), vec2(0.0, 1.0e6)).steps(3);
        harness.set_size(vec2(1200.0, 640.0)).steps(5);
        assert!(harness.query(fabric_ui::Role::Label, "Added: the Rollout is here").is_none(), "not scrolled back to");
    }

    /// A line of the diff clicked asks for its file at that line as it is now, a removed line at the line now in its
    /// place; text dragged over is selected, and a click that takes the selection away opens nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_line_of_the_diff_clicked_opens_its_file_there_and_a_drag_selects_its_text() {
        let (app, dir) = project().await;
        std::fs::write(dir.path().join("repo/a.txt"), "zero\none\nthree\n").unwrap();
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes.iter().any(|c| c.path == "a.txt")).await;
        git.borrow_mut().select("a.txt");
        until(&git, &mut harness, |g| g.selected.as_deref() == Some("a.txt") && matches!(g.sides, Some(Ok(_)))).await;
        harness.steps(3);
        let open = |harness: &mut Harness, label: &str| {
            harness.click(Role::Label, label).step();
            git.borrow_mut().open_line.take()
        };
        assert_eq!(open(&mut harness, "Added: zero"), Some((String::from("a.txt"), 0)));
        assert_eq!(open(&mut harness, "Removed: two"), Some((String::from("a.txt"), 2)), "the line now where it was");
        let line = harness.get(Role::Label, "Added: zero").rect;
        let text = |x: f32| fabric_ui::vec2(line.min.x + 70.0 + x, line.center().y);
        harness.drag_at(text(0.0), text(60.0), 4).step();
        assert!(harness.get(Role::Label, "Added: zero").text_selection.is_some());
        assert_eq!(git.borrow_mut().open_line.take(), None, "selecting isn't clicking");
        harness.click(Role::Label, "Removed: two").step();
        assert_eq!(git.borrow_mut().open_line.take(), None, "that click only took the selection away");
        harness.steps(60);
        harness.click(Role::Label, "Removed: two").step();
        assert!(git.borrow_mut().open_line.take().is_some());
    }

    /// Plugins' cards about the branch show under the status, as the web one's; an answer to an older load is left.
    #[tokio::test(flavor = "multi_thread")]
    async fn plugins_branch_cards_show_under_the_status() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        // (Once its own cards have been answered: a later answer to its own load would replace the ones given here)
        until(&git, &mut harness, |g| g.repo.is_some() && g.cards_load > 0 && g.cards_answered == g.cards_load).await;
        let load = git.borrow().cards_load;
        let card = |text: &str| json!([{ "id": "jira", "card": { "type": "stack", "children": [{ "type": "text", "text": text }] } }, { "id": "other", "card": null }]);
        if let Ok(mut inbox) = git.borrow().inbox.lock() {
            inbox.push(Incoming::Cards(load.wrapping_sub(1), Ok(card("Old card"))));
            inbox.push(Incoming::Cards(load, Ok(card("PROJ-7 Fix the login"))));
        }
        harness.step();
        harness.step();
        assert_eq!(git.borrow().cards.len(), 1);
        harness.get_label("PROJ-7 Fix the login");
        assert!(!harness.all(fabric_ui::Role::Label).iter().any(|n| n.label == "Old card"));
    }

    /// Plugins' notes about the file shown draw over its diff, their actions sent as from `gitFileNotes` with what
    /// they were asked about; an answer to an older ask, as for a file no longer shown, is dropped.
    #[tokio::test(flavor = "multi_thread")]
    async fn plugins_notes_about_the_file_shown_draw_over_its_diff() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.selected.is_some() && g.sides.is_some()).await;
        // (Asked again, so the services' own answers, with no plugins installed, are older)
        git.borrow_mut().notes_load = 1000;
        let input = json!({ "repo": "", "branch": "main", "path": "a.txt" });
        let notes = |text: &str| json!({ "input": input, "notes": [{ "id": "github", "card": { "type": "text", "text": text } }, { "id": "other", "error": "Offline" }] });
        if let Ok(mut inbox) = git.borrow().inbox.lock() {
            inbox.push(Incoming::Notes(999, Ok(notes("For another file"))));
            inbox.push(Incoming::Notes(1000, Ok(notes("2 review comments"))));
        }
        harness.step();
        harness.step();
        assert_eq!(git.borrow().notes.len(), 1);
        assert_eq!((git.borrow().notes[0].page.as_str(), Value::Object(git.borrow().notes[0].params.clone())), ("gitFileNotes", input.clone()));
        harness.get_label("2 review comments");
        assert!(!harness.all(fabric_ui::Role::Label).iter().any(|n| n.label == "For another file"));
    }

    /// A line a plugin adds to the commit message (or another screen's change) shows here, without losing what's
    /// being typed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_changed_elsewhere_shows_and_keeps_what_is_typed() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.repo.is_some()).await;
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        let set = |message: &str| {
            let args = Args::new(json!({ "id": id, "patch": { "set": { "_gitCommitMessages": { "": message } } }, "screen": "plugin" })).unwrap();
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await.unwrap() }
        };
        set("Fixes #12").await;
        until(&git, &mut harness, |g| g.message == "Fixes #12").await;
        // Typed here meanwhile: kept, with the line added
        git.borrow_mut().message = String::from("Fix the login");
        git.borrow_mut().message_changed = Some(Instant::now());
        set("Fixes #12\nCloses #3").await;
        until(&git, &mut harness, |g| g.message == "Fix the login\nCloses #3").await;
    }

    pub(super) async fn until(git: &Rc<RefCell<Git>>, harness: &mut Harness<'_>, done: impl Fn(&Git) -> bool) {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                harness.step();
                if done(&git.borrow()) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the services answered");
        crate::ui::settled(harness).await;
    }

    /// Steps until the screen has read all it reads on opening (the repos, the changes, their line counts, the
    /// remote's status) and drawn it: what's read later moves what's below it, so a test that points at a widget or
    /// compares places waits for this first (2026-12-09: the remote's status line, read late, moved the commit column
    /// down between a click's pointer arriving and its press).
    async fn loaded(git: &Rc<RefCell<Git>>, harness: &mut Harness<'_>) {
        until(git, harness, |g| g.repos.is_some() && g.changes_repo.is_some() && g.stats.is_some() && g.remote.is_some()).await;
        harness.steps(2);
    }

    /// Steps until the widget `role` `label` shows: what a plugin answers (its tickets, the format read) arrives off the
    /// window's thread (2026-12-09: clicked before it came, the click found nothing).
    async fn shown(harness: &mut Harness<'_>, role: Role, label: &str) {
        let started = std::time::Instant::now();
        while harness.query(role, label).is_none() {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "no {role:?} {label:?}: {}", harness.tree().dump());
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        crate::ui::settled(harness).await;
    }

    /// Trusting the project to commit keeps a project trusted meanwhile (2026-12-09: the whole trusted list as the
    /// screen last saw it was sent, after the other trust landed, dropping it).
    #[tokio::test(flavor = "multi_thread")]
    async fn trusting_the_project_keeps_one_trusted_meanwhile() {
        let (app, dir) = project().await;
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let git = Git::new(app.clone(), Arc::new(|| {}));
        // (What this screen would save waits behind this until it's let go)
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        let mut git = git;
        git.trust_project();
        taskproxy::commands::from_window(&app, "taskproxy", "trust_project", Args::new(json!({ "path": "/elsewhere", "screen": "test" })).unwrap()).await.unwrap();
        release.send(()).unwrap();
        let trusted = || taskproxy::shell_view::app_value(&app, "app-trusted-projects");
        tokio::time::timeout(Duration::from_secs(60), async {
            while !(trusted().as_array().is_some_and(|list| list.len() == 2 && list.contains(&json!(path)) && list.contains(&json!("/elsewhere")))) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("both trusted: {}", trusted()));
    }

    pub(super) fn screen(app: &AppCtx) -> (Rc<RefCell<Git>>, Harness<'static>) {
        let git = Rc::new(RefCell::new(Git::new(app.clone(), Arc::new(|| {}))));
        let drawn = git.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 800.0));
        (git, harness)
    }

    /// The commit message's and the review's Write with AI rows each open their own Instructions for AI, as the web
    /// rows do (2026-12-05: the native rows had no Instructions button).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_ai_rows_open_their_own_instructions_for_ai() {
        use crate::ai_instructions::LABEL;
        let (app, _dir) = project().await;
        let on = Args::new(json!({ "patch": { "set": { "app-ai-integrations": { "git": true, "review": true } } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", on).await.unwrap();
        let (git, mut harness) = screen(&app);
        // (No providers: their settings would be read with the keychain)
        git.borrow_mut().tabs.models = Some(Vec::new());
        until(&git, &mut harness, |g| g.changes.len() == 2).await;
        crate::ui::settle(&mut harness);
        assert!(harness.query(Role::Button, "Write with AI").is_some());
        crate::ui::settle(&mut harness);
        harness.click(Role::Button, LABEL);
        crate::ui::settle(&mut harness);
        harness.get(Role::Dialog, LABEL);
        assert!(harness.query(Role::Tab, "Commit Messages").is_some(), "the commit message's own instructions");
        assert!(harness.query(Role::Tab, "Code Reviews").is_none());
        crate::ui::settle(&mut harness);
        harness.click(Role::Button, "Done");
        crate::ui::settle(&mut harness);
        assert!(harness.query(Role::Dialog, LABEL).is_none(), "Done closes it");
        crate::ui::settle(&mut harness);
        harness.click(Role::Tab, "Review");
        crate::ui::settle(&mut harness);
        assert!(harness.query(Role::Button, "Review").is_some());
        crate::ui::settle(&mut harness);
        harness.click(Role::Button, LABEL);
        crate::ui::settle(&mut harness);
        assert!(harness.query(Role::Tab, "Code Reviews").is_some(), "the review's own instructions");
        assert!(harness.query(Role::Tab, "Commit Messages").is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_sync_buttons_sit_beside_the_status_lines_when_there_is_room_and_under_them_when_not() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.remote.is_some() && g.changes.len() == 2).await;
        harness.step();
        let remote = harness.all(Role::Label).into_iter().find(|n| n.label.starts_with("Remote URL:")).expect("the remote's line").rect;
        let files = harness.all(Role::Label).into_iter().find(|n| n.label.starts_with("Files to Commit:")).expect("the files' line").rect;
        let fetch = harness.get(Role::Button, "Fetch").rect;
        assert!(fetch.min.x > remote.max.x && fetch.center().y > remote.min.y && fetch.center().y < files.max.y, "beside the lines: {fetch:?} {remote:?} {files:?}");
        harness.set_size(vec2(600.0, 800.0)).step();
        harness.step();
        let files = harness.all(Role::Label).into_iter().find(|n| n.label.starts_with("Files to Commit:")).expect("the files' line").rect;
        assert!(harness.get(Role::Button, "Fetch").rect.min.y >= files.max.y, "under the lines when narrow");
        // A status's badges stay on the row with it
        let status = harness.all(Role::Label).into_iter().find(|n| n.label == "Sync Status:").expect("the sync status").rect;
        let badge = harness.all(Role::Label).into_iter().find(|n| n.rect.min.x > status.max.x - 1.0 && n.rect.min.y < status.max.y && n.rect.max.y > status.min.y);
        assert!(badge.is_some(), "the status's badge beside it");
    }

    /// In a phone's width the commit and the chosen file's changes show one at a time, the changes once a file is
    /// chosen, and the sync status wraps in the page (2026-12-23: the changes were a sliver at the edge, and the
    /// status ran past it).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_phones_width_shows_the_commit_or_a_files_changes_whole() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        harness.set_size(vec2(376.0, 900.0));
        until(&git, &mut harness, |g| g.remote.is_some() && g.changes.len() == 2 && g.sides.is_some()).await;
        harness.steps(2);
        assert!(harness.tree().find_label("Commit Message").is_some(), "the commit first: {}", harness.tree().dump());
        assert!(harness.query(Role::Button, "Open in Files").is_none(), "a file read on its own doesn't take the commit's place");
        let status = harness.all(Role::Label).into_iter().find(|n| n.label.starts_with("No remote")).expect("the sync status").rect;
        assert!(status.max.x <= 376.0, "in the page: {status:?}");
        git.borrow_mut().show_found("new.txt", 1, fabric_ui::widgets::Found::default());
        harness.steps(2);
        assert!(harness.query(Role::Button, "Open in Files").is_some(), "the changes: {}", harness.tree().dump());
        assert!(harness.tree().find_label("Commit Message").is_none());
        harness.click(Role::Button, "Commit").steps(2);
        assert!(harness.tree().find_label("Commit Message").is_some(), "back at the commit: {}", harness.tree().dump());
        // Wide again, both
        harness.set_size(vec2(1200.0, 900.0)).steps(2);
        assert!(harness.tree().find_label("Commit Message").is_some() && harness.query(Role::Button, "Open in Files").is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_commit_tab_is_drawn_below_the_top_rows_so_their_buttons_take_their_clicks() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes.len() == 2 && g.sides.is_some()).await;
        harness.step();
        // (2026-12-04: Commit's message and the changed files were drawn from the page's top, over these, so the
        // pointer reached whichever was drawn last)
        let overlap = |a: Rect, b: Rect| { let i = a.intersect(&b); i.width() > 0.0 && i.height() > 0.0 };
        let message = harness.get_label("Commit Message").rect;
        for top in ["Refresh", "Revert All", "Fetch", "Sync"] {
            assert!(!overlap(harness.get(Role::Button, top).rect, message), "{top} is under the message");
        }
        harness.click(Role::Button, "Revert All").step();
        assert_eq!(git.borrow().confirm, Some(Confirm::RevertAll));
        git.borrow_mut().confirm = None;
        harness.step();
        harness.click(Role::Button, "Force Pull").step();
        assert_eq!(git.borrow().confirm, Some(Confirm::ForcePull));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_arrow_keys_step_through_the_files_from_the_one_clicked() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes.len() == 2 && g.sides.is_some()).await;
        harness.step();
        harness.click(Role::ToggleButton, "Modify a.txt").step();
        harness.press(fabric_ui::Key::Down).step();
        assert_eq!(git.borrow().selected.as_deref(), Some("new.txt"));
        assert_eq!(harness.focused().map(|n| n.label), Some(String::from("Add new.txt")), "focus goes with it");
        // (Past the last, nothing moves)
        harness.press(fabric_ui::Key::Down).step();
        assert_eq!(git.borrow().selected.as_deref(), Some("new.txt"));
        harness.press(fabric_ui::Key::Up).step();
        assert_eq!(git.borrow().selected.as_deref(), Some("a.txt"));
    }

    /// Commit is reached by scrolling the commit column when what's above it is taller than the window (2026-12-08: the
    /// column didn't scroll, so with the Tickets panel open Commit was cut off at the window's bottom).
    #[tokio::test(flavor = "multi_thread")]
    async fn commit_scrolls_into_reach_when_the_column_is_taller_than_the_window() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        // (The column starts under the status and tabs, a little over 250 down: room for the message, not Commit, which
        // is drawn about 380 to 405 down. 2026-12-09: a window of 400 left Commit only 5 out of sight, and in sight
        // when a status line came late)
        const H: f32 = 360.0;
        harness.set_size(vec2(1200.0, H));
        until(&git, &mut harness, |g| g.changes.len() == 2 && g.remote.is_some()).await;
        git.borrow_mut().message = String::from("Change a");
        harness.step();
        let below = |harness: &Harness| harness.get(Role::Button, "Commit").rect.max.y > H;
        assert!(below(&harness), "Commit starts out of sight");
        for _ in 0..20 {
            if !below(&harness) {
                break;
            }
            let x = harness.get(Role::Button, "Commit").rect.center().x;
            harness.scroll_at(vec2(x, H - 20.0), vec2(0.0, -120.0));
        }
        assert!(!below(&harness), "scrolled into sight");
        harness.click(Role::Button, "Commit").step();
        until(&git, &mut harness, |g| g.changes.is_empty() && g.job().is_none()).await;
    }

    /// Each changed file's row is whole: its Revert or Delete ends above the next row's Include (2026-12-08: the list
    /// gave rows the theme's height, shorter than what's drawn in them, so each row's last pixels were cut off).
    #[tokio::test(flavor = "multi_thread")]
    async fn each_changed_files_row_is_drawn_whole() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        harness.set_size(vec2(1200.0, 1000.0));
        until(&git, &mut harness, |g| g.changes.len() == 2).await;
        harness.step();
        let changes: Vec<(String, String, bool)> = git.borrow().changes.iter().map(|c| (c.path.clone(), c.name.clone(), c.kind == ChangeKind::Add)).collect();
        let button = |harness: &Harness, (_, name, added): &(String, String, bool)| harness.get(Role::Button, &format!("{} {name}", if *added { "Delete" } else { "Revert" })).rect;
        let include = |harness: &Harness, (path, _, _): &(String, String, bool)| harness.get(Role::ComboBox, &format!("Include {path}")).rect;
        let (first, second) = (button(&harness, &changes[0]), include(&harness, &changes[1]));
        assert!(first.max.y <= second.min.y, "the first row's button ends above the next row: {first:?} {second:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn changes_show_their_sides_and_a_commit_takes_only_those_included() {
        let (app, dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| {
            g.changes.len() == 2 && g.sides.is_some()
        })
        .await;
        // The first is chosen, its two sides read
        let sides = git.borrow().sides.clone().unwrap().unwrap();
        assert_eq!(git.borrow().selected.as_deref(), Some("a.txt"));
        assert_eq!(
            sides
                .old
                .iter()
                .map(|(_, l)| l.as_str())
                .collect::<Vec<_>>(),
            vec!["one", "two", "three", ""]
        );
        assert_eq!(
            (sides.added.clone(), sides.removed.clone()),
            (vec![2], vec![2])
        );
        harness.step();
        assert!(
            harness
                .query(Role::Label, "Files to Commit: 2 of 2")
                .is_some()
        );
        // The new file left out, a message written, and Commit
        git.borrow_mut().set_include("new.txt", Inclusion::Exclude);
        git.borrow_mut().message = String::from("Change a");
        harness.step();
        harness.click(Role::Button, "Commit").step();
        until(&git, &mut harness, |g| {
            g.changes.len() == 1 && g.job().is_none() && g.message.is_empty()
        })
        .await;
        assert_eq!(git.borrow().changes[0].path, "new.txt");
        assert_eq!(
            git.borrow().changes[0].include,
            Inclusion::Exclude,
            "still left out"
        );
        assert_eq!(
            crate::repo_setup::subjects(&dir.path().join("repo")).first().map(String::as_str),
            Some("Change a")
        );
        // Delete new file asks first, in a dialog (2026-12-07: the question was a line above the tabs), and Cancel
        // keeps it; then deletes it
        harness.click(Role::Button, "Delete new.txt").step();
        assert_eq!(
            git.borrow().confirm,
            Some(Confirm::DeleteFile(String::from("new.txt")))
        );
        harness.step();
        assert!(harness.query(Role::Dialog, "Delete File?").is_some(), "asked in a dialog");
        harness.click(Role::Button, "Cancel").steps(2);
        assert_eq!(git.borrow().confirm, None);
        assert!(git.borrow().changes.iter().any(|c| c.path == "new.txt"), "kept");
        harness.click(Role::Button, "Delete new.txt").steps(2);
        harness.click(Role::Button, "Delete").step();
        until(&git, &mut harness, |g| {
            g.changes.is_empty() && g.changes_repo.is_some()
        })
        .await;
        assert!(!dir.path().join("repo/new.txt").exists());
    }

    /// A link from a preview that can't be opened says why in the screen's note (2026-12-09: the failure was dropped).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_link_that_cant_be_opened_says_why() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.repo.is_some()).await;
        git.borrow_mut().open_link("http://");
        until(&git, &mut harness, |g| g.note.as_ref().is_some_and(|(note, variant)| note.contains("isn't a web address") && *variant == Variant::Error)).await;
    }

    /// Stash clears the commit message only once the changes are stashed: a stash refused (only untracked files, which
    /// it leaves) keeps it, and says why (2026-12-09: it was cleared and kept cleared before the stash answered).
    #[tokio::test(flavor = "multi_thread")]
    async fn stash_keeps_the_message_when_the_stash_fails() {
        let (app, dir) = project().await;
        // (Only the untracked file left)
        std::fs::write(dir.path().join("repo/a.txt"), "one\ntwo\nthree\n").unwrap();
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes.len() == 1).await;
        loaded(&git, &mut harness).await;
        crate::ui::settled(&mut harness).await;
        git.borrow_mut().message = String::from("Keep me");
        git.borrow_mut().keep_message();
        crate::ui::settled(&mut harness).await;
        harness.click(Role::Button, "Stash");
        crate::ui::settled(&mut harness).await;
        assert!(git.borrow().note.as_ref().is_some_and(|(_, variant)| *variant == Variant::Error), "{:?}", git.borrow().note);
        assert_eq!(git.borrow().message, "Keep me");
        let repo = git.borrow().repo.clone().unwrap();
        assert_eq!(git.borrow().data("_gitCommitMessages")[repo.as_str()], "Keep me", "not kept cleared");
        // Stashed: it goes with the stash
        std::fs::write(dir.path().join("repo/a.txt"), "one\n2\nthree\n").unwrap();
        git.borrow_mut().receive(Incoming::Done { result: Ok(String::new()), reload: Reload::Changes });
        until(&git, &mut harness, |g| g.changes.len() == 2).await;
        crate::ui::settled(&mut harness).await;
        harness.click(Role::Button, "Stash");
        crate::ui::settled(&mut harness).await;
        assert!(git.borrow().note.as_ref().is_some_and(|(_, variant)| *variant == Variant::Success), "{:?}", git.borrow().note);
        assert_eq!(git.borrow().message, "");
    }

    /// Files left out of the commit stay left out when the changes are read again after an action (2026-12-09: a
    /// revert, delete, stash, pull, sync or branch action read them again with none left out, and the next commit took
    /// them).
    #[tokio::test(flavor = "multi_thread")]
    async fn files_left_out_stay_left_out_when_the_changes_are_read_again() {
        let (app, dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes.len() == 2).await;
        git.borrow_mut().set_include("new.txt", Inclusion::Exclude);
        std::fs::write(dir.path().join("repo/third.txt"), "third\n").unwrap();
        git.borrow_mut().receive(Incoming::Done { result: Ok(String::new()), reload: Reload::Changes });
        until(&git, &mut harness, |g| g.changes.len() == 3).await;
        let include = |path: &str| git.borrow().changes.iter().find(|c| c.path == path).map(|c| c.include);
        assert_eq!(include("new.txt"), Some(Inclusion::Exclude), "still left out");
        assert_eq!(include("third.txt"), Some(Inclusion::Include));
        std::fs::write(dir.path().join("repo/fourth.txt"), "fourth\n").unwrap();
        git.borrow_mut().receive(Incoming::Done { result: Ok(String::new()), reload: Reload::Branches });
        until(&git, &mut harness, |g| g.changes.len() == 4).await;
        assert_eq!(include("new.txt"), Some(Inclusion::Exclude), "still left out after a branch action");
    }

    /// While a commit is made, what it's doing and its Cancel show at the right, in Commit's place, beside the switches
    /// (2026-12-07: they showed on a row of their own at the left, under the empty space Commit left).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_commit_being_made_shows_its_cancel_in_commits_place() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        // (Wide enough for the switches, what it's doing and Cancel on one row, as a desktop window is)
        harness.set_size(vec2(2400.0, 900.0));
        until(&git, &mut harness, |g| g.changes.len() == 2).await;
        loaded(&git, &mut harness).await;
        git.borrow_mut().message = String::from("Change a");
        harness.steps(3);
        let commit = harness.get(Role::Button, "Commit").rect;
        // (A job running Run Before Commit, as the commit queue says one is)
        let path = taskproxy::shell_view::open_project(&app).unwrap().path;
        let repo = git.borrow().repo.clone();
        git.borrow_mut().jobs = json!({ "active": [{ "id": "j1", "projectPath": path, "repo": repo, "state": "script", "script": { "path": "PowerShell/Publish.ps1" } }] });
        harness.step();
        assert!(harness.query(Role::Button, "Commit").is_none());
        let cancel = harness.get(Role::Button, "Cancel").rect;
        let running = harness.get(Role::Label, "Running PowerShell/Publish.ps1").rect;
        let sync = harness.get(Role::Switch, "Sync after commit").rect;
        assert!((cancel.max.x - commit.max.x).abs() < 1.0 && (cancel.center().y - commit.center().y).abs() < 1.0, "in Commit's place: {cancel:?} {commit:?}");
        assert!(running.max.x <= cancel.min.x && running.min.x >= sync.max.x - 1.0 && running.min.y < cancel.max.y && running.max.y > cancel.min.y, "between the switches and Cancel: {running:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn ignore_files_are_edited_and_checked_tokens_saved_by_scope_and_a_file_opened_in_files()
    {
        let (app, dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes.len() == 2).await;
        git.borrow_mut().tab = Tab::Ignore;
        git.borrow_mut().tab_opened();
        until(&git, &mut harness, |g| g.tabs.ignore_saved.is_some()).await;
        harness.step();
        assert!(
            harness
                .query(
                    Role::Label,
                    "This file is empty or not made yet. Save to write it."
                )
                .is_some()
        );
        git.borrow_mut().tabs.ignore_text = String::from("new.txt\n");
        harness.step();
        harness.click(Role::Button, "Save").step();
        // (new.txt is ignored now, and .gitignore itself is new)
        until(&git, &mut harness, |g| {
            !g.changes.iter().any(|c| c.path == "new.txt")
                && g.changes.iter().any(|c| c.path == ".gitignore")
        })
        .await;
        assert_eq!(
            std::fs::read_to_string(dir.path().join("repo/.gitignore")).unwrap_or_default(),
            "new.txt\n"
        );
        // What saving did is said in the tab, by its buttons, not above the tabs
        until(&git, &mut harness, |g| g.tabs.said.is_some()).await;
        let said = git.borrow().tabs.said.clone();
        assert!(matches!(&said, Some((Tab::Ignore, _, Variant::Success))), "{said:?}");
        assert!(git.borrow().note.is_none());
        harness.step();
        harness.get_label(&said.map(|s| s.1).unwrap_or_default());
        git.borrow_mut().tabs.check_path = String::from("new.txt");
        // (Room for the whole tab, Check at its end)
        harness.set_size(vec2(1200.0, 1200.0)).step();
        harness.step();
        harness.click(Role::Button, "Check").step();
        until(&git, &mut harness, |g| g.tabs.checked.is_some()).await;
        assert_eq!(
            git.borrow().tabs.checked.as_deref(),
            Some("new.txt is ignored: git will not add it.")
        );
        // A token saved for the project, with its server named as tokens are kept
        git.borrow_mut().tab = Tab::Auth;
        git.borrow_mut().tabs.token = String::from("secret-token");
        git.borrow_mut().tabs.token_host = String::from("https://GitHub.com/");
        harness.step();
        harness.click(Role::Button, "Save Token").step();
        until(&git, &mut harness, |g| {
            g.data("git_pat") == json!("secret-token")
        })
        .await;
        assert_eq!(git.borrow().data("git_pat_host"), json!("github.com"));
        harness.step();
        harness.get_label("PAT successfully saved to project scope.");
        // Open in Files names the file for Files
        git.borrow_mut().tab = Tab::Commit;
        git.borrow_mut().select(".gitignore");
        harness.step();
        git.borrow_mut().open_in_files("a.txt");
        until(&git, &mut harness, |g| {
            g.data("_explorer")["active"] == json!("a.txt")
        })
        .await;
        assert!(git.borrow().open_files);
    }

    /// Run Before Commit asks to trust the project, runs the script with its values, and has Terminals show its run.
    #[tokio::test(flavor = "multi_thread")]
    async fn run_before_commit_asks_to_trust_the_project_then_runs_the_script_with_its_values() {
        let (app, dir) = project().await;
        // (PowerShell played: what it was asked to run is checked)
        let runs = crate::testing::play_pwsh(&app, |_, _| 0);
        let root = dir.path().join("repo");
        std::fs::write(
            root.join("check.ps1"),
            "param([Parameter(Mandatory)][string]$Name)\nSet-Content -Path ran.txt -Value $Name\n",
        )
        .unwrap();
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| {
            g.changes.len() == 3 && !g.tabs.scripts.is_empty()
        })
        .await;
        assert!(
            git.borrow()
                .tabs
                .scripts
                .contains(&String::from("check.ps1"))
        );
        git.borrow_mut()
            .choose_script(Some(String::from("check.ps1")));
        until(&git, &mut harness, |g| {
            g.tabs.script.as_ref().is_some_and(|(_, p)| p.is_some())
        })
        .await;
        git.borrow_mut().message = String::from("Checked");
        harness.step();
        // A value it needs, missing
        harness.click(Role::Button, "Commit").step();
        assert!(
            git.borrow()
                .note
                .as_ref()
                .is_some_and(|(n, _)| n.starts_with("Fill in Name"))
        );
        git.borrow_mut().set_before_commit(
            None,
            Some(json!({ "Name": "Erik" }).as_object().unwrap().clone()),
        );
        until(&git, &mut harness, |g| {
            g.before_commit_values().contains_key("Name")
        })
        .await;
        harness.click(Role::Button, "Commit").step();
        assert!(git.borrow().trust);
        harness
            .click(Role::Button, "Trust Project and Commit")
            .step();
        until(&git, &mut harness, |g| {
            g.job().is_none() && g.message.is_empty()
        })
        .await;
        let ran = runs.lock().unwrap().first().cloned().expect("the script ran before the commit");
        assert!(ran.script.contains("& './check.ps1' -Name 'Erik'"), "{ran:?}");
        // Its run, for Terminals to show, as the web Git Controller opened it (2026-12-08: the native one didn't)
        let open = taskproxy::shell_view::open_project(&app).unwrap().id;
        assert_eq!(git.borrow().started, Some((taskproxy::shell_view::BEFORE_COMMIT_TERMINAL.to_string(), open)));
        assert_eq!(ran.cwd, root);
        assert_eq!(crate::repo_setup::subjects(&root).first().map(String::as_str), Some("Checked"));
    }

    /// In a protected environment, Run Before Commit is asked about first, naming it; Yes runs it and commits.
    #[tokio::test(flavor = "multi_thread")]
    async fn run_before_commit_in_a_protected_environment_asks_first() {
        let (app, dir) = project().await;
        let runs = crate::testing::play_pwsh(&app, |_, _| 0);
        let root = dir.path().join("repo");
        std::fs::write(root.join("check.ps1"), "Write-Host checked\n").unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        let call = |name: &'static str, args: Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, "taskproxy", name, Args::new(args).unwrap()).await.unwrap() }
        };
        call("patch_app_data", json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" })).await;
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        call("patch_project_data", json!({ "id": id, "patch": { "set": { "_environments": [{ "name": "prod", "protected": true }] } }, "screen": "test" })).await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes.len() == 3 && !g.tabs.scripts.is_empty()).await;
        git.borrow_mut().choose_script(Some(String::from("check.ps1")));
        until(&git, &mut harness, |g| g.tabs.script.as_ref().is_some_and(|(_, p)| p.is_some())).await;
        git.borrow_mut().message = String::from("Checked");
        harness.step();
        harness.click(Role::Button, "Commit").steps(2);
        harness.get(Role::AlertDialog, "Use prod?");
        assert!(git.borrow().job().is_none() && runs.lock().unwrap().is_empty(), "nothing sent until asked");
        harness.click(Role::Button, "Yes, in prod").step();
        until(&git, &mut harness, |g| g.job().is_none() && g.message.is_empty()).await;
        assert!(!runs.lock().unwrap().is_empty(), "the script ran once confirmed");
        assert_eq!(crate::repo_setup::subjects(&root).first().map(String::as_str), Some("Checked"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_ci_run_going_is_checked_again_and_one_done_isnt() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes_repo.is_some()).await;
        git.borrow_mut().receive(Incoming::RepoStatus(
            json!({ "ci": { "": { "state": "running" } } }),
        ));
        assert!(git.borrow().ci_again.is_some());
        git.borrow_mut().receive(Incoming::RepoStatus(
            json!({ "ci": { "": { "state": "success" } } }),
        ));
        assert!(git.borrow().ci_again.is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_missing_token_opens_auth_to_give_one() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes_repo.is_some()).await;
        git.borrow_mut().receive(Incoming::Done {
            result: Err(String::from("Credentials Missing/Invalid")),
            reload: Reload::Nothing,
        });
        assert_eq!(git.borrow().tab, Tab::Auth);
        harness.step();
        assert!(harness.query(Role::Button, "Save Token").is_some());
    }

    /// A repo moved here from another project is pulled with that project's token, once chosen in the Auth tab.
    #[tokio::test(flavor = "multi_thread")]
    async fn another_projects_token_is_used_from_the_auth_tab() {
        let (app, dir) = project().await;
        let here = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let old = dir.path().join("old").to_string_lossy().replace('\\', "/");
        std::fs::create_dir_all(&old).unwrap();
        for (name, path) in [("Repo", &here), ("Old", &old)] {
            taskproxy::shell_view::testing::remember_project(&app, name, path);
        }
        let open = async |name: &str, path: &str| {
            let args = Args::new(json!({ "project": { "name": name, "path": path } })).unwrap();
            taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap()["id"].as_str().unwrap().to_string()
        };
        let id = open("Old", &old).await;
        let args = Args::new(json!({ "id": id, "patch": { "set": { "git_pat": "ghp_of_the_old_project" } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", args).await.unwrap();
        open("Repo", &here).await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes_repo.is_some()).await;
        git.borrow_mut().tab = Tab::Auth;
        let started = std::time::Instant::now();
        while harness.query(Role::Button, "Use Its Token").is_none() {
            assert!(started.elapsed() < Duration::from_secs(60), "{}", harness.tree().dump());
            harness.step();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(!harness.tree().dump().contains("ghp_of"), "its value is never shown");
        harness.click(Role::Button, "Use Its Token").step();
        until(&git, &mut harness, |g| g.data("git_pat") == json!("ghp_of_the_old_project") && !g.tabs.token_global).await;
        harness.step();
        harness.get_label("This project now uses Old's Git token, saved at Project Level.");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_token_that_cant_see_the_repo_opens_auth_and_says_why() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes_repo.is_some()).await;
        let why = "The Git token can't see this repo, or the repo isn't at its remote URL any more.";
        git.borrow_mut().receive(Incoming::Done { result: Err(String::from(why)), reload: Reload::Nothing });
        assert_eq!(git.borrow().tab, Tab::Auth);
        assert!(git.borrow().note.as_ref().is_some_and(|(said, _)| said == why));
        harness.step();
        assert!(harness.query(Role::Button, "Save Token").is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn branches_are_made_switched_to_and_deleted_unmerged_only_when_asked_again() {
        let (app, dir) = project().await;
        let root = dir.path().join("repo");
        crate::repo_setup::TEST.restore(&root).unwrap();
        std::fs::remove_file(root.join("new.txt")).unwrap();
        let (git_screen, mut harness) = screen(&app);
        until(&git_screen, &mut harness, |g| {
            g.changes_repo.is_some() && g.tabs.branches.is_some()
        })
        .await;
        loaded(&git_screen, &mut harness).await;
        git_screen.borrow_mut().tab = Tab::Branches;
        harness.step();
        harness.click(Role::Button, "New from main").step();
        git_screen.borrow_mut().branch_name = String::from("feature");
        harness.step();
        harness.click(Role::Button, "Create").step();
        until(&git_screen, &mut harness, |g| {
            g.tabs
                .branches
                .as_ref()
                .and_then(|b| b.as_ref().ok())
                .is_some_and(|b| b["branches"].as_array().is_some_and(|l| l.len() == 2))
        })
        .await;
        // Made from main, it's the branch checked out; a commit only on it, then back to main
        assert_eq!(
            git_screen.borrow().tabs.branches.clone().unwrap().unwrap()["currentBranch"],
            "feature"
        );
        std::fs::write(root.join("f.txt"), "f\n").unwrap();
        crate::repo_setup::TEST.commit_all(&root, "On feature").unwrap();
        git_screen.borrow_mut().load_branches();
        until(&git_screen, &mut harness, |g| {
            g.tabs
                .branches
                .as_ref()
                .and_then(|b| b.as_ref().ok())
                .is_some()
        })
        .await;
        harness.step();
        harness.click(Role::Button, "Switch to main").step();
        until(&git_screen, &mut harness, |g| {
            g.tabs
                .branches
                .as_ref()
                .and_then(|b| b.as_ref().ok())
                .is_some_and(|b| b["currentBranch"] == "main")
        })
        .await;
        harness.step();
        // Deleting feature asks again, as it isn't merged
        harness.click(Role::Button, "Delete feature").step();
        harness.click(Role::Button, "Delete").step();
        until(&git_screen, &mut harness, |g| {
            matches!(g.confirm, Some(Confirm::DeleteUnmerged(..)))
        })
        .await;
        harness.step();
        harness.click(Role::Button, "Delete Anyway").step();
        until(&git_screen, &mut harness, |g| {
            g.tabs
                .branches
                .as_ref()
                .and_then(|b| b.as_ref().ok())
                .is_some_and(|b| b["branches"].as_array().is_some_and(|l| l.len() == 1))
        })
        .await;
    }

    /// The Queue lists the jobs going and those ended in tables, each going one with its Cancel, named by its message,
    /// and Finished only once one has.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_queue_lists_jobs_in_tables_with_their_cancel() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes_repo.is_some()).await;
        let job = |id: &str, message: &str, state: &str| json!({ "id": id, "projectName": "Demo", "projectPath": "/nowhere", "repo": "", "message": message, "syncAfter": true, "state": state, "place": 2 });
        let mut done = job("3", "Ended one", "finished");
        done["outcome"] = json!({ "state": "Committed", "text": "Committed 2 files." });
        done["endedAt"] = json!(1_765_100_000_000_i64);
        git.borrow_mut().receive(Incoming::Jobs(json!({ "rev": 1, "active": [job("1", "Fix the login\nMore", "queued"), job("2", "Being made", "committing")], "finished": [] })));
        git.borrow_mut().tab = Tab::Queue;
        harness.step();
        harness.get(Role::Table, "Queued and Running");
        harness.get(Role::Button, "Cancel Fix the login");
        harness.get_label("Queued, number 2");
        // (Being committed: too late to cancel)
        assert!(harness.query(Role::Button, "Cancel Being made").is_none());
        assert!(harness.query(Role::Table, "Finished").is_none());
        git.borrow_mut().receive(Incoming::Jobs(json!({ "rev": 2, "active": [], "finished": [done] })));
        harness.step();
        harness.get(Role::Table, "Finished");
        harness.get_label("Committed 2 files.");
        harness.get_label("No commits are queued or running. Turn on Queue beside Commit to queue them.");
    }

    /// The Git Controller leads to Git Across Repos, with a project open or not.
    #[tokio::test(flavor = "multi_thread")]
    async fn git_across_repos_is_a_click_away() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let (git, mut harness) = screen(&app);
        harness.step();
        harness.click(Role::Button, "Git Across Repos").step();
        assert_eq!(git.borrow_mut().navigate.take().as_deref(), Some("/repos"));
    }

    /// The header holds the Git Controller's links as buttons at the right of its title, and the toolbar's buttons
    /// stay within the page however narrow it is: beside the repo picker with room, under it at the right without
    /// (2026-12-08: the Repo row ran past the page's right edge, and the links were a row of their own).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_header_holds_the_links_and_the_toolbar_stays_within_the_page() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.repos.is_some() && g.changes.len() == 2).await;
        harness.step();
        let title = harness.get(Role::Heading, "Git Controller").rect;
        for link in ["Open in GitKraken", "Open in VS Code", "Git Across Repos"] {
            let r = harness.get(Role::Button, link).rect;
            assert!(r.min.x > title.max.x && r.min.y < title.max.y, "{link} on the title's row at its right: {r:?} {title:?}");
        }
        assert!(harness.query(Role::Link, "Git Across Repos").is_none(), "no row of links");
        for width in [1200.0, 700.0, 420.0] {
            harness.set_size(vec2(width, 800.0)).step();
            harness.step();
            let repo = harness.get(Role::ComboBox, "Repo").rect;
            let order: Vec<Rect> = ["Refresh", "Stash", "Pop Stash", "Revert All"].iter().map(|b| harness.get(Role::Button, b).rect).collect();
            for (b, r) in ["Repo"].iter().zip([repo]).chain(["Refresh", "Stash", "Pop Stash", "Revert All"].iter().zip(order.iter().copied())) {
                assert!(r.max.x <= width + 0.5, "{b} within the page at {width}: {r:?}");
            }
            assert!(order.windows(2).all(|w| w[0].min.x < w[1].min.x || w[0].min.y < w[1].min.y), "Revert All last at {width}");
        }
    }

    /// A Run Before Commit script's switches each stay whole on a row: one that doesn't fit what's left of the row
    /// starts the next (2026-12-08: "SkipScreenshots" broke mid-word at the row's end).
    #[tokio::test(flavor = "multi_thread")]
    async fn run_before_commit_switches_stay_whole_on_their_rows() {
        let (app, dir) = project().await;
        let root = dir.path().join("repo");
        std::fs::write(root.join("publish.ps1"), "param([string]$Version = 'patch', [switch]$SkipTests, [switch]$SkipScreenshots, [switch]$WaitForScreenshots, [switch]$NoCommit)\n").unwrap();
        let (git, mut harness) = screen(&app);
        harness.set_size(vec2(1000.0, 800.0));
        until(&git, &mut harness, |g| !g.tabs.scripts.is_empty()).await;
        git.borrow_mut().choose_script(Some(String::from("publish.ps1")));
        until(&git, &mut harness, |g| g.tabs.script.as_ref().is_some_and(|(_, p)| p.is_some())).await;
        harness.step();
        let names = ["SkipTests", "SkipScreenshots", "WaitForScreenshots", "NoCommit"];
        let rects: Vec<_> = names.iter().map(|name| harness.get(Role::CheckBox, name).rect).collect();
        for (name, r) in names.iter().zip(&rects) {
            assert!(r.max.x <= harness.get_label("Commit Message").rect.max.x + 0.5, "{name} within the files' pane: {r:?}");
        }
        // Each on one row: two on different rows never share any height (one broken across rows would reach into the
        // next one's)
        for (a, ra) in names.iter().zip(&rects) {
            for (b, rb) in names.iter().zip(&rects) {
                let same_row = (ra.min.y - rb.min.y).abs() < 0.5;
                assert!(same_row || ra.max.y <= rb.min.y + 0.5 || rb.max.y <= ra.min.y + 0.5, "{a} and {b} each on one row: {ra:?} {rb:?}");
            }
        }
        // The choice right after its label, and the parameters sharing rows (2026-12-08: the choice sat half the row
        // away from its label, and Version took a row of its own)
        harness.set_size(vec2(2200.0, 800.0));
        harness.steps(2);
        let pane = harness.get_label("Commit Message").rect;
        let choice = harness.get(Role::ComboBox, "Run Before Commit").rect;
        assert!(choice.min.x < pane.center().x, "right after its label, not a column across the pane: {choice:?} in {pane:?}");
        let version = harness.get(Role::TextInput, "Version").rect;
        assert!(version.min.y < choice.max.y && version.max.y > choice.min.y, "Version beside the choice: {version:?} {choice:?}");
        let first = harness.get(Role::CheckBox, "SkipTests").rect;
        assert!(first.min.y < version.max.y && first.max.y > version.min.y, "Version and the switches on one row: {version:?} {first:?}");
    }

    /// A branch made elsewhere, as by the Jira plugin's Create Branch, shows without Refresh, by its name though it
    /// tracks none yet, and a file left out of the commit stays out (2026-12-28: the branch before it went on showing).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_branch_made_elsewhere_shows_by_itself() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        loaded(&git, &mut harness).await;
        until(&git, &mut harness, |g| g.tabs.branches.is_some()).await;
        let repo = git.borrow().repo.clone().unwrap();
        git.borrow_mut().changes.iter_mut().find(|c| c.path == "new.txt").unwrap().include = Inclusion::Exclude;
        let args = Args::new(json!({ "repo": repo, "branch": "P-1-fix", "baseBranch": "" })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "git_create_branch", args).await.unwrap();
        taskproxy::shell_view::testing::send_event(&app, "git-head-changed", json!({ "repo": "another" }));
        harness.steps(2);
        assert_ne!(git.borrow().remote.as_ref().unwrap().as_ref().unwrap()["branch"], "P-1-fix", "another repo's isn't this one's");
        taskproxy::shell_view::testing::send_event(&app, "git-head-changed", json!({ "repo": repo }));
        until(&git, &mut harness, |g| matches!(&g.remote, Some(Ok(remote)) if remote["branch"] == "P-1-fix")).await;
        harness.steps(2);
        assert!(harness.tree().dump().contains("P-1-fix"), "{}", harness.tree().dump());
        assert!(git.borrow().excluded().contains("new.txt"));
    }

    /// New Branch at the right of the Branches title asks for a name in a dialog, Create pressable only once it has one.
    #[tokio::test(flavor = "multi_thread")]
    async fn new_branch_asks_for_its_name_in_a_dialog() {
        let (app, dir) = project().await;
        let root = dir.path().join("repo");
        crate::repo_setup::TEST.restore(&root).unwrap();
        std::fs::remove_file(root.join("new.txt")).unwrap();
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes_repo.is_some() && g.tabs.branches.is_some()).await;
        git.borrow_mut().tab = Tab::Branches;
        harness.step();
        harness.click(Role::Button, "New Branch").steps(2);
        harness.get(Role::Dialog, "New Branch");
        assert!(harness.get(Role::Button, "Create").disabled, "nothing to create yet");
        harness.get_label("Give the branch a name to create it.");
        harness.click(Role::Button, "Cancel").steps(2);
        assert_eq!(git.borrow().confirm, None);
    }

    /// A ticket plugin's tickets are offered beside the commit message: one chosen goes at the message's start and
    /// is sent with the commit, for its note once pushed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_ticket_chosen_names_itself_in_the_message_and_goes_with_the_commit() {
        let (app, _dir) = project().await;
        let manifest = json!({ "id": "tracker", "name": "Tracker", "version": "2.3.0", "apiVersion": 1, "description": "", "category": "issue-tracking", "icon": "ticket", "permissions": {}, "pages": [], "contributes": ["tickets"] });
        taskproxy::shell_view::testing::show_plugins(
            &app,
            vec![manifest],
            |_, _, _| Value::Null,
            |_, request| {
                if request.get("tickets").is_some() {
                    json!([{ "key": "PROJ-1", "title": "Fix the login", "url": "https://example.com/PROJ-1" }])
                } else if request.get("ticketMoves").is_some() {
                    json!([{ "id": "31", "name": "In Review" }])
                } else {
                    json!({})
                }
            },
            |_| Vec::new(),
            json!([]),
        )
        .unwrap();
        let (git, mut harness) = screen(&app);
        // (Tall enough that the tickets listed under the message are never below the window, whatever loads above)
        harness.set_size(vec2(1200.0, 2400.0));
        loaded(&git, &mut harness).await;
        git.borrow_mut().message = String::from("Fix the login");
        let started = std::time::Instant::now();
        while harness.query(Role::Button, "Tickets").is_none() {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{}", harness.tree().dump());
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        harness.click(Role::Button, "Tickets").step();
        shown(&mut harness, Role::Button, "PROJ-1 Fix the login").await;
        harness.click(Role::Button, "PROJ-1 Fix the login").step();
        assert_eq!(git.borrow().message, "PROJ-1 Fix the login");
        assert_eq!(git.borrow().tickets.for_commit(), json!([{ "plugin": "tracker", "key": "PROJ-1" }]));
        harness.get(Role::Button, "Tickets (1)");
        // Where it moves once pushed, as its plugin offers
        until(&git, &mut harness, |g| !g.tickets.moves.is_empty()).await;
        harness.step();
        harness.click(Role::ComboBox, "Once pushed, move PROJ-1 to").steps(2);
        harness.click(Role::ListBoxOption, "In Review").step();
        assert_eq!(git.borrow().tickets.for_commit(), json!([{ "plugin": "tracker", "key": "PROJ-1", "moveTo": "31" }]));
    }

    /// The team's format is chosen beside the tickets and saved with the project: a ticket chosen then goes where it
    /// says, here as a trailer line.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_teams_ticket_format_is_saved_with_the_project_and_used() {
        let (app, dir) = project().await;
        let manifest = json!({ "id": "tracker", "name": "Tracker", "version": "2.3.0", "apiVersion": 1, "description": "", "category": "issue-tracking", "icon": "ticket", "permissions": {}, "pages": [], "contributes": ["tickets"] });
        taskproxy::shell_view::testing::show_plugins(
            &app,
            vec![manifest],
            |_, _, _| Value::Null,
            |_, request| if request.get("tickets").is_some() { json!([{ "key": "PROJ-1", "title": "Fix the login", "url": "https://example.com/PROJ-1" }]) } else { json!({}) },
            |_| Vec::new(),
            json!([]),
        )
        .unwrap();
        let (git, mut harness) = screen(&app);
        harness.set_size(vec2(1200.0, 2400.0));
        loaded(&git, &mut harness).await;
        git.borrow_mut().message = String::from("Fix the login");
        let started = std::time::Instant::now();
        while harness.query(Role::Button, "Tickets").is_none() {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{}", harness.tree().dump());
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        harness.click(Role::Button, "Tickets").step();
        shown(&mut harness, Role::RadioButton, "Trailer Line").await;
        harness.click(Role::RadioButton, "Trailer Line").step();
        harness.click(Role::Button, "Save Format").step();
        let file = dir.path().join("repo").join(tickets::FORMAT_FILE);
        until(&git, &mut harness, |g| g.tickets.format_read.place == "trailer").await;
        assert!(std::fs::read_to_string(&file).unwrap().contains("\"trailer\""));
        shown(&mut harness, Role::Button, "PROJ-1 Fix the login").await;
        harness.click(Role::Button, "PROJ-1 Fix the login").step();
        assert_eq!(git.borrow().message, "Fix the login\n\nRefs: PROJ-1");
    }

    /// The repo chosen opens in GitKraken, and the project in VS Code, started as the user would start them.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_repo_opens_in_gitkraken_and_the_project_in_vs_code() {
        let (app, _dir) = project().await;
        let played = taskproxy::os::play(&app);
        played.program("gitkraken", |_| 0).program("code", |_| 0);
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.changes_repo.is_some()).await;
        harness.click(Role::Button, "Open in GitKraken").step();
        harness.click(Role::Button, "Open in VS Code").step();
        let started = std::time::Instant::now();
        while played.calls_of("gitkraken").is_empty() || played.calls_of("code").is_empty() {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "started: {:?}", played.calls());
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(played.calls_of("gitkraken")[0].args[0], "--path");
        assert_eq!(played.calls_of("code")[0].args.len(), 1, "the project's folder");
    }

    #[test]
    fn the_status_reads_as_the_web_ones_badges_do() {
        assert_eq!(
            shown_url("https://me:token@github.com/a/b.git"),
            "https://github.com/a/b.git"
        );
        assert_eq!(
            shown_url("git@github.com:a/b.git"),
            "git@github.com:a/b.git"
        );
        assert_eq!(
            sync_status(&json!({ "hasUpstream": true, "ahead": 0, "behind": 0 })).0,
            "Up to date with remote"
        );
        assert_eq!(
            sync_status(&json!({ "hasUpstream": true, "ahead": 2, "behind": 0 })).0,
            "2 Commits Ahead (Pending Push)"
        );
        assert_eq!(
            sync_status(&json!({ "hasUpstream": true, "ahead": 1, "behind": 1 })).0,
            "1 Commit Ahead (Pending Push), 1 Commit Behind (Pending Pull)"
        );
        assert_eq!(
            sync_status(&json!({ "hasUpstream": false })).1,
            Variant::Error
        );
        assert_eq!(repo_name(""), "Root");
        assert_eq!(repo_name("libs/core"), "core");
        assert_eq!(
            repo_markers(
                &json!({ "changes": 3, "ahead": 1 }),
                &json!({ "state": "success" })
            ),
            "CI passed, 3 changed, 1 ahead"
        );
    }
}
