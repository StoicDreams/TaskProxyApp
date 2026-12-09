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

enum Incoming {
    Listed(String, Result<Value, String>),
    Started(String, Result<String, String>),
    Notes(String, Result<Value, String>),
    /// An update's run ended: its terminal and exit code.
    Ended(String, Option<i64>),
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
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    project: Option<String>,
    pub listed: Option<Result<Value, String>>,
    pub checking: bool,
    pub showing: usize,
    pub manager: usize,
    pub note: Option<(String, &'static str)>,
    /// An update started, for the shell to show in Terminals.
    pub started: Option<String>,
    /// What the daily check found vulnerable, for the shell's alerts.
    pub alerts: Vec<(String, String)>,
    /// An update waiting for the protected environment's question.
    pub confirm: crate::protect::Confirm<Value>,
    /// When the daily check was last started here (ms): one that failed, or whose time hasn't been kept yet, isn't
    /// started again until `RETRY_MS` has gone by.
    tried: Option<i64>,
    /// An update waiting for its notes and the choice to go on.
    pub pending: Option<Pending>,
    /// Each update started: its dependency's name by terminal, and what its run said once ended, by name.
    updating: std::collections::HashMap<String, (String, bool)>,
    pub results: std::collections::HashMap<String, (String, &'static str)>,
    /// The update choices as last chosen here, until the project's values have them (two quick clicks read the values
    /// before the first was kept, and lost it).
    chosen: Option<(bool, bool)>,
}

/// How long a daily check that failed waits before it's tried again.
const RETRY_MS: i64 = 60 * 60 * 1000;

const MANAGERS: [(&str, &str); 5] = [("", "Every manager"), ("npm", "npm"), ("cargo", "Cargo"), ("nuget", "NuGet"), ("pip", "pip")];

impl DependenciesPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> DependenciesPage {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        {
            // An update's run ending says how it went beside its row
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                if event == "run-changed"
                    && let Some(terminal) = payload["terminalId"].as_str().filter(|t| t.starts_with("Update: "))
                    && payload["run"]["status"] == "Finished"
                    && let Ok(mut inbox) = inbox.lock()
                {
                    inbox.push(Incoming::Ended(terminal.to_string(), payload["run"]["exitCode"].as_i64()));
                    wake();
                }
            });
        }
        DependenciesPage { app, wake, inbox, project: None, listed: None, checking: false, showing: 0, manager: 0, note: None, started: None, alerts: Vec::new(), tried: None, confirm: crate::protect::Confirm::default(), pending: None, updating: Default::default(), results: Default::default(), chosen: None }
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
        let app = self.app.clone();
        taskproxy::app::spawn_ordered(async move {
            if let Ok(args) = Args::new(json!({ "id": id, "patch": { "set": { CHOICES_KEY: { "branch": branch, "test": test } } }, "screen": "native-dependencies" })) {
                let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await;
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
            self.call("open_url", json!({ "url": url }), |r| Incoming::Started(String::new(), r.map(|_| String::new())));
        }
        if go {
            self.update_with(&pending.dependency, &pending.to, branch, test);
        } else if open && !cancel {
            self.pending = Some(pending);
        }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        crate::ui::spawn_command(false, async move {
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
        self.call("dependencies_list", json!({}), move |r| Incoming::Listed(project, r));
    }

    /// Updates a dependency to version `to` (the services make its command), asking first in a protected environment.
    fn update(&mut self, d: &Value, to: &str) {
        self.update_with(d, to, false, false);
    }

    fn update_with(&mut self, d: &Value, to: &str, branch: bool, test: bool) {
        let args = json!({ "file": d["file"], "name": d["name"], "version": to, "branch": branch, "test": test });
        if let Some(args) = self.confirm.check(&self.app, args) {
            self.send_update(args, false);
        }
    }

    fn send_update(&mut self, mut args: Value, confirmed: bool) {
        args["confirmed"] = json!(confirmed);
        let name = args["name"].as_str().unwrap_or_default().to_string();
        self.call("dependency_update", args, move |r| Incoming::Started(name, r.map(|v| v.as_str().unwrap_or_default().to_string())));
    }

    /// The daily check's settings for the open project (none: off).
    fn watching(&self) -> Option<(String, Value)> {
        taskproxy::shell_view::project_value(&self.app, WATCH_KEY)
    }

    /// Keeps the daily check's settings.
    fn keep_watch(&self, id: &str, watch: Value) {
        let (app, id) = (self.app.clone(), id.to_string());
        taskproxy::app::spawn_ordered(async move {
            if let Ok(args) = Args::new(json!({ "id": id, "patch": { "set": { WATCH_KEY: watch } }, "screen": "native-dependencies" })) {
                let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await;
            }
        });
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
            self.tried = None;
            self.pending = None;
            self.results.clear();
            self.chosen = None;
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
                        self.listed = Some(result);
                    }
                }
                // (Read More's answer: nothing to show)
                Incoming::Started(name, Ok(_)) if name.is_empty() => {}
                Incoming::Started(name, Ok(terminal)) => {
                    let tested = self.choices().1;
                    self.results.insert(name.clone(), (String::from("Updating…"), "info"));
                    self.updating.insert(terminal.clone(), (name, tested));
                    self.started = Some(terminal);
                }
                Incoming::Started(_, Err(err)) => self.note = Some((err, "danger")),
                Incoming::Notes(name, notes) => {
                    if let Some(pending) = self.pending.as_mut().filter(|p| p.dependency["name"] == name.as_str()) {
                        pending.notes = Some(notes);
                    }
                }
                Incoming::Ended(terminal, code) => {
                    if let Some((name, tested)) = self.updating.remove(&terminal) {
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
        if let Some(args) = self.confirm.ui(ui, "update this dependency") {
            self.send_update(args, true);
        }
        self.pending_ui(ui);
        const WHAT: &str = "The project's npm, Cargo, NuGet and pip dependencies, with newer versions and security notices.";
        if self.project.is_none() {
            crate::layout::screen_header(ui, "Dependencies", Some(WHAT), &[]);
            ui.wrapped_label("Open a project to see its dependencies.");
            return;
        }
        let rows: Vec<Value> = self.listed.as_ref().and_then(|l| l.as_ref().ok()).and_then(|l| l["dependencies"].as_array().cloned()).unwrap_or_default();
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
            for d in &in_range {
                self.update(d, d["inRange"].as_str().unwrap_or_default());
            }
        }
        if pressed.last().is_some_and(|p| p.clicked()) && !self.checking {
            self.check();
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        // The daily check, then what shows
        crate::layout::toolbar(
            ui,
            |ui| {
                // (Once a day, wherever the window is; it asks the registries, so it's chosen per project)
                let (id, watch) = self.watching().unwrap_or_default();
                let mut on = watch["on"] == true;
                if !id.is_empty() && ui.toggle(&mut on, "Check Once a Day").changed() {
                    let mut watch = if watch.is_object() { watch } else { json!({}) };
                    watch["on"] = json!(on);
                    self.keep_watch(&id, watch);
                }
            },
            &[],
        );
        match &self.listed {
            None if self.checking => {
                ui.weak("Looking every dependency up in its registry…");
                return;
            }
            None => {
                crate::layout::empty_state(ui, "Not checked yet", "Check Dependencies lists every npm, Cargo, NuGet and pip dependency of the project, with the newest versions in their registries and any security notice against the version used. It asks each registry and osv.dev about the packages named, from this computer.", None);
                return;
            }
            Some(Err(err)) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            Some(Ok(_)) => {}
        }
        let chips: Vec<crate::layout::Chip> = SHOWING.iter().enumerate().map(|(i, n)| crate::layout::Chip::new(n, i == self.showing)).collect();
        if let (Some(at), _) = crate::layout::chip_toggles(ui, Some("Show"), &chips, |_| {}) {
            self.showing = at;
        }
        let chips: Vec<crate::layout::Chip> = MANAGERS.iter().enumerate().map(|(i, (_, n))| crate::layout::Chip::new(n, i == self.manager)).collect();
        if let (Some(at), _) = crate::layout::chip_toggles(ui, Some("Manager"), &chips, |_| {}) {
            self.manager = at;
        }
        let vulnerable = rows.iter().filter(|d| d["vulnerable"].as_array().is_some_and(|v| !v.is_empty())).count();
        let outdated = rows.iter().filter(|d| d["update"].is_string()).count();
        ui.add_space(crate::layout::ROW_GAP);
        ui.weak(&format!("{} dependencies: {outdated} with an update, {vulnerable} vulnerable", rows.len()));
        let manager = MANAGERS[self.manager.min(MANAGERS.len() - 1)].0;
        let shown_rows: Vec<Value> = rows.iter().filter(|d| shown(d, self.showing, manager)).cloned().collect();
        if shown_rows.is_empty() {
            ui.weak(if rows.is_empty() { "The project has no npm, Cargo, NuGet or pip dependencies." } else { "No dependencies match the toggles." });
            return;
        }
        self.table_ui(ui, &shown_rows);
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
        let results = &self.results;
        ui.table("dependencies", fabric_ui::widgets::ListOptions::new("Dependencies", rows.len()).height(height).not_selectable(), &columns, &mut sort, &mut selection, |ui, cell| {
            let Some(d) = rows.get(cell.row) else { return };
            let name = d["name"].as_str().unwrap_or_default();
            match cell.column {
                0 => {
                    crate::terminals::bold_label(ui, name);
                }
                1 => {
                    ui.weak(&format!("{} · {}{}", d["manager"].as_str().unwrap_or_default(), d["file"].as_str().unwrap_or_default(), if d["dev"] == true { " · dev" } else { "" }));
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
                        .collect();
                    ui.horizontal(|ui| {
                        crate::widgets::badges_fitted(ui, &notices);
                    });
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
    }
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

    /// A row's notices and its newest version's step stay in their cells (2026-12-08: four notices ran past the
    /// Notices column, and "major" was cut by the Last Update column): as many notices as fit, then "+N" for the rest.
    #[test]
    fn a_rows_notices_and_step_stay_in_their_cells() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(DependenciesPage::new(app, Arc::new(|| {}))));
        let vulnerable: Vec<Value> = (0..4).map(|n| json!({ "id": format!("RUSTSEC-2026-00{n}{n}"), "summary": "Bad" })).collect();
        let rows = vec![json!({ "name": "git2", "manager": "cargo", "file": "native/Cargo.toml", "current": "0.19.0", "inRange": "0.19.0", "range": "0.19", "newest": "0.21.0", "step": "major", "vulnerable": vulnerable })];
        let drawn = page.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().table_ui(ui, &rows));
        harness.set_size(vec2(1400.0, 400.0)).steps(2);
        let header = |name: &str| harness.all(Role::ColumnHeader).into_iter().find(|h| h.label.starts_with(name)).map(|h| h.rect).unwrap_or_else(|| panic!("{name}"));
        let (notices, last) = (header("Notices"), header("Last Update"));
        let step = harness.get_label("major").rect;
        assert!(step.max.x <= notices.min.x, "major in Newest: {step:?} {notices:?}");
        let shown: Vec<Rect> = harness.all(Role::Label).into_iter().filter(|l| l.label.starts_with("RUSTSEC")).map(|l| l.rect).collect();
        assert!(!shown.is_empty() && shown.len() < 4, "{shown:?}");
        assert!(shown.iter().all(|r| r.max.x <= last.min.x), "in Notices: {shown:?} {last:?}");
        let more = harness.all(Role::Label).into_iter().find(|l| l.label.contains("more: RUSTSEC")).expect("+N for the rest");
        assert!(more.rect.max.x <= last.min.x, "{more:?}");
    }

    #[test]
    fn rows_are_filtered_by_what_they_need_and_their_manager() {
        let lodash = json!({ "manager": "npm", "update": "npm install lodash@4.17.21", "step": "major", "vulnerable": [{ "id": "GHSA-1" }] });
        let serde = json!({ "manager": "cargo", "update": null, "step": "", "vulnerable": [] });
        assert!(shown(&lodash, 1, "") && shown(&lodash, 2, "") && shown(&lodash, 3, "npm"));
        assert!(!shown(&serde, 1, "") && !shown(&serde, 2, "") && shown(&serde, 0, "cargo") && !shown(&serde, 0, "npm"));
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
            assert!(started.elapsed() < Duration::from_secs(10), "kept: {:?}", taskproxy::shell_view::project_value(&app, WATCH_KEY));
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

    /// Checking lists the project's dependencies from the registry, and a vulnerable one's update runs in a trusted
    /// project.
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
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" })).unwrap()).await.unwrap();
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
                assert!(started.elapsed() < Duration::from_secs(10), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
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
        until(&mut h, "updating", &|_| page.borrow().started.is_some());
        let started = Instant::now();
        while !ran.lock().unwrap().iter().any(|script| script.contains("npm install lodash@4.17.21")) {
            assert!(started.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        let script = ran.lock().unwrap().iter().find(|s| s.contains("npm install lodash@4.17.21")).cloned().unwrap();
        assert!(script.contains("switch -c 'deps/lodash-4.17.21'") && script.contains("npm test"), "{script}");
        // Its result beside the row once its run ends, and the commit drafted
        until(&mut h, "result shown", &|h| h.tree().dump().contains("Updated, tests passed"));
        until(&mut h, "the commit drafted", &|_| taskproxy::shell_view::project_value(&app, "_gitCommitMessages").is_some_and(|(_, v)| v.to_string().contains("Update lodash from 4.17.20 to 4.17.21")));
    }
}
