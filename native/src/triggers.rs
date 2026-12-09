//! A project's Triggers page (`/triggers`): its scripts that run on their own (`.taskproxy/triggers.json`, see
//! `taskproxy::services::triggers`), each with when it runs, a switch turning it on for this computer, its last run
//! and what started it, Edit and Run Now; a switch pausing them all; an alert when a trigger's run fails; and adding,
//! editing and deleting them (asked first) in a dialog of choices (`triggers_edit.rs`).

#[path = "triggers_edit.rs"]
mod edit;

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::triggers::{ON_KEY, PAUSED_KEY, TRIGGERS_FILE, Trigger, Triggers};

enum Incoming {
    Status(String, Result<Value, String>),
    Changed,
    Note(String, &'static str),
    /// A trigger's run failed: its terminal and exit code.
    Failed(String, i64),
    /// The project's agents, for the dialog: (id, name).
    Agents(Vec<(String, String)>),
    /// The log searches the dialog offers.
    Searches(Vec<String>),
    /// The triggers saved.
    Saved(Result<(), String>),
}

/// When a trigger runs, as people say it.
pub fn when_text(t: &Value) -> String {
    let mut parts = Vec::new();
    if t["open"] == true {
        parts.push(String::from("when the project opens"));
    }
    if let Some(s) = t["schedule"].as_object() {
        let days = if s.get("weekdays") == Some(&Value::Bool(true)) { "each weekday" } else { "each day" };
        if let Some(at) = s.get("at").and_then(Value::as_str).filter(|a| !a.is_empty()) {
            parts.push(format!("{days} at {at}"));
        }
        if let Some(every) = s.get("every").and_then(Value::as_u64) {
            parts.push(format!("every {every} minute{}", if every == 1 { "" } else { "s" }));
        }
    }
    if let Some(files) = t["files"].as_str().filter(|f| !f.is_empty()) {
        parts.push(format!("when {files} changes"));
    }
    let git: Vec<&str> = t["git"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !git.is_empty() {
        let changed = t["changed"].as_str().filter(|c| !c.is_empty()).map(|c| format!(" changing {c}")).unwrap_or_default();
        parts.push(format!("after a {}{changed}", git.join(" or ")));
    }
    if let Some(p) = t["pipeline"].as_str().filter(|p| !p.trim().is_empty()) {
        parts.push(match p.trim() {
            "any" => String::from("when a pipeline finishes"),
            other => format!("when a pipeline has {other}"),
        });
    }
    if let Some(logs) = t["logs"].as_str().filter(|l| !l.trim().is_empty()) {
        parts.push(format!("when the logs get an entry matching {logs}"));
    }
    if let Some(search) = t["tickets"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        let whose = if t["ticketsEveryone"] == true { "" } else { " of yours" };
        parts.push(if search == "*" { format!("for each new ticket{whose}") } else { format!("for each new ticket{whose} matching {search}") });
    }
    parts.join(", ")
}

pub struct TriggersPage {
    /// The AI Guide's proposal, reviewed before it's saved.
    pub guide: crate::ai_guide::Review,
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    project: Option<String>,
    pub status: Option<Result<Value, String>>,
    pub note: Option<(String, &'static str)>,
    pub open_file: Option<String>,
    /// A trigger's terminal to show in Terminals, for the shell.
    pub show: Option<String>,
    /// Failed runs said, for the shell's alerts.
    pub alerts: Vec<(String, String)>,
    /// Run Now waiting for the protected environment's question: the trigger's id and name.
    pub confirm: crate::protect::Confirm<(String, String)>,
    /// The trigger edited in the dialog, and what it chooses from.
    pub editing: Option<edit::Editing>,
    form: Option<edit::Form>,
    confirm_delete: Option<usize>,
}

impl TriggersPage {
    /// Runs a trigger now (`confirmed` once asked in a protected environment), Terminals showing its run.
    fn run_now(&mut self, id: &str, name: &str, confirmed: bool) {
        self.call("trigger_run", json!({ "id": id, "confirmed": confirmed }), |r| match r {
            Ok(_) => Incoming::Changed,
            Err(err) => Incoming::Note(err, "danger"),
        });
        self.show = Some(format!("Trigger: {name}"));
    }

    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> TriggersPage {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                let item = match event {
                    "triggers-changed" => Some(Incoming::Changed),
                    "run-changed"
                        if payload["terminalId"].as_str().is_some_and(|t| t.starts_with("Trigger: "))
                            && payload["run"]["status"] == "Finished"
                            && payload["run"]["exitCode"].as_i64().is_some_and(|c| c != 0) =>
                    {
                        Some(Incoming::Failed(payload["terminalId"].as_str().unwrap_or_default().to_string(), payload["run"]["exitCode"].as_i64().unwrap_or(1)))
                    }
                    _ => None,
                };
                if let Some(item) = item
                    && let Ok(mut inbox) = inbox.lock()
                {
                    inbox.push(item);
                    wake();
                }
            });
        }
        let guide = crate::ai_guide::Review::new(app.clone(), wake.clone());
        TriggersPage { guide, app, wake, inbox, project: None, status: None, note: None, open_file: None, show: None, alerts: Vec::new(), confirm: crate::protect::Confirm::default(), editing: None, form: None, confirm_delete: None }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        crate::ui::spawn_command(name.starts_with("patch_"), async move {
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

    fn read(&self) {
        let Some(project) = self.project.clone() else { return };
        self.call("triggers_status", json!({}), move |r| Incoming::Status(project, r));
    }

    /// Every frame, wherever the window is: failed runs reach the alerts.
    pub fn watch(&mut self) {
        self.receive();
    }

    fn load(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project == self.project {
            return;
        }
        self.project = project;
        self.status = None;
        self.editing = None;
        self.form = None;
        self.read();
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        let mut again = false;
        for item in items {
            match item {
                Incoming::Status(project, result) => {
                    if self.project.as_deref() == Some(project.as_str()) {
                        self.status = Some(result);
                    }
                }
                Incoming::Changed => again = true,
                Incoming::Note(text, variant) if !text.is_empty() => self.note = Some((text, variant)),
                Incoming::Note(..) => {}
                Incoming::Failed(terminal, code) => self.alerts.push((format!("{terminal} failed (exit code {code}). Its output is in Terminals."), String::from("danger"))),
                Incoming::Agents(agents) => {
                    if let Some(form) = self.form.as_mut() {
                        form.agents = Some(agents);
                    }
                }
                Incoming::Searches(searches) => {
                    if let Some(form) = self.form.as_mut() {
                        form.searches = Some(searches);
                    }
                }
                Incoming::Saved(Ok(())) => {
                    self.note = Some((String::from("Triggers saved."), "success"));
                    again = true;
                }
                Incoming::Saved(Err(err)) => self.note = Some((format!("The triggers couldn't be saved: {err}"), "danger")),
            }
        }
        if again && self.project.is_some() {
            self.read();
        }
    }

    /// Turns trigger `id` on or off for this computer.
    fn switch(&mut self, id: &str, on: bool) {
        let Some((project, now)) = taskproxy::shell_view::project_value(&self.app, ON_KEY) else { return };
        let mut list: Vec<String> = serde_json::from_value(now).unwrap_or_default();
        list.retain(|i| i != id);
        if on {
            list.push(id.to_string());
        }
        self.call("patch_project_data", json!({ "id": project, "patch": { "set": { ON_KEY: list } }, "screen": "native-triggers" }), |r| match r {
            Ok(_) => Incoming::Changed,
            Err(err) => Incoming::Note(err, "danger"),
        });
    }

    /// Saves the project's triggers as `triggers`.
    fn save(&mut self, triggers: Vec<Trigger>) {
        self.call("triggers_save", json!({ "triggers": Triggers { triggers } }), |r| Incoming::Saved(r.map(|_| ())));
    }

    /// Opens the triggers' file in Files.
    fn open_in_files(&mut self) {
        crate::files::open_in_files(&self.app, TRIGGERS_FILE);
        self.open_file = Some(TRIGGERS_FILE.to_string());
    }

    /// The AI Guide's guided actions here, while a project is open.
    pub fn guide_actions(&self) -> Vec<crate::ai_guide::GuideAction> {
        crate::ai_guide::actions_of(&self.app, &[&crate::ai_guide::TRIGGERS])
    }

    /// Runs one of `guide_actions` by its id.
    pub fn guide_run(&mut self, id: &str) {
        if id == crate::ai_guide::TRIGGERS.id {
            self.guide.start(&crate::ai_guide::TRIGGERS);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load();
        self.receive();
        if let Some((id, name)) = self.confirm.ui(ui, "run this trigger") {
            self.run_now(&id, &name, true);
        }
        let status = match &self.status {
            Some(Ok(status)) if self.project.is_some() => Some(status.clone()),
            _ => None,
        };
        // Its file, when there is one, then Add Trigger
        let root = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        let has_file = status.is_some() && std::path::Path::new(&root).join(TRIGGERS_FILE).is_file();
        let mut actions = Vec::new();
        if has_file {
            actions.push(crate::widgets::Action::icon("Open triggers.json", "file", "secondary"));
        }
        if status.is_some() {
            actions.push(crate::widgets::Action::icon("Add Trigger", "plus", "success"));
        }
        let pressed = crate::layout::screen_header(ui, "Triggers", Some("The project's scripts, agents and commands that run on their own: on a schedule, on git events, files changing, log entries, pipelines and tickets."), &actions);
        if has_file && pressed[0].clicked() {
            self.open_in_files();
        }
        if pressed.last().is_some_and(|p| p.clicked()) {
            self.open_editor(None, &Trigger::default());
        }
        if self.project.is_none() {
            ui.wrapped_label("Open a project to see its triggers.");
            return;
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        // The AI Guide's proposal, and the list read again once what was chosen is saved
        if self.guide.ui(ui) {
            self.read();
        }
        let status = match (&self.status, status) {
            (_, Some(status)) => status,
            (Some(Err(err)), _) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            _ => {
                ui.weak("Reading the project's triggers…");
                return;
            }
        };
        let triggers = status["triggers"].as_array().cloned().unwrap_or_default();
        let listed: Vec<Trigger> = serde_json::from_value(status["triggers"].clone()).unwrap_or_default();
        self.editor_ui(ui, &listed);
        self.delete_ui(ui, &listed);
        let on: Vec<String> = serde_json::from_value(status["on"].clone()).unwrap_or_default();
        crate::layout::toolbar(
            ui,
            |ui| {
                let mut paused = status["paused"] == true;
                if ui.toggle(&mut paused, "Pause every trigger").changed() {
                    self.call("patch_app_data", json!({ "patch": { "set": { PAUSED_KEY: paused } }, "screen": "native-triggers" }), |r| match r {
                        Ok(_) => Incoming::Changed,
                        Err(err) => Incoming::Note(err, "danger"),
                    });
                }
            },
            &[],
        );
        if !taskproxy::shell_view::open_project_trusted(&self.app) {
            crate::widgets::alert(ui, "Triggers run only in a trusted project: run one of its scripts to trust it.", "warning", false);
        }
        if triggers.is_empty() {
            let what = format!("A trigger runs one of the project's scripts, an agent or a command on its own: on a schedule, when files change, after a pull, checkout or commit (only when certain files changed, if you like), when the indexed logs get an entry matching a search, when a pipeline finishes, for new tickets, or when the project opens. They're saved in {TRIGGERS_FILE}, and each computer turns on the ones it runs here, so a teammate's never run unasked.");
            if crate::layout::empty_state(ui, "No triggers yet", &what, Some(crate::widgets::Action::icon("Add Trigger", "plus", "success"))) {
                self.open_editor(None, &Trigger::default());
            }
            return;
        }
        let mut act: Option<(&str, usize)> = None;
        let mut switched: Option<(String, bool)> = None;
        ui.scroll_area("triggers", f32::INFINITY, |ui| {
            for (at, t) in triggers.iter().enumerate() {
                let id = t["id"].as_str().unwrap_or_default().to_string();
                let name = t["name"].as_str().unwrap_or_default().to_string();
                if at > 0 {
                    ui.add_space(crate::layout::ROW_GAP);
                }
                ui.push_id(("trigger", &id), |ui| {
                    crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, None, |ui| {
                        crate::widgets::strong(ui, &name);
                        let when = when_text(t);
                        let mut chars = when.chars();
                        ui.weak(&chars.next().map(|c| c.to_uppercase().chain(chars).collect::<String>()).unwrap_or_else(|| String::from("By hand only")));
                        if let Some(last) = status["last"][id.as_str()].as_object() {
                            ui.small(&format!("Last run {}, started by {}.", last.get("at").and_then(Value::as_str).unwrap_or_default(), last.get("why").and_then(Value::as_str).unwrap_or_default()));
                        }
                        // On here at the left; Edit (where Delete is), then Run Now at the right
                        let (here, pressed) = crate::widgets::action_row(
                            ui,
                            |ui| {
                                let mut here = on.contains(&id);
                                let r = ui.toggle(&mut here, "On here");
                                ui.access(&r, fabric_ui::Role::Switch, &format!("Run {name} on this computer"));
                                ui.tooltip(&r, "Whether it runs on its own on this computer.");
                                r.changed().then_some(here)
                            },
                            &[crate::widgets::Action::icon("Edit", "pencil", "secondary"), crate::widgets::Action::icon("Run Now", "play", "primary")],
                        );
                        ui.access(&pressed[0], fabric_ui::Role::Button, &format!("Edit {name}"));
                        ui.access(&pressed[1], fabric_ui::Role::Button, &format!("Run {name} Now"));
                        if let Some(here) = here {
                            switched = Some((id.clone(), here));
                        }
                        if pressed[0].clicked() {
                            act = Some(("edit", at));
                        }
                        if pressed[1].clicked() {
                            act = Some(("run", at));
                        }
                    });
                });
            }
        });
        if let Some((id, here)) = switched {
            self.switch(&id, here);
        }
        match act {
            Some(("edit", at)) => {
                if let Some(found) = listed.get(at) {
                    self.open_editor(Some(at), found);
                }
            }
            Some((_, at)) => {
                let (id, name) = (triggers[at]["id"].as_str().unwrap_or_default().to_string(), triggers[at]["name"].as_str().unwrap_or_default().to_string());
                if let Some((id, name)) = self.confirm.check(&self.app, (id, name)) {
                    self.run_now(&id, &name, false);
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use std::time::{Duration, Instant};

    #[test]
    fn when_a_trigger_runs_reads_as_people_say_it() {
        assert_eq!(when_text(&json!({ "schedule": { "at": "08:30", "weekdays": true } })), "each weekday at 08:30");
        assert_eq!(when_text(&json!({ "git": ["pull", "checkout"], "changed": "package-lock.json" })), "after a pull or checkout changing package-lock.json");
        assert_eq!(when_text(&json!({ "open": true, "files": "src/**/*.scss" })), "when the project opens, when src/**/*.scss changes");
        assert_eq!(when_text(&json!({ "schedule": { "every": 1 } })), "every 1 minute");
        assert_eq!(when_text(&json!({ "logs": "level:error" })), "when the logs get an entry matching level:error");
        assert_eq!(when_text(&json!({ "pipeline": "failed" })), "when a pipeline has failed");
        assert_eq!(when_text(&json!({ "pipeline": "any" })), "when a pipeline finishes");
        assert_eq!(when_text(&json!({ "tickets": "*", "ticketsEveryone": true })), "for each new ticket");
        assert_eq!(when_text(&json!({ "tickets": "login" })), "for each new ticket of yours matching login");
    }

    /// A trigger is turned on for this computer with its switch (kept in the project's values here), and every
    /// trigger paused with one.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_trigger_is_turned_on_here_and_all_paused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(TRIGGERS_FILE), r#"{ "triggers": [{ "id": "deps", "name": "Packages", "run": "npm ci", "git": ["pull"] }] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(TriggersPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 900.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(10), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&mut h, "listed", &|h| h.query(Role::Switch, "Run Packages on this computer").is_some());
        h.get_label("After a pull");
        h.click(Role::Switch, "Run Packages on this computer").step();
        until(&mut h, "on here", &|_| taskproxy::shell_view::project_value(&app, ON_KEY).is_some_and(|(_, v)| v == json!(["deps"])));
        h.click(Role::Switch, "Pause every trigger").step();
        until(&mut h, "paused", &|_| taskproxy::shell_view::app_value(&app, PAUSED_KEY) == true);
    }

    /// A trigger is added in its dialog from choices: a script picked from the project's .ps1 files (naming it), a
    /// time of day, and a folder whose files changing run it; saved to the project, then edited to run an agent, and
    /// deleted from its Edit dialog after asking.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_trigger_is_added_and_edited_from_choices() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        for file in ["scripts/Build.ps1", "src/styles/site.scss", ".taskproxy/agents/triage.json"] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        }
        std::fs::write(root.join("scripts/Build.ps1"), "Write-Host built").unwrap();
        std::fs::write(root.join("src/styles/site.scss"), "a {}").unwrap();
        std::fs::write(root.join(".taskproxy/agents/triage.json"), r#"{ "name": "Triage", "instructions": "Look.", "tools": [] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(TriggersPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1400.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(10), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        // Clicks again while it hasn't done what it's for: the dialog's lists (scripts, folders, agents) arrive off the
        // window's thread, and one arriving between the frame read and the click moves what's under it (2026-12-09)
        let click_until = |h: &mut Harness<'_>, role: Role, label: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(10), "{label}: {}", h.tree().dump());
                if h.query(role, label).is_some() {
                    h.click(role, label);
                }
                h.steps(2);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&mut h, "read", &|h| h.query(Role::Button, "Add Trigger").is_some());
        h.click(Role::Button, "Add Trigger").step();
        h.pass_time(1.0).steps(2);
        until(&mut h, "the project's scripts", &|h| h.query(Role::Button, "scripts/Build.ps1").is_some());
        click_until(&mut h, Role::Button, "scripts/Build.ps1", &|_| page.borrow().editing.as_ref().unwrap().trigger.name == "Build");
        h.click(Role::ComboBox, "Each day at").steps(2);
        h.click(Role::ListBoxOption, "08:30").steps(2);
        until(&mut h, "the project's folders", &|h| h.query(Role::Button, "src").is_some());
        h.click(Role::Button, "src").step();
        until(&mut h, "src's folders", &|h| h.query(Role::Button, "Choose src/styles").is_some());
        click_until(&mut h, Role::Button, "Choose src/styles", &|_| page.borrow().editing.as_ref().unwrap().trigger.files == "src/styles/**");
        click_until(&mut h, Role::Button, "Save Trigger", &|h| h.query(Role::Dialog, "Add Trigger").is_none());
        until(&mut h, "saved", &|h| h.query(Role::Button, "Edit Build").is_some());
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(root.join(TRIGGERS_FILE)).unwrap()).unwrap();
        assert_eq!(saved["triggers"][0], json!({ "id": "build", "name": "Build", "run": "scripts/Build.ps1", "schedule": { "at": "08:30" }, "files": "src/styles/**" }));
        // Edited to run one of the project's agents instead
        h.click(Role::Button, "Edit Build").step();
        h.pass_time(1.0).steps(2);
        click_until(&mut h, Role::RadioButton, "An agent", &|h| h.query(Role::ComboBox, "Agent").is_some());
        click_until(&mut h, Role::Button, "Save Trigger", &|h| h.query(Role::Dialog, "Edit Trigger").is_none());
        let started = Instant::now();
        loop {
            let saved: Value = serde_json::from_str(&std::fs::read_to_string(root.join(TRIGGERS_FILE)).unwrap()).unwrap();
            if saved["triggers"][0]["agent"] == "triage" {
                assert!(saved["triggers"][0].get("run").is_none(), "{saved}");
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "{saved}");
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        // Deleted from its Edit dialog, asked first, leaving what triggers are for
        until(&mut h, "read again", &|h| h.query(Role::Button, "Edit Build").is_some() && h.query(Role::Dialog, "Edit Trigger").is_none());
        h.click(Role::Button, "Edit Build").step();
        h.pass_time(1.0).steps(2);
        click_until(&mut h, Role::Button, "Delete Trigger", &|_| page.borrow().editing.is_none());
        h.pass_time(1.0).steps(2);
        h.get(Role::AlertDialog, "Delete Trigger");
        h.click(Role::Button, "Delete").step();
        until(&mut h, "deleted", &|h| h.query(Role::Label, "No triggers yet").is_some());
    }

    /// The AI Guide's Suggest Triggers: the project's files go to the played model, its proposal shows in a dialog with what's
    /// new checked; one unchecked, Apply saves only the rest, and the screen reads its list again.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_ai_guide_proposes_triggers_and_saves_only_those_checked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("package-lock.json"), "{}").unwrap();
        let (app, sent) = crate::ai_guide::tests::played(dir.path(), &root, r#"[{ "name": "Install packages", "run": "npm ci", "git": ["pull"], "changed": "package-lock.json" }, { "name": "Styles", "run": "npm run styles", "files": "src/**/*.scss" }]"#).await;
        let page = std::rc::Rc::new(std::cell::RefCell::new(TriggersPage::new(app.clone(), std::sync::Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(fabric_ui::vec2(1100.0, 1200.0)).step();
        assert_eq!(page.borrow().guide_actions().iter().map(|a| a.0).collect::<Vec<_>>(), vec![crate::ai_guide::TRIGGERS.id]);
        page.borrow_mut().guide_run(crate::ai_guide::TRIGGERS.id);
        h.step();
        let saved = crate::ai_guide::tests::review_flow(&mut h, &crate::ai_guide::TRIGGERS, "Styles", &root.join(TRIGGERS_FILE), &|v| v["triggers"].as_array().is_some_and(|l| !l.is_empty()));
        assert_eq!(saved, json!({ "triggers": [{ "id": "install-packages", "name": "Install packages", "run": "npm ci", "git": ["pull"], "changed": "package-lock.json" }] }));
        assert!(sent.lock().unwrap().contains("- package-lock.json"), "{}", sent.lock().unwrap());
        crate::ai_guide::tests::until(&mut h, "said and read again", &|h| h.query(fabric_ui::Role::Label, crate::ai_guide::TRIGGERS.saved).is_some() && h.query(fabric_ui::Role::Dialog, crate::ai_guide::TRIGGERS.title).is_none());
    }
}
