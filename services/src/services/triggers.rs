//! Scripts that run on their own: a project's triggers, listed in `.taskproxy/triggers.json` and committed with it,
//! each running a `.ps1` of the project or a command when its moment comes: a schedule (at a time each day, on
//! weekdays only, or every so many minutes), files matching a pattern changing, a git event (a pull, a checkout or a
//! commit, optionally only when files matching a pattern changed), new log entries matching a search of the logs
//! indexed on the Logs page, a CI pipeline finishing (failed, passed, or either) for a repo's pushed commit, the
//! project opening, or Task Proxy opening (`app_opened`: every saved project's, each in its own project). Or a trigger
//! runs one of this computer's favorite scripts, as the favorites bar runs it, or a script block (PowerShell or ` ```proxsh `)
//! on one of the project's pages (`page`), filled and run as the page's Run button runs it. Each computer turns on
//! the triggers it runs (`_triggersOn` in the project's values here, never committed), so a teammate's never run
//! unasked; they run only in trusted projects; `app-triggers-paused` pauses them all. A trigger's runs queue in its
//! terminal (`Trigger: {name}`) rather than overlap, and the run says what started it.
//!
//! Schedules, files, git events and CI pipelines are watched in every trusted saved project with triggers turned on
//! here, whichever project is open, and each runs in its own project (`tick`), never on its own in a protected
//! environment; each project keeps what's watched for it (its HEAD, files, pipelines) when another opens. Some moments
//! are the open project's only: the project opening; new log entries (the Logs page indexes the open project's logs);
//! new tickets (the ticket plugins are set up for the open project); agents' own moments (agents work in the open
//! project); and telling the team of a pipeline (its settings are the open project's). A saved project's CI is asked
//! with its own saved token, else the global one.
//!
//! ```json
//! { "triggers": [
//!   { "id": "styles", "name": "Build styles", "run": "npm run styles", "files": "src/**/*.scss" },
//!   { "id": "deps", "name": "Install packages", "run": "npm ci", "git": ["pull", "checkout"], "changed": "package-lock.json" },
//!   { "id": "morning", "name": "Morning update", "run": "scripts/update.ps1", "schedule": { "at": "08:30", "weekdays": true } }
//! ] }
//! ```

use crate::app::AppCtx;
use chrono::{Datelike, NaiveDateTime, NaiveTime, Weekday};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// Where a project lists its triggers.
pub const TRIGGERS_FILE: &str = ".taskproxy/triggers.json";
/// Which triggers this computer runs, in the project's values here.
pub const ON_KEY: &str = "_triggersOn";
/// Every trigger paused, in app data.
pub const PAUSED_KEY: &str = "app-triggers-paused";
/// How often every trusted saved project is looked at.
pub const EVERY: Duration = Duration::from_secs(2);
/// The most files a project's file triggers look at.
const MOST_FILES: usize = 50_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Schedule {
    /// A time each day, `HH:MM` on this computer's clock.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub at: String,
    /// Every so many minutes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every: Option<u32>,
    /// Monday to Friday only.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub weekdays: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Trigger {
    pub id: String,
    pub name: String,
    /// A `.ps1` of the project, or a command, run in PowerShell in the project's folder.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub run: String,
    /// Or an agent of the project to run (`.taskproxy/agents/<id>.json`), by its id.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// Or one of this computer's favorite scripts (`app-favorite-scripts`), by its id, run as the favorites bar runs
    /// it, in the project it came from.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub favorite: String,
    /// Or a script block (PowerShell or Proxy Terminal) on one of the project's pages, filled with the page's, the project's and the global
    /// values and run as the page's Run button runs it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<PageScript>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<Schedule>,
    /// Files changing that match this pattern (from the project's folder; `*` within a folder, `**` across them).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub files: String,
    /// Git events: `pull`, `checkout`, `commit`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub git: Vec<String>,
    /// With `git`: only when files matching this pattern changed in it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub changed: String,
    /// The project opening.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// Task Proxy opening: run once each time the app starts, whichever project is open (`app_opened`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub app_open: bool,
    /// New entries in the indexed logs matching this search (as the Logs page's Search and Reports tab reads one).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub logs: String,
    /// A CI pipeline of one of the project's repos finishing: `failed`, `passed`, or `any`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pipeline: String,
    /// A new ticket from the project's ticket plugins matching this search (`*` for any): yours, or everyone's with
    /// `ticketsEveryone`. Asked every `TICKETS_EVERY`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tickets: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tickets_everyone: bool,
}

/// A script block (PowerShell or Proxy Terminal) on one of the project's pages, as a favorite keeps one: the page's id
/// (its file in `.taskproxy/pages`), the block's place among the page's script blocks (from 0), its text when chosen, and how
/// many blocks the page had then, to find it again after the page changes (`favorites::pick_block`), and the words
/// naming it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PageScript {
    pub page: String,
    pub index: usize,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
}

impl PageScript {
    fn source(&self) -> super::favorites::FavoriteSource {
        super::favorites::FavoriteSource::Page { page: self.page.clone(), index: self.index, text: self.text.clone(), count: self.count }
    }
}

/// Whether two blocks' texts are the same script: line ends and the end's blank lines aside.
pub fn same_script(a: &str, b: &str) -> bool {
    let normal = |t: &str| t.replace("\r\n", "\n").trim_end().to_string();
    normal(a) == normal(b)
}

/// The trigger in `triggers` that runs block `index` (with `text`) of page `page`: one at that place with that text,
/// else the only one with that text on that page.
pub fn for_block(triggers: &[Trigger], page: &str, index: usize, text: &str) -> Option<usize> {
    let on_page = |t: &Trigger| t.page.as_ref().filter(|b| b.page == page && same_script(&b.text, text)).map(|b| b.index);
    if let Some(at) = triggers.iter().position(|t| on_page(t) == Some(index)) {
        return Some(at);
    }
    let same: Vec<usize> = triggers.iter().enumerate().filter(|(_, t)| on_page(t).is_some()).map(|(at, _)| at).collect();
    (same.len() == 1).then(|| same[0])
}

/// The most new tickets one look runs a trigger for (the rest are noted, not run for).
const MOST_NEW_TICKETS: usize = 5;

/// How often a ticket trigger asks the ticket plugins (they ask their services, over the network).
pub const TICKETS_EVERY: chrono::Duration = chrono::Duration::minutes(5);

/// The tickets in `listed` (`plugin_tickets`' answer) not in `seen`, by `plugin key`: `(id, key, title)`s, and every
/// ticket's id.
pub fn new_tickets(listed: &[Value], seen: &std::collections::HashSet<String>) -> (Vec<(String, String, String)>, std::collections::HashSet<String>) {
    let all: Vec<(String, String, String)> = listed
        .iter()
        .filter(|t| t.get("error").is_none())
        .filter_map(|t| Some((format!("{} {}", t["plugin"].as_str()?, t["key"].as_str()?), t["key"].as_str()?.to_string(), t["title"].as_str().unwrap_or_default().to_string())))
        .collect();
    let ids = all.iter().map(|(id, _, _)| id.clone()).collect();
    (all.into_iter().filter(|(id, _, _)| !seen.contains(id)).collect(), ids)
}

/// Whether a pipeline that finished in `state` (`failure` or `success`) is one a trigger's `pipeline` waits for.
pub fn pipeline_matches(wanted: &str, state: &str) -> bool {
    match wanted.trim().to_lowercase().as_str() {
        "any" => true,
        "failed" | "failure" | "fails" => state == "failure",
        "passed" | "success" | "succeeded" | "passes" => state == "success",
        _ => false,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Triggers {
    pub triggers: Vec<Trigger>,
}

/// Whether `path` (from the project's folder, `/`s) matches `pattern`: `**` any folders, `*` and `?` within a name.
pub fn path_matches(pattern: &str, path: &str) -> bool {
    // Whether pattern parts `p[i..]` match names `n[j..]`, filled from the ends: each pair once, so a pattern of many
    // `**` takes segments x parts steps (2026-12-09: trying both ways at every `**` took exponential time, and the
    // pattern comes from the project's files).
    fn go(p: &[&str], n: &[&str]) -> bool {
        let width = n.len() + 1;
        let mut rest = vec![false; (p.len() + 1) * width];
        rest[p.len() * width + n.len()] = true;
        for i in (0..p.len()).rev() {
            for j in (0..=n.len()).rev() {
                rest[i * width + j] = if p[i] == "**" {
                    rest[(i + 1) * width + j] || (j < n.len() && rest[i * width + j + 1])
                } else {
                    j < n.len() && rest[(i + 1) * width + j + 1] && super::logs::matches(p[i], n[j])
                };
            }
        }
        rest[0]
    }
    let p: Vec<&str> = pattern.trim().trim_start_matches("./").split('/').filter(|s| !s.is_empty()).collect();
    let n: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    // (A pattern without a folder matches a name in any folder)
    if p.len() == 1 && p[0] != "**" {
        return n.last().is_some_and(|last| super::logs::matches(p[0], last));
    }
    go(&p, &n)
}

/// Whether a schedule's moment came after `since` and by `now` (both this computer's clock).
pub fn schedule_due(schedule: &Schedule, since: NaiveDateTime, now: NaiveDateTime, last_ran: Option<NaiveDateTime>) -> bool {
    let weekday = |t: NaiveDateTime| !matches!(t.weekday(), Weekday::Sat | Weekday::Sun);
    if schedule.weekdays && !weekday(now) {
        return false;
    }
    if let Some(every) = schedule.every.filter(|m| *m > 0) {
        let from = last_ran.unwrap_or(since);
        if now.signed_duration_since(from).num_minutes() >= every as i64 {
            return true;
        }
    }
    if let Ok(at) = NaiveTime::parse_from_str(schedule.at.trim(), "%H:%M") {
        let today = now.date().and_time(at);
        return since < today && today <= now;
    }
    false
}

/// What moved HEAD from `old` to `new` (`(branch, commit)`): a `checkout` (another branch), a `commit` (one commit
/// on top on the same branch, `parent` the new commit's first parent), or a `pull` (any other move on it).
pub fn git_event(old: &(String, String), new: &(String, String), parent: Option<&str>) -> Option<&'static str> {
    if old == new {
        return None;
    }
    if old.0 != new.0 {
        return Some("checkout");
    }
    if parent == Some(old.1.as_str()) {
        // (A pull that fast-forwards one commit reads the same: told apart by FETCH_HEAD, `pulled`)
        return Some("commit");
    }
    Some("pull")
}

/// What moved HEAD from `old` to `new` (`(branch, commit)`), each once, as its reflog says: `commit` for a commit made
/// here (a merge commit made by a pull is the pull's), `pull` for a fast-forward, a merge or a pull, `checkout` for
/// another branch. Several between two looks are each said (2026-12-09: a commit synced at once read as a pull, since
/// FETCH_HEAD had changed too, so a trigger after a commit never ran). Where the reflog doesn't reach `old`, it's
/// `git_event`'s guess, with `pulled` (FETCH_HEAD changed) making one commit on top a pull.
fn head_moves(root: &Path, old: &(String, String), new: &(String, String), parent: Option<&str>, pulled: bool) -> Vec<&'static str> {
    if old == new {
        return Vec::new();
    }
    let guess = || match git_event(old, new, parent) {
        Some("commit") if pulled => vec!["pull"],
        Some(event) => vec![event],
        None => Vec::new(),
    };
    let Ok(repo) = crate::common::open_repo(root) else { return guess() };
    let Ok(log) = repo.reflog("HEAD") else { return guess() };
    let mut moves: Vec<&'static str> = Vec::new();
    let mut reached = false;
    // (Newest first, back to the move away from where HEAD was at the last look)
    for entry in log.iter().take(200) {
        if entry.id_new().to_string() == old.1 && moves.is_empty() && entry.id_old().to_string() != old.1 {
            // (Nothing after where it was: it moved by a way the reflog doesn't say)
            break;
        }
        let lower = String::from_utf8_lossy(entry.message_bytes().unwrap_or_default()).to_lowercase();
        let made_merge = || repo.find_commit(entry.id_new()).is_ok_and(|c| c.parent_count() > 1);
        let event = if lower.starts_with("checkout:") {
            Some("checkout")
        } else if lower.starts_with("commit") && !made_merge() {
            Some("commit")
        } else if lower.starts_with("commit") || lower.contains("fast-forward") || lower.contains("pull") || lower.contains("merge") {
            Some("pull")
        } else {
            None
        };
        if let Some(event) = event
            && !moves.contains(&event)
        {
            moves.push(event);
        }
        if entry.id_old().to_string() == old.1 {
            reached = true;
            break;
        }
    }
    if reached && !moves.is_empty() { moves } else { guess() }
}

/// A project's git HEAD: its branch and commit, and the files changed from `from` (a commit) to it.
fn head_of(root: &Path) -> Option<(String, String, git2::Repository)> {
    let repo = crate::common::open_repo(root).ok()?;
    let (branch, commit) = {
        let head = repo.head().ok()?;
        (head.shorthand().unwrap_or_default().to_string(), head.peel_to_commit().ok()?.id().to_string())
    };
    Some((branch, commit, repo))
}

fn changed_files(repo: &git2::Repository, from: &str, to: &str) -> Vec<String> {
    let tree = |id: &str| git2::Oid::from_str(id).ok().and_then(|o| repo.find_commit(o).ok()).and_then(|c| c.tree().ok());
    let Ok(diff) = repo.diff_tree_to_tree(tree(from).as_ref(), tree(to).as_ref(), None) else { return Vec::new() };
    diff.deltas().filter_map(|d| d.new_file().path().or(d.old_file().path()).map(|p| p.to_string_lossy().replace('\\', "/"))).collect()
}

/// The project's files matching any of `patterns`, with their sizes and times, left out what git ignores.
fn files_now(root: &Path, patterns: &[String]) -> BTreeMap<String, (u64, Option<SystemTime>)> {
    let mut out = BTreeMap::new();
    for entry in ignore::WalkBuilder::new(root).hidden(false).filter_entry(|e| e.file_name() != ".git").build().flatten().take(MOST_FILES) {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let Ok(relative) = entry.path().strip_prefix(root) else { continue };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if patterns.iter().any(|p| path_matches(p, &relative))
            && let Ok(meta) = entry.metadata()
        {
            out.insert(relative, (meta.len(), meta.modified().ok()));
        }
    }
    out
}

/// `files` (the project's files matching `patterns`) brought up to date with `changed` (files or folders the system said
/// changed): each looked at again, a folder's files read again, and what's gone left out; never in `.git`, or what
/// the project's `.gitignore` leaves out.
fn apply_changes(root: &Path, patterns: &[String], files: &mut BTreeMap<String, (u64, Option<SystemTime>)>, changed: &[std::path::PathBuf]) {
    let ignored = {
        let mut rules = ignore::gitignore::GitignoreBuilder::new(root);
        rules.add(root.join(".gitignore"));
        rules.add(root.join(".git/info/exclude"));
        rules.build().ok()
    };
    let left_out = |p: &Path, dir: bool| ignored.as_ref().is_some_and(|rules| rules.matched_path_or_any_parents(p, dir).is_ignore());
    // (Each once: a build says the same file changed many times)
    let changed: std::collections::BTreeSet<&std::path::PathBuf> = changed.iter().collect();
    for path in changed {
        let Ok(relative) = path.strip_prefix(root) else { continue };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if relative.is_empty() || relative == ".git" || relative.starts_with(".git/") {
            continue;
        }
        let inside = format!("{relative}/");
        files.remove(&relative);
        let within: Vec<String> = files.range(inside.clone()..).map(|(p, _)| p).take_while(|p| p.starts_with(&inside)).cloned().collect();
        for p in within {
            files.remove(&p);
        }
        // (What's left out is asked before the disk is)
        if left_out(path, false) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(path) else { continue };
        if meta.is_dir() {
            if left_out(path, true) {
                continue;
            }
            for entry in ignore::WalkBuilder::new(path).hidden(false).filter_entry(|e| e.file_name() != ".git").build().flatten().take(MOST_FILES) {
                if !entry.file_type().is_some_and(|t| t.is_file()) {
                    continue;
                }
                let Ok(inner) = entry.path().strip_prefix(root) else { continue };
                let inner = inner.to_string_lossy().replace('\\', "/");
                if patterns.iter().any(|p| path_matches(p, &inner))
                    && let Ok(meta) = entry.metadata()
                {
                    files.insert(inner, (meta.len(), meta.modified().ok()));
                }
            }
        } else if patterns.iter().any(|p| path_matches(p, &relative)) {
            files.insert(relative, (meta.len(), meta.modified().ok()));
        }
    }
}

/// What's watched for a project: when it was last looked at, its HEAD, its watched files, and each trigger's last
/// run and what started it.
#[derive(Default)]
struct Watched {
    since: Option<NaiveDateTime>,
    head: Option<(String, String)>,
    fetch_head: Option<SystemTime>,
    files: Option<BTreeMap<String, (u64, Option<SystemTime>)>>,
    /// The patterns `files` was read for: other patterns, and it's read again whole.
    patterns: Vec<String>,
    /// The project folder watched through the system's file events, so `files` is kept up to date from what changed
    /// rather than read whole every look; None until asked, or where the system can't (`watch_failed`: then it's
    /// read whole, as before).
    watch: Option<Box<dyn crate::os::FileWatch>>,
    watch_failed: bool,
    opened: bool,
    last: HashMap<String, (NaiveDateTime, String)>,
    /// For each trigger with an every-so-often schedule, when its count started: when it was first watched, then each
    /// time it came due (whether or not its run then started).
    every_from: HashMap<String, NaiveDateTime>,
    /// For each log trigger, the newest matching entry's time seen (from the first look on, only newer ones count).
    logs_seen: HashMap<String, i64>,
    /// Each repo's CI as last seen (its state and page), once looked at.
    pipelines: Option<HashMap<String, (String, String)>>,
    /// For each ticket trigger, the tickets seen (none until the first look, which only notes them), and when the
    /// plugins were last asked.
    tickets_seen: HashMap<String, std::collections::HashSet<String>>,
    tickets_asked: HashMap<String, NaiveDateTime>,
}

/// What's watched for each project, by its folder (`common::path_key`), the project open when last looked, and whether
/// Task Proxy's opening has run its triggers yet.
#[derive(Default)]
pub struct TriggersState(Mutex<HashMap<String, Watched>>, Mutex<Option<String>>, std::sync::atomic::AtomicBool);

/// The open project's triggers (none listed: none).
pub fn triggers_list(app: &AppCtx) -> Result<Triggers, String> {
    let root = super::logs::root(app)?;
    read(&root)
}

fn read(root: &Path) -> Result<Triggers, String> {
    read_based(root).map(|(triggers, _)| triggers)
}

/// The project's triggers with the hash of the file they were read from, which a save is sent with.
fn read_based(root: &Path) -> Result<(Triggers, String), String> {
    super::whole_files::read_json(root, TRIGGERS_FILE)
}

/// Whether a trigger is one that can run: named, with what it runs and a moment to run, each of its moments as they
/// can be.
pub fn check(t: &Trigger) -> Result<(), String> {
    let page_block = t.page.as_ref().is_some_and(|b| !b.page.trim().is_empty());
    if t.name.trim().is_empty() || (t.run.trim().is_empty() && t.agent.trim().is_empty() && t.favorite.trim().is_empty() && !page_block) {
        return Err(String::from("Each trigger needs a name and what it runs: a script or command, an agent, a favorite script, or a page's script."));
    }
    if let Some(b) = &t.page
        && (crate::common::safe_relative_path(&b.page).is_err() || b.page.contains(['/', '\\']))
    {
        return Err(format!("{}'s page {} isn't one of the project's pages.", t.name, b.page));
    }
    if t.schedule.is_none() && t.files.is_empty() && t.git.is_empty() && !t.open && !t.app_open && t.logs.trim().is_empty() && t.pipeline.trim().is_empty() && t.tickets.trim().is_empty() {
        return Err(format!("{} needs a moment to run: a schedule, files, a git event, log entries, a pipeline, a new ticket, the project opening, or Task Proxy opening.", t.name));
    }
    if !t.pipeline.trim().is_empty() && !pipeline_matches(&t.pipeline, "failure") && !pipeline_matches(&t.pipeline, "success") {
        return Err(format!("{}'s pipeline is failed, passed or any.", t.name));
    }
    if let Some(bad) = t.git.iter().find(|g| !["pull", "checkout", "commit"].contains(&g.as_str())) {
        return Err(format!("{}'s git event {bad} isn't pull, checkout or commit.", t.name));
    }
    if let Some(s) = &t.schedule
        && !s.at.is_empty()
        && NaiveTime::parse_from_str(s.at.trim(), "%H:%M").is_err()
    {
        return Err(format!("{}'s time {} isn't HH:MM.", t.name, s.at));
    }

    Ok(())
}

/// Saves the open project's triggers: each named, with an id of its own, what it runs, and when, unless the file
/// changed since `base` was read (`whole_files`). The new hash.
pub fn triggers_save(app: &AppCtx, triggers: Triggers, base: &super::whole_files::Base) -> Result<String, String> {
    let mut ids = std::collections::HashSet::new();
    for t in &triggers.triggers {
        if t.id.trim().is_empty() || !ids.insert(t.id.clone()) {
            return Err(String::from("Each trigger needs an id of its own."));
        }
        check(t)?;
    }
    super::whole_files::save_json(&super::logs::root(app)?, TRIGGERS_FILE, &triggers, base)
}

/// The open project's triggers, which are on here, whether they're paused, and each one's last run: `{triggers, on,
/// paused, last: {id: {at, why}}, hash}` (`hash`: the triggers file's as read, which a save is sent with).
pub fn triggers_status(app: &AppCtx) -> Result<Value, String> {
    let (list, hash) = read_based(&super::logs::root(app)?)?;
    let root = crate::common::path_key(&super::logs::root(app)?.to_string_lossy());
    let on = crate::shell_view::project_value(app, ON_KEY).map(|(_, v)| v).unwrap_or(Value::Null);
    let paused = crate::shell_view::app_value(app, PAUSED_KEY) == true;
    let all = app.state::<TriggersState>().0.lock().map_err(|e| e.to_string())?;
    let last: serde_json::Map<String, Value> = all.get(&root).map(|w| w.last.iter().map(|(id, (at, why))| (id.clone(), json!({ "at": at.format("%Y-%m-%d %H:%M").to_string(), "why": why }))).collect()).unwrap_or_default();
    Ok(json!({ "triggers": list.triggers, "on": if on.is_array() { on } else { json!([]) }, "paused": paused, "last": last, "hash": hash }))
}

/// What runs a trigger: a `.ps1` of the project called by its path, else the command as written, after a line saying
/// what started it.
pub fn script_of(root: &Path, trigger: &Trigger, why: &str) -> String {
    let run = trigger.run.trim();
    let body = if run.to_lowercase().ends_with(".ps1") && super::runs::is_project_file(root, run) {
        format!("& {}", crate::common::powershell_quoted(&format!("./{run}")))
    } else {
        run.to_string()
    };
    format!("Write-Host {}\n{body}", crate::common::powershell_quoted(&format!("Started by {why}")))
}

/// Runs `trigger` of the open project now in its terminal, queued after a run of it still going, saying what started
/// it; never once another project was opened than `expected`, the one its moment came in.
pub async fn run_trigger(app: &AppCtx, trigger: &Trigger, why: &str, now: NaiveDateTime, expected: &Path) -> Result<(), String> {
    let root = super::logs::root(app)?;
    // (Another project opened since its moment came: never run there)
    if root != expected {
        return Err(String::from("another project was opened, so it didn't run"));
    }
    run_in(app, trigger, why, now, &root, None).await.map(|_| ())
}

/// Runs `trigger` of the project at `root` (`project`: that saved project's path, None for the open one): an agent
/// (the open project's only), a favorite script as the favorites bar runs it, or its script or command in its own
/// terminal, queued after a run of it still going. Its last run is kept, and what it ran in is said: the terminal a
/// script or favorite runs in (none for an agent's job).
async fn run_in(app: &AppCtx, trigger: &Trigger, why: &str, now: NaiveDateTime, root: &Path, project: Option<&str>) -> Result<Option<String>, String> {
    // (The project a favorite ran in, which Terminals finds its run by)
    let mut ran_in: Option<String> = None;
    let terminal = if !trigger.agent.trim().is_empty() {
        // (An agent's job, kept with the agents' jobs: agents work in the open project)
        if project.is_some_and(|p| !crate::common::same_path(p, &root_of_open(app))) {
            return Err(String::from("an agent runs only in the open project, so it didn't run"));
        }
        super::agents::agent_run_for(app.clone(), trigger.agent.trim().to_string(), super::agents::providers(), why.to_string())?;
        None
    } else if !trigger.favorite.trim().is_empty() {
        let favorite = favorite_of(app, &trigger.favorite)?;
        let info = super::favorites::run_favorite(app.clone(), app.state(), app.state(), app.state(), favorite).await?;
        watch_favorite_run(app, &trigger.name, &info);
        ran_in = Some(info.project_id.clone());
        Some(info.id)
    } else if let Some(block) = trigger.page.as_ref().filter(|b| !b.page.trim().is_empty()) {
        // (A page's block, filled with the page's own values, then the project's and the global ones, in its terminal)
        let path = project.map(String::from).unwrap_or_else(|| root.to_string_lossy().replace('\\', "/"));
        let page_values = page_fields(root, &block.page);
        let run = super::favorites::FavoriteRun { id: trigger.id.clone(), name: trigger.name.clone(), project: path, source: block.source(), params: Vec::new(), scopes: Default::default(), page_values };
        let terminal = format!("Trigger: {}", trigger.name.trim());
        let started_by = format!("Started by {why}");
        super::favorites::start_source(app, app.state(), app.state(), app.state(), &run, terminal.clone(), Some(&started_by), true).await?;
        Some(terminal)
    } else {
        let target = super::runs::run_target(app.state(), app.state(), project)?;
        super::runs::require_trusted(app, &target)?;
        let terminal = format!("Trigger: {}", trigger.name.trim());
        super::runs::run_script(
            app.clone(),
            app.state(),
            app.state(),
            app.state(),
            terminal.clone(),
            script_of(root, trigger, why),
            Vec::new(),
            false,
            None,
            None,
            project.map(String::from),
            Some(true),
            Some(false),
            None,
        )
        .await?;
        Some(terminal)
    };
    if let Ok(mut all) = app.state::<TriggersState>().0.lock() {
        all.entry(crate::common::path_key(&root.to_string_lossy())).or_default().last.insert(trigger.id.clone(), (now, why.to_string()));
    }
    // Terminals shows the run it started, as it shows any script's that starts, when that's in the open project
    // (2026-12-10: only Run Now's was shown, and one a commit started had to be found)
    let open = project.is_none_or(|p| crate::common::same_path(p, &root_of_open(app)));
    match terminal.as_deref().filter(|_| open || ran_in.is_some()) {
        Some(t) => crate::events::send(app, "triggers-changed", json!({ "started": { "terminal": t, "projectId": ran_in } })),
        None => crate::events::send(app, "triggers-changed", json!({})),
    }
    Ok(terminal)
}

/// Says when a favorite's run a trigger started fails (`triggers-changed` with `runFailed {terminal, code}`), as a
/// trigger's own terminal's failure is heard: the favorite runs in its own terminal, not `Trigger: {name}`.
fn watch_favorite_run(app: &AppCtx, name: &str, info: &super::runs::RunInfo) {
    let Ok(ended) = app.state::<super::runs::Runs>().lock().map(|mut store| store.wait(&info.project_id, &info.id, info.run)) else { return };
    let (app, name) = (app.clone(), name.trim().to_string());
    crate::app::spawn(async move {
        let Ok(ended) = ended.await else { return };
        let code = ended.exit_code.unwrap_or(if ended.stopped { 1 } else { 0 });
        if code != 0 || ended.stopped {
            crate::events::send(&app, "triggers-changed", json!({ "runFailed": { "trigger": name, "terminal": ended.id, "code": code } }));
        }
    });
}

/// A page's own values (its front matter's fields), for its block's page scope.
fn page_fields(root: &Path, page: &str) -> serde_json::Map<String, Value> {
    let file = format!(".taskproxy/pages/{page}.md");
    super::projects::read_project_file(root, &file)
        .map(|text| super::page_format::parse(&text).fields.into_iter().map(|(k, v)| (k, Value::String(v))).collect())
        .unwrap_or_default()
}

/// The open project's folder ("" with none open).
fn root_of_open(app: &AppCtx) -> String {
    super::logs::root(app).map(|r| r.to_string_lossy().to_string()).unwrap_or_default()
}

/// The favorite script `id` of this computer's favorites (`app-favorite-scripts`), as the favorites bar sends it to
/// run: with no page values, since no page is shown to a trigger.
fn favorite_of(app: &AppCtx, id: &str) -> Result<super::favorites::FavoriteRun, String> {
    let list = crate::shell_view::app_value(app, FAVORITES_KEY);
    let found = list.as_array().into_iter().flatten().find(|f| f["id"].as_str() == Some(id.trim())).ok_or_else(|| String::from("its favorite script isn't one of this computer's favorites any more"))?;
    // (Only what's set: a missing parameter list or scope takes its default, where a null wouldn't read)
    let mut run = serde_json::Map::new();
    for key in ["id", "name", "project", "source", "params", "scopes"] {
        if let Some(value) = found.get(key).filter(|v| !v.is_null()) {
            run.insert(key.to_string(), value.clone());
        }
    }
    serde_json::from_value(Value::Object(run)).map_err(|err| format!("its favorite script can't be read: {err}"))
}

/// Where this computer's favorite scripts are kept, in app data.
pub const FAVORITES_KEY: &str = "app-favorite-scripts";

/// The project `trigger` runs in when it's the project at `path`'s: its favorite's project, or that project.
fn runs_in(app: &AppCtx, trigger: &Trigger, path: &str) -> String {
    if trigger.favorite.trim().is_empty() {
        return path.to_string();
    }
    favorite_of(app, &trigger.favorite).map(|f| f.project).unwrap_or_else(|_| path.to_string())
}

/// The protected environments a trigger of the project at `path` would run in (none: it may run on its own).
async fn protected_for(app: &AppCtx, trigger: &Trigger, path: &str) -> Vec<String> {
    let place = runs_in(app, trigger, path);
    super::page_scripts::protected_in(app, &[Some(place.as_str())]).await.unwrap_or_else(|err| vec![err])
}

/// Runs every saved project's triggers for Task Proxy opening (`appOpen`), once each time the app starts, after it has
/// read its data and the saved projects: each in its own project, only in trusted projects, only those turned on on
/// this computer (`_triggersOn` in that project's values here), none while every trigger is paused, and none on its
/// own in a protected environment (said instead, as for the open project's).
pub async fn app_opened(app: &AppCtx, now: NaiveDateTime) {
    if app.state::<TriggersState>().2.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    if crate::shell_view::app_value(app, PAUSED_KEY) == true {
        return;
    }
    let projects: Vec<crate::datatypes::Project> = app.state::<crate::datatypes::SharedProjects>().lock().map(|p| p.clone()).unwrap_or_default();
    let global = app.state::<crate::datatypes::SharedAppData>().lock().map(|d| d.data.clone()).unwrap_or_default();
    for project in projects {
        if !super::page_scripts::is_trusted(&global, &project.path) {
            continue;
        }
        let root = std::path::PathBuf::from(&project.path);
        let listed = {
            let root = root.clone();
            crate::app::spawn_blocking(move || read(&root)).await.unwrap_or_else(|err| Err(err.to_string()))
        };
        let wanted: Vec<Trigger> = match listed {
            Ok(list) => list.triggers.into_iter().filter(|t| t.app_open).collect(),
            Err(err) => {
                crate::events::send(app, "triggers-changed", json!({ "failed": format!("{}: {err}", project.name) }));
                continue;
            }
        };
        if wanted.is_empty() {
            continue;
        }
        let on: Vec<String> = on_here(app, &project.path).await;
        for trigger in wanted.iter().filter(|t| on.contains(&t.id)) {
            let protected = protected_for(app, trigger, &project.path).await;
            if !protected.is_empty() {
                crate::events::send(app, "triggers-changed", json!({ "failed": format!("{} ({}): didn't run on its own in {}, a protected environment (Run Now asks first)", trigger.name, project.name, protected.join(", ")) }));
                continue;
            }
            if let Err(err) = run_in(app, trigger, "Task Proxy opening", now, &root, Some(&project.path)).await {
                crate::events::send(app, "triggers-changed", json!({ "failed": format!("{} ({}): {err}", trigger.name, project.name) }));
            }
        }
    }
}

/// The triggers turned on on this computer for the saved project at `path`: the open project's values, or its saved
/// ones.
async fn on_here(app: &AppCtx, path: &str) -> Vec<String> {
    let open = app.state::<crate::datatypes::CurrentProject>().lock().ok().filter(|p| !p.path.is_empty() && crate::common::same_path(&p.path, path)).map(|p| p.data.get(ON_KEY).cloned());
    let value = match open {
        Some(value) => value,
        None => {
            #[cfg(test)]
            if let Ok(mut reads) = SAVED_READS.lock() {
                *reads.entry(crate::common::path_key(path)).or_default() += 1;
            }
            crate::services::git_controller::read_saved_project_values(app, path).await.ok().and_then(|values| values.get(ON_KEY).cloned())
        }
    };
    value.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

/// How often each saved project's values were read to ask which of its triggers are on, by its path key.
#[cfg(test)]
static SAVED_READS: std::sync::LazyLock<Mutex<HashMap<String, usize>>> = std::sync::LazyLock::new(Default::default);

/// Runs trigger `id` of the open project now (Run Now), as it would run on its own, asked first in a protected
/// environment (a favorite's: the project it runs in). Answers `{terminal}`: where its run shows in Terminals (null for
/// an agent's job).
pub async fn trigger_run(app: AppCtx, id: String, confirmed: bool) -> Result<Value, String> {
    let list = triggers_list(&app)?;
    let trigger = list.triggers.iter().find(|t| t.id == id).ok_or_else(|| String::from("That trigger isn't in this project."))?;
    let root = super::logs::root(&app)?;
    let place = runs_in(&app, trigger, &root.to_string_lossy());
    super::page_scripts::require_confirmed_in(&app, &[Some(place.as_str())], confirmed).await?;
    let terminal = run_in(&app, trigger, "Run Now", crate::clock::now().naive_local(), &root, None).await?;
    Ok(json!({ "terminal": terminal }))
}

/// Looks at every trusted saved project once, the open one first (`now` this computer's clock): each trigger turned on
/// here whose moment came runs, in its own project. Each project keeps what's watched for it (its HEAD, its files, its
/// schedules' last look, its pipelines), whichever project is open; another project opening only starts afresh what's
/// the open project's alone (its opening, its logs and its tickets).
pub async fn tick(app: &AppCtx, now: NaiveDateTime) {
    let open = super::logs::root(app).ok();
    let open_key = open.as_ref().map(|r| crate::common::path_key(&r.to_string_lossy()));
    // Another project opened (or one again after none): its opening counts, and its logs and tickets are looked at afresh
    let reopened = app
        .state::<TriggersState>()
        .1
        .lock()
        .map(|mut was| {
            let changed = *was != open_key;
            was.clone_from(&open_key);
            changed
        })
        .unwrap_or(false);
    if reopened
        && let Some(key) = &open_key
        && let Ok(mut all) = app.state::<TriggersState>().0.lock()
        && let Some(w) = all.get_mut(key)
    {
        w.opened = false;
        w.logs_seen.clear();
        w.tickets_seen.clear();
        w.tickets_asked.clear();
    }
    if crate::shell_view::app_value(app, PAUSED_KEY) == true {
        return;
    }
    // The open project, then every other saved one (by its name, to say which project a failure was in)
    let mut projects: Vec<(std::path::PathBuf, Option<String>)> = open.iter().map(|root| (root.clone(), None)).collect();
    let saved: Vec<crate::datatypes::Project> = app.state::<crate::datatypes::SharedProjects>().lock().map(|p| p.clone()).unwrap_or_default();
    for project in saved {
        let key = crate::common::path_key(&project.path);
        if !project.path.is_empty() && !projects.iter().any(|(root, _)| crate::common::path_key(&root.to_string_lossy()) == key) {
            projects.push((std::path::PathBuf::from(&project.path), Some(project.name)));
        }
    }
    let mut active: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (root, saved) in projects {
        let path = root.to_string_lossy().to_string();
        let trusted = app.state::<crate::datatypes::SharedAppData>().lock().map(|d| super::page_scripts::is_trusted(&d.data, &path)).unwrap_or(false);
        if trusted && look_at(app, now, &root, saved.as_deref()).await {
            active.insert(crate::common::path_key(&path));
        }
    }
    // A project with nothing on here (not saved any more, not trusted, or its triggers turned off) stops being watched:
    // its folder's file events aren't kept for as long as the app runs, and it starts afresh when next looked at, so
    // nothing from while it wasn't watched runs; its triggers' last runs and whether its opening ran are kept
    if let Ok(mut all) = app.state::<TriggersState>().0.lock() {
        for (_, w) in all.iter_mut().filter(|(key, _)| !active.contains(*key)) {
            *w = Watched { last: std::mem::take(&mut w.last), opened: w.opened, ..Default::default() };
        }
    }
}

/// Looks at the trusted project at `root` once (`saved` its name when it isn't the open project): each of its triggers
/// turned on here whose moment came runs in it. Schedules, files, git events and CI pipelines are every saved
/// project's; the project opening, its logs (the Logs page indexes the open project's), its tickets (the plugins are
/// set up for the open project) and its agents (they work in the open project) are the open project's only, as is
/// telling the team of a pipeline (its settings are the open project's). Says whether it has triggers on here to
/// watch.
async fn look_at(app: &AppCtx, now: NaiveDateTime, root: &Path, saved: Option<&str>) -> bool {
    let open = saved.is_none();
    let path = root.to_string_lossy().to_string();
    let key = crate::common::path_key(&path);
    // (Can't be read now, such as while it's being saved: what's watched is kept until it can)
    let Ok(list) = read(root) else { return true };
    // (A saved project with no triggers has nothing to watch: its saved values aren't decrypted to ask which are on,
    // which every trusted saved project's were, every look)
    if !open && list.triggers.is_empty() {
        return false;
    }
    let on: Vec<String> = on_here(app, &path).await;
    // (And the open project's agents turned on here that run on their own, each as a trigger of its `when`)
    let agents_on: Vec<String> = if open { crate::shell_view::project_value(app, super::agents::ON_KEY).and_then(|(_, v)| serde_json::from_value(v).ok()).unwrap_or_default() } else { Vec::new() };
    let agent_triggers = if agents_on.is_empty() { Vec::new() } else { super::agents::agent_triggers(&super::agents::agents_of(root), &agents_on) };
    let mine: Vec<&Trigger> = list.triggers.iter().filter(|t| on.contains(&t.id)).chain(agent_triggers.iter()).collect();
    if mine.is_empty() {
        return false;
    }
    let patterns: Vec<String> = mine.iter().filter(|t| !t.files.is_empty()).map(|t| t.files.clone()).collect();
    let needs_git = mine.iter().any(|t| !t.git.is_empty());
    // The files as last read, and what the system says changed since (its file events, once watched)
    let (before, changes) = if patterns.is_empty() {
        (None, None)
    } else {
        // (Watched from a thread that may wait, with nothing held: the system is told of every folder of the project)
        if app.state::<TriggersState>().0.lock().is_ok_and(|all| all.get(&key).is_none_or(|w| w.watch.is_none() && !w.watch_failed)) {
            let (os, folder) = (crate::os::of(app), root.to_path_buf());
            let watch = crate::app::spawn_blocking(move || os.watch_files(&folder)).await.ok().flatten();
            if let Ok(mut all) = app.state::<TriggersState>().0.lock() {
                let w = all.entry(key.clone()).or_default();
                w.watch_failed = watch.is_none();
                w.watch = watch;
            }
        }
        app.state::<TriggersState>().0.lock().ok().map_or((None, None), |mut all| {
            let w = all.entry(key.clone()).or_default();
            let changes = w.watch.as_mut().map(|watch| watch.take());
            (w.files.clone().filter(|_| w.patterns == patterns), changes)
        })
    };
    // What's here now (off the runtime's threads: a walk and git): the files, HEAD and its first parent, FETCH_HEAD's time,
    // and what moved HEAD since the last look (its reflog)
    let (old_head, old_fetch) = app.state::<TriggersState>().0.lock().ok().and_then(|all| all.get(&key).map(|w| (w.head.clone(), w.fetch_head))).unwrap_or_default();
    let (files, head, fetch_head, moves) = {
        let (root, patterns) = (root.to_path_buf(), patterns.clone());
        crate::app::spawn_blocking(move || {
            let files = (!patterns.is_empty()).then(|| match (before, changes) {
                // (Only what changed looked at again)
                (Some(mut files), Some(crate::os::FileChanges::Paths(paths))) => {
                    apply_changes(&root, &patterns, &mut files, &paths);
                    files
                }
                _ => files_now(&root, &patterns),
            });
            let head = if needs_git { head_and_parent(&root) } else { None };
            let fetch = std::fs::metadata(root.join(".git/FETCH_HEAD")).and_then(|m| m.modified()).ok();
            let moves = match (&old_head, &head) {
                (Some(old), Some((new, parent))) => {
                    let pulled = fetch.is_some() && fetch != old_fetch;
                    head_moves(&root, old, new, parent.as_deref(), pulled)
                }
                _ => Vec::new(),
            };
            (files, head, fetch, moves)
        })
        .await
        .unwrap_or((None, None, None, Vec::new()))
    };
    // New log entries matching each log trigger's search, since the newest seen (off the runtime's threads)
    let log_triggers: Vec<(String, String)> = if open { mine.iter().filter(|t| !t.logs.trim().is_empty()).map(|t| (t.id.clone(), t.logs.clone())).collect() } else { Vec::new() };
    let mut log_news: HashMap<String, (u64, i64)> = HashMap::new();
    if !log_triggers.is_empty() {
        let seen: HashMap<String, i64> = app.state::<TriggersState>().0.lock().ok().and_then(|all| all.get(&key).map(|w| w.logs_seen.clone())).unwrap_or_default();
        let handle = app.clone();
        log_news = crate::app::spawn_blocking(move || {
            let mut out = HashMap::new();
            for (id, search) in log_triggers {
                let from = seen.get(&id).map(|t| t + 1);
                let query = super::log_reports::Query { search, from, limit: Some(1), ..Default::default() };
                if let Ok(found) = super::log_reports::logs_query(&handle, query) {
                    let newest = found["entries"][0]["t"].as_i64().unwrap_or(i64::MIN);
                    out.insert(id, (if from.is_some() { found["total"].as_u64().unwrap_or(0) } else { 0 }, newest));
                }
            }
            out
        })
        .await
        .unwrap_or_default();
    }
    // CI pipelines of the project's repos, when a trigger waits for one or the team's told of them: a saved project's
    // asked with its own saved token, else the global one
    let notify_pipelines = open && super::team_notify::wants(app, "pipelines");
    let ci = if mine.iter().any(|t| !t.pipeline.trim().is_empty()) || notify_pipelines {
        let other = match saved {
            None => None,
            Some(_) => Some(crate::services::git_controller::read_saved_project_values(app, &path).await.unwrap_or_default()),
        };
        super::ci_status::repos_ci_status(app.clone(), root.to_path_buf(), other).await.ok().map(|all| {
            all.into_iter().map(|(repo, s)| (repo, (serde_json::to_value(s.state).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default(), s.url, s.service))).collect::<HashMap<String, (String, String, String)>>()
        })
    } else {
        None
    };
    // New tickets for each ticket trigger, asked every `TICKETS_EVERY` (the plugins ask their services)
    let ticket_triggers: Vec<Trigger> = if open {
        let asked: HashMap<String, NaiveDateTime> = app.state::<TriggersState>().0.lock().ok().and_then(|all| all.get(&key).map(|w| w.tickets_asked.clone())).unwrap_or_default();
        mine.iter().filter(|t| !t.tickets.trim().is_empty() && asked.get(&t.id).is_none_or(|at| now - *at >= TICKETS_EVERY)).map(|t| (*t).clone()).collect()
    } else {
        Vec::new()
    };
    let mut ticket_news: HashMap<String, Vec<Value>> = HashMap::new();
    for t in &ticket_triggers {
        let search = if t.tickets.trim() == "*" { String::new() } else { t.tickets.trim().to_string() };
        if let Ok(list) = crate::plugins::commands::plugin_tickets(app.clone(), search, t.tickets_everyone).await {
            ticket_news.insert(t.id.clone(), list);
        }
    }
    let mut finished: Vec<(String, String, String, String)> = Vec::new();
    let mut to_diff: Vec<(Trigger, String, String, String)> = Vec::new();
    // (Each with what started it, and whether that's the open project's alone: then it never runs once another opened)
    let mut due: Vec<(Trigger, String, bool)> = Vec::new();
    {
        let Ok(mut all) = app.state::<TriggersState>().0.lock() else { return true };
        let w = all.entry(key).or_default();
        let since = w.since.unwrap_or(now);
        // (Pipelines that finished since the last look: the first look only notes where they are)
        if let Some(ci) = &ci {
            if let Some(before) = &w.pipelines {
                for (repo, (state, url, service)) in ci {
                    let was = before.get(repo);
                    if (state == "success" || state == "failure") && was.is_none_or(|(s, u)| s != state || u != url) {
                        finished.push((repo.clone(), state.clone(), url.clone(), service.clone()));
                    }
                }
            }
            w.pipelines = Some(ci.iter().map(|(repo, (state, url, _))| (repo.clone(), (state.clone(), url.clone()))).collect());
        }
        for t in &mine {
            let last = w.last.get(&t.id).map(|(at, _)| *at);
            if open && !w.opened && t.open {
                due.push(((*t).clone(), String::from("the project opening"), true));
                continue;
            }
            // (An every-so-often schedule counts from its last run, or from when it was first watched or last came due if
            // that's later: counted only from a run, one that had never run never came due, and one whose run couldn't
            // start came due again at every look)
            let counted_from = t.schedule.as_ref().filter(|s| s.every.is_some_and(|m| m > 0)).map(|_| *w.every_from.entry(t.id.clone()).or_insert(now));
            if let Some(s) = &t.schedule
                && w.since.is_some()
                && schedule_due(s, since, now, last.max(counted_from))
            {
                w.every_from.insert(t.id.clone(), now);
                due.push(((*t).clone(), String::from("its schedule"), false));
                continue;
            }
            if !t.files.is_empty()
                && let (Some(before), Some(after)) = (&w.files, &files)
            {
                let moved: Vec<&String> = after.iter().filter(|(p, m)| path_matches(&t.files, p) && before.get(*p) != Some(m)).map(|(p, _)| p).chain(before.keys().filter(|p| path_matches(&t.files, p) && !after.contains_key(*p))).collect();
                if let Some(first) = moved.first() {
                    due.push(((*t).clone(), format!("{first} changing"), false));
                    continue;
                }
            }
            if let Some((repo, state, _, service)) = finished.iter().find(|(_, state, _, _)| pipeline_matches(&t.pipeline, state)) {
                let place = if repo.is_empty() { String::new() } else { format!(" in {repo}") };
                due.push(((*t).clone(), format!("{service}{place} {}", if state == "failure" { "failing" } else { "passing" }), false));
                continue;
            }
            if let Some(listed) = ticket_news.get(&t.id) {
                w.tickets_asked.insert(t.id.clone(), now);
                let first = !w.tickets_seen.contains_key(&t.id);
                let (fresh, ids) = new_tickets(listed, w.tickets_seen.get(&t.id).unwrap_or(&Default::default()));
                w.tickets_seen.insert(t.id.clone(), ids);
                // (Each new ticket its own run, as an agent works on one ticket: a few at most a look)
                if !first && !fresh.is_empty() {
                    for (_, key, title) in fresh.iter().take(MOST_NEW_TICKETS) {
                        due.push(((*t).clone(), format!("a new ticket {key}: {title}"), true));
                    }
                    continue;
                }
            }
            if let Some((count, newest)) = log_news.get(&t.id) {
                // (The first look only notes where the logs are)
                let first = !w.logs_seen.contains_key(&t.id);
                if *newest != i64::MIN {
                    w.logs_seen.insert(t.id.clone(), *newest);
                } else if first {
                    w.logs_seen.insert(t.id.clone(), i64::MIN + 1);
                }
                if !first && *count > 0 {
                    due.push(((*t).clone(), format!("{count} new log {} matching {}", if *count == 1 { "entry" } else { "entries" }, t.logs), true));
                    continue;
                }
            }
            if !t.git.is_empty()
                && let (Some(old), Some((new, _))) = (&w.head, &head)
                && let Some(event) = moves.iter().copied().find(|m| t.git.iter().any(|g| g == m))
            {
                if t.changed.is_empty() {
                    due.push(((*t).clone(), format!("a {event}"), false));
                } else {
                    // (Which files it changed is read once the lock is let go, off the runtime's threads)
                    to_diff.push(((*t).clone(), event.to_string(), old.1.clone(), new.1.clone()));
                }
            }
        }
        w.since = Some(now);
        if open {
            w.opened = true;
        }
        if files.is_some() {
            w.files = files;
            w.patterns = patterns.clone();
        } else {
            // (No file triggers on here: no folder watched for them)
            w.files = None;
            w.patterns.clear();
            w.watch = None;
            w.watch_failed = false;
        }
        // (Without git triggers on here, HEAD isn't followed: turned on again, moves from before don't count)
        w.head = if needs_git { head.map(|(new, _)| new).or(w.head.take()) } else { None };
        w.fetch_head = fetch_head;
    }
    for (t, event, from, to) in to_diff {
        let dir = root.to_path_buf();
        let files = crate::app::spawn_blocking(move || changed_between(&dir, &from, &to)).await.unwrap_or_default();
        if files.iter().any(|f| path_matches(&t.changed, f)) {
            due.push((t, format!("a {event}"), false));
        }
    }
    if notify_pipelines {
        for (repo, state, url, service) in &finished {
            super::team_notify::pipeline_finished(app, repo, state, service, url).await;
        }
    }
    // In a protected environment nothing runs on its own: there's no one to ask first (a favorite's: the project it
    // runs in)
    for (trigger, why, open_only) in due {
        let named = |said: String| match saved {
            Some(project) => format!("{} ({project}): {said}", trigger.name),
            None => format!("{}: {said}", trigger.name),
        };
        let protected = protected_for(app, &trigger, &path).await;
        if !protected.is_empty() {
            crate::events::send(app, "triggers-changed", json!({ "failed": named(format!("didn't run on its own in {}, a protected environment (Run Now asks first)", protected.join(", "))) }));
            continue;
        }
        // (The open project's alone, or an agent's: never once another project opened; the rest in their own project)
        let ran = if open_only || !trigger.agent.trim().is_empty() {
            run_trigger(app, &trigger, &why, now, root).await
        } else {
            run_in(app, &trigger, &why, now, root, Some(&path)).await.map(|_| ())
        };
        if let Err(err) = ran {
            crate::events::send(app, "triggers-changed", json!({ "failed": named(err) }));
        }
    }
    true
}

/// The project's HEAD (`(branch, commit)`) and its commit's first parent.
fn head_and_parent(root: &Path) -> Option<((String, String), Option<String>)> {
    let (branch, commit, repo) = head_of(root)?;
    let parent = git2::Oid::from_str(&commit).ok().and_then(|o| repo.find_commit(o).ok()).and_then(|c| c.parent_id(0).ok()).map(|p| p.to_string());
    Some(((branch, commit), parent))
}

/// The files changed from commit `from` to `to` in the project's repository.
fn changed_between(root: &Path, from: &str, to: &str) -> Vec<String> {
    crate::common::open_repo(root).map(|r| changed_files(&r, from, to)).unwrap_or_default()
}

/// Looks at every trusted saved project, the open one first, every `EVERY` while the app runs (`tick`): each one's
/// triggers turned on here run in it whichever project is open.
pub fn watch(app: &AppCtx) {
    let app = app.clone();
    crate::app::spawn(async move {
        loop {
            tick(&app, crate::clock::now().naive_local()).await;
            tokio::time::sleep(EVERY).await;
        }
    });
}

// ---- The AI Guide: suggesting triggers ----

/// What AI is sent for suggesting triggers, read from `root` (`files` its files), every one of `secrets` masked: its
/// scripts, its `package.json`s' scripts, its CI workflows, the files at its top (lock files and manifests), its
/// services, and the triggers listed now.
pub fn guide_context(root: &Path, files: &[String], secrets: &[String]) -> String {
    use super::ai_guide::{cut, read_cut};
    let scripts = super::ai_guide::scripts_in(files);
    let mut text = format!("### The project's PowerShell scripts\n\n{}\n", if scripts.is_empty() { String::from("None.") } else { scripts.iter().map(|s| format!("- {s}")).collect::<Vec<_>>().join("\n") });
    for package in files.iter().filter(|f| f.rsplit('/').next() == Some("package.json")).take(10) {
        let Some(Ok(json)) = read_cut(root, package, 200_000, secrets).map(|t| serde_json::from_str::<Value>(&t)) else { continue };
        let names: Vec<String> = json["scripts"].as_object().into_iter().flatten().take(30).map(|(name, run)| format!("- {name}: {}", run.as_str().unwrap_or_default())).collect();
        if !names.is_empty() {
            text.push_str(&format!("\n### {package}'s scripts\n\n{}\n", names.join("\n")));
        }
    }
    let ci: Vec<&String> = files.iter().filter(|f| f.starts_with(".github/workflows/") || [".gitlab-ci.yml", "azure-pipelines.yml", "bitbucket-pipelines.yml"].contains(&f.as_str())).take(20).collect();
    text.push_str(&format!("\n### CI workflows\n\n{}\n", if ci.is_empty() { String::from("None.") } else { ci.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n") }));
    let top: Vec<&String> = files.iter().filter(|f| !f.contains('/')).take(60).collect();
    text.push_str(&format!("\n### Files at the project's top\n\n{}\n", top.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n")));
    let services: Vec<String> = crate::common::read_project_text(root, super::project_services::SERVICES_FILE).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["services"].as_array().cloned()).unwrap_or_default().iter().filter_map(|s| s["name"].as_str().map(|n| format!("- {n}: {}", s["run"].as_str().unwrap_or_default()))).collect();
    if !services.is_empty() {
        text.push_str(&format!("\n### The project's services\n\n{}\n", services.join("\n")));
    }
    let listed: Vec<String> = read(root).unwrap_or_default().triggers.iter().map(|t| format!("- {} ({}): {}", t.name, t.id, t.run)).collect();
    text.push_str(&format!("\n### The triggers listed now in {TRIGGERS_FILE}\n\n{}\n", if listed.is_empty() { String::from("None.") } else { listed.join("\n") }));
    cut(&text, super::ai_guide::MOST_CONTEXT)
}

/// What AI is asked for triggers.
pub fn guide_request() -> String {
    format!(
        r#"Propose triggers for Task Proxy's Triggers page ({TRIGGERS_FILE}): scripts the project would do well to run on their own, such as building styles when they change, installing packages after a pull that changed the lock file, or running the tests after a pull, from the project's scripts, CI and services above.

Reply with only a JSON array. Each item is one trigger, with what it runs and at least one moment:
{{"id": "deps", "name": "Install packages", "run": "npm ci", "git": ["pull", "checkout"], "changed": "package-lock.json", "reason": "one line saying why"}}
- "run": one of the project's .ps1 scripts listed above by its path, or a command, run in PowerShell in the project's folder.
- Moments: "files" (a pattern of files changing, such as src/**/*.scss), "git" (any of pull, checkout, commit) with "changed" (only when files matching a pattern changed), "schedule" ({{"at": "08:30", "weekdays": true}} or {{"every": 30}} minutes), "open": true (the project opening), "pipeline" (failed, passed or any: a CI pipeline finishing).
Propose only what the files show is useful, at most six, and keep the triggers listed now."#
    )
}

/// One trigger of AI's answer as one that can be saved (`check`ed, `scripts` the project's .ps1 files). None when it
/// can't be one.
pub fn guide_trigger(item: &Value, scripts: &[String]) -> Option<super::ai_guide::Suggested> {
    use super::ai_guide::{MOST_REASON, one_line, project_path, script_named, slug, text_of, texts_of};
    let name = one_line(&text_of(item, "name"), 60);
    let run = text_of(item, "run");
    if run.contains('\n') || run.chars().count() > 300 {
        return None;
    }
    let run = if run.to_lowercase().ends_with(".ps1") { script_named(scripts, &run)? } else { run };
    let pattern = |key: &str| -> String {
        let text = one_line(&text_of(item, key), 120);
        if text.is_empty() { text } else { project_path(&text).unwrap_or_default() }
    };
    let schedule = item.get("schedule").filter(|s| s.is_object()).map(|s| Schedule {
        at: one_line(&text_of(s, "at"), 5),
        every: s.get("every").and_then(|e| e.as_u64().or_else(|| e.as_str()?.trim().parse().ok())).and_then(|e| u32::try_from(e).ok()).filter(|e| *e > 0),
        weekdays: s.get("weekdays").and_then(Value::as_bool).unwrap_or(false),
    });
    let id = slug(&text_of(item, "id"));
    let trigger = Trigger {
        id: if id.is_empty() { slug(&name) } else { id },
        name,
        run,
        agent: String::new(),
        favorite: String::new(),
        page: None,
        schedule: schedule.filter(|s| !s.at.is_empty() || s.every.is_some()),
        files: pattern("files"),
        git: texts_of(item, "git").into_iter().map(|g| g.to_lowercase()).filter(|g| ["pull", "checkout", "commit"].contains(&g.as_str())).collect(),
        changed: pattern("changed"),
        open: item.get("open").and_then(Value::as_bool).unwrap_or(false),
        app_open: false,
        logs: String::new(),
        pipeline: one_line(&text_of(item, "pipeline"), 10).to_lowercase(),
        tickets: String::new(),
        tickets_everyone: false,
    };
    if trigger.id.is_empty() {
        return None;
    }
    check(&trigger).ok()?;
    Some(super::ai_guide::Suggested { item: serde_json::to_value(&trigger).ok()?, reason: one_line(&text_of(item, "reason"), MOST_REASON) })
}

/// The triggers in AI's answer, each read by `guide_trigger` and named once. None when the answer holds no list.
pub fn guide_answer(answer: &str, scripts: &[String]) -> Option<Vec<super::ai_guide::Suggested>> {
    let items = super::ai_guide::json_list_in(answer, "triggers")?;
    let mut read: Vec<super::ai_guide::Suggested> = Vec::new();
    for item in &items {
        if let Some(s) = guide_trigger(item, scripts)
            && !read.iter().any(|r| r.item["id"] == s.item["id"])
        {
            read.push(s);
        }
    }
    Some(read)
}

/// A trigger's moments as people read them, for the proposal.
pub fn moments_text(t: &Value) -> String {
    let mut said = Vec::new();
    if let Some(files) = t["files"].as_str() {
        said.push(format!("when {files} changes"));
    }
    if let Some(git) = t["git"].as_array() {
        let events: Vec<&str> = git.iter().filter_map(Value::as_str).collect();
        let changed = t["changed"].as_str().map(|c| format!(" changing {c}")).unwrap_or_default();
        said.push(format!("after a {}{changed}", events.join(" or ")));
    }
    if let Some(at) = t["schedule"]["at"].as_str() {
        said.push(format!("at {at}{}", if t["schedule"]["weekdays"] == true { " on weekdays" } else { "" }));
    }
    if let Some(every) = t["schedule"]["every"].as_u64() {
        said.push(format!("every {every} minutes"));
    }
    if t["open"] == true {
        said.push(String::from("when the project opens"));
    }
    if t["appOpen"] == true {
        said.push(String::from("when Task Proxy opens"));
    }
    if let Some(pipeline) = t["pipeline"].as_str() {
        said.push(format!("when a pipeline {}", if pipeline == "any" { "finishes" } else { pipeline }));
    }
    format!("Runs {} {}", t["run"].as_str().unwrap_or_default(), said.join(", "))
}

/// The AI Guide's Suggest Triggers: the project's scripts, CI and services (secrets masked) sent to AI, and its answer
/// compared with the triggers listed now. Only in a trusted project with the AI Guide on. Saves nothing: the window
/// saves what's chosen with `triggers_save`.
pub async fn triggers_guide(app: AppCtx) -> Result<super::ai_guide::Proposal, String> {
    let root = super::ai_guide::ready(&app)?;
    let (current, hash) = read_based(&root)?;
    let secrets = super::secrets::known_values_now(&app);
    let gather_root = root.clone();
    let (context, scripts) = crate::app::spawn_blocking(move || {
        let files = super::ai_guide::files_in(&gather_root);
        (guide_context(&gather_root, &files, &secrets), super::ai_guide::scripts_in(&files))
    })
    .await
    .map_err(|err| err.to_string())?;
    let answer = super::ai_guide::write(&app, &guide_request(), &context).await?;
    let suggested = guide_answer(&answer, &scripts).ok_or_else(|| String::from(super::ai_guide::UNREAD))?;
    let whole = serde_json::to_value(&current).map_err(|err| err.to_string())?;
    Ok(super::ai_guide::compare(whole, "triggers", suggested, super::ai_guide::same_named, moments_text).based(hash))
}

#[cfg(test)]
mod tests;
