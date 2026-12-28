//! The AI Guide (Tools' AI Guide tab, `ai.guide`): help from AI wherever you are, beside the page as the other tools
//! are. It shows:
//!
//! - **On this page**: the guided actions of the screen shown (Setup's, Services', Parts', Triggers', Runbooks',
//!   Agents' and Logs'), each a card with what it does and its button; the shell asks the screen for them (`guide_actions`) and
//!   runs the one chosen (`guide_run`). Other screens have none.
//! - **Ask**: a question sent to AI with where it's asked (`ai_guide_ask`: the screen and its help, the project, the
//!   project page shown, and the conversation so far, secrets masked), its answer drawn as markdown, links to the app's
//!   screens followed. The conversation is kept per screen until another project is opened.
//! - When AI isn't set up (no models, or the AI Guide off in Use AI For): what's missing, and **Open AI Settings**.
//!
//! The guided actions that propose a screen's list (Services, Parts, Triggers, Agents, Logs) share `Review`: it asks the
//! screen's command, shows what AI proposes in a dialog (new and changed ones checked, each with why), and saves only
//! what's checked when Apply is chosen.

use crate::layout::DialogForm;
use fabric_ui::{Role, Ui};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::ai_guide::{GUIDE_OFF, INTEGRATION, Proposal, Status, Turn};

type Wake = Arc<dyn Fn() + Send + Sync>;

/// Its name, as its Tools tab says it.
#[cfg(test)]
pub const BUTTON: &str = "AI Guide";
/// The panel's question field.
pub const ASK_HINT: &str = "Ask about this screen or Task Proxy";

/// A guided action as a screen offers it: its id, its label, and a line of what it does.
pub type GuideAction = (&'static str, String, String);

/// How a reviewed proposal is saved: the whole file through one command (its list replaced), or each chosen item
/// through a command of its own (an agent's file each).
#[derive(Clone, Copy, Debug)]
pub enum Saves {
    /// `command` with `{arg: the whole file}`.
    Whole(&'static str, &'static str),
    /// `command` with `{arg: item, id}` for each.
    Each(&'static str, &'static str),
}

/// A guided action that proposes a screen's list: what it's called, the command asking AI, its dialog, and how it saves.
#[derive(Debug)]
pub struct Guided {
    pub id: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    pub command: &'static str,
    pub title: &'static str,
    pub intro: &'static str,
    pub saves: Saves,
    pub saved: &'static str,
}

impl Guided {
    /// As the panel lists it.
    pub fn action(&'static self) -> GuideAction {
        (self.id, self.label.to_string(), self.about.to_string())
    }
}

pub static SERVICES: Guided = Guided {
    id: "suggest-services",
    label: "Suggest the project's services",
    about: "AI reads the project's compose file, package.json scripts, Procfile, scripts and config with ports, and proposes the services to run, saved only as you choose.",
    command: "project_services_guide",
    title: "Suggest Services with AI",
    intro: "The services AI found the project runs, from its files. Check what to apply: nothing is saved until you choose Apply.",
    saves: Saves::Whole("project_services_save", "services"),
    saved: "Services saved.",
};

pub static PARTS: Guided = Guided {
    id: "suggest-parts",
    label: "Suggest the project's parts",
    about: "AI reads the project's folders, routes, pages and log fields, and proposes its parts with their code, docs, log search and scripts, saved only as you choose.",
    command: "parts_guide",
    title: "Suggest Parts with AI",
    intro: "The parts AI found in the project, from its folders and files. Check what to apply: nothing is saved until you choose Apply.",
    saves: Saves::Whole("parts_save", "parts"),
    saved: "Parts saved.",
};

pub static TRIGGERS: Guided = Guided {
    id: "suggest-triggers",
    label: "Suggest triggers",
    about: "AI reads the project's scripts, CI and services, and proposes scripts to run on their own, such as building on a file change or testing after a pull, saved only as you choose.",
    command: "triggers_guide",
    title: "Suggest Triggers with AI",
    intro: "Triggers AI proposes for the project, from its scripts, CI and services. Each runs on this computer only once you turn it on. Check what to apply: nothing is saved until you choose Apply.",
    saves: Saves::Whole("triggers_save", "triggers"),
    saved: "Triggers saved.",
};

pub static AGENTS: Guided = Guided {
    id: "suggest-agents",
    label: "Suggest agents for this project",
    about: "AI reads the project's scripts, logs, ticket plugins and CI, and proposes agents with their instructions, tools and when they run, saved only as you choose.",
    command: "agents_guide",
    title: "Suggest Agents with AI",
    intro: "Agents AI proposes for the project. Their tools that change something always ask first, and none runs on its own until you turn it on. Check what to apply: nothing is saved until you choose Apply.",
    saves: Saves::Each("agents_save", "agent"),
    saved: "Agents saved.",
};

pub static LOGS: Guided = Guided {
    id: "suggest-log-sources",
    label: "Suggest log sources",
    about: "AI reads where the project writes logs: its logging configuration, log files and folders, scripts that write to files, and saved servers, and proposes log sources to follow, saved only as you choose.",
    command: "logs_guide",
    title: "Suggest Log Sources with AI",
    intro: "Log sources AI found the project writes, from its files and saved servers. Check what to apply: nothing is saved until you choose Apply, and your filters and watched patterns stay as they are.",
    saves: Saves::Whole("logs_save_settings", "settings"),
    saved: "Log sources saved.",
};

/// A screen's guided actions, while a project is open.
pub fn actions_of(app: &AppCtx, guided: &[&'static Guided]) -> Vec<GuideAction> {
    if taskproxy::shell_view::open_project_path(app).is_none() {
        return Vec::new();
    }
    guided.iter().map(|g| g.action()).collect()
}

enum Reply {
    Proposed(&'static Guided, String, Result<Value, String>),
    Saved(&'static Guided, Result<(), String>),
}

/// What AI proposed, shown in the dialog, and which of it is chosen.
struct Open {
    guided: &'static Guided,
    project: String,
    proposal: Proposal,
    take: Vec<bool>,
    /// Its save was refused as the screen's file changed since it was proposed (`save_conflict`): the dialog offers
    /// Reload (asked first: the proposal dropped, the screen reading its file again) and Save Anyway.
    conflict: bool,
    asking_reload: bool,
}

/// A guided action's proposal reviewed before saving: asked, shown in a dialog, and saved as chosen.
pub struct Review {
    app: AppCtx,
    wake: Wake,
    inbox: Arc<Mutex<Vec<Reply>>>,
    /// Asking AI, for which action.
    pub asking: Option<&'static Guided>,
    /// What the last ask or save said.
    pub note: Option<(String, &'static str)>,
    open: Option<Open>,
    saving: bool,
    /// Reload chosen in a conflict: the screen reads its file again (`ui` says so).
    reload: bool,
}

impl Review {
    pub fn new(app: AppCtx, wake: Wake) -> Review {
        Review { app, wake, inbox: Arc::default(), asking: None, note: None, open: None, saving: false, reload: false }
    }

    /// Another project opened: what was asked, said and proposed was the one before's, so it's let go, answers still
    /// on their way too (they land in the inbox let go of).
    pub fn reset(&mut self) {
        *self = Review::new(self.app.clone(), self.wake.clone());
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Reply + Send + 'static) {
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

    /// Asks AI for `guided`'s proposal, the dialog opening on its answer. Nothing while it's asking already; with the AI
    /// Guide off, says where to turn it on.
    pub fn start(&mut self, guided: &'static Guided) {
        let Some(project) = taskproxy::shell_view::open_project_path(&self.app) else { return };
        if self.asking.is_some() {
            return;
        }
        if !crate::ai::is_on(&self.app, INTEGRATION) {
            self.note = Some((String::from(GUIDE_OFF), "warning"));
            return;
        }
        self.asking = Some(guided);
        self.note = None;
        self.call(guided.command, json!({}), move |r| Reply::Proposed(guided, project, r));
    }

    /// Saves what's chosen of the proposal, into the project it was asked for only: another opened before a save goes
    /// in gets nothing (2026-12-10: the save went to whichever project was open when it ran).
    /// Each is saved against the file as it was proposed from (`Proposal::base`, an agent's `bases`), so one changed
    /// since is never written over unasked; `force` (Save Anyway) writes over it.
    fn save(&mut self, open: &Open, force: bool) {
        self.saving = true;
        let guided = open.guided;
        let (app, inbox, wake, project) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), open.project.clone());
        let calls: Vec<(&'static str, Value)> = match guided.saves {
            Saves::Whole(command, arg) => vec![(command, json!({ arg: taskproxy::services::ai_guide::applied(&open.proposal, &open.take), "base": open.proposal.base, "force": force }))],
            Saves::Each(command, arg) => taskproxy::services::ai_guide::each_applied(&open.proposal, &open.take)
                .into_iter()
                .map(|(item, id)| {
                    let base = id.as_ref().and_then(|id| open.proposal.bases.get(id)).cloned().unwrap_or_else(|| String::from(crate::save_conflict::NO_FILE));
                    (command, json!({ arg: item, "id": id, "base": base, "force": force }))
                })
                .collect(),
        };
        crate::ui::spawn_command(app.turns(), false, async move {
            let mut result = Ok(());
            for (command, args) in calls {
                if taskproxy::shell_view::open_project_path(&app).as_deref() != Some(project.as_str()) {
                    result = Err(String::from("another project was opened first, so it wasn't saved there"));
                    break;
                }
                let done = match Args::new(args) {
                    Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, command, args).await.map(|_| ()),
                    Err(err) => Err(err),
                };
                if let Err(err) = done {
                    result = Err(err);
                    break;
                }
            }
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Reply::Saved(guided, result));
            }
            wake();
        });
    }

    /// While asking, a line saying so; what the last ask or save said; and the dialog while there's a proposal.
    /// Whether what was chosen was saved this frame, or Reload was chosen in a conflict (the screen reads its list
    /// again).
    pub fn ui(&mut self, ui: &mut Ui) -> bool {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        let mut saved = false;
        for reply in self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default() {
            match reply {
                Reply::Proposed(guided, asked_for, result) => {
                    self.asking = None;
                    if project.as_deref() != Some(asked_for.as_str()) {
                        continue;
                    }
                    match result.and_then(|v| serde_json::from_value::<Proposal>(v).map_err(|err| err.to_string())) {
                        Ok(proposal) => {
                            let take = proposal.items.iter().map(|i| i.status != Status::Unchanged).collect();
                            self.open = Some(Open { guided, project: asked_for, proposal, take, conflict: false, asking_reload: false });
                        }
                        Err(err) => self.note = Some((format!("{} didn't work: {err}", guided.label), "danger")),
                    }
                }
                Reply::Saved(guided, result) => {
                    self.saving = false;
                    match result {
                        Ok(()) => {
                            self.open = None;
                            self.note = Some((String::from(guided.saved), "success"));
                            saved = true;
                        }
                        // (Said in the dialog, with Reload and Save Anyway)
                        Err(err) if crate::save_conflict::is_conflict(&err) => {
                            if let Some(open) = self.open.as_mut() {
                                open.conflict = true;
                            }
                            self.note = None;
                        }
                        Err(err) => self.note = Some((format!("It couldn't be saved: {err}"), "danger")),
                    }
                }
            }
        }
        if let Some(guided) = self.asking {
            ui.weak(&format!("{}: asking AI…", guided.label));
        }
        if let Some((text, variant)) = self.note.clone()
            && self.open.is_none()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        self.dialog_ui(ui, project.as_deref());
        saved || std::mem::take(&mut self.reload)
    }

    fn dialog_ui(&mut self, ui: &mut Ui, project: Option<&str>) {
        let Some(mut open) = self.open.take() else { return };
        if project != Some(open.project.as_str()) {
            return;
        }
        let changes = open.proposal.items.iter().zip(&open.take).any(|(i, t)| *t && i.status != Status::Unchanged);
        let offered: Vec<usize> = (0..open.proposal.items.len()).filter(|i| open.proposal.items[*i].status != Status::Unchanged).collect();
        let hint = if offered.is_empty() {
            Some("AI found nothing to add or change: everything it found is listed already.")
        } else if !changes {
            Some("Check what to apply.")
        } else {
            None
        };
        // (A save refused as the screen's file changed since it was proposed: said here, with Reload and Save Anyway)
        let note = if open.conflict { Some((crate::save_conflict::conflict_text("The file this was proposed from"), "warning")) } else { self.note.clone() };
        let actions = if open.conflict {
            vec![crate::widgets::Action::icon("Reload", "refresh", "secondary"), crate::widgets::Action::icon("Save Anyway", "save", "danger").enabled(changes && !self.saving)]
        } else {
            vec![crate::widgets::Action::icon(if self.saving { "Applying…" } else { "Apply" }, "check", "success").enabled(changes && !self.saving)]
        };
        let mut shown = true;
        let answer = DialogForm::new(open.guided.title, &actions).width(760.0).hint(hint).alert(note.as_ref().map(|(t, v)| (t.as_str(), *v))).show(ui, &mut shown, |ui| {
            ui.wrapped_label(open.guided.intro);
            if !offered.is_empty() {
                crate::layout::section(ui, "New and changed", None, |_| {});
            }
            for (n, i) in offered.iter().enumerate() {
                let item = &open.proposal.items[*i];
                if n > 0 {
                    ui.add_space(crate::layout::ROW_GAP);
                }
                ui.push_id(("proposed", *i), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut open.take[*i], &item.name);
                        let (said, variant) = if item.status == Status::New { ("New", "success") } else { ("Changed", "warning") };
                        crate::widgets::badge(ui, said, variant);
                    });
                    if !item.summary.is_empty() {
                        ui.small(&item.summary);
                    }
                    if !item.changes.is_empty() {
                        ui.small(&format!("Changes: {}.", item.changes.join(", ")));
                    }
                    if !item.reason.is_empty() {
                        ui.weak(&item.reason);
                    }
                });
            }
            let unchanged: Vec<&str> = open.proposal.items.iter().filter(|i| i.status == Status::Unchanged).map(|i| i.name.as_str()).collect();
            if !unchanged.is_empty() {
                crate::layout::section(ui, "Already listed", None, |ui| {
                    ui.weak(&unchanged.join(", "));
                });
            }
        });
        if answer.alert_closed {
            self.note = None;
        }
        // Reload, asked first: the proposal is dropped and the screen reads its file again
        if open.conflict && answer.pressed == Some(0) {
            open.asking_reload = true;
        }
        if open.asking_reload {
            let mut asked = true;
            // (Named, so what's read again and what's lost are seen: 2026-12-28)
            let what = open.guided.saved.trim_end_matches(" saved.").to_lowercase();
            let checked: Vec<&str> = open.proposal.items.iter().zip(&open.take).filter(|(_, take)| **take).map(|(i, _)| i.name.as_str()).collect();
            let lost = if checked.is_empty() { String::from("What's proposed here is lost.") } else { format!("What's checked here is lost: {}.", checked.join(", ")) };
            match ui.confirm_dialog(&mut asked, "Reload", &format!("Read the project's {what} again? {lost}"), "Discard My Change", "Cancel") {
                Some(true) => {
                    self.saving = false;
                    self.reload = true;
                    return;
                }
                Some(false) => open.asking_reload = false,
                None if !asked => open.asking_reload = false,
                None => {}
            }
        }
        let anyway = open.conflict && answer.pressed == Some(1);
        if (anyway || (!open.conflict && answer.pressed == Some(0))) && changes && !self.saving {
            open.conflict = false;
            self.save(&open, anyway);
        }
        if shown && answer.stays_open() {
            self.open = Some(open);
        } else {
            self.saving = false;
        }
    }
}

/// Where the panel is opened: the screen's route and title, its help files, and its guided actions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Here {
    pub route: String,
    pub title: String,
    pub help: Vec<&'static str>,
    pub actions: Vec<GuideAction>,
}

/// What the panel asks of the shell.
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    /// Run the screen's guided action by its id.
    Run(String),
    /// Follow a link of an answer's.
    Go(String),
    /// Open Settings' AI tab.
    Settings,
}

/// A turn of the conversation: the question and its answer (None while it's asked).
#[derive(Clone, Debug, PartialEq)]
struct Asking {
    question: String,
    answer: Option<Result<String, String>>,
}

enum Incoming {
    Answer(String, u64, Result<String, String>),
    Models(usize),
}

pub struct GuidePanel {
    app: AppCtx,
    wake: Wake,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    pub open: bool,
    focus_field: bool,
    pub question: String,
    /// The conversation by screen (its route), while the panel is open.
    talks: HashMap<String, Vec<Asking>>,
    /// The question asked now: its screen and number.
    asked: Option<(String, u64)>,
    serial: u64,
    /// How many models the providers list (None until read, each time it opens).
    models: Option<usize>,
    project: Option<String>,
}

impl GuidePanel {
    pub fn new(app: AppCtx, wake: Wake) -> GuidePanel {
        GuidePanel { app, wake, inbox: Arc::default(), open: false, focus_field: false, question: String::new(), talks: HashMap::new(), asked: None, serial: 0, models: None, project: None }
    }

    /// Opened (its Tools tab shown): the question field focused, the models read again.
    pub fn opened(&mut self) {
        self.open = true;
        self.focus_field = true;
        self.models = None;
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        crate::ui::spawn_command(app.turns(), false, async move {
            let view = match Args::new(json!({})) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "ai_settings", args).await.unwrap_or_default(),
                Err(_) => Value::Null,
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Models(crate::ai::models_of(&view).len()));
            }
            wake();
        });
    }

    /// Its tab no longer shown. (The conversations stay, until the project changes.)
    pub fn hidden(&mut self) {
        self.open = false;
    }

    /// What's missing for it to work, if anything: no models, or the AI Guide off.
    pub fn missing(&self) -> Option<&'static str> {
        match self.models {
            Some(0) => Some("AI isn't set up yet: add a provider and its models in Settings' AI tab, then turn on AI Guide in Use AI For."),
            _ if !crate::ai::is_on(&self.app, INTEGRATION) => Some("The AI Guide is off: turn on AI Guide in Settings' AI tab, under Use AI For."),
            _ => None,
        }
    }

    /// Sends the question, with where it's asked and the conversation so far here.
    pub fn ask(&mut self, here: &Here, keymap: &fabric_ui::Keymap) {
        let question = self.question.trim().to_string();
        if question.is_empty() || self.asked.is_some() {
            return;
        }
        let talk = self.talks.entry(here.route.clone()).or_default();
        let history: Vec<Turn> = talk.iter().filter_map(|t| match &t.answer {
            Some(Ok(answer)) => Some(Turn { question: t.question.clone(), answer: answer.clone() }),
            _ => None,
        }).collect();
        talk.push(Asking { question: question.clone(), answer: None });
        self.question.clear();
        self.serial += 1;
        let number = self.serial;
        self.asked = Some((here.route.clone(), number));
        let help: Vec<String> = here.help.iter().filter_map(|path| crate::assets::page(path).map(|b| crate::keys::fill_keys(&String::from_utf8_lossy(b), keymap))).collect();
        let ask = json!({ "question": question, "history": history, "route": here.route, "title": here.title, "help": help.join("\n\n") });
        let (app, inbox, wake, route) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), here.route.clone());
        crate::ui::spawn_command(app.turns(), false, async move {
            let result = match Args::new(json!({ "ask": ask })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "ai_guide_ask", args).await.map(|v| v.as_str().unwrap_or_default().to_string()),
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Answer(route, number, result));
            }
            wake();
        });
    }

    fn receive(&mut self) {
        for item in self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default() {
            match item {
                Incoming::Models(n) => self.models = Some(n),
                Incoming::Answer(route, number, result) => {
                    if self.asked.as_ref() != Some(&(route.clone(), number)) {
                        continue;
                    }
                    self.asked = None;
                    if let Some(turn) = self.talks.get_mut(&route).and_then(|t| t.last_mut()) {
                        turn.answer = Some(result);
                    }
                }
            }
        }
    }

    /// The AI Guide in its Tools tab, given where you are: what was asked of the shell.
    pub fn tool_ui(&mut self, ui: &mut Ui, here: &Here) -> Option<Asked> {
        if !self.open {
            self.opened();
        }
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project != self.project {
            self.project = project;
            self.talks.clear();
            self.asked = None;
        }
        self.receive();
        if self.project.is_none() {
            ui.wrapped_label("Open a project to ask the AI Guide about it.");
            return None;
        }
        let mut asked = None;
        ui.scroll_area("ai-guide-body", f32::INFINITY, |ui| {
            asked = self.body_ui(ui, here);
        });
        asked
    }

    /// What the panel holds: what's missing, the screen's guided actions, and the conversation.
    fn body_ui(&mut self, ui: &mut Ui, here: &Here) -> Option<Asked> {
        let mut asked = None;
        if let Some(missing) = self.missing() {
            crate::widgets::alert(ui, missing, "warning", false);
            let pressed = crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon("Open AI Settings", "gear", "primary")]).1;
            if pressed[0].clicked() {
                asked = Some(Asked::Settings);
            }
        }
        // On this page
        let title = if here.title.is_empty() { String::from("On this page") } else { format!("On this page: {}", here.title) };
        crate::layout::section(ui, &title, None, |ui| {
            if here.actions.is_empty() {
                ui.weak("Nothing here to set up with AI. Ask about it below.");
            }
            for (id, label, about) in &here.actions {
                ui.push_id(("guide-action", *id), |ui| {
                    let accent = crate::widgets::color(ui, "info");
                    crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, accent, |ui| {
                        ui.wrapped_label(about);
                        let pressed = crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon(label, "sparkles", "success")]).1;
                        if pressed[0].clicked() {
                            asked = Some(Asked::Run(id.to_string()));
                        }
                    });
                });
                ui.add_space(crate::layout::ROW_GAP);
            }
        });
        // Ask
        crate::layout::section(ui, "Ask", Some("About this screen, this project's setup in Task Proxy, or anything else in the app."), |ui| {
            let talk = self.talks.get(&here.route).cloned().unwrap_or_default();
            for (n, turn) in talk.iter().enumerate() {
                ui.push_id(("turn", n), |ui| {
                    ui.add_space(crate::layout::ROW_GAP);
                    crate::widgets::strong(ui, &turn.question);
                    match &turn.answer {
                        None => {
                            ui.weak("Thinking…");
                        }
                        Some(Ok(answer)) => {
                            // (Read as the app's own pages are, so a route such as /setup is a link to that screen)
                            let reading = crate::webui_md::Reading { base: Some(crate::webui_md::APP_BASE), ..crate::webui_md::Reading::WEB };
                            if let Some(link) = crate::webui_md::markdown_read_ui(ui, answer, reading) {
                                asked = Some(Asked::Go(match link.strip_prefix(crate::webui_md::APP_BASE) {
                                    Some(route) => format!("/{route}"),
                                    None => link,
                                }));
                            }
                        }
                        Some(Err(err)) => {
                            crate::widgets::alert(ui, &format!("It couldn't answer: {err}"), "danger", false);
                        }
                    }
                });
            }
            ui.add_space(crate::layout::ROW_GAP);
            // (More than one line, where Enter adds a line: only Ask asks)
            let field = crate::widgets::message_field(ui, &mut self.question, None, ASK_HINT, 3, "");
            ui.access(&field, Role::MultilineTextInput, ASK_HINT);
            if self.focus_field {
                ui.ctx().request_focus(field.id);
                self.focus_field = false;
            }
            let ready = !self.question.trim().is_empty() && self.asked.is_none();
            let mut actions = Vec::new();
            if !talk.is_empty() {
                actions.push(crate::widgets::Action::icon("Start Over", "eraser", "secondary").enabled(self.asked.is_none()));
            }
            actions.push(crate::widgets::Action::icon("Ask", "send", "success").enabled(ready));
            let pressed = crate::widgets::action_row(ui, |_| {}, &actions).1;
            if !talk.is_empty() && pressed[0].clicked() && self.asked.is_none() {
                self.talks.remove(&here.route);
            }
            if pressed.last().is_some_and(|p| p.clicked()) && ready {
                let keymap = ui.ctx().keymap.clone();
                self.ask(here, &keymap);
            }
        });
        asked
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fabric_ui::{Harness, vec2};
    use std::time::{Duration, Instant};

    /// An app with a project open at `root` (its folder made), trusted, the AI Guide on, and a played command provider
    /// answering `answer`, keeping what it was sent.
    pub(crate) async fn played(dir: &std::path::Path, root: &std::path::Path, answer: &'static str) -> (AppCtx, Arc<Mutex<String>>) {
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Shop", "path": path.clone() } })).unwrap()).await.unwrap();
        let on = json!({ "patch": { "set": { "app-trusted-projects": [path], "app-ai-integrations": { INTEGRATION: true } } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(on).unwrap()).await.unwrap();
        let providers = json!({ "settings": { "providers": [{ "name": "Played", "kind": "command", "command": "llm", "models": [{ "id": "opus", "name": "" }] }] } });
        taskproxy::commands::from_window(&app, "taskproxy", "ai_save_settings", Args::new(providers).unwrap()).await.unwrap();
        let asked = Arc::new(Mutex::new(String::new()));
        let seen = asked.clone();
        taskproxy::os::play(&app).pwsh(move |mut call| {
            *seen.lock().unwrap() = call.read_input();
            call.print(answer);
            0
        });
        (app, asked)
    }

    /// Steps `h` until `done`, at most 60 seconds (only to end a test that would hang).
    pub(crate) fn until(h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool) {
        let started = Instant::now();
        while !done(h) {
            assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        crate::ui::settle(h);
    }

    /// A guided action's flow on a screen drawn by `draw`: run, its proposal in the dialog with what's new checked,
    /// `uncheck` unchecked, Apply, and `file` (under `root`) read until `saved` says it's saved.
    pub(crate) fn review_flow(h: &mut Harness<'_>, guided: &Guided, uncheck: &str, file: &std::path::Path, saved: &dyn Fn(&Value) -> bool) -> Value {
        until(h, "the proposal", &|h| h.query(Role::Dialog, guided.title).is_some());
        h.pass_time(1.0).steps(2);
        assert_eq!(h.get(Role::CheckBox, uncheck).toggled, Some(true.into()), "new ones start checked");
        h.click(Role::CheckBox, uncheck).steps(2);
        h.click(Role::Button, "Apply").step();
        let started = Instant::now();
        loop {
            if let Some(read) = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())
                && saved(&read)
            {
                return read;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{}", h.tree().dump());
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The panel lists the screen's guided actions as cards whose button asks the shell to run it, and says when a
    /// screen has none.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_screens_guided_actions_show_and_run_and_a_plain_screen_has_none() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = played(dir.path(), &dir.path().join("repo"), "").await;
        let panel = std::rc::Rc::new(std::cell::RefCell::new(GuidePanel::new(app.clone(), Arc::new(|| {}))));
        let here = std::rc::Rc::new(std::cell::RefCell::new(Here { route: String::from("/services"), title: String::from("Services"), help: vec!["d/help/services.md"], actions: actions_of(&app, &[&SERVICES]) }));
        let asked: std::rc::Rc<std::cell::RefCell<Vec<Asked>>> = Default::default();
        let (drawn, at, kept) = (panel.clone(), here.clone(), asked.clone());
        let mut h = Harness::new(move |ui| {
            if let Some(a) = drawn.borrow_mut().tool_ui(ui, &at.borrow()) {
                kept.borrow_mut().push(a);
            }
        });
        h.set_size(vec2(1200.0, 900.0)).step();
        h.pass_time(1.0).steps(2);
        h.get_label("On this page: Services");
        h.get_label(SERVICES.about);
        h.click(Role::Button, SERVICES.label).step();
        assert_eq!(asked.borrow().clone(), vec![Asked::Run(String::from(SERVICES.id))]);
        *here.borrow_mut() = Here { route: String::from("/files"), title: String::from("Files"), help: vec!["d/help/files.md"], actions: Vec::new() };
        h.steps(2);
        assert!(h.query(Role::Button, SERVICES.label).is_none());
        h.get_label("Nothing here to set up with AI. Ask about it below.");
    }

    /// Ask sends the question with the screen's title, route and help to the played model, and shows its answer, whose
    /// link to another screen is followed; a follow-up sends the conversation so far.
    #[tokio::test(flavor = "multi_thread")]
    async fn ask_sends_where_it_is_asked_and_a_link_in_the_answer_goes_there() {
        let dir = tempfile::tempdir().unwrap();
        let (app, sent) = played(dir.path(), &dir.path().join("repo"), "Open [Setup](/setup) to check this computer.").await;
        let panel = std::rc::Rc::new(std::cell::RefCell::new(GuidePanel::new(app.clone(), Arc::new(|| {}))));
        let here = Here { route: String::from("/services"), title: String::from("Services"), help: vec!["d/help/services.md"], actions: Vec::new() };
        let asked: std::rc::Rc<std::cell::RefCell<Vec<Asked>>> = Default::default();
        let (drawn, kept) = (panel.clone(), asked.clone());
        let mut h = Harness::new(move |ui| {
            if let Some(a) = drawn.borrow_mut().tool_ui(ui, &here) {
                kept.borrow_mut().push(a);
            }
        });
        h.set_size(vec2(1200.0, 900.0)).step();
        h.pass_time(1.0).steps(2);
        crate::ui::settle(&mut h);
        h.focus(Role::MultilineTextInput, ASK_HINT);
        h.type_text("How do I start them all?");
        h.step();
        h.click(Role::Button, "Ask").step();
        until(&mut h, "the answer", &|h| h.query(Role::Link, "Setup").is_some());
        let prompt = sent.lock().unwrap().clone();
        let help = String::from_utf8_lossy(crate::assets::page("d/help/services.md").unwrap()).into_owned();
        let help_line = help.lines().find(|l| l.len() > 40 && !l.contains("{key:")).unwrap().trim().to_string();
        assert!(prompt.contains("How do I start them all?") && prompt.contains("Screen: Services (/services)") && prompt.contains("Project: repo") && prompt.contains(&help_line), "{prompt}");
        assert!(prompt.contains("Task Proxy's AI Guide"), "the built-in instructions: {prompt}");
        assert!(!prompt.contains("{key:"), "the help's keys as they're bound");
        h.click(Role::Link, "Setup").step();
        assert_eq!(asked.borrow().clone(), vec![Asked::Go(String::from("/setup"))]);
        // A follow-up carries the conversation
        h.focus(Role::MultilineTextInput, ASK_HINT);
        h.type_text("And then?");
        // (Enter only adds a line: Ask alone asks)
        h.press(fabric_ui::Key::Enter).step();
        h.type_text("After that?");
        h.step();
        assert_eq!(panel.borrow().question, "And then?\nAfter that?");
        h.click(Role::Button, "Ask").step();
        let started = Instant::now();
        while !sent.lock().unwrap().contains("And then?") {
            assert!(started.elapsed() < Duration::from_secs(60));
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        let prompt = sent.lock().unwrap().clone();
        assert!(prompt.contains("Developer: How do I start them all?") && prompt.contains("You: Open [Setup](/setup)"), "{prompt}");
    }

    /// A proposal applied after the screen's file changed on disk since it was proposed (a pull) is refused, its
    /// dialog showing the conflict and the file left as it is; Reload (asked first) drops it and has the screen read
    /// its file again, and Save Anyway writes what's chosen over the file.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_proposal_applied_over_a_file_changed_since_is_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let (app, _) = played(dir.path(), &root, "").await;
        let file = root.join(taskproxy::services::parts::PARTS_FILE);
        let proposed = |file: &std::path::Path| {
            let base = taskproxy::services::whole_files::hash_of(&std::fs::read(file).unwrap());
            let proposal = Proposal { whole: json!({ "parts": [] }), key: String::from("parts"), items: vec![taskproxy::services::ai_guide::Proposed { status: Status::New, item: json!({ "id": "web", "name": "Web" }), name: String::from("Web"), ..Default::default() }], base, ..Default::default() };
            let project = root.to_string_lossy().replace('\\', "/");
            Open { guided: &PARTS, project, proposal, take: vec![true], conflict: false, asking_reload: false }
        };
        std::fs::write(&file, r#"{ "parts": [] }"#).unwrap();
        let review = std::rc::Rc::new(std::cell::RefCell::new(Review::new(app.clone(), Arc::new(|| {}))));
        review.borrow_mut().open = Some(proposed(&file));
        let reloaded = std::rc::Rc::new(std::cell::Cell::new(false));
        let (drawn, told) = (review.clone(), reloaded.clone());
        let mut h = Harness::new(move |ui| {
            if drawn.borrow_mut().ui(ui) {
                told.set(true);
            }
        });
        h.set_size(vec2(900.0, 800.0)).step();
        // A pull adds a part meanwhile
        let theirs = r#"{ "parts": [{ "id": "api", "name": "API" }] }"#;
        std::fs::write(&file, theirs).unwrap();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Apply").step();
        until(&mut h, "the conflict", &|h| h.query(Role::Button, "Save Anyway").is_some());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs, "nothing written over it");
        h.click(Role::Button, "Reload").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Discard My Change").step();
        h.step();
        assert!(reloaded.get() && review.borrow().open.is_none(), "dropped, and the screen told to read its file again");
        // Proposed again, and changed again: Save Anyway writes what's chosen over it
        review.borrow_mut().open = Some(proposed(&file));
        std::fs::write(&file, r#"{ "parts": [] }"#).unwrap();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Apply").step();
        until(&mut h, "the conflict again", &|h| h.query(Role::Button, "Save Anyway").is_some());
        h.click(Role::Button, "Save Anyway").step();
        until(&mut h, "saved anyway", &|_| std::fs::read_to_string(&file).is_ok_and(|t| t.contains("Web")));
    }

    /// A proposal applied once another project is open saves nothing there, and says why (2026-12-10: it was saved
    /// into whichever project was open when Apply ran).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_proposal_applied_once_another_project_is_open_isnt_saved_there() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let (app, _) = played(dir.path(), &root, "").await;
        let mut review = Review::new(app.clone(), Arc::new(|| {}));
        let proposal = Proposal { whole: json!({ "services": [] }), key: String::from("services"), items: vec![taskproxy::services::ai_guide::Proposed { status: Status::New, item: json!({ "name": "web", "command": "npm start" }), name: String::from("web"), ..Default::default() }], ..Default::default() };
        let open = Open { guided: &SERVICES, project: String::from("/elsewhere/first"), proposal, take: vec![true], conflict: false, asking_reload: false };
        review.save(&open, false);
        let shown = std::rc::Rc::new(std::cell::RefCell::new(review));
        let drawn = shown.clone();
        let mut h = Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui);
        });
        h.set_size(vec2(900.0, 600.0)).step();
        crate::ui::settled(&mut h).await;
        let note = shown.borrow().note.clone().map(|(n, _)| n).unwrap_or_default();
        assert!(note.contains("another project was opened"), "{note}");
        assert!(!root.join(".taskproxy").read_dir().unwrap().any(|f| f.unwrap().file_name().to_string_lossy().contains("services")), "nothing written into the project open now");
    }

    /// With the AI Guide off, the panel says so and offers Settings' AI tab; a guided action asks nothing and says it.
    #[tokio::test(flavor = "multi_thread")]
    async fn without_the_ai_guide_on_it_says_where_to_turn_it_on() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = played(dir.path(), &dir.path().join("repo"), "").await;
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(json!({ "patch": { "set": { "app-ai-integrations": {} } }, "screen": "test" })).unwrap()).await.unwrap();
        let panel = std::rc::Rc::new(std::cell::RefCell::new(GuidePanel::new(app.clone(), Arc::new(|| {}))));
        let asked: std::rc::Rc<std::cell::RefCell<Vec<Asked>>> = Default::default();
        let (drawn, kept) = (panel.clone(), asked.clone());
        let mut h = Harness::new(move |ui| {
            if let Some(a) = drawn.borrow_mut().tool_ui(ui, &Here::default()) {
                kept.borrow_mut().push(a);
            }
        });
        h.set_size(vec2(1200.0, 900.0)).step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Open AI Settings").step();
        assert_eq!(asked.borrow().clone(), vec![Asked::Settings]);
        let mut review = Review::new(app, Arc::new(|| {}));
        review.start(&SERVICES);
        assert!(review.asking.is_none());
        assert_eq!(review.note, Some((String::from(GUIDE_OFF), "warning")));
    }
}
