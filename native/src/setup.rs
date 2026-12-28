//! A project's Setup page (`/setup`): what it needs on a computer (`.taskproxy/setup.json`, see
//! `taskproxy::services::setup_checks`), each checked here and shown as met, missing or the wrong version with what
//! was found, an Install or Update step for a tool (run in Terminals, or its page opened), Install All, and each
//! checked again once its install ends. Requirements are added, edited and deleted (asked first) in a dialog of
//! choices (`setup_edit.rs`). The AI Guide (a tab of Tools) builds the requirements from the project's files
//! (`guide_actions`, `guide_run`), applied only as chosen in its dialog (`setup_ai.rs`). **Detect Requirements** (and
//! opening a project) finds them from the project's own files without AI (`setup_detect`), shown in the same dialog.
//! Each install step and each step configuring the project is a script shown to be read before it's run in Terminals
//! (Proxy Terminal's language where PowerShell isn't installed), and **Write Setup Script** saves the whole setup as
//! one script in the project (`setup_write_script`), asking first before one there is replaced.

#[path = "setup_edit.rs"]
mod edit;
#[path = "setup_ai.rs"]
mod update_ai;

#[cfg(feature = "record")]
pub use update_ai::DETECTED_TITLE;

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::setup_checks::{Requirement, SETUP_FILE};

enum Incoming {
    /// What the check found, and whether the project has its setup file.
    Checked(String, Result<Value, String>, bool),
    /// An install's run ended: check again.
    Ended,
    Note(String, &'static str),
    /// The requirements saved (the file's new hash, or why not), in the project they were saved in.
    Saved(Option<String>, Result<String, String>),
    /// The project's requirements as its file has them, for the dialog, with the file's hash.
    Listed(String, Vec<Requirement>, String),
    /// A script started without what it needs (`setup-missing`): said in the alerts.
    Missing(String),
    /// What AI proposed for a project (`setup_suggest`).
    Suggested(String, Result<Value, String>),
    /// What the project's files show it needs (`setup_detect`): asked with the button (its dialog opens), or on opening
    /// the project (said, to review).
    Detected(String, Result<Value, String>, bool),
    /// What Write Setup Script answered, for a project.
    Wrote(String, Result<Value, String>),
}

/// The script formats Write Setup Script offers, as chosen: (format, what it's called).
pub const FORMATS: [(&str, &str); 2] = [("ps1", "PowerShell (PowerShell/Setup.ps1)"), ("proxsh", "Proxy Terminal (Setup.proxsh)")];

/// The buttons' names.
pub const DETECT: &str = "Detect Requirements";
pub const WRITE_SCRIPT: &str = "Write Setup Script";

/// What the page shows of each script in a check: (`shown`, `language`) set on each requirement's `install` and each
/// configure step's `script`: as it is where PowerShell is installed, else Proxy Terminal's translation of it (left as
/// PowerShell when it can't be translated). Done off the window's thread, with the check.
pub fn shown_scripts(mut checked: Value) -> Value {
    let proxy = checked["pwsh"] == false;
    let show = |item: &mut Value, key: &str| {
        let Some(script) = item[key].as_str().map(str::to_string) else { return };
        let translated = if proxy { taskproxy::shell_view::to_proxy(&script).ok().map(|t| t.trim_end().to_string()) } else { None };
        let (shown, language) = match translated {
            Some(text) => (text, "proxsh"),
            None => (script, "pwsh"),
        };
        item["shown"] = json!(shown);
        item["language"] = json!(language);
    };
    for r in checked["requirements"].as_array_mut().into_iter().flatten() {
        show(r, "install");
    }
    for step in checked["configure"].as_array_mut().into_iter().flatten() {
        if step["script"].as_str().is_some_and(|s| !s.is_empty()) {
            show(step, "script");
        }
    }
    checked
}

/// The terminal a requirement's install runs in.
pub fn terminal_of(name: &str) -> String {
    format!("Setup: {name}")
}

#[cfg(test)]
thread_local! {
    /// How many times the setup file was looked for on this thread, for tests that check the window's never does.
    pub static FILE_LOOKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether the project at `root` has its setup file.
fn has_setup_file(root: &str) -> bool {
    #[cfg(test)]
    FILE_LOOKS.with(|n| n.set(n.get() + 1));
    std::path::Path::new(root).join(SETUP_FILE).is_file()
}

/// What a requirement's state says, and its colour.
pub fn state_text(state: &str) -> (&'static str, &'static str) {
    match state {
        "met" => ("Ready", "success"),
        "version" => ("Wrong version", "warning"),
        "untrusted" => ("Not checked", "secondary"),
        _ => ("Missing", "danger"),
    }
}

pub struct SetupPage {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    project: Option<String>,
    pub checked: Option<Result<Value, String>>,
    /// Whether the project has its setup file, as looked with the check.
    has_file: bool,
    checking: bool,
    pub note: Option<(String, &'static str)>,
    /// The question asked before running a step from the project's own files in a project not trusted yet: the
    /// steps (name and script) to run once it's trusted.
    trust: crate::trust::TrustAsk<Vec<(String, String)>>,
    /// Files to open in Files, for the shell.
    pub open_file: Option<String>,
    /// An install started, for the shell to show in Terminals.
    pub started: Option<String>,
    /// What's missing, said once for each project opened (for the shell's alerts).
    pub alerts: Vec<(String, String)>,
    /// The project whose first check is yet to be said.
    first_check: Option<String>,
    /// The requirements as the project's file has them, the one edited in the dialog, and what it chooses from.
    listed: Vec<Requirement>,
    /// The setup file's saves, against the copy read (`save_conflict`): a save refused as the file changed since is
    /// kept, and shown, until Reload or Save Anyway.
    saves: crate::save_conflict::Saves<Vec<Requirement>>,
    pub editing: Option<edit::Editing>,
    form: Option<edit::Form>,
    /// The requirement asked to be deleted, as its dialog had it (found again as it was when asked).
    confirm_delete: Option<Requirement>,
    /// Building the requirements with AI asked, and what it proposed (its dialog open).
    suggesting: bool,
    proposing: Option<update_ai::Proposing>,
    /// Finding the requirements from the project's files, and what was found on opening it, to review.
    detecting: bool,
    pub detected: Option<taskproxy::services::setup_suggest::Proposal>,
    /// What Detect Requirements and Write Setup Script said, by their buttons.
    pub detect_note: Option<(String, &'static str)>,
    pub script_note: Option<(String, &'static str)>,
    /// Write Setup Script: writing, the format being chosen (an index of `FORMATS`) when it's unclear, and the format
    /// whose file is there (asked before it's replaced).
    writing: bool,
    choosing_format: Option<usize>,
    replacing: Option<String>,
    /// Variables asked to be shown, for the shell.
    pub open_variables: bool,
}

/// What a project's first check says when something's missing: None when all is ready (or can't be checked yet).
pub fn missing_said(project: &str, checked: &Value) -> Option<String> {
    let missing: Vec<String> = checked["requirements"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["state"] == "missing" || r["state"] == "version")
        .map(|r| format!("{} ({})", r["name"].as_str().unwrap_or_default(), r["needs"].as_str().unwrap_or_default()))
        .collect();
    (!missing.is_empty()).then(|| format!("{project} needs {} on this computer: open Setup among its screens to install it.", missing.join(", ")))
}

impl Drop for SetupPage {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl SetupPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> SetupPage {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            // An install's run ending checks again
            let (inbox, wake) = (inbox.clone(), wake.clone());
            let finished = crate::pages::FinishedRuns::default();
            taskproxy::events::listen(&app, move |event, payload| {
                if event == taskproxy::services::setup_checks::MISSING_EVENT
                    && let Ok(mut inbox) = inbox.lock()
                {
                    let missing: Vec<&str> = payload["missing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    inbox.push(Incoming::Missing(format!("{} needs {}, missing on this computer: open Setup among the project's screens to install it.", payload["script"].as_str().unwrap_or_default(), missing.join(", "))));
                    wake();
                    return;
                }
                if event == "run-changed"
                    && payload["terminalId"].as_str().is_some_and(|t| t.starts_with("Setup: "))
                    && finished.first_finish(payload)
                    && let Ok(mut inbox) = inbox.lock()
                {
                    inbox.push(Incoming::Ended);
                    wake();
                }
            })
        };
        SetupPage {
            listener,
            app,
            wake,
            inbox,
            project: None,
            checked: None,
            has_file: false,
            checking: false,
            note: None,
            trust: crate::trust::TrustAsk::default(),
            open_file: None,
            started: None,
            alerts: Vec::new(),
            first_check: None,
            listed: Vec::new(),
            saves: crate::save_conflict::Saves::default(),
            editing: None,
            form: None,
            confirm_delete: None,
            suggesting: false,
            proposing: None,
            detecting: false,
            detected: None,
            detect_note: None,
            script_note: None,
            writing: false,
            choosing_format: None,
            replacing: None,
            open_variables: false,
        }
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

    /// Checks every requirement again (reading them as the project's file has them, for the dialog).
    pub fn check(&mut self) {
        let Some(project) = self.project.clone() else { return };
        self.checking = true;
        let listed = project.clone();
        self.call("setup_list", json!({}), move |r| match r.ok().and_then(|v| Some((serde_json::from_value(v["requirements"].clone()).ok()?, v["hash"].as_str()?.to_string()))) {
            Some((requirements, hash)) => Incoming::Listed(listed, requirements, hash),
            // (Unread: nothing listed, and a save made from it refused unless the file's still not there)
            None => Incoming::Listed(listed, Vec::new(), String::new()),
        });
        self.call("setup_check", json!({}), move |r| {
            let has_file = has_setup_file(&project);
            Incoming::Checked(project, r.map(shown_scripts), has_file)
        });
    }

    /// Finds the requirements from the project's files: the dialog opens on what's found when `open` (the button),
    /// else what's new is said, to review (on opening the project). Reads only, trusted or not.
    pub fn detect(&mut self, open: bool) {
        let Some(project) = self.project.clone() else { return };
        if self.detecting {
            return;
        }
        self.detecting = true;
        if open {
            self.detect_note = None;
        }
        self.call("setup_detect", json!({}), move |r| Incoming::Detected(project, r, open));
    }

    /// Writes the setup script in `format` (None: the project's scripts' format, asked when it's unclear), replacing
    /// one there only when `replace`.
    pub fn write_script(&mut self, format: Option<&str>, replace: bool) {
        let Some(project) = self.project.clone() else { return };
        if self.writing {
            return;
        }
        self.writing = true;
        self.script_note = None;
        self.call("setup_write_script", json!({ "format": format, "replace": replace }), move |r| Incoming::Wrote(project, r));
    }

    /// What Write Setup Script answered: the format asked when unclear, a replace asked when there's one, else what
    /// was written (or why not), by its button.
    fn wrote(&mut self, project: String, result: Result<Value, String>) {
        if self.project.as_deref() != Some(project.as_str()) {
            return;
        }
        self.writing = false;
        match result {
            Ok(answer) if answer["ask"] == true => self.choosing_format = Some(0),
            Ok(answer) if answer["exists"].is_string() => self.replacing = answer["format"].as_str().map(String::from),
            Ok(answer) => {
                let path = answer["written"].as_str().unwrap_or_default();
                self.script_note = Some((format!("Wrote {path}: the whole setup, safe to run again. Commit it with the project."), "success"));
            }
            Err(err) => self.script_note = Some((format!("The setup script couldn't be written: {err}"), "danger")),
        }
    }

    /// What detection found: in its dialog when asked with the button, else kept to review when it adds or changes
    /// anything (and said once in the alerts).
    fn detected_now(&mut self, project: String, result: Result<Value, String>, open: bool) {
        if self.project.as_deref() != Some(project.as_str()) {
            return;
        }
        self.detecting = false;
        let proposal = match result.and_then(|v| serde_json::from_value::<taskproxy::services::setup_suggest::Proposal>(v).map_err(|err| err.to_string())) {
            Ok(proposal) => proposal,
            Err(err) => {
                if open {
                    self.detect_note = Some((format!("The project's files couldn't be read for its requirements: {err}"), "danger"));
                }
                return;
            }
        };
        if open {
            self.detected = None;
            self.proposing = Some(update_ai::Proposing::found(project, proposal));
            return;
        }
        let offered = update_ai::Proposing::offered(&proposal);
        if offered > 0 {
            let name = taskproxy::shell_view::open_project(&self.app).map(|p| p.name).unwrap_or_else(|| String::from("This project"));
            self.alerts.push((format!("{name}'s files show {offered} requirement{} Setup doesn't list yet: open Setup to review {}.", if offered == 1 { "" } else { "s" }, if offered == 1 { "it" } else { "them" }), String::from("info")));
            self.detected = Some(proposal);
        }
    }

    fn load(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project == self.project {
            return;
        }
        self.first_check = project.clone();
        self.project = project;
        self.checked = None;
        self.saves.reset();
        self.editing = None;
        self.form = None;
        // (A Delete asked about in the project before is that one's: Yes here would delete this one's like it)
        self.confirm_delete = None;
        self.suggesting = false;
        self.proposing = None;
        self.detecting = false;
        self.detected = None;
        self.detect_note = None;
        self.script_note = None;
        // (Its alert was the project before's: alerts stay with the project they're for)
        self.note = None;
        self.writing = false;
        self.choosing_format = None;
        self.replacing = None;
        self.check();
        // (What the project's files show it needs, found as it opens: read only, nothing sent)
        self.detect(false);
    }

    /// Every frame, wherever the window is: a project opened is checked, and what it's missing said once.
    pub fn watch(&mut self) {
        self.load();
        self.receive();
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Checked(project, result, has_file) => {
                    if self.project.as_deref() == Some(project.as_str()) {
                        self.checking = false;
                        self.has_file = has_file;
                        if self.first_check.take().as_deref() == Some(project.as_str())
                            && let Ok(checked) = &result
                        {
                            let name = taskproxy::shell_view::open_project(&self.app).map(|p| p.name).unwrap_or_else(|| String::from("This project"));
                            if let Some(said) = missing_said(&name, checked) {
                                self.alerts.push((said, String::from("warning")));
                            }
                        }
                        self.checked = Some(result);
                    }
                }
                Incoming::Ended => self.check(),
                Incoming::Missing(said) => self.alerts.push((said, String::from("warning"))),
                Incoming::Note(text, variant) if !text.is_empty() => self.note = Some((text, variant)),
                Incoming::Note(..) => {}
                // (A save answered once another project opened is said nowhere: it cleared that project's requirements
                // found on opening, and said they were saved there)
                Incoming::Saved(project, _) if project != self.project => {}
                Incoming::Saved(_, result) => match self.saves.answered(result) {
                    crate::save_conflict::Answered::Saved(Some(next)) => self.send(next),
                    crate::save_conflict::Answered::Saved(None) => {
                        // (What the files showed is looked at again with Detect Requirements, against what's saved now)
                        self.detected = None;
                        self.note = Some((String::from("Requirements saved."), "success"));
                        self.check();
                    }
                    crate::save_conflict::Answered::Conflict => self.note = None,
                    crate::save_conflict::Answered::Failed(err) => {
                        self.note = Some((format!("The requirements couldn't be saved: {err}"), "danger"));
                        // (What the file holds listed again, in place of the change that wasn't saved)
                        self.check();
                    }
                },
                Incoming::Suggested(project, result) => self.suggested(project, result),
                Incoming::Detected(project, result, open) => self.detected_now(project, result, open),
                Incoming::Wrote(project, result) => self.wrote(project, result),
                Incoming::Listed(project, listed, hash) => {
                    // (While a save is on its way, or refused, the dialogs keep building on the screen's own change)
                    if self.project.as_deref() == Some(project.as_str()) && !self.saves.saving() && self.saves.conflict.is_none() {
                        self.listed = listed;
                        self.saves.read(&hash);
                    }
                }
            }
        }
    }

    /// Runs a requirement's install step, or a configure step, in Terminals (one at a time, queued): its PowerShell,
    /// which Proxy Terminal runs as the translation shown where PowerShell isn't installed.
    fn install(&mut self, name: &str, command: &str) {
        let terminal = terminal_of(name);
        let request = json!({ "terminalId": terminal, "scriptContent": command, "args": [], "inSeparateWindow": false, "queue": true, "isPageScript": false });
        let started = terminal.clone();
        self.call("run_script", request, move |r| match r {
            Ok(_) => Incoming::Note(format!("Installing {}: see Terminals.", started.trim_start_matches("Setup: ")), "info"),
            Err(err) => Incoming::Note(format!("{started} couldn't start: {err}"), "danger"),
        });
        self.started = Some(terminal);
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load();
        self.receive();
        let wake = self.wake.clone();
        if let Some(steps) = self.trust.ui(ui, &self.app, &wake) {
            for (name, command) in steps {
                self.install(&name, &command);
            }
        }
        let rows: Option<Vec<Value>> = match &self.checked {
            Some(Ok(checked)) if self.project.is_some() => Some(checked["requirements"].as_array().cloned().unwrap_or_default()),
            _ => None,
        };
        let configure: Vec<Value> = match &self.checked {
            Some(Ok(checked)) => checked["configure"].as_array().cloned().unwrap_or_default(),
            _ => Vec::new(),
        };
        // Its file, when there is one, Detect Requirements and Write Setup Script, then Add Requirement at the right
        let has_file = rows.is_some() && self.has_file;
        let mut actions = Vec::new();
        if has_file {
            actions.push(crate::widgets::Action::icon("Open setup.json", "file", "secondary"));
        }
        if rows.is_some() {
            actions.push(crate::widgets::Action::icon(DETECT, "magnifying-glass", "secondary").enabled(!self.detecting));
            actions.push(crate::widgets::Action::icon(WRITE_SCRIPT, "save", "secondary").enabled(!self.writing && self.has_file));
            actions.push(crate::widgets::Action::icon("Add Requirement", "plus", "success"));
        }
        let pressed = crate::layout::screen_header(ui, "Setup", Some("What the project needs on a computer, checked on this one, with a script to install what's missing and configure the project."), &actions);
        let mut at = 0;
        if has_file {
            if pressed[0].clicked() {
                crate::files::open_in_files(&self.app, SETUP_FILE);
                self.open_file = Some(SETUP_FILE.to_string());
            }
            at += 1;
        }
        if rows.is_some() {
            ui.tooltip(&pressed[at], "Read the project's files (manifests, toolchain files, scripts) for what it needs, without AI: nothing is sent anywhere.");
            if pressed[at].clicked() {
                self.detect(true);
            }
            ui.tooltip(&pressed[at + 1], if self.has_file { "Save the whole setup as one script in the project, which installs what's missing and configures the project." } else { "Add a requirement first." });
            if pressed[at + 1].clicked() && self.has_file {
                self.write_script(None, false);
            }
            if pressed[at + 2].clicked() {
                self.open_editor(None, &Requirement::default());
            }
        }
        if self.project.is_none() {
            ui.wrapped_label("Open a project to see what it needs.");
            return;
        }
        // What the header's buttons said, by them
        if self.detecting && self.detected.is_none() {
            ui.weak("Reading the project's files for what it needs…");
        }
        for note in [&mut self.detect_note, &mut self.script_note] {
            if let Some((text, variant)) = note.clone()
                && crate::widgets::alert(ui, &text, variant, true)
            {
                *note = None;
            }
        }
        if self.suggesting {
            ui.weak(update_ai::UPDATING);
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        // A save refused as the setup file changed since it was read: Reload or Save Anyway
        match self.saves.ui(ui, SETUP_FILE) {
            Some(crate::save_conflict::Choice::Reload) => self.check(),
            Some(crate::save_conflict::Choice::SaveAnyway) => {
                if let Some(next) = self.saves.save_anyway() {
                    self.send(next);
                }
            }
            None => {}
        }
        // What the files showed on opening, to review
        if let Some(found) = &self.detected {
            let offered = update_ai::Proposing::offered(found);
            let said = format!("The project's files show {offered} requirement{} not listed here yet, or listed with another version.", if offered == 1 { "" } else { "s" });
            let (_, pressed) = crate::widgets::action_row(ui, |ui| ui.wrapped_label(&said), &[crate::widgets::Action::icon("Review Detected Requirements", "eye", "info")]);
            if pressed[0].clicked()
                && let (Some(project), Some(found)) = (self.project.clone(), self.detected.take())
            {
                self.proposing = Some(update_ai::Proposing::found(project, found));
            }
        }
        let rows = match (&self.checked, rows) {
            (_, Some(rows)) => rows,
            (Some(Err(err)), _) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            _ => {
                ui.weak("Checking this computer…");
                return;
            }
        };
        let listed = self.listed.clone();
        self.editor_ui(ui, &listed);
        self.delete_ui(ui, &listed);
        self.proposal_ui(ui);
        self.write_ui(ui);
        if rows.is_empty() {
            let what = format!("A requirement is what this project needs on a computer, saved in {SETUP_FILE}: tools with the versions it takes (.NET, Node.js, PowerShell, Git, Docker, Python, Rust, Go and the tools installed with them are ready-made, chosen from a list), other programs, PowerShell modules, variables that must have a value, files that must exist, and ports that must be free. Everyone who opens the project then sees here what their computer is missing, with a script to install it. {DETECT} finds them from the project's files.");
            if crate::layout::empty_state(ui, "No requirements yet", &what, Some(crate::widgets::Action::icon("Add Requirement", "plus", "success"))) {
                self.open_editor(None, &Requirement::default());
            }
            return;
        }
        // (A step from the project's own files asks to trust the project before it runs, when it isn't yet)
        let trusted = taskproxy::shell_view::open_project_trusted(&self.app);
        let needs_trust = |r: &Value| !trusted && r["own"] == true;
        // How many are ready, with Check Again and Install All at the right
        let pending: Vec<(String, String)> = rows.iter().filter(|r| r["install"].as_str().is_some()).map(|r| (r["name"].as_str().unwrap_or_default().to_string(), r["install"].as_str().unwrap_or_default().to_string())).collect();
        let pending_needs_trust = rows.iter().any(|r| r["install"].as_str().is_some() && needs_trust(r));
        let ready = rows.iter().filter(|r| r["state"] == "met").count();
        let (_, pressed) = crate::layout::toolbar(
            ui,
            |ui| {
                crate::widgets::row_label(ui, &format!("{ready} of {} ready on this computer", rows.len()));
            },
            &[crate::widgets::Action::icon("Check Again", "refresh", "secondary").enabled(!self.checking), crate::widgets::Action::icon("Install All", "download", "primary").enabled(!pending.is_empty())],
        );
        if pressed[0].clicked() && !self.checking {
            self.check();
        }
        if pressed[1].clicked() {
            if pending_needs_trust {
                self.trust.ask(pending);
            } else {
                for (name, command) in pending {
                    self.install(&name, &command);
                }
            }
        }
        let mut edit = None;
        let mut install: Option<(String, String, bool)> = None;
        let mut page = None;
        let mut variables = false;
        crate::layout::page_scroll_area(ui, "setup", |ui| {
            for (i, r) in rows.iter().enumerate() {
                let name = r["name"].as_str().unwrap_or_default().to_string();
                let (said, variant) = state_text(r["state"].as_str().unwrap_or_default());
                if i > 0 {
                    ui.add_space(crate::layout::ROW_GAP);
                }
                ui.push_id(("requirement", i), |ui| {
                    crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, None, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            crate::widgets::row_strong(ui, &name);
                            crate::widgets::badge(ui, said, variant);
                        });
                        ui.weak(&format!("Needs {}; found {}.", r["needs"].as_str().unwrap_or_default(), r["found"].as_str().unwrap_or_default()));
                        let run_tip = if needs_trust(r) { "Run the script in Terminals, once you trust the project it comes from" } else { "Run the script in Terminals" };
                        // The script that installs it, to read before it runs, with Run on its bar
                        if let Some(shown) = r["shown"].as_str() {
                            if r["admin"] == true {
                                ui.small("Needs administrator rights: the system asks for your password in Terminals.");
                            }
                            let run = format!("Run {name}'s install script");
                            if crate::webui_md::script_ui(ui, r["language"].as_str().unwrap_or("pwsh"), &format!("{name}'s install script"), shown, Some((&run, run_tip)))
                                && let Some(command) = r["install"].as_str()
                            {
                                install = Some((name.clone(), command.to_string(), needs_trust(r)));
                            }
                        }
                        // Its install page, Edit (where Delete is), then Install or Update last
                        let install_page = format!("Open {name}'s Install Page");
                        let step = if r["state"] == "version" { format!("Update {name}") } else { format!("Install {name}") };
                        let mut actions = Vec::new();
                        if r["page"].as_str().is_some() {
                            actions.push(crate::widgets::Action::icon(&install_page, "link", "secondary"));
                        }
                        if listed.get(i).is_some() {
                            actions.push(crate::widgets::Action::icon("Edit", "pencil", "secondary"));
                        }
                        if r["install"].as_str().is_some() {
                            actions.push(crate::widgets::Action::icon(&step, "download", "primary"));
                        }
                        let (_, pressed) = crate::widgets::action_row(ui, |_| {}, &actions);
                        let mut at = 0;
                        if r["page"].as_str().is_some() {
                            if pressed[at].clicked() {
                                page = r["page"].as_str().map(String::from);
                            }
                            at += 1;
                        }
                        if listed.get(i).is_some() {
                            ui.access(&pressed[at], fabric_ui::Role::Button, &format!("Edit {name}"));
                            if pressed[at].clicked() {
                                edit = Some(i);
                            }
                            at += 1;
                        }
                        if let Some(command) = r["install"].as_str() {
                            ui.tooltip(&pressed[at], run_tip);
                            if pressed[at].clicked() {
                                install = Some((name.clone(), command.to_string(), needs_trust(r)));
                            }
                        }
                    });
                });
            }
            // Then the steps that configure the project, each a script to read before it runs
            if !configure.is_empty() {
                crate::layout::section(ui, "Configure the project", Some("Once its tools are installed: each step's script is shown before it runs in Terminals."), |_| {});
            }
            for (i, step) in configure.iter().enumerate() {
                let title = step["title"].as_str().unwrap_or_default().to_string();
                if i > 0 {
                    ui.add_space(crate::layout::ROW_GAP);
                }
                ui.push_id(("configure", i), |ui| {
                    crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, None, |ui| {
                        crate::widgets::row_strong(ui, &title);
                        ui.wrapped_label(step["about"].as_str().unwrap_or_default());
                        if step["admin"] == true {
                            ui.small("May need administrator rights: the system asks for your password in Terminals.");
                        }
                        let asks = needs_trust(step);
                        let run_tip = if asks { "Run the script in Terminals, once you trust the project whose code it runs" } else { "Run the script in Terminals" };
                        if let Some(shown) = step["shown"].as_str() {
                            let run = format!("Run script: {title}");
                            if crate::webui_md::script_ui(ui, step["language"].as_str().unwrap_or("pwsh"), &format!("{title}: script"), shown, Some((&run, run_tip)))
                                && let Some(script) = step["script"].as_str()
                            {
                                install = Some((title.clone(), script.to_string(), asks));
                            }
                        }
                        // Variables (where its values go), then Run at the right
                        let mut actions = Vec::new();
                        let link = step["link"] == "variables";
                        if link {
                            actions.push(crate::widgets::Action::icon("Open Variables", "key", if step["script"].as_str().is_some_and(|s| !s.is_empty()) { "secondary" } else { "primary" }));
                        }
                        let script = step["script"].as_str().filter(|s| !s.is_empty());
                        if script.is_some() {
                            actions.push(crate::widgets::Action::icon("Run", "play", "primary"));
                        }
                        let (_, pressed) = crate::widgets::action_row(ui, |_| {}, &actions);
                        if link {
                            ui.access(&pressed[0], fabric_ui::Role::Button, &format!("Open Variables for {title}"));
                            if pressed[0].clicked() {
                                variables = true;
                            }
                        }
                        if let (Some(script), Some(run)) = (script, pressed.last()) {
                            ui.access(run, fabric_ui::Role::Button, &format!("Run {title}"));
                            ui.tooltip(run, run_tip);
                            if run.clicked() {
                                install = Some((title.clone(), script.to_string(), asks));
                            }
                        }
                    });
                });
            }
        });
        if variables {
            self.open_variables = true;
        }
        if let Some(page) = page {
            self.call("open_url", json!({ "url": page }), |r| match r {
                Ok(_) => Incoming::Note(String::new(), "info"),
                Err(err) => Incoming::Note(err, "danger"),
            });
        }
        if let Some(i) = edit
            && let Some(found) = listed.get(i)
        {
            self.open_editor(Some(i), &found.clone());
        }
        match install {
            Some((name, command, true)) => self.trust.ask(vec![(name, command)]),
            Some((name, command, false)) => self.install(&name, &command),
            None => {}
        }
    }

    /// Write Setup Script's dialogs: the format chosen when the project's scripts don't say (Cancel at the left, Write
    /// at the right), and whether to replace the script that's there (Cancel at the left, Replace at the right).
    fn write_ui(&mut self, ui: &mut Ui) {
        if let Some(mut at) = self.choosing_format.take() {
            let mut open = true;
            let labels: Vec<&str> = FORMATS.iter().map(|(_, l)| *l).collect();
            let answer = crate::layout::DialogForm::new(WRITE_SCRIPT, &[crate::widgets::Action::icon("Write", "save", "success")]).width(560.0).show(ui, &mut open, |ui| {
                ui.wrapped_label("The project has scripts of both kinds, or none: choose which the setup script is. PowerShell's runs wherever PowerShell is installed; Proxy Terminal's runs in Task Proxy, or with Proxy Terminal's own program.");
                crate::widgets::select_with(ui, "Write it as", &mut at, &labels, &["terminal", "terminal"], fabric_ui::TileSelect::default());
            });
            if answer.pressed == Some(0) {
                self.write_script(Some(FORMATS[at.min(FORMATS.len() - 1)].0), false);
            } else if open && answer.stays_open() {
                self.choosing_format = Some(at);
            }
        }
        if let Some(format) = self.replacing.clone() {
            let mut open = true;
            let path = if format == "proxsh" { taskproxy::services::setup_script::PROXSH_PATH } else { taskproxy::services::setup_script::PS1_PATH };
            if let Some(yes) = ui.confirm_dialog(&mut open, "Replace Setup Script", &format!("{path} is there already. Replace it with the setup written from the requirements now? What's in it now is lost unless it's committed."), "Replace", "Cancel") {
                self.replacing = None;
                if yes {
                    self.write_script(Some(&format), true);
                }
            } else if !open {
                self.replacing = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use std::time::{Duration, Instant};

    /// A Delete asked about in one project stayed asked once another opened, and Yes deleted that one's requirement
    /// like it.
    #[test]
    fn a_delete_asked_about_in_another_project_is_not_asked_here() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = SetupPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/projects/before"));
        page.confirm_delete = Some(Requirement { tool: String::from("git"), ..Default::default() });
        page.load();
        assert!(page.confirm_delete.is_none());
    }

    /// Requirements saved in one project, answered once another opened, say nothing there and leave what its files
    /// showed on opening to review (the answer cleared it and said "Requirements saved.").
    #[test]
    fn a_save_answered_after_another_project_opened_leaves_it_alone() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = SetupPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/projects/now"));
        page.detected = Some(taskproxy::services::setup_suggest::Proposal::default());
        page.inbox.lock().unwrap().push(Incoming::Saved(Some(String::from("/projects/before")), Ok(String::from("theirs"))));
        page.receive();
        assert!(page.detected.is_some() && page.note.is_none(), "{:?}", page.note);
    }

    #[test]
    fn states_read_as_people_say_them() {
        assert_eq!(state_text("met"), ("Ready", "success"));
        assert_eq!(state_text("missing"), ("Missing", "danger"));
        assert_eq!(state_text("version"), ("Wrong version", "warning"));
        assert_eq!(terminal_of("Node.js"), "Setup: Node.js");
        let checked = json!({ "requirements": [{ "name": "Node.js", "state": "version", "needs": "22 or later" }, { "name": "Git", "state": "met" }, { "name": "Tool", "state": "untrusted" }] });
        assert_eq!(missing_said("Shop", &checked).as_deref(), Some("Shop needs Node.js (22 or later) on this computer: open Setup among its screens to install it."));
        assert_eq!(missing_said("Shop", &json!({ "requirements": [] })), None);
    }

    /// The page checks the project's requirements on this computer: a tool too old offers its update, and one ready
    /// says so.
    /// A script starting without a requirement that names it is said in the alerts, from wherever it was run.
    /// A link opened says nothing: no empty note (it showed an empty alert).
    #[test]
    fn an_empty_note_shows_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = SetupPage::new(app, Arc::new(|| {}));
        page.inbox.lock().unwrap().push(Incoming::Note(String::new(), "info"));
        page.receive();
        assert!(page.note.is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_script_started_without_what_it_needs_is_said_in_the_alerts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join("build.ps1"), "dotnet build\n").unwrap();
        std::fs::write(root.join(SETUP_FILE), r#"{ "requirements": [{ "tool": "dotnet", "scripts": ["build.ps1"] }] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        let _runs = crate::testing::play_pwsh(&app, |_, _| 0);
        let mut page = SetupPage::new(app.clone(), Arc::new(|| {}));
        page.watch();
        taskproxy::commands::from_window(&app, "taskproxy", "run_script", Args::new(json!({ "terminalId": "build.ps1", "args": [] })).unwrap()).await.unwrap();
        let started = Instant::now();
        // (Beside what the project's check on opening says)
        while !page.alerts.iter().any(|(said, _)| said.starts_with("build.ps1 needs .NET SDK (any version)")) {
            assert!(started.elapsed() < Duration::from_secs(60), "no alert: {:?}", page.alerts);
            page.watch();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn requirements_are_checked_and_a_tool_too_old_offers_its_update() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(SETUP_FILE), r#"{ "requirements": [{ "tool": "node", "min": "22", "install": { "windows": "echo node", "macos": "echo node", "linux": "echo node" } }, { "tool": "git" }] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        let played = taskproxy::os::play(&app);
        played.program("node", |mut call| {
            call.print("v20.1.0\n");
            0
        });
        played.program("git", |mut call| {
            call.print("git version 2.47.1\n");
            0
        });
        let page = std::rc::Rc::new(std::cell::RefCell::new(SetupPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 900.0)).step();
        let started = Instant::now();
        while h.query(Role::Button, "Update Node.js").is_none() {
            assert!(started.elapsed() < Duration::from_secs(60), "{}", h.tree().dump());
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        h.get_label("1 of 2 ready on this computer");
        // (Its file looked for with the check, never on the window's thread: it was every frame)
        h.get(Role::Button, "Open setup.json");
        assert_eq!(FILE_LOOKS.with(std::cell::Cell::get), 0);
        h.get_label("Needs 22 or later; found 20.1.0.");
        h.click(Role::Button, "Update Node.js").step();
        assert_eq!(page.borrow().started.as_deref(), Some("Setup: Node.js"));
        assert_eq!(page.borrow().alerts.len(), 1, "what's missing is said once: {:?}", page.borrow().alerts);
    }

    /// The AI Guide's Build the Requirements: the project's files go to the played model, its proposal shows in a dialog with the new and
    /// changed ones checked and the one it didn't find unchecked; one unchecked, Apply saves the rest beside what was
    /// listed, and the page checks again.
    #[tokio::test(flavor = "multi_thread")]
    async fn update_with_ai_proposes_requirements_and_saves_only_those_checked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join("package.json"), r#"{ "engines": { "node": ">=22" } }"#).unwrap();
        std::fs::write(root.join(SETUP_FILE), r#"{ "requirements": [{ "tool": "node", "min": "20" }, { "port": 8080 }] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        let on = json!({ "patch": { "set": { "app-trusted-projects": [path], "app-ai-integrations": { "setup": true } } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(on).unwrap()).await.unwrap();
        let providers = json!({ "settings": { "providers": [{ "name": "Played", "kind": "command", "command": "llm", "models": [{ "id": "opus", "name": "" }] }] } });
        taskproxy::commands::from_window(&app, "taskproxy", "ai_save_settings", Args::new(providers).unwrap()).await.unwrap();
        let asked = Arc::new(Mutex::new(String::new()));
        let seen = asked.clone();
        taskproxy::os::play(&app).pwsh(move |mut call| {
            *seen.lock().unwrap() = call.read_input();
            call.print(r#"[{ "tool": "node", "min": ">=22", "reason": "Its engines say so.", "source": "package.json" },
                { "tool": "dotnet", "min": "8", "reason": "A guess.", "source": "nowhere" },
                { "variable": "DATABASE_URL", "reason": "Read by the app.", "source": "package.json" }]"#);
            0
        });
        let page = std::rc::Rc::new(std::cell::RefCell::new(SetupPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1100.0, 1400.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "checked", &|h| h.query(Role::Button, "Edit Node.js").is_some());
        assert_eq!(page.borrow().guide_actions().iter().map(|(id, _, _)| *id).collect::<Vec<_>>(), vec![update_ai::BUILD]);
        page.borrow_mut().guide_run(update_ai::BUILD);
        h.step();
        until(&mut h, "the proposal", &|h| h.query(Role::Dialog, update_ai::TITLE).is_some());
        h.pass_time(1.0).steps(2);
        assert!(asked.lock().unwrap().contains("package.json"), "the project's files were sent");
        h.get_label("Changes: oldest version from 20 to 22.");
        h.get_label("Its engines say so. (from package.json)");
        assert_eq!(h.get(Role::CheckBox, ".NET SDK").toggled, Some(true.into()), "new ones start checked");
        assert_eq!(h.get(Role::CheckBox, "Remove Port 8080 free").toggled, Some(false.into()), "removals never start checked");
        assert_eq!(std::fs::read_to_string(root.join(SETUP_FILE)).unwrap(), r#"{ "requirements": [{ "tool": "node", "min": "20" }, { "port": 8080 }] }"#, "nothing saved yet");
        h.click(Role::CheckBox, ".NET SDK").steps(2);
        h.click(Role::Button, "Apply").step();
        let started = Instant::now();
        loop {
            let saved: Value = serde_json::from_str(&std::fs::read_to_string(root.join(SETUP_FILE)).unwrap()).unwrap();
            if saved["requirements"].as_array().is_some_and(|r| r.len() == 3) {
                assert_eq!(saved["requirements"], json!([{ "tool": "node", "min": "22" }, { "port": 8080 }, { "variable": "DATABASE_URL" }]));
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{saved}");
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        until(&mut h, "saved and checked again", &|h| h.query(Role::Label, "Requirements saved.").is_some() && h.query(Role::Button, "Edit DATABASE_URL").is_some());
        assert!(h.query(Role::Dialog, update_ai::TITLE).is_none());
    }

    /// Without Setup turned on in Use AI For, building with AI says where to turn it on, and asks nothing; with no
    /// project open, the AI Guide is offered nothing here.
    #[tokio::test(flavor = "multi_thread")]
    async fn update_with_ai_says_where_to_turn_it_on() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = SetupPage::new(app.clone(), Arc::new(|| {}));
        assert!(page.guide_actions().is_empty());
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        page.guide_run(update_ai::BUILD);
        assert!(!page.suggesting);
        assert_eq!(page.note, Some((String::from(taskproxy::services::setup_suggest::SETUP_OFF), "warning")));
    }

    /// A requirement is added in its dialog from choices: a tool from those Task Proxy knows, and a script of the
    /// project's that needs it; then edited into a variable chosen from the project's, and deleted from its Edit dialog
    /// after asking.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_requirement_is_added_and_edited_from_choices() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/Build.ps1"), "dotnet build").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        let values = json!({ "id": id, "patch": { "set": { "API_KEY": "x" } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", Args::new(values).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(SetupPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1400.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "checked", &|h| h.query(Role::Button, "Add Requirement").is_some());
        h.click(Role::Button, "Add Requirement").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::ComboBox, "Tool").steps(2);
        h.click(Role::ListBoxOption, ".NET SDK").steps(2);
        crate::path_picker::tests::choose_with(&mut h, "Choose Scripts That Need It", &["Build.ps1"], "Add");
        h.click(Role::Button, "Save Requirement").step();
        until(&mut h, "saved", &|h| h.query(Role::Button, "Edit .NET SDK").is_some());
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(root.join(SETUP_FILE)).unwrap()).unwrap();
        assert_eq!(saved["requirements"][0], json!({ "tool": "dotnet", "scripts": ["scripts/Build.ps1"] }));
        h.click(Role::Button, "Edit .NET SDK").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::ComboBox, "What the project needs").steps(2);
        h.click(Role::ListBoxOption, "A variable with a value").steps(2);
        h.click(Role::ComboBox, "Variable").steps(2);
        h.click(Role::ListBoxOption, "API_KEY").steps(2);
        h.click(Role::Button, "Save Requirement").step();
        let started = Instant::now();
        loop {
            let saved: Value = serde_json::from_str(&std::fs::read_to_string(root.join(SETUP_FILE)).unwrap()).unwrap();
            if saved["requirements"][0]["variable"] == "API_KEY" {
                assert_eq!(saved["requirements"][0], json!({ "variable": "API_KEY", "scripts": ["scripts/Build.ps1"] }));
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{saved}");
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        // Deleted from its Edit dialog, asked first, leaving what requirements are for
        until(&mut h, "saved and checked again", &|h| h.query(Role::Button, "Edit API_KEY").is_some() && h.query(Role::Label, "Requirements saved.").is_some());
        h.click(Role::Button, "Edit API_KEY").step();
        h.pass_time(1.0).steps(2);
        until(&mut h, "the Edit dialog", &|h| h.query(Role::Dialog, "Edit Requirement").is_some());
        h.click(Role::Button, "Delete Requirement").step();
        h.pass_time(1.0).steps(2);
        assert!(page.borrow().editing.is_none(), "the Edit dialog closed for the question");
        h.get(Role::AlertDialog, "Delete Requirement");
        h.click(Role::Button, "Delete").step();
        until(&mut h, "deleted", &|h| h.query(Role::Label, "No requirements yet").is_some());
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(root.join(SETUP_FILE)).unwrap()).unwrap();
        assert_eq!(saved["requirements"], json!([]));
    }

    /// A requirement saved after the setup file changed on disk (a pull) is refused and shown as a conflict by the
    /// screen's saves, the file left as it is; Reload (asked first) lists the file's requirements, and Save Anyway
    /// writes the change over the file.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_save_over_a_setup_file_changed_since_is_a_conflict_until_reloaded_or_saved_anyway() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(SETUP_FILE), r#"{"requirements":[{"tool":"git"}]}"#).unwrap();
        let app = opened(&root, &dir.path().join("data"), false).await;
        let page = std::rc::Rc::new(std::cell::RefCell::new(SetupPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1400.0)).step();
        until(&mut h, "listed", &|h| h.query(Role::Button, "Edit Git").is_some());
        until(&mut h, "read", &|_| page.borrow().listed.len() == 1);
        let add_dotnet = |h: &mut Harness<'_>| {
            h.click(Role::Button, "Add Requirement").step();
            h.pass_time(1.0).steps(2);
            h.click(Role::ComboBox, "Tool").steps(2);
            h.click(Role::ListBoxOption, ".NET SDK").steps(2);
            h.click(Role::Button, "Save Requirement").step();
        };
        // A pull adds Node.js meanwhile
        let theirs = r#"{"requirements":[{"tool":"git"},{"tool":"node"}]}"#;
        std::fs::write(root.join(SETUP_FILE), theirs).unwrap();
        add_dotnet(&mut h);
        until(&mut h, "the conflict", &|h| h.query(Role::Button, "Save Anyway").is_some());
        assert_eq!(std::fs::read_to_string(root.join(SETUP_FILE)).unwrap(), theirs, "nothing written over it");
        assert_eq!(page.borrow().listed.len(), 2, "the change kept until chosen");
        // Reload asks first, then lists what the file holds
        h.click(Role::Button, "Reload").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Discard My Change").step();
        until(&mut h, "read again", &|h| h.query(Role::Button, "Edit Node.js").is_some() && h.query(Role::Button, "Save Anyway").is_none());
        assert_eq!(page.borrow().listed.iter().map(|r| r.tool.as_str()).collect::<Vec<_>>(), ["git", "node"]);
        assert_eq!(std::fs::read_to_string(root.join(SETUP_FILE)).unwrap(), theirs);
        // Changed again meanwhile: Save Anyway writes the change over it
        std::fs::write(root.join(SETUP_FILE), r#"{"requirements":[{"tool":"python"}]}"#).unwrap();
        add_dotnet(&mut h);
        until(&mut h, "the conflict again", &|h| h.query(Role::Button, "Save Anyway").is_some());
        h.click(Role::Button, "Save Anyway").step();
        until(&mut h, "saved anyway", &|h| h.query(Role::Label, "Requirements saved.").is_some());
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(root.join(SETUP_FILE)).unwrap()).unwrap();
        assert_eq!(saved["requirements"], json!([{ "tool": "git" }, { "tool": "node" }, { "tool": "dotnet" }]));
    }

    /// A project opened in a test, its page drawn by a harness; trusted when `trusted`.
    async fn opened(root: &std::path::Path, data: &std::path::Path, trusted: bool) -> AppCtx {
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(data.to_path_buf()), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        if trusted {
            let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
            taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        }
        app
    }

    fn until(h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool) {
        let started = Instant::now();
        while !done(h) {
            assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
            crate::ui::settle(h);
            std::thread::sleep(Duration::from_millis(5));
        }
        crate::ui::settle(h);
    }

    /// Opening a project finds what its files show it needs (said, to review); Detect Requirements opens the dialog
    /// with the new and changed ones checked and the one no longer found unchecked; Apply saves only what's checked.
    /// An untrusted project's files are read the same, and nothing of it is run.
    #[tokio::test(flavor = "multi_thread")]
    async fn detect_requirements_proposes_what_the_files_show_and_saves_only_those_checked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join("package.json"), r#"{ "engines": { "node": ">=22" }, "packageManager": "pnpm@9.1.0" }"#).unwrap();
        std::fs::write(root.join("go.mod"), "module example.com/x\n\ngo 1.22\n").unwrap();
        std::fs::write(root.join(SETUP_FILE), r#"{ "requirements": [{ "tool": "node", "min": "20" }, { "tool": "docker" }] }"#).unwrap();
        let app = opened(&root, &dir.path().join("data"), false).await;
        let played = taskproxy::os::play(&app);
        let page = std::rc::Rc::new(std::cell::RefCell::new(SetupPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1100.0, 1400.0)).step();
        until(&mut h, "found on opening", &|h| h.query(Role::Button, "Review Detected Requirements").is_some());
        assert!(page.borrow().alerts.iter().any(|(said, _)| said == "repo's files show 3 requirements Setup doesn't list yet: open Setup to review them."), "{:?}", page.borrow().alerts);
        h.click(Role::Button, DETECT);
        until(&mut h, "the dialog", &|h| h.query(Role::Dialog, update_ai::DETECTED_TITLE).is_some());
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        h.get_label("Changes: oldest version from 20 to 22.");
        h.get_label("package.json's packageManager is pnpm@9.1.0 (from package.json)");
        assert_eq!(h.get(Role::CheckBox, "Go").toggled, Some(true.into()), "new ones start checked");
        assert_eq!(h.get(Role::CheckBox, "Remove Docker").toggled, Some(false.into()), "removals never start checked");
        h.click(Role::CheckBox, "Go");
        h.click(Role::CheckBox, "Remove Docker");
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Apply");
        let started = Instant::now();
        loop {
            let saved: Value = serde_json::from_str(&std::fs::read_to_string(root.join(SETUP_FILE)).unwrap()).unwrap();
            if saved["requirements"] != json!([{ "tool": "node", "min": "20" }, { "tool": "docker" }]) {
                assert_eq!(saved["requirements"], json!([{ "tool": "node", "min": "22" }, { "tool": "pnpm", "min": "9.1.0" }]));
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{saved}");
            crate::ui::settle(&mut h);
        }
        until(&mut h, "saved", &|h| h.query(Role::Label, "Requirements saved.").is_some());
        assert!(h.query(Role::Button, "Review Detected Requirements").is_none(), "reviewed");
        assert!(played.calls().iter().all(|c| c.program != "pwsh"), "nothing of the project's run: {:?}", played.calls());
    }

    /// Each requirement missing shows the script that installs it, to read first; the steps that configure the
    /// project each show theirs with Run, which runs it in Terminals, and a variable to set opens Variables.
    #[tokio::test(flavor = "multi_thread")]
    async fn install_and_configure_scripts_are_shown_before_they_run() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(".env.example"), "API_TOKEN=\n").unwrap();
        std::fs::write(root.join(SETUP_FILE), r#"{ "requirements": [{ "tool": "git" }, { "variable": "API_TOKEN" }, { "file": ".env" }] }"#).unwrap();
        let app = opened(&root, &dir.path().join("data"), true).await;
        let played = taskproxy::os::play(&app);
        played.set_os_release("ID=ubuntu\nID_LIKE=debian\n");
        let _runs = crate::testing::play_pwsh_on(&played, |_, _| 0);
        let page = std::rc::Rc::new(std::cell::RefCell::new(SetupPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1100.0, 2400.0)).step();
        until(&mut h, "checked", &|h| h.query(Role::Button, "Install Git").is_some() && h.query(Role::Button, "Run Create .env from .env.example").is_some());
        h.get_label("Git's install script");
        if cfg!(target_os = "linux") {
            h.get_label("Needs administrator rights: the system asks for your password in Terminals.");
        }
        h.get_label("Create .env from .env.example: script");
        h.click(Role::Button, "Run Create .env from .env.example");
        crate::ui::settle(&mut h);
        assert_eq!(page.borrow().started.as_deref(), Some("Setup: Create .env from .env.example"));
        h.click(Role::Button, "Open Variables for Set API_TOKEN in Variables");
        crate::ui::settle(&mut h);
        assert!(page.borrow().open_variables);
    }

    /// Each script shown has a play button on its bar, as a page's has, that runs it as the button below does, asking
    /// to trust the project first where that does; without PowerShell too, where they're `proxsh` blocks (2026-12-27:
    /// they had only Copy).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_shown_script_runs_from_its_play_button() {
        for own in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("repo");
            std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
            std::fs::write(root.join(".env.example"), "A=\n").unwrap();
            let step = "echo own";
            let git = if own { json!({ "tool": "git", "install": { "linux-apt": step, "linux": step, "windows": step, "macos": step } }) } else { json!({ "tool": "git" }) };
            std::fs::write(root.join(SETUP_FILE), json!({ "requirements": [git, { "file": ".env" }] }).to_string()).unwrap();
            let app = opened(&root, &dir.path().join("data"), !own).await;
            let played = taskproxy::os::play(&app);
            played.set_os_release("ID=ubuntu\nID_LIKE=debian\n");
            let page = std::rc::Rc::new(std::cell::RefCell::new(SetupPage::new(app.clone(), Arc::new(|| {}))));
            let drawn = page.clone();
            let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
            h.set_size(vec2(1100.0, 2400.0)).step();
            until(&mut h, "checked", &|h| h.query(Role::Button, "Run Git's install script").is_some() && h.query(Role::Button, "Run script: Create .env from .env.example").is_some());
            assert!(page.borrow().checked.as_ref().unwrap().as_ref().unwrap()["requirements"][0]["language"] == "proxsh");
            h.click(Role::Button, "Run Git's install script");
            crate::ui::settle(&mut h);
            if own {
                until(&mut h, "asked", &|h| h.query(Role::Button, "Trust Project").is_some());
                assert!(page.borrow().started.is_none(), "nothing runs until it's trusted");
                continue;
            }
            assert_eq!(page.borrow().started.as_deref(), Some("Setup: Git"));
            h.click(Role::Button, "Run script: Create .env from .env.example");
            crate::ui::settle(&mut h);
            assert_eq!(page.borrow().started.as_deref(), Some("Setup: Create .env from .env.example"));
        }
    }

    /// A step from the project's own files, in a project not trusted yet, asks to trust it before it runs: Cancel runs
    /// nothing, Trust Project runs it (2026-12-12: its button was disabled, its tooltip saying to run one of the
    /// project's scripts).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_projects_own_step_asks_to_trust_it_then_runs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        let own = "echo own";
        std::fs::write(root.join(SETUP_FILE), json!({ "requirements": [{ "tool": "git", "min": "99", "install": { "linux-apt": own, "linux": own, "windows": own, "macos": own } }] }).to_string()).unwrap();
        let app = opened(&root, &dir.path().join("data"), false).await;
        let played = taskproxy::os::play(&app);
        played.set_os_release("ID=ubuntu\nID_LIKE=debian\n");
        played.program("git", |mut call| {
            call.print("git version 2.0.0\n");
            0
        });
        let runs = crate::testing::play_pwsh_on(&played, |_, _| 0);
        let page = std::rc::Rc::new(std::cell::RefCell::new(SetupPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1100.0, 1600.0)).step();
        until(&mut h, "checked", &|h| h.query(Role::Button, "Update Git").is_some());
        h.click(Role::Button, "Update Git");
        until(&mut h, "asked", &|h| h.query(Role::Button, "Trust Project").is_some());
        h.click(Role::Button, "Cancel");
        until(&mut h, "cancelled", &|h| h.query(Role::Button, "Trust Project").is_none());
        assert!(page.borrow().started.is_none() && !taskproxy::shell_view::open_project_trusted(&app), "nothing ran");
        h.click(Role::Button, "Update Git");
        until(&mut h, "asked again", &|h| h.query(Role::Button, "Trust Project").is_some());
        h.click(Role::Button, "Trust Project");
        until(&mut h, "ran once trusted", &|_| runs.lock().unwrap().iter().any(|r| r.script.contains(own)));
        assert!(taskproxy::shell_view::open_project_trusted(&app));
    }

    /// Where PowerShell isn't installed, each script is shown as Proxy Terminal's, which is what runs it.
    #[test]
    fn scripts_show_as_proxy_terminals_without_powershell() {
        let checked = json!({ "pwsh": false, "requirements": [{ "install": "if (Get-Command git -ErrorAction SilentlyContinue) { Write-Host 'there' }" }], "configure": [{ "script": "" }, { "script": "Copy-Item -LiteralPath '.env.example' -Destination '.env'" }] });
        let shown = shown_scripts(checked);
        assert_eq!(shown["requirements"][0]["language"], "proxsh");
        assert!(shown["requirements"][0]["shown"].as_str().unwrap().contains("which --info git"), "{shown}");
        assert_eq!(shown["configure"][1]["shown"], "# proxsh: powershell\ncp \".env.example\" \".env\"");
        assert!(shown["configure"][0]["shown"].is_null(), "a step with nothing to run shows no script");
        let with = shown_scripts(json!({ "pwsh": true, "requirements": [{ "install": "winget install Git.Git" }] }));
        assert_eq!((with["requirements"][0]["language"].as_str(), with["requirements"][0]["shown"].as_str()), (Some("pwsh"), Some("winget install Git.Git")));
    }

    /// Write Setup Script asks the format when the project's scripts don't say, writes it, and asks before replacing
    /// it (Cancel keeps it).
    #[tokio::test(flavor = "multi_thread")]
    async fn write_setup_script_asks_its_format_and_before_replacing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(SETUP_FILE), r#"{ "requirements": [{ "tool": "git" }] }"#).unwrap();
        let app = opened(&root, &dir.path().join("data"), false).await;
        let page = std::rc::Rc::new(std::cell::RefCell::new(SetupPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1100.0, 1400.0)).step();
        until(&mut h, "checked", &|h| h.query(Role::Button, WRITE_SCRIPT).is_some_and(|b| !b.disabled));
        h.click(Role::Button, WRITE_SCRIPT);
        until(&mut h, "the format asked", &|h| h.query(Role::Dialog, WRITE_SCRIPT).is_some());
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        h.click(Role::ComboBox, "Write it as");
        crate::ui::settle(&mut h);
        h.click(Role::ListBoxOption, FORMATS[1].1);
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Write");
        until(&mut h, "written", &|h| h.query(Role::Label, "Wrote Setup.proxsh: the whole setup, safe to run again. Commit it with the project.").is_some());
        let prox = std::fs::read_to_string(root.join(taskproxy::services::setup_script::PROXSH_PATH)).unwrap();
        assert!(prox.contains("# Git: any version") && prox.contains("which"), "{prox}");
        // Again: the project's scripts are Proxy Terminal's now, and its file is there, so it's asked first
        std::fs::write(root.join(taskproxy::services::setup_script::PROXSH_PATH), "# mine\n").unwrap();
        h.click(Role::Button, WRITE_SCRIPT);
        until(&mut h, "asked to replace", &|h| h.query(Role::AlertDialog, "Replace Setup Script").is_some());
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Cancel");
        crate::ui::settle(&mut h);
        assert_eq!(std::fs::read_to_string(root.join(taskproxy::services::setup_script::PROXSH_PATH)).unwrap(), "# mine\n", "kept");
        h.click(Role::Button, WRITE_SCRIPT);
        until(&mut h, "asked again", &|h| h.query(Role::AlertDialog, "Replace Setup Script").is_some());
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Replace");
        let started = Instant::now();
        while std::fs::read_to_string(root.join(taskproxy::services::setup_script::PROXSH_PATH)).unwrap() == "# mine\n" {
            assert!(started.elapsed() < Duration::from_secs(60), "not replaced");
            crate::ui::settle(&mut h);
        }
    }

    /// Each remote screen makes its own: dropping it removes its event listener, while the app lives on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_setuppage_stops_listening() {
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
        let shown = crate::setup::SetupPage::new(app.clone(), wake);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "run-changed", serde_json::json!({ "terminalId": "Setup: node", "run": { "run": 1, "status": "Finished", "exitCode": 0 } }));
        assert!(woken_now() > before, "heard while shown");
        drop(shown);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "run-changed", serde_json::json!({ "terminalId": "Setup: node", "run": { "run": 2, "status": "Finished", "exitCode": 0 } }));
        assert_eq!(woken_now(), before, "not heard once dropped");
    }

    /// A run that says Finished again (its output cleared, say) is acted on once; the terminal's next run is heard.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_finishing_again_is_heard_once_by_setup() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = SetupPage::new(app.clone(), Arc::new(|| {}));
        let ended = |run: u64| taskproxy::shell_view::testing::send_event(&app, "run-changed", json!({ "projectId": "p", "terminalId": "Setup: node", "run": { "run": run, "status": "Finished", "exitCode": 1 } }));
        let heard = || page.inbox.lock().unwrap().len();
        ended(1);
        ended(1);
        assert_eq!(heard(), 1, "once for the run");
        ended(2);
        assert_eq!(heard(), 2, "the next run heard");
    }
}
