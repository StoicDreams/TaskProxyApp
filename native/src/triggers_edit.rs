//! The Triggers page's dialog for adding or editing a trigger (a child of `triggers.rs`), made of choices: what it
//! runs (a script of the project picked from its `.ps1` files, an agent of the project, a command typed, one of
//! this computer's favorite scripts, or a page's script block, set from that block's Trigger button), and when (a time each day or an interval chosen from lists, files chosen from the
//! project's folders with a pattern typed only to narrow them, git events, log searches from the project's saved
//! reports, pipelines, new tickets, the project opening, Task Proxy opening). Saved with `triggers_save`, as `.taskproxy/triggers.json` the team shares.

use super::{Incoming, TriggersPage};
use crate::pickers::{PathPicker, choose, log_searches, pattern_ui, schedule_ui, script_ui};
use fabric_ui::Ui;
use crate::layout::DialogForm;
use serde_json::{Value, json};
use taskproxy::services::triggers::{Schedule, TRIGGERS_FILE, Trigger};

/// What a trigger runs, as the dialog offers it (the last only for a trigger set up from a page's script block).
pub const DOES: [&str; 5] = ["A script of the project", "An agent", "A command", "A favorite script", "A page's script"];

/// Which of `DOES` runs one of this computer's favorite scripts.
const FAVORITE: usize = 3;

/// Which of `DOES` runs a script block on one of the project's pages.
const PAGE: usize = 4;

/// The favorites a trigger can run, from this computer's (`app-favorite-scripts`): (id, as shown), each named, and by
/// its project's folder when that isn't the project open (`open`).
pub fn favorite_choices(list: &Value, open: &str) -> Vec<(String, String)> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let id = f["id"].as_str().filter(|id| !id.is_empty())?.to_string();
            let name = f["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(String::from).or_else(|| f["source"]["path"].as_str().map(String::from)).unwrap_or_else(|| format!("Favorite {id}"));
            let project = f["project"].as_str().unwrap_or_default();
            let shown = if project.is_empty() || crate::favorites::normalize(project) == crate::favorites::normalize(open) {
                name
            } else {
                format!("{name} ({})", project.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(project))
            };
            Some((id, shown))
        })
        .collect()
}

/// The pipeline choices, as kept and as shown.
const PIPELINES: [(&str, &str); 4] = [("", "No"), ("failed", "Failing"), ("passed", "Passing"), ("any", "Finishing either way")];

/// A trigger as the dialog edits it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Editing {
    /// Which trigger it replaces; None for a new one.
    pub at: Option<usize>,
    /// The trigger as it was when opened (None for a new one): what Delete finds again in the list.
    pub was: Option<Trigger>,
    pub trigger: Trigger,
    /// What it runs: an index of `DOES`.
    pub does: usize,
    /// Its schedule as chosen: a time each day, or an interval in minutes ("" for neither).
    pub time: String,
    pub every: String,
    pub weekdays: bool,
    /// New tickets it runs for: none (0), every one (1), those matching a search (2).
    pub tickets: usize,
    /// Whether it's on here, on this computer (a trigger runs only where it is): on for a new one, since it's being
    /// made here (2026-12-09: one made from a script's bolt was never turned on, so it never ran).
    pub on_here: bool,
    /// Why the last save failed, shown above the dialog's buttons (the dialog stays open until its save lands, so a
    /// save that fails keeps what was chosen).
    pub error: Option<String>,
}

impl Editing {
    /// The dialog on `trigger`, at `at` in the list (None: a new one).
    pub fn of(at: Option<usize>, trigger: &Trigger) -> Editing {
        let does = if !trigger.favorite.is_empty() {
            FAVORITE
        } else if trigger.page.is_some() {
            PAGE
        } else if !trigger.agent.is_empty() {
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
        Editing { at, was: at.map(|_| trigger.clone()), trigger: trigger.clone(), does, time: schedule.at, every: schedule.every.map(|e| e.to_string()).unwrap_or_default(), weekdays: schedule.weekdays, tickets, on_here: at.is_none(), error: None }
    }

    /// The trigger saved: what it runs as chosen (the others cleared), its schedule when one's chosen.
    pub fn trigger(&self) -> Trigger {
        let mut t = self.trigger.clone();
        t.name = t.name.trim().to_string();
        match self.does {
            1 => {
                t.run.clear();
                t.favorite.clear();
                t.page = None;
            }
            FAVORITE => {
                t.run.clear();
                t.agent.clear();
                t.page = None;
            }
            PAGE if t.page.is_some() => {
                t.run.clear();
                t.agent.clear();
                t.favorite.clear();
            }
            _ => {
                t.agent.clear();
                t.favorite.clear();
                t.page = None;
                t.run = t.run.trim().to_string();
            }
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

/// The open project's triggers turned on here, on this computer.
pub fn on_here(app: &taskproxy::app::AppCtx) -> Vec<String> {
    taskproxy::shell_view::project_value(app, taskproxy::services::triggers::ON_KEY).and_then(|(_, v)| serde_json::from_value(v).ok()).unwrap_or_default()
}

/// An id for a new trigger named `name`, not one of `taken`.
pub fn id_for(name: &str, taken: &[Trigger]) -> String {
    crate::pickers::unique_id(name, "trigger", |id| taken.iter().any(|t| t.id == id))
}

/// The triggers with `t` saved: in the place of the one it edits (`at` when it was opened), found by its id, since the
/// list may have changed meanwhile (a pull, or another screen), else added; a new one given an id first.
pub fn placed(triggers: &[Trigger], at: Option<usize>, mut t: Trigger) -> Vec<Trigger> {
    let mut next = triggers.to_vec();
    let place = match at {
        Some(_) if !t.id.is_empty() => next.iter().position(|old| old.id == t.id),
        Some(at) => Some(at).filter(|at| *at < next.len()),
        None => None,
    };
    if t.id.is_empty() {
        t.id = id_for(&t.name, triggers);
    }
    match place {
        Some(at) => next[at] = t,
        None => next.push(t),
    }
    next
}

/// What the dialog chooses from: the project's scripts and folders, and its agents and saved log searches once read.
pub struct Form {
    script: PathPicker,
    files: PathPicker,
    changed: PathPicker,
    /// The project's agents: (id, name).
    pub(super) agents: Option<Vec<(String, String)>>,
    pub(super) searches: Option<Vec<String>>,
    /// This computer's favorite scripts, read as the dialog opened: (id, as shown).
    favorites: Vec<(String, String)>,
}

impl TriggersPage {
    /// Opens the dialog on `trigger` (at `at`; None for a new one), asking for the agents and saved log searches it
    /// offers.
    pub(super) fn open_editor(&mut self, at: Option<usize>, trigger: &Trigger) {
        let mut editing = Editing::of(at, trigger);
        if at.is_some() {
            editing.on_here = self.on_list().contains(&trigger.id);
        }
        self.editing = Some(editing);
        self.form = Some(Form {
            script: PathPicker::new(self.app.clone(), self.wake.clone()).files_with(&[".ps1"]),
            files: PathPicker::new(self.app.clone(), self.wake.clone()),
            changed: PathPicker::new(self.app.clone(), self.wake.clone()),
            agents: None,
            searches: None,
            favorites: favorite_choices(&taskproxy::shell_view::app_value(&self.app, taskproxy::services::triggers::FAVORITES_KEY), &taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default()),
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
        let saving = self.saving;
        // (A save refused as the file changed since it was read: said here, with Reload and Save Anyway)
        let conflict = self.saves.conflict.is_some();
        let error = if conflict { Some(crate::save_conflict::conflict_text(TRIGGERS_FILE)) } else { e.error.clone() };
        let title = if e.at.is_some() { "Edit Trigger" } else { "Add Trigger" };
        let actions = if conflict {
            vec![crate::widgets::Action::icon("Reload", "refresh", "secondary"), crate::widgets::Action::icon("Save Anyway", "save", "danger").enabled(ready.is_ok() && !saving)]
        } else {
            vec![crate::widgets::Action::icon("Save Trigger", "check", "success").enabled(ready.is_ok() && !saving)]
        };
        let answer = DialogForm::new(title, &actions)
            .width(720.0)
            .danger(e.at.is_some().then(|| crate::widgets::Action::icon("Delete Trigger", "trash", "danger")))
            .hint(ready.as_ref().err().map(String::as_str))
            .alert(error.as_deref().map(|err| (err, if conflict { "warning" } else { "danger" })))
            .show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Name", &mut e.trigger.name, "Install packages", false);
                ui.checkbox(&mut e.on_here, "On here: it runs on this computer");
                crate::layout::section(ui, "What it runs", None, |_| {});
                // (A page's script only for a trigger set up from its block: it keeps the block while another is chosen)
                let offered = if e.trigger.page.is_some() { DOES.len() } else { PAGE };
                ui.segmented(&mut e.does, &DOES[..offered]);
                match e.does {
                    0 => {
                        if script_ui(ui, &mut form.script, "Choose a Script", &mut e.trigger.run) && e.trigger.name.trim().is_empty() {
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
                    FAVORITE if form.favorites.is_empty() => {
                        ui.small("There are no favorite scripts yet: add one in Tools' Favorites.");
                    }
                    FAVORITE => {
                        let names: Vec<&str> = form.favorites.iter().map(|(_, n)| n.as_str()).collect();
                        let mut at = form.favorites.iter().position(|(id, _)| *id == e.trigger.favorite).unwrap_or(usize::MAX);
                        let mut chosen = at == usize::MAX;
                        if chosen {
                            at = 0;
                        }
                        chosen |= ui.combo("Favorite", &mut at, &names).changed();
                        // (Named after the favorite chosen, while it has no name of its own)
                        if chosen {
                            e.trigger.favorite = form.favorites[at].0.clone();
                            if e.trigger.name.trim().is_empty() {
                                e.trigger.name = form.favorites[at].1.clone();
                            }
                        }
                        ui.small("It runs as the favorites bar runs it, with its parameters, in the project it came from.");
                    }
                    PAGE if e.trigger.page.is_some() => {
                        let block = e.trigger.page.clone().unwrap_or_default();
                        let named = if block.label.trim().is_empty() { format!("script {} of its page", block.index + 1) } else { format!("“{}”", block.label.trim()) };
                        ui.wrapped_label(&format!("Runs the page's script {named}, as its Run button runs it: filled with the page's values, then the project's and the global ones, in this project."));
                        ui.small("Choose another page's script with the Trigger button beside its Run button.");
                    }
                    _ => {
                        crate::widgets::text_field(ui, "Command", &mut e.trigger.run, "npm ci", false);
                    }
                }
                crate::layout::section(ui, "When it runs", None, |_| {});
                ui.horizontal_wrapped(|ui| {
                    schedule_ui(ui, &mut e.time, &mut e.every);
                    ui.checkbox(&mut e.weekdays, "Weekdays only");
                });
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut e.trigger.open, "When the project opens");
                    let r = ui.checkbox(&mut e.trigger.app_open, "When Task Proxy opens");
                    ui.tooltip(&r, "Once each time Task Proxy starts, whichever project is open, in this project.");
                });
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
        if answer.alert_closed {
            e.error = None;
        }
        // Delete: the dialog closes, and it's asked first
        if answer.danger {
            self.confirm_delete = e.was.clone();
            return;
        }
        // Reload, asked first: the dialog closes and the file's triggers are read again, this change lost
        if conflict && answer.pressed == Some(0) {
            self.saves.ask_reload();
        }
        if self.saves.reload_question(ui, TRIGGERS_FILE) {
            (self.editing, self.form) = (None, None);
            self.read();
            return;
        }
        // (Once: a second press while saving would add a new one twice. The dialog closes once its save lands)
        let anyway = conflict && answer.pressed == Some(1);
        let save = (anyway || (!conflict && answer.pressed == Some(0))) && !saving && taskproxy::services::triggers::check(&e.trigger()).is_ok();
        if save {
            let next = placed(triggers, e.at, e.trigger());
            // (A new one is given its id as it's placed, last: kept, so a save pressed again after one that failed
            // makes the same trigger)
            let id = if e.trigger.id.is_empty() { next.last().map(|t| t.id.clone()).unwrap_or_default() } else { e.trigger.id.clone() };
            e.trigger.id.clone_from(&id);
            e.error = None;
            if anyway {
                // (The dialog's change as it is now, over the file as it is now)
                if let Some(next) = self.saves.save_anyway_with(next) {
                    self.send(next);
                }
            } else {
                self.save(next);
            }
            if !id.is_empty() && self.on_list().contains(&id) != e.on_here {
                self.switch(&id, e.on_here);
            }
        }
        if open && answer.stays_open() {
            self.editing = Some(e);
            self.form = Some(form);
        }
    }

    /// Asks before deleting the trigger asked to be (from its Edit dialog).
    pub(super) fn delete_ui(&mut self, ui: &mut Ui, triggers: &[Trigger]) {
        let Some(was) = self.confirm_delete.clone() else { return };
        let mut open = true;
        let name = edited_at(triggers, Some(&was)).map_or(was.name.clone(), |at| triggers[at].name.clone());
        if let Some(yes) = ui.confirm_dialog(&mut open, "Delete Trigger", &format!("Delete {name} from the project's triggers? What it runs is left as it is."), "Delete", "Cancel") {
            // (Gone meanwhile: nothing to delete)
            if let Some(next) = without(triggers, &was).filter(|_| yes) {
                self.save(next);
            }
            self.confirm_delete = None;
        } else if !open {
            self.confirm_delete = None;
        }
    }
}

/// Where `was` (the trigger a dialog opened on) is in `triggers` now, found by its id, since the list may have
/// changed meanwhile.
fn edited_at(triggers: &[Trigger], was: Option<&Trigger>) -> Option<usize> {
    crate::pickers::edited_at(triggers, was, |t| t.id.as_str())
}

/// The triggers without `was`, found again by its id; None when it's gone meanwhile, so nothing else is deleted.
pub(super) fn without(triggers: &[Trigger], was: &Trigger) -> Option<Vec<Trigger>> {
    let at = edited_at(triggers, Some(was))?;
    let mut next = triggers.to_vec();
    next.remove(at);
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Delete removed whichever trigger was at the place the dialog had opened on, though a pull had moved the list
    /// meanwhile; one gone meanwhile deleted nothing.
    #[test]
    fn delete_removes_the_trigger_asked_about_though_the_list_changed_meanwhile() {
        let named = |id: &str, name: &str| Trigger { id: id.into(), name: name.into(), run: String::from("a.ps1"), ..Default::default() };
        let was = named("deps", "Packages");
        assert_eq!(Editing::of(Some(0), &was).was.as_ref(), Some(&was));
        assert_eq!(Editing::of(None, &was).was, None);
        let now = vec![named("lint", "Lint"), was.clone()];
        let left = without(&now, &was).unwrap();
        assert_eq!(left.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["lint"]);
        assert_eq!(without(&[named("lint", "Lint")], &was), None, "gone meanwhile: nothing deleted");
    }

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

    /// A favorite script to run is read back as one, with Task Proxy opening, and what else it ran is cleared;
    /// favorites are offered by name, another project's with its folder's name.
    #[test]
    fn a_favorite_trigger_is_read_and_made_again() {
        let t = Trigger { id: String::from("serve"), name: String::from("Serve"), favorite: String::from("fav-serve"), app_open: true, ..Default::default() };
        let e = Editing::of(Some(0), &t);
        assert_eq!(e.does, FAVORITE);
        assert_eq!(e.trigger(), t);
        let switched = Editing { does: 0, trigger: Trigger { run: String::from("a.ps1"), ..t.clone() }, ..e.clone() };
        assert_eq!((switched.trigger().favorite.as_str(), switched.trigger().run.as_str()), ("", "a.ps1"));
        let list = json!([
            { "id": "a", "name": "Serve", "project": "/work/site" },
            { "id": "b", "name": " ", "project": "/work/api/", "source": { "kind": "file", "path": "scripts/Up.ps1" } },
            { "id": "c", "project": "/work/site" },
            { "name": "No id" },
        ]);
        assert_eq!(favorite_choices(&list, "/work/site"), vec![(String::from("a"), String::from("Serve")), (String::from("b"), String::from("scripts/Up.ps1 (api)")), (String::from("c"), String::from("Favorite c"))]);
    }

    /// A page's script block to run is read back as one, keeping the block while another kind is chosen and clearing
    /// it once another is saved; it's offered only for a trigger that has a block.
    #[test]
    fn a_page_block_trigger_is_read_and_made_again() {
        let block = taskproxy::services::triggers::PageScript { page: String::from("dev"), index: 1, text: String::from("Write-Host hi\n"), count: Some(2), label: String::from("Say hi") };
        let t = Trigger { id: String::from("hi"), name: String::from("Say hi"), page: Some(block.clone()), open: true, ..Default::default() };
        let e = Editing::of(None, &t);
        assert_eq!(e.does, PAGE);
        assert_eq!(e.trigger(), t);
        let command = Editing { does: 2, trigger: Trigger { run: String::from("npm ci"), ..t.clone() }, ..e.clone() };
        assert_eq!((command.trigger().page, command.trigger().run.as_str()), (None, "npm ci"));
        assert_eq!(command.trigger.page.as_ref(), Some(&block), "kept while the dialog is open");
        let back = Editing { does: PAGE, ..command };
        assert_eq!((back.trigger().page, back.trigger().run.as_str()), (Some(block), ""));
        // Without a block, the page's choice isn't one: a command
        assert_eq!(Editing { does: PAGE, trigger: Trigger { run: String::from("npm ci"), ..Default::default() }, ..Default::default() }.trigger().run, "npm ci");
    }

    /// A trigger edited replaces itself, found by its id, even when the list changed while its dialog was open: it
    /// replaced whichever trigger was at the place it had then.
    #[test]
    fn an_edited_trigger_replaces_itself_though_the_list_changed_meanwhile() {
        let named = |id: &str, name: &str| Trigger { id: id.into(), name: name.into(), run: String::from("a.ps1"), ..Default::default() };
        // Opened on "deps" at 1; a pull put "lint" first since
        let now = vec![named("lint", "Lint"), named("build", "Build"), named("deps", "Packages")];
        let saved = placed(&now, Some(1), named("deps", "Install packages"));
        let names: Vec<&str> = saved.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Lint", "Build", "Install packages"]);
        // Removed meanwhile: kept as a new one; a new one gets an id
        assert_eq!(placed(&now[..2], Some(1), named("deps", "Packages")).len(), 3);
        let added = placed(&now, None, named("", "Build"));
        assert_eq!((added.len(), added[3].id.as_str()), (4, "build-2"));
    }
}
