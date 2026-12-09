//! Scripts that run on their own: a project's triggers, listed in `.taskproxy/triggers.json` and committed with it,
//! each running a `.ps1` of the project or a command when its moment comes: a schedule (at a time each day, on
//! weekdays only, or every so many minutes), files matching a pattern changing, a git event (a pull, a checkout or a
//! commit, optionally only when files matching a pattern changed), new log entries matching a search of the logs
//! indexed on the Logs page, a CI pipeline finishing (failed, passed, or either) for a repo's pushed commit, or the
//! project opening. Each computer turns on
//! the triggers it runs (`_triggersOn` in the project's values here, never committed), so a teammate's never run
//! unasked; they run only in trusted projects; `app-triggers-paused` pauses them all. A trigger's runs queue in its
//! terminal (`Trigger: {name}`) rather than overlap, and the run says what started it.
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
/// How often the open project is looked at.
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
    fn go(p: &[&str], n: &[&str]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some(&"**"), _) => go(&p[1..], n) || (!n.is_empty() && go(p, &n[1..])),
            (Some(part), Some(name)) => super::logs::matches(part, name) && go(&p[1..], &n[1..]),
            _ => false,
        }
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

/// A project's git HEAD: its branch and commit, and the files changed from `from` (a commit) to it.
fn head_of(root: &Path) -> Option<(String, String, git2::Repository)> {
    let repo = git2::Repository::open(root).ok()?;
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
    for path in changed {
        let Ok(relative) = path.strip_prefix(root) else { continue };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if relative.is_empty() || relative == ".git" || relative.starts_with(".git/") {
            continue;
        }
        let inside = format!("{relative}/");
        files.retain(|p, _| p != &relative && !p.starts_with(&inside));
        let Ok(meta) = std::fs::metadata(path) else { continue };
        let left_out = |p: &Path, dir: bool| ignored.as_ref().is_some_and(|rules| rules.matched_path_or_any_parents(p, dir).is_ignore());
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
        } else if patterns.iter().any(|p| path_matches(p, &relative)) && !left_out(path, false) {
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
    /// For each log trigger, the newest matching entry's time seen (from the first look on, only newer ones count).
    logs_seen: HashMap<String, i64>,
    /// Each repo's CI as last seen (its state and page), once looked at.
    pipelines: Option<HashMap<String, (String, String)>>,
    /// For each ticket trigger, the tickets seen (none until the first look, which only notes them), and when the
    /// plugins were last asked.
    tickets_seen: HashMap<String, std::collections::HashSet<String>>,
    tickets_asked: HashMap<String, NaiveDateTime>,
}

/// What's watched for each project, by its folder, and the project open when last looked.
#[derive(Default)]
pub struct TriggersState(Mutex<HashMap<String, Watched>>, Mutex<Option<String>>);

/// The open project's triggers (none listed: none).
pub fn triggers_list(app: &AppCtx) -> Result<Triggers, String> {
    let root = super::logs::root(app)?;
    read(&root)
}

fn read(root: &Path) -> Result<Triggers, String> {
    match std::fs::read_to_string(root.join(TRIGGERS_FILE)) {
        Ok(text) => serde_json::from_str(&text).map_err(|err| format!("{TRIGGERS_FILE} can't be read: {err}")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Triggers::default()),
        Err(err) => Err(format!("{TRIGGERS_FILE} can't be read: {err}")),
    }
}

/// Whether a trigger is one that can run: named, with what it runs and a moment to run, each of its moments as they
/// can be.
pub fn check(t: &Trigger) -> Result<(), String> {
    if t.name.trim().is_empty() || (t.run.trim().is_empty() && t.agent.trim().is_empty()) {
        return Err(String::from("Each trigger needs a name and what it runs: a script or command, or an agent."));
    }
    if t.schedule.is_none() && t.files.is_empty() && t.git.is_empty() && !t.open && t.logs.trim().is_empty() && t.pipeline.trim().is_empty() && t.tickets.trim().is_empty() {
        return Err(format!("{} needs a moment to run: a schedule, files, a git event, log entries, a pipeline, a new ticket, or the project opening.", t.name));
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

/// Saves the open project's triggers: each named, with an id of its own, what it runs, and when.
pub fn triggers_save(app: &AppCtx, triggers: Triggers) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    for t in &triggers.triggers {
        if t.id.trim().is_empty() || !ids.insert(t.id.clone()) {
            return Err(String::from("Each trigger needs an id of its own."));
        }
        check(t)?;
    }
    let root = super::logs::root(app)?;
    let text = serde_json::to_string_pretty(&triggers).map_err(|err| err.to_string())? + "\n";
    crate::common::write_atomic(&root.join(TRIGGERS_FILE), text.as_bytes()).map_err(|err| format!("{TRIGGERS_FILE} can't be saved: {err}"))
}

/// The open project's triggers, which are on here, whether they're paused, and each one's last run: `{triggers, on,
/// paused, last: {id: {at, why}}}`.
pub fn triggers_status(app: &AppCtx) -> Result<Value, String> {
    let list = triggers_list(app)?;
    let root = super::logs::root(app)?.to_string_lossy().to_string();
    let on = crate::shell_view::project_value(app, ON_KEY).map(|(_, v)| v).unwrap_or(Value::Null);
    let paused = crate::shell_view::app_value(app, PAUSED_KEY) == true;
    let all = app.state::<TriggersState>().0.lock().map_err(|e| e.to_string())?;
    let last: serde_json::Map<String, Value> = all.get(&root).map(|w| w.last.iter().map(|(id, (at, why))| (id.clone(), json!({ "at": at.format("%Y-%m-%d %H:%M").to_string(), "why": why }))).collect()).unwrap_or_default();
    Ok(json!({ "triggers": list.triggers, "on": if on.is_array() { on } else { json!([]) }, "paused": paused, "last": last }))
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

/// Runs `trigger` now in its terminal, queued after a run of it still going, saying what started it.
pub async fn run_trigger(app: &AppCtx, trigger: &Trigger, why: &str, now: NaiveDateTime, expected: &Path) -> Result<(), String> {
    let root = super::logs::root(app)?;
    // (Another project opened since its moment came: never run there)
    if root != expected {
        return Err(String::from("another project was opened, so it didn't run"));
    }
    // (An agent's job, kept with the agents' jobs)
    if !trigger.agent.trim().is_empty() {
        super::agents::agent_run_for(app.clone(), trigger.agent.trim().to_string(), super::agents::providers(), why.to_string())?;
        if let Ok(mut all) = app.state::<TriggersState>().0.lock() {
            all.entry(root.to_string_lossy().to_string()).or_default().last.insert(trigger.id.clone(), (now, why.to_string()));
        }
        crate::events::send(app, "triggers-changed", json!({}));
        return Ok(());
    }
    let target = super::runs::run_target(app.state(), app.state(), None)?;
    super::runs::require_trusted(app, &target)?;
    super::runs::run_script(
        app.clone(),
        app.state(),
        app.state(),
        app.state(),
        format!("Trigger: {}", trigger.name.trim()),
        script_of(&root, trigger, why),
        Vec::new(),
        false,
        None,
        None,
        None,
        Some(true),
        Some(false),
        None,
    )
    .await?;
    if let Ok(mut all) = app.state::<TriggersState>().0.lock() {
        all.entry(root.to_string_lossy().to_string()).or_default().last.insert(trigger.id.clone(), (now, why.to_string()));
    }
    crate::events::send(app, "triggers-changed", json!({}));
    Ok(())
}

/// Runs trigger `id` of the open project now (Run Now), as it would run on its own.
pub async fn trigger_run(app: AppCtx, id: String, confirmed: bool) -> Result<(), String> {
    let list = triggers_list(&app)?;
    let trigger = list.triggers.iter().find(|t| t.id == id).ok_or_else(|| String::from("That trigger isn't in this project."))?;
    super::page_scripts::require_confirmed_in(&app, &[None], confirmed).await?;
    let root = super::logs::root(&app)?;
    run_trigger(&app, trigger, "Run Now", chrono::Local::now().naive_local(), &root).await
}

/// Looks at the open project once: each trigger on here whose moment came runs (`now` this computer's clock).
pub async fn tick(app: &AppCtx, now: NaiveDateTime) {
    let Ok(root) = super::logs::root(app) else { return };
    let key = root.to_string_lossy().to_string();
    // Another project opened (or this one again): what's watched starts afresh, and its opening counts
    let reopened = app.state::<TriggersState>().1.lock().map(|mut open| open.replace(key.clone()).as_ref() != Some(&key)).unwrap_or(false);
    if reopened && let Ok(mut all) = app.state::<TriggersState>().0.lock() {
        let last = all.remove(&key).map(|w| w.last).unwrap_or_default();
        all.insert(key.clone(), Watched { last, ..Default::default() });
    }
    if crate::shell_view::app_value(app, PAUSED_KEY) == true || !crate::shell_view::open_project_trusted(app) {
        return;
    }
    let Ok(list) = read(&root) else { return };
    let on: Vec<String> = crate::shell_view::project_value(app, ON_KEY).and_then(|(_, v)| serde_json::from_value(v).ok()).unwrap_or_default();
    // (And the agents turned on here that run on their own, each as a trigger of its `when`)
    let agents_on: Vec<String> = crate::shell_view::project_value(app, super::agents::ON_KEY).and_then(|(_, v)| serde_json::from_value(v).ok()).unwrap_or_default();
    let agent_triggers = if agents_on.is_empty() { Vec::new() } else { super::agents::agent_triggers(&super::agents::agents_of(&root), &agents_on) };
    let mine: Vec<&Trigger> = list.triggers.iter().filter(|t| on.contains(&t.id)).chain(agent_triggers.iter()).collect();
    if mine.is_empty() {
        return;
    }
    let patterns: Vec<String> = mine.iter().filter(|t| !t.files.is_empty()).map(|t| t.files.clone()).collect();
    let needs_git = mine.iter().any(|t| !t.git.is_empty());
    // The files as last read, and what the system says changed since (its file events, once watched)
    let (before, changes) = if patterns.is_empty() {
        (None, None)
    } else {
        let os = crate::os::of(app);
        app.state::<TriggersState>().0.lock().ok().map_or((None, None), |mut all| {
            let w = all.entry(key.clone()).or_default();
            if w.watch.is_none() && !w.watch_failed {
                w.watch = os.watch_files(&root);
                w.watch_failed = w.watch.is_none();
            }
            let changes = w.watch.as_mut().map(|watch| watch.take());
            (w.files.clone().filter(|_| w.patterns == patterns), changes)
        })
    };
    // What's here now (off the runtime's threads: a walk and git): the files, HEAD and its first parent, FETCH_HEAD's time
    let (files, head, fetch_head) = {
        let (root, patterns) = (root.clone(), patterns.clone());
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
            (files, head, fetch)
        })
        .await
        .unwrap_or((None, None, None))
    };
    // New log entries matching each log trigger's search, since the newest seen (off the runtime's threads)
    let log_triggers: Vec<(String, String)> = mine.iter().filter(|t| !t.logs.trim().is_empty()).map(|t| (t.id.clone(), t.logs.clone())).collect();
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
    // CI pipelines of the project's repos, when a trigger waits for one or the team's told of them
    let notify_pipelines = super::team_notify::wants(app, "pipelines");
    let ci = if mine.iter().any(|t| !t.pipeline.trim().is_empty()) || notify_pipelines {
        super::ci_status::get_git_repo_ci_status(app.clone(), app.state()).await.ok().map(|all| {
            all.into_iter().map(|(repo, s)| (repo, (serde_json::to_value(s.state).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default(), s.url, s.service))).collect::<HashMap<String, (String, String, String)>>()
        })
    } else {
        None
    };
    // New tickets for each ticket trigger, asked every `TICKETS_EVERY` (the plugins ask their services)
    let ticket_triggers: Vec<Trigger> = {
        let asked: HashMap<String, NaiveDateTime> = app.state::<TriggersState>().0.lock().ok().and_then(|all| all.get(&key).map(|w| w.tickets_asked.clone())).unwrap_or_default();
        mine.iter().filter(|t| !t.tickets.trim().is_empty() && asked.get(&t.id).is_none_or(|at| now - *at >= TICKETS_EVERY)).map(|t| (*t).clone()).collect()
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
    let mut due: Vec<(Trigger, String)> = Vec::new();
    {
        let Ok(mut all) = app.state::<TriggersState>().0.lock() else { return };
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
            if !w.opened && t.open {
                due.push(((*t).clone(), String::from("the project opening")));
                continue;
            }
            if let Some(s) = &t.schedule
                && w.since.is_some()
                && schedule_due(s, since, now, last)
            {
                due.push(((*t).clone(), String::from("its schedule")));
                continue;
            }
            if !t.files.is_empty()
                && let (Some(before), Some(after)) = (&w.files, &files)
            {
                let moved: Vec<&String> = after.iter().filter(|(p, m)| path_matches(&t.files, p) && before.get(*p) != Some(m)).map(|(p, _)| p).chain(before.keys().filter(|p| path_matches(&t.files, p) && !after.contains_key(*p))).collect();
                if let Some(first) = moved.first() {
                    due.push(((*t).clone(), format!("{first} changing")));
                    continue;
                }
            }
            if let Some((repo, state, _, service)) = finished.iter().find(|(_, state, _, _)| pipeline_matches(&t.pipeline, state)) {
                let place = if repo.is_empty() { String::new() } else { format!(" in {repo}") };
                due.push(((*t).clone(), format!("{service}{place} {}", if state == "failure" { "failing" } else { "passing" })));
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
                        due.push(((*t).clone(), format!("a new ticket {key}: {title}")));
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
                    due.push(((*t).clone(), format!("{count} new log {} matching {}", if *count == 1 { "entry" } else { "entries" }, t.logs)));
                    continue;
                }
            }
            if !t.git.is_empty()
                && let (Some(old), Some((new, parent))) = (&w.head, &head)
            {
                let pulled = fetch_head.is_some() && fetch_head != w.fetch_head;
                let event = match git_event(old, new, parent.as_deref()) {
                    Some("commit") if pulled => Some("pull"),
                    other => other,
                };
                if let Some(event) = event
                    && t.git.iter().any(|g| g == event)
                {
                    if t.changed.is_empty() {
                        due.push(((*t).clone(), format!("a {event}")));
                    } else {
                        // (Which files it changed is read once the lock is let go, off the runtime's threads)
                        to_diff.push(((*t).clone(), event.to_string(), old.1.clone(), new.1.clone()));
                    }
                }
            }
        }
        w.since = Some(now);
        w.opened = true;
        if files.is_some() {
            w.files = files;
            w.patterns = patterns.clone();
        }
        if let Some((new, _)) = &head {
            w.head = Some(new.clone());
        }
        w.fetch_head = fetch_head;
    }
    for (t, event, from, to) in to_diff {
        let dir = root.clone();
        let files = crate::app::spawn_blocking(move || changed_between(&dir, &from, &to)).await.unwrap_or_default();
        if files.iter().any(|f| path_matches(&t.changed, f)) {
            due.push((t, format!("a {event}")));
        }
    }
    for (repo, state, url, service) in &finished {
        if notify_pipelines {
            super::team_notify::pipeline_finished(app, repo, state, service, url).await;
        }
    }
    // In a protected environment nothing runs on its own: there's no one to ask first
    let protected = app.state::<crate::datatypes::CurrentProject>().lock().ok().and_then(|p| super::page_scripts::protected_environment(&p.data));
    for (trigger, why) in due {
        if let Some(env) = &protected {
            crate::events::send(app, "triggers-changed", json!({ "failed": format!("{}: didn't run on its own in {env}, a protected environment (Run Now asks first)", trigger.name) }));
            continue;
        }
        if let Err(err) = run_trigger(app, &trigger, &why, now, &root).await {
            crate::events::send(app, "triggers-changed", json!({ "failed": format!("{}: {err}", trigger.name) }));
        }
    }
}

/// The project's HEAD (`(branch, commit)`) and its commit's first parent.
fn head_and_parent(root: &Path) -> Option<((String, String), Option<String>)> {
    let (branch, commit, repo) = head_of(root)?;
    let parent = git2::Oid::from_str(&commit).ok().and_then(|o| repo.find_commit(o).ok()).and_then(|c| c.parent_id(0).ok()).map(|p| p.to_string());
    Some(((branch, commit), parent))
}

/// The files changed from commit `from` to `to` in the project's repository.
fn changed_between(root: &Path, from: &str, to: &str) -> Vec<String> {
    git2::Repository::open(root).map(|r| changed_files(&r, from, to)).unwrap_or_default()
}

/// Looks at the open project every `EVERY` while the app runs.
pub fn watch(app: &AppCtx) {
    let app = app.clone();
    crate::app::spawn(async move {
        loop {
            tick(&app, chrono::Local::now().naive_local()).await;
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
    let services: Vec<String> = std::fs::read_to_string(root.join(super::project_services::SERVICES_FILE)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["services"].as_array().cloned()).unwrap_or_default().iter().filter_map(|s| s["name"].as_str().map(|n| format!("- {n}: {}", s["run"].as_str().unwrap_or_default()))).collect();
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
        schedule: schedule.filter(|s| !s.at.is_empty() || s.every.is_some()),
        files: pattern("files"),
        git: texts_of(item, "git").into_iter().map(|g| g.to_lowercase()).filter(|g| ["pull", "checkout", "commit"].contains(&g.as_str())).collect(),
        changed: pattern("changed"),
        open: item.get("open").and_then(Value::as_bool).unwrap_or(false),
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
    let current = read(&root)?;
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
    Ok(super::ai_guide::compare(whole, "triggers", suggested, super::ai_guide::same_named, moments_text))
}

#[cfg(test)]
mod tests;
