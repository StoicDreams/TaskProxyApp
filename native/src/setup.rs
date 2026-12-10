//! A project's Setup page (`/setup`): what it needs on a computer (`.taskproxy/setup.json`, see
//! `taskproxy::services::setup_checks`), each checked here and shown as met, missing or the wrong version with what
//! was found, an Install or Update step for a tool (run in Terminals, or its page opened), Install All, and each
//! checked again once its install ends. Requirements are added, edited and deleted (asked first) in a dialog of
//! choices (`setup_edit.rs`). The AI Guide (a tab of Tools) builds the requirements from the project's files
//! (`guide_actions`, `guide_run`), applied only as chosen in its dialog (`setup_ai.rs`).

#[path = "setup_edit.rs"]
mod edit;
#[path = "setup_ai.rs"]
mod update_ai;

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
    /// The requirements saved.
    Saved,
    /// The project's requirements as its file has them, for the dialog.
    Listed(String, Vec<Requirement>),
    /// A script started without what it needs (`setup-missing`): said in the alerts.
    Missing(String),
    /// What AI proposed for a project (`setup_suggest`).
    Suggested(String, Result<Value, String>),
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
    pub editing: Option<edit::Editing>,
    form: Option<edit::Form>,
    /// The requirement asked to be deleted, as its dialog had it (found again as it was when asked).
    confirm_delete: Option<Requirement>,
    /// Building the requirements with AI asked, and what it proposed (its dialog open).
    suggesting: bool,
    proposing: Option<update_ai::Proposing>,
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
        SetupPage { listener, app, wake, inbox, project: None, checked: None, has_file: false, checking: false, note: None, open_file: None, started: None, alerts: Vec::new(), first_check: None, listed: Vec::new(), editing: None, form: None, confirm_delete: None, suggesting: false, proposing: None }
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
        self.call("setup_list", json!({}), move |r| Incoming::Listed(listed, r.ok().and_then(|v| serde_json::from_value(v["requirements"].clone()).ok()).unwrap_or_default()));
        self.call("setup_check", json!({}), move |r| {
            let has_file = has_setup_file(&project);
            Incoming::Checked(project, r, has_file)
        });
    }

    fn load(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project == self.project {
            return;
        }
        self.first_check = project.clone();
        self.project = project;
        self.checked = None;
        self.editing = None;
        self.form = None;
        // (A Delete asked about in the project before is that one's: Yes here would delete this one's like it)
        self.confirm_delete = None;
        self.suggesting = false;
        self.proposing = None;
        self.check();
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
                Incoming::Saved => {
                    self.note = Some((String::from("Requirements saved."), "success"));
                    self.check();
                }
                Incoming::Suggested(project, result) => self.suggested(project, result),
                Incoming::Listed(project, listed) => {
                    if self.project.as_deref() == Some(project.as_str()) {
                        self.listed = listed;
                    }
                }
            }
        }
    }

    /// Runs a requirement's install step in Terminals (one at a time, queued).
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
        let rows: Option<Vec<Value>> = match &self.checked {
            Some(Ok(checked)) if self.project.is_some() => Some(checked["requirements"].as_array().cloned().unwrap_or_default()),
            _ => None,
        };
        // Its file, when there is one, then Add Requirement
        let has_file = rows.is_some() && self.has_file;
        let mut actions = Vec::new();
        if has_file {
            actions.push(crate::widgets::Action::icon("Open setup.json", "file", "secondary"));
        }
        if rows.is_some() {
            actions.push(crate::widgets::Action::icon("Add Requirement", "plus", "success"));
        }
        let pressed = crate::layout::screen_header(ui, "Setup", Some("What the project needs on a computer, checked on this one, with a button to install what's missing."), &actions);
        if has_file && pressed[0].clicked() {
            crate::files::open_in_files(&self.app, SETUP_FILE);
            self.open_file = Some(SETUP_FILE.to_string());
        }
        if rows.is_some() && pressed.last().is_some_and(|p| p.clicked()) {
            self.open_editor(None, &Requirement::default());
        }
        if self.project.is_none() {
            ui.wrapped_label("Open a project to see what it needs.");
            return;
        }
        if self.suggesting {
            ui.weak(update_ai::UPDATING);
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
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
        if rows.is_empty() {
            let what = format!("A requirement is what this project needs on a computer, saved in {SETUP_FILE}: tools with the versions it takes (.NET, Node.js, PowerShell, Git, Docker, Python, Rust and Go are ready-made, chosen from a list), other programs, variables that must have a value, files that must exist, and ports that must be free. Everyone who opens the project then sees here what their computer is missing, with a button to install it.");
            if crate::layout::empty_state(ui, "No requirements yet", &what, Some(crate::widgets::Action::icon("Add Requirement", "plus", "success"))) {
                self.open_editor(None, &Requirement::default());
            }
            return;
        }
        let trusted = taskproxy::shell_view::open_project_trusted(&self.app);
        let installable = |r: &Value| r["install"].as_str().is_some() && (trusted || r["own"] != true);
        // How many are ready, with Check Again and Install All at the right
        let pending: Vec<(String, String)> = rows.iter().filter(|r| installable(r)).map(|r| (r["name"].as_str().unwrap_or_default().to_string(), r["install"].as_str().unwrap_or_default().to_string())).collect();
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
            for (name, command) in pending {
                self.install(&name, &command);
            }
        }
        let mut edit = None;
        let mut install = None;
        let mut page = None;
        ui.scroll_area("setup", f32::INFINITY, |ui| {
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
                            actions.push(crate::widgets::Action::icon(&step, "download", "primary").enabled(installable(r)));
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
                            ui.tooltip(&pressed[at], if installable(r) { command } else { "This step comes from the project's files: trust the project (run one of its scripts) to run it." });
                            if pressed[at].clicked() && installable(r) {
                                install = Some((name.clone(), command.to_string()));
                            }
                        }
                    });
                });
            }
        });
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
        if let Some((name, command)) = install {
            self.install(&name, &command);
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
            assert!(started.elapsed() < Duration::from_secs(10), "no alert: {:?}", page.alerts);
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
            assert!(started.elapsed() < Duration::from_secs(10), "{}", h.tree().dump());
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
                assert!(started.elapsed() < Duration::from_secs(10), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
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
            assert!(started.elapsed() < Duration::from_secs(10), "{saved}");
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
                assert!(started.elapsed() < Duration::from_secs(10), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&mut h, "checked", &|h| h.query(Role::Button, "Add Requirement").is_some());
        h.click(Role::Button, "Add Requirement").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::ComboBox, "Tool").steps(2);
        h.click(Role::ListBoxOption, ".NET SDK").steps(2);
        until(&mut h, "the project's scripts", &|h| h.query(Role::Button, "scripts/Build.ps1").is_some());
        h.click(Role::Button, "scripts/Build.ps1").steps(2);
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
            assert!(started.elapsed() < Duration::from_secs(10), "{saved}");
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
