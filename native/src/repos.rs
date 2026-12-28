//! Git Across Repos (`/repos`, `NativePage::Repos`): the same git action in many saved projects at once, as a change
//! across a shared library and the apps that use it needs (the Tasks page's "Work across repos").
//!
//! The projects are every saved one, a saved group of them, or the ones picked (`app-repos` in the app's data, groups
//! made, renamed and deleted in place). Each is worked on in the repo its Git Controller chose. The table shows each
//! one's repo, branch, changes, ahead and behind, CI, and the last action's result, each row filled in as it's read or
//! as it ends; the services run the actions (`services/across_repos.rs`), four projects at a time, and Cancel stops
//! what hasn't started. Commits are reviewed first, each project's changes listed with their diffs and each project
//! and file included or left out, and go through the commit queue with each project's Run Before Commit script, as
//! the Git Controller's do. Pull requests open in every chosen project at once through a git hosting plugin that
//! contributes `pullRequests` (the plugin spec's, `repos_pull_requests`), each row linking to the one opened, or on that
//! plugin's New pull request page in the row's project. Search & Replace (`search.rs`) searches the chosen projects'
//! files at once and replaces in them, then commits and pushes what it replaced.

pub mod search;

use crate::git_model::{self, Change, Inclusion};
use fabric_ui::widgets::{Column, ListOptions, Selection, TableSort};
use fabric_ui::Ui;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// Where the choice of projects and the groups are kept, in the app's data.
pub const KEY: &str = "app-repos";
/// The tabs, kept per project (`_reposTab`).
pub const TABS: &[&str] = &["Status", "Pull & Push", "Branch", "Commit", "Pull Requests", "Scripts", search::TAB];
/// The most lines of a diff shown in the review; the rest are in the Git Controller.
const MOST_DIFF_LINES: usize = 400;
/// The plugin page that opens a pull request (GitHub's `new-pull`).
pub const NEW_PULL: &str = "new-pull";

/// Which projects are chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Using {
    #[default]
    All,
    Group,
    Picked,
}

impl Using {
    fn id(self) -> &'static str {
        match self {
            Using::All => "all",
            Using::Group => "group",
            Using::Picked => "picked",
        }
    }
}

/// The projects chosen, the ones picked, and the groups saved, as `app-repos` keeps them:
/// `{ using, group, picked: [path], groups: { name: [path] } }`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choice {
    pub using: Using,
    /// The group chosen, when `using` is `Group`.
    pub group: String,
    pub picked: Vec<String>,
    pub groups: BTreeMap<String, Vec<String>>,
}

fn paths(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(|p| p.as_str().map(String::from)).collect()
}

fn same(a: &str, b: &str) -> bool {
    a.replace('\\', "/") == b.replace('\\', "/")
}

impl Choice {
    pub fn read(value: &Value) -> Choice {
        let using = match value["using"].as_str() {
            Some("group") => Using::Group,
            Some("picked") => Using::Picked,
            _ => Using::All,
        };
        let groups = value["groups"]
            .as_object()
            .map(|groups| groups.iter().map(|(name, list)| (name.clone(), paths(list))).collect())
            .unwrap_or_default();
        Choice { using, group: value["group"].as_str().unwrap_or_default().to_string(), picked: paths(&value["picked"]), groups }
    }

    pub fn value(&self) -> Value {
        json!({ "using": self.using.id(), "group": self.group, "picked": self.picked, "groups": self.groups })
    }

    /// The paths the projects are picked from: the group's, or the ones picked (None: every project).
    fn list(&self) -> Option<&Vec<String>> {
        match self.using {
            Using::All => None,
            Using::Group => self.groups.get(&self.group),
            Using::Picked => Some(&self.picked),
        }
    }

    /// The projects chosen, of `saved` (name and path), in the order they're saved.
    pub fn chosen(&self, saved: &[(String, String)]) -> Vec<(String, String)> {
        match (self.using, self.list()) {
            (Using::All, _) => saved.to_vec(),
            (_, None) => Vec::new(),
            (_, Some(list)) => saved.iter().filter(|(_, path)| list.iter().any(|p| same(p, path))).cloned().collect(),
        }
    }

    /// Whether `path` is in the group chosen, or picked.
    pub fn has(&self, path: &str) -> bool {
        self.list().is_some_and(|list| list.iter().any(|p| same(p, path)))
    }

    /// Puts `path` in the group chosen, or the ones picked, or takes it out.
    pub fn toggle(&mut self, path: &str) {
        let list = match self.using {
            Using::All => return,
            Using::Group => match self.groups.get_mut(&self.group) {
                Some(list) => list,
                None => return,
            },
            Using::Picked => &mut self.picked,
        };
        if let Some(at) = list.iter().position(|p| same(p, path)) {
            list.remove(at);
        } else {
            list.push(path.to_string());
        }
    }

    /// Makes a group (with the projects chosen now in it) and chooses it.
    pub fn add_group(&mut self, name: &str, with: Vec<String>) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(String::from("Name the group first."));
        }
        if self.groups.contains_key(name) {
            return Err(format!("There's a group named {name} already."));
        }
        self.groups.insert(name.to_string(), with);
        self.using = Using::Group;
        self.group = name.to_string();
        Ok(())
    }

    pub fn rename_group(&mut self, from: &str, to: &str) -> Result<(), String> {
        let to = to.trim();
        if to.is_empty() {
            return Err(String::from("Name the group first."));
        }
        if to == from {
            return Ok(());
        }
        if self.groups.contains_key(to) {
            return Err(format!("There's a group named {to} already."));
        }
        let list = self.groups.remove(from).ok_or_else(|| format!("There's no group named {from}."))?;
        self.groups.insert(to.to_string(), list);
        if self.group == from {
            self.group = to.to_string();
        }
        Ok(())
    }

    /// Deletes a group, choosing every project in its place when it was chosen.
    pub fn delete_group(&mut self, name: &str) {
        self.groups.remove(name);
        if self.group == name {
            self.group = self.groups.keys().next().cloned().unwrap_or_default();
            if self.group.is_empty() && self.using == Using::Group {
                self.using = Using::All;
            }
        }
    }
}

/// A project's result for the action going or last done.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Waiting,
    /// `url`: a web address the result names, such as the pull request opened.
    Done { ok: bool, text: String, url: Option<String> },
}

/// A row's outcome from a project's result as the services send it (`{ok, text, url}`).
fn done(row: &Value) -> Outcome {
    Outcome::Done {
        ok: row["ok"].as_bool().unwrap_or(false),
        text: row["text"].as_str().unwrap_or_default().to_string(),
        url: row["url"].as_str().filter(|url| url.starts_with("https://")).map(String::from),
    }
}

/// One project in the review before a commit: what it commits with (`repos_details`), whether it's included, its
/// changes, and the file whose diff is shown.
#[derive(Clone, Debug)]
pub struct Reviewed {
    pub path: String,
    pub name: String,
    pub details: Value,
    /// Its Run Before Commit script as the commit sends it (`commit_script`), read once.
    pub script: Result<Value, String>,
    pub include: bool,
    pub changes: Option<Result<Vec<Change>, String>>,
    pub shown: Option<(String, Option<Result<DiffText, String>>)>,
}

/// A diff as the review shows it: its first `MOST_DIFF_LINES` lines, split once when it's read rather than every frame
/// (2026-12-10: a long diff was split into lines, all of them, each frame it showed), and how many lines more.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiffText {
    pub lines: Vec<String>,
    pub more: usize,
}

impl DiffText {
    pub fn of(text: &str) -> DiffText {
        #[cfg(test)]
        SPLIT.with(|n| n.set(n.get() + 1));
        let mut lines = text.lines();
        let shown = lines.by_ref().take(MOST_DIFF_LINES).map(String::from).collect();
        DiffText { lines: shown, more: lines.count() }
    }
}

#[cfg(test)]
thread_local! {
    /// How many diffs were split into lines on this thread.
    static SPLIT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The Run Before Commit script a project's commit runs, as its Git Controller would send it, with the values chosen
/// there: null when it has none, or why it can't run.
pub fn commit_script(details: &Value) -> Result<Value, String> {
    let Some(path) = details["script"].as_str().filter(|p| !p.is_empty()) else {
        return Ok(Value::Null);
    };
    let Some(text) = details["scriptText"].as_str() else {
        return Err(format!("{path}, its Run Before Commit script, can't be read."));
    };
    let params = git_model::script_params(text);
    let saved = details["values"].as_object().cloned().unwrap_or_default();
    let values: Map<String, Value> = params.iter().map(|p| (p.name.clone(), git_model::starting_value(p, &saved))).collect();
    let missing = git_model::missing_values(&params, &values);
    if !missing.is_empty() {
        return Err(format!("Fill in {} for {path} in its Git Controller first.", missing.join(", ")));
    }
    Ok(json!({ "path": path, "content": git_model::before_commit_script(path, &params, &values) }))
}

/// Whether a project in the review commits: included, with a file included and a script that can run.
pub fn ready(project: &Reviewed) -> bool {
    project.include
        && project.script.is_ok()
        && matches!(&project.changes, Some(Ok(changes)) if changes.iter().any(|c| c.include == Inclusion::Include))
}

/// What the review sends to commit: an item for each project included with a file included, and why each other
/// project included can't commit (its path and why).
pub fn commit_items(review: &[Reviewed]) -> (Vec<Value>, Vec<(String, String)>) {
    let (mut items, mut skipped) = (Vec::new(), Vec::new());
    for project in review.iter().filter(|p| p.include) {
        let Some(Ok(changes)) = &project.changes else {
            skipped.push((project.path.clone(), String::from("Its changes weren't read.")));
            continue;
        };
        let files: Vec<&str> = changes.iter().filter(|c| c.include == Inclusion::Include).map(|c| c.path.as_str()).collect();
        if files.is_empty() {
            skipped.push((project.path.clone(), String::from("No file is included.")));
            continue;
        }
        let script = match &project.script {
            Ok(script) => script.clone(),
            Err(why) => {
                skipped.push((project.path.clone(), why.clone()));
                continue;
            }
        };
        let excluded: Vec<&str> = changes.iter().filter(|c| c.include == Inclusion::Exclude).map(|c| c.path.as_str()).collect();
        items.push(json!({
            "project": project.path,
            "repo": project.details["repo"].as_str().unwrap_or_default(),
            "files": files,
            "excluded": excluded,
            "ignored": project.details["ignored"],
            "script": script,
        }));
    }
    (items, skipped)
}

enum Incoming {
    Status(String, Value),
    Ci(String, Value),
    Statuses(Value),
    Cis(Value),
    Row(Value),
    BatchDone(String, Result<Value, String>),
    /// A batch refused until asked: its id, what it was (what, command, arguments), and the protected environments.
    Protected(String, (String, String, Value), String),
    /// What each project commits with, for review number `.0`; then each one's changes and a file's diff, for it.
    Details(u64, Result<Value, String>),
    Changes(u64, String, Result<Value, String>),
    Diff(u64, String, String, Result<Value, String>),
    Plugins(Value),
    Choice(Value),
    Note(String, &'static str),
    /// The branches the chosen projects have (`repos_branches`), for the projects asked about.
    Branches(Vec<String>, Vec<String>),
    /// The Search & Replace tab's answers.
    Search(search::SearchIncoming),
}

pub struct Repos {
    /// The branches the chosen projects have, for the projects they were read for.
    branches: Option<(Vec<String>, Vec<String>)>,
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    listener: u64,
    pub choice: Choice,
    choice_read: bool,
    pub tab: usize,
    kept: crate::kept_tab::KeptTab,
    /// Each project's repo status and CI, by path.
    pub status: Value,
    pub ci: Value,
    /// Each project's result for the action going or last done, by path, and what it was.
    pub rows: BTreeMap<String, Outcome>,
    pub done_what: String,
    /// The batch going: its id and what it does.
    pub batch: Option<(String, String)>,
    pub note: Option<(String, &'static str)>,
    /// A batch waiting for the question about the protected environments it would run in.
    pub confirm: crate::protect::Confirm<(String, String, Value)>,
    pub branch: String,
    pub message: String,
    pub review: Option<Vec<Reviewed>>,
    reviewing: bool,
    /// Which review is the newest asked for: answers to an older one are left out, since they can come after a newer
    /// one's.
    review_asked: u64,
    /// Scripts: a project script file (0) or a command (1), and each one typed.
    pub script_mode: usize,
    /// The open project's scripts, offered as the one to run in each.
    script_picker: Option<crate::pickers::PathPicker>,
    pub script: String,
    pub command: String,
    /// Projects shown with checkboxes to put them in the group or the ones picked.
    pub editing: bool,
    /// The group dialog, while open: the group edited (None: a new one) and the name typed.
    pub group_form: Option<(Option<String>, String)>,
    /// A group asked to be deleted.
    pub deleting: Option<String>,
    /// The plugins installed with a New pull request page: id and name.
    pub pull_plugins: Vec<(String, String)>,
    /// The plugins that open pull requests themselves (`pullRequests`): id and name; the one chosen.
    pub open_plugins: Vec<(String, String)>,
    pub open_plugin: usize,
    /// What each pull request opens with: blank title and base are each project's own.
    pub pr_title: String,
    pub pr_body: String,
    pub pr_base: String,
    pub pr_draft: bool,
    /// Open Pull Requests was clicked, and is asked about before anything is sent.
    pub confirming_pulls: bool,
    loaded: bool,
    selection: Selection,
    sort: Option<TableSort>,
    /// A project to open (name and path), then the page to show in it, for the shell.
    pub open: Option<(String, String, String)>,
    /// A project to open (name and path), then a search result to show in its Files, for the shell.
    pub open_found: Option<(String, String, crate::search::Go)>,
    /// The Search & Replace tab.
    pub search: search::AcrossSearch,
    /// Scripts started, for the shell to show Terminals.
    pub started: bool,
}

impl Drop for Repos {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl Repos {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Repos {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                let item = match event {
                    "repos-status" => Incoming::Status(payload["path"].as_str().unwrap_or_default().to_string(), payload["status"].clone()),
                    "project-ci-status" => Incoming::Ci(payload["path"].as_str().unwrap_or_default().to_string(), payload["status"].clone()),
                    "repos-result" => Incoming::Row(payload.clone()),
                    "data-changed" if payload["set"].get(KEY).is_some() => Incoming::Choice(payload["set"][KEY].clone()),
                    _ => return,
                };
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(item);
                }
                wake();
            })
        };
        Repos {
            app,
            inbox,
            wake,
            listener,
            choice: Choice::default(),
            choice_read: false,
            tab: 0,
            kept: crate::kept_tab::KeptTab::new("_reposTab"),
            status: Value::Null,
            ci: Value::Null,
            rows: BTreeMap::new(),
            done_what: String::new(),
            batch: None,
            note: None,
            confirm: crate::protect::Confirm::default(),
            branch: String::new(),
            message: String::new(),
            review: None,
            reviewing: false,
            review_asked: 0,
            script_mode: 0,
            script_picker: None,
            script: String::new(),
            command: String::new(),
            editing: false,
            group_form: None,
            deleting: None,
            pull_plugins: Vec::new(),
            open_plugins: Vec::new(),
            open_plugin: 0,
            pr_title: String::new(),
            pr_body: String::new(),
            pr_base: String::new(),
            branches: None,
            pr_draft: false,
            confirming_pulls: false,
            loaded: false,
            selection: Selection::default(),
            sort: None,
            open: None,
            open_found: None,
            search: search::AcrossSearch::default(),
            started: false,
        }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    /// Every saved project: name and path.
    fn saved(&self) -> Vec<(String, String)> {
        taskproxy::shell_view::projects(&self.app).into_iter().map(|p| (p.name, p.path)).collect()
    }

    /// The projects chosen: name and path.
    pub fn chosen(&self) -> Vec<(String, String)> {
        self.choice.chosen(&self.saved())
    }

    /// The branches the chosen projects have, read again when the projects chosen change.
    fn branch_names(&mut self) -> Vec<String> {
        let paths = self.chosen_paths();
        if self.branches.as_ref().is_none_or(|(asked, _)| *asked != paths) {
            self.branches = Some((paths.clone(), Vec::new()));
            let asked = paths.clone();
            self.call("repos_branches", json!({ "projects": paths }), move |r| {
                let names = r.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().filter_map(|b| b["name"].as_str().map(String::from)).collect();
                Incoming::Branches(asked, names)
            });
        }
        self.branches.as_ref().map(|(_, names)| names.clone()).unwrap_or_default()
    }

    fn chosen_paths(&self) -> Vec<String> {
        self.chosen().into_iter().map(|(_, path)| path).collect()
    }

    fn save_choice(&self) {
        self.call("patch_app_data", json!({ "patch": { "set": { KEY: self.choice.value() } }, "screen": "native-repos" }), |r| match r {
            Ok(_) => Incoming::Note(String::new(), ""),
            Err(err) => Incoming::Note(err, "danger"),
        });
    }

    /// Reads each chosen project's status and CI again.
    pub fn refresh(&mut self) {
        let projects = self.chosen_paths();
        if projects.is_empty() {
            return;
        }
        self.call("repos_status", json!({ "projects": projects }), |r| Incoming::Statuses(r.unwrap_or(Value::Null)));
        self.call("get_project_ci_status", json!({}), |r| Incoming::Cis(r.unwrap_or(Value::Null)));
    }

    /// Starts an action across the projects chosen: `command` with `args` (and the batch and projects added).
    pub fn start(&mut self, what: &str, command: &str, mut args: Value) {
        if self.batch.is_some() {
            return;
        }
        // (A replacement's are the projects it has files for)
        let projects = match (args.get("items").and_then(Value::as_array), args.get("files").and_then(Value::as_object)) {
            (Some(items), _) => items.iter().filter_map(|i| i["project"].as_str().map(String::from)).collect(),
            (None, Some(files)) => files.keys().cloned().collect(),
            (None, None) => self.chosen_paths(),
        };
        if projects.is_empty() {
            self.note = Some((String::from("Choose at least one project first."), "warning"));
            return;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let asked = (what.to_string(), command.to_string(), args.clone());
        args["batch"] = json!(id);
        if args.get("items").is_none() && args.get("files").is_none() {
            args["projects"] = json!(projects);
        }
        self.rows = projects.iter().map(|p| (p.clone(), Outcome::Waiting)).collect();
        self.done_what = what.to_string();
        self.batch = Some((id.clone(), what.to_string()));
        self.note = None;
        self.selection = Selection::default();
        self.call(command, args, move |r| match r {
            Err(err) if crate::protect::refused_env(&err).is_some() => Incoming::Protected(id, asked, crate::protect::refused_env(&err).unwrap_or_default()),
            r => Incoming::BatchDone(id, r),
        });
    }

    pub fn cancel(&mut self) {
        if let Some((id, _)) = &self.batch {
            self.call("repos_cancel", json!({ "batch": id }), |r| match r {
                Ok(_) => Incoming::Note(String::from("Cancelled: projects not started yet won't start."), "info"),
                Err(err) => Incoming::Note(err, "danger"),
            });
        }
    }

    /// Reads what each chosen project commits with, then each one's changes, for the review.
    pub fn review_changes(&mut self) {
        let projects = self.chosen_paths();
        if projects.is_empty() {
            self.note = Some((String::from("Choose at least one project first."), "warning"));
            return;
        }
        self.reviewing = true;
        self.review = None;
        self.review_asked += 1;
        let asked = self.review_asked;
        self.call("repos_details", json!({ "projects": projects }), move |r| Incoming::Details(asked, r));
    }

    /// Commits the message in each project the review includes.
    pub fn commit(&mut self) {
        let message = self.message.trim().to_string();
        if message.is_empty() {
            self.note = Some((String::from("Write a commit message to commit."), "warning"));
            return;
        }
        let Some(review) = &self.review else {
            self.note = Some((String::from("Review the changes first."), "warning"));
            return;
        };
        let (items, skipped) = commit_items(review);
        if items.is_empty() {
            self.note = Some((String::from("No project has a file included to commit."), "warning"));
            return;
        }
        self.start("Commit", "repos_commit", json!({ "message": message, "items": items }));
        for (path, why) in skipped {
            self.rows.insert(path, Outcome::Done { ok: false, text: format!("Not committed: {why}"), url: None });
        }
    }

    fn receive(&mut self, item: Incoming) {
        match item {
            Incoming::Status(path, status) => crate::git::set_project_value(&mut self.status, path, status),
            Incoming::Ci(path, status) => crate::git::set_project_value(&mut self.ci, path, status),
            Incoming::Statuses(all) => {
                for (path, status) in all.as_object().into_iter().flatten() {
                    crate::git::set_project_value(&mut self.status, path.clone(), status.clone());
                }
            }
            Incoming::Cis(all) => {
                for (path, status) in all.as_object().into_iter().flatten() {
                    crate::git::set_project_value(&mut self.ci, path.clone(), status.clone());
                }
            }
            Incoming::Row(row) => {
                let ours = self.batch.as_ref().is_some_and(|(id, _)| row["batch"] == id.as_str());
                if let (true, Some(path)) = (ours, row["path"].as_str()) {
                    self.rows.insert(path.to_string(), done(&row));
                }
            }
            Incoming::Protected(id, asked, env) => {
                if self.batch.as_ref().is_none_or(|(going, _)| *going != id) {
                    return;
                }
                self.batch = None;
                self.rows.clear();
                // (A command, or a commit's Run Before Commit script, that looks like it deletes data asks for the name)
                let scripts = asked.2["items"].as_array().into_iter().flatten().filter_map(|i| i.pointer("/script/content").and_then(Value::as_str));
                let deletes = asked.2.pointer("/script/command").and_then(Value::as_str).is_some_and(crate::protect::deletes_data) || scripts.into_iter().any(crate::protect::deletes_data);
                self.confirm.ask(asked, env, deletes);
            }
            Incoming::BatchDone(id, result) => {
                if self.batch.as_ref().is_none_or(|(going, _)| *going != id) {
                    return;
                }
                match result {
                    Ok(rows) => {
                        for row in rows.as_array().into_iter().flatten() {
                            if let Some(path) = row["path"].as_str() {
                                self.rows.insert(path.to_string(), done(row));
                            }
                        }
                        let failed = self.rows.values().filter(|o| matches!(o, Outcome::Done { ok: false, .. })).count();
                        let what = self.batch.as_ref().map(|(_, w)| w.clone()).unwrap_or_default();
                        self.note = Some(if failed == 0 {
                            (format!("{what}: done in every project."), "success")
                        } else {
                            (format!("{what}: {failed} of {} didn't. Each one's result is in its row.", self.rows.len()), "warning")
                        });
                    }
                    Err(err) => {
                        for outcome in self.rows.values_mut().filter(|o| **o == Outcome::Waiting) {
                            *outcome = Outcome::Done { ok: false, text: err.clone(), url: None };
                        }
                        self.note = Some((err, "danger"));
                    }
                }
                let what = self.batch.as_ref().map(|(_, w)| w.clone()).unwrap_or_default();
                self.batch = None;
                if std::mem::take(&mut self.search.commit_going) {
                    self.commit_done();
                } else if what == "Commit" {
                    self.review = None;
                } else if what == "Replace" {
                    self.replace_done();
                }
                self.refresh();
            }
            Incoming::Details(asked, _) | Incoming::Changes(asked, _, _) | Incoming::Diff(asked, _, _, _) if asked != self.review_asked => {}
            Incoming::Details(_, Err(err)) => {
                self.reviewing = false;
                self.note = Some((err, "danger"));
            }
            Incoming::Details(asked, Ok(list)) => {
                self.reviewing = false;
                let mut review = Vec::new();
                for details in list.as_array().into_iter().flatten() {
                    let path = details["path"].as_str().unwrap_or_default().to_string();
                    let has_repo = details["repo"].is_string();
                    if has_repo {
                        let p = path.clone();
                        self.call("get_git_changes", json!({ "path": details["repo"], "project": path }), move |r| Incoming::Changes(asked, p, r));
                    }
                    review.push(Reviewed {
                        name: details["name"].as_str().unwrap_or_default().to_string(),
                        path,
                        script: commit_script(details),
                        details: details.clone(),
                        include: has_repo,
                        changes: (!has_repo).then(|| Err(String::from("This project has no git repo."))),
                        shown: None,
                    });
                }
                self.review = Some(review);
            }
            Incoming::Changes(_, path, result) => {
                let Some(project) = self.review.as_mut().and_then(|r| r.iter_mut().find(|p| p.path == path)) else { return };
                let repo = project.details["repo"].as_str().unwrap_or_default().to_string();
                let ignored: Vec<String> = project.details["ignored"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect();
                project.changes = Some(result.map(|lines| {
                    lines
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|l| l.as_str().and_then(git_model::parse_change))
                        .map(|mut change| {
                            if ignored.contains(&format!("{repo}/{}", change.path)) {
                                change.include = Inclusion::Ignore;
                            }
                            change
                        })
                        .collect()
                }));
                if project.changes.as_ref().is_some_and(|c| c.as_ref().is_ok_and(|c| !c.iter().any(|c| c.include == Inclusion::Include))) {
                    project.include = false;
                }
            }
            Incoming::Diff(_, path, file, result) => {
                if let Some(project) = self.review.as_mut().and_then(|r| r.iter_mut().find(|p| p.path == path))
                    && let Some((shown, diff)) = &mut project.shown
                    && *shown == file
                {
                    *diff = Some(result.map(|d| DiffText::of(d.as_str().unwrap_or_default())));
                }
            }
            Incoming::Plugins(list) => {
                let enabled: Vec<&Value> = list.as_array().into_iter().flatten().filter(|p| p["enabled"].as_bool().unwrap_or(false)).collect();
                let named = |p: &&Value| (p["id"].as_str().unwrap_or_default().to_string(), p["manifest"]["name"].as_str().unwrap_or_default().to_string());
                self.pull_plugins = enabled
                    .iter()
                    .filter(|p| p["manifest"]["pages"].as_array().is_some_and(|pages| pages.iter().any(|page| page["id"] == NEW_PULL)))
                    .map(named)
                    .collect();
                self.open_plugins = enabled
                    .iter()
                    .filter(|p| p["manifest"]["contributes"].as_array().is_some_and(|c| c.iter().any(|c| c == "pullRequests")))
                    .map(named)
                    .collect();
                if self.open_plugin >= self.open_plugins.len() {
                    self.open_plugin = 0;
                }
            }
            Incoming::Choice(value) => {
                let choice = Choice::read(&value);
                if choice != self.choice {
                    self.choice = choice;
                    self.refresh();
                }
            }
            Incoming::Branches(projects, names) => self.branches = Some((projects, names)),
            Incoming::Search(item) => self.receive_search(item),
            Incoming::Note(text, variant) => {
                if !text.is_empty() {
                    self.note = Some((text, variant));
                }
            }
        }
    }

    /// Shows a file's diff in the review, or hides it when it's the one shown.
    fn show_diff(&mut self, path: &str, file: &str) {
        let Some(project) = self.review.as_mut().and_then(|r| r.iter_mut().find(|p| p.path == path)) else { return };
        if project.shown.as_ref().is_some_and(|(shown, _)| shown == file) {
            project.shown = None;
            return;
        }
        project.shown = Some((file.to_string(), None));
        let repo = project.details["repo"].clone();
        let (p, f, asked) = (path.to_string(), file.to_string(), self.review_asked);
        self.call("get_git_file_diff", json!({ "repo": repo, "file": file, "project": path }), move |r| Incoming::Diff(asked, p, f, r));
    }

    fn change_choice(&mut self, change: impl FnOnce(&mut Choice) -> Result<(), String>) -> bool {
        match change(&mut self.choice) {
            Ok(()) => {
                self.save_choice();
                self.refresh();
                true
            }
            Err(why) => {
                self.note = Some((why, "warning"));
                false
            }
        }
    }

    /// The screen, filling `ui`'s region.
    pub fn ui(&mut self, ui: &mut Ui) {
        let incoming = self.inbox.lock().map(|mut inbox| std::mem::take(&mut *inbox)).unwrap_or_default();
        for item in incoming {
            self.receive(item);
        }
        if let Some((what, command, mut args)) = self.confirm.ui(ui, "run this in each of them") {
            args["confirmed"] = json!(true);
            self.start(&what, &command, args);
        }
        if !self.choice_read {
            let saved = taskproxy::shell_view::app_value(&self.app, KEY);
            if !saved.is_null() || taskproxy::shell_view::app_data_loaded(&self.app) {
                self.choice_read = true;
                self.choice = Choice::read(&saved);
                self.loaded = false;
            }
        }
        if !self.loaded {
            self.loaded = true;
            self.refresh();
            self.call("plugin_list", json!({}), |r| Incoming::Plugins(r.unwrap_or(Value::Null)));
        }
        crate::layout::scroll_clear_of_help(ui, "repos", f32::INFINITY, |ui| {
            let idle = !self.going();
            let pressed = crate::layout::screen_header(
                ui,
                "Git Across Repos",
                Some("Pull, check out a branch, commit, push, open pull requests, run scripts, and search and replace in many projects at once, each in the repo its Git Controller has chosen. Four projects run at a time, and a failure in one stops none of the others."),
                &[crate::widgets::Action::icon("Fetch All", "download", "secondary").enabled(idle), crate::widgets::Action::icon("Refresh", "refresh", "success")],
            );
            if pressed[0].clicked() && idle {
                self.note = Some((String::from("Fetching every saved project's remotes..."), "info"));
                self.call("fetch_project_remotes", json!({}), |r| match r {
                    Ok(n) => Incoming::Note(format!("Fetched {} repos.", n.as_u64().unwrap_or(0)), "success"),
                    Err(err) => Incoming::Note(err, "danger"),
                });
            }
            if pressed[1].clicked() {
                self.refresh();
            }
            self.projects_ui(ui);
            self.group_form_ui(ui);
            ui.add_space(crate::layout::SECTION_GAP);
            if self.kept.tabs(ui, &self.app, &mut self.tab, TABS) && self.tab == 0 {
                self.refresh();
            }
            ui.add_space(crate::layout::ROW_GAP);
            match self.tab {
                0 => self.status_tab(ui),
                1 => self.sync_tab(ui),
                2 => self.branch_tab(ui),
                3 => self.commit_tab(ui),
                4 => self.pull_requests_tab(ui),
                5 => self.scripts_tab(ui),
                _ => self.search_tab(ui),
            }
            // (What an action said, by its buttons)
            if let Some((text, variant)) = self.note.clone()
                && crate::widgets::alert(ui, &text, variant, true)
            {
                self.note = None;
            }
            self.going_ui(ui);
            ui.add_space(crate::layout::SECTION_GAP);
            self.table_ui(ui);
            ui.add_space(16.0);
        });
        self.pulls_confirm_ui(ui);
    }

    /// Which projects: all, a group (chosen, edited and made in a dialog), or the ones picked; Choose Projects at the
    /// right shows them with checkboxes.
    fn projects_ui(&mut self, ui: &mut Ui) {
        let saved = self.saved();
        let chosen = self.chosen().len();
        let mut at = match self.choice.using {
            Using::All => 0,
            Using::Group => 1,
            Using::Picked => 2,
        };
        let names: Vec<String> = self.choice.groups.keys().cloned().collect();
        let mut actions = Vec::new();
        let grouped = self.choice.using == Using::Group;
        if grouped && !self.choice.group.is_empty() {
            actions.push(crate::widgets::Action::icon("Edit Group", "pencil", "secondary"));
        }
        if grouped {
            actions.push(crate::widgets::Action::icon("New Group", "plus", "secondary"));
        }
        let choosing = self.choice.using != Using::All && (self.choice.using == Using::Picked || !self.choice.group.is_empty());
        if choosing {
            actions.push(crate::widgets::Action::icon(if self.editing { "Done Choosing" } else { "Choose Projects" }, "list", if self.editing { "success" } else { "secondary" }));
        }
        let mut group_at = names.iter().position(|n| *n == self.choice.group).unwrap_or(0);
        let ((using_changed, group_changed), pressed) = crate::layout::toolbar(
            ui,
            |ui| {
                crate::widgets::row_label(ui, "Projects");
                let using = ui.segmented(&mut at, &["All projects", "A group", "Picked"]).changed();
                let mut group = false;
                if grouped && !names.is_empty() {
                    let labels: Vec<&str> = names.iter().map(String::as_str).collect();
                    group = crate::widgets::select(ui, "Group", &mut group_at, &labels).changed();
                }
                crate::widgets::row_label(ui, &format!("{chosen} of {} chosen", saved.len()));
                (using, group)
            },
            &actions,
        );
        if using_changed {
            let using = [Using::All, Using::Group, Using::Picked][at];
            self.change_choice(|c| {
                c.using = using;
                if using == Using::Group && c.group.is_empty() {
                    c.group = c.groups.keys().next().cloned().unwrap_or_default();
                }
                Ok(())
            });
            self.editing = using == Using::Picked && self.choice.picked.is_empty();
        }
        if group_changed && let Some(name) = names.get(group_at).cloned() {
            self.change_choice(|c| {
                c.group = name;
                Ok(())
            });
        }
        let mut next = 0;
        let mut take = |on: bool| {
            let clicked = on && pressed.get(next).is_some_and(|p| p.clicked());
            if on {
                next += 1;
            }
            clicked
        };
        if take(grouped && !self.choice.group.is_empty()) {
            self.group_form = Some((Some(self.choice.group.clone()), self.choice.group.clone()));
        }
        if take(grouped) {
            self.group_form = Some((None, String::new()));
        }
        if take(choosing) {
            self.editing = !self.editing;
        }
        if grouped && names.is_empty() {
            ui.weak("No groups yet: New Group makes one, with the projects it holds picked below.");
        }
        if choosing && self.editing {
            ui.horizontal_wrapped(|ui| {
                for (name, path) in &saved {
                    let mut on = self.choice.has(path);
                    let r = ui.checkbox(&mut on, name);
                    ui.tooltip(&r, path);
                    if r.changed() {
                        let p = path.clone();
                        self.change_choice(|c| {
                            c.toggle(&p);
                            Ok(())
                        });
                    }
                }
            });
        }
    }

    /// The group dialog: a new group named (made with the projects picked), or one renamed, Delete Group in it (asked
    /// first).
    fn group_form_ui(&mut self, ui: &mut Ui) {
        if let Some(name) = self.deleting.clone() {
            let mut open = true;
            if let Some(yes) = ui.confirm_dialog(&mut open, "Delete Group", &format!("Delete the group {name}? Its projects stay saved."), "Delete", "Cancel") {
                if yes {
                    self.change_choice(|c| {
                        c.delete_group(&name);
                        Ok(())
                    });
                }
                self.deleting = None;
            } else if !open {
                self.deleting = None;
            }
        }
        let Some((editing, mut name)) = self.group_form.take() else { return };
        let trimmed = name.trim().to_string();
        let taken = self.choice.groups.contains_key(&trimmed) && editing.as_deref() != Some(trimmed.as_str());
        let hint = if trimmed.is_empty() {
            Some("Give it a name to save it.")
        } else if taken {
            Some("A group has that name already.")
        } else {
            None
        };
        let title = if editing.is_some() { "Edit Group" } else { "New Group" };
        let save = crate::widgets::Action::icon(if editing.is_some() { "Save Group" } else { "Make Group" }, "check", "success").enabled(hint.is_none());
        let mut open = true;
        let answer = crate::layout::DialogForm::new(title, &[save])
            .width(480.0)
            .danger(editing.is_some().then(|| crate::widgets::Action::icon("Delete Group", "trash", "danger")))
            .hint(hint)
            .show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Group name", &mut name, "Websites", false);
                if editing.is_none() {
                    ui.small(if self.choice.using == Using::Picked { "Made with the projects picked now; Choose Projects changes them." } else { "Its projects are picked with Choose Projects once it's made." });
                }
            });
        if answer.danger {
            self.deleting = editing;
            return;
        }
        if answer.pressed == Some(0) {
            let done = match &editing {
                Some(from) => self.change_choice(|c| c.rename_group(from, &trimmed)),
                None => {
                    // (Made with the projects chosen now, so a group of the ones picked is one step)
                    let with: Vec<String> = match self.choice.using {
                        Using::Picked => self.choice.picked.clone(),
                        _ => Vec::new(),
                    };
                    let made = self.change_choice(|c| c.add_group(&trimmed, with));
                    if made {
                        self.editing = true;
                    }
                    made
                }
            };
            if done {
                return;
            }
        }
        if answer.stays_open() && open {
            self.group_form = Some((editing, name));
        }
    }

    fn going(&self) -> bool {
        self.batch.is_some()
    }

    fn status_tab(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Each project's branch, changes, and commits ahead of and behind its remote as last fetched, with its CI. Fetch All, at the top, fetches every saved project's remotes first.");
    }

    fn sync_tab(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Pull each project's branch from the branch it tracks, or push it to origin. Then open a pull request in each from the Pull Requests tab.");
        let idle = !self.going();
        let (_, rs) = crate::widgets::action_row(ui, |_| (), &[crate::widgets::Action::new("Push All", "secondary").enabled(idle), crate::widgets::Action::new("Pull All", "primary").enabled(idle)]);
        if rs[0].clicked() {
            self.start("Push", "repos_push", json!({}));
        }
        if rs[1].clicked() {
            self.start("Pull", "repos_pull", json!({}));
        }
    }

    fn branch_tab(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Check out the same branch in each project: its own branch when it has one, else origin's, else a new one made from the branch checked out. Uncommitted work is never overwritten.");
        let names = self.branch_names();
        let mut branch = std::mem::take(&mut self.branch);
        crate::pickers::choose(ui, "A branch the projects have", "Choose a branch", &names, &mut branch);
        crate::widgets::text_field(ui, "Branch", &mut branch, "Or a new one, such as feature/shared-change", false);
        self.branch = branch;
        let ready = !self.going() && !self.branch.trim().is_empty();
        let (_, rs) = crate::widgets::action_row(ui, |_| (), &[crate::widgets::Action::new("Check Out in Each", "primary").enabled(ready)]);
        if rs[0].clicked() {
            let branch = self.branch.trim().to_string();
            self.start("Check out", "repos_branch", json!({ "branch": branch }));
        }
    }

    fn commit_tab(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Commit the same message in each project with changes, after reviewing each one's. Each commit goes through the commit queue, running its project's Run Before Commit script first, in trusted projects only.");
        crate::widgets::message_field(ui, &mut self.message, None, "Commit message", 3, "");
        let idle = !self.going();
        let included = self.review.as_ref().map_or(0, |r| r.iter().filter(|p| ready(p)).count());
        let commit_label = match &self.review {
            Some(_) => format!("Commit in {included} {}", if included == 1 { "Project" } else { "Projects" }),
            None => String::from("Commit"),
        };
        let (_, rs) = crate::widgets::action_row(
            ui,
            |_| (),
            &[
                crate::widgets::Action::new(if self.review.is_some() { "Review Again" } else { "Review Changes" }, "secondary").enabled(idle && !self.reviewing),
                crate::widgets::Action::new(&commit_label, "primary").enabled(idle && included > 0 && !self.message.trim().is_empty()),
            ],
        );
        if rs[0].clicked() {
            self.review_changes();
        }
        if rs[1].clicked() {
            self.commit();
        }
        if self.reviewing {
            ui.weak("Reading each project's changes...");
        }
        self.review_ui(ui);
    }

    /// Each project's changes: included or not, each file included or left out, and a file's diff when clicked.
    fn review_ui(&mut self, ui: &mut Ui) {
        // (Taken while drawn, not copied each frame, and put back)
        let Some(review) = self.review.take() else { return };
        let mut diff_asked = None;
        let mut changed = Vec::new();
        for (at, project) in review.iter().enumerate() {
            let changes = match &project.changes {
                None => String::from("reading changes"),
                Some(Err(err)) => err.clone(),
                Some(Ok(c)) if c.is_empty() => String::from("no changes"),
                Some(Ok(c)) => format!("{} of {} files included", c.iter().filter(|c| c.include == Inclusion::Include).count(), c.len()),
            };
            let mut include = project.include;
            let title = format!("{} ({changes})", project.name);
            let can = project.changes.as_ref().is_some_and(|c| c.as_ref().is_ok_and(|c| !c.is_empty()));
            let r = ui.add_enabled(can, |ui| ui.checkbox(&mut include, &title));
            ui.tooltip(&r, &project.path);
            if r.changed() {
                changed.push((at, None, include));
            }
            if project.include
                && let Err(why) = &project.script
            {
                crate::widgets::alert(ui, why, "warning", false);
            }
            if !project.include {
                continue;
            }
            let Some(Ok(files)) = &project.changes else { continue };
            crate::widgets::inset(ui, 24.0, 0.0, |ui| {
                for (i, change) in files.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let mut on = change.include == Inclusion::Include;
                        let label = format!("{} {}", change.kind.label(), change.path);
                        let r = ui.add_enabled(change.include != Inclusion::Ignore, |ui| ui.checkbox(&mut on, &label));
                        if change.include == Inclusion::Ignore {
                            ui.tooltip(&r, "Always left out of commits, in its Git Controller's Ignore tab");
                        }
                        if r.changed() {
                            changed.push((at, Some(i), on));
                        }
                        let shown = project.shown.as_ref().is_some_and(|(f, _)| *f == change.path);
                        if crate::widgets::link(ui, if shown { "Hide diff" } else { "Diff" }).clicked() {
                            diff_asked = Some((project.path.clone(), change.path.clone()));
                        }
                    });
                    if let Some((file, diff)) = &project.shown
                        && *file == change.path
                    {
                        diff_lines_ui(ui, diff.as_ref());
                    }
                }
            });
        }
        self.review = Some(review);
        if let Some(review) = self.review.as_mut() {
            for (at, file, on) in changed {
                let Some(project) = review.get_mut(at) else { continue };
                match file {
                    None => project.include = on,
                    Some(i) => {
                        if let Some(Ok(files)) = project.changes.as_mut()
                            && let Some(change) = files.get_mut(i)
                        {
                            change.include = if on { Inclusion::Include } else { Inclusion::Exclude };
                        }
                    }
                }
            }
        }
        if let Some((path, file)) = diff_asked {
            self.show_diff(&path, &file);
        }
    }

    /// Opens a pull request from each project's checked-out branch through the plugin chosen, after asking.
    fn pull_requests_tab(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Open a pull request from each project's checked-out branch, pushed first, each with its project's own sign-in. A branch that already has one open is named in its row, not opened again.");
        if self.open_plugins.is_empty() {
            crate::widgets::alert(ui, "No git hosting plugin that opens pull requests is installed. Install GitHub from Tools > Plugins, then set it up in each project.", "info", false);
            return;
        }
        if self.open_plugins.len() > 1 {
            let names: Vec<&str> = self.open_plugins.iter().map(|(_, name)| name.as_str()).collect();
            crate::widgets::select(ui, "Open them with", &mut self.open_plugin, &names);
        }
        let mut title = std::mem::take(&mut self.pr_title);
        crate::widgets::text_field(ui, "Title", &mut title, "Blank: each one's own, from its commit or branch", false);
        self.pr_title = title;
        ui.label("Description");
        crate::layout::markdown_editor(ui, &self.app, "pr-body", &mut self.pr_body, crate::layout::MarkdownEditor::new("What changed and why, the same in each", 4));
        let names = self.branch_names();
        let mut base = std::mem::take(&mut self.pr_base);
        crate::pickers::choose(ui, "Merge into", "Each one's default branch", &names, &mut base);
        self.pr_base = base;
        crate::widgets::row_checkbox(ui, &mut self.pr_draft, "Open as drafts");
        let count = self.chosen().len();
        let label = format!("Open {count} Pull {}", if count == 1 { "Request" } else { "Requests" });
        let (_, rs) = crate::widgets::action_row(ui, |_| (), &[crate::widgets::Action::icon(&label, "code-pull-request", "success").enabled(!self.going() && count > 0)]);
        if rs[0].clicked() {
            self.confirming_pulls = true;
        }
    }

    /// Asks before opening the pull requests: how many, on what; Open Them sends them.
    fn pulls_confirm_ui(&mut self, ui: &mut Ui) {
        if !self.confirming_pulls || self.going() {
            return;
        }
        let projects: Vec<String> = self.chosen().into_iter().map(|(name, _)| name).collect();
        let (plugin, name) = self.open_plugins.get(self.open_plugin).cloned().unwrap_or_default();
        let mut open = true;
        let answer = crate::layout::DialogForm::new("Open Pull Requests", &[crate::widgets::Action::icon("Open Them", "code-pull-request", "success")]).width(480.0).show(ui, &mut open, |ui| {
            let (count, title) = (projects.len(), self.pr_title.trim());
            let titled = if title.is_empty() { String::new() } else { format!(" titled \"{title}\"") };
            ui.wrapped_label(&format!("Open a pull request{titled} on {name} in {}? Each project's branch is pushed first.", if count == 1 { projects[0].clone() } else { format!("each of {count} projects: {}", projects.join(", ")) }));
        });
        if answer.pressed == Some(0) {
            self.confirming_pulls = false;
            let ask = json!({ "plugin": plugin, "title": self.pr_title.trim(), "body": self.pr_body, "base": self.pr_base.trim(), "draft": self.pr_draft });
            self.start("Pull requests", "repos_pull_requests", json!({ "ask": ask }));
        } else if !answer.stays_open() || !open {
            self.confirming_pulls = false;
        }
    }

    fn scripts_tab(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Run a script in each project, in a terminal of its own there, so each one's output is kept apart in Terminals. Projects run their scripts only once trusted.");
        ui.segmented(&mut self.script_mode, &["Project script", "Command"]);
        if self.script_mode == 0 {
            let mut script = std::mem::take(&mut self.script);
            // The open project's scripts offered (the same path runs in each), another typed
            let picker = self.script_picker.get_or_insert_with(|| crate::pickers::PathPicker::new(self.app.clone(), self.wake.clone()).files_with(&[".ps1"]));
            crate::pickers::script_ui(ui, picker, "Choose One of This Project's Scripts", &mut script);
            crate::widgets::text_field(ui, "Script in each project", &mut script, "PowerShell/Build.ps1", false);
            self.script = script;
        } else {
            let mut command = std::mem::take(&mut self.command);
            crate::widgets::text_field(ui, "Command", &mut command, "dotnet build", false);
            self.command = command;
        }
        let typed = if self.script_mode == 0 { self.script.trim() } else { self.command.trim() };
        let ready = !self.going() && !typed.is_empty();
        let (_, rs) = crate::widgets::action_row(ui, |_| (), &[crate::widgets::Action::new("Run in Each", "primary").enabled(ready)]);
        if rs[0].clicked() {
            let script = if self.script_mode == 0 { json!({ "file": self.script.trim() }) } else { json!({ "command": self.command.trim() }) };
            self.start("Run", "repos_script", json!({ "script": script }));
            self.started = self.batch.is_some();
        }
    }

    /// While an action goes: how far it is, and Cancel.
    fn going_ui(&mut self, ui: &mut Ui) {
        let Some((_, what)) = self.batch.clone() else { return };
        let done = self.rows.values().filter(|o| **o != Outcome::Waiting).count();
        let total = self.rows.len().max(1);
        let (cancel, _) = crate::widgets::action_row(
            ui,
            |ui| {
                let cancel = crate::widgets::button(ui, "Cancel", "secondary").clicked();
                crate::widgets::row_label(ui, &format!("{what}: {done} of {total} done"));
                cancel
            },
            &[],
        );
        crate::widgets::progress_bar(ui, done as f32 / total as f32, &format!("{what} across projects"), "info");
        if cancel {
            self.cancel();
        }
    }

    /// Each chosen project's row: its repo, branch, changes, ahead, behind, CI, and the last action's result; the
    /// row chosen opens under it with the whole result and what can be done there.
    fn table_ui(&mut self, ui: &mut Ui) {
        let chosen = self.chosen();
        if chosen.is_empty() {
            let (title, what, action) = match self.choice.using {
                Using::All => ("No projects yet", "Git Across Repos works in the projects saved in Settings' Projects tab. Add them there to pull, commit and push in each at once.", None),
                Using::Group if self.choice.group.is_empty() => ("No groups yet", "A group is projects worked on together, such as a team's websites, chosen here in one click.", Some(crate::widgets::Action::icon("New Group", "plus", "success"))),
                _ => ("No projects chosen", "Pick the projects to work in from those saved.", Some(crate::widgets::Action::icon("Choose Projects", "list", "success"))),
            };
            if crate::layout::empty_state(ui, title, what, action) {
                if self.choice.using == Using::Group && self.choice.group.is_empty() {
                    self.group_form = Some((None, String::new()));
                } else {
                    self.editing = true;
                }
            }
            return;
        }
        let mut rows: Vec<(String, String, [String; 8])> = chosen
            .iter()
            .map(|(name, path)| {
                let status = &self.status[path.as_str()];
                let num = |key: &str| status[key].as_u64().map(|n| n.to_string()).unwrap_or_default();
                let ci = match self.ci[path.as_str()]["state"].as_str() {
                    Some("running") => "Running",
                    Some("success") => "Passed",
                    Some("failure") => "Failed",
                    _ => "",
                };
                let result = match self.rows.get(path) {
                    Some(Outcome::Waiting) => String::from("Waiting..."),
                    Some(Outcome::Done { ok, text, .. }) => format!("{} {}", if *ok { "Done:" } else { "Failed:" }, text.lines().next().unwrap_or_default()),
                    None => String::new(),
                };
                let repo = status["repo"].as_str().map(crate::git::repo_name).unwrap_or_default();
                (name.clone(), path.clone(), [name.clone(), repo, status["branch"].as_str().unwrap_or_default().to_string(), num("changes"), num("ahead"), num("behind"), ci.to_string(), result])
            })
            .collect();
        const COLUMNS: [(&str, &str, f32); 8] = [("project", "Project", 180.0), ("repo", "Repo", 90.0), ("branch", "Branch", 140.0), ("changes", "Changes", 80.0), ("ahead", "Ahead", 70.0), ("behind", "Behind", 70.0), ("ci", "CI", 80.0), ("result", "Result", 320.0)];
        if let Some(sort) = &self.sort
            && let Some(col) = COLUMNS.iter().position(|c| c.0 == sort.column)
        {
            let numeric = (3..=5).contains(&col);
            rows.sort_by(|a, b| {
                let order = if numeric {
                    a.2[col].parse::<u64>().unwrap_or(0).cmp(&b.2[col].parse::<u64>().unwrap_or(0))
                } else {
                    a.2[col].to_lowercase().cmp(&b.2[col].to_lowercase())
                };
                if sort.direction == fabric_ui::SortDirection::Descending { order.reverse() } else { order }
            });
        }
        let columns: Vec<Column> = COLUMNS.iter().map(|(id, title, w)| Column::new(id, title, *w)).collect();
        let chosen_row = self.selection.first().filter(|at| *at < rows.len());
        let picked = chosen_row.map(|at| (rows[at].0.clone(), rows[at].1.clone()));
        let (full, link) = picked
            .as_ref()
            .and_then(|(_, path)| match self.rows.get(path) {
                Some(Outcome::Done { text, url, .. }) => Some((Some(text.clone()), url.clone())),
                _ => None,
            })
            .unwrap_or_default();
        let mut follow = false;
        let plugins = self.pull_plugins.clone();
        let mut asked: Option<(String, String, String)> = None;
        let mut details = |ui: &mut Ui| {
            let Some((name, path)) = &picked else { return };
            ui.add_space(4.0);
            if let Some(text) = &full {
                ui.wrapped_label(text);
            }
            ui.horizontal_wrapped(|ui| {
                if link.is_some() && crate::widgets::icon_button(ui, "code-pull-request", "Open Pull Request", "info").clicked() {
                    follow = true;
                }
                if crate::widgets::button(ui, "Open in Git Controller", "secondary").clicked() {
                    asked = Some((name.clone(), path.clone(), String::from("/git-controller")));
                }
                for (id, plugin) in &plugins {
                    if crate::widgets::icon_button(ui, "code-pull-request", &format!("New Pull Request ({plugin})"), "primary").clicked() {
                        asked = Some((name.clone(), path.clone(), format!("/plugin/{id}/{NEW_PULL}")));
                    }
                }
            });
            if plugins.is_empty() {
                ui.weak("No git hosting plugin with pull requests is installed. Install GitHub from Tools > Plugins to open them from here.");
            }
            ui.add_space(4.0);
        };
        let height = (rows.len() as f32 + 1.0) * (ui.theme().row_height + 4.0) + if picked.is_some() { 140.0 } else { 0.0 };
        let (mut sort, mut selection) = (self.sort.take(), std::mem::take(&mut self.selection));
        ui.table_with_detail(
            "repos-table",
            ListOptions::new("Projects", rows.len()).height(height.min(640.0)),
            &columns,
            &mut sort,
            &mut selection,
            |ui, cell| {
                if let Some(row) = rows.get(cell.row) {
                    ui.label(&row.2[cell.column]);
                }
            },
            chosen_row.map(|at| (at, &mut details as &mut dyn FnMut(&mut Ui))),
        );
        (self.sort, self.selection) = (sort, selection);
        if let Some(open) = asked {
            self.open = Some(open);
        }
        if let (true, Some(url)) = (follow, link) {
            self.call("open_url", json!({ "url": url }), |r| match r {
                Ok(_) => Incoming::Note(String::new(), ""),
                Err(err) => Incoming::Note(err, "danger"),
            });
        }
    }
}

/// A diff being read, that couldn't be, or its lines.
fn diff_lines_ui(ui: &mut Ui, diff: Option<&Result<DiffText, String>>) {
    match diff {
        None => {
            ui.weak("Reading the diff...");
        }
        Some(Err(err)) => {
            crate::widgets::alert(ui, err, "danger", false);
        }
        Some(Ok(text)) => diff_text_ui(ui, text),
    }
}

/// A diff's lines, added in green and removed in red, as far as `MOST_DIFF_LINES`.
fn diff_text_ui(ui: &mut Ui, diff: &DiffText) {
    if diff.lines.is_empty() {
        ui.weak("No lines to show: a binary file, or a folder.");
        return;
    }
    let added = crate::widgets::color(ui, "success").unwrap_or(ui.theme().text);
    let removed = crate::widgets::color(ui, "danger").unwrap_or(ui.theme().text);
    crate::widgets::inset(ui, 12.0, 0.0, |ui| {
        for line in &diff.lines {
            match line.chars().next() {
                Some('+') => ui.colored_label(added, line),
                Some('-') => ui.colored_label(removed, line),
                _ => ui.label(line),
            };
        }
        if diff.more > 0 {
            ui.weak(&format!("{} more lines, in the project's Git Controller.", diff.more));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    fn saved() -> Vec<(String, String)> {
        ["a", "b", "c"].iter().map(|n| (n.to_uppercase(), format!("/p/{n}"))).collect()
    }

    #[test]
    fn projects_are_chosen_all_by_group_or_picked_and_groups_are_kept() {
        let mut choice = Choice::default();
        assert_eq!(choice.chosen(&saved()).len(), 3, "every project");
        choice.using = Using::Picked;
        assert!(choice.chosen(&saved()).is_empty());
        choice.toggle("/p/c");
        choice.toggle("\\p\\a");
        assert_eq!(choice.chosen(&saved()).iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["A", "C"], "in the order saved");
        choice.toggle("/p/a");
        assert!(!choice.has("/p/a") && choice.has("/p/c"));
        // A group made from the ones picked, renamed and deleted
        assert!(choice.add_group(" ", Vec::new()).is_err());
        choice.add_group(" Websites ", choice.picked.clone()).unwrap();
        assert_eq!((choice.using, choice.group.as_str()), (Using::Group, "Websites"));
        assert!(choice.add_group("Websites", Vec::new()).is_err(), "a name taken");
        choice.toggle("/p/b");
        assert_eq!(choice.chosen(&saved()).len(), 2);
        choice.add_group("Services", Vec::new()).unwrap();
        assert!(choice.rename_group("Services", "Websites").is_err());
        choice.rename_group("Services", "Apis").unwrap();
        assert_eq!(choice.group, "Apis");
        choice.delete_group("Apis");
        assert_eq!((choice.using, choice.group.as_str()), (Using::Group, "Websites"));
        // Kept in the app's data and read back the same
        assert_eq!(Choice::read(&choice.value()), choice);
        choice.delete_group("Websites");
        assert_eq!(choice.using, Using::All);
        assert_eq!(Choice::read(&Value::Null), Choice::default());
    }

    #[test]
    fn a_commit_runs_each_projects_script_with_its_values_or_says_what_is_missing() {
        let script = "param([Parameter(Mandatory)][string]$Version, [switch]$Fast)\n";
        let details = json!({ "path": "/p/a", "repo": "", "ignored": [], "script": "build.ps1", "scriptText": script, "values": {} });
        assert!(commit_script(&details).unwrap_err().contains("Fill in Version"));
        let mut filled = details.clone();
        filled["values"] = json!({ "Version": "2.3.0", "Fast": true });
        let job = commit_script(&filled).unwrap();
        assert_eq!(job["path"], "build.ps1");
        assert!(job["content"].as_str().unwrap().contains("& './build.ps1' -Version '2.3.0' -Fast"), "{job}");
        assert_eq!(commit_script(&json!({ "script": null })).unwrap(), Value::Null);
        let mut unread = details;
        unread["scriptText"] = Value::Null;
        assert!(commit_script(&unread).is_err());
        // Each project included with a file included commits, its others left out; the rest say why
        let change = |path: &str, include| Change { include, ..git_model::parse_change(&format!(" M {path}")).unwrap() };
        let project = |path: &str, include, changes: Vec<Change>, details: Value| Reviewed { path: path.into(), name: path.into(), script: commit_script(&details), details, include, changes: Some(Ok(changes)), shown: None };
        let plain = json!({ "repo": "lib", "ignored": ["lib/local.env"], "script": null });
        let review = vec![
            project("/p/a", true, vec![change("a.txt", Inclusion::Include), change("b.txt", Inclusion::Exclude), change("local.env", Inclusion::Ignore)], plain.clone()),
            project("/p/b", true, vec![change("b.txt", Inclusion::Exclude)], plain.clone()),
            project("/p/c", false, vec![change("c.txt", Inclusion::Include)], plain.clone()),
            project("/p/d", true, vec![change("d.txt", Inclusion::Include)], filled_missing()),
        ];
        let (items, skipped) = commit_items(&review);
        assert_eq!(review.iter().filter(|p| ready(p)).count(), items.len());
        assert_eq!(items, vec![json!({ "project": "/p/a", "repo": "lib", "files": ["a.txt"], "excluded": ["b.txt"], "ignored": ["lib/local.env"], "script": null })]);
        assert_eq!(skipped.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["/p/b", "/p/d"]);
    }

    /// An older review's answers, coming after a newer review was asked, are left out: they never replace the newer
    /// review or fill in its changes.
    #[test]
    fn an_older_reviews_answers_never_land_in_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut repos = Repos::new(app, Arc::new(|| {}));
        // Review 2 is the one asked for now
        repos.review_asked = 2;
        repos.reviewing = true;
        repos.receive(Incoming::Details(1, Ok(json!([{ "path": "/p/old", "name": "old", "script": null }]))));
        assert!(repos.review.is_none() && repos.reviewing, "review 1's answer left out");
        repos.receive(Incoming::Details(2, Ok(json!([{ "path": "/p/a", "name": "a", "script": null }]))));
        assert_eq!(repos.review.as_ref().map(|r| r[0].path.as_str()), Some("/p/a"));
        assert!(!repos.reviewing);
        let review = repos.review.as_mut().unwrap();
        review[0].changes = None;
        review[0].shown = Some((String::from("a.txt"), None));
        repos.receive(Incoming::Changes(1, String::from("/p/a"), Ok(json!([" M old.txt"]))));
        repos.receive(Incoming::Diff(1, String::from("/p/a"), String::from("a.txt"), Ok(json!("old diff"))));
        let project = &repos.review.as_ref().unwrap()[0];
        assert!(project.changes.is_none() && project.shown == Some((String::from("a.txt"), None)), "review 1's changes and diff left out");
        repos.receive(Incoming::Changes(2, String::from("/p/a"), Ok(json!([" M a.txt"]))));
        repos.receive(Incoming::Diff(2, String::from("/p/a"), String::from("a.txt"), Ok(json!("diff"))));
        let project = &repos.review.as_ref().unwrap()[0];
        assert_eq!(project.changes.as_ref().map(|c| c.as_ref().map(Vec::len)), Some(Ok(1)));
        assert_eq!(project.shown, Some((String::from("a.txt"), Some(Ok(DiffText::of("diff"))))));
    }

    /// A diff in the review is split into its lines once, when it's read, not each frame it shows; the first
    /// `MOST_DIFF_LINES` show, and how many more there are.
    #[test]
    fn a_reviews_diff_is_split_once_not_every_frame() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut repos = Repos::new(app, Arc::new(|| {}));
        repos.review_asked = 1;
        repos.receive(Incoming::Details(1, Ok(json!([{ "path": "/p/a", "name": "a", "script": null }]))));
        repos.review.as_mut().unwrap()[0].shown = Some((String::from("a.txt"), None));
        let diff: String = (0..MOST_DIFF_LINES + 25).map(|n| format!("+line {n}\n")).collect();
        repos.receive(Incoming::Diff(1, String::from("/p/a"), String::from("a.txt"), Ok(json!(diff))));
        let shown = repos.review.as_ref().unwrap()[0].shown.clone().and_then(|(_, d)| d).unwrap().unwrap();
        assert_eq!((shown.lines.len(), shown.more), (MOST_DIFF_LINES, 25));
        let before = SPLIT.with(|n| n.get());
        let mut harness = Harness::new(move |ui| diff_lines_ui(ui, Some(&Ok(shown.clone()))));
        harness.set_size(vec2(800.0, 600.0));
        harness.steps(5);
        assert_eq!(SPLIT.with(|n| n.get()), before, "not split again as it's drawn");
        harness.get_label("25 more lines, in the project's Git Controller.");
    }

    fn filled_missing() -> Value {
        json!({ "repo": "", "ignored": [], "script": "build.ps1", "scriptText": "param([Parameter(Mandatory)][string]$Version)\n", "values": {} })
    }

    use crate::repo_setup::TEST;

    /// The branch checked out in `path`, and its last commit's subject.
    fn head(path: &std::path::Path) -> (String, String) {
        (crate::repo_setup::current_branch(path).unwrap(), crate::repo_setup::subjects(path).remove(0))
    }

    async fn until(repos: &Rc<RefCell<Repos>>, harness: &mut Harness<'_>, done: impl Fn(&Repos) -> bool) {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                harness.step();
                if done(&repos.borrow()) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the services answered");
        // (Everything else asked for has landed too, so nothing moves between a widget found and its click)
        crate::ui::settled(harness).await;
    }

    /// Two projects cloned from one bare remote: the same branch checked out in each, then a change in each reviewed
    /// and committed with one message, a file left out of one, and the results in each row.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_branch_and_a_commit_are_made_in_each_project_after_a_review() {
        let dir = tempfile::tempdir().unwrap();
        let remote = dir.path().join("remote.git");
        TEST.init_bare(&remote).unwrap();
        let seed = dir.path().join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        TEST.init(&seed).unwrap();
        std::fs::write(seed.join("a.txt"), "one\n").unwrap();
        TEST.commit_all(&seed, "start").unwrap();
        TEST.add_remote(&seed, "origin", &remote.to_string_lossy()).unwrap();
        TEST.push(&seed, &["main"], true).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut paths = Vec::new();
        for name in ["lib", "app"] {
            let path = dir.path().join(name);
            TEST.clone(&remote.to_string_lossy(), &path, None).unwrap();
            taskproxy::shell_view::testing::remember_project(&app, name, &path.to_string_lossy().replace('\\', "/"));
            paths.push(path);
        }
        let repos = Rc::new(RefCell::new(Repos::new(app.clone(), Arc::new(|| {}))));
        let drawn = repos.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 900.0));
        until(&repos, &mut harness, |r| r.status.as_object().is_some_and(|s| s.len() == 2)).await;
        // The same branch in each
        harness.click(Role::Tab, "Branch").step();
        // The branches the projects have are offered
        until(&repos, &mut harness, |r| r.branches.as_ref().is_some_and(|(_, names)| names.iter().any(|n| n == "main"))).await;
        harness.click(Role::ComboBox, "A branch the projects have").steps(2);
        harness.click(Role::ListBoxOption, "main").steps(2);
        assert_eq!(repos.borrow().branch, "main");
        repos.borrow_mut().branch = String::from("shared-change");
        harness.step();
        harness.click(Role::Button, "Check Out in Each").step();
        until(&repos, &mut harness, |r| r.batch.is_none() && r.rows.len() == 2).await;
        assert!(repos.borrow().rows.values().all(|o| matches!(o, Outcome::Done { ok: true, .. })), "{:?}", repos.borrow().rows);
        for path in &paths {
            assert_eq!(head(path).0, "shared-change");
        }
        // A change in each, one with a file to leave out
        for path in &paths {
            std::fs::write(path.join("a.txt"), "two\n").unwrap();
        }
        std::fs::write(paths[1].join("scratch.txt"), "not this\n").unwrap();
        harness.click(Role::Tab, "Commit").step();
        repos.borrow_mut().message = String::from("Share the change");
        harness.click(Role::Button, "Review Changes").step();
        until(&repos, &mut harness, |r| r.review.as_ref().is_some_and(|v| v.len() == 2 && v.iter().all(|p| p.changes.is_some())))
            .await;
        harness.click(Role::CheckBox, "Add scratch.txt").step();
        harness.click(Role::Button, "Commit in 2 Projects").step();
        until(&repos, &mut harness, |r| r.batch.is_none() && r.done_what == "Commit").await;
        assert!(repos.borrow().rows.values().all(|o| matches!(o, Outcome::Done { ok: true, .. })), "{:?}", repos.borrow().rows);
        for path in &paths {
            assert_eq!(head(path), (String::from("shared-change"), String::from("Share the change")));
        }
        assert!(paths[1].join("scratch.txt").exists());
        assert_eq!(crate::repo_setup::changes(&paths[1]), ["?? scratch.txt"], "the file left out stays uncommitted");
    }

    /// Two projects cloned from one bare remote, each using an old address: the Search & Replace tab finds it in
    /// each, grouped by project and file, a line clicked asking to open it in that project's Files; a replacement
    /// previewed, applied to one project only, then committed and pushed there with one message.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_search_across_projects_replaces_in_the_ones_chosen_then_commits_and_pushes() {
        let dir = tempfile::tempdir().unwrap();
        let remote = dir.path().join("remote.git");
        TEST.init_bare(&remote).unwrap();
        let seed = dir.path().join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        TEST.init(&seed).unwrap();
        std::fs::write(seed.join("config.txt"), "api: old.example.com\nname: shared\n").unwrap();
        TEST.commit_all(&seed, "start").unwrap();
        TEST.add_remote(&seed, "origin", &remote.to_string_lossy()).unwrap();
        TEST.push(&seed, &["main"], true).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut paths = Vec::new();
        for name in ["lib", "app"] {
            let path = dir.path().join(name);
            TEST.clone(&remote.to_string_lossy(), &path, None).unwrap();
            taskproxy::shell_view::testing::remember_project(&app, name, &path.to_string_lossy().replace('\\', "/"));
            paths.push(path);
        }
        let repos = Rc::new(RefCell::new(Repos::new(app.clone(), Arc::new(|| {}))));
        let drawn = repos.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 1400.0));
        until(&repos, &mut harness, |r| r.status.as_object().is_some_and(|s| s.len() == 2)).await;
        harness.click(Role::Tab, "Search & Replace").step();
        repos.borrow_mut().search.text = String::from("old.example.com");
        harness.step();
        harness.click(Role::Button, "Search").step();
        until(&repos, &mut harness, |r| matches!(&r.search.found, Some(Ok(found)) if found.len() == 2)).await;
        harness.step();
        harness.get(Role::Label, "2 matches in 2 files in 2 of 2 projects");
        harness.get(Role::Label, "lib (1)");
        harness.get(Role::Label, "app (1)");
        // A line clicked: open it in that project's Files
        let line = harness.all(Role::ToggleButton).into_iter().find(|n| n.label == "1  api: old.example.com").expect("a result line");
        harness.click(Role::ToggleButton, &line.label).step();
        let open = repos.borrow_mut().open_found.take();
        let (name, path, go) = open.expect("asked to open the result");
        assert_eq!((name.as_str(), path.as_str()), ("lib", paths[0].to_string_lossy().replace('\\', "/").as_str()));
        assert!(matches!(go, crate::search::Go::File { ref path, line: 0, ch: 5, .. } if path == "config.txt"), "{go:?}");
        // Replace, previewed, in lib only
        repos.borrow_mut().search.with = String::from("new.example.com");
        harness.step();
        harness.click(Role::Button, "Preview Replace").step();
        until(&repos, &mut harness, |r| matches!(&r.search.preview, Some(Ok(p)) if p.len() == 2)).await;
        harness.step();
        harness.click(Role::CheckBox, "app (1 in 1 file)").step();
        harness.click(Role::Link, "Changes").step();
        harness.get(Role::Label, "+api: new.example.com");
        harness.click(Role::Button, "Replace in 1 File").step();
        until(&repos, &mut harness, |r| r.batch.is_none() && r.done_what == "Replace").await;
        assert!(matches!(repos.borrow().rows.get(&paths[0].to_string_lossy().replace('\\', "/")), Some(Outcome::Done { ok: true, .. })), "{:?}", repos.borrow().rows);
        assert_eq!(std::fs::read_to_string(paths[0].join("config.txt")).unwrap(), "api: new.example.com\nname: shared\n");
        assert_eq!(std::fs::read_to_string(paths[1].join("config.txt")).unwrap(), "api: old.example.com\nname: shared\n", "left out");
        // Committed and pushed with one message
        repos.borrow_mut().search.message = String::from("Use the new address");
        harness.step();
        harness.click(Role::Button, "Commit and Push").step();
        until(&repos, &mut harness, |r| r.batch.is_none() && r.done_what == "Commit and push").await;
        assert!(repos.borrow().rows.values().all(|o| matches!(o, Outcome::Done { ok: true, .. })), "{:?}", repos.borrow().rows);
        assert_eq!(head(&paths[0]), (String::from("main"), String::from("Use the new address")));
        assert_eq!(crate::repo_setup::subjects(&remote).remove(0), "Use the new address", "pushed");
        assert_eq!(head(&paths[1]).1, "start", "nothing committed where nothing was replaced");
        assert!(repos.borrow().search.replaced.is_empty(), "nothing left to commit");
    }

    /// A command that deletes data, run across repos where a project's environment is protected, waits for the
    /// environment's name typed; then it's sent confirmed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_deleting_command_in_a_protected_environment_waits_for_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = dir.path().join("shop");
        TEST.init(&path).unwrap();
        let path = path.to_string_lossy().replace('\\', "/");
        taskproxy::shell_view::testing::remember_project(&app, "shop", &path);
        let call = |name: &'static str, args: Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, "taskproxy", name, taskproxy::commands::Args::new(args).unwrap()).await.unwrap() }
        };
        call("get_project_data", json!({ "project": { "name": "shop", "path": path } })).await;
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        call("patch_project_data", json!({ "id": id, "patch": { "set": { "_environments": [{ "name": "live", "protected": true }] } }, "screen": "test" })).await;
        let repos = Rc::new(RefCell::new(Repos::new(app.clone(), Arc::new(|| {}))));
        let drawn = repos.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 900.0));
        until(&repos, &mut harness, |r| r.status.as_object().is_some_and(|s| s.len() == 1)).await;
        repos.borrow_mut().start("Run", "repos_script", json!({ "script": { "command": "Remove-Item ./cache -Recurse" } }));
        until(&repos, &mut harness, |r| r.confirm.pending.is_some()).await;
        assert!(repos.borrow().confirm.deletes && repos.borrow().batch.is_none());
        harness.steps(2);
        harness.focus(Role::TextInput, "Environment name");
        harness.type_text("live");
        harness.step();
        harness.click(Role::Button, "Yes, in live").step();
        until(&repos, &mut harness, |r| r.batch.is_none() && r.rows.len() == 1).await;
        // (Sent confirmed: on to the next check, as this project isn't trusted)
        let row = format!("{:?}", repos.borrow().rows);
        assert!(!row.contains("Protected environment") && row.contains("ok: false"), "{row}");
    }

    /// Pull requests open in each chosen project through the plugin that contributes `pullRequests`, only once asked
    /// and confirmed, with the title typed, and each row links to the one opened.
    #[tokio::test(flavor = "multi_thread")]
    async fn pull_requests_open_in_each_project_after_asking() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        for name in ["lib", "app"] {
            let path = dir.path().join(name);
            std::fs::create_dir_all(&path).unwrap();
            TEST.init_on(&path, "feature").unwrap();
            taskproxy::shell_view::testing::remember_project(&app, name, &path.to_string_lossy().replace('\\', "/"));
        }
        let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
        let heard = asked.clone();
        let manifest = json!({ "id": "hosting", "name": "Hosting", "version": "2.3.0", "apiVersion": 1, "description": "", "category": "source-control", "icon": "github", "permissions": {}, "pages": [], "contributes": ["pullRequests"] });
        taskproxy::shell_view::testing::show_plugins(
            &app,
            vec![manifest],
            |_, _, _| Value::Null,
            move |_, request| {
                heard.lock().unwrap().push(request.clone());
                let n = if request["project"].as_str().unwrap_or_default().ends_with("/lib") { "4" } else { "9" };
                json!({ "number": n, "title": request["openPull"]["title"], "url": format!("https://example.com/pull/{n}") })
            },
            |_| Vec::new(),
            json!([]),
        )
        .unwrap();
        let repos = Rc::new(RefCell::new(Repos::new(app.clone(), Arc::new(|| {}))));
        let drawn = repos.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 900.0));
        until(&repos, &mut harness, |r| !r.open_plugins.is_empty()).await;
        harness.click(Role::Tab, "Pull Requests").step();
        repos.borrow_mut().pr_title = String::from("Share the change");
        harness.step();
        // Asked first in a dialog, and Cancel sends nothing
        harness.click(Role::Button, "Open 2 Pull Requests").step();
        harness.pass_time(1.0).steps(2);
        let asks = |order: &str| harness.query(Role::Label, &format!("Open a pull request titled \"Share the change\" on Hosting in each of 2 projects: {order}? Each project's branch is pushed first.")).is_some();
        assert!(asks("app, lib") || asks("lib, app"), "{}", harness.tree().dump());
        harness.click(Role::Button, "Cancel").step();
        assert!(!repos.borrow().confirming_pulls && repos.borrow().batch.is_none());
        harness.click(Role::Button, "Open 2 Pull Requests").step();
        harness.pass_time(1.0).steps(2);
        harness.click(Role::Button, "Open Them").step();
        until(&repos, &mut harness, |r| r.batch.is_none() && r.done_what == "Pull requests").await;
        let sent = asked.lock().unwrap().clone();
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert!(sent.iter().all(|r| r["openPull"]["branch"] == "feature" && r["openPull"]["title"] == "Share the change" && r["openPull"]["base"].is_null()), "{sent:?}");
        let rows = repos.borrow().rows.clone();
        let urls: Vec<Option<String>> = rows.values().map(|o| match o {
            Outcome::Done { ok: true, url, .. } => url.clone(),
            _ => None,
        }).collect();
        assert_eq!(urls, vec![Some(String::from("https://example.com/pull/9")), Some(String::from("https://example.com/pull/4"))], "{rows:?}");
        assert!(matches!(rows.values().next(), Some(Outcome::Done { text, .. }) if text == "Opened #9: Share the change"));
    }

    /// A group is made in a dialog with the projects picked, renamed in its Edit dialog, and deleted from there only
    /// once asked; the header's Refresh reads each project again.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_group_is_made_renamed_and_deleted_in_its_dialog() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        for name in ["lib", "app"] {
            let path = dir.path().join(name);
            TEST.init(&path).unwrap();
            taskproxy::shell_view::testing::remember_project(&app, name, &path.to_string_lossy().replace('\\', "/"));
        }
        let repos = Rc::new(RefCell::new(Repos::new(app.clone(), Arc::new(|| {}))));
        let drawn = repos.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 900.0));
        until(&repos, &mut harness, |r| r.status.as_object().is_some_and(|s| s.len() == 2)).await;
        harness.get(Role::Heading, "Git Across Repos");
        harness.get(Role::Button, "Refresh");
        // A group, made from none yet
        harness.click(Role::RadioButton, "A group").step();
        harness.step();
        harness.get_label("No groups yet");
        harness.click(Role::Button, "New Group").step();
        harness.pass_time(1.0).steps(2);
        assert!(harness.get(Role::Button, "Make Group").disabled, "not without a name");
        harness.focus(Role::TextInput, "Group name");
        harness.type_text("Websites");
        harness.step();
        harness.click(Role::Button, "Make Group").step();
        until(&repos, &mut harness, |r| r.choice.group == "Websites" && r.group_form.is_none()).await;
        assert!(repos.borrow().editing, "its projects shown to pick");
        // Renamed in its Edit dialog
        harness.pass_time(1.0).steps(2);
        harness.click(Role::Button, "Edit Group").step();
        harness.pass_time(1.0).steps(2);
        harness.focus(Role::TextInput, "Group name");
        harness.press(fabric_ui::Key::End);
        harness.type_text(" Two");
        harness.step();
        harness.click(Role::Button, "Save Group").step();
        until(&repos, &mut harness, |r| r.choice.group == "Websites Two").await;
        // Deleted from there, only once asked
        harness.pass_time(1.0).steps(2);
        harness.click(Role::Button, "Edit Group").step();
        harness.pass_time(1.0).steps(2);
        harness.click(Role::Button, "Delete Group").step();
        harness.pass_time(1.0).steps(2);
        assert!(repos.borrow().choice.groups.contains_key("Websites Two"), "asked first");
        harness.click(Role::Button, "Delete").step();
        until(&repos, &mut harness, |r| r.choice.groups.is_empty()).await;
    }

    /// The script run in each project is picked from the open project's .ps1 files rather than typed.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_script_run_in_each_is_picked_from_the_open_projects() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = dir.path().join("shop");
        std::fs::create_dir_all(path.join("PowerShell")).unwrap();
        std::fs::write(path.join("PowerShell/Build.ps1"), "dotnet build").unwrap();
        let path = path.to_string_lossy().replace('\\', "/");
        taskproxy::shell_view::testing::remember_project(&app, "shop", &path);
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(json!({ "project": { "name": "shop", "path": path } })).unwrap()).await.unwrap();
        let repos = Rc::new(RefCell::new(Repos::new(app.clone(), Arc::new(|| {}))));
        let drawn = repos.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 1200.0)).step();
        harness.click(Role::Tab, "Scripts").step();
        crate::path_picker::tests::choose(&mut harness, "Choose One of This Project's Scripts", &["Build.ps1"]);
        assert_eq!(repos.borrow().script, "PowerShell/Build.ps1");
    }
}
