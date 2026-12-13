//! The Agents page's form for making or changing an agent (a child of `agents.rs`): its name and instructions, who
//! does it (a model from Settings' AI providers, or a coding agent of this computer), the tools it may use and which
//! of those that change something it may use without asking, when it runs on its own (a schedule, or events: the
//! project opening, git events, files changing, log entries, a pipeline finishing, a new ticket), and its limits.
//! Saved with `agents_save`, as a file of the project the team shares.

use super::{AgentsPage, Incoming};
use crate::pickers::{choose, schedule_ui};
use fabric_ui::Ui;
use serde_json::{Value, json};

/// An agent as the form edits it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Editing {
    /// The agent's id; None for a new one.
    pub id: Option<String>,
    pub name: String,
    pub instructions: String,
    /// The model chosen (`provider|model`), "" for the first in Settings.
    pub model: String,
    pub coder: String,
    pub tools: Vec<String>,
    pub alone: Vec<String>,
    pub max_steps: String,
    pub max_tokens: String,
    pub at: String,
    pub every: String,
    pub weekdays: bool,
    pub open: bool,
    pub git: Vec<String>,
    pub changed: String,
    pub files: String,
    pub logs: String,
    pub pipeline: String,
    pub tickets: String,
    /// New tickets it runs for: none (0), every one (1), those matching a search (2).
    pub tickets_kind: usize,
    pub tickets_everyone: bool,
    /// Why the last save failed, shown above the dialog's buttons.
    pub error: Option<String>,
    /// The hash of the agent's file as listed when the dialog opened, which its save is sent with (`whole_files`;
    /// none for a new one, whose file is never written over).
    pub base: String,
    /// Its save was refused as its file changed since (`save_conflict`): the dialog offers Reload and Save Anyway.
    pub conflict: bool,
    /// Reload asked: its question is open.
    pub asking_reload: bool,
}

/// The pipeline choices, as kept and as shown.
const PIPELINES: [(&str, &str); 4] = [("", "No"), ("failed", "Failing"), ("passed", "Passing"), ("any", "Finishing either way")];

impl Editing {
    /// The form for an agent as listed (`agents_list`'s).
    pub fn of(a: &Value) -> Editing {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let list = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect::<Vec<_>>();
        let when = &a["when"];
        Editing {
            id: a["id"].as_str().map(String::from),
            name: text(&a["name"]),
            instructions: text(&a["instructions"]),
            model: a["model"].as_object().map(|m| format!("{}|{}", m.get("provider").and_then(Value::as_str).unwrap_or_default(), m.get("model").and_then(Value::as_str).unwrap_or_default())).unwrap_or_default(),
            coder: text(&a["coder"]),
            tools: list(&a["tools"]),
            alone: list(&a["alone"]),
            max_steps: a["maxSteps"].as_u64().map(|n| n.to_string()).unwrap_or_default(),
            max_tokens: a["maxTokens"].as_u64().map(|n| n.to_string()).unwrap_or_default(),
            at: text(&when["schedule"]["at"]),
            every: when["schedule"]["every"].as_u64().map(|n| n.to_string()).unwrap_or_default(),
            weekdays: when["schedule"]["weekdays"] == true,
            open: when["open"] == true,
            git: list(&when["git"]),
            changed: text(&when["changed"]),
            files: text(&when["files"]),
            logs: text(&when["logs"]),
            pipeline: text(&when["pipeline"]),
            tickets: text(&when["tickets"]),
            tickets_kind: match when["tickets"].as_str().map(str::trim) {
                None | Some("") => 0,
                Some("*") => 1,
                Some(_) => 2,
            },
            tickets_everyone: when["ticketsEveryone"] == true,
            error: None,
            base: String::from(crate::save_conflict::NO_FILE),
            conflict: false,
            asking_reload: false,
        }
    }

    /// The agent the form makes, as `agents_save` takes it.
    pub fn agent(&self) -> Value {
        let mut when = json!({});
        let every = self.every.trim().parse::<u64>().ok().filter(|n| *n > 0);
        if !self.at.trim().is_empty() || every.is_some() {
            let mut schedule = json!({});
            if !self.at.trim().is_empty() {
                schedule["at"] = json!(self.at.trim());
            }
            if let Some(every) = every {
                schedule["every"] = json!(every);
            }
            if self.weekdays {
                schedule["weekdays"] = json!(true);
            }
            when["schedule"] = schedule;
        }
        let mut set = |key: &str, value: Value, keep: bool| {
            if keep {
                when[key] = value;
            }
        };
        set("open", json!(true), self.open);
        set("git", json!(self.git), !self.git.is_empty());
        set("changed", json!(self.changed.trim()), !self.git.is_empty() && !self.changed.trim().is_empty());
        set("files", json!(self.files.trim()), !self.files.trim().is_empty());
        set("logs", json!(self.logs.trim()), !self.logs.trim().is_empty());
        set("pipeline", json!(self.pipeline), !self.pipeline.is_empty());
        let tickets = match self.tickets_kind {
            0 => "",
            1 => "*",
            _ => self.tickets.trim(),
        };
        set("tickets", json!(tickets), !tickets.is_empty());
        set("ticketsEveryone", json!(true), !tickets.is_empty() && self.tickets_everyone);
        let mut agent = json!({ "name": self.name.trim(), "instructions": self.instructions.trim(), "tools": self.tools, "alone": self.alone.iter().filter(|t| self.tools.contains(t)).collect::<Vec<_>>(), "when": when });
        if let Some((provider, model)) = self.model.split_once('|').filter(|(p, m)| !p.is_empty() && !m.is_empty()) {
            agent["model"] = json!({ "provider": provider, "model": model });
        }
        if !self.coder.is_empty() {
            agent["coder"] = json!(self.coder);
        }
        if let Ok(n) = self.max_steps.trim().parse::<u64>() {
            agent["maxSteps"] = json!(n);
        }
        if let Ok(n) = self.max_tokens.trim().parse::<u64>() {
            agent["maxTokens"] = json!(n);
        }
        agent
    }
}

/// The most steps a job may take, as offered ("" for the default, 12).
const STEPS: [u64; 6] = [4, 8, 12, 20, 30, 50];

/// The most tokens a job may use, as offered ("" for no limit).
const TOKENS: [u64; 7] = [5_000, 10_000, 25_000, 50_000, 100_000, 250_000, 500_000];

/// A combo named `label` choosing a number from `offered` ("" shown as `none`, first), a number set elsewhere kept as
/// one of them, each shown by `shown`.
fn number_ui(ui: &mut Ui, label: &str, none: &str, offered: &[u64], value: &mut String, shown: impl Fn(u64) -> String) {
    let mut values: Vec<String> = vec![String::new()];
    values.extend(offered.iter().map(u64::to_string));
    if !value.trim().is_empty() && !values.iter().any(|v| v == value.trim()) {
        values.push(value.trim().to_string());
    }
    let labels: Vec<String> = values.iter().map(|v| if v.is_empty() { none.to_string() } else { v.parse().map(&shown).unwrap_or_else(|_| v.clone()) }).collect();
    let names: Vec<&str> = labels.iter().map(String::as_str).collect();
    let mut at = values.iter().position(|v| v == value.trim()).unwrap_or(0);
    if ui.combo(label, &mut at, &names).changed() {
        *value = values[at].clone();
    }
}

impl AgentsPage {
    /// The dialog, while an agent is being made or changed: its fields scrolling, Cancel (and Delete Agent, asked
    /// first, when changing one) at the left and Save Agent at the right, always in sight.
    pub(super) fn editor_ui(&mut self, ui: &mut Ui, listed: &Value) {
        let Some(mut e) = self.editing.take() else { return };
        if self.log_searches.is_none() {
            self.log_searches = Some(Vec::new());
            self.call("logs_reports", json!({}), |r| Incoming::LogSearches(crate::pickers::log_searches(r)));
        }
        let log_searches = self.log_searches.clone().unwrap_or_default();
        let mut paths = self.paths.take().unwrap_or_else(|| [crate::pickers::PathPicker::new(self.app.clone(), self.wake.clone()), crate::pickers::PathPicker::new(self.app.clone(), self.wake.clone())]);
        if self.models.is_none() {
            self.models = Some(Vec::new());
            self.call("ai_settings", json!({}), |r| Incoming::Models(r.map(|view| crate::ai::models_of(&view)).unwrap_or_default()));
        }
        let mut open = true;
        let tools = listed["tools"].as_array().cloned().unwrap_or_default();
        let coders = listed["coders"].as_array().cloned().unwrap_or_default();
        let models = self.models.clone().unwrap_or_default();
        let saving = self.saving;
        let app = self.app.clone();
        let ready = !e.name.trim().is_empty() && !e.instructions.trim().is_empty() && !saving;
        let hint = if e.name.trim().is_empty() || e.instructions.trim().is_empty() { Some("Give it a name and its instructions to save it.") } else { None };
        // (A save refused as the agent's file changed since it was read: said here, with Reload and Save Anyway)
        let conflict = e.conflict;
        let file = format!(".taskproxy/agents/{}.json", e.id.clone().unwrap_or_default());
        let error = if conflict { Some(crate::save_conflict::conflict_text(&file)) } else { e.error.clone() };
        let title = if e.id.is_some() { "Edit Agent" } else { "New Agent" };
        let actions = if conflict {
            vec![crate::widgets::Action::icon("Reload", "refresh", "secondary"), crate::widgets::Action::icon("Save Anyway", "save", "danger").enabled(ready)]
        } else {
            vec![crate::widgets::Action::icon("Save Agent", "check", "success").enabled(ready)]
        };
        let answer = crate::layout::DialogForm::new(title, &actions)
            .width(760.0)
            .danger(e.id.is_some().then(|| crate::widgets::Action::icon("Delete Agent", "trash", "danger")))
            .hint(hint)
            .alert(error.as_deref().map(|err| (err, if conflict { "warning" } else { "danger" })))
            .show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Name", &mut e.name, "Nightly check", false);
                ui.add_space(crate::layout::ROW_GAP);
                crate::widgets::strong(ui, "Instructions: its task, as you'd tell a person");
                crate::layout::markdown_editor(ui, &app, "agent-instructions", &mut e.instructions, crate::layout::MarkdownEditor::new("Instructions", 6));
                // Who does it: a model, or a coding agent of this computer
                crate::layout::section(ui, "Who does it", None, |ui| {
                    let mut doers: Vec<(String, String)> = vec![(String::new(), String::from("The first model in Settings' AI"))];
                    doers.extend(models.iter().map(|m| (format!("{}|{}", m.provider, m.model), m.label.clone())));
                    doers.extend(coders.iter().map(|c| (format!("coder:{}", c["id"].as_str().unwrap_or_default()), format!("{} (a coding agent, on a branch of its own)", c["name"].as_str().unwrap_or_default()))));
                    let now = if e.coder.is_empty() { e.model.clone() } else { format!("coder:{}", e.coder) };
                    let mut chosen = doers.iter().position(|(id, _)| *id == now).unwrap_or(0);
                    let names: Vec<&str> = doers.iter().map(|(_, n)| n.as_str()).collect();
                    if ui.combo("Who does it", &mut chosen, &names).changed() {
                        let id = doers[chosen].0.clone();
                        match id.strip_prefix("coder:") {
                            Some(coder) => {
                                e.coder = coder.to_string();
                                e.model.clear();
                            }
                            None => {
                                e.coder.clear();
                                e.model = id;
                            }
                        }
                    }
                });
                if e.coder.is_empty() {
                    crate::layout::section(ui, "Tools it may use", Some("Those that change something ask you first, unless allowed without asking."), |ui| {
                        for t in &tools {
                            let name = t["name"].as_str().unwrap_or_default().to_string();
                            let mut on = e.tools.contains(&name);
                            ui.push_id(("tool", &name), |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    if ui.checkbox(&mut on, &name).changed() {
                                        if on {
                                            e.tools.push(name.clone());
                                        } else {
                                            e.tools.retain(|n| *n != name);
                                        }
                                    }
                                    if t["changes"] == true && on {
                                        let mut alone = e.alone.contains(&name);
                                        if ui.checkbox(&mut alone, &format!("{name} without asking")).changed() {
                                            if alone {
                                                e.alone.push(name.clone());
                                            } else {
                                                e.alone.retain(|n| *n != name);
                                            }
                                        }
                                    }
                                    ui.weak(t["about"].as_str().unwrap_or_default());
                                });
                            });
                        }
                    });
                    crate::layout::section(ui, "Limits", None, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            number_ui(ui, "Most steps", "12 (the default)", &STEPS, &mut e.max_steps, |n| n.to_string());
                            number_ui(ui, "Most tokens a job", "No limit", &TOKENS, &mut e.max_tokens, |n| format!("{} tokens", super::thousands(n)));
                        });
                    });
                }
                crate::layout::section(ui, "When it runs on its own", Some("Besides by hand, on the computers it's turned on for (On Here)."), |_| {});
                ui.horizontal_wrapped(|ui| {
                    // A time each day, or an interval: chosen, never typed
                    schedule_ui(ui, &mut e.at, &mut e.every);
                    ui.checkbox(&mut e.weekdays, "Weekdays only");
                });
                ui.checkbox(&mut e.open, "When the project opens");
                ui.horizontal_wrapped(|ui| {
                    ui.label("After a");
                    for event in ["pull", "checkout", "commit"] {
                        let mut on = e.git.iter().any(|g| g == event);
                        if ui.checkbox(&mut on, event).changed() {
                            if on {
                                e.git.push(event.to_string());
                            } else {
                                e.git.retain(|g| g != event);
                            }
                        }
                    }
                });
                // Files: a folder or file of the project chosen, a pattern typed only to narrow it
                let [changed, files] = &mut paths;
                if !e.git.is_empty() {
                    crate::pickers::pattern_ui(ui, changed, "Only when these files changed", &mut e.changed);
                }
                crate::pickers::pattern_ui(ui, files, "When files change", &mut e.files);
                // The project's saved searches offered, any other typed
                choices_ui(ui, &log_searches, &mut e.logs);
                let mut pipeline = PIPELINES.iter().position(|(id, _)| *id == e.pipeline).unwrap_or(0);
                let names: Vec<&str> = PIPELINES.iter().map(|(_, n)| *n).collect();
                if ui.combo("When a pipeline is", &mut pipeline, &names).changed() {
                    e.pipeline = PIPELINES[pipeline].0.to_string();
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label("New tickets");
                    if ui.segmented(&mut e.tickets_kind, &["No", "Every new ticket", "Those matching a search"]).changed() && e.tickets.trim() == "*" {
                        e.tickets.clear();
                    }
                });
                if e.tickets_kind == 2 {
                    crate::widgets::text_field(ui, "Tickets matching", &mut e.tickets, "login", false);
                }
                if e.tickets_kind > 0 {
                    ui.checkbox(&mut e.tickets_everyone, "Everyone's, not only yours");
                }
            });
        if answer.alert_closed {
            e.error = None;
        }
        // Delete: the dialog closes, and it's asked first
        if answer.danger
            && let Some(id) = e.id.clone()
        {
            self.deleting = Some((id, e.name.clone()));
            self.paths = None;
            return;
        }
        // Reload, asked first: the dialog closes and the agents are listed again, this change lost
        if conflict && answer.pressed == Some(0) {
            e.asking_reload = true;
        }
        if e.asking_reload {
            let mut asked = true;
            match ui.confirm_dialog(&mut asked, "Reload", &format!("Read {file} again? Your change here is lost."), "Discard My Change", "Cancel") {
                Some(true) => {
                    (self.editing, self.paths) = (None, None);
                    self.read();
                    return;
                }
                Some(false) => e.asking_reload = false,
                None if !asked => e.asking_reload = false,
                None => {}
            }
        }
        // (Once: a second press while saving would make a second agent)
        let anyway = conflict && answer.pressed == Some(1);
        if (anyway || (!conflict && answer.pressed == Some(0))) && !saving {
            let (agent, id) = (e.agent(), e.id.clone());
            self.saving = true;
            (e.error, e.conflict) = (None, false);
            self.call("agents_save", json!({ "agent": agent, "id": id, "base": e.base, "force": anyway }), |r| match r {
                Ok(saved) => Incoming::Saved(saved["id"].as_str().unwrap_or_default().to_string()),
                Err(err) => Incoming::SaveFailed(err),
            });
        }
        if open && answer.stays_open() {
            self.editing = Some(e);
            self.paths = Some(paths);
        }
    }
}

/// "For new log entries matching": one of the project's saved searches chosen, or one typed.
fn choices_ui(ui: &mut Ui, offered: &[String], logs: &mut String) {
    choose(ui, "For new log entries matching", "No", offered, logs);
    crate::widgets::text_field(ui, "Or a log search of your own", logs, "level:error service:api", false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_reads_an_agent_and_makes_it_again() {
        let a = json!({ "id": "triage", "name": "Triage", "instructions": "Look.", "model": { "provider": "ollama", "model": "llama3.2" }, "tools": ["search_logs", "comment_ticket"], "alone": ["comment_ticket"], "maxSteps": 8, "when": { "schedule": { "at": "08:30", "weekdays": true }, "tickets": "*", "ticketsEveryone": true, "git": ["commit"], "changed": "package.json" } });
        let e = Editing::of(&a);
        assert_eq!((e.model.as_str(), e.at.as_str(), e.tickets.as_str()), ("ollama|llama3.2", "08:30", "*"));
        let made = e.agent();
        for key in ["name", "instructions", "model", "tools", "alone", "maxSteps"] {
            assert_eq!(made[key], a[key], "{key}");
        }
        assert_eq!(made["when"], a["when"]);
        // A tool switched off isn't left allowed alone
        let fewer = Editing { tools: vec![String::from("search_logs")], ..e };
        assert_eq!(fewer.agent()["alone"], json!([]));
    }
}
