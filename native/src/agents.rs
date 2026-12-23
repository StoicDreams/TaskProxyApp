//! A project's Agents page (`/agents`): the manager of its agents (`.taskproxy/agents/*.json`, run by the services'
//! `agents`). A card for each, with who does it, its tools, when it runs on its own, **On Here** (`_agentsOn`:
//! whether it runs on its own on this computer), Edit and Run; New Agent (the header's) and Edit open the dialog
//! (`agents_edit.rs`), where Delete is too. Below, every job (or one agent's), with what waits for your approval, its
//! steps as they happen, its tokens, Stop, and its result. Read again whenever a job moves (`agent-jobs-changed`).
//! Waiting jobs count on the Tools button.

#[path = "agents_edit.rs"]
mod edit;

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

enum Incoming {
    /// A listing of a project's agents, and which read it was (`AgentsPage::reads`).
    Listed(String, u64, Result<Value, String>),
    /// A change to On Here saved (which one, `AgentsPage::on_asked`), or why not.
    OnSaved(u64, Result<(), String>),
    /// The day's limit saved (which change, `AgentsPage::limit_set`), or why not.
    LimitSaved(u64, Result<(), String>),
    Changed,
    /// An action refused as the project isn't trusted: the command and its arguments, to send again once it is, and
    /// why.
    Refused((String, Value), String),
    /// The models in Settings' AI, for the form.
    Models(Vec<crate::ai::AiModel>),
    /// The form's agent saved (its id), or why not.
    Saved(String),
    SaveFailed(String),
    /// The searches offered for log entries: the project's saved reports'.
    LogSearches(Vec<String>),
}

/// Where a project keeps, on this computer, the agents that run on their own here (the services' `agents::ON_KEY`).
const ON_KEY: &str = "_agentsOn";

/// Where the app keeps every agent's day's token limit (the services' `agents::DAY_LIMIT_KEY`).
const DAY_LIMIT_KEY: &str = "app-agent-day-tokens";

/// What a job's state says, and its colour.
pub fn state_text(state: &str) -> (&'static str, &'static str) {
    match state {
        "running" => ("Running", "info"),
        "waiting" => ("Waiting for you", "warning"),
        "done" => ("Done", "success"),
        "stopped" => ("Stopped", "secondary"),
        _ => ("Failed", "danger"),
    }
}

/// The day's token limits offered (0: none).
const DAY_LIMITS: [u64; 8] = [0, 10_000, 25_000, 50_000, 100_000, 250_000, 500_000, 1_000_000];

// A number with its thousands apart: 25,000, as Settings' AI tab writes them
use crate::ai_presets::grouped as thousands;

pub struct AgentsPage {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    /// The AI Guide's proposal, reviewed before it's saved.
    pub guide: crate::ai_guide::Review,
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    project: Option<String>,
    pub listed: Option<Result<Value, String>>,
    pub note: Option<(String, &'static str)>,
    /// The question asked to trust the project: from an agent's action (to send again once trusted), or the page's
    /// Trust Project (nothing more).
    trust: crate::trust::TrustAsk<Option<(String, Value)>>,
    pub open_file: Option<String>,
    /// The agent being made or changed, its models once read, and whether it's being saved.
    pub editing: Option<edit::Editing>,
    models: Option<Vec<crate::ai::AiModel>>,
    saving: bool,
    /// The agent being asked about before it's moved to the trash: its id and name.
    pub deleting: Option<(String, String)>,
    /// The jobs shown: every agent's (""), or one's by its id.
    pub jobs_of: String,
    log_searches: Option<Vec<String>>,
    /// The form's pickers of files for "after a git event changing" and "when files change".
    paths: Option<[crate::pickers::PathPicker; 2]>,
    /// The agents On Here as this screen set them, and which change it was (`on_asked`): shown and built on until a
    /// listing read after that change's save arrives (2026-12-09: each change was built from the last listing, so
    /// turning A on, then B before A's save was listed, saved only B and turned A off again).
    on_set: Option<(u64, Vec<String>)>,
    /// How many changes to On Here (and to the day's limit) were made here, numbering each.
    on_asked: u64,
    /// How many listings were asked for, numbering each, and the first read that comes after the latest change to
    /// On Here was saved (which lets `on_set` go).
    reads: u64,
    on_read_after: Option<u64>,
    /// The day's limit as chosen here, and which change it was (numbered with On Here's): shown until a listing read
    /// after its save arrives (it flicked back to the limit before until then), and the first such read.
    limit_set: Option<(u64, u64)>,
    limit_read_after: Option<u64>,
}

impl Drop for AgentsPage {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl AgentsPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> AgentsPage {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, _| {
                if event == "agent-jobs-changed"
                    && let Ok(mut inbox) = inbox.lock()
                {
                    inbox.push(Incoming::Changed);
                    wake();
                }
            })
        };
        let guide = crate::ai_guide::Review::new(app.clone(), wake.clone());
        AgentsPage { listener, guide, app, wake, inbox, project: None, listed: None, note: None, trust: crate::trust::TrustAsk::default(), open_file: None, editing: None, models: None, saving: false, deleting: None, jobs_of: String::new(), log_searches: None, paths: None, on_set: None, on_asked: 0, reads: 0, on_read_after: None, limit_set: None, limit_read_after: None }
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
        self.reads += 1;
        let read = self.reads;
        self.call("agents_list", json!({}), move |r| Incoming::Listed(project, read, r));
    }

    /// Every frame, wherever the window is: jobs kept current, for the count on Tools.
    pub fn watch(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project != self.project {
            self.project = project;
            self.listed = None;
            // (An agent being changed or asked to be deleted was the other project's, as were its log searches and
            // what On Here was set to)
            (self.editing, self.deleting, self.log_searches, self.paths) = (None, None, None, None);
            (self.on_set, self.on_read_after) = (None, None);
            // (Its alert was the project before's: alerts stay with the project they're for)
            self.note = None;
            self.guide.reset();
            self.read();
        }
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        let mut again = false;
        for item in items {
            match item {
                Incoming::Listed(project, read, result) => {
                    if self.project.as_deref() == Some(project.as_str()) {
                        self.listed = Some(result);
                        if self.on_read_after.is_some_and(|after| read >= after) {
                            (self.on_set, self.on_read_after) = (None, None);
                        }
                        if self.limit_read_after.is_some_and(|after| read >= after) {
                            (self.limit_set, self.limit_read_after) = (None, None);
                        }
                    }
                }
                // Only the latest change's save lets what's listed show again, once listed after it. One that failed
                // says so; the latest failing shows what's kept.
                Incoming::OnSaved(asked, result) => match result {
                    Ok(()) if self.on_set.as_ref().is_some_and(|(latest, _)| *latest == asked) => {
                        self.on_read_after = Some(self.reads + 1);
                        again = true;
                    }
                    Ok(()) => {}
                    Err(err) => {
                        if self.on_set.as_ref().is_some_and(|(latest, _)| *latest == asked) {
                            self.on_set = None;
                        }
                        self.note = Some((format!("On Here couldn't be kept: {err}"), "danger"));
                        again = true;
                    }
                },
                // (A limit not kept shows the one that is, saying why)
                Incoming::LimitSaved(asked, result) => {
                    let latest = self.limit_set.is_some_and(|(at, _)| at == asked);
                    match result {
                        Ok(()) if latest => {
                            self.limit_read_after = Some(self.reads + 1);
                            again = true;
                        }
                        Ok(()) => {}
                        Err(err) => {
                            if latest {
                                self.limit_set = None;
                            }
                            self.note = Some((format!("The day's limit couldn't be kept: {err}"), "danger"));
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
                Incoming::Models(models) => self.models = Some(models),
                Incoming::LogSearches(searches) => self.log_searches = Some(searches),
                Incoming::Saved(id) => {
                    self.saving = false;
                    self.editing = None;
                    self.note = Some((format!("Saved {id}."), "success"));
                    again = true;
                }
                Incoming::SaveFailed(err) => {
                    self.saving = false;
                    // (Said in the dialog, by Save Agent, while it's open: a refusal as its file changed since, with
                    // Reload and Save Anyway)
                    match self.editing.as_mut() {
                        Some(e) if crate::save_conflict::is_conflict(&err) => e.conflict = true,
                        Some(e) => e.error = Some(format!("The agent couldn't be saved: {err}")),
                        None => self.note = Some((err, "danger")),
                    }
                }
            }
        }
        if again {
            self.read();
        }
    }

    /// How many jobs wait for an answer.
    pub fn waiting(&self) -> usize {
        self.listed.as_ref().and_then(|l| l.as_ref().ok()).and_then(|l| l["jobs"].as_array()).map(|jobs| jobs.iter().filter(|j| j["state"] == "waiting").count()).unwrap_or(0)
    }

    fn act(&mut self, name: &str, args: Value) {
        let again = (name.to_string(), args.clone());
        self.call(name, args, |r| match r {
            Ok(_) => Incoming::Changed,
            Err(err) => Incoming::Refused(again, err),
        });
    }

    /// The agents On Here: as set here while that's being saved, else as listed.
    fn on_list(&self, listed: &Value) -> Vec<String> {
        match &self.on_set {
            Some((_, list)) => list.clone(),
            None => listed["on"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect(),
        }
    }

    /// Turns agent `id` on or off on this computer (`_agentsOn`), for running on its own, from `now` (`on_list`).
    fn set_on(&mut self, id: &str, on: bool, now: &[String]) {
        let Some((project, _)) = taskproxy::shell_view::project_value(&self.app, ON_KEY) else { return };
        let mut list: Vec<String> = now.iter().filter(|a| *a != id).cloned().collect();
        if on {
            list.push(id.to_string());
        }
        self.on_asked += 1;
        let asked = self.on_asked;
        (self.on_set, self.on_read_after) = (Some((asked, list.clone())), None);
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let result = match Args::new(json!({ "id": project, "patch": { "set": { ON_KEY: list } }, "screen": "native-agents" })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::OnSaved(asked, result));
            }
            wake();
        });
    }

    /// The AI Guide's guided actions here, while a project is open.
    pub fn guide_actions(&self) -> Vec<crate::ai_guide::GuideAction> {
        crate::ai_guide::actions_of(&self.app, &[&crate::ai_guide::AGENTS])
    }

    /// Runs one of `guide_actions` by its id.
    pub fn guide_run(&mut self, id: &str) {
        if id == crate::ai_guide::AGENTS.id {
            self.guide.start(&crate::ai_guide::AGENTS);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.watch();
        let wake = self.wake.clone();
        match self.trust.ui(ui, &self.app, &wake) {
            Some(Some((name, args))) => self.act(&name, args),
            // (Trusted from the page's own button: its agents run here from now on)
            Some(None) => self.read(),
            None => {}
        }
        let listed = match &self.listed {
            Some(Ok(listed)) if self.project.is_some() => Some(listed.clone()),
            _ => None,
        };
        let actions = if listed.is_some() { vec![crate::widgets::Action::icon("New Agent", "plus", "success")] } else { Vec::new() };
        let pressed = crate::layout::screen_header(ui, "Agents", Some("The project's recurring tasks, done with an AI model and the tools you allow, by hand or on their own."), &actions);
        if pressed.first().is_some_and(|p| p.clicked()) {
            self.editing = Some(edit::Editing::default());
        }
        if self.project.is_none() {
            ui.wrapped_label("Open a project to see its agents.");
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
        let listed = match (&self.listed, listed) {
            (_, Some(listed)) => listed,
            (Some(Err(err)), _) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            _ => {
                ui.weak("Reading the project's agents…");
                return;
            }
        };
        self.editor_ui(ui, &listed);
        self.delete_ui(ui);
        if !taskproxy::shell_view::open_project_trusted(&self.app)
            && crate::widgets::alert_with(ui, "Agents run only in a trusted project.", "warning", &crate::widgets::Action::new("Trust Project…", "warning")).clicked()
        {
            self.trust.ask(None);
        }
        self.limit_ui(ui, &listed);
        crate::layout::page_scroll_area(ui, "agents-page", |ui| {
            self.agents_ui(ui, &listed);
            self.jobs_ui(ui, &listed);
        });
    }

    /// Every agent's tokens today, and the day's limit, chosen from limits as people think of them (about four
    /// characters a token) and kept at once.
    fn limit_ui(&mut self, ui: &mut Ui, listed: &Value) {
        // (As chosen here while that's being saved)
        let kept = self.limit_set.map_or_else(|| listed["dayLimit"].as_u64().unwrap_or(0), |(_, limit)| limit);
        // (One set elsewhere stays offered)
        let mut offered: Vec<u64> = DAY_LIMITS.to_vec();
        if kept != 0 && !offered.contains(&kept) {
            offered.push(kept);
            offered.sort_unstable();
        }
        let labels: Vec<String> = offered.iter().map(|n| if *n == 0 { String::from("No limit") } else { format!("{} tokens", thousands(*n)) }).collect();
        let shown: Vec<&str> = labels.iter().map(String::as_str).collect();
        let mut at = offered.iter().position(|n| *n == kept).unwrap_or(0);
        let (changed, _) = crate::layout::toolbar(
            ui,
            |ui| {
                crate::widgets::row_label(ui, &format!("About {} tokens today", thousands(listed["today"].as_u64().unwrap_or(0))));
                ui.combo("Day's limit", &mut at, &shown).changed()
            },
            &[],
        );
        if changed {
            let wanted = offered[at];
            let set = if wanted == 0 { json!({ "remove": [DAY_LIMIT_KEY] }) } else { json!({ "set": { DAY_LIMIT_KEY: wanted } }) };
            self.on_asked += 1;
            let asked = self.on_asked;
            (self.limit_set, self.limit_read_after) = (Some((asked, wanted)), None);
            let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
            taskproxy::app::spawn_ordered(app.turns(), async move {
                let result = match Args::new(json!({ "patch": set, "screen": "native-agents" })) {
                    Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await.map(|_| ()),
                    Err(err) => Err(err),
                };
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Incoming::LimitSaved(asked, result));
                }
                wake();
            });
        }
    }

    /// The agents as cards: its name, who does it with what, when it runs on its own, then On Here at the left of its
    /// last row and Edit (where Delete is) and Run at the right; or, with none, what agents are.
    fn agents_ui(&mut self, ui: &mut Ui, listed: &Value) {
        let agents = listed["agents"].as_array().cloned().unwrap_or_default();
        let coders = listed["coders"].as_array().cloned().unwrap_or_default();
        if agents.is_empty() {
            if crate::layout::empty_state(ui, "No agents yet", "An agent does a recurring task of the project with an AI model: its instructions, the model (else the first in Settings, AI), and the tools it may use, from reading files, the logs and git history to writing files and running the project's scripts, which wait for your approval unless it's allowed them alone. Agents are files in .taskproxy/agents/, so the team shares them.", Some(crate::widgets::Action::icon("New Agent", "plus", "success"))) {
                self.editing = Some(edit::Editing::default());
            }
            return;
        }
        let on = self.on_list(listed);
        let mut act: Option<(&'static str, String)> = None;
        for a in &agents {
            let (id, name) = (a["id"].as_str().unwrap_or_default().to_string(), a["name"].as_str().unwrap_or_default().to_string());
            ui.add_space(crate::layout::ROW_GAP);
            ui.push_id(("agent", id.as_str()), |ui| {
                crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, None, |ui| {
                    crate::widgets::strong(ui, &name);
                    let tools: Vec<&str> = a["tools"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    // (A coding agent of the user's own does a coding agent's job, on a branch of its own)
                    let coder = coders.iter().find(|c| c["id"] == a["coder"]).and_then(|c| c["name"].as_str());
                    let model = a["model"]["model"].as_str();
                    ui.weak(&match (coder, model) {
                        (Some(coder), _) => format!("{coder}, on a branch of its own"),
                        (None, _) if tools.is_empty() => format!("{}; no tools", model.unwrap_or("The first model")),
                        (None, Some(model)) => format!("{model}; {}", tools.join(", ")),
                        (None, None) => tools.join(", "),
                    });
                    let when = crate::triggers::when_text(&a["when"]);
                    let mut chars = when.chars();
                    let when = chars.next().map(|c| c.to_uppercase().chain(chars).collect::<String>()).unwrap_or_else(|| String::from("By hand only"));
                    ui.weak(&when);
                    let run = format!("Run {name}");
                    let (here, pressed) = crate::widgets::action_row(
                        ui,
                        |ui| {
                            // On Here: only for an agent with a time or event to run at
                            let mut here = on.contains(&id);
                            let can = a["when"].as_object().is_some_and(|w| !w.is_empty());
                            let r = ui.add_enabled(can, |ui| ui.toggle(&mut here, "On here"));
                            ui.access(&r, fabric_ui::Role::Switch, &format!("{name} on here"));
                            ui.tooltip(&r, "Whether it runs on its own on this computer.");
                            r.changed().then_some(here)
                        },
                        &[crate::widgets::Action::icon("Edit", "pencil", "secondary"), crate::widgets::Action::icon(&run, "play", "primary")],
                    );
                    ui.access(&pressed[0], fabric_ui::Role::Button, &format!("Edit {name}"));
                    if let Some(here) = here {
                        act = Some((if here { "on" } else { "off" }, id.clone()));
                    }
                    if pressed[0].clicked() {
                        act = Some(("edit", id.clone()));
                    }
                    if pressed[1].clicked() {
                        act = Some(("run", id.clone()));
                    }
                });
            });
        }
        match act {
            Some(("run", id)) => self.act("agent_run", json!({ "id": id })),
            Some(("edit", id)) => {
                // (With its file's hash as listed, which its save is sent with)
                let base = listed["hashes"][id.as_str()].as_str().unwrap_or(crate::save_conflict::NO_FILE).to_string();
                self.editing = agents.iter().find(|a| a["id"] == id.as_str()).map(|a| edit::Editing { base, ..edit::Editing::of(a) });
            }
            Some((on_off, id)) => self.set_on(&id, on_off == "on", &on),
            None => {}
        }
    }

    /// Asks before moving the agent asked to be deleted (from its Edit dialog) to the trash.
    fn delete_ui(&mut self, ui: &mut Ui) {
        let Some((id, name)) = self.deleting.clone() else { return };
        let mut open = true;
        if let Some(yes) = ui.confirm_dialog(&mut open, "Delete Agent", &format!("Move {name} to the trash? Its jobs so far stay in the list."), "Delete", "Cancel") {
            if yes {
                self.act("agents_delete", json!({ "id": id }));
            }
            self.deleting = None;
        } else if !open {
            self.deleting = None;
        }
    }

    /// Every job (or one agent's), newest first: what waits for an answer with Refuse and Approve, its steps, tokens,
    /// Stop while it runs, and its result.
    fn jobs_ui(&mut self, ui: &mut Ui, listed: &Value) {
        let jobs = listed["jobs"].as_array().cloned().unwrap_or_default();
        if jobs.is_empty() {
            return;
        }
        let agents = listed["agents"].as_array().cloned().unwrap_or_default();
        crate::layout::section_header(ui, "Jobs", &[]);
        // (Every agent's, or one's)
        let mut names: Vec<(String, String)> = vec![(String::new(), String::from("Every agent"))];
        for a in &agents {
            names.push((a["id"].as_str().unwrap_or_default().to_string(), a["name"].as_str().unwrap_or_default().to_string()));
        }
        let mut chosen = names.iter().position(|(id, _)| *id == self.jobs_of).unwrap_or(0);
        let shown: Vec<&str> = names.iter().map(|(_, n)| n.as_str()).collect();
        if ui.combo("Jobs of", &mut chosen, &shown).changed() {
            self.jobs_of = names[chosen].0.clone();
        }
        let jobs: Vec<Value> = jobs.into_iter().filter(|j| self.jobs_of.is_empty() || j["agent"] == self.jobs_of.as_str()).collect();
        if jobs.is_empty() {
            ui.weak("No jobs of this agent's yet.");
        }
        for job in &jobs {
            let id = job["id"].as_str().unwrap_or_default().to_string();
            let (said, variant) = state_text(job["state"].as_str().unwrap_or_default());
            ui.add_space(crate::layout::ROW_GAP);
            ui.push_id(("job", &id), |ui| {
                crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, None, |ui| {
                    let running = job["state"] == "running" || job["state"] == "waiting";
                    let actions = if running { vec![crate::widgets::Action::icon("Stop", "stop", "secondary")] } else { Vec::new() };
                    let (_, pressed) = crate::widgets::action_row(
                        ui,
                        |ui| {
                            crate::widgets::row_strong(ui, job["name"].as_str().unwrap_or_default());
                            crate::widgets::badge(ui, said, variant);
                            crate::widgets::row_label(ui, &format!("about {} tokens", thousands(job["tokens"].as_u64().unwrap_or(0))));
                        },
                        &actions,
                    );
                    if pressed.first().is_some_and(|p| p.clicked()) {
                        self.act("agent_stop", json!({ "job": id }));
                    }
                    if let Some(waiting) = job["waiting"].as_object() {
                        let tool = waiting.get("tool").and_then(Value::as_str).unwrap_or_default();
                        let args = waiting.get("args").map(|a| serde_json::to_string_pretty(a).unwrap_or_default()).unwrap_or_default();
                        let place = waiting.get("environment").and_then(Value::as_str).map(|env| format!(" in {env}, a protected environment")).unwrap_or_default();
                        crate::widgets::alert(ui, &taskproxy::common::plainly(&format!("It wants to use {tool}{place}:\n{args}")), "warning", false);
                        let approve = crate::widgets::Action::icon("Approve", "check", "primary");
                        let (refuse, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::button(ui, "Refuse", "secondary").clicked(), &[approve]);
                        // (With the question shown, so an answer is only ever to the question it was given for, never
                        // to one the job asked since)
                        let shown = Value::Object(waiting.clone());
                        if refuse {
                            self.act("agent_approve", json!({ "job": id, "approved": false, "waiting": shown }));
                        }
                        if pressed[0].clicked() {
                            self.act("agent_approve", json!({ "job": id, "approved": true, "waiting": shown }));
                        }
                    }
                    ui.collapsing(&format!("Steps ({})", job["steps"].as_array().map_or(0, Vec::len)), false, |ui| {
                        for step in job["steps"].as_array().into_iter().flatten() {
                            ui.wrapped_label(&format!("{}: {}", step["kind"].as_str().unwrap_or_default(), step["text"].as_str().unwrap_or_default()));
                        }
                    });
                    if let Some(result) = job["result"].as_str().filter(|r| !r.is_empty()) {
                        ui.wrapped_label(result);
                    }
                });
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use std::time::{Duration, Instant};

    #[test]
    fn states_read_as_people_say_them() {
        assert_eq!(state_text("waiting"), ("Waiting for you", "warning"));
        assert_eq!(state_text("done"), ("Done", "success"));
        assert_eq!(state_text("failed"), ("Failed", "danger"));
    }

    /// An agent being changed or asked to be deleted in one project is let go when another opens, so neither is
    /// saved or deleted there.
    #[test]
    fn an_agent_edited_or_asked_to_be_deleted_is_let_go_when_another_project_opens() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = AgentsPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/elsewhere/first"));
        page.editing = Some(edit::Editing { id: Some(String::from("summary")), ..edit::Editing::default() });
        page.deleting = Some((String::from("summary"), String::from("Summary")));
        page.watch();
        assert_eq!(page.project, None);
        assert!(page.editing.is_none() && page.deleting.is_none());
    }

    /// The project's agents are listed with Run; running one in an untrusted project asks to trust it, with Cancel
    /// leaving it untrusted, and the page's Trust Project trusts it (2026-12-12: it only said to run one of its
    /// scripts to trust it).
    #[tokio::test(flavor = "multi_thread")]
    async fn agents_are_listed_and_an_untrusted_project_asks_to_be_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/agents")).unwrap();
        std::fs::write(root.join(".taskproxy/agents/summary.json"), r#"{ "name": "Summary", "instructions": "Sum up.", "tools": ["git_log"] }"#).unwrap();
        std::fs::write(root.join(".taskproxy/agents/fixer.json"), r#"{ "name": "Fixer", "instructions": "Fix it.", "coder": "codex" }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(AgentsPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 800.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>, &AgentsPage) -> bool| {
            let started = Instant::now();
            while !done(h, &page.borrow()) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            // (What's asked for since has landed too, so nothing moves between a widget found and its click)
            crate::ui::settle(h);
        };
        until(&mut h, "listed", &|h, _| h.query(Role::Button, "Run Summary").is_some());
        h.get_label("git_log");
        h.get_label("Codex, on a branch of its own");
        h.get_label("Agents run only in a trusted project.");
        h.click(Role::Button, "Run Summary").step();
        until(&mut h, "asked", &|h, _| h.query(Role::Button, "Trust Project").is_some());
        assert_eq!(page.borrow().waiting(), 0);
        h.click(Role::Button, "Cancel").step();
        until(&mut h, "cancelled", &|h, _| h.query(Role::Button, "Trust Project").is_none());
        assert!(!taskproxy::shell_view::open_project_trusted(&app));
        h.click(Role::Button, "Trust Project…").step();
        until(&mut h, "asked from the page", &|h, _| h.query(Role::Button, "Trust Project").is_some());
        h.click(Role::Button, "Trust Project").step();
        until(&mut h, "trusted", &|h, _| h.query(Role::Label, "Agents run only in a trusted project.").is_none());
        assert!(taskproxy::shell_view::open_project_trusted(&app));
        // The day's limit for every agent, kept where the services read it
        h.click(Role::ComboBox, "Day's limit").steps(2);
        h.click(Role::ListBoxOption, "50,000 tokens").step();
        until(&mut h, "kept", &|_, p| p.listed.as_ref().and_then(|l| l.as_ref().ok()).is_some_and(|l| l["dayLimit"] == 50_000));
        assert_eq!(thousands(1_000_000), "1,000,000");
    }

    /// New Agent makes one in the project's folder; it's listed with when it runs, turned On Here for this computer
    /// (`_agentsOn`), changed with Edit, and moved to the trash with its Edit dialog's Delete after asking.
    #[tokio::test(flavor = "multi_thread")]
    async fn agents_are_made_turned_on_here_changed_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/agents")).unwrap();
        std::fs::create_dir_all(root.join("src/styles")).unwrap();
        std::fs::write(root.join("src/styles/site.scss"), "a {}").unwrap();
        std::fs::write(root.join(".taskproxy/agents/morning.json"), r#"{ "name": "Morning", "instructions": "Sum up.", "tools": [], "when": { "open": true } }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let os = taskproxy::os::play(&app);
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(AgentsPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 1800.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>, &AgentsPage) -> bool| {
            let started = Instant::now();
            while !done(h, &page.borrow()) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            // (What's asked for since has landed too, so nothing moves between a widget found and its click)
            crate::ui::settle(h);
        };
        until(&mut h, "listed", &|h, _| h.query(Role::Button, "Run Morning").is_some());
        h.get_label("When the project opens");
        // New Agent
        h.click(Role::Button, "New Agent").step();
        h.pass_time(1.0).steps(2);
        h.focus(Role::TextInput, "Name");
        h.type_text("Nightly Check");
        h.focus(Role::MultilineTextInput, "Instructions");
        h.type_text("Check the build.");
        h.step();
        // When it runs: a time chosen, and a folder of the project's whose files changing run it
        h.click(Role::ComboBox, "Each day at").steps(2);
        h.click(Role::ListBoxOption, "07:30").steps(2);
        crate::path_picker::tests::choose(&mut h, "Choose a File or Folder: When files change", &["src"]);
        h.click(Role::Button, "Save Agent").step();
        until(&mut h, "made", &|h, _| h.query(Role::Button, "Run Nightly Check").is_some());
        let made: Value = serde_json::from_str(&std::fs::read_to_string(root.join(".taskproxy/agents/nightly-check.json")).unwrap()).unwrap();
        assert_eq!(made["instructions"], "Check the build.");
        assert_eq!((made["when"]["schedule"]["at"].as_str(), made["when"]["files"].as_str()), (Some("07:30"), Some("src/**")));
        // On Here, kept for this computer
        h.click(Role::Switch, "Morning on here").step();
        until(&mut h, "on here", &|_, _| taskproxy::shell_view::project_value(&app, ON_KEY).is_some_and(|(_, v)| v == json!(["morning"])));
        until(&mut h, "listed on", &|_, p| p.listed.as_ref().and_then(|l| l.as_ref().ok()).is_some_and(|l| l["on"] == json!(["morning"])));
        // Edit
        h.click(Role::Button, "Edit Morning").step();
        h.pass_time(1.0).steps(2);
        assert_eq!(page.borrow().editing.as_ref().map(|e| e.name.clone()), Some(String::from("Morning")));
        h.click(Role::Button, "Cancel").step();
        h.pass_time(1.0).steps(2);
        assert!(page.borrow().editing.is_none());
        // Delete, from its Edit dialog, asked first
        h.click(Role::Button, "Edit Nightly Check").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Delete Agent").step();
        h.pass_time(1.0).steps(2);
        assert!(page.borrow().editing.is_none(), "the Edit dialog closed for the question");
        h.get(Role::AlertDialog, "Delete Agent");
        h.click(Role::Button, "Delete").step();
        until(&mut h, "deleted", &|h, _| h.query(Role::Button, "Run Nightly Check").is_none());
        assert!(os.trashed().iter().any(|p| p.ends_with("nightly-check.json")));
    }

    /// An agent saved after its file changed on disk (a pull) is refused, its dialog staying open with the conflict
    /// and the file left as it is; Reload (asked first) closes it and lists the agents again, and Save Anyway writes
    /// the dialog's agent over the file.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_agent_saved_over_its_file_changed_since_is_a_conflict_in_its_dialog() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let file = root.join(".taskproxy/agents/morning.json");
        std::fs::create_dir_all(root.join(".taskproxy/agents")).unwrap();
        std::fs::write(&file, r#"{ "name": "Morning", "instructions": "Sum up.", "tools": [] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(AgentsPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 1800.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>, &AgentsPage) -> bool| {
            let started = Instant::now();
            while !done(h, &page.borrow()) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            // (What's asked for since has landed too, so nothing moves between a widget found and its click)
            crate::ui::settle(h);
        };
        let edit = |h: &mut Harness<'_>| {
            h.click(Role::Button, "Edit Morning").step();
            h.pass_time(1.0).steps(2);
            h.focus(Role::MultilineTextInput, "Instructions");
            h.type_text("Mine.");
            h.step();
            h.click(Role::Button, "Save Agent").step();
        };
        until(&mut h, "listed", &|h, _| h.query(Role::Button, "Edit Morning").is_some());
        let theirs = r#"{ "name": "Morning", "instructions": "Theirs.", "tools": [] }"#;
        std::fs::write(&file, theirs).unwrap();
        edit(&mut h);
        until(&mut h, "the conflict", &|h, _| h.query(Role::Button, "Save Anyway").is_some());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs, "nothing written over it");
        h.click(Role::Button, "Reload").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Discard My Change").step();
        until(&mut h, "listed again", &|_, p| p.editing.is_none() && p.listed.as_ref().and_then(|l| l.as_ref().ok()).is_some_and(|l| l["agents"][0]["instructions"] == "Theirs."));
        std::fs::write(&file, r#"{ "name": "Morning", "instructions": "Again.", "tools": [] }"#).unwrap();
        edit(&mut h);
        until(&mut h, "the conflict again", &|h, _| h.query(Role::Button, "Save Anyway").is_some());
        h.click(Role::Button, "Save Anyway").step();
        until(&mut h, "saved anyway", &|_, p| p.editing.is_none());
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(saved["instructions"], "Mine.", "the dialog's agent written over theirs");
    }

    /// Turning two agents On Here, the second before the first's save has been listed, keeps both on, and the first's
    /// switch doesn't flick back meanwhile (2026-12-09: the second change was built from the listing read before the
    /// first, so it saved only the second and turned the first off). On one thread, so no save lands until the test
    /// waits.
    #[tokio::test]
    async fn two_agents_turned_on_here_one_after_the_other_are_both_kept() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/agents")).unwrap();
        for name in ["Morning", "Evening"] {
            std::fs::write(root.join(format!(".taskproxy/agents/{}.json", name.to_lowercase())), format!(r#"{{ "name": "{name}", "instructions": "Sum up.", "tools": [], "when": {{ "open": true }} }}"#)).unwrap();
        }
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(AgentsPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1200.0)).step();
        crate::ui::settled(&mut h).await;
        h.click(Role::Switch, "Morning on here").step();
        h.click(Role::Switch, "Evening on here").step();
        assert_eq!(h.get(Role::Switch, "Morning on here").toggled, Some(fabric_ui::Toggled::True), "still on while its save is on its way");
        crate::ui::settled(&mut h).await;
        let kept = taskproxy::shell_view::project_value(&app, ON_KEY).map(|(_, v)| v);
        assert_eq!(kept, Some(json!(["morning", "evening"])));
        assert_eq!(page.borrow().listed.as_ref().and_then(|l| l.as_ref().ok()).map(|l| l["on"].clone()), kept, "listed after the saves");
        assert!(page.borrow().on_set.is_none(), "what's listed shows again");
        for name in ["Morning", "Evening"] {
            assert_eq!(h.get(Role::Switch, &format!("{name} on here")).toggled, Some(fabric_ui::Toggled::True));
        }
    }

    /// The day's limit chosen flicked back to the limit before until the list was read again after its save. On one
    /// thread, so no save lands until the test waits.
    #[tokio::test]
    async fn the_days_limit_chosen_shows_until_its_save_lands() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/agents")).unwrap();
        std::fs::write(root.join(".taskproxy/agents/morning.json"), r#"{ "name": "Morning", "instructions": "Sum up.", "tools": [] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(AgentsPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1200.0)).step();
        crate::ui::settled(&mut h).await;
        h.click(Role::ComboBox, "Day's limit").steps(2);
        h.click(Role::ListBoxOption, "50,000 tokens").step();
        h.step();
        assert_eq!(h.get(Role::ComboBox, "Day's limit").value.as_deref(), Some("50,000 tokens"), "shown while its save is on its way");
        crate::ui::settled(&mut h).await;
        assert_eq!(page.borrow().listed.as_ref().and_then(|l| l.as_ref().ok()).map(|l| l["dayLimit"].clone()), Some(json!(50_000)));
        assert!(page.borrow().limit_set.is_none(), "what's listed shows again");
        assert_eq!(h.get(Role::ComboBox, "Day's limit").value.as_deref(), Some("50,000 tokens"));
    }

    /// A change to On Here that isn't kept says why and shows what is (2026-12-09: the save's result was dropped, so
    /// the switch showed on until the next listing turned it off without a word).
    #[tokio::test]
    async fn on_here_not_kept_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = AgentsPage::new(app, Arc::new(|| {}));
        page.on_asked = 1;
        page.on_set = Some((1, vec![String::from("morning")]));
        page.inbox.lock().unwrap().push(Incoming::OnSaved(1, Err(String::from("The disk is full."))));
        page.watch();
        assert_eq!(page.note, Some((String::from("On Here couldn't be kept: The disk is full."), "danger")));
        assert!(page.on_set.is_none());
    }

    /// The AI Guide's Suggest Agents: the project's files go to the played model, its proposal shows in a dialog with what's
    /// new checked; one unchecked, Apply saves only the rest, and the screen reads its list again.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_ai_guide_proposes_agents_and_saves_only_those_checked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/Check.ps1"), "x").unwrap();
        let (app, sent) = crate::ai_guide::tests::played(dir.path(), &root, r#"[{ "name": "Error summary", "instructions": "Sum up today's errors.", "tools": ["search_logs"] }, { "name": "Triage", "instructions": "Sort new tickets.", "tools": ["list_tickets"] }]"#).await;
        let page = std::rc::Rc::new(std::cell::RefCell::new(AgentsPage::new(app.clone(), std::sync::Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(fabric_ui::vec2(1100.0, 1200.0)).step();
        assert_eq!(page.borrow().guide_actions().iter().map(|a| a.0).collect::<Vec<_>>(), vec![crate::ai_guide::AGENTS.id]);
        page.borrow_mut().guide_run(crate::ai_guide::AGENTS.id);
        h.step();
        let saved = crate::ai_guide::tests::review_flow(&mut h, &crate::ai_guide::AGENTS, "Triage", &root.join(".taskproxy/agents/error-summary.json"), &|v| v["name"] == "Error summary");
        assert_eq!(saved["instructions"], "Sum up today's errors.");
        assert_eq!(saved["tools"], json!(["search_logs"]));
        assert!(!root.join(".taskproxy/agents/triage.json").exists(), "the one unchecked isn't saved");
        assert!(sent.lock().unwrap().contains("- scripts/Check.ps1"), "{}", sent.lock().unwrap());
        crate::ai_guide::tests::until(&mut h, "said and read again", &|h| h.query(fabric_ui::Role::Label, crate::ai_guide::AGENTS.saved).is_some() && h.query(fabric_ui::Role::Dialog, crate::ai_guide::AGENTS.title).is_none());
        crate::ui::settle(&mut h);
        h.steps(3);
        h.get(fabric_ui::Role::Label, crate::ai_guide::AGENTS.saved);
    }

    /// Each remote screen makes its own: dropping it removes its event listener, while the app lives on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_agentspage_stops_listening() {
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
        let shown = crate::agents::AgentsPage::new(app.clone(), wake);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "agent-jobs-changed", serde_json::json!({}));
        assert!(woken_now() > before, "heard while shown");
        drop(shown);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "agent-jobs-changed", serde_json::json!({}));
        assert_eq!(woken_now(), before, "not heard once dropped");
    }
}
