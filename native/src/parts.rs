//! Parts (`/parts`): one view per app or form. A project lists its parts in `.taskproxy/parts.json`
//! (`taskproxy::services::parts`), and choosing one shows everything about it together: its recent errors from the
//! log index (a count by day), its recent commits, its docs pages, its tickets, buttons for its scripts, and its code
//! to open in Files. The page lists them as cards by group (Open, Edit, Delete); they're added and edited in a dialog
//! (`parts_edit.rs`) choosing from the project's own data, or written by a script of the project's own.

#[path = "parts_edit.rs"]
mod edit;

use fabric_ui::widgets::ChartBar;
use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::log_reports::Query;
use taskproxy::services::parts::{PARTS_FILE, Part, Parts};

/// How long the errors shown cover.
const ERROR_DAYS: u64 = 14;
/// How often a part's errors are asked again while it shows.
const ERRORS_EVERY: Duration = Duration::from_secs(3);

enum Incoming {
    /// The parts read, with their file's hash, for the project asked in.
    Parts(String, Result<(Parts, String), String>),
    /// Saved (the file's new hash), in the project it was saved in.
    Saved(Option<String>, Result<String, String>),
    /// What was asked about a part (its id), with the number it was asked under (`PartsPage::asks`).
    Commits(u64, String, Result<Value, String>),
    Errors(u64, String, Result<Value, String>),
    /// A part's open tickets, from the ticket plugins.
    Tickets(u64, String, Result<Value, String>),
    Note(String, &'static str),
    /// A script refused as the project isn't trusted: its path and whether it was confirmed, to run again once it is,
    /// and why.
    Refused((String, bool), String),
    /// An answer for the dialog with this serial.
    Edit(u64, edit::Reply),
}

/// What the shell does for the page.
pub enum Asked {
    /// Opens a route (a docs page, a plugin's tickets, Files).
    Go(String),
    /// Shows the Logs page's search for a part's entries.
    Logs(String),
    /// A script started: Terminals opens on its run (its terminal, the script's path).
    Started(String),
}

pub struct PartsPage {
    /// The AI Guide's proposal, reviewed before it's saved.
    pub guide: crate::ai_guide::Review,
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    project: Option<String>,
    pub parts: Option<Result<Parts, String>>,
    /// The parts file's saves, against the copy read (`save_conflict`): a save refused as the file changed since is
    /// kept, and shown, until Reload or Save Anyway.
    saves: crate::save_conflict::Saves<Parts>,
    /// The part shown, by id.
    pub chosen: Option<String>,
    pub filter: String,
    pub commits: Option<(String, Result<Value, String>)>,
    pub errors: Option<(String, Result<Value, String>)>,
    /// The part's open tickets (by part id and its search), once asked.
    pub open_tickets: Option<(String, Result<Value, String>)>,
    errors_at: Option<Instant>,
    asking_errors: bool,
    /// Which asking about the part shown this is: each project opened, and each save or read of the parts, starts
    /// another, so an answer about the parts as they were before isn't taken.
    asks: u64,
    /// The part in the dialog, while one's added or edited.
    pub editing: Option<edit::Editing>,
    /// How many dialogs have opened, to know an answer for one closed since.
    edit_serial: u64,
    /// A part asked to be deleted, by id.
    confirm_delete: Option<String>,
    pub note: Option<(String, &'static str)>,
    /// The question asked when the project isn't trusted to run its scripts.
    trust: crate::trust::TrustAsk<(String, bool)>,
    pub asked: Vec<Asked>,
    /// A script waiting for the protected environment's question.
    confirm: crate::protect::Confirm<String>,
    /// The pane to show while only one fits, once a part is chosen or let go.
    reveal: Option<fabric_ui::widgets::SplitPane>,
}

/// The open project's pages from its navigation: name and route, folders' pages included.
pub fn nav_pages(nav: &Value) -> Vec<(String, String)> {
    crate::pickers::pages_in(nav, "").into_iter().map(|p| (p.title, p.route)).collect()
}

/// An id for a part named `name` that no other part has.
fn id_for(name: &str, parts: &Parts) -> String {
    crate::pickers::unique_id(name, "part", |id| parts.parts.iter().any(|p| p.id == id))
}

impl PartsPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> PartsPage {
        let guide = crate::ai_guide::Review::new(app.clone(), wake.clone());
        PartsPage { guide, app, wake, inbox: Arc::default(), project: None, parts: None, saves: crate::save_conflict::Saves::default(), chosen: None, filter: String::new(), commits: None, errors: None, open_tickets: None, errors_at: None, asking_errors: false, asks: 0, editing: None, edit_serial: 0, confirm_delete: None, note: None, trust: crate::trust::TrustAsk::default(), asked: Vec::new(), confirm: crate::protect::Confirm::default(), reveal: None }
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

    /// Shows part `id` (from a log entry of its), the project's parts read first so it's kept.
    pub fn show(&mut self, id: &str) {
        self.load();
        self.choose(Some(id.to_string()));
    }

    fn load(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project == self.project {
            return;
        }
        self.project = project.clone();
        self.parts = None;
        self.saves.reset();
        self.chosen = None;
        self.ask_again();
        self.editing = None;
        // (A Delete asked about in the project before is that one's: Yes here would delete this one's like it)
        self.confirm_delete = None;
        // (Its alert was the project before's: alerts stay with the project they're for)
        self.note = None;
        self.guide.reset();
        self.read();
    }

    /// Lets go of what was asked about the part shown, its answers on their way too, so it's asked again.
    fn ask_again(&mut self) {
        self.asks += 1;
        (self.commits, self.errors, self.open_tickets) = (None, None, None);
        self.asking_errors = false;
    }

    /// Reads the open project's parts, with their file's hash.
    fn read(&self) {
        if let Some(project) = self.project.clone() {
            self.call("parts_list", json!({}), move |r| {
                Incoming::Parts(
                    project,
                    r.and_then(|v| {
                        let hash = v["hash"].as_str().unwrap_or(crate::save_conflict::NO_FILE).to_string();
                        serde_json::from_value(v).map(|parts| (parts, hash)).map_err(|e| e.to_string())
                    }),
                )
            });
        }
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Parts(project, result) => {
                    // (While a save is on its way, or refused, the screen keeps showing its own change)
                    if self.project.as_deref() == Some(project.as_str()) && !self.saves.saving() && self.saves.conflict.is_none() {
                        if let Ok((_, hash)) = &result {
                            self.saves.read(hash);
                        }
                        self.parts = Some(result.map(|(parts, _)| parts));
                        self.ask_again();
                    }
                }
                // (A save answered once another project opened is that one's no longer: its parts aren't these)
                Incoming::Saved(project, _) if project != self.project => {}
                Incoming::Saved(_, result) => match self.saves.answered(result) {
                    crate::save_conflict::Answered::Saved(Some(next)) => self.send(next),
                    crate::save_conflict::Answered::Saved(None) => {
                        self.editing = None;
                        self.ask_again();
                        self.note = Some((String::from("Parts saved."), "success"));
                    }
                    // (Shown by the page, with Reload and Save Anyway: the dialog's change is kept in it)
                    crate::save_conflict::Answered::Conflict => {
                        self.editing = None;
                        self.note = None;
                    }
                    crate::save_conflict::Answered::Failed(err) => {
                        match self.editing.as_mut() {
                            Some(e) => {
                                e.saving = false;
                                e.error = Some(format!("The part couldn't be saved: {err}"));
                            }
                            None => self.note = Some((format!("The parts couldn't be saved: {err}"), "danger")),
                        }
                        // (What the file holds shown again, in place of the change that wasn't saved)
                        self.read();
                    }
                },
                Incoming::Edit(serial, reply) => {
                    if let Some(e) = self.editing.as_mut().filter(|e| e.serial == serial) {
                        e.receive(reply);
                    }
                }
                // (Each only as last asked: part ids can be the same in another project, and an answer from before a
                // save, landing after it, kept a part just added saying it isn't in the project's parts)
                Incoming::Commits(asks, ..) | Incoming::Tickets(asks, ..) | Incoming::Errors(asks, ..) if asks != self.asks => {}
                Incoming::Commits(_, id, result) => self.commits = Some((id, result)),
                Incoming::Tickets(_, id, result) => self.open_tickets = Some((id, result)),
                Incoming::Errors(_, id, result) => {
                    self.asking_errors = false;
                    self.errors = Some((id, result));
                }
                // (A link opened says nothing: an empty note would show an empty alert)
                Incoming::Note(text, variant) => {
                    if !text.is_empty() {
                        self.note = Some((text, variant));
                    }
                }
                Incoming::Refused(again, err) => {
                    if !self.trust.ask_if_refused(&self.app, &err, again.clone()) {
                        self.note = Some((format!("{} couldn't start: {err}", again.0), "danger"));
                    }
                }
            }
        }
    }

    fn part(&self) -> Option<Part> {
        let id = self.chosen.as_ref()?;
        self.parts.as_ref()?.as_ref().ok()?.parts.iter().find(|p| p.id == *id).cloned()
    }

    /// Saves `parts`, shown at once, against the file as read: one at a time, a refusal kept as the conflict.
    fn save(&mut self, parts: Parts) {
        if self.chosen.as_ref().is_some_and(|c| !parts.parts.iter().any(|p| p.id == *c)) {
            self.chosen = None;
        }
        self.parts = Some(Ok(parts.clone()));
        if let Some(next) = self.saves.save(parts) {
            self.send(next);
        }
    }

    /// Sends a save: the parts, the hash of the file they were made from, and whether to write over a newer one.
    fn send(&self, (parts, base, force): (Parts, String, bool)) {
        let project = self.project.clone();
        self.call("parts_save", json!({ "parts": parts, "base": base, "force": force }), move |r| Incoming::Saved(project, r.map(|v| v.as_str().unwrap_or_default().to_string())));
    }

    /// Asks for the part's commits once, and its errors every `ERRORS_EVERY`, once its save has landed: its commits
    /// are found by the parts file, which doesn't have it (or its change) until then.
    fn ask(&mut self, part: &Part, ui: &mut Ui) {
        if self.saves.saving() {
            return;
        }
        let asks = self.asks;
        if self.commits.as_ref().is_none_or(|(id, _)| *id != part.id) {
            let id = part.id.clone();
            self.commits = Some((id.clone(), Ok(Value::Null)));
            self.call("parts_commits", json!({ "id": id.clone(), "limit": 15 }), move |r| Incoming::Commits(asks, id, r));
        }
        // Its open tickets, once for each part shown
        let search = part.ticket_search.trim().to_string();
        let asked_for = format!("{}|{search}", part.id);
        if !search.is_empty() && self.open_tickets.as_ref().is_none_or(|(id, _)| *id != asked_for) {
            self.open_tickets = Some((asked_for.clone(), Ok(Value::Null)));
            self.call("tickets_list", json!({ "search": search, "everyone": true }), move |r| Incoming::Tickets(asks, asked_for, r));
        }
        if part.logs.trim().is_empty() {
            return;
        }
        let stale = self.errors.as_ref().is_none_or(|(id, _)| *id != part.id) || self.errors_at.is_none_or(|at| at.elapsed() >= ERRORS_EVERY);
        if stale && !self.asking_errors {
            self.asking_errors = true;
            self.errors_at = Some(Instant::now());
            let id = part.id.clone();
            let query = Query { search: format!("{} level=error", part.logs.trim()), minutes: Some(ERROR_DAYS * 24 * 60), bucket: String::from("day"), limit: Some(5), ..Default::default() };
            self.call("logs_query", json!({ "query": query }), move |r| Incoming::Errors(asks, id, r));
        }
        ui.ctx().request_repaint_after(ERRORS_EVERY.as_secs_f64());
    }

    fn run_script(&mut self, path: &str) {
        // (In a protected environment, asked first)
        if let Some(path) = self.confirm.check(&self.app, path.to_string()) {
            self.send_script(&path, false);
        }
    }

    fn send_script(&mut self, path: &str, confirmed: bool) {
        let (path, said) = (path.to_string(), path.to_string());
        self.call("run_script", json!({ "terminalId": path.clone(), "args": [], "queue": crate::terminals::switch_on(&self.app, "app-script-queue"), "inSeparateWindow": crate::terminals::switch_on(&self.app, "app-script-separate-window"), "confirmed": confirmed }), move |r| match r {
            Ok(_) => Incoming::Note(format!("Started {said}."), "success"),
            Err(err) => Incoming::Refused((said, confirmed), err),
        });
        self.asked.push(Asked::Started(path));
    }

    /// The AI Guide's guided actions here, while a project is open.
    pub fn guide_actions(&self) -> Vec<crate::ai_guide::GuideAction> {
        crate::ai_guide::actions_of(&self.app, &[&crate::ai_guide::PARTS])
    }

    /// Runs one of `guide_actions` by its id.
    pub fn guide_run(&mut self, id: &str) {
        if id == crate::ai_guide::PARTS.id {
            self.guide.start(&crate::ai_guide::PARTS);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load();
        self.receive();
        let wake = self.wake.clone();
        if let Some((path, confirmed)) = self.trust.ui(ui, &self.app, &wake) {
            self.send_script(&path, confirmed);
        }
        if let Some(path) = self.confirm.ui(ui, "run this script") {
            self.send_script(&path, true);
        }
        let parts = match &self.parts {
            Some(Ok(parts)) if self.project.is_some() => Some(parts.clone()),
            _ => None,
        };
        let actions = if parts.is_some() { vec![crate::widgets::Action::icon("Add Part", "plus", "success")] } else { Vec::new() };
        let pressed = crate::layout::screen_header(ui, "Parts", Some("One view per app, form or service: its errors, commits, docs, tickets, scripts and code together."), &actions);
        if pressed.first().is_some_and(|p| p.clicked()) {
            self.start_editing(None, Part::default());
        }
        if self.project.is_none() {
            ui.wrapped_label("Open a project to see its parts.");
            return;
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        // A save refused as the parts file changed since it was read: Reload or Save Anyway
        match self.saves.ui(ui, taskproxy::services::parts::PARTS_FILE) {
            Some(crate::save_conflict::Choice::Reload) => self.read(),
            Some(crate::save_conflict::Choice::SaveAnyway) => {
                if let Some(next) = self.saves.save_anyway() {
                    self.send(next);
                }
            }
            None => {}
        }
        // The AI Guide's proposal, and the list read again once what was chosen is saved
        if self.guide.ui(ui) {
            self.read();
        }
        let parts = match (&self.parts, parts) {
            (_, Some(parts)) => parts,
            (Some(Err(err)), _) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            _ => {
                ui.weak("Reading the project's parts…");
                return;
            }
        };
        self.editor_ui(ui, &parts);
        self.delete_ui(ui, &parts);
        if parts.parts.is_empty() {
            let what = format!("A part is an app, a form, a service: anything you look into as one. Give it its code, its entries in the logs, its docs pages, its tickets and its scripts, chosen from the project's own, and its view shows them all together: its recent errors and commits, its pages and tickets, and buttons for its scripts. Parts are saved in {PARTS_FILE}, committed with the project.");
            if crate::layout::empty_state(ui, "No parts yet", &what, Some(crate::widgets::Action::icon("Add Part", "plus", "success"))) {
                self.start_editing(None, Part::default());
            }
            return;
        }
        // With many, a search narrows them
        if parts.parts.len() > 6 {
            crate::layout::toolbar(ui, |ui| crate::widgets::text_field(ui, "Find a part", &mut self.filter, "A name or group", false), &[]);
        }
        // The parts beside the one chosen; one at a time when narrow, the part once one is chosen
        let reveal = self.reveal.take();
        let me = std::cell::RefCell::new(&mut *self);
        crate::layout::list_detail(
            ui,
            "parts-split",
            crate::layout::ListDetail::new("Parts and the part chosen", ("Parts", "Part")),
            reveal,
            |ui| ui.scroll_area("parts-list", f32::INFINITY, |ui| me.borrow_mut().list_ui(ui, &parts)),
            |ui| crate::layout::scroll_clear_of_help(ui, "parts-part", f32::INFINITY, |ui| me.borrow_mut().chosen_ui(ui, &parts)),
        );
    }

    /// Chooses part `id` (None: none), showing it when only one pane fits.
    fn choose(&mut self, id: Option<String>) {
        self.reveal = Some(if id.is_some() { fabric_ui::widgets::SplitPane::Second } else { fabric_ui::widgets::SplitPane::First });
        self.chosen = id;
    }

    /// Every part, as a card under its group, with Edit (where Delete is) and Open.
    fn list_ui(&mut self, ui: &mut Ui, parts: &Parts) {
        let filter = self.filter.trim().to_lowercase();
        let shown: Vec<(usize, &Part)> = parts.parts.iter().enumerate().filter(|(_, p)| filter.is_empty() || crate::pickers::matches(&format!("{} {} {}", p.name, p.group, p.description), &filter)).collect();
        if shown.is_empty() {
            ui.weak("No parts match.");
        }
        // By group, A to Z, the parts in none last
        let mut groups: Vec<String> = shown.iter().map(|(_, p)| p.group.trim().to_string()).collect();
        groups.sort_by_key(|g| (g.is_empty(), g.to_lowercase()));
        groups.dedup();
        let titled = groups.iter().any(|g| !g.is_empty());
        let mut open = None;
        let mut edit = None;
        let accent = crate::widgets::color(ui, "info");
        for (g, group) in groups.iter().enumerate() {
            if titled {
                if g > 0 {
                    ui.add_space(crate::layout::SECTION_GAP);
                }
                crate::widgets::strong(ui, if group.is_empty() { "Other parts" } else { group });
            }
            for (at, part) in shown.iter().filter(|(_, p)| p.group.trim() == group) {
                ui.add_space(crate::layout::ROW_GAP);
                let chosen = self.chosen.as_deref() == Some(part.id.as_str());
                ui.push_id(("part", part.id.as_str()), |ui| {
                    crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, if chosen { accent } else { None }, |ui| {
                        crate::widgets::strong(ui, &part.name);
                        if !part.description.is_empty() {
                            ui.weak(&part.description);
                        }
                        ui.small(&summary(part));
                        let (_, pressed) = crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon("Edit", "pencil", "secondary"), crate::widgets::Action::icon("Open", "eye", "primary")]);
                        ui.access(&pressed[0], fabric_ui::Role::Button, &format!("Edit {}", part.name));
                        ui.access(&pressed[1], fabric_ui::Role::Button, &format!("Open {}", part.name));
                        if pressed[0].clicked() {
                            edit = Some(*at);
                        }
                        if pressed[1].clicked() {
                            open = Some(part.id.clone());
                        }
                    });
                });
            }
        }
        if let Some(id) = open {
            self.choose(Some(id));
        }
        if let Some(at) = edit {
            self.start_editing(Some(at), parts.parts[at].clone());
        }
    }

    /// The part chosen, or what to do to see one.
    fn chosen_ui(&mut self, ui: &mut Ui, parts: &Parts) {
        match self.part() {
            Some(part) => self.part_ui(ui, &part, parts),
            None => {
                ui.weak("Choose a part to see it here.");
            }
        }
    }

    /// One part's view: its name with Edit (where Delete is), then its errors, commits, docs, tickets, scripts and code.
    fn part_ui(&mut self, ui: &mut Ui, part: &Part, parts: &Parts) {
        let (_, pressed) = crate::widgets::action_row(
            ui,
            |ui| {
                ui.heading(&part.name);
            },
            &[crate::widgets::Action::icon("Edit", "pencil", "secondary")],
        );
        if pressed[0].clicked()
            && let Some(at) = parts.parts.iter().position(|p| p.id == part.id)
        {
            self.start_editing(Some(at), part.clone());
        }
        self.ask(part, ui);
        if !part.group.is_empty() {
            ui.small(&part.group);
        }
        let (link, ticked) = crate::webui_md::with_tasks(|| if part.description.is_empty() { None } else { crate::page_media::markdown_ui(ui, &self.app, &part.description) });
        // (A task ticked in what it says is saved with the parts)
        if let Some(description) = ticked.and_then(|t| crate::page_media::toggle_task(&part.description, t.task)) {
            let mut parts = parts.clone();
            if let Some(part) = parts.parts.iter_mut().find(|p| p.id == part.id) {
                part.description = description;
            }
            self.save(parts);
        }
        if let Some(url) = link {
            let (inbox, wake) = (self.inbox.clone(), self.wake.clone());
            crate::layout::open_link(&self.app, &url, move |err| {
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Incoming::Note(format!("The link couldn't be opened: {err}"), "danger"));
                }
                wake();
            });
        }
        self.errors_ui(ui, part);
        self.commits_ui(ui);
        self.links_ui(ui, part);
    }

    /// Asks before deleting the part asked to be (from its Edit dialog).
    fn delete_ui(&mut self, ui: &mut Ui, parts: &Parts) {
        let Some(id) = self.confirm_delete.clone() else { return };
        let mut open = true;
        let name = parts.parts.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_default();
        if let Some(yes) = ui.confirm_dialog(&mut open, "Delete Part", &format!("Delete {name} from the project's parts? Its code, logs and pages are left as they are."), "Delete", "Cancel") {
            if yes {
                let mut next = parts.clone();
                next.parts.retain(|p| p.id != id);
                self.save(next);
            }
            self.confirm_delete = None;
        } else if !open {
            self.confirm_delete = None;
        }
    }

    /// Its recent errors in the log index, by day, and the newest, with Open in Logs at the right of its title.
    fn errors_ui(&mut self, ui: &mut Ui, part: &Part) {
        let search = !part.logs.trim().is_empty();
        let actions = if search { vec![crate::widgets::Action::icon("Open in Logs", "list", "secondary")] } else { Vec::new() };
        if crate::layout::section_header(ui, &format!("Errors in the last {ERROR_DAYS} days"), &actions).first().is_some_and(|r| r.clicked()) {
            self.asked.push(Asked::Logs(part.logs.trim().to_string()));
        }
        if !search {
            ui.weak("Give the part its search in the logs (Edit) to see its errors.");
            return;
        }
        match self.errors.as_ref().filter(|(id, _)| *id == part.id).map(|(_, r)| r.clone()) {
            None => ui.weak("Searching the logs…"),
            Some(Err(err)) => ui.weak(&err),
            Some(Ok(answer)) => {
                let total = answer["total"].as_u64().unwrap_or(0);
                let indexed = answer["sources"].as_array().is_some_and(|s| !s.is_empty());
                if !indexed {
                    ui.weak("No logs are indexed: mark a source Index for searches and reports on the Logs page.")
                } else if total == 0 {
                    ui.weak("None.")
                } else {
                    let bars: Vec<ChartBar> = answer["buckets"].as_array().into_iter().flatten().map(|b| ChartBar::new(b["name"].as_str().unwrap_or_default(), vec![b["counts"][0].as_f64().unwrap_or(0.0)])).collect();
                    let _ = ui.bar_chart(&format!("{}'s errors by day", part.name), &["Errors"], &bars, 80.0);
                    for entry in answer["entries"].as_array().into_iter().flatten() {
                        ui.weak(&crate::logs::entry_summary(entry));
                    }
                    ui.weak(&format!("{} error{}", fabric_ui::widgets::chart_number(total as f64), if total == 1 { "" } else { "s" }))
                }
            }
        };
    }

    /// The recent commits that touched its code.
    fn commits_ui(&mut self, ui: &mut Ui) {
        crate::layout::section(ui, "Recent commits to its code", None, |_| {});
        match self.commits.as_ref().map(|(_, r)| r.clone()) {
            None | Some(Ok(Value::Null)) => {
                ui.weak("Reading…");
            }
            Some(Err(err)) => {
                ui.weak(&err);
            }
            Some(Ok(Value::Array(commits))) if commits.is_empty() => {
                ui.weak("None found.");
            }
            Some(Ok(commits)) => {
                for c in commits.as_array().into_iter().flatten() {
                    let when = chrono::DateTime::from_timestamp(c["time"].as_i64().unwrap_or(0), 0).map(|t| crate::clock::local(&t).format("%Y-%m-%d").to_string()).unwrap_or_default();
                    let repo = c["repo"].as_str().filter(|r| !r.is_empty()).map(|r| format!("{r}  ")).unwrap_or_default();
                    ui.wrapped_label(&format!("{when}  {repo}{}  {}  ({})", c["short"].as_str().unwrap_or_default(), c["summary"].as_str().unwrap_or_default(), c["author"].as_str().unwrap_or_default()));
                }
            }
        }
    }

    /// Its docs, tickets, scripts and code.
    fn links_ui(&mut self, ui: &mut Ui, part: &Part) {
        let pages = nav_pages(&taskproxy::shell_view::navigation_value(&self.app));
        crate::layout::section(ui, "Docs", None, |_| {});
        if part.docs.is_empty() {
            ui.weak("None yet.");
        }
        ui.horizontal_wrapped(|ui| {
            for (i, doc) in part.docs.iter().enumerate() {
                let name = pages.iter().find(|(_, url)| url == doc).map(|(n, _)| n.clone()).unwrap_or_else(|| doc.clone());
                if ui.push_id(("doc", i), |ui| crate::widgets::button(ui, &name, "info")).clicked() {
                    self.asked.push(Asked::Go(doc.clone()));
                }
            }
        });
        crate::layout::section(ui, "Tickets", None, |_| {});
        if part.tickets.is_empty() && part.ticket_search.trim().is_empty() {
            ui.weak("None yet.");
        }
        if !part.ticket_search.trim().is_empty() {
            self.open_tickets_ui(ui, part);
        }
        ui.horizontal_wrapped(|ui| {
            for (i, link) in part.tickets.iter().enumerate() {
                if ui.push_id(("ticket", i), |ui| crate::widgets::button(ui, &link.name, "info")).clicked() {
                    if link.to.starts_with('/') {
                        self.asked.push(Asked::Go(link.to.clone()));
                    } else if link.to.starts_with("https://") || link.to.starts_with("http://") {
                        let url = link.to.clone();
                        self.call("open_url", json!({ "url": url }), |r| match r {
                            Ok(_) => Incoming::Note(String::new(), "info"),
                            Err(err) => Incoming::Note(err, "danger"),
                        });
                    }
                }
            }
        });
        crate::layout::section(ui, "Scripts", None, |_| {});
        if part.scripts.is_empty() {
            ui.weak("None yet.");
        }
        ui.horizontal_wrapped(|ui| {
            for (i, script) in part.scripts.iter().enumerate() {
                let name = std::path::Path::new(script).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| script.clone());
                if ui.push_id(("script", i), |ui| crate::widgets::button(ui, &name, "success")).clicked() {
                    self.run_script(script);
                }
            }
        });
        crate::layout::section(ui, "Code", None, |_| {});
        if part.code.is_empty() {
            ui.weak("None yet.");
        }
        for (i, path) in part.code.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(path);
                if !path.contains(['*', '?']) && ui.push_id(("code", i), |ui| ui.small_button("Open in Files")).clicked() {
                    crate::files::open_in_files(&self.app, path);
                    self.asked.push(Asked::Go(String::from("/files")));
                }
            });
        }
    }

    /// Its open tickets, as the ticket plugins find them by its search, each opening in the browser.
    fn open_tickets_ui(&mut self, ui: &mut Ui, part: &Part) {
        let asked_for = format!("{}|{}", part.id, part.ticket_search.trim());
        match self.open_tickets.as_ref().filter(|(id, _)| *id == asked_for).map(|(_, r)| r.clone()) {
            None | Some(Ok(Value::Null)) => {
                ui.weak("Asking the ticket plugins…");
            }
            Some(Err(err)) => {
                ui.weak(&err);
            }
            Some(Ok(list)) => {
                let list = list.as_array().cloned().unwrap_or_default();
                if list.is_empty() {
                    ui.weak("No open tickets match its search, or no ticket plugin is set up here.");
                }
                for (i, t) in list.iter().enumerate() {
                    if let Some(err) = t["error"].as_str() {
                        ui.weak(&format!("{}: {err}", t["name"].as_str().unwrap_or_default()));
                        continue;
                    }
                    let label = format!("{} {}", t["reference"].as_str().unwrap_or_default(), t["title"].as_str().unwrap_or_default());
                    let url = t["url"].as_str().unwrap_or_default().to_string();
                    let r = ui.push_id(("open-ticket", i), |ui| ui.add_enabled(url.starts_with("https://") || url.starts_with("http://"), |ui| crate::widgets::link(ui, &label)));
                    if r.clicked() {
                        self.call("open_url", json!({ "url": url }), |r| match r {
                            Ok(_) => Incoming::Note(String::new(), "info"),
                            Err(err) => Incoming::Note(err, "danger"),
                        });
                    }
                }
            }
        }
    }
}

/// What a part has, in a line: how many code paths, pages and scripts, and its searches.
fn summary(part: &Part) -> String {
    let count = |n: usize, one: &str, many: &str| (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }));
    let mut bits: Vec<String> = [count(part.code.len(), "code path", "code paths"), count(part.docs.len(), "page", "pages"), count(part.scripts.len(), "script", "scripts"), count(part.tickets.len(), "ticket link", "ticket links")].into_iter().flatten().collect();
    if !part.logs.trim().is_empty() {
        bits.push(format!("logs: {}", part.logs.trim()));
    }
    if !part.ticket_search.trim().is_empty() {
        bits.push(format!("tickets: {}", part.ticket_search.trim()));
    }
    if bits.is_empty() { String::from("Nothing added yet: Edit it to add its code, pages and scripts.") } else { bits.join(" · ") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Role, vec2};

    /// A Delete asked about in one project stayed asked once another opened, and Yes deleted that one's part with
    /// the same id.
    #[test]
    fn a_delete_asked_about_in_another_project_is_not_asked_here() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = PartsPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/projects/before"));
        page.confirm_delete = Some(String::from("checkout"));
        page.load();
        assert!(page.confirm_delete.is_none());
    }

    #[test]
    fn a_new_parts_id_is_its_own_and_pages_keep_their_names() {
        let parts = Parts { parts: vec![Part { id: String::from("contact-form"), ..Default::default() }] };
        assert_eq!(id_for("Contact Form", &parts), "contact-form-2");
        let nav = json!([{ "name": "Guide", "url": "/a", "children": [{ "name": "Forms", "url": "/b", "children": null }] }, { "name": "Folder", "url": "", "children": null }]);
        assert_eq!(nav_pages(&nav), [(String::from("Guide"), String::from("/a")), (String::from("Forms"), String::from("/b"))]);
        let full = Part { code: vec![String::from("a")], docs: vec![String::from("/a"), String::from("/b")], logs: String::from("form=contact"), ..Default::default() };
        assert_eq!(summary(&full), "1 code path · 2 pages · logs: form=contact");
    }

    /// Parts saved in one project, answered once another opened, became that project's list, so its next save wrote
    /// the first project's parts into it.
    #[test]
    fn parts_saved_in_another_project_are_not_shown_here() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = PartsPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/projects/open-now"));
        page.parts = Some(Ok(Parts::default()));
        let other = Parts { parts: vec![Part { id: String::from("shop"), name: String::from("Shop"), ..Default::default() }] };
        page.saves.save(other);
        page.inbox.lock().unwrap().push(Incoming::Saved(Some(String::from("/projects/before")), Ok(String::from("theirs"))));
        page.receive();
        assert_eq!(page.parts, Some(Ok(Parts::default())), "this project's parts kept");
        assert!(page.note.is_none());
    }

    /// Steps `h` until `done`, a frame at a time.
    fn until(h: &mut fabric_ui::Harness<'_>, what: &str, done: &dyn Fn(&fabric_ui::Harness<'_>) -> bool) {
        let started = Instant::now();
        loop {
            h.step();
            if done(h) {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
            std::thread::sleep(Duration::from_millis(5));
        }
        crate::ui::settle(h);
    }

    /// Clicks a widget once it's shown, brought into view in the dialog's scrolling form first.
    fn click_shown(h: &mut fabric_ui::Harness<'_>, role: Role, label: &str) {
        // (Everything asked for landed first, so nothing moves it between the frame it's found in and the click)
        crate::ui::settle(h);
        until(h, label, &|h| h.query(role, label).is_some());
        h.request(role, label, fabric_ui::AccessAction::ScrollIntoView);
        crate::ui::settle(h);
        h.click(role, label);
        crate::ui::settle(h);
    }

    /// Opens `root` as the project, its log sources indexed, and Parts drawn on it.
    async fn parts_on(dir: &std::path::Path, root: &std::path::Path) -> std::rc::Rc<std::cell::RefCell<PartsPage>> {
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "logs_index", Args::new(json!({ "offset": 0 })).unwrap()).await.unwrap();
        // (Its own thread reads the logs: every line in before Parts is drawn, so its choices are read whole once,
        // never part way; the limit only ends a test whose index never reads them)
        let lines = std::fs::read_to_string(root.join("logs/app.log")).map(|t| t.lines().count()).unwrap_or(0);
        let started = Instant::now();
        loop {
            let query = Args::new(json!({ "query": { "search": "", "limit": 0 } })).unwrap();
            let read = taskproxy::commands::from_window(&app, "taskproxy", "logs_query", query).await.map(|v| v["total"].as_u64().unwrap_or(0)).unwrap_or(0);
            if read as usize >= lines {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "the index read {read} of {lines} lines");
            tokio::task::yield_now().await;
        }
        std::rc::Rc::new(std::cell::RefCell::new(PartsPage::new(app, Arc::new(|| {}))))
    }

    /// A part is added in the dialog choosing its file, its log search's value, its page and its script from the
    /// project's own, then shows its commits, its errors from the log index, its docs and its scripts, each a button
    /// that asks the shell for what it opens. Its script, in a project not trusted yet, asks to trust it and runs once
    /// it is (2026-12-12: only a note said to trust it).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_part_is_added_from_choices_and_shows_its_commits_errors_docs_and_scripts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("site/forms")).unwrap();
        std::fs::write(root.join("site/forms/contact.cfm"), "1").unwrap();
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/Deploy.ps1"), "1").unwrap();
        crate::repo_setup::TEST.init(&root).unwrap();
        crate::repo_setup::TEST.commit_all(&root, "Add the contact form").unwrap();
        std::fs::create_dir_all(root.join("logs")).unwrap();
        // (Yesterday's, as only the last `ERROR_DAYS` days' errors show: a fixed date failed once it was that long ago)
        let yesterday = (chrono::Utc::now() - chrono::Duration::days(1)).format("%Y-%m-%d");
        std::fs::write(root.join("logs/app.log"), format!("{yesterday} 10:00:00 ERROR form=contact failed\n{yesterday} 10:01:00 ERROR form=order failed\n")).unwrap();
        std::fs::create_dir_all(root.join(".taskproxy/logs")).unwrap();
        std::fs::write(root.join(".taskproxy/logs/sources.json"), json!({ "sources": [{ "id": "app", "name": "App", "path": "logs/app.log", "index": true }] }).to_string()).unwrap();
        std::fs::write(root.join(".taskproxy/Navigation.json"), json!([{ "name": "Guides", "icon": "folder", "url": "", "children": [{ "name": "Contact Guide", "icon": "book", "url": "/guide", "children": null }] }]).to_string()).unwrap();
        let page = parts_on(dir.path(), &root).await;
        let app = page.borrow().app.clone();
        crate::testing::play_pwsh(&app, |_, _| 0);
        let drawn = page.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 1400.0)).step();
        click_shown(&mut h, Role::Button, "Add Part");
        h.focus(Role::TextInput, "Name");
        h.type_text("Contact form");
        // Its code, found by a word of its path
        click_shown(&mut h, Role::Button, "Choose a File or Folder");
        h.focus(Role::TextInput, "Find files by name");
        h.type_text("contact");
        click_shown(&mut h, Role::TreeItem, "contact.cfm");
        click_shown(&mut h, Role::Button, "Choose");
        h.get(Role::Label, "site/forms/contact.cfm");
        // Its log search, from a field's values the index knows, with its count
        click_shown(&mut h, Role::ComboBox, "Field");
        h.click(Role::ListBoxOption, "form");
        crate::ui::settle(&mut h);
        click_shown(&mut h, Role::Button, "form=contact (1)");
        until(&mut h, "its count", &|h| h.query(Role::Label, "1 indexed entry matches").is_some());
        // Its page, by its nav folder, and its script
        h.request(Role::TextInput, "Find pages", fabric_ui::AccessAction::ScrollIntoView).step();
        h.focus(Role::TextInput, "Find pages");
        h.type_text("guides");
        click_shown(&mut h, Role::Button, "Guides / Contact Guide");
        h.request(Role::Button, "Choose Scripts", fabric_ui::AccessAction::ScrollIntoView).step();
        crate::path_picker::tests::choose_with(&mut h, "Choose Scripts", &["Deploy.ps1"], "Add");
        h.click(Role::Button, "Save Part");
        crate::ui::settle(&mut h);
        until(&mut h, "saved and shown", &|h| h.query(Role::Heading, "Contact form").is_some());
        let saved: Parts = serde_json::from_str(&std::fs::read_to_string(root.join(PARTS_FILE)).unwrap()).unwrap();
        let part = &saved.parts[0];
        assert_eq!((part.code.as_slice(), part.logs.as_str(), part.docs.as_slice(), part.scripts.as_slice()), (&[String::from("site/forms/contact.cfm")][..], "form=contact", &[String::from("/guide")][..], &[String::from("scripts/Deploy.ps1")][..]));
        until(&mut h, "its commit", &|h| h.all(Role::Label).iter().any(|n| n.label.contains("Add the contact form")));
        until(&mut h, "its error, not the order form's", &|h| h.query(Role::Label, "1 error").is_some());
        h.click(Role::Button, "Contact Guide");
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Deploy");
        crate::ui::settle(&mut h);
        until(&mut h, "asked to trust", &|h| h.query(Role::Button, "Trust Project").is_some());
        h.click(Role::Button, "Trust Project");
        until(&mut h, "started once trusted", &|h| h.all(Role::Label).iter().any(|n| n.label == "Started scripts/Deploy.ps1."));
        assert!(taskproxy::shell_view::open_project_trusted(&app));
        h.click(Role::Button, "Open in Logs");
        crate::ui::settle(&mut h);
        let asked: Vec<String> = page.borrow_mut().asked.drain(..).map(|a| match a {
            Asked::Go(to) => format!("go {to}"),
            Asked::Logs(search) => format!("logs {search}"),
            Asked::Started(terminal) => format!("started {terminal}"),
        }).collect();
        assert_eq!(asked, ["go /guide", "started scripts/Deploy.ps1", "started scripts/Deploy.ps1", "logs form=contact"], "asked, then again once trusted");
        // Listed beside it, with Edit and Open
        h.get(Role::Button, "Open Contact form");
        h.get(Role::Button, "Edit Contact form");
    }

    /// Editing a part: a code folder chosen offers its scripts and the pages naming it, each added with a click; the
    /// part is then deleted from its Edit dialog only once that's confirmed, leaving the empty page that explains parts.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_part_is_edited_with_a_folders_suggestions_and_deleted_after_confirming() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("site/shop/tools")).unwrap();
        std::fs::write(root.join("site/shop/tools/Reset.ps1"), "1").unwrap();
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::write(root.join(".taskproxy/pages/p1.md"), "---\ntitle: \"Shop Guide\"\n---\n\nHow the shop takes orders.\n").unwrap();
        std::fs::write(root.join(".taskproxy/Navigation.json"), json!([{ "name": "Shop Guide", "icon": "book", "url": "/p1", "children": null }]).to_string()).unwrap();
        std::fs::write(root.join(PARTS_FILE), json!({ "parts": [{ "id": "shop", "name": "Shop", "group": "Apps" }] }).to_string()).unwrap();
        let page = parts_on(dir.path(), &root).await;
        let drawn = page.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 1400.0)).step();
        click_shown(&mut h, Role::Button, "Edit Shop");
        crate::path_picker::tests::choose(&mut h, "Choose a File or Folder", &["site", "shop"]);
        click_shown(&mut h, Role::Button, "Add script site/shop/tools/Reset.ps1");
        click_shown(&mut h, Role::Button, "Add page Shop Guide");
        assert!(h.query(Role::Button, "Add page Shop Guide").is_none(), "added once");
        h.click(Role::Button, "Save Part").step();
        until(&mut h, "saved", &|_| std::fs::read_to_string(root.join(PARTS_FILE)).is_ok_and(|t| t.contains("Reset.ps1")));
        let saved: Parts = serde_json::from_str(&std::fs::read_to_string(root.join(PARTS_FILE)).unwrap()).unwrap();
        assert_eq!((saved.parts[0].code.clone(), saved.parts[0].docs.clone(), saved.parts[0].group.as_str()), (vec![String::from("site/shop")], vec![String::from("/p1")], "Apps"));
        until(&mut h, "the dialog closed", &|_| page.borrow().editing.is_none());
        // Deleted from its Edit dialog, only once confirmed
        click_shown(&mut h, Role::Button, "Edit Shop");
        click_shown(&mut h, Role::Button, "Delete Part");
        until(&mut h, "asked", &|h| h.query(Role::AlertDialog, "Delete Part").is_some());
        assert!(page.borrow().editing.is_none(), "the Edit dialog closed for the question");
        h.press(fabric_ui::Key::Escape).step();
        h.step();
        assert_eq!(serde_json::from_str::<Parts>(&std::fs::read_to_string(root.join(PARTS_FILE)).unwrap()).unwrap().parts.len(), 1);
        click_shown(&mut h, Role::Button, "Edit Shop");
        click_shown(&mut h, Role::Button, "Delete Part");
        until(&mut h, "asked again", &|h| h.query(Role::AlertDialog, "Delete Part").is_some());
        h.click(Role::Button, "Delete").step();
        until(&mut h, "deleted, and parts explained", &|h| h.query(Role::Label, "No parts yet").is_some());
        // (Shown at once, and written after)
        until(&mut h, "deleted from its file", &|_| std::fs::read_to_string(root.join(PARTS_FILE)).is_ok_and(|t| serde_json::from_str::<Parts>(&t).is_ok_and(|p| p.parts.is_empty())));
    }

    /// A part deleted after the parts file changed on disk (a pull) is refused and shown as a conflict, the file left
    /// as it is; Reload (asked first) shows the file's parts, and Save Anyway writes the change over the file.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_save_over_a_parts_file_changed_since_is_a_conflict_until_reloaded_or_saved_anyway() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(PARTS_FILE), json!({ "parts": [{ "id": "shop", "name": "Shop" }, { "id": "web", "name": "Web" }] }).to_string()).unwrap();
        let page = parts_on(dir.path(), &root).await;
        let drawn = page.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 1400.0)).step();
        let ids = |page: &std::rc::Rc<std::cell::RefCell<PartsPage>>| page.borrow().parts.clone().and_then(Result::ok).map(|p| p.parts.into_iter().map(|p| p.id).collect::<Vec<_>>()).unwrap_or_default();
        let delete_shop = |h: &mut fabric_ui::Harness<'_>| {
            click_shown(h, Role::Button, "Edit Shop");
            click_shown(h, Role::Button, "Delete Part");
            until(h, "asked", &|h| h.query(Role::AlertDialog, "Delete Part").is_some());
            h.click(Role::Button, "Delete").step();
        };
        until(&mut h, "listed", &|_| ids(&page).len() == 2);
        // A pull adds Docs meanwhile
        let theirs = json!({ "parts": [{ "id": "shop", "name": "Shop" }, { "id": "web", "name": "Web" }, { "id": "docs", "name": "Docs" }] }).to_string();
        std::fs::write(root.join(PARTS_FILE), &theirs).unwrap();
        delete_shop(&mut h);
        until(&mut h, "the conflict", &|h| h.query(Role::Button, "Save Anyway").is_some());
        assert_eq!(std::fs::read_to_string(root.join(PARTS_FILE)).unwrap(), theirs, "nothing written over it");
        assert_eq!(ids(&page), ["web"], "the change kept until chosen");
        // Reload asks first, then shows what the file holds
        h.click(Role::Button, "Reload").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Discard My Change").step();
        until(&mut h, "read again", &|h| h.query(Role::Button, "Save Anyway").is_none() && ids(&page) == ["shop", "web", "docs"]);
        assert_eq!(std::fs::read_to_string(root.join(PARTS_FILE)).unwrap(), theirs);
        // Changed again meanwhile: Save Anyway writes the change over it
        std::fs::write(root.join(PARTS_FILE), json!({ "parts": [{ "id": "shop", "name": "Shop" }] }).to_string()).unwrap();
        delete_shop(&mut h);
        until(&mut h, "the conflict again", &|h| h.query(Role::Button, "Save Anyway").is_some());
        h.click(Role::Button, "Save Anyway").step();
        until(&mut h, "saved anyway", &|h| h.query(Role::Label, "Parts saved.").is_some());
        let saved: Parts = serde_json::from_str(&std::fs::read_to_string(root.join(PARTS_FILE)).unwrap()).unwrap();
        assert_eq!(saved.parts.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["web", "docs"]);
    }

    /// An answer asked in another project (part ids can be the same there) is left out.
    #[test]
    fn another_projects_answers_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = PartsPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/a"));
        let asked_there = page.asks;
        // (None is open in the app: opening it leaves /a)
        page.load();
        page.inbox.lock().unwrap().push(Incoming::Commits(asked_there, String::from("web"), Ok(json!([{ "short": "abc" }]))));
        page.receive();
        assert!(page.commits.is_none());
        page.inbox.lock().unwrap().push(Incoming::Commits(page.asks, String::from("web"), Ok(json!([]))));
        page.receive();
        assert!(page.commits.is_some());
    }

    /// A part shows before its save lands, so its commits were asked for while the parts file didn't have it yet. A
    /// refusal landing after the save's answer was kept: "That part isn't in this project's parts." until another
    /// part was shown.
    #[test]
    fn a_part_just_added_is_asked_about_only_once_its_saved() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(PartsPage::new(app, Arc::new(|| {}))));
        let part = Part { id: String::from("web"), name: String::from("Web"), logs: String::from("app=web"), ..Default::default() };
        let parts = Parts { parts: vec![part.clone()] };
        page.borrow_mut().parts = Some(Ok(parts.clone()));
        // (Its save on its way, answered below)
        page.borrow_mut().saves.save(parts);
        let asking = page.clone();
        let mut h = fabric_ui::Harness::new(move |ui| asking.borrow_mut().ask(&part, ui));
        h.step();
        assert!(page.borrow().commits.is_none() && !page.borrow().asking_errors, "nothing asked until it's saved");
        // Saved, with an answer from before it landing after it
        let before = page.borrow().asks;
        let refused = || Err(String::from("That part isn't in this project's parts."));
        page.borrow().inbox.lock().unwrap().extend([Incoming::Saved(None, Ok(String::from("saved"))), Incoming::Commits(before, String::from("web"), refused()), Incoming::Errors(before, String::from("web"), refused())]);
        page.borrow_mut().receive();
        assert!(page.borrow().commits.is_none() && page.borrow().errors.is_none(), "the older answers are left");
        h.step();
        assert_eq!(page.borrow().commits, Some((String::from("web"), Ok(Value::Null))), "asked once saved");
        assert!(page.borrow().asking_errors);
    }

    /// A part's open tickets are the ticket plugins' answer to its search, everyone's, each opening in the browser.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_parts_open_tickets_are_listed_from_its_search() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(PARTS_FILE), json!({ "parts": [{ "id": "checkout", "name": "Checkout", "ticketSearch": "checkout" }] }).to_string()).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let manifest = json!({ "id": "tracker", "name": "Tracker", "version": "2.3.0", "apiVersion": 1, "description": "", "category": "issue-tracking", "icon": "ticket", "permissions": {}, "pages": [], "contributes": ["tickets"] });
        taskproxy::shell_view::testing::show_plugins(&app, vec![manifest], |_, _, _| Value::Null, |_, request| {
            match request.get("tickets") {
                Some(asked) if asked["everyone"] == true && asked["search"] == "checkout" => json!([{ "key": "SHOP-9", "title": "Card declined twice", "url": "https://tracker.example.com/SHOP-9" }]),
                Some(_) => json!([]),
                None => json!({}),
            }
        }, |_| Vec::new(), json!([]))
        .unwrap();
        let played = taskproxy::os::play(&app);
        let page = std::rc::Rc::new(std::cell::RefCell::new(PartsPage::new(app, Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 1400.0)).step();
        click_shown(&mut h, Role::Button, "Open Checkout");
        let started = Instant::now();
        while h.query(Role::Link, "SHOP-9 Card declined twice").is_none() {
            assert!(started.elapsed() < Duration::from_secs(60), "{}", h.tree().dump());
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        h.click(Role::Link, "SHOP-9 Card declined twice").step();
        let started = Instant::now();
        while played.opened().is_empty() {
            assert!(started.elapsed() < Duration::from_secs(60), "opened");
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(played.opened(), ["https://tracker.example.com/SHOP-9"]);
        assert!(page.borrow().note.is_none(), "opening says nothing");
    }

    /// The AI Guide's Suggest the project's parts: the project's files go to the played model, its proposal shows in a dialog with what's
    /// new checked; one unchecked, Apply saves only the rest, and the screen reads its list again.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_ai_guide_proposes_parts_and_saves_only_those_checked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        for folder in ["site/checkout", "site/admin"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join("index.cfm"), "x").unwrap();
        }
        let (app, sent) = crate::ai_guide::tests::played(dir.path(), &root, r#"[{ "name": "Checkout", "group": "Apps", "code": ["site/checkout"], "reason": "its own folder" }, { "name": "Admin", "code": ["site/admin"] }]"#).await;
        let page = std::rc::Rc::new(std::cell::RefCell::new(PartsPage::new(app.clone(), std::sync::Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(fabric_ui::vec2(1100.0, 1200.0)).step();
        assert_eq!(page.borrow().guide_actions().iter().map(|a| a.0).collect::<Vec<_>>(), vec![crate::ai_guide::PARTS.id]);
        page.borrow_mut().guide_run(crate::ai_guide::PARTS.id);
        h.step();
        let saved = crate::ai_guide::tests::review_flow(&mut h, &crate::ai_guide::PARTS, "Admin", &root.join(PARTS_FILE), &|v| v["parts"].as_array().is_some_and(|l| !l.is_empty()));
        let parts: Parts = serde_json::from_value(saved).unwrap();
        assert_eq!(parts.parts, vec![Part { id: String::from("checkout"), name: String::from("Checkout"), group: String::from("Apps"), code: vec![String::from("site/checkout")], ..Default::default() }]);
        assert!(sent.lock().unwrap().contains("- site/checkout (1)"), "{}", sent.lock().unwrap());
        crate::ai_guide::tests::until(&mut h, "said and read again", &|h| h.query(fabric_ui::Role::Label, crate::ai_guide::PARTS.saved).is_some() && h.query(fabric_ui::Role::Dialog, crate::ai_guide::PARTS.title).is_none());
        crate::ui::settle(&mut h);
        h.steps(3);
        // (2026-12-21: reading the list again took the message away in the next frame)
        h.get(fabric_ui::Role::Label, crate::ai_guide::PARTS.saved);
    }
}
