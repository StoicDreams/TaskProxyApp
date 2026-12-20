//! A project's Dependencies page (`/dependencies`): every npm, Cargo, NuGet and pip dependency of the project
//! (`taskproxy::services::dependencies`), each with the version used, the newest that fits its range and the newest
//! overall, vulnerable versions marked with the notice and the version that fixes it, filters, and Update buttons
//! that run the package manager in Terminals. **Check Once a Day** (`WATCH_KEY` in the project's values here) looks
//! them up again a day after the last check, wherever the window is, and says when something is vulnerable (the
//! count on Tools and an alert). Updating one first shows the release notes between the version used and the one
//! chosen (`dependency_notes`), with **On a Branch of Its Own** (the commit message drafted) and **Run the Tests
//! After**, kept per project; the update's result (its tests' too) shows beside its row once its run ends.

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::test_runner::repos::{self, REPOS_KEY};
use crate::tests_page::REPOS;

enum Incoming {
    Listed(String, Result<Value, String>),
    /// The kept check read (null: none), by which read it was (`DependenciesPage::read`).
    Saved(u64, Result<Value, String>),
    /// The file keeping the check changed on disk (a pull, another screen's check).
    SavedChanged,
    /// An update started: the dependency, whether its tests run after it, and its terminal (or why not).
    Started(String, bool, Result<String, String>),
    Notes(String, Result<Value, String>),
    /// An update's run ended: its terminal and exit code.
    Ended(String, Option<i64>),
    /// What couldn't be done (a choice kept, a link opened), and why, said on the page.
    Failed(String),
    /// An update refused as the project isn't trusted: what was sent, to send again once it is, and why.
    Refused(Value, String),
    /// The repositories worked in were kept: whether one was added, whose dependencies are then looked up.
    ReposKept(bool),
}

/// An update asked for, waiting for its notes to be read and the update chosen: the dependency, the version, and
/// its notes once read.
pub struct Pending {
    pub dependency: Value,
    pub to: String,
    pub notes: Option<Result<Value, String>>,
}

/// Where a project keeps, on this computer, the update choices: `{branch, test}`.
pub const CHOICES_KEY: &str = "_dependenciesUpdate";

/// Where a project keeps, on this computer, whether it's checked once a day, when it last was, and how many were
/// vulnerable: `{on, at, vulnerable}`.
pub const WATCH_KEY: &str = "_dependenciesWatch";

/// How long between daily checks.
pub const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Whether the daily check is due: on, and a day since the last (or never checked).
pub fn due(watch: &Value, now: i64) -> bool {
    watch["on"] == true && watch["at"].as_i64().is_none_or(|at| now - at >= DAY_MS)
}

/// How many of a check's dependencies are vulnerable.
pub fn vulnerable_in(listed: &Value) -> usize {
    listed["dependencies"].as_array().into_iter().flatten().filter(|d| d["vulnerable"].as_array().is_some_and(|v| !v.is_empty())).count()
}

/// Dependency `d` updated to version `to`: it's at that version, its update in range gone once it's reached (or passed), and its
/// update to the newest once that's reached (a later one still offered, by its version).
fn updated(d: &mut Value, to: &str) {
    d["current"] = json!(to);
    if d["inRange"].as_str().is_none_or(|r| numbers(r) <= numbers(to)) {
        d["updateInRange"] = Value::Null;
    }
    if d["newest"].as_str() == Some(to) {
        d["update"] = Value::Null;
        d["step"] = json!("");
    } else if d["update"].is_string() {
        d["update"] = json!(format!("To {}", d["newest"].as_str().unwrap_or_default()));
    }
    // (A vulnerability fixed by the version it's at now is gone; the rest, and notices for every version, stay)
    if let Some(list) = d["vulnerable"].as_array_mut() {
        list.retain(|v| v["fixed"].as_str().filter(|f| !f.is_empty()).is_none_or(|fixed| numbers(fixed) > numbers(to)));
    }
}

/// A version's numbers, compared as versions are (`1.10.0` after `1.9.2`).
fn numbers(version: &str) -> Vec<u64> {
    version.trim().trim_start_matches(['v', '=']).split(['-', '+']).next().unwrap_or_default().split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// An informational advisory's badge (a crate no longer maintained): its id, in the warning colour, its kind and
/// summary as its tooltip. Never counted as vulnerable.
fn notice_badge(n: &Value) -> (String, &'static str, String) {
    let kind = match n["kind"].as_str().unwrap_or_default() {
        "unmaintained" => "No longer maintained",
        "unsound" => "Unsound",
        _ => "Notice",
    };
    (n["id"].as_str().unwrap_or("Notice").to_string(), "warning", format!("{kind} (not a vulnerability): {}", n["summary"].as_str().unwrap_or_default()))
}

/// The line under the toggles: how many dependencies, with an update, vulnerable, and with other notices.
fn summary_line(rows: &[Value], outdated: usize, vulnerable: usize) -> String {
    let notices = rows.iter().filter(|d| d["notices"].as_array().is_some_and(|n| !n.is_empty())).count();
    let others = if notices > 0 { format!(", {notices} with other notices") } else { String::new() };
    let unchecked = rows.iter().filter(|d| d["unchecked"] == true).count();
    let left = if unchecked > 0 { format!(", {unchecked} not checked yet") } else { String::new() };
    format!("{} dependencies: {outdated} with an update, {vulnerable} vulnerable{others}{left}", rows.len())
}

/// When a check was made, said after its summary ("" when it doesn't say).
fn checked_line(listed: &Value) -> String {
    let at = listed["checked"].as_i64().and_then(chrono::DateTime::from_timestamp_millis);
    at.map(|at| format!("Checked {}", crate::clock::local(&at).format("%-m/%-d/%Y, %-I:%M %p"))).unwrap_or_default()
}

/// The filters: all, outdated, vulnerable, or a major update waiting.
pub const SHOWING: [&str; 4] = ["All", "Outdated", "Vulnerable", "Major Updates"];

/// Whether a dependency's row shows under filter `at` (of `SHOWING`) and manager `manager` ("" for any).
pub fn shown(d: &Value, at: usize, manager: &str) -> bool {
    let outdated = d["update"].is_string();
    let vulnerable = d["vulnerable"].as_array().is_some_and(|v| !v.is_empty());
    let kept = match at {
        1 => outdated,
        2 => vulnerable,
        3 => d["step"] == "major",
        _ => true,
    };
    kept && (manager.is_empty() || d["manager"] == manager)
}

pub struct DependenciesPage {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    project: Option<String>,
    pub listed: Option<Result<Value, String>>,
    pub checking: bool,
    /// Whether the kept check was asked for since the project opened (once the page is first shown), the latest read
    /// of it (a check started meanwhile, or a later read, makes an earlier one's answer stale), and whether it's
    /// still being read.
    asked_saved: bool,
    read: u64,
    reading: bool,
    pub showing: usize,
    pub manager: usize,
    pub note: Option<(String, &'static str)>,
    /// The question asked when the project isn't trusted to run its updates.
    trust: crate::trust::TrustAsk<Value>,
    /// An update started, for the shell to show in Terminals.
    pub started: Option<String>,
    /// What the daily check found vulnerable, for the shell's alerts.
    pub alerts: Vec<(String, String)>,
    /// Updates waiting for the protected environment's question: one, or every one Update in Range started, asked
    /// about once.
    pub confirm: crate::protect::Confirm<Vec<Value>>,
    /// When the daily check was last started here (ms): one that failed, or whose time hasn't been kept yet, isn't
    /// started again until `RETRY_MS` has gone by.
    tried: Option<i64>,
    /// An update waiting for its notes and the choice to go on.
    pub pending: Option<Pending>,
    /// Each update started: its dependency's name by terminal, and what its run said once ended, by name.
    updating: std::collections::HashMap<String, (String, bool)>,
    /// Each update sent, by its dependency's name: its file and the version it goes to, so the row shows that version
    /// once its run ends well, and no longer offers it.
    targets: std::collections::HashMap<String, Vec<(String, String)>>,
    /// Each update started, by its terminal: its file and version (from `targets`).
    updating_to: std::collections::HashMap<String, (String, String)>,
    pub results: std::collections::HashMap<String, (String, &'static str)>,
    /// The update choices as last chosen here, until the project's values have them (two quick clicks read the values
    /// before the first was kept, and lost it).
    chosen: Option<(bool, bool)>,
    /// A notice opened from its badge: the dependency's row and which of its notices (vulnerabilities first).
    pub opened: Option<(Value, usize)>,
}

/// How long a daily check that failed waits before it's tried again.
const RETRY_MS: i64 = 60 * 60 * 1000;

const MANAGERS: [(&str, &str); 5] = [("", "Every manager"), ("npm", "npm"), ("cargo", "Cargo"), ("nuget", "NuGet"), ("pip", "pip")];

impl Drop for DependenciesPage {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl DependenciesPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> DependenciesPage {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            // An update's run ending says how it went beside its row
            let (inbox, wake) = (inbox.clone(), wake.clone());
            let finished = crate::pages::FinishedRuns::default();
            taskproxy::events::listen(&app, move |event, payload| {
                if event == "project-files-changed" {
                    let kept = |f: &Value| f == taskproxy::services::dependencies::RESULTS_FILE;
                    if payload["files"].as_array().is_some_and(|files| files.iter().any(kept)) && let Ok(mut inbox) = inbox.lock() {
                        inbox.push(Incoming::SavedChanged);
                        wake();
                    }
                    return;
                }
                if event == "run-changed"
                    && let Some(terminal) = payload["terminalId"].as_str().filter(|t| t.starts_with("Update: "))
                    && finished.first_finish(payload)
                    && let Ok(mut inbox) = inbox.lock()
                {
                    inbox.push(Incoming::Ended(terminal.to_string(), payload["run"]["exitCode"].as_i64()));
                    wake();
                }
            })
        };
        DependenciesPage { listener, app, wake, inbox, project: None, listed: None, checking: false, asked_saved: false, read: 0, reading: false, showing: 0, manager: 0, note: None, trust: crate::trust::TrustAsk::default(), started: None, alerts: Vec::new(), tried: None, confirm: crate::protect::Confirm::default(), pending: None, updating: Default::default(), targets: Default::default(), updating_to: Default::default(), results: Default::default(), chosen: None, opened: None }
    }

    /// The update choices kept for the open project: on a branch of its own, and the tests run after.
    fn choices(&self) -> (bool, bool) {
        if let Some(chosen) = self.chosen {
            return chosen;
        }
        let kept = taskproxy::shell_view::project_value(&self.app, CHOICES_KEY).map(|(_, v)| v).unwrap_or_default();
        (kept["branch"] == true, kept["test"] == true)
    }

    /// Keeps the update choices for the open project.
    fn keep_choices(&mut self, branch: bool, test: bool) {
        self.chosen = Some((branch, test));
        let Some((id, _)) = taskproxy::shell_view::project_value(&self.app, CHOICES_KEY) else { return };
        self.patch("The update's choices", json!({ "id": id, "patch": { "set": { CHOICES_KEY: { "branch": branch, "test": test } } }, "screen": "native-dependencies" }));
    }

    /// Changes the open project's data with `args`, in order with every other change, saying when `what` wasn't kept
    /// (2026-12-09: the failure was dropped, and the choice shown wasn't the one kept).
    fn patch(&self, what: &'static str, args: Value) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let kept = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            if let (Err(err), Ok(mut inbox)) = (kept, inbox.lock()) {
                inbox.push(Incoming::Failed(format!("{what} couldn't be kept: {err}")));
                wake();
            }
        });
    }

    /// Asks to update `d` to `to`: its release notes read first, then the choice to go on.
    fn ask_update(&mut self, d: &Value, to: &str) {
        let name = d["name"].as_str().unwrap_or_default().to_string();
        self.pending = Some(Pending { dependency: d.clone(), to: to.to_string(), notes: None });
        self.call("dependency_notes", json!({ "manager": d["manager"], "name": d["name"], "from": d["current"], "to": to }), move |r| Incoming::Notes(name, r));
    }

    /// The update asked for: its release notes, the choices, then Update or Cancel.
    fn pending_ui(&mut self, ui: &mut Ui) {
        let Some(pending) = self.pending.take() else { return };
        let name = pending.dependency["name"].as_str().unwrap_or_default().to_string();
        let from = pending.dependency["current"].as_str().unwrap_or_default().to_string();
        let (mut branch, mut test) = self.choices();
        let (was_branch, was_test) = (branch, test);
        let mut open = true;
        let mut read_more = None;
        let title = format!("Update {name} to {}", pending.to);
        let answer = crate::layout::DialogForm::new(&title, &[crate::widgets::Action::icon("Update", "download", "success")]).width(760.0).show(ui, &mut open, |ui| {
            crate::layout::section(ui, "Release notes", None, |ui| match &pending.notes {
                None => {
                    ui.weak("Reading the release notes…");
                }
                Some(Err(err)) => {
                    ui.wrapped_label(&format!("The release notes couldn't be read: {err}"));
                }
                Some(Ok(notes)) => {
                    let releases = notes["releases"].as_array().cloned().unwrap_or_default();
                    if releases.is_empty() {
                        ui.wrapped_label(&format!("No release notes were found between {} and {}.", if from.is_empty() { "the version used" } else { &from }, pending.to));
                    }
                    for r in &releases {
                        let title = r["name"].as_str().filter(|n| !n.trim().is_empty()).map(|n| format!("{} {n}", r["version"].as_str().unwrap_or_default())).unwrap_or_else(|| r["version"].as_str().unwrap_or_default().to_string());
                        crate::terminals::bold_label(ui, &title);
                        // (Text from the package's repository: drawn as markdown, never run or loaded)
                        crate::webui_md::markdown_ui(ui, r["text"].as_str().unwrap_or_default());
                        ui.add_space(crate::layout::ROW_GAP);
                    }
                    if let Some(link) = notes["link"].as_str().filter(|l| l.starts_with("https://"))
                        && crate::widgets::link(ui, "Read More").clicked()
                    {
                        read_more = Some(link.to_string());
                    }
                }
            });
            crate::layout::section(ui, "How", None, |ui| {
                ui.checkbox(&mut branch, "On a Branch of Its Own");
                ui.checkbox(&mut test, "Run the Tests After");
            });
        });
        let (go, cancel) = (answer.pressed == Some(0), answer.cancelled);
        if (branch, test) != (was_branch, was_test) {
            self.keep_choices(branch, test);
        }
        if let Some(url) = read_more {
            self.call("open_url", json!({ "url": url }), |r| Incoming::Started(String::new(), false, r.map(|_| String::new())));
        }
        if go {
            self.update_with(&pending.dependency, &pending.to, branch, test);
        } else if open && !cancel {
            self.pending = Some(pending);
        }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        crate::ui::spawn_command(app.turns(), false, async move {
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

    /// Looks every dependency up again (in their registries: it takes a moment).
    pub fn check(&mut self) {
        let Some(project) = self.project.clone() else { return };
        self.checking = true;
        // (A read of the kept check begun before is of an older one)
        self.read += 1;
        self.reading = false;
        self.call("dependencies_list", json!({}), move |r| Incoming::Listed(project, r));
    }

    /// Reads the check kept with the project, for its dependencies as they are now (nothing is looked up).
    fn read_saved(&mut self) {
        self.asked_saved = true;
        self.read += 1;
        self.reading = true;
        let read = self.read;
        self.call("dependencies_saved", json!({}), move |r| Incoming::Saved(read, r));
    }

    /// Updates a dependency to version `to` (the services make its command), asking first in a protected environment.
    fn update_with(&mut self, d: &Value, to: &str, branch: bool, test: bool) {
        let args = json!({ "file": d["file"], "name": d["name"], "version": to, "branch": branch, "test": test });
        self.update_batch(vec![args]);
    }

    /// Updates every dependency in `in_range` to its newest in range, asked about once in a protected environment.
    fn update_in_range(&mut self, in_range: &[Value]) {
        let batch = in_range.iter().map(|d| json!({ "file": d["file"], "name": d["name"], "version": d["inRange"].as_str().unwrap_or_default(), "branch": false, "test": false })).collect();
        self.update_batch(batch);
    }

    fn update_batch(&mut self, batch: Vec<Value>) {
        if let Some(batch) = self.confirm.check(&self.app, batch) {
            for args in batch {
                self.send_update(args, false);
            }
        }
    }

    fn send_update(&mut self, mut args: Value, confirmed: bool) {
        args["confirmed"] = json!(confirmed);
        let name = args["name"].as_str().unwrap_or_default().to_string();
        // (Whether this update runs the tests: Update in Range never does, whatever the dialog's choice)
        let tested = args["test"] == true;
        let (file, to) = (args["file"].as_str().unwrap_or_default().to_string(), args["version"].as_str().unwrap_or_default().to_string());
        self.targets.entry(name.clone()).or_default().push((file, to));
        let sent = args.clone();
        self.call("dependency_update", args, move |r| match r {
            Err(err) if crate::trust::is_refusal(&err) => Incoming::Refused(sent, err),
            r => Incoming::Started(name, tested, r.map(|v| v.as_str().unwrap_or_default().to_string())),
        });
    }

    /// The daily check's settings for the open project (none: off).
    fn watching(&self) -> Option<(String, Value)> {
        taskproxy::shell_view::project_value(&self.app, WATCH_KEY)
    }

    /// Opens a link of a notice's, saying on the page when it couldn't be.
    fn open_link(&self, url: &str) {
        let (inbox, wake) = (self.inbox.clone(), self.wake.clone());
        crate::layout::open_link(&self.app, url, move |err| {
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Failed(format!("The link couldn't be opened: {err}")));
            }
            wake();
        });
    }

    /// Keeps which repositories the open project works in (the choice Tests shares), looking the dependencies up
    /// again when one was added (a removed one's are only no longer shown).
    fn set_repos(&self, chosen: Vec<String>, added: bool) {
        let Some((id, _)) = taskproxy::shell_view::project_value(&self.app, REPOS_KEY) else { return };
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        let args = json!({ "id": id, "patch": { "set": { REPOS_KEY: chosen } }, "screen": "native-dependencies" });
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let kept = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(match kept {
                    Ok(()) => Incoming::ReposKept(added),
                    Err(err) => Incoming::Failed(format!("The repositories chosen couldn't be kept: {err}")),
                });
            }
            wake();
        });
    }

    /// The repositories of the open project to choose from, each with whether it's worked in (none for a project that
    /// is one repository), and the folders worked in (`""` the root's).
    fn repos(&self) -> (Vec<(String, bool)>, Vec<String>) {
        let Some(root) = taskproxy::shell_view::open_project_path(&self.app) else { return (Vec::new(), vec![String::new()]) };
        let root = std::path::PathBuf::from(root);
        let scope = repos::chosen(&self.app, &root);
        (repos::of(&root).into_iter().map(|r| { let on = scope.contains(&r); (r, on) }).collect(), scope)
    }

    /// Keeps the daily check's settings.
    fn keep_watch(&self, id: &str, watch: Value) {
        self.patch("The daily check", json!({ "id": id, "patch": { "set": { WATCH_KEY: watch } }, "screen": "native-dependencies" }));
    }

    /// An answer arriving, for tests.
    #[cfg(test)]
    fn receive_for_test(&mut self, result: Result<Value, String>) {
        let project = self.project.clone().unwrap_or_default();
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.push(Incoming::Listed(project, result));
        }
    }

    /// How many were vulnerable at the last daily check (0 when it's off).
    pub fn vulnerable(&self) -> usize {
        self.watching().filter(|(_, w)| w["on"] == true).and_then(|(_, w)| w["vulnerable"].as_u64()).unwrap_or(0) as usize
    }

    /// Every frame, wherever the window is: answers taken, and the daily check made when it's due.
    pub fn watch(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project != self.project {
            self.project = project;
            self.listed = None;
            self.checking = false;
            self.asked_saved = false;
            self.read += 1;
            self.reading = false;
            self.tried = None;
            self.pending = None;
            // (An update asked about in the other project's protected environment is never sent in this one)
            self.confirm = crate::protect::Confirm::default();
            self.results.clear();
            // (An update running in the other project says nothing here when it ends)
            self.updating.clear();
            self.updating_to.clear();
            self.targets.clear();
            self.chosen = None;
            // (Its alert was the project before's: alerts stay with the project they're for)
            self.note = None;
        }
        for item in self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default() {
            match item {
                Incoming::Listed(project, result) => {
                    if self.project.as_deref() == Some(project.as_str()) {
                        self.checking = false;
                        // (Kept as the last check, and what's vulnerable said)
                        if let (Ok(listed), Some((id, mut watch))) = (&result, self.watching()) {
                            let count = vulnerable_in(listed);
                            if watch["on"] == true && count > 0 && watch["vulnerable"].as_u64() != Some(count as u64) {
                                let name = taskproxy::shell_view::open_project(&self.app).map(|p| p.name).unwrap_or_default();
                                self.alerts.push((format!("{name}: {count} dependencies have security notices. Open Dependencies among its screens to update them."), String::from("danger")));
                            }
                            watch["at"] = json!(crate::clock::now().timestamp_millis());
                            watch["vulnerable"] = json!(count);
                            self.keep_watch(&id, watch);
                        }
                        if let Some(why) = result.as_ref().ok().and_then(|l| l["notKept"].as_str()) {
                            self.note = Some((format!("The check is shown, but couldn't be kept for next time: {why}"), "warning"));
                        }
                        match result {
                            // (A check that failed leaves the last one shown)
                            Err(err) if matches!(self.listed, Some(Ok(_))) => self.note = Some((err, "danger")),
                            result => self.listed = Some(result),
                        }
                    }
                }
                Incoming::Saved(read, result) => {
                    if read == self.read {
                        self.reading = false;
                        match result {
                            Ok(Value::Null) => {}
                            Ok(listed) => self.listed = Some(Ok(listed)),
                            Err(err) => self.note = Some((format!("The last check couldn't be read: {err}"), "warning")),
                        }
                    }
                }
                Incoming::SavedChanged => {
                    // (One being made replaces it; one never asked for is read when the page is shown)
                    if self.asked_saved && !self.checking && self.project.is_some() {
                        self.read_saved();
                    }
                }
                // (Read More's answer: nothing to show)
                Incoming::Started(name, _, Ok(_)) if name.is_empty() => {}
                Incoming::Started(name, tested, Ok(terminal)) => {
                    self.results.insert(name.clone(), (String::from("Updating…"), "info"));
                    if let Some(target) = self.targets.get_mut(&name).filter(|t| !t.is_empty()).map(|t| t.remove(0)) {
                        self.updating_to.insert(terminal.clone(), target);
                    }
                    self.updating.insert(terminal.clone(), (name, tested));
                    self.started = Some(terminal);
                }
                Incoming::Started(name, _, Err(err)) => {
                    // (An update that never started has no run to end: its target goes, or the next update of the
                    // same dependency took it and showed its row at the version this one was going to)
                    if let Some(targets) = self.targets.get_mut(&name).filter(|t| !t.is_empty()) {
                        targets.remove(0);
                    }
                    self.note = Some((err, "danger"));
                }
                Incoming::Failed(said) => self.note = Some((said, "danger")),
                Incoming::Refused(sent, err) => {
                    // (Not started: its target goes, as any update's that didn't start; it's asked for again once
                    // the project's trusted)
                    let name = sent["name"].as_str().unwrap_or_default().to_string();
                    if let Some(targets) = self.targets.get_mut(&name).filter(|t| !t.is_empty()) {
                        targets.remove(0);
                    }
                    if !self.trust.ask_if_refused(&self.app, &err, sent) {
                        self.note = Some((err, "danger"));
                    }
                }
                Incoming::ReposKept(added) => {
                    if added && !self.checking {
                        self.check();
                    }
                }
                Incoming::Notes(name, notes) => {
                    if let Some(pending) = self.pending.as_mut().filter(|p| p.dependency["name"] == name.as_str()) {
                        pending.notes = Some(notes);
                    }
                }
                Incoming::Ended(terminal, code) => {
                    let target = self.updating_to.remove(&terminal);
                    if let Some((name, tested)) = self.updating.remove(&terminal) {
                        // (Updated: its row shows the version it's at now, and offers no update it's had)
                        if code == Some(0)
                            && let (Some((file, to)), Some(Ok(listed))) = (&target, self.listed.as_mut())
                        {
                            for d in listed["dependencies"].as_array_mut().into_iter().flatten().filter(|d| d["name"] == name.as_str() && d["file"] == file.as_str()) {
                                updated(d, to);
                            }
                        }
                        let said = match (code, tested) {
                            (Some(0), true) => (String::from("Updated, tests passed"), "success"),
                            (Some(0), false) => (String::from("Updated"), "success"),
                            (code, true) => (format!("Failed (exit code {}): the update or its tests, in Terminals", code.unwrap_or(-1)), "danger"),
                            (code, false) => (format!("Failed (exit code {}), in Terminals", code.unwrap_or(-1)), "danger"),
                        };
                        self.results.insert(name, said);
                    }
                }
            }
        }
        let now = crate::clock::now().timestamp_millis();
        if !self.checking
            && self.project.is_some()
            && self.tried.is_none_or(|t| now - t >= RETRY_MS)
            && let Some((_, watch)) = self.watching()
            && due(&watch, now)
        {
            self.tried = Some(now);
            self.check();
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.watch();
        let wake = self.wake.clone();
        if let Some(sent) = self.trust.ui(ui, &self.app, &wake) {
            let confirmed = sent["confirmed"] == true;
            self.send_update(sent, confirmed);
        }
        let what = match self.confirm.pending.as_ref().map_or(0, |(batch, _)| batch.len()) {
            1 => String::from("update this dependency"),
            n => format!("update these {n} dependencies"),
        };
        if let Some(batch) = self.confirm.ui(ui, &what) {
            for args in batch {
                self.send_update(args, true);
            }
        }
        self.pending_ui(ui);
        self.notice_ui(ui);
        const WHAT: &str = "The project's npm, Cargo, NuGet and pip dependencies, with newer versions and security notices.";
        if self.project.is_none() {
            crate::layout::screen_header(ui, "Dependencies", Some(WHAT), &[]);
            ui.wrapped_label("Open a project to see its dependencies.");
            return;
        }
        if !self.asked_saved {
            if self.listed.is_none() && !self.checking {
                self.read_saved();
            }
            self.asked_saved = true;
        }
        let rows: Vec<Value> = self.listed.as_ref().and_then(|l| l.as_ref().ok()).and_then(|l| l["dependencies"].as_array().cloned()).unwrap_or_default();
        // (Only the repositories worked in: one unticked since the check is no longer shown, nor updated)
        let (choices, scope) = self.repos();
        let rows: Vec<Value> = rows.into_iter().filter(|d| scope.iter().any(|r| r.is_empty() || d["file"].as_str().is_some_and(|f| f.starts_with(&format!("{r}/"))))).collect();
        let in_range: Vec<Value> = rows.iter().filter(|d| d["updateInRange"].is_string()).cloned().collect();
        // Update every one in range, then Check, the primary action, at the header's right
        let check = if self.listed.is_none() { "Check Dependencies" } else { "Check Again" };
        let update_all = format!("Update {} in Range", in_range.len());
        let mut actions = Vec::new();
        if !in_range.is_empty() {
            actions.push(crate::widgets::Action::icon(&update_all, "download", "secondary"));
        }
        actions.push(crate::widgets::Action::icon(check, "refresh", "success").enabled(!self.checking));
        let pressed = crate::layout::screen_header(ui, "Dependencies", Some(WHAT), &actions);
        if !in_range.is_empty() && pressed[0].clicked() {
            self.update_in_range(&in_range);
        }
        if pressed.last().is_some_and(|p| p.clicked()) && !self.checking {
            self.check();
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        // (A project holding several repositories: which of them are worked in, the choice Tests shares)
        if !choices.is_empty() {
            let mut ticks: Vec<bool> = choices.iter().map(|(_, on)| *on).collect();
            let switched = crate::widgets::action_row(
                ui,
                |ui| {
                    crate::widgets::row_label(ui, REPOS);
                    let mut switched = None;
                    for (at, (repo, _)) in choices.iter().enumerate() {
                        if crate::widgets::row_checkbox(ui, &mut ticks[at], repo).changed() {
                            switched = Some(at);
                        }
                    }
                    switched
                },
                &[],
            )
            .0;
            if let Some(at) = switched {
                let chosen: Vec<String> = choices.iter().zip(&ticks).filter(|(_, on)| **on).map(|((r, _), _)| r.clone()).collect();
                self.set_repos(chosen, ticks[at]);
            }
        }
        // The daily check, then what shows: bordered boxes side by side (the checks, with the filters once listed)
        if !matches!(self.listed, Some(Ok(_))) {
            crate::layout::boxes(ui, "dependency-check", 1, |_, ui| self.watch_toggle_ui(ui));
        }
        match &self.listed {
            None if self.checking => {
                ui.weak("Looking every dependency up in its registry…");
                return;
            }
            None if self.reading => {
                ui.weak("Reading the last check…");
                return;
            }
            None => {
                crate::layout::empty_state(ui, "Not checked yet", "Check Dependencies lists every npm, Cargo, NuGet and pip dependency of the project, with the newest versions in their registries and any security notice against the version used, and keeps the results with the project. It asks each registry and osv.dev about the packages named, from this computer.", None);
                return;
            }
            Some(Err(err)) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            Some(Ok(_)) => {}
        }
        let showing: Vec<crate::layout::Chip> = SHOWING.iter().enumerate().map(|(i, n)| crate::layout::Chip::new(n, i == self.showing)).collect();
        let managers: Vec<crate::layout::Chip> = MANAGERS.iter().enumerate().map(|(i, (_, n))| crate::layout::Chip::new(n, i == self.manager)).collect();
        let (mut show, mut manager) = (None, None);
        crate::layout::boxes(ui, "dependency-filters", 3, |at, ui| match at {
            0 => self.watch_toggle_ui(ui),
            1 => show = crate::layout::chip_toggles(ui, Some("Show"), &showing, |_| {}).0,
            _ => manager = crate::layout::chip_toggles(ui, Some("Manager"), &managers, |_| {}).0,
        });
        if let Some(at) = show {
            self.showing = at;
        }
        if let Some(at) = manager {
            self.manager = at;
        }
        let vulnerable = rows.iter().filter(|d| d["vulnerable"].as_array().is_some_and(|v| !v.is_empty())).count();
        let outdated = rows.iter().filter(|d| d["update"].is_string()).count();
        ui.add_space(crate::layout::ROW_GAP);
        let checked = if self.checking { String::from("Checking again…") } else { self.listed.as_ref().and_then(|l| l.as_ref().ok()).map(checked_line).unwrap_or_default() };
        ui.horizontal_wrapped(|ui| {
            ui.weak(&summary_line(&rows, outdated, vulnerable));
            if !checked.is_empty() {
                ui.weak(&checked);
            }
        });
        let manager = MANAGERS[self.manager.min(MANAGERS.len() - 1)].0;
        let shown_rows: Vec<Value> = rows.iter().filter(|d| shown(d, self.showing, manager)).cloned().collect();
        if shown_rows.is_empty() {
            ui.weak(if rows.is_empty() { "The project has no npm, Cargo, NuGet or pip dependencies." } else { "No dependencies match the toggles." });
            return;
        }
        self.table_ui(ui, &shown_rows);
    }

    /// Check Once a Day (once a day, wherever the window is; it asks the registries, so it's chosen per project).
    fn watch_toggle_ui(&mut self, ui: &mut Ui) {
        let (id, watch) = self.watching().unwrap_or_default();
        let mut on = watch["on"] == true;
        if !id.is_empty() && ui.toggle(&mut on, "Check Once a Day").changed() {
            let mut watch = if watch.is_object() { watch } else { json!({}) };
            watch["on"] = json!(on);
            self.keep_watch(&id, watch);
        }
    }

    /// The dependencies shown, a row each: the version used, the newest in its range and overall, notices, its
    /// updates, and what its last update said.
    fn table_ui(&mut self, ui: &mut Ui, rows: &[Value]) {
        use fabric_ui::widgets::Column;
        let width = ui.available_width() - ui.theme().scrollbar_width - 6.0;
        // (The newest version with its step's badge beside it, whole)
        let newest_w = {
            let t = ui.theme().clone();
            let widest = rows.iter().filter_map(|d| d["newest"].as_str()).map(|n| ui.layout_text(n, t.text_size, None).size.x).fold(0.0, f32::max);
            let step = ui.layout_text("major", t.text_size, None).size.x + 10.0;
            (widest + step + t.item_spacing.x + 16.0).max(100.0)
        };
        let (used_w, actions_w) = (90.0, 250.0);
        let rest = (width - used_w - newest_w - actions_w).max(480.0);
        let columns = [
            Column::new("name", "Dependency", rest * 0.2),
            Column::new("where", "Where", rest * 0.24),
            Column::new("used", "Used", used_w),
            Column::new("range", "Newest in Range", rest * 0.16),
            Column::new("newest", "Newest", newest_w),
            Column::new("notices", "Notices", rest * 0.2),
            Column::new("result", "Last Update", rest * 0.2).unsortable(),
            Column::new("actions", "", actions_w).unsortable(),
        ];
        let height = (rows.len() as f32 + 1.0) * (ui.theme().row_height + 10.0) + 8.0;
        let (mut selection, mut sort) = (fabric_ui::widgets::Selection::new(), None);
        let mut asked: Option<(Value, String)> = None;
        let mut opened: Option<(Value, usize)> = None;
        let results = &self.results;
        ui.table("dependencies", fabric_ui::widgets::ListOptions::new("Dependencies", rows.len()).height(height).not_selectable(), &columns, &mut sort, &mut selection, |ui, cell| {
            let Some(d) = rows.get(cell.row) else { return };
            let name = d["name"].as_str().unwrap_or_default();
            match cell.column {
                0 => {
                    crate::widgets::fitted_label(ui, name, false, true);
                }
                1 => {
                    crate::widgets::fitted_label(ui, &format!("{} · {}{}", d["manager"].as_str().unwrap_or_default(), d["file"].as_str().unwrap_or_default(), if d["dev"] == true { " · dev" } else { "" }), true, false);
                }
                2 => {
                    ui.label(d["current"].as_str().filter(|c| !c.is_empty()).unwrap_or("?"));
                }
                3 => {
                    if let Some(r) = d["inRange"].as_str() {
                        ui.label(&format!("{r} ({})", d["range"].as_str().unwrap_or_default()));
                    }
                }
                4 => {
                    ui.horizontal(|ui| {
                        if let Some(n) = d["newest"].as_str() {
                            ui.label(n);
                        }
                        if let Some(step) = d["step"].as_str().filter(|s| !s.is_empty()) {
                            crate::widgets::badge_fitted(ui, step, if step == "major" { "warning" } else { "info" });
                        }
                    });
                }
                5 => {
                    // (As many as fit, then "+N" naming the rest)
                    let notices: Vec<(String, &str, String)> = d["vulnerable"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|v| {
                            let fixed = v["fixed"].as_str().filter(|f| !f.is_empty()).map(|f| format!(", fixed in {f}")).unwrap_or_default();
                            (v["id"].as_str().unwrap_or("Vulnerable").to_string(), "danger", format!("{}{fixed}", v["summary"].as_str().unwrap_or_default()))
                        })
                        .chain(d["notices"].as_array().into_iter().flatten().map(notice_badge))
                        .collect();
                    // (Each a button: its notice opened in a dialog)
                    if let Some(at) = ui.horizontal(|ui| crate::widgets::badge_buttons_fitted(ui, &notices)) {
                        opened = Some((d.clone(), at));
                    }
                }
                6 => {
                    if let Some((text, variant)) = results.get(name) {
                        crate::widgets::badge_fitted(ui, text, variant);
                    }
                }
                _ => {
                    let mut actions = Vec::new();
                    let in_range = d["updateInRange"].as_str();
                    let newest = d["update"].as_str().filter(|c| Some(*c) != in_range);
                    if in_range.is_some() {
                        actions.push(crate::widgets::Action::icon("In Range", "download", "success"));
                    }
                    if newest.is_some() {
                        actions.push(crate::widgets::Action::icon("To Newest", "download", "warning"));
                    }
                    let (_, pressed) = crate::widgets::action_row(ui, |_| {}, &actions);
                    let mut at = 0;
                    if let Some(command) = in_range {
                        ui.access(&pressed[at], fabric_ui::Role::Button, &format!("Update {name} in Range"));
                        ui.tooltip(&pressed[at], command);
                        if pressed[at].clicked() {
                            asked = Some((d.clone(), d["inRange"].as_str().unwrap_or_default().to_string()));
                        }
                        at += 1;
                    }
                    if let Some(command) = newest {
                        ui.access(&pressed[at], fabric_ui::Role::Button, &format!("Update {name} to Newest"));
                        ui.tooltip(&pressed[at], command);
                        if pressed[at].clicked() {
                            asked = Some((d.clone(), d["newest"].as_str().unwrap_or_default().to_string()));
                        }
                    }
                }
            }
        });
        if let Some((d, to)) = asked {
            self.ask_update(&d, &to);
        }
        if opened.is_some() {
            self.opened = opened;
        }
    }

    /// The notice opened: what it is, what it affects and what fixes it, its details as markdown, where to read more,
    /// and Previous and Next through the dependency's other notices.
    fn notice_ui(&mut self, ui: &mut Ui) {
        let Some((d, at)) = self.opened.take() else { return };
        let all = advisories(&d);
        let Some((notice, vulnerability)) = all.get(at).cloned() else { return };
        let text = |key: &str| notice[key].as_str().unwrap_or_default().to_string();
        let (id, name) = (text("id"), d["name"].as_str().unwrap_or_default().to_string());
        let title = if id.is_empty() { String::from("Notice") } else { id.clone() };
        let mut actions = Vec::new();
        if all.len() > 1 {
            actions.push(crate::widgets::Action::icon("Previous", "chevron|rotate:180", "secondary").enabled(at > 0));
            actions.push(crate::widgets::Action::icon("Next", "chevron", "secondary").enabled(at + 1 < all.len()));
        }
        let url = text("url");
        if url.starts_with("https://") {
            actions.push(crate::widgets::Action::icon("Open on OSV", "arrow-corner-from-square", "primary"));
        }
        let mut open = true;
        let mut link = None;
        let answer = crate::layout::DialogForm::new(&title, &actions).width(760.0).cancel("Close").show(ui, &mut open, |ui| {
            let (kind, variant) = if vulnerability { (String::from("Vulnerability"), "danger") } else { (notice_badge(&notice).2.split(':').next().unwrap_or("Notice").to_string(), "warning") };
            ui.horizontal_wrapped(|ui| {
                crate::widgets::badge(ui, &kind, variant);
                if all.len() > 1 {
                    ui.weak(&format!("{} of {}", at + 1, all.len()));
                }
            });
            let summary = text("summary");
            if !summary.is_empty() {
                crate::terminals::bold_label(ui, &summary);
            }
            crate::layout::section(ui, "Affects", None, |ui| {
                crate::widgets::term(ui, "Dependency:", &format!("{name} {} ({})", d["current"].as_str().unwrap_or("?"), d["file"].as_str().unwrap_or_default()));
                let fixed = text("fixed");
                crate::widgets::term(ui, "Fixed in:", if fixed.is_empty() { "No fixed version is named" } else { &fixed });
                for (label, key) in [("Severity:", "severity"), ("Published:", "published"), ("Changed:", "modified")] {
                    let value = text(key);
                    if !value.is_empty() {
                        crate::widgets::term(ui, label, &value);
                    }
                }
                let aliases: Vec<&str> = notice["aliases"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                if !aliases.is_empty() {
                    crate::widgets::term(ui, "Also known as:", &aliases.join(", "));
                }
            });
            let details = text("details");
            if !details.is_empty() {
                // (The advisory database's text: drawn as markdown, never run or loaded)
                crate::layout::section(ui, "Details", None, |ui| {
                    if let Some(url) = crate::webui_md::markdown_read_ui(ui, &details, crate::webui_md::Reading { joined: true, front_matter: false, base: None }) {
                        link = Some(url);
                    }
                });
            }
            let references: Vec<String> = notice["references"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
            if !references.is_empty() {
                crate::layout::section(ui, "Read More", None, |ui| {
                    for (n, r) in references.iter().enumerate() {
                        if ui.push_id(("reference", n), |ui| crate::widgets::link(ui, r)).clicked() {
                            link = Some(r.clone());
                        }
                    }
                });
            }
        });
        if let Some(url) = link {
            self.open_link(&url);
        }
        let mut at = at;
        match answer.pressed.map(|p| (p, actions[p].text)) {
            Some((_, "Previous")) => at = at.saturating_sub(1),
            Some((_, "Next")) => at += 1,
            Some((_, "Open on OSV")) => self.open_link(&url),
            _ => {}
        }
        if open && !answer.cancelled {
            self.opened = Some((d, at));
        }
    }
}

/// A dependency's notices in the order its badges show them: vulnerabilities (true), then the others.
fn advisories(d: &Value) -> Vec<(Value, bool)> {
    let listed = |key: &str, vulnerable: bool| d[key].as_array().cloned().unwrap_or_default().into_iter().map(move |n| (n, vulnerable));
    listed("vulnerable", true).chain(listed("notices", false)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Rect, Role, vec2};
    use std::time::{Duration, Instant};

    #[test]
    fn the_daily_check_is_due_a_day_after_the_last_when_on() {
        assert!(!due(&json!({}), 0));
        assert!(due(&json!({ "on": true }), 0), "never checked");
        assert!(!due(&json!({ "on": true, "at": 1_000 }), 1_000 + DAY_MS - 1));
        assert!(due(&json!({ "on": true, "at": 1_000 }), 1_000 + DAY_MS));
        assert_eq!(vulnerable_in(&json!({ "dependencies": [{ "vulnerable": [{ "id": "GHSA-1" }] }, { "vulnerable": [] }] })), 1);
    }

    /// An update asked about in one project's protected environment is let go when another project opens, so it's
    /// never sent there.
    #[test]
    fn an_update_waiting_to_be_confirmed_is_let_go_when_another_project_opens() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = DependenciesPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/elsewhere/first"));
        page.confirm.ask(vec![json!({ "file": "Cargo.toml", "name": "serde", "version": "2.1.0" })], String::from("Production"), false);
        page.watch();
        assert_eq!(page.project, None);
        assert!(page.confirm.pending.is_none());
    }

    /// An informational advisory (RustSec's "unmaintained") shows as a warning notice, never as a vulnerability: not
    /// counted, filtered or alerted as one (2026-12-09: chrono and paste showed as "2 vulnerable" in red).
    #[test]
    fn an_unmaintained_notice_is_never_counted_as_vulnerable() {
        let chrono = json!({ "name": "chrono", "manager": "cargo", "vulnerable": [], "notices": [{ "id": "RUSTSEC-2026-0543", "summary": "chrono is unmaintained", "kind": "unmaintained" }] });
        assert_eq!(vulnerable_in(&json!({ "dependencies": [chrono.clone()] })), 0);
        assert!(!shown(&chrono, 2, ""), "not under Vulnerable");
        assert_eq!(summary_line(std::slice::from_ref(&chrono), 0, 0), "1 dependencies: 0 with an update, 0 vulnerable, 1 with other notices");
        let (id, variant, tip) = notice_badge(&chrono["notices"][0]);
        assert_eq!((id.as_str(), variant), ("RUSTSEC-2026-0543", "warning"));
        assert!(tip.starts_with("No longer maintained (not a vulnerability)"), "{tip}");
    }

    /// A notice's badge is a button: it opens the notice in a dialog, with what it is, what fixes it, its details and
    /// where to read more, and Next goes on to the dependency's other notices.
    #[test]
    fn a_notices_badge_opens_its_details() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(DependenciesPage::new(app, Arc::new(|| {}))));
        let rows = vec![json!({ "name": "chrono", "manager": "cargo", "file": "Cargo.toml", "current": "0.4.45", "range": "0.4", "newest": "0.4.45",
            "vulnerable": [{ "id": "GHSA-9", "summary": "Bad parse", "details": "Reads **past** the end.", "fixed": "0.4.46", "aliases": ["CVE-2026-1"], "references": ["https://example.com/advisory"], "url": "https://osv.dev/vulnerability/GHSA-9" }],
            "notices": [{ "id": "RUSTSEC-2026-0543", "summary": "chrono is unmaintained", "kind": "unmaintained", "details": "All versions are affected.", "url": "https://osv.dev/vulnerability/RUSTSEC-2026-0543" }] })];
        let drawn = page.clone();
        let mut harness = Harness::new(move |ui| {
            let mut p = drawn.borrow_mut();
            p.table_ui(ui, &rows);
            p.notice_ui(ui);
        });
        harness.set_size(vec2(1600.0, 900.0)).steps(2);
        harness.click(Role::Button, "GHSA-9").steps(2);
        let all = harness.tree().dump();
        for shown in ["Bad parse", "past", "0.4.46", "CVE-2026-1", "https://example.com/advisory", "Vulnerability", "1 of 2"] {
            assert!(all.contains(shown), "{shown}: {all}");
        }
        harness.click(Role::Button, "Next").steps(2);
        let all = harness.tree().dump();
        assert!(all.contains("chrono is unmaintained") && all.contains("All versions are affected.") && all.contains("No longer maintained"), "{all}");
        harness.click(Role::Button, "Close").steps(2);
        assert!(page.borrow().opened.is_none(), "closed");
    }

    /// A row's notices and its newest version's step stay in their cells (2026-12-08: four notices ran past the
    /// Notices column, and "major" was cut by the Last Update column): as many notices as fit, then "+N" for the rest.
    #[test]
    fn a_rows_notices_and_step_stay_in_their_cells() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(DependenciesPage::new(app, Arc::new(|| {}))));
        let vulnerable: Vec<Value> = (0..4).map(|n| json!({ "id": format!("RUSTSEC-2026-00{n}{n}"), "summary": "Bad" })).collect();
        let rows = vec![json!({ "name": "git2", "manager": "cargo", "file": "native/Cargo.toml", "current": "2.19.0", "inRange": "2.19.0", "range": "2.19", "newest": "2.21.0", "step": "major", "vulnerable": vulnerable })];
        let drawn = page.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().table_ui(ui, &rows));
        harness.set_size(vec2(1400.0, 400.0)).steps(2);
        let header = |name: &str| harness.all(Role::ColumnHeader).into_iter().find(|h| h.label.starts_with(name)).map(|h| h.rect).unwrap_or_else(|| panic!("{name}"));
        let (notices, last) = (header("Notices"), header("Last Update"));
        let step = harness.get_label("major").rect;
        assert!(step.max.x <= notices.min.x, "major in Newest: {step:?} {notices:?}");
        let shown: Vec<Rect> = harness.all(Role::Button).into_iter().filter(|l| l.label.starts_with("RUSTSEC")).map(|l| l.rect).collect();
        assert!(!shown.is_empty() && shown.len() < 4, "{shown:?}");
        assert!(shown.iter().all(|r| r.max.x <= last.min.x), "in Notices: {shown:?} {last:?}");
        let more = harness.all(Role::Button).into_iter().find(|l| l.label.contains("more: RUSTSEC")).expect("+N for the rest");
        assert!(more.rect.max.x <= last.min.x, "{more:?}");
    }

    #[test]
    fn rows_are_filtered_by_what_they_need_and_their_manager() {
        let lodash = json!({ "manager": "npm", "update": "npm install lodash@4.17.21", "step": "major", "vulnerable": [{ "id": "GHSA-1" }] });
        let serde = json!({ "manager": "cargo", "update": null, "step": "", "vulnerable": [] });
        assert!(shown(&lodash, 1, "") && shown(&lodash, 2, "") && shown(&lodash, 3, "npm"));
        assert!(!shown(&serde, 1, "") && !shown(&serde, 2, "") && shown(&serde, 0, "cargo") && !shown(&serde, 0, "npm"));
    }

    /// A project folder holding several repositories shows each by Repos (the choice Tests shares), all ticked to
    /// begin with; unticking one keeps the choice with the project and hides its dependencies and their updates.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_repositories_whose_dependencies_are_shown_are_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let team = dir.path().join("team");
        for repo in ["admin", "shop"] {
            std::fs::create_dir_all(team.join(repo)).unwrap();
            git2::Repository::init(team.join(repo)).unwrap();
        }
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = team.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Team", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(DependenciesPage::new(app.clone(), Arc::new(|| {}))));
        let row = |repo: &str| json!({ "name": format!("{repo}-lib"), "manager": "npm", "file": format!("{repo}/package.json"), "current": "1.0.0", "inRange": "1.0.1", "updateInRange": "npm install x", "range": "^1.0.0", "newest": "1.0.1", "step": "patch", "vulnerable": [] });
        let drawn = page.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1400.0, 900.0)).steps(2);
        page.borrow_mut().receive_for_test(Ok(json!({ "dependencies": [row("admin"), row("shop")] })));
        harness.steps(3);
        assert_eq!(harness.get(Role::CheckBox, "admin").toggled, Some(true.into()), "every one to begin with");
        assert!(harness.query(Role::Label, "admin-lib").is_some() && harness.query(Role::Button, "Update 2 in Range").is_some(), "{}", harness.tree().dump());
        harness.click(Role::CheckBox, "admin");
        let started = std::time::Instant::now();
        while harness.query(Role::Label, "admin-lib").is_some() || harness.query(Role::CheckBox, "admin").is_some_and(|b| b.toggled == Some(true.into())) {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "admin's never hidden: {}", harness.tree().dump());
            harness.step();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(harness.query(Role::Label, "shop-lib").is_some() && harness.query(Role::Button, "Update 1 in Range").is_some(), "{}", harness.tree().dump());
        assert_eq!(taskproxy::shell_view::project_value(&app, REPOS_KEY).map(|(_, v)| v), Some(json!(["shop"])));
    }

    /// Checked once a day: a project with it on and never checked is looked up wherever the window is, the check kept
    /// with what was vulnerable, which is said once.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_daily_check_runs_when_due_and_says_whats_vulnerable() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("package.json"), r#"{ "dependencies": { "lodash": "^4.17.0" } }"#).unwrap();
        std::fs::write(root.join("package-lock.json"), r#"{ "packages": { "node_modules/lodash": { "version": "4.17.20" } } }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let played = taskproxy::os::play(&app);
        played.answer("https://registry.npmjs.org/lodash", 200, r#"{ "versions": { "4.17.20": {}, "4.17.21": {} } }"#);
        played.reply("https://api.osv.dev/v1/query", taskproxy::os::HttpReply { status: 200, headers: Vec::new(), body: br#"{ "vulns": [{ "id": "GHSA-1", "summary": "Prototype pollution" }] }"#.to_vec() });
        let mut page = DependenciesPage::new(app.clone(), Arc::new(|| {}));
        page.watch();
        assert!(!page.checking, "off: not checked");
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", Args::new(json!({ "id": id, "patch": { "set": { WATCH_KEY: { "on": true } } }, "screen": "test" })).unwrap()).await.unwrap();
        page.watch();
        assert!(page.checking, "due: checked");
        let started = Instant::now();
        while page.vulnerable() != 1 {
            assert!(started.elapsed() < Duration::from_secs(60), "kept: {:?}", taskproxy::shell_view::project_value(&app, WATCH_KEY));
            page.watch();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(page.alerts.len(), 1, "{:?}", page.alerts);
        page.watch();
        assert!(!page.checking, "not due again for a day");
        // A check that fails isn't tried again at once (it was, every frame)
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", Args::new(json!({ "id": id, "patch": { "set": { WATCH_KEY: { "on": true } } }, "screen": "test" })).unwrap()).await.unwrap();
        let mut failing = DependenciesPage::new(app.clone(), Arc::new(|| {}));
        failing.watch();
        assert!(failing.checking);
        failing.receive_for_test(Err(String::from("offline")));
        failing.watch();
        assert!(!failing.checking, "not tried again within the hour");
    }

    /// Checking lists the project's dependencies from the registry, and a vulnerable one's update runs once the project
    /// is trusted, which Update asks for (2026-12-12: an untrusted project's update only said to trust it).
    #[tokio::test(flavor = "multi_thread")]
    async fn dependencies_are_checked_and_one_updated() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("package.json"), r#"{ "dependencies": { "lodash": "^4.17.0" } }"#).unwrap();
        std::fs::write(root.join("package-lock.json"), r#"{ "packages": { "node_modules/lodash": { "version": "4.17.20" } } }"#).unwrap();
        git2::Repository::init(&root).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        let played = taskproxy::os::play(&app);
        played.answer("https://registry.npmjs.org/lodash", 200, r#"{ "versions": { "4.17.20": {}, "4.17.21": {} } }"#);
        played.reply("https://api.osv.dev/v1/query", taskproxy::os::HttpReply { status: 200, headers: Vec::new(), body: br#"{ "vulns": [{ "id": "GHSA-1", "summary": "Prototype pollution" }] }"#.to_vec() });
        // (PowerShell played on the same computer, keeping each script it ran)
        let ran: Arc<Mutex<Vec<String>>> = Arc::default();
        let kept = ran.clone();
        played.pwsh(move |call| {
            let file = call.arg_after("-File").map(String::from).unwrap_or_default();
            kept.lock().unwrap().push(std::fs::read_to_string(file).unwrap_or_default());
            0
        });
        let page = std::rc::Rc::new(std::cell::RefCell::new(DependenciesPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 900.0)).step();
        h.click(Role::Button, "Check Dependencies").step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "listed", &|h| h.query(Role::Button, "Update lodash in Range").is_some());
        h.get_label("1 dependencies: 1 with an update, 1 vulnerable");
        h.click(Role::Button, "Update lodash in Range").step();
        // Its release notes first (none found here), then on a branch of its own with the tests after
        until(&mut h, "notes read", &|h| h.tree().dump().contains("No release notes were found between 4.17.20 and 4.17.21."));
        // (The dialog grows in as it opens: clicked once it's in place)
        h.pass_time(1.0).steps(2);
        h.click(Role::CheckBox, "On a Branch of Its Own").step();
        h.click(Role::CheckBox, "Run the Tests After").step();
        until(&mut h, "choices kept", &|_| page.borrow().choices() == (true, true));
        h.click(Role::Button, "Update").step();
        until(&mut h, "asked to trust", &|h| h.query(Role::Button, "Trust Project").is_some());
        h.click(Role::Button, "Trust Project").step();
        until(&mut h, "updating", &|_| page.borrow().started.is_some());
        assert!(taskproxy::shell_view::open_project_trusted(&app));
        let started = Instant::now();
        while !ran.lock().unwrap().iter().any(|script| script.contains("npm install lodash@4.17.21")) {
            assert!(started.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(5));
        }
        let script = ran.lock().unwrap().iter().find(|s| s.contains("npm install lodash@4.17.21")).cloned().unwrap();
        assert!(script.contains("switch -c 'deps/lodash-4.17.21'") && script.contains("npm test"), "{script}");
        // Its result beside the row once its run ends, and the commit drafted
        until(&mut h, "result shown", &|h| h.tree().dump().contains("Updated, tests passed"));
        until(&mut h, "the commit drafted", &|_| taskproxy::shell_view::project_value(&app, "_gitCommitMessages").is_some_and(|(_, v)| v.to_string().contains("Update lodash from 4.17.20 to 4.17.21")));
    }

    /// A check is kept with the project: the page opened again (or the project, on a teammate's computer) shows it, with
    /// when it was made and nothing looked up, as the project is now; a check that can't reach a registry leaves it
    /// shown, and the file changing on disk (a pull) shows the newer one.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_last_check_is_shown_when_the_page_opens_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join("package.json"), r#"{ "dependencies": { "lodash": "^4.17.0" } }"#).unwrap();
        std::fs::write(root.join("package-lock.json"), r#"{ "packages": { "node_modules/lodash": { "version": "4.17.20" } } }"#).unwrap();
        let kept = |newest: &str| json!({ "checked": 1_700_000_000_000_i64, "dependencies": [{ "manager": "npm", "file": "package.json", "name": "lodash", "range": "^4.17.0", "current": "4.17.20", "dev": false, "inRange": "4.17.21", "newest": newest, "vulnerable": [], "notices": [] }] });
        let file = root.join(taskproxy::services::dependencies::RESULTS_FILE);
        std::fs::write(&file, kept("5.0.0").to_string()).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        // (A computer with no network: anything looked up would fail)
        let played = taskproxy::os::play(&app);
        let page = std::rc::Rc::new(std::cell::RefCell::new(DependenciesPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1400.0, 900.0)).step();
        let until = |h: &mut Harness<'_>, what: &str| {
            let started = Instant::now();
            while !h.tree().dump().contains(what) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&mut h, "1 dependencies: 1 with an update, 0 vulnerable");
        assert!(h.tree().dump().contains("Checked 11/14/2023, "), "{}", h.tree().dump());
        assert!(h.query(Role::Button, "Update lodash in Range").is_some() && h.query(Role::Button, "Check Again").is_some());
        assert!(played.sent().is_empty(), "nothing looked up");
        h.click(Role::Button, "Check Again").step();
        until(&mut h, "No package registry could be reached");
        assert!(h.query(Role::Button, "Update lodash in Range").is_some(), "still shown: {}", h.tree().dump());
        std::fs::write(&file, kept("6.0.0").to_string()).unwrap();
        taskproxy::shell_view::testing::send_event(&app, "project-files-changed", json!({ "root": path, "files": [taskproxy::services::dependencies::RESULTS_FILE] }));
        until(&mut h, "6.0.0");
    }

    /// An update started in one project says nothing in the next one opened when it ends (it said "Updated" beside a
    /// dependency of the same name there).
    #[test]
    fn an_update_ending_after_another_project_opened_says_nothing_there() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = DependenciesPage::new(app, Arc::new(|| {}));
        page.inbox.lock().unwrap().push(Incoming::Started(String::from("lodash"), false, Ok(String::from("Update: lodash"))));
        page.watch();
        assert_eq!(page.results.get("lodash"), Some(&(String::from("Updating…"), "info")));
        // (The page's project was another, and the one open now is none)
        page.project = Some(String::from("/elsewhere/first"));
        page.inbox.lock().unwrap().push(Incoming::Ended(String::from("Update: lodash"), Some(0)));
        page.watch();
        assert_eq!(page.project, None);
        assert_eq!(page.results.get("lodash"), None);
    }

    /// An update that ends well shows in its row: the version it's at now, no update it's had offered, a newer one still
    /// offered, and a vulnerability that version fixes gone; one that failed changes nothing (2026-12-09: rows kept the
    /// old version and their In Range buttons after updating).
    #[test]
    fn an_update_that_ends_well_shows_its_new_version_and_offers_it_no_more() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = DependenciesPage::new(app, Arc::new(|| {}));
        let row = |file: &str| json!({ "name": "xunit", "manager": "nuget", "file": file, "current": "4.0.1", "inRange": "4.0.2", "newest": "5.1.0", "step": "major",
            "update": "dotnet add package xunit --version 4.0.2", "updateInRange": "dotnet add package xunit --version 4.0.2",
            "vulnerable": [{ "id": "GHSA-1", "fixed": "4.0.2" }, { "id": "GHSA-2", "fixed": "4.10.0" }], "notices": [] });
        page.listed = Some(Ok(json!({ "dependencies": [row("A/A.csproj"), row("B/B.csproj")] })));
        page.targets.insert(String::from("xunit"), vec![(String::from("A/A.csproj"), String::from("4.0.2"))]);
        page.inbox.lock().unwrap().extend([Incoming::Started(String::from("xunit"), false, Ok(String::from("Update: xunit"))), Incoming::Ended(String::from("Update: xunit"), Some(0))]);
        page.watch();
        let listed = page.listed.clone().unwrap().unwrap();
        let (a, b) = (&listed["dependencies"][0], &listed["dependencies"][1]);
        assert_eq!((a["current"].as_str(), a["updateInRange"].is_null()), (Some("4.0.2"), true));
        assert!(a["update"].is_string(), "the newest still offered: {a}");
        assert_eq!(a["vulnerable"].as_array().unwrap().iter().map(|v| v["id"].as_str().unwrap()).collect::<Vec<_>>(), ["GHSA-2"]);
        assert_eq!(b["current"], "4.0.1", "the same package in another file isn't the one updated");
        // To the newest: nothing left to offer
        page.targets.insert(String::from("xunit"), vec![(String::from("B/B.csproj"), String::from("5.1.0"))]);
        page.inbox.lock().unwrap().extend([Incoming::Started(String::from("xunit"), false, Ok(String::from("Update: xunit 2"))), Incoming::Ended(String::from("Update: xunit 2"), Some(0))]);
        page.watch();
        let b = page.listed.clone().unwrap().unwrap()["dependencies"][1].clone();
        assert!(b["update"].is_null() && b["updateInRange"].is_null() && b["step"] == "", "{b}");
        // Failed: as it was
        page.targets.insert(String::from("xunit"), vec![(String::from("A/A.csproj"), String::from("5.1.0"))]);
        page.inbox.lock().unwrap().extend([Incoming::Started(String::from("xunit"), false, Ok(String::from("Update: xunit 3"))), Incoming::Ended(String::from("Update: xunit 3"), Some(1))]);
        page.watch();
        assert_eq!(page.listed.clone().unwrap().unwrap()["dependencies"][0]["current"], "4.0.2");
    }

    /// An update that couldn't start lets its version go: the next update of the same dependency, ending well, shows
    /// its row at the version that one went to (2026-12-10: it took the failed one's, and showed a version never
    /// installed).
    #[test]
    fn an_update_that_couldnt_start_leaves_the_next_ones_version() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = DependenciesPage::new(app, Arc::new(|| {}));
        page.listed = Some(Ok(json!({ "dependencies": [{ "name": "lodash", "file": "package.json", "current": "4.17.20", "inRange": "4.17.21", "newest": "5.0.0" }] })));
        page.targets.insert(String::from("lodash"), vec![(String::from("package.json"), String::from("5.0.0")), (String::from("package.json"), String::from("4.17.21"))]);
        page.inbox.lock().unwrap().extend([
            Incoming::Started(String::from("lodash"), false, Err(String::from("Not trusted."))),
            Incoming::Started(String::from("lodash"), false, Ok(String::from("Update: lodash"))),
            Incoming::Ended(String::from("Update: lodash"), Some(0)),
        ]);
        page.watch();
        assert_eq!(page.listed.clone().unwrap().unwrap()["dependencies"][0]["current"], "4.17.21");
    }

    /// An update started without its tests (Update in Range) never says its tests passed, though the dialog's Run the
    /// Tests After is on (it said what the dialog's choice was when the update started, not the update's).
    #[test]
    fn an_update_says_tests_passed_only_when_it_ran_them() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = DependenciesPage::new(app, Arc::new(|| {}));
        page.chosen = Some((false, true));
        page.inbox.lock().unwrap().extend([
            Incoming::Started(String::from("lodash"), false, Ok(String::from("Update: lodash"))),
            Incoming::Started(String::from("serde"), true, Ok(String::from("Update: serde"))),
            Incoming::Ended(String::from("Update: lodash"), Some(0)),
            Incoming::Ended(String::from("Update: serde"), Some(0)),
        ]);
        page.watch();
        assert_eq!(page.results.get("lodash"), Some(&(String::from("Updated"), "success")));
        assert_eq!(page.results.get("serde"), Some(&(String::from("Updated, tests passed"), "success")));
    }

    /// Each remote screen makes its own: dropping it removes its event listener, while the app lives on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_dependenciespage_stops_listening() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> = {
            let woken = woken.clone();
            std::sync::Arc::new(move || {
                woken.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
        };
        let woken_now = || woken.load(std::sync::atomic::Ordering::SeqCst);
        let shown = crate::dependencies::DependenciesPage::new(app.clone(), wake);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "run-changed", serde_json::json!({ "terminalId": "Update: lodash", "run": { "run": 1, "status": "Finished", "exitCode": 0 } }));
        assert!(woken_now() > before, "heard while shown");
        drop(shown);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "run-changed", serde_json::json!({ "terminalId": "Update: lodash", "run": { "run": 2, "status": "Finished", "exitCode": 0 } }));
        assert_eq!(woken_now(), before, "not heard once dropped");
    }

    /// A run that says Finished again (its output cleared, say) is acted on once; the terminal's next run is heard.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_finishing_again_is_heard_once_by_dependencies() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = DependenciesPage::new(app.clone(), Arc::new(|| {}));
        let ended = |run: u64| taskproxy::shell_view::testing::send_event(&app, "run-changed", json!({ "projectId": "p", "terminalId": "Update: lodash", "run": { "run": run, "status": "Finished", "exitCode": 1 } }));
        let heard = || page.inbox.lock().unwrap().len();
        ended(1);
        ended(1);
        assert_eq!(heard(), 1, "once for the run");
        ended(2);
        assert_eq!(heard(), 2, "the next run heard");
    }

    /// Update in Range in a protected environment asks once for every update in range (it asked about each in turn,
    /// each question replacing the last, so only the last was sent).
    #[tokio::test(flavor = "multi_thread")]
    async fn update_in_range_asks_once_for_the_whole_batch_in_a_protected_environment() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let call = |name: &'static str, args: Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, "taskproxy", name, Args::new(args).unwrap()).await.unwrap() }
        };
        call("get_project_data", json!({ "project": { "name": "Repo", "path": root.to_string_lossy() } })).await;
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        call("patch_project_data", json!({ "id": id, "patch": { "set": { "_environments": [{ "name": "prod", "protected": true }] } }, "screen": "test" })).await;
        let mut page = DependenciesPage::new(app, Arc::new(|| {}));
        let in_range = [json!({ "file": "package.json", "name": "lodash", "inRange": "4.17.21" }), json!({ "file": "package.json", "name": "react", "inRange": "18.3.1" })];
        page.update_in_range(&in_range);
        let (batch, _) = page.confirm.pending.clone().expect("asked first");
        let names: Vec<&str> = batch.iter().filter_map(|b| b["name"].as_str()).collect();
        assert_eq!(names, ["lodash", "react"]);
    }
}
