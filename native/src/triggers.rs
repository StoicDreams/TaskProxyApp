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
    /// The status read for a project, and whether its triggers' file is there, for the read it answers (by its number).
    Status(u64, String, Result<Value, String>, bool),
    Changed,
    /// Run Now refused as the project isn't trusted: the trigger's id and name and whether it was confirmed, to run
    /// again once it is, and why.
    Refused((String, String, bool), String),
    /// A trigger's run failed: its terminal and exit code.
    Failed(String, i64),
    /// A trigger started a run on its own: its terminal, and the project a favorite ran in.
    Started(String, Option<String>),
    /// A trigger didn't run (a protected environment, a project that isn't trusted…): what the services said.
    NotRun(String),
    /// Run Now started: the terminal its run shows in (None for an agent's job).
    Ran(Option<String>),
    /// Run Now refused in a protected environment the services found (another project's, a favorite's): the project
    /// it was asked in, the trigger's id and name, and the environment.
    Protected(Option<String>, (String, String), String),
    /// A change to On here saved (which one, `TriggersPage::on_asked`), or why not.
    OnSaved(u64, Result<(), String>),
    /// Pause every trigger saved (which change, `TriggersPage::paused_set`), or why not.
    PausedSaved(u64, Result<(), String>),
    /// The project's agents, for the dialog: (id, name).
    Agents(Vec<(String, String)>),
    /// The log searches the dialog offers.
    Searches(Vec<String>),
    /// The triggers saved (the file's new hash), or why not.
    Saved(Option<String>, Result<String, String>),
}

/// When a trigger runs, as people say it.
pub fn when_text(t: &Value) -> String {
    let mut parts = Vec::new();
    if t["appOpen"] == true {
        parts.push(String::from("when Task Proxy opens"));
    }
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

/// Whether the project at `root` has its triggers' file.
fn has_triggers_file(root: &str) -> bool {
    #[cfg(test)]
    FILE_LOOKED_HERE.with(|n| n.set(n.get() + 1));
    std::path::Path::new(root).join(TRIGGERS_FILE).is_file()
}

#[cfg(test)]
thread_local! {
    /// How many times the triggers' file was looked for on this thread, for a test that checks a frame doesn't.
    static FILE_LOOKED_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub struct TriggersPage {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    /// The AI Guide's proposal, reviewed before it's saved.
    pub guide: crate::ai_guide::Review,
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    project: Option<String>,
    pub status: Option<Result<Value, String>>,
    /// Whether the project has its triggers' file, looked at with the status (off the window's thread).
    has_file: bool,
    pub note: Option<(String, &'static str)>,
    /// The question asked to trust the project: from Run Now (the trigger to run once trusted), or the page's Trust
    /// Project (nothing more).
    trust: crate::trust::TrustAsk<Option<(String, String, bool)>>,
    pub open_file: Option<String>,
    /// A trigger's terminal to show in Terminals, for the shell.
    pub show: Option<String>,
    /// A run a trigger started on its own (its terminal, and a favorite's project), for the shell to show in Terminals
    /// wherever the window is.
    pub started: Option<(String, Option<String>)>,
    /// Failed runs said, for the shell's alerts.
    pub alerts: Vec<(String, String)>,
    /// Run Now waiting for the protected environment's question: the trigger's id and name.
    pub confirm: crate::protect::Confirm<(String, String)>,
    /// The trigger edited in the dialog, and what it chooses from.
    pub editing: Option<edit::Editing>,
    form: Option<edit::Form>,
    /// The trigger a Delete is asked about, as it was when its dialog opened.
    confirm_delete: Option<Trigger>,
    /// The number of the last read asked.
    asked: u64,
    /// The newest read whose answer was shown: an answer is shown only when newer (2026-12-09: answers landed in any
    /// order, and an older one landing last showed what was before). Not only the last asked's: under a stream of
    /// changes each read was asked again before it answered, and none was ever shown (2026-12-09).
    taken: u64,
    /// A page's script block whose trigger's dialog opens once the triggers are read (its Trigger button): the name
    /// a new one gets, and the block.
    for_block: Option<(String, taskproxy::services::triggers::PageScript)>,
    /// The triggers being saved, not yet answered.
    pub saving: bool,
    /// The triggers file's saves, against the copy read (`save_conflict`): a save refused as the file changed since
    /// is kept, and shown (in the dialog while it's open), until Reload or Save Anyway.
    saves: crate::save_conflict::Saves<Vec<Trigger>>,
    /// The triggers On here as this screen set them, and which change it was (`on_asked`): shown and built on until a
    /// status read after that change's save arrives (each change was built from the project's values as last landed,
    /// so turning one on, then another before the first's save landed, saved only the second and turned the first
    /// off again; the switch flicked back meanwhile too).
    on_set: Option<(u64, Vec<String>)>,
    /// How many changes to On here (and to Pause every trigger) were made here, numbering each.
    on_asked: u64,
    /// The first read that comes after the latest change to On here was saved (which lets `on_set` go).
    on_read_after: Option<u64>,
    /// Pause every trigger as switched here, and which change it was: shown until a status read after its save
    /// arrives (it flicked back to the status before until then), and the first such read.
    paused_set: Option<(u64, bool)>,
    paused_read_after: Option<u64>,
}

impl Drop for TriggersPage {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl TriggersPage {
    /// Runs a trigger now (`confirmed` once asked in a protected environment), Terminals showing its run.
    fn run_now(&mut self, id: &str, name: &str, confirmed: bool) {
        let asked = (id.to_string(), name.to_string());
        let project = self.project.clone();
        self.call("trigger_run", json!({ "id": id, "confirmed": confirmed }), move |r| match r {
            Ok(ran) => Incoming::Ran(ran["terminal"].as_str().map(String::from)),
            Err(err) => match crate::protect::refused_env(&err) {
                Some(env) if !confirmed => Incoming::Protected(project, asked, env),
                _ => Incoming::Refused((asked.0, asked.1, confirmed), err),
            },
        });
    }

    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> TriggersPage {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            let finished = crate::pages::FinishedRuns::default();
            taskproxy::events::listen(&app, move |event, payload| {
                let item = match event {
                    "triggers-changed" => match (payload["failed"].as_str(), payload["runFailed"]["terminal"].as_str()) {
                        (Some(failed), _) => Some(Incoming::NotRun(failed.to_string())),
                        // (A favorite's run a trigger started, in the favorite's own terminal)
                        (_, Some(terminal)) => Some(Incoming::Failed(terminal.to_string(), payload["runFailed"]["code"].as_i64().unwrap_or(1))),
                        // (A run a trigger started, which Terminals shows; the list is read again for its last run)
                        _ => match payload["started"]["terminal"].as_str() {
                            Some(terminal) => Some(Incoming::Started(terminal.to_string(), payload["started"]["projectId"].as_str().map(String::from))),
                            None => Some(Incoming::Changed),
                        },
                    },
                    "run-changed"
                        if payload["terminalId"].as_str().is_some_and(|t| t.starts_with("Trigger: "))
                            && payload["run"]["exitCode"].as_i64().is_some_and(|c| c != 0)
                            && finished.first_finish(payload) =>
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
            })
        };
        let guide = crate::ai_guide::Review::new(app.clone(), wake.clone());
        TriggersPage { listener, guide, app, wake, inbox, project: None, status: None, has_file: false, note: None, trust: crate::trust::TrustAsk::default(), open_file: None, show: None, started: None, alerts: Vec::new(), confirm: crate::protect::Confirm::default(), editing: None, form: None, confirm_delete: None, for_block: None, saving: false, saves: crate::save_conflict::Saves::default(), asked: 0, taken: 0, on_set: None, on_asked: 0, on_read_after: None, paused_set: None, paused_read_after: None }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        crate::ui::spawn_command(app.turns(), name.starts_with("patch_"), async move {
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

    fn read(&mut self) {
        let Some(project) = self.project.clone() else { return };
        self.asked += 1;
        let number = self.asked;
        self.call("triggers_status", json!({}), move |r| {
            let has_file = has_triggers_file(&project);
            Incoming::Status(number, project, r, has_file)
        });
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
        // (A Delete asked about in the project before is that one's: Yes here would delete this one's like it. So is a
        // Run Now waiting on its protected environment's question: Yes here ran this project's trigger of that id,
        // confirmed, without asking about this project's environment. And what On here was set to)
        self.confirm_delete = None;
        self.confirm = crate::protect::Confirm::default();
        (self.on_set, self.on_read_after) = (None, None);
        self.saves.reset();
        self.saving = false;
        // (Its alert was the project before's: alerts stay with the project they're for)
        self.note = None;
        self.guide.reset();
        self.read();
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        let mut again = false;
        for item in items {
            match item {
                Incoming::Status(number, project, result, has_file) => {
                    if number > self.taken && self.project.as_deref() == Some(project.as_str()) {
                        self.taken = number;
                        if let Ok(status) = &result
                            && self.saves.conflict.is_none()
                        {
                            self.saves.read(status["hash"].as_str().unwrap_or(crate::save_conflict::NO_FILE));
                        }
                        self.status = Some(result);
                        self.has_file = has_file;
                        if self.on_read_after.is_some_and(|after| number >= after) {
                            (self.on_set, self.on_read_after) = (None, None);
                        }
                        if self.paused_read_after.is_some_and(|after| number >= after) {
                            (self.paused_set, self.paused_read_after) = (None, None);
                        }
                    }
                }
                // Only the latest change's save lets what's read show again, once read after it. One that failed says
                // so; the latest failing shows what's kept.
                Incoming::OnSaved(asked, result) => {
                    let latest = self.on_set.as_ref().is_some_and(|(at, _)| *at == asked);
                    match result {
                        Ok(()) if latest => {
                            self.on_read_after = Some(self.asked + 1);
                            again = true;
                        }
                        Ok(()) => {}
                        Err(err) => {
                            if latest {
                                self.on_set = None;
                            }
                            self.note = Some((format!("On here couldn't be kept: {err}"), "danger"));
                            again = true;
                        }
                    }
                }
                Incoming::PausedSaved(asked, result) => {
                    let latest = self.paused_set.is_some_and(|(at, _)| at == asked);
                    match result {
                        Ok(()) if latest => {
                            self.paused_read_after = Some(self.asked + 1);
                            again = true;
                        }
                        Ok(()) => {}
                        Err(err) => {
                            if latest {
                                self.paused_set = None;
                            }
                            self.note = Some((format!("Pause every trigger couldn't be kept: {err}"), "danger"));
                            again = true;
                        }
                    }
                }
                Incoming::Changed => again = true,
                Incoming::Refused(again, err) => {
                    if !self.trust.ask_if_refused(&self.app, &err, Some(again)) {
                        self.note = Some((err, "danger"));
                    }
                }
                Incoming::Failed(terminal, code) => self.alerts.push((format!("{terminal} failed (exit code {code}). Its output is in Terminals."), String::from("danger"))),
                Incoming::NotRun(said) => {
                    self.alerts.push((format!("A trigger didn't run. {said}"), String::from("warning")));
                    again = true;
                }
                Incoming::Ran(terminal) => {
                    self.show = terminal;
                    again = true;
                }
                Incoming::Started(terminal, project) => {
                    self.started = Some((terminal, project));
                    again = true;
                }
                // (Asked in another project: its question isn't this one's)
                Incoming::Protected(project, asked, env) => {
                    if project == self.project {
                        self.confirm.ask(asked, env, false);
                    }
                }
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
                // (The dialog closes once its save lands; one that failed stays open, saying why, with what was chosen)
                // (One answered once another project opened is that one's no longer: it closed this one's dialog, said
                // saved, and gave this one's next save the other file's hash)
                Incoming::Saved(project, _) if project != self.project => {}
                Incoming::Saved(_, result) => {
                    self.saving = false;
                    match self.saves.answered(result) {
                        crate::save_conflict::Answered::Saved(Some(next)) => self.send(next),
                        crate::save_conflict::Answered::Saved(None) => {
                            (self.editing, self.form) = (None, None);
                            self.note = Some((String::from("Triggers saved."), "success"));
                            again = true;
                        }
                        // (Said in the dialog while it's open, with Reload and Save Anyway; else by the page's note)
                        crate::save_conflict::Answered::Conflict => self.note = None,
                        crate::save_conflict::Answered::Failed(err) => match self.editing.as_mut() {
                            Some(e) => e.error = Some(format!("The trigger couldn't be saved: {err}")),
                            None => self.note = Some((format!("The triggers couldn't be saved: {err}"), "danger")),
                        },
                    }
                }
            }
        }
        if again && self.project.is_some() {
            self.read();
        }
    }

    /// The triggers On here: as set here while that's being saved, else as the project's values have them.
    fn on_list(&self) -> Vec<String> {
        match &self.on_set {
            Some((_, list)) => list.clone(),
            None => edit::on_here(&self.app),
        }
    }

    /// Turns trigger `id` on or off for this computer, from `on_list`.
    fn switch(&mut self, id: &str, on: bool) {
        let Some((project, _)) = taskproxy::shell_view::project_value(&self.app, ON_KEY) else { return };
        let mut list = self.on_list();
        list.retain(|i| i != id);
        if on {
            list.push(id.to_string());
        }
        self.on_asked += 1;
        let asked = self.on_asked;
        (self.on_set, self.on_read_after) = (Some((asked, list.clone())), None);
        self.call("patch_project_data", json!({ "id": project, "patch": { "set": { ON_KEY: list } }, "screen": "native-triggers" }), move |r| Incoming::OnSaved(asked, r.map(|_| ())));
    }

    /// Saves the project's triggers as `triggers`, against the file as read (`save_conflict`).
    fn save(&mut self, triggers: Vec<Trigger>) {
        if let Some(next) = self.saves.save(triggers) {
            self.send(next);
        }
    }

    /// Sends a save: the triggers, the hash of the file they were made from, and whether to write over a newer one.
    fn send(&mut self, (triggers, base, force): (Vec<Trigger>, String, bool)) {
        self.saving = true;
        let project = self.project.clone();
        self.call("triggers_save", json!({ "triggers": Triggers { triggers }, "base": base, "force": force }), move |r| Incoming::Saved(project, r.map(|v| v.as_str().unwrap_or_default().to_string())));
    }

    /// A save refused as the triggers file changed since it was read, by the page's note while no dialog is open:
    /// Reload reads the file again, Save Anyway writes the change over it.
    fn conflict_ui(&mut self, ui: &mut Ui) {
        if self.editing.is_some() {
            return;
        }
        match self.saves.ui(ui, TRIGGERS_FILE) {
            Some(crate::save_conflict::Choice::Reload) => self.read(),
            Some(crate::save_conflict::Choice::SaveAnyway) => {
                if let Some(next) = self.saves.save_anyway() {
                    self.send(next);
                }
            }
            None => {}
        }
    }

    /// Opens the triggers' file in Files.
    fn open_in_files(&mut self) {
        crate::files::open_in_files(&self.app, TRIGGERS_FILE);
        self.open_file = Some(TRIGGERS_FILE.to_string());
    }

    /// Opens the Add Trigger dialog for a script block on one of the project's pages (its Trigger button), what it
    /// runs set to the block and named `name`; or Edit Trigger on the block's trigger when it has one (`for_block`).
    /// Drawn by `block_dialog_ui` once the triggers are read.
    pub fn open_for_block(&mut self, name: &str, block: taskproxy::services::triggers::PageScript) {
        self.for_block = Some((name.to_string(), block));
        self.load();
    }

    /// The dialog `open_for_block` opened, drawn over a page: true while it (or its Delete question, or the save it
    /// sent) is still going. Its note (saved, or why not) is left in `note`.
    pub fn block_dialog_ui(&mut self, ui: &mut Ui) -> bool {
        self.load();
        self.receive();
        let listed: Vec<Trigger> = match &self.status {
            Some(Ok(status)) => serde_json::from_value(status["triggers"].clone()).unwrap_or_default(),
            Some(Err(err)) => {
                self.note = Some((format!("The project's triggers can't be read: {err}"), "danger"));
                return false;
            }
            None => return self.project.is_some(),
        };
        if let Some((name, block)) = self.for_block.take() {
            match taskproxy::services::triggers::for_block(&listed, &block.page, block.index, &block.text) {
                Some(at) => self.open_editor(Some(at), &listed[at]),
                None => self.open_editor(None, &Trigger { name, page: Some(block), ..Default::default() }),
            }
        }
        self.editor_ui(ui, &listed);
        self.delete_ui(ui, &listed);
        self.conflict_ui(ui);
        self.editing.is_some() || self.confirm_delete.is_some() || self.saving || self.saves.conflict.is_some()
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
        let wake = self.wake.clone();
        match self.trust.ui(ui, &self.app, &wake) {
            Some(Some((id, name, confirmed))) => self.run_now(&id, &name, confirmed),
            // (Trusted from the page's own button: its triggers run here from now on)
            Some(None) => self.read(),
            None => {}
        }
        if let Some((id, name)) = self.confirm.ui(ui, "run this trigger") {
            self.run_now(&id, &name, true);
        }
        let status = match &self.status {
            Some(Ok(status)) if self.project.is_some() => Some(status.clone()),
            _ => None,
        };
        // Its file, when there is one (as looked at with the status, never here: a frame does no file reads), then Add
        // Trigger
        let has_file = status.is_some() && self.has_file;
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
        self.conflict_ui(ui);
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
        // (As set here while that's being saved)
        let on: Vec<String> = match &self.on_set {
            Some((_, list)) => list.clone(),
            None => serde_json::from_value(status["on"].clone()).unwrap_or_default(),
        };
        crate::layout::toolbar(
            ui,
            |ui| {
                // (As switched here while that's being saved)
                let mut paused = self.paused_set.map_or(status["paused"] == true, |(_, paused)| paused);
                if ui.toggle(&mut paused, "Pause every trigger").changed() {
                    // (Numbered with the changes to On here, one count for every switch's change)
                    self.on_asked += 1;
                    let asked = self.on_asked;
                    (self.paused_set, self.paused_read_after) = (Some((asked, paused)), None);
                    self.call("patch_app_data", json!({ "patch": { "set": { PAUSED_KEY: paused } }, "screen": "native-triggers" }), move |r| Incoming::PausedSaved(asked, r.map(|_| ())));
                }
            },
            &[],
        );
        if !taskproxy::shell_view::open_project_trusted(&self.app)
            && crate::widgets::alert_with(ui, "Triggers run only in a trusted project.", "warning", &crate::widgets::Action::new("Trust Project…", "warning")).clicked()
        {
            self.trust.ask(None);
        }
        if triggers.is_empty() {
            let what = format!("A trigger runs one of the project's scripts, an agent, a command or a favorite script on its own: on a schedule, when files change, after a pull, checkout or commit (only when certain files changed, if you like), when the indexed logs get an entry matching a search, when a pipeline finishes, for new tickets, when the project opens, or when Task Proxy opens. They're saved in {TRIGGERS_FILE}, and each computer turns on the ones it runs here, so a teammate's never run unasked.");
            if crate::layout::empty_state(ui, "No triggers yet", &what, Some(crate::widgets::Action::icon("Add Trigger", "plus", "success"))) {
                self.open_editor(None, &Trigger::default());
            }
            return;
        }
        let mut act: Option<(&str, usize)> = None;
        let mut switched: Option<(String, bool)> = None;
        crate::layout::page_scroll_area(ui, "triggers", |ui| {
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

    /// A Delete asked about in one project stayed asked once another opened, and Yes deleted that one's trigger at
    /// the same place.
    #[test]
    fn a_delete_asked_about_in_another_project_is_not_asked_here() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = TriggersPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/projects/before"));
        page.confirm_delete = Some(Trigger { id: String::from("deps"), ..Default::default() });
        page.load();
        assert!(page.confirm_delete.is_none());
    }

    /// A Run Now waiting on one project's protected environment was asked again in the next project opened, and its
    /// Yes ran that project's trigger of the same id, confirmed, never asking about its own environment; a refusal
    /// answered for the project before raised the question in the next too.
    #[test]
    fn a_run_now_question_from_another_project_is_not_asked_here() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = TriggersPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/projects/before"));
        page.confirm.ask((String::from("deploy"), String::from("Deploy")), String::from("prod"), false);
        page.load();
        assert!(page.confirm.pending.is_none(), "asked in the project before");
        page.inbox.lock().unwrap().push(Incoming::Protected(Some(String::from("/projects/before")), (String::from("deploy"), String::from("Deploy")), String::from("prod")));
        page.receive();
        assert!(page.confirm.pending.is_none(), "refused in the project before");
        page.inbox.lock().unwrap().push(Incoming::Protected(None, (String::from("deploy"), String::from("Deploy")), String::from("prod")));
        page.receive();
        assert!(page.confirm.pending.is_some(), "refused here: asked");
    }

    /// Turning two triggers On here, the second before the first's save had landed, kept only the second (each was
    /// built from the project's values as last landed), and the first's switch flicked back meanwhile. On one thread,
    /// so no save lands until the test waits.
    #[tokio::test]
    async fn two_triggers_turned_on_here_one_after_the_other_are_both_kept() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(TRIGGERS_FILE), r#"{ "triggers": [{ "id": "deps", "name": "Packages", "run": "npm ci", "git": ["pull"] }, { "id": "styles", "name": "Styles", "run": "npm run styles", "open": true }] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(TriggersPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1200.0)).step();
        crate::ui::settled(&mut h).await;
        h.click(Role::Switch, "Run Packages on this computer").step();
        h.click(Role::Switch, "Run Styles on this computer").step();
        assert_eq!(h.get(Role::Switch, "Run Packages on this computer").toggled, Some(fabric_ui::Toggled::True), "still on while its save is on its way");
        crate::ui::settled(&mut h).await;
        assert_eq!(taskproxy::shell_view::project_value(&app, ON_KEY).map(|(_, v)| v), Some(json!(["deps", "styles"])));
        assert!(page.borrow().on_set.is_none(), "what's read shows again");
        for name in ["Packages", "Styles"] {
            assert_eq!(h.get(Role::Switch, &format!("Run {name} on this computer")).toggled, Some(fabric_ui::Toggled::True));
        }
        // Pause every trigger, too, shows as switched while its save is on its way (it flicked back)
        h.click(Role::Switch, "Pause every trigger").step();
        h.step();
        assert_eq!(h.get(Role::Switch, "Pause every trigger").toggled, Some(fabric_ui::Toggled::True), "still on while its save is on its way");
        crate::ui::settled(&mut h).await;
        assert_eq!(taskproxy::shell_view::app_value(&app, PAUSED_KEY), json!(true));
        assert!(page.borrow().paused_set.is_none(), "what's read shows again");
        assert_eq!(h.get(Role::Switch, "Pause every trigger").toggled, Some(fabric_ui::Toggled::True));
    }

    /// A trigger saved after the triggers file changed on disk (a pull) is refused, its dialog staying open with the
    /// conflict and the file left as it is; Reload (asked first) closes it and reads the file, and Save Anyway writes
    /// the dialog's trigger over the file.
    #[tokio::test]
    async fn a_trigger_saved_over_a_file_changed_since_is_a_conflict_in_its_dialog() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(TRIGGERS_FILE), r#"{ "triggers": [{ "id": "old", "name": "Old", "run": "npm ci", "open": true }] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(TriggersPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1400.0)).step();
        crate::ui::settled(&mut h).await;
        let theirs = r#"{ "triggers": [{ "id": "old", "name": "Old", "run": "npm ci", "open": true }, { "id": "theirs", "name": "Theirs", "run": "npm test", "open": true }] }"#;
        let add = |page: &std::rc::Rc<std::cell::RefCell<TriggersPage>>| page.borrow_mut().open_editor(None, &Trigger { name: String::from("Packages"), run: String::from("npm ci"), open: true, ..Default::default() });
        // A pull adds a trigger meanwhile
        std::fs::write(root.join(TRIGGERS_FILE), theirs).unwrap();
        add(&page);
        crate::ui::settled(&mut h).await;
        h.pass_time(1.0);
        crate::ui::settled(&mut h).await;
        h.click(Role::Button, "Save Trigger");
        crate::ui::settled(&mut h).await;
        h.get(Role::Button, "Save Anyway");
        h.get(Role::Dialog, "Add Trigger");
        assert_eq!(std::fs::read_to_string(root.join(TRIGGERS_FILE)).unwrap(), theirs, "nothing written over it");
        // Reload asks first, then closes the dialog and reads the file
        h.click(Role::Button, "Reload");
        crate::ui::settled(&mut h).await;
        h.pass_time(1.0);
        crate::ui::settled(&mut h).await;
        h.click(Role::Button, "Discard My Change");
        crate::ui::settled(&mut h).await;
        assert!(page.borrow().editing.is_none(), "the dialog closed");
        let listed = |page: &std::rc::Rc<std::cell::RefCell<TriggersPage>>| page.borrow().status.clone().and_then(Result::ok).map(|s| s["triggers"].as_array().map_or(0, Vec::len)).unwrap_or(0);
        assert_eq!(listed(&page), 2, "the file's triggers shown");
        // Changed again: Save Anyway writes the dialog's trigger over it
        std::fs::write(root.join(TRIGGERS_FILE), r#"{ "triggers": [] }"#).unwrap();
        add(&page);
        crate::ui::settled(&mut h).await;
        h.pass_time(1.0);
        crate::ui::settled(&mut h).await;
        h.click(Role::Button, "Save Trigger");
        crate::ui::settled(&mut h).await;
        h.click(Role::Button, "Save Anyway");
        crate::ui::settled(&mut h).await;
        let saved: Triggers = serde_json::from_str(&std::fs::read_to_string(root.join(TRIGGERS_FILE)).unwrap()).unwrap();
        assert_eq!(saved.triggers.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Old", "Theirs", "Packages"]);
        assert!(page.borrow().editing.is_none(), "the dialog closed once saved");
    }

    /// A trigger whose save failed lost what was chosen in its dialog: the dialog closed as Save was pressed, and only
    /// the page said the save failed. It stays open, saying why.
    #[tokio::test]
    async fn a_trigger_save_that_fails_keeps_its_dialog_open() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        // (A teammate's trigger with no moment to run: the services refuse to save the list holding it)
        std::fs::write(root.join(TRIGGERS_FILE), r#"{ "triggers": [{ "id": "old", "name": "Old", "run": "npm ci" }] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(TriggersPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1400.0)).step();
        crate::ui::settled(&mut h).await;
        page.borrow_mut().open_editor(None, &Trigger { name: String::from("Packages"), run: String::from("npm ci"), open: true, ..Default::default() });
        crate::ui::settled(&mut h).await;
        h.pass_time(1.0);
        crate::ui::settled(&mut h).await;
        h.click(Role::Button, "Save Trigger");
        crate::ui::settled(&mut h).await;
        let error = page.borrow().editing.as_ref().and_then(|e| e.error.clone());
        assert!(error.as_deref().is_some_and(|e| e.starts_with("The trigger couldn't be saved")), "{error:?}");
        assert_eq!(page.borrow().editing.as_ref().map(|e| e.trigger.name.clone()), Some(String::from("Packages")), "what was chosen kept");
        h.get(Role::Dialog, "Add Trigger");
    }

    /// Read again on every change, run and save, the answers can land in any order: only the last read's is shown
    /// (2026-12-09: an older answer landing last showed the triggers as they were).
    /// Answers keep being shown while reads keep being asked, as a stream of changes asks them (2026-12-09: only the
    /// last read's answer was shown, and each had been asked again before it landed, so none ever was).
    #[test]
    fn answers_keep_landing_while_reads_keep_being_asked() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = TriggersPage::new(app, Arc::new(|| {}));
        let project = String::from("/projects/here");
        page.project = Some(project.clone());
        let status = |s: &str| Ok(json!({ "triggers": [{ "id": "deps", "last": s }] }));
        for (asked, answered, shown) in [(2, 1, "one"), (3, 2, "two"), (4, 3, "three")] {
            page.asked = asked;
            page.inbox.lock().unwrap().push(Incoming::Status(answered, project.clone(), status(shown), true));
            page.receive();
            assert_eq!(page.status, Some(status(shown)), "asked again before it landed");
        }
    }

    /// A save answered once another project opened is left: it closed that project's dialog, said saved there, and gave
    /// its next save the other file's hash.
    #[test]
    fn a_save_answered_after_another_project_opened_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = TriggersPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/projects/open-now"));
        page.saves.save(Vec::new());
        page.inbox.lock().unwrap().push(Incoming::Saved(Some(String::from("/projects/before")), Ok(String::from("theirs"))));
        page.receive();
        assert!(page.note.is_none() && page.saves.saving(), "this project's own save still on its way");
        page.inbox.lock().unwrap().push(Incoming::Saved(page.project.clone(), Ok(String::from("ours"))));
        page.receive();
        assert_eq!(page.saves.base, "ours");
        assert!(page.note.is_some());
    }

    #[test]
    fn an_older_reads_answer_landing_last_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = TriggersPage::new(app, Arc::new(|| {}));
        let project = String::from("/projects/here");
        page.project = Some(project.clone());
        // (Two reads asked, as two changes heard would)
        page.asked = 2;
        let status = |s: &str| Ok(json!({ "triggers": [{ "id": "deps", "last": s }] }));
        page.inbox.lock().unwrap().push(Incoming::Status(2, project.clone(), status("ran"), true));
        page.inbox.lock().unwrap().push(Incoming::Status(1, project, status("never"), true));
        page.receive();
        assert_eq!(page.status, Some(status("ran")));
    }

    #[test]
    fn when_a_trigger_runs_reads_as_people_say_it() {
        assert_eq!(when_text(&json!({ "schedule": { "at": "08:30", "weekdays": true } })), "each weekday at 08:30");
        assert_eq!(when_text(&json!({ "git": ["pull", "checkout"], "changed": "package-lock.json" })), "after a pull or checkout changing package-lock.json");
        assert_eq!(when_text(&json!({ "open": true, "files": "src/**/*.scss" })), "when the project opens, when src/**/*.scss changes");
        assert_eq!(when_text(&json!({ "appOpen": true, "open": true })), "when Task Proxy opens, when the project opens");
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
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        until(&mut h, "listed", &|h| h.query(Role::Switch, "Run Packages on this computer").is_some());
        h.get_label("After a pull");
        // Open triggers.json offered, from what was looked at off the window's thread: no frame looks for the file
        h.get(Role::Button, "Open triggers.json");
        assert_eq!(FILE_LOOKED_HERE.with(std::cell::Cell::get), 0, "a frame looked for the triggers' file");
        h.click(Role::Switch, "Run Packages on this computer").step();
        until(&mut h, "on here", &|_| taskproxy::shell_view::project_value(&app, ON_KEY).is_some_and(|(_, v)| v == json!(["deps"])));
        h.click(Role::Switch, "Pause every trigger").step();
        until(&mut h, "paused", &|_| taskproxy::shell_view::app_value(&app, PAUSED_KEY) == true);
    }

    /// In a project not trusted yet, the page says triggers need it trusted, with a Trust Project button, and Run Now
    /// asks to trust it, running the trigger once trusted (2026-12-12: the page said to run one of its scripts, and
    /// Run Now only said it wasn't trusted).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_untrusted_project_is_trusted_from_the_page_or_run_now() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(TRIGGERS_FILE), r#"{ "triggers": [{ "id": "deps", "name": "Packages", "run": "npm ci", "git": ["pull"] }] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let ran = crate::testing::play_pwsh(&app, |_, _| 0);
        let page = std::rc::Rc::new(std::cell::RefCell::new(TriggersPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 900.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        until(&mut h, "listed", &|h| h.query(Role::Button, "Run Packages Now").is_some());
        h.get_label("Triggers run only in a trusted project.");
        // From the page's button: asked, and Cancel leaves it untrusted
        h.click(Role::Button, "Trust Project…");
        until(&mut h, "asked", &|h| h.query(Role::Button, "Trust Project").is_some());
        h.click(Role::Button, "Cancel");
        until(&mut h, "cancelled", &|h| h.query(Role::Button, "Trust Project").is_none());
        assert!(!taskproxy::shell_view::open_project_trusted(&app));
        // Run Now: asked, then run once trusted
        h.click(Role::Button, "Run Packages Now");
        until(&mut h, "asked by Run Now", &|h| h.query(Role::Button, "Trust Project").is_some());
        h.click(Role::Button, "Trust Project");
        until(&mut h, "ran", &|_| ran.lock().unwrap().iter().any(|r| r.script.contains("npm ci")));
        assert!(taskproxy::shell_view::open_project_trusted(&app));
        until(&mut h, "the page's note gone", &|h| h.query(Role::Label, "Triggers run only in a trusted project.").is_none());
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
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        // Clicks again while it hasn't done what it's for: the dialog's lists (scripts, folders, agents) arrive off the
        // window's thread, and one arriving between the frame read and the click moves what's under it (2026-12-09)
        let click_until = |h: &mut Harness<'_>, role: Role, label: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{label}: {}", h.tree().dump());
                if h.query(role, label).is_some() {
                    h.click(role, label);
                }
                crate::ui::settle(h);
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
            assert!(started.elapsed() < Duration::from_secs(60), "{saved}");
            crate::ui::settle(&mut h);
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

    /// A trigger is set to run one of this computer's favorite scripts, chosen from a list (naming it after the
    /// favorite), when Task Proxy opens; saved to the project as the favorite's id and the moment.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_favorite_script_is_chosen_to_run_when_task_proxy_opens() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/Serve.ps1"), "Write-Host serving").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        let call = |name: &str, args: Value| {
            let (app, name) = (app.clone(), name.to_string());
            async move { taskproxy::commands::from_window(&app, "taskproxy", &name, Args::new(args).unwrap()).await.unwrap() }
        };
        call("get_project_data", json!({ "project": { "name": "Repo", "path": path } })).await;
        let favorite = json!({ "id": "fav-serve", "name": "Serve site", "project": path, "source": { "kind": "file", "path": "scripts/Serve.ps1" } });
        call("patch_app_data", json!({ "patch": { "set": { taskproxy::services::triggers::FAVORITES_KEY: [favorite] } }, "screen": "test" })).await;
        let page = std::rc::Rc::new(std::cell::RefCell::new(TriggersPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1400.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        let click_until = |h: &mut Harness<'_>, role: Role, label: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{label}: {}", h.tree().dump());
                if h.query(role, label).is_some() {
                    h.click(role, label);
                }
                crate::ui::settle(h);
            }
        };
        until(&mut h, "read", &|h| h.query(Role::Button, "Add Trigger").is_some());
        h.click(Role::Button, "Add Trigger").step();
        h.pass_time(1.0).steps(2);
        click_until(&mut h, Role::RadioButton, "A favorite script", &|h| h.query(Role::ComboBox, "Favorite").is_some());
        until(&mut h, "named after the favorite", &|_| page.borrow().editing.as_ref().is_some_and(|e| e.trigger.name == "Serve site" && e.trigger.favorite == "fav-serve"));
        click_until(&mut h, Role::CheckBox, "When Task Proxy opens", &|_| page.borrow().editing.as_ref().is_some_and(|e| e.trigger.app_open));
        click_until(&mut h, Role::Button, "Save Trigger", &|h| h.query(Role::Dialog, "Add Trigger").is_none());
        until(&mut h, "saved", &|h| h.query(Role::Button, "Edit Serve site").is_some());
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(root.join(TRIGGERS_FILE)).unwrap()).unwrap();
        assert_eq!(saved["triggers"][0], json!({ "id": "serve-site", "name": "Serve site", "favorite": "fav-serve", "appOpen": true }));
        h.get_label("When Task Proxy opens");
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

    /// Each remote screen makes its own: dropping it removes its event listener, while the app lives on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_triggerspage_stops_listening() {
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
        let shown = crate::triggers::TriggersPage::new(app.clone(), wake);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "triggers-changed", serde_json::json!({}));
        assert!(woken_now() > before, "heard while shown");
        drop(shown);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "triggers-changed", serde_json::json!({}));
        assert_eq!(woken_now(), before, "not heard once dropped");
    }

    /// A favorite's run a trigger started failing (said by the services as `runFailed`, from the favorite's own
    /// terminal) raises the same alert as a trigger's own terminal failing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_favorite_triggers_failed_run_raises_an_alert() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = TriggersPage::new(app.clone(), Arc::new(|| {}));
        taskproxy::shell_view::testing::send_event(&app, "triggers-changed", json!({ "runFailed": { "trigger": "Serve", "terminal": "scripts/Serve.ps1", "code": 3 } }));
        page.watch();
        assert_eq!(page.alerts, vec![(String::from("scripts/Serve.ps1 failed (exit code 3). Its output is in Terminals."), String::from("danger"))]);
    }

    /// A run that says Finished again (its output cleared, say) is acted on once; the terminal's next run is heard.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_finishing_again_is_heard_once_by_triggers() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = TriggersPage::new(app.clone(), Arc::new(|| {}));
        let ended = |run: u64| taskproxy::shell_view::testing::send_event(&app, "run-changed", json!({ "projectId": "p", "terminalId": "Trigger: build", "run": { "run": run, "status": "Finished", "exitCode": 1 } }));
        let heard = || page.inbox.lock().unwrap().len();
        ended(1);
        ended(1);
        assert_eq!(heard(), 1, "once for the run");
        ended(2);
        assert_eq!(heard(), 2, "the next run heard");
    }
}
