//! A project's Services page (`/services`): the services in `.taskproxy/services.json`
//! (`taskproxy::services::project_services`), each with its state (starting, healthy, failing, stopped) and why,
//! Start, Stop and its output in Terminals, and Start All and Stop All. Read again whenever a service's state moves
//! (`services-changed`). Services are added, edited and deleted (asked first) in a dialog of choices
//! (`project_services_edit.rs`).

#[path = "project_services_edit.rs"]
mod edit;

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::project_services::{SERVICES_FILE, Service, Services};

enum Incoming {
    /// The project's services and their states, and its file (None: it has none), for the read it answers (by its
    /// number) in the project it was asked in.
    Status(u64, String, Result<Value, String>, Option<ServicesFile>),
    Changed,
    Note(String, &'static str),
    /// Starting or stopping refused as the project isn't trusted: what to send again once it is, and why.
    Refused((bool, Option<Vec<String>>, bool), String),
    /// The services saved, or why not.
    Saved(Option<String>, Result<String, String>),
    /// Starting refused until asked: the project it was asked in, the services it was for, and the protected
    /// environment.
    Protected(Option<String>, Option<Vec<String>>, String),
}

/// The project's own services file, as read with its services (never on the window's thread).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ServicesFile {
    /// Whether it lists the Compose file's services too, as it says (`"compose"`), kept when it's saved.
    pub compose: Option<bool>,
}

#[cfg(test)]
thread_local! {
    /// How many times the services file was looked at on this thread, for tests that check the window's never does.
    pub static FILE_LOOKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The project at `root`'s services file, when it has one.
fn services_file(root: &str) -> Option<ServicesFile> {
    #[cfg(test)]
    FILE_LOOKS.with(|n| n.set(n.get() + 1));
    let text = std::fs::read_to_string(std::path::Path::new(root).join(SERVICES_FILE)).ok()?;
    Some(ServicesFile { compose: serde_json::from_str::<Services>(&text).ok().and_then(|s| s.compose) })
}

/// What a state says, and its colour.
pub fn state_text(state: &str) -> (&'static str, &'static str) {
    match state {
        "healthy" => ("Healthy", "success"),
        "starting" => ("Starting", "info"),
        "failing" => ("Failing", "danger"),
        _ => ("Stopped", "secondary"),
    }
}

pub struct ServicesPage {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    /// The AI Guide's proposal, reviewed before it's saved.
    pub guide: crate::ai_guide::Review,
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    project: Option<String>,
    pub status: Option<Result<Value, String>>,
    /// The project's services file, as read with `status`.
    file: Option<ServicesFile>,
    pub note: Option<(String, &'static str)>,
    /// The question asked when the project isn't trusted to run its services.
    trust: crate::trust::TrustAsk<(bool, Option<Vec<String>>, bool)>,
    /// A service's terminal to show in Terminals, for the shell.
    pub show: Option<String>,
    pub open_file: Option<String>,
    /// The project open when last looked, and whether its services were started on its opening (to stop them when
    /// another opens).
    watched: Option<String>,
    started_on_open: Option<String>,
    /// A start waiting for the protected environment's question.
    pub confirm: crate::protect::Confirm<Option<Vec<String>>>,
    /// The service edited in the dialog, and its script picker.
    pub editing: Option<edit::Editing>,
    script: Option<crate::pickers::PathPicker>,
    /// The service asked to be deleted, as its dialog had it (found again by its id when asked).
    confirm_delete: Option<Service>,
    /// The number of the last read asked.
    asked: u64,
    /// The newest read whose answer was shown: an answer is shown only when newer (2026-12-09: answers landed in any
    /// order, and an older one landing last showed what was before). Not only the last asked's: under a stream of
    /// changes each read was asked again before it answered, and none was ever shown (2026-12-09).
    taken: u64,
    /// The services being saved, not yet answered.
    saving: bool,
    /// The services file's saves, against the copy read (`save_conflict`): a save refused as the file changed since
    /// is kept, and shown (in the dialog while it's open), until Reload or Save Anyway.
    saves: crate::save_conflict::Saves<Services>,
}

/// Where a project keeps, on this computer, that its services start when it opens.
const ON_OPEN: &str = "_servicesOnOpen";

impl Drop for ServicesPage {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl ServicesPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> ServicesPage {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, _| {
                if event == "services-changed"
                    && let Ok(mut inbox) = inbox.lock()
                {
                    inbox.push(Incoming::Changed);
                    wake();
                }
            })
        };
        let guide = crate::ai_guide::Review::new(app.clone(), wake.clone());
        ServicesPage { listener, guide, app, wake, inbox, project: None, status: None, file: None, note: None, trust: crate::trust::TrustAsk::default(), show: None, open_file: None, watched: None, started_on_open: None, confirm: crate::protect::Confirm::default(), editing: None, script: None, confirm_delete: None, asked: 0, taken: 0, saving: false, saves: crate::save_conflict::Saves::default() }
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

    fn read(&mut self) {
        let Some(project) = self.project.clone() else { return };
        self.asked += 1;
        let number = self.asked;
        self.call("project_services", json!({}), move |r| {
            let file = services_file(&project);
            Incoming::Status(number, project, r, file)
        });
    }

    fn load(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project == self.project {
            return;
        }
        self.project = project;
        self.status = None;
        self.file = None;
        self.editing = None;
        self.script = None;
        // (A Delete asked about in the project before is that one's: Yes here would delete this one's like it. So is a
        // start waiting on its protected environment's question: Yes here started this project's services, confirmed,
        // without asking about this project's environment)
        self.confirm_delete = None;
        self.confirm = crate::protect::Confirm::default();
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
                Incoming::Status(number, project, result, file) => {
                    if number > self.taken && self.project.as_deref() == Some(project.as_str()) {
                        self.taken = number;
                        if let Ok(status) = &result
                            && self.saves.conflict.is_none()
                        {
                            self.saves.read(status["hash"].as_str().unwrap_or(crate::save_conflict::NO_FILE));
                        }
                        self.status = Some(result);
                        self.file = file;
                    }
                }
                Incoming::Changed => again = true,
                Incoming::Note(text, variant) if !text.is_empty() => self.note = Some((text, variant)),
                Incoming::Refused(again, err) => {
                    if !self.trust.ask_if_refused(&self.app, &err, again) {
                        self.note = Some((err, "danger"));
                    }
                }
                Incoming::Note(..) => {}
                // (Asked in another project: its question isn't this one's)
                Incoming::Protected(project, ids, env) => {
                    if project == self.project {
                        self.confirm.ask(ids, env, false);
                    }
                }
                // (The dialog closes once its save lands; one that failed stays open, saying why, with what was chosen)
                // (One answered once another project opened is that one's no longer: it closed this one's dialog, said
                // saved, and gave this one's next save the other file's hash)
                Incoming::Saved(project, _) if project != self.project => {}
                Incoming::Saved(_, result) => {
                    self.saving = false;
                    match self.saves.answered(result) {
                        crate::save_conflict::Answered::Saved(Some(next)) => self.send_save(next),
                        crate::save_conflict::Answered::Saved(None) => {
                            (self.editing, self.script) = (None, None);
                            self.note = Some((String::from("Services saved."), "success"));
                            again = true;
                        }
                        // (Said in the dialog while it's open, with Reload and Save Anyway; else by the page's note)
                        crate::save_conflict::Answered::Conflict => self.note = None,
                        crate::save_conflict::Answered::Failed(err) => match self.editing.as_mut() {
                            Some(e) => e.error = Some(format!("The service couldn't be saved: {err}")),
                            None => self.note = Some((format!("The services couldn't be saved: {err}"), "danger")),
                        },
                    }
                }
            }
        }
        if again {
            self.read();
        }
    }

    /// Every frame, wherever the window is: a project opened starts its services when it's set to on this computer,
    /// and one left stops those it started so.
    pub fn watch(&mut self) {
        // (Their states kept current wherever the window is, for the count on Tools)
        self.load();
        self.receive();
        let open = taskproxy::shell_view::open_project_path(&self.app);
        if open == self.watched {
            return;
        }
        if let Some(left) = self.started_on_open.take() {
            self.call("project_services_stop", json!({ "ids": null, "project": left }), |r| match r {
                Ok(_) => Incoming::Changed,
                Err(err) => Incoming::Note(err, "danger"),
            });
        }
        self.watched = open.clone();
        // (Only once the project's values are read: until then the switch reads off)
        if let Some(path) = open
            && taskproxy::shell_view::project_value(&self.app, ON_OPEN).is_some_and(|(_, v)| v == true)
        {
            self.started_on_open = Some(path);
            self.act(true, None);
        }
    }

    /// How many of the open project's services are failing.
    pub fn failing(&self) -> usize {
        self.status.as_ref().and_then(|s| s.as_ref().ok()).and_then(|s| s["states"].as_object()).map(|states| states.values().filter(|v| v["state"] == "failing").count()).unwrap_or(0)
    }

    /// Starts (`start`) or stops the services `ids` (all of them when None).
    fn act(&mut self, start: bool, ids: Option<Vec<String>>) {
        self.send(start, ids, false);
    }

    fn send(&mut self, start: bool, ids: Option<Vec<String>>, confirmed: bool) {
        let name = if start { "project_services_start" } else { "project_services_stop" };
        let (asked, project) = (ids.clone(), self.project.clone());
        let again = (start, ids.clone(), confirmed);
        self.call(name, json!({ "ids": ids, "confirmed": confirmed }), move |r| match r {
            Ok(_) => Incoming::Changed,
            Err(err) => match crate::protect::refused_env(&err) {
                Some(env) => Incoming::Protected(project, asked, env),
                None => Incoming::Refused(again, err),
            },
        });
    }

    /// The AI Guide's guided actions here, while a project is open.
    pub fn guide_actions(&self) -> Vec<crate::ai_guide::GuideAction> {
        crate::ai_guide::actions_of(&self.app, &[&crate::ai_guide::SERVICES])
    }

    /// Runs one of `guide_actions` by its id.
    pub fn guide_run(&mut self, id: &str) {
        if id == crate::ai_guide::SERVICES.id {
            self.guide.start(&crate::ai_guide::SERVICES);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load();
        self.receive();
        let wake = self.wake.clone();
        if let Some((start, ids, confirmed)) = self.trust.ui(ui, &self.app, &wake) {
            self.send(start, ids, confirmed);
        }
        if let Some(ids) = self.confirm.ui(ui, "start the services") {
            self.send(true, ids, true);
        }
        let status = match &self.status {
            Some(Ok(status)) if self.project.is_some() => Some(status.clone()),
            _ => None,
        };
        // Its file, when there is one, then Add Service
        let has_file = status.is_some() && self.file.is_some();
        let mut actions = Vec::new();
        if has_file {
            actions.push(crate::widgets::Action::icon("Open services.json", "file", "secondary"));
        }
        if status.is_some() {
            actions.push(crate::widgets::Action::icon("Add Service", "plus", "success"));
        }
        let pressed = crate::layout::screen_header(ui, "Services", Some("What the project runs while you work on it (its API, web app, worker, database), started, watched and stopped together."), &actions);
        if has_file && pressed[0].clicked() {
            crate::files::open_in_files(&self.app, SERVICES_FILE);
            self.open_file = Some(SERVICES_FILE.to_string());
        }
        if pressed.last().is_some_and(|p| p.clicked()) {
            self.open_editor(None, &Service::default());
        }
        if self.project.is_none() {
            ui.wrapped_label("Open a project to see its services.");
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
                ui.weak("Reading the project's services…");
                return;
            }
        };
        let services = status["services"].as_array().cloned().unwrap_or_default();
        let listed: Vec<Service> = serde_json::from_value(status["services"].clone()).unwrap_or_default();
        self.editor_ui(ui, &listed);
        self.delete_ui(ui, &listed);
        if services.is_empty() {
            let what = format!("A service is one this project runs while you work on it (its API, web app, worker, database), with the script or command that starts it, its port, its health check and the services it waits for, saved in {SERVICES_FILE}. Then start, watch and stop them together here, each with its output in Terminals. A Docker Compose file's services are listed too.");
            if crate::layout::empty_state(ui, "No services yet", &what, Some(crate::widgets::Action::icon("Add Service", "plus", "success"))) {
                self.open_editor(None, &Service::default());
            }
            return;
        }
        // Starting them on opening, and how many are healthy; Stop All and Start All at the right
        let healthy = services.iter().filter(|s| status["states"][s["id"].as_str().unwrap_or_default()]["state"] == "healthy").count();
        let ((), pressed) = crate::layout::toolbar(
            ui,
            |ui| {
                // Kept with the project's values on this computer, never committed
                let mut on = taskproxy::shell_view::project_value(&self.app, ON_OPEN).is_some_and(|(_, v)| v == true);
                if ui.toggle(&mut on, "Start them when this project opens").changed()
                    && let Some((id, _)) = taskproxy::shell_view::project_value(&self.app, ON_OPEN)
                {
                    let patch = json!({ "id": id, "patch": { "set": { ON_OPEN: on } }, "screen": "native-services" });
                    // (One not kept says why above the toggle, 2026-12-09: the failure was dropped, and the services
                    // didn't start with the project as the toggle had said they would)
                    crate::ui::spawn_command(self.app.turns(), true, {
                        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
                        async move {
                            let kept = match Args::new(patch) {
                                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await.map(|_| ()),
                                Err(err) => Err(err),
                            };
                            if let (Err(err), Ok(mut inbox)) = (kept, inbox.lock()) {
                                inbox.push(Incoming::Note(format!("Starting them when this project opens couldn't be kept: {err}"), "danger"));
                                wake();
                            }
                        }
                    });
                }
                crate::widgets::row_label(ui, &format!("{healthy} of {} healthy", services.len()));
            },
            &[crate::widgets::Action::icon("Stop All", "stop", "secondary"), crate::widgets::Action::icon("Start All", "play", "primary")],
        );
        if pressed[0].clicked() {
            self.act(false, None);
        }
        if pressed[1].clicked() {
            self.act(true, None);
        }
        let mut act: Option<(&str, usize)> = None;
        crate::layout::page_scroll_area(ui, "services", |ui| {
            for (at, s) in services.iter().enumerate() {
                let id = s["id"].as_str().unwrap_or_default().to_string();
                let name = s["name"].as_str().unwrap_or_default().to_string();
                let live = &status["states"][id.as_str()];
                let state = live["state"].as_str().unwrap_or("stopped");
                let (said, variant) = state_text(state);
                if at > 0 {
                    ui.add_space(crate::layout::ROW_GAP);
                }
                ui.push_id(("service", &id), |ui| {
                    crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, None, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            crate::widgets::row_strong(ui, &name);
                            crate::widgets::badge(ui, said, variant);
                            if let Some(port) = s["port"].as_u64() {
                                crate::widgets::row_label(ui, &format!("Port {port}"));
                            }
                        });
                        if let Some(note) = live["note"].as_str().filter(|n| !n.is_empty()) {
                            ui.weak(note);
                        }
                        // Its output, Edit (where Delete is; none for the Compose file's own), then Start or Stop
                        let output = format!("Show {name}'s Output");
                        let running = state != "stopped";
                        let start = if running { format!("Stop {name}") } else { format!("Start {name}") };
                        let editable = listed.get(at).is_some_and(|f| !edit::from_compose(f));
                        let mut actions = vec![crate::widgets::Action::icon(&output, "terminal", "secondary")];
                        if editable {
                            actions.push(crate::widgets::Action::icon("Edit", "pencil", "secondary"));
                        }
                        actions.push(if running { crate::widgets::Action::icon(&start, "stop", "warning") } else { crate::widgets::Action::icon(&start, "play", "success") });
                        let (_, pressed) = crate::widgets::action_row(ui, |_| {}, &actions);
                        if pressed[0].clicked() {
                            act = Some(("output", at));
                        }
                        if editable {
                            ui.access(&pressed[1], fabric_ui::Role::Button, &format!("Edit {name}"));
                            if pressed[1].clicked() {
                                act = Some(("edit", at));
                            }
                        }
                        if pressed.last().is_some_and(|p| p.clicked()) {
                            act = Some((if running { "stop" } else { "start" }, at));
                        }
                    });
                });
            }
        });
        let Some((what, at)) = act else { return };
        let id = services[at]["id"].as_str().unwrap_or_default().to_string();
        match what {
            "output" => self.show = status["states"][id.as_str()]["terminal"].as_str().map(String::from),
            "edit" => {
                if let Some(found) = listed.get(at) {
                    self.open_editor(Some(at), &found.clone());
                }
            }
            "stop" => self.act(false, Some(vec![id])),
            _ => self.act(true, Some(vec![id])),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use std::time::{Duration, Instant};

    /// A Delete asked about in one project stayed asked once another opened, and Yes deleted that one's service with
    /// the same id.
    #[test]
    fn a_delete_asked_about_in_another_project_is_not_asked_here() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = ServicesPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/projects/before"));
        page.confirm_delete = Some(Service { id: String::from("web"), ..Default::default() });
        page.load();
        assert!(page.confirm_delete.is_none());
    }

    /// A start waiting on one project's protected environment was asked again in the next project opened, and its Yes
    /// started that project's services, confirmed, never asking about its own environment; a refusal answered for the
    /// project before (its services started on opening, say) raised the question in the next too.
    #[test]
    fn a_start_question_from_another_project_is_not_asked_here() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = ServicesPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/projects/before"));
        page.confirm.ask(None, String::from("prod"), false);
        page.load();
        assert!(page.confirm.pending.is_none(), "asked in the project before");
        page.inbox.lock().unwrap().push(Incoming::Protected(Some(String::from("/projects/before")), None, String::from("prod")));
        page.receive();
        assert!(page.confirm.pending.is_none(), "refused in the project before");
        page.inbox.lock().unwrap().push(Incoming::Protected(None, None, String::from("prod")));
        page.receive();
        assert!(page.confirm.pending.is_some(), "refused here: asked");
    }

    /// A service saved after the services file changed on disk (a pull) is refused, its dialog staying open with the
    /// conflict and the file left as it is; Reload (asked first) closes it and reads the file, and Save Anyway writes
    /// the dialog's service over the file.
    #[tokio::test]
    async fn a_service_saved_over_a_file_changed_since_is_a_conflict_in_its_dialog() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(SERVICES_FILE), r#"{ "services": [{ "id": "db", "name": "Database", "run": "docker compose up db" }], "compose": false }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(ServicesPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1400.0)).step();
        crate::ui::settled(&mut h).await;
        let theirs = r#"{ "services": [{ "id": "db", "name": "Database", "run": "docker compose up db" }, { "id": "api", "name": "API", "run": "dotnet run" }], "compose": false }"#;
        let add = |page: &std::rc::Rc<std::cell::RefCell<ServicesPage>>| page.borrow_mut().open_editor(None, &Service { name: String::from("Web"), run: String::from("npm run dev"), ..Default::default() });
        std::fs::write(root.join(SERVICES_FILE), theirs).unwrap();
        add(&page);
        crate::ui::settled(&mut h).await;
        h.pass_time(1.0);
        crate::ui::settled(&mut h).await;
        h.click(Role::Button, "Save Service");
        crate::ui::settled(&mut h).await;
        h.get(Role::Button, "Save Anyway");
        h.get(Role::Dialog, "Add Service");
        assert_eq!(std::fs::read_to_string(root.join(SERVICES_FILE)).unwrap(), theirs, "nothing written over it");
        h.click(Role::Button, "Reload");
        crate::ui::settled(&mut h).await;
        h.pass_time(1.0);
        crate::ui::settled(&mut h).await;
        h.click(Role::Button, "Discard My Change");
        crate::ui::settled(&mut h).await;
        assert!(page.borrow().editing.is_none(), "the dialog closed");
        let listed = |page: &std::rc::Rc<std::cell::RefCell<ServicesPage>>| page.borrow().status.clone().and_then(Result::ok).map(|s| s["services"].as_array().map_or(0, Vec::len)).unwrap_or(0);
        assert_eq!(listed(&page), 2, "the file's services shown");
        std::fs::write(root.join(SERVICES_FILE), r#"{ "services": [], "compose": false }"#).unwrap();
        add(&page);
        crate::ui::settled(&mut h).await;
        h.pass_time(1.0);
        crate::ui::settled(&mut h).await;
        h.click(Role::Button, "Save Service");
        crate::ui::settled(&mut h).await;
        h.click(Role::Button, "Save Anyway");
        crate::ui::settled(&mut h).await;
        let saved: Services = serde_json::from_str(&std::fs::read_to_string(root.join(SERVICES_FILE)).unwrap()).unwrap();
        assert_eq!(saved.services.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Database", "API", "Web"]);
        assert!(page.borrow().editing.is_none(), "the dialog closed once saved");
    }

    /// A service whose save failed lost what was chosen in its dialog: the dialog closed as Save was pressed, and only
    /// the page said the save failed. It stays open, saying why.
    #[tokio::test]
    async fn a_service_save_that_fails_keeps_its_dialog_open() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        // (A teammate's service waiting for one that's gone: the services refuse to save the list holding it)
        std::fs::write(root.join(SERVICES_FILE), r#"{ "services": [{ "id": "db", "name": "Database", "run": "docker compose up db", "after": ["gone"] }] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(ServicesPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1400.0)).step();
        crate::ui::settled(&mut h).await;
        page.borrow_mut().open_editor(None, &Service { name: String::from("Web"), run: String::from("npm run dev"), ..Default::default() });
        crate::ui::settled(&mut h).await;
        h.pass_time(1.0);
        crate::ui::settled(&mut h).await;
        h.click(Role::Button, "Save Service");
        crate::ui::settled(&mut h).await;
        let error = page.borrow().editing.as_ref().and_then(|e| e.error.clone());
        assert!(error.as_deref().is_some_and(|e| e.starts_with("The service couldn't be saved")), "{error:?}");
        assert_eq!(page.borrow().editing.as_ref().map(|e| e.service.name.clone()), Some(String::from("Web")), "what was chosen kept");
        h.get(Role::Dialog, "Add Service");
    }

    /// Read again for each change heard, the answers can land in any order: only the last read's is shown (2026-12-09:
    /// an older answer landing last showed a service "Starting" after it was "Healthy").
    /// Answers keep being shown while reads keep being asked, as a stream of changes asks them (2026-12-09: only the
    /// last read's answer was shown, and each had been asked again before it landed, so none ever was).
    #[test]
    fn answers_keep_landing_while_reads_keep_being_asked() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = ServicesPage::new(app, Arc::new(|| {}));
        let project = String::from("/projects/here");
        page.project = Some(project.clone());
        let status = |s: &str| Ok(json!({ "services": [{ "id": "web", "state": s }] }));
        for (asked, answered, shown) in [(2, 1, "one"), (3, 2, "two"), (4, 3, "three")] {
            page.asked = asked;
            page.inbox.lock().unwrap().push(Incoming::Status(answered, project.clone(), status(shown), None));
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
        let mut page = ServicesPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/projects/open-now"));
        page.saves.save(Services::default());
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
        let mut page = ServicesPage::new(app, Arc::new(|| {}));
        let project = String::from("/projects/here");
        page.project = Some(project.clone());
        // (Two reads asked, as two changes heard would)
        page.asked = 2;
        let state = |s: &str| Ok(json!({ "services": [{ "id": "web", "state": s }] }));
        page.inbox.lock().unwrap().push(Incoming::Status(2, project.clone(), state("Healthy"), None));
        page.inbox.lock().unwrap().push(Incoming::Status(1, project, state("Starting"), None));
        page.receive();
        assert_eq!(page.status, Some(state("Healthy")));
    }

    /// Set to start when the project opens on this computer, its services start once it's open.
    #[tokio::test(flavor = "multi_thread")]
    async fn services_start_when_the_project_opens_if_set_to() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(SERVICES_FILE), r#"{ "services": [{ "id": "web", "name": "Web", "run": "npm run dev" }] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        let call = |name: &'static str, args: Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, "taskproxy", name, Args::new(args).unwrap()).await.unwrap() }
        };
        call("get_project_data", json!({ "project": { "name": "Repo", "path": path.clone() } })).await;
        call("patch_app_data", json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" })).await;
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        call("patch_project_data", json!({ "id": id, "patch": { "set": { ON_OPEN: true } }, "screen": "test" })).await;
        crate::testing::play_pwsh(&app, |_, call| {
            call.wait_until_ended();
            0
        });
        let mut page = ServicesPage::new(app.clone(), Arc::new(|| {}));
        page.watch();
        let running = || {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, "taskproxy", "get_runs", Args::new(json!({})).unwrap()).await.unwrap().as_array().into_iter().flatten().any(|r| r["status"] == "Running") }
        };
        let started = Instant::now();
        while !running().await {
            assert!(started.elapsed() < Duration::from_secs(60), "started on opening");
            tokio::task::yield_now().await;
        }
        call("project_services_stop", json!({})).await;
        while running().await {
            assert!(started.elapsed() < Duration::from_secs(60));
            tokio::task::yield_now().await;
        }
    }

    #[test]
    fn states_read_as_people_say_them() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = ServicesPage::new(app, Arc::new(|| {}));
        page.status = Some(Ok(json!({ "states": { "a": { "state": "failing" }, "b": { "state": "healthy" }, "c": { "state": "failing" } } })));
        assert_eq!(page.failing(), 2);
        assert_eq!(state_text("healthy"), ("Healthy", "success"));
        assert_eq!(state_text("failing"), ("Failing", "danger"));
        assert_eq!(state_text(""), ("Stopped", "secondary"));
    }

    /// Starting the services when the project opens, when it can't be kept, says why above its toggle (2026-12-09: the
    /// failure was dropped). Here a remote screen of a browser no longer approved, whose every change is refused.
    #[tokio::test(flavor = "multi_thread")]
    async fn starting_them_on_open_not_kept_says_why() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let screen = app.for_browser("gone");
        let page = std::rc::Rc::new(std::cell::RefCell::new(ServicesPage::new(screen.clone(), Arc::new(|| {}))));
        {
            let mut page = page.borrow_mut();
            page.project = taskproxy::shell_view::open_project_path(&screen);
            let project = page.project.clone().unwrap();
            page.inbox.lock().unwrap().push(Incoming::Status(1, project, Ok(json!({ "services": [{ "id": "web", "name": "Web" }], "states": {} })), None));
        }
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 900.0)).step();
        crate::ui::settle(&mut h);
        h.click(Role::Switch, "Start them when this project opens");
        crate::ui::settle(&mut h);
        let said = page.borrow().note.clone();
        assert!(said.as_ref().is_some_and(|(text, _)| text.starts_with("Starting them when this project opens couldn't be kept")), "{said:?}");
        assert!(h.tree().dump().contains("couldn't be kept"), "{}", h.tree().dump());
    }

    /// The services file was looked for on the window's thread every frame, and read there again on each save.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_services_file_is_never_read_on_the_windows_thread() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(SERVICES_FILE), r#"{ "services": [{ "id": "web", "name": "Web", "run": "npm run dev" }], "compose": false }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(ServicesPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 900.0)).step();
        let started = Instant::now();
        while h.query(Role::Button, "Open services.json").is_none() {
            assert!(started.elapsed() < Duration::from_secs(60), "{}", h.tree().dump());
            crate::ui::settle(&mut h);
        }
        h.steps(3);
        assert_eq!(FILE_LOOKS.with(std::cell::Cell::get), 0);
        assert_eq!(page.borrow().file, Some(ServicesFile { compose: Some(false) }), "read with the services");
    }

    /// The page lists the project's services, starts one with its button, shows it healthy, and stops it. Not trusted
    /// yet, Start asks to trust the project and starts once it is (2026-12-12: only a note said to trust it).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_service_is_started_shown_healthy_and_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(SERVICES_FILE), r#"{ "services": [{ "id": "web", "name": "Web", "run": "npm run dev" }] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        let ran = crate::testing::play_pwsh(&app, |_, call| {
            call.wait_until_ended();
            0
        });
        let page = std::rc::Rc::new(std::cell::RefCell::new(ServicesPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 900.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                // (Frames, not settling: a service's run is work that goes on until it's stopped)
                h.step();
                std::thread::yield_now();
            }
        };
        until(&mut h, "listed", &|h| h.query(Role::Button, "Start Web").is_some());
        // (Nothing runs yet: what else was asked for lands before the click)
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Start Web").step();
        until(&mut h, "asked to trust", &|h| h.query(Role::Button, "Trust Project").is_some());
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Trust Project").step();
        until(&mut h, "healthy", &|h| h.tree().dump().contains("1 of 1 healthy"));
        assert!(taskproxy::shell_view::open_project_trusted(&app));
        assert!(ran.lock().unwrap().iter().any(|r| r.script.contains("npm run dev")));
        h.click(Role::Button, "Stop Web").step();
        until(&mut h, "stopped", &|h| h.query(Role::Button, "Start Web").is_some());
        // (Its run ends before the test does)
        let started = Instant::now();
        loop {
            let runs = taskproxy::commands::from_window(&app, "taskproxy", "get_runs", Args::new(json!({})).unwrap()).await.unwrap();
            if runs.as_array().into_iter().flatten().all(|r| r["status"] != "Running") {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{runs}");
            tokio::task::yield_now().await;
        }
    }

    /// In a protected environment, starting a service asks first, naming it, and starts once confirmed.
    #[tokio::test(flavor = "multi_thread")]
    async fn starting_in_a_protected_environment_asks_first() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(SERVICES_FILE), r#"{ "services": [{ "id": "web", "name": "Web", "run": "npm run dev" }] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", Args::new(json!({ "id": id, "patch": { "set": { "_environments": [{ "name": "prod", "protected": true }] } }, "screen": "test" })).unwrap()).await.unwrap();
        let ran = crate::testing::play_pwsh(&app, |_, call| {
            call.wait_until_ended();
            0
        });
        let page = std::rc::Rc::new(std::cell::RefCell::new(ServicesPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 900.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                // (Frames, not settling: a service's run is work that goes on until it's stopped)
                h.step();
                std::thread::yield_now();
            }
        };
        until(&mut h, "listed", &|h| h.query(Role::Button, "Start Web").is_some());
        // (Nothing runs yet: what else was asked for lands before the click)
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Start Web").step();
        until(&mut h, "asked", &|h| h.query(Role::AlertDialog, "Use prod?").is_some());
        crate::ui::settle(&mut h);
        assert!(ran.lock().unwrap().is_empty(), "not started before it's confirmed");
        h.steps(2);
        h.click(Role::Button, "Yes, in prod").step();
        until(&mut h, "healthy", &|h| h.tree().dump().contains("1 of 1 healthy"));
        h.click(Role::Button, "Stop Web").step();
        until(&mut h, "stopped", &|h| h.query(Role::Button, "Start Web").is_some());
        let started = Instant::now();
        loop {
            let runs = taskproxy::commands::from_window(&app, "taskproxy", "get_runs", Args::new(json!({})).unwrap()).await.unwrap();
            if runs.as_array().into_iter().flatten().all(|r| r["status"] != "Running") {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{runs}");
            tokio::task::yield_now().await;
        }
    }

    /// A service is added in its dialog from choices: its script picked from the project's .ps1 files (naming it), a
    /// port development servers use, an address health check offered from that port, and a service of the project's
    /// to wait for; saved to the project with the one it had, then deleted from its Edit dialog after asking.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_service_is_added_from_choices() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/Api.ps1"), "Write-Host api").unwrap();
        std::fs::write(root.join(SERVICES_FILE), r#"{ "services": [{ "id": "db", "name": "Database", "run": "docker compose up db" }] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(ServicesPage::new(app.clone(), Arc::new(|| {}))));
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
        until(&mut h, "read", &|h| h.query(Role::Button, "Edit Database").is_some());
        h.click(Role::Button, "Add Service").step();
        h.pass_time(1.0).steps(2);
        crate::path_picker::tests::choose(&mut h, "Choose a Script", &["Api.ps1"]);
        h.click(Role::ComboBox, "Port it listens on").steps(2);
        h.click(Role::ListBoxOption, "Port 5000").steps(2);
        h.click(Role::RadioButton, "An address answers").steps(2);
        h.click(Role::Button, "Use http://localhost:5000/").steps(2);
        h.click(Role::Button, "After Database").steps(2);
        h.click(Role::Button, "Save Service").step();
        until(&mut h, "saved", &|h| h.query(Role::Button, "Edit Api").is_some());
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(root.join(SERVICES_FILE)).unwrap()).unwrap();
        assert_eq!(saved["services"][1], json!({ "id": "api", "name": "Api", "run": "scripts/Api.ps1", "port": 5000, "health": { "url": "http://localhost:5000/" }, "after": ["db"] }));
        assert_eq!(saved["services"][0]["id"], "db", "the one it had kept");
        // Deleted from its Edit dialog, asked first
        h.click(Role::Button, "Edit Api").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Delete Service").step();
        h.pass_time(1.0).steps(2);
        assert!(page.borrow().editing.is_none(), "the Edit dialog closed for the question");
        h.get(Role::AlertDialog, "Delete Service");
        h.click(Role::Button, "Delete").step();
        until(&mut h, "deleted", &|h| h.query(Role::Button, "Edit Api").is_none());
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(root.join(SERVICES_FILE)).unwrap()).unwrap();
        assert_eq!(saved["services"].as_array().map(Vec::len), Some(1), "{saved}");
    }

    /// The AI Guide's Suggest the project's services: the project's files go to the played model, its proposal shows in a dialog with what's
    /// new checked; one unchecked, Apply saves only the rest, and the screen reads its list again.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_ai_guide_proposes_services_and_saves_only_those_checked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("web")).unwrap();
        std::fs::write(root.join("web/package.json"), r#"{ "scripts": { "dev": "vite" } }"#).unwrap();
        let (app, sent) = crate::ai_guide::tests::played(dir.path(), &root, r#"[{ "name": "Web", "run": "npm run dev --prefix web", "port": 5173, "reason": "web's dev script" }, { "name": "Worker", "run": "npm run worker" }]"#).await;
        let page = std::rc::Rc::new(std::cell::RefCell::new(ServicesPage::new(app.clone(), std::sync::Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(fabric_ui::vec2(1100.0, 1200.0)).step();
        assert_eq!(page.borrow().guide_actions().iter().map(|a| a.0).collect::<Vec<_>>(), vec![crate::ai_guide::SERVICES.id]);
        page.borrow_mut().guide_run(crate::ai_guide::SERVICES.id);
        h.step();
        let saved = crate::ai_guide::tests::review_flow(&mut h, &crate::ai_guide::SERVICES, "Worker", &root.join(SERVICES_FILE), &|v| v["services"].as_array().is_some_and(|l| !l.is_empty()));
        assert_eq!(saved, json!({ "services": [{ "id": "web", "name": "Web", "run": "npm run dev --prefix web", "port": 5173 }] }));
        assert!(sent.lock().unwrap().contains("- dev: vite"), "{}", sent.lock().unwrap());
        crate::ai_guide::tests::until(&mut h, "said and read again", &|h| h.query(fabric_ui::Role::Label, crate::ai_guide::SERVICES.saved).is_some() && h.query(fabric_ui::Role::Dialog, crate::ai_guide::SERVICES.title).is_none());
        crate::ui::settle(&mut h);
        h.steps(3);
        h.get(fabric_ui::Role::Label, crate::ai_guide::SERVICES.saved);
    }

    /// Each remote screen makes its own: dropping it removes its event listener, while the app lives on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_servicespage_stops_listening() {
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
        let shown = crate::project_services::ServicesPage::new(app.clone(), wake);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "services-changed", serde_json::json!({}));
        assert!(woken_now() > before, "heard while shown");
        drop(shown);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "services-changed", serde_json::json!({}));
        assert_eq!(woken_now(), before, "not heard once dropped");
    }
}
