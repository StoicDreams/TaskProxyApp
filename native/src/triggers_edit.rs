//! The Triggers page's dialog for adding or editing a trigger (a child of `triggers.rs`), made of choices: what it
//! runs (a script of the project picked from its `.ps1` files, an agent of the project, or a command typed), and
//! when (a time each day or an interval chosen from lists, files chosen from the project's folders with a pattern
//! typed only to narrow them, git events, log searches from the project's saved reports, pipelines, new tickets, the
//! project opening). Saved with `triggers_save`, as `.taskproxy/triggers.json` the team shares.

use super::{Incoming, TriggersPage};
use crate::pickers::{PathPicker, choose, log_searches, pattern_ui, schedule_ui, script_ui};
use fabric_ui::Ui;
use crate::layout::DialogForm;
use serde_json::{Value, json};
use taskproxy::services::triggers::{Schedule, Trigger};

/// What a trigger runs, as the dialog offers it.
pub const DOES: [&str; 3] = ["A script of the project", "An agent", "A command"];

/// The pipeline choices, as kept and as shown.
const PIPELINES: [(&str, &str); 4] = [("", "No"), ("failed", "Failing"), ("passed", "Passing"), ("any", "Finishing either way")];

/// A trigger as the dialog edits it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Editing {
    /// Which trigger it replaces; None for a new one.
    pub at: Option<usize>,
    pub trigger: Trigger,
    /// What it runs: an index of `DOES`.
    pub does: usize,
    /// Its schedule as chosen: a time each day, or an interval in minutes ("" for neither).
    pub time: String,
    pub every: String,
    pub weekdays: bool,
    /// New tickets it runs for: none (0), every one (1), those matching a search (2).
    pub tickets: usize,
}

impl Editing {
    /// The dialog on `trigger`, at `at` in the list (None: a new one).
    pub fn of(at: Option<usize>, trigger: &Trigger) -> Editing {
        let does = if !trigger.agent.is_empty() {
            1
        } else if trigger.run.is_empty() || trigger.run.trim().to_lowercase().ends_with(".ps1") {
            0
        } else {
            2
        };
        let schedule = trigger.schedule.clone().unwrap_or_default();
        let tickets = match trigger.tickets.trim() {
            "" => 0,
            "*" => 1,
            _ => 2,
        };
        Editing { at, trigger: trigger.clone(), does, time: schedule.at, every: schedule.every.map(|e| e.to_string()).unwrap_or_default(), weekdays: schedule.weekdays, tickets }
    }

    /// The trigger saved: what it runs as chosen (the others cleared), its schedule when one's chosen.
    pub fn trigger(&self) -> Trigger {
        let mut t = self.trigger.clone();
        t.name = t.name.trim().to_string();
        if self.does == 1 {
            t.run.clear();
        } else {
            t.agent.clear();
            t.run = t.run.trim().to_string();
        }
        let every = self.every.trim().parse::<u32>().ok().filter(|n| *n > 0);
        t.schedule = (!self.time.is_empty() || every.is_some()).then(|| Schedule { at: self.time.clone(), every, weekdays: self.weekdays });
        if t.git.is_empty() {
            t.changed.clear();
        }
        t.tickets = match self.tickets {
            0 => String::new(),
            1 => String::from("*"),
            _ => t.tickets.trim().to_string(),
        };
        for field in [&mut t.files, &mut t.changed, &mut t.logs] {
            *field = field.trim().to_string();
        }
        if t.tickets.is_empty() {
            t.tickets_everyone = false;
        }
        t
    }
}

/// An id for a new trigger named `name`, not one of `taken`.
pub fn id_for(name: &str, taken: &[Trigger]) -> String {
    let base: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let base = base.trim_matches('-').to_string();
    let base = if base.is_empty() { String::from("trigger") } else { base };
    (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") }).find(|id| !taken.iter().any(|t| t.id == *id)).unwrap_or(base)
}

/// What the dialog chooses from: the project's scripts and folders, and its agents and saved log searches once read.
pub struct Form {
    script: PathPicker,
    files: PathPicker,
    changed: PathPicker,
    /// The project's agents: (id, name).
    pub(super) agents: Option<Vec<(String, String)>>,
    pub(super) searches: Option<Vec<String>>,
}

impl TriggersPage {
    /// Opens the dialog on `trigger` (at `at`; None for a new one), asking for the agents and saved log searches it
    /// offers.
    pub(super) fn open_editor(&mut self, at: Option<usize>, trigger: &Trigger) {
        self.editing = Some(Editing::of(at, trigger));
        self.form = Some(Form {
            script: PathPicker::new(self.app.clone(), self.wake.clone()).files_with(&[".ps1"]),
            files: PathPicker::new(self.app.clone(), self.wake.clone()),
            changed: PathPicker::new(self.app.clone(), self.wake.clone()),
            agents: None,
            searches: None,
        });
        self.call("agents_list", json!({}), |r| {
            let listed = r.unwrap_or(Value::Null);
            Incoming::Agents(listed["agents"].as_array().into_iter().flatten().filter_map(|a| Some((a["id"].as_str()?.to_string(), a["name"].as_str().unwrap_or_default().to_string()))).collect())
        });
        self.call("logs_reports", json!({}), |r| Incoming::Searches(log_searches(r)));
    }

    /// The dialog, while a trigger is added or edited: its fields scrolling, Cancel (and Delete Trigger, asked first,
    /// when editing) at the left and Save Trigger at the right, saying what's missing until it can be saved.
    pub(super) fn editor_ui(&mut self, ui: &mut Ui, triggers: &[Trigger]) {
        let Some(mut e) = self.editing.take() else { return };
        let Some(mut form) = self.form.take() else { return };
        let mut open = true;
        let ready = taskproxy::services::triggers::check(&e.trigger());
        let title = if e.at.is_some() { "Edit Trigger" } else { "Add Trigger" };
        let answer = DialogForm::new(title, &[crate::widgets::Action::icon("Save Trigger", "check", "success").enabled(ready.is_ok())])
            .width(720.0)
            .danger(e.at.is_some().then(|| crate::widgets::Action::icon("Delete Trigger", "trash", "danger")))
            .hint(ready.as_ref().err().map(String::as_str))
            .show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Name", &mut e.trigger.name, "Install packages", false);
                crate::layout::section(ui, "What it runs", None, |_| {});
                ui.segmented(&mut e.does, &DOES);
                match e.does {
                    0 => {
                        if script_ui(ui, &mut form.script, "Find a script", &mut e.trigger.run) && e.trigger.name.trim().is_empty() {
                            e.trigger.name = e.trigger.run.rsplit('/').next().unwrap_or_default().trim_end_matches(".ps1").to_string();
                        }
                    }
                    1 => match &form.agents {
                        None => {
                            ui.small("Reading the project's agents…");
                        }
                        Some(agents) if agents.is_empty() => {
                            ui.small("The project has no agents yet: make one on the Agents page.");
                        }
                        Some(agents) => {
                            let names: Vec<&str> = agents.iter().map(|(_, n)| n.as_str()).collect();
                            let mut at = agents.iter().position(|(id, _)| *id == e.trigger.agent).unwrap_or(usize::MAX);
                            if at == usize::MAX {
                                at = 0;
                                e.trigger.agent = agents[0].0.clone();
                            }
                            if ui.combo("Agent", &mut at, &names).changed() {
                                e.trigger.agent = agents[at].0.clone();
                            }
                        }
                    },
                    _ => {
                        crate::widgets::text_field(ui, "Command", &mut e.trigger.run, "npm ci", false);
                    }
                }
                crate::layout::section(ui, "When it runs", None, |_| {});
                ui.horizontal_wrapped(|ui| {
                    schedule_ui(ui, &mut e.time, &mut e.every);
                    ui.checkbox(&mut e.weekdays, "Weekdays only");
                });
                ui.checkbox(&mut e.trigger.open, "When the project opens");
                ui.horizontal_wrapped(|ui| {
                    ui.label("After a");
                    for event in ["pull", "checkout", "commit"] {
                        let mut on = e.trigger.git.iter().any(|g| g == event);
                        if ui.checkbox(&mut on, event).changed() {
                            if on {
                                e.trigger.git.push(event.to_string());
                            } else {
                                e.trigger.git.retain(|g| g != event);
                            }
                        }
                    }
                });
                if !e.trigger.git.is_empty() {
                    pattern_ui(ui, &mut form.changed, "Only when these files changed", &mut e.trigger.changed);
                }
                pattern_ui(ui, &mut form.files, "When files change", &mut e.trigger.files);
                ui.add_space(crate::layout::ROW_GAP);
                let searches = form.searches.clone().unwrap_or_default();
                choose(ui, "For new log entries matching", "No", &searches, &mut e.trigger.logs);
                crate::widgets::text_field(ui, "Or a log search of your own", &mut e.trigger.logs, "level:error service:api", false);
                let mut pipeline = PIPELINES.iter().position(|(id, _)| *id == e.trigger.pipeline).unwrap_or(0);
                let names: Vec<&str> = PIPELINES.iter().map(|(_, n)| *n).collect();
                if ui.combo("When a pipeline is", &mut pipeline, &names).changed() {
                    e.trigger.pipeline = PIPELINES[pipeline].0.to_string();
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label("New tickets");
                    if ui.segmented(&mut e.tickets, &["No", "Every new ticket", "Those matching a search"]).changed() && e.trigger.tickets == "*" {
                        e.trigger.tickets.clear();
                    }
                });
                if e.tickets == 2 {
                    crate::widgets::text_field(ui, "Tickets matching", &mut e.trigger.tickets, "login", false);
                }
                if e.tickets > 0 {
                    ui.checkbox(&mut e.trigger.tickets_everyone, "Everyone's, not only yours");
                }
            });
        // Delete: the dialog closes, and it's asked first
        if answer.danger {
            self.confirm_delete = e.at;
            return;
        }
        let save = answer.pressed == Some(0) && taskproxy::services::triggers::check(&e.trigger()).is_ok();
        if save {
            let mut next = triggers.to_vec();
            let mut t = e.trigger();
            if t.id.is_empty() {
                t.id = id_for(&t.name, triggers);
            }
            match e.at {
                Some(at) if at < next.len() => next[at] = t,
                _ => next.push(t),
            }
            self.save(next);
        }
        if open && answer.stays_open() && !save {
            self.editing = Some(e);
            self.form = Some(form);
        }
    }

    /// Asks before deleting the trigger asked to be (from its Edit dialog).
    pub(super) fn delete_ui(&mut self, ui: &mut Ui, triggers: &[Trigger]) {
        let Some(at) = self.confirm_delete else { return };
        let mut open = true;
        let name = triggers.get(at).map(|t| t.name.clone()).unwrap_or_default();
        if let Some(yes) = ui.confirm_dialog(&mut open, "Delete Trigger", &format!("Delete {name} from the project's triggers? What it runs is left as it is."), "Delete", "Cancel") {
            if yes {
                let mut next = triggers.to_vec();
                if at < next.len() {
                    next.remove(at);
                }
                self.save(next);
            }
            self.confirm_delete = None;
        } else if !open {
            self.confirm_delete = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dialog_reads_a_trigger_and_makes_it_again() {
        let t = Trigger { id: String::from("deps"), name: String::from("Packages"), run: String::from("scripts/Install.ps1"), git: vec![String::from("pull")], changed: String::from("package-lock.json"), schedule: Some(Schedule { at: String::from("08:30"), every: None, weekdays: true }), ..Default::default() };
        let e = Editing::of(Some(0), &t);
        assert_eq!((e.does, e.time.as_str(), e.weekdays), (0, "08:30", true));
        assert_eq!(e.trigger(), t);
        // A command, an agent; a changed pattern with no git event left out; an interval instead of a time
        assert_eq!(Editing::of(None, &Trigger { run: String::from("npm ci"), ..Default::default() }).does, 2);
        let agent = Editing { does: 1, every: String::from("30"), trigger: Trigger { agent: String::from("triage"), run: String::from("left over"), changed: String::from("x"), ..Default::default() }, ..Default::default() };
        let made = agent.trigger();
        assert_eq!((made.run.as_str(), made.changed.as_str(), made.schedule.and_then(|s| s.every)), ("", "", Some(30)));
        assert_eq!(id_for("Install packages", &[Trigger { id: String::from("install-packages"), ..Default::default() }]), "install-packages-2");
    }
}
