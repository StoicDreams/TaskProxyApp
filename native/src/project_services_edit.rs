//! The Services page's dialog for adding or editing a service (a child of `project_services.rs`), made of choices:
//! what starts it (a script picked from the project's `.ps1` files, or a command typed), its port chosen from those
//! development servers use (typed only when it's another), its health check chosen by kind, and the services it
//! waits for chosen from the project's others. Saved with `project_services_save`, as `.taskproxy/services.json`.
//! A Docker Compose file's services are its own, never edited here.

use super::{Incoming, ServicesPage};
use crate::pickers::{PORTS, PathPicker, chips, script_ui};
use fabric_ui::Ui;
use crate::layout::DialogForm;
use serde_json::json;
use taskproxy::services::project_services::{Health, SERVICES_FILE, Service, Services};

/// How a service shows it's working, as offered.
pub const HEALTH: [&str; 4] = ["Running (or its port opening)", "An address answers", "A line in its output", "Another port opens"];

/// A service as the dialog edits it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Editing {
    /// Which service it replaces; None for a new one.
    pub at: Option<usize>,
    /// The service as the dialog opened on it (None for a new one): it's found again by its id, or as it was.
    pub was: Option<Service>,
    pub service: Service,
    /// What starts it: a script (0) or a command (1).
    pub does: usize,
    /// Its port: none (""), one of `PORTS`, or another as typed with `other_port`.
    pub port: String,
    pub other_port: bool,
    /// Its health check: an index of `HEALTH`, and a port for the last as typed.
    pub health: usize,
    pub health_port: String,
    /// Why the last save failed, shown above the dialog's buttons (the dialog stays open until its save lands, so a
    /// save that fails keeps what was chosen).
    pub error: Option<String>,
}

/// `services` without `was` (found by its id, or as it was, wherever it is now), and others no longer waiting for it;
/// None when it's gone already.
pub fn without(services: &[Service], was: &Service) -> Option<Vec<Service>> {
    let at = crate::pickers::edited_at(services, Some(was), |s| s.id.as_str())?;
    let mut next = services.to_vec();
    let gone = next.remove(at).id;
    for s in &mut next {
        s.after.retain(|a| *a != gone);
    }
    Some(next)
}

impl Editing {
    /// The dialog on `service`, at `at` in the list (None: a new one).
    pub fn of(at: Option<usize>, service: &Service) -> Editing {
        let does = usize::from(!(service.run.is_empty() || service.run.trim().to_lowercase().ends_with(".ps1")));
        let port = service.port.map(|p| p.to_string()).unwrap_or_default();
        let other_port = service.port.is_some_and(|p| !PORTS.contains(&p));
        let health = if !service.health.url.is_empty() {
            1
        } else if !service.health.line.is_empty() {
            2
        } else if service.health.port.is_some() {
            3
        } else {
            0
        };
        Editing { at, was: at.map(|_| service.clone()), service: service.clone(), does, port, other_port, health, health_port: service.health.port.map(|p| p.to_string()).unwrap_or_default(), error: None }
    }

    /// Where the service it edits is in `services` now (None: a new one, or gone meanwhile).
    pub fn now_at(&self, services: &[Service]) -> Option<usize> {
        crate::pickers::edited_at(services, self.was.as_ref(), |s| s.id.as_str())
    }

    /// `services` with this one saved: in the place of the one it edits, wherever that is now, else added; a new one
    /// given an id first. Err says what's wrong.
    pub fn saved_in(&self, services: &[Service]) -> Result<Vec<Service>, String> {
        let mut s = self.service()?;
        if s.id.is_empty() {
            s.id = id_for(&s.name, services);
        }
        Ok(crate::pickers::put(services, self.now_at(services), s))
    }

    /// The service saved: its port and health as chosen, its command trimmed. Err says what's wrong.
    pub fn service(&self) -> Result<Service, String> {
        let mut s = self.service.clone();
        s.name = s.name.trim().to_string();
        s.run = s.run.trim().to_string();
        let port = |typed: &str| typed.trim().parse::<u16>().ok().filter(|p| *p > 0);
        s.port = if self.port.trim().is_empty() { None } else { Some(port(&self.port).ok_or_else(|| String::from("The port is a number from 1 to 65535."))?) };
        s.health = match self.health {
            1 => Health { url: self.service.health.url.trim().to_string(), ..Health::default() },
            2 => Health { line: self.service.health.line.trim().to_string(), ..Health::default() },
            3 => Health { port: Some(port(&self.health_port).ok_or_else(|| String::from("The health check's port is a number from 1 to 65535."))?), ..Health::default() },
            _ => Health::default(),
        };
        if s.name.is_empty() || s.run.is_empty() {
            return Err(String::from("Give it a name and what starts it to save it."));
        }
        if (self.health == 1 && s.health.url.is_empty()) || (self.health == 2 && s.health.line.is_empty()) {
            return Err(String::from("Say what its health check looks for, or choose another."));
        }
        Ok(s)
    }
}

/// An id for a new service named `name`, not one of `taken`.
pub fn id_for(name: &str, taken: &[Service]) -> String {
    crate::pickers::unique_id(name, "service", |id| taken.iter().any(|t| t.id == id))
}

/// Whether a service is read from the project's Docker Compose file (its own, never saved here).
pub fn from_compose(service: &Service) -> bool {
    service.id.starts_with("compose-")
}

impl ServicesPage {
    /// Opens the dialog on `service` (at `at`; None for a new one).
    pub(super) fn open_editor(&mut self, at: Option<usize>, service: &Service) {
        self.editing = Some(Editing::of(at, service));
        self.script = Some(PathPicker::new(self.app.clone(), self.wake.clone()).files_with(&[".ps1"]));
    }

    /// Saves the project's own services as `services` (the Compose file's left to it).
    fn save(&mut self, services: Vec<Service>) {
        // (Whether the Compose file's are left out is kept as the file has it, as read with the services)
        let own = self.own(services);
        if let Some(next) = self.saves.save(own) {
            self.send_save(next);
        }
    }

    /// The project's own services as saved from `services`, the Compose file's left to it.
    fn own(&self, services: Vec<Service>) -> Services {
        Services { services: services.into_iter().filter(|s| !from_compose(s)).collect(), compose: self.file.and_then(|f| f.compose) }
    }

    /// Sends a save: the services, the hash of the file they were made from, and whether to write over a newer one.
    pub(super) fn send_save(&mut self, (own, base, force): (Services, String, bool)) {
        self.saving = true;
        let project = self.project.clone();
        self.call("project_services_save", json!({ "services": own, "base": base, "force": force }), move |r| Incoming::Saved(project, r.map(|v| v.as_str().unwrap_or_default().to_string())));
    }

    /// A save refused as the services file changed since it was read, by the page's note while no dialog is open:
    /// Reload reads the file again, Save Anyway writes the change over it.
    pub(super) fn conflict_ui(&mut self, ui: &mut Ui) {
        if self.editing.is_some() {
            return;
        }
        match self.saves.ui(ui, SERVICES_FILE) {
            Some(crate::save_conflict::Choice::Reload) => self.read(),
            Some(crate::save_conflict::Choice::SaveAnyway) => {
                if let Some(next) = self.saves.save_anyway() {
                    self.send_save(next);
                }
            }
            None => {}
        }
    }

    /// The dialog, while a service is added or edited: its fields scrolling, Cancel (and Delete Service, asked first,
    /// when editing) at the left and Save Service at the right.
    pub(super) fn editor_ui(&mut self, ui: &mut Ui, services: &[Service]) {
        let Some(mut e) = self.editing.take() else { return };
        let mut script = self.script.take().unwrap_or_else(|| PathPicker::new(self.app.clone(), self.wake.clone()).files_with(&[".ps1"]));
        let editing_at = e.now_at(services);
        let others: Vec<&Service> = services.iter().enumerate().filter(|(i, s)| Some(*i) != editing_at && s.id != e.service.id).map(|(_, s)| s).collect();
        let mut open = true;
        let made = e.service();
        // (A save refused as the file changed since it was read: said here, with Reload and Save Anyway)
        let conflict = self.saves.conflict.is_some();
        let (saving, error) = (self.saving, if conflict { Some(crate::save_conflict::conflict_text(SERVICES_FILE)) } else { e.error.clone() });
        let title = if e.at.is_some() { "Edit Service" } else { "Add Service" };
        let actions = if conflict {
            vec![crate::widgets::Action::icon("Reload", "refresh", "secondary"), crate::widgets::Action::icon("Save Anyway", "save", "danger").enabled(made.is_ok() && !saving)]
        } else {
            vec![crate::widgets::Action::icon("Save Service", "check", "success").enabled(made.is_ok() && !saving)]
        };
        let answer = DialogForm::new(title, &actions)
            .width(720.0)
            .danger(e.at.is_some().then(|| crate::widgets::Action::icon("Delete Service", "trash", "danger")))
            .hint(made.as_ref().err().map(String::as_str))
            .alert(error.as_deref().map(|err| (err, if conflict { "warning" } else { "danger" })))
            .show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Name", &mut e.service.name, "API", false);
                crate::layout::section(ui, "What starts it", None, |_| {});
                if ui.segmented(&mut e.does, &["A script of the project", "A command"]).changed() {
                    e.service.run.clear();
                }
                if e.does == 0 {
                    if script_ui(ui, &mut script, "Choose a Script", &mut e.service.run) && e.service.name.trim().is_empty() {
                        e.service.name = e.service.run.rsplit('/').next().unwrap_or_default().trim_end_matches(".ps1").to_string();
                    }
                } else {
                    crate::widgets::text_field(ui, "Command", &mut e.service.run, "npm run dev", false);
                }
                ui.add_space(crate::layout::ROW_GAP);
                // Its port: none, one development servers use, or another typed
                let mut values: Vec<String> = vec![String::new()];
                values.extend(PORTS.iter().map(u16::to_string));
                values.push(String::from("other"));
                let labels: Vec<String> = values.iter().map(|v| match v.as_str() {
                    "" => String::from("It needs no port"),
                    "other" => String::from("Another port"),
                    p => format!("Port {p}"),
                }).collect();
                let shown: Vec<&str> = labels.iter().map(String::as_str).collect();
                let mut at = if e.other_port { values.len() - 1 } else { values.iter().position(|v| *v == e.port).unwrap_or(0) };
                if ui.combo("Port it listens on", &mut at, &shown).changed() {
                    e.other_port = values[at] == "other";
                    e.port = if e.other_port { String::new() } else { values[at].clone() };
                }
                if e.other_port {
                    crate::widgets::text_field(ui, "Port number", &mut e.port, "7000", false);
                }
                crate::layout::section(ui, "Healthy when", None, |_| {});
                ui.segmented(&mut e.health, &HEALTH);
                match e.health {
                    1 => {
                        if e.service.health.url.trim().is_empty() {
                            let suggested = format!("http://localhost:{}/", if e.port.trim().is_empty() { "8080" } else { e.port.trim() });
                            if crate::widgets::button(ui, &format!("Use {suggested}"), "secondary").clicked() {
                                e.service.health.url = suggested;
                            }
                        }
                        crate::widgets::text_field(ui, "Address", &mut e.service.health.url, "http://localhost:5000/health", false);
                    }
                    2 => {
                        crate::widgets::text_field(ui, "Line in its output", &mut e.service.health.line, "Now listening on", false);
                    }
                    3 => {
                        crate::widgets::text_field(ui, "Health port", &mut e.health_port, "9090", false);
                    }
                    _ => {}
                }
                crate::layout::section(ui, "Waits for", None, |_| {});
                let name_of = |id: &str| services.iter().find(|s| s.id == id).map(|s| s.name.clone()).unwrap_or_else(|| id.to_string());
                if e.service.after.is_empty() {
                    ui.small("Nothing: it starts at once.");
                }
                if let Some(i) = chips(ui, "after", "server", &e.service.after, name_of) {
                    e.service.after.remove(i);
                }
                ui.horizontal_wrapped(|ui| {
                    let offered: Vec<&&Service> = others.iter().filter(|o| !e.service.after.contains(&o.id)).collect();
                    for other in offered {
                        if ui.push_id(("after", other.id.as_str()), |ui| crate::widgets::icon_button(ui, "plus", &format!("After {}", other.name), "secondary")).clicked() {
                            e.service.after.push(other.id.clone());
                        }
                    }
                });
                if others.is_empty() {
                    ui.small("The project has no other services to wait for.");
                }
                ui.add_space(crate::layout::ROW_GAP);
                ui.checkbox(&mut e.service.restart, "Start it again when it stops on its own");
            });
        if answer.alert_closed {
            e.error = None;
        }
        // Delete: the dialog closes, and it's asked first
        if answer.danger {
            self.confirm_delete = e.was.clone();
            return;
        }
        // Reload, asked first: the dialog closes and the file's services are read again, this change lost
        if conflict && answer.pressed == Some(0) {
            self.saves.ask_reload();
        }
        if self.saves.reload_question(ui, SERVICES_FILE) {
            (self.editing, self.script) = (None, None);
            self.read();
            return;
        }
        // (Once: a second press while saving would add a new one twice. The dialog closes once its save lands)
        let anyway = conflict && answer.pressed == Some(1);
        if (anyway || (!conflict && answer.pressed == Some(0))) && !saving && e.service().is_ok() {
            // (A new one keeps the id it's given, so a save pressed again after one that failed makes the same one)
            if e.service.id.is_empty() {
                e.service.id = id_for(e.service.name.trim(), services);
            }
            if let Ok(next) = e.saved_in(services) {
                e.error = None;
                if anyway {
                    // (The dialog's change as it is now, over the file as it is now)
                    let own = self.own(next);
                    if let Some(next) = self.saves.save_anyway_with(own) {
                        self.send_save(next);
                    }
                } else {
                    self.save(next);
                }
            }
        }
        if open && answer.stays_open() {
            self.editing = Some(e);
            self.script = Some(script);
        }
    }

    /// Asks before deleting the service asked to be, from its Edit dialog (others waiting for it no longer do).
    pub(super) fn delete_ui(&mut self, ui: &mut Ui, services: &[Service]) {
        let Some(was) = self.confirm_delete.clone() else { return };
        let mut open = true;
        let name = was.name.clone();
        if let Some(yes) = ui.confirm_dialog(&mut open, "Delete Service", &format!("Delete {name} from the project's services? What starts it is left as it is."), "Delete", "Cancel") {
            if yes && let Some(next) = without(services, &was) {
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
    fn the_dialog_reads_a_service_and_makes_it_again() {
        let s = Service { id: String::from("api"), name: String::from("API"), run: String::from("scripts/api.ps1"), port: Some(5000), health: Health { url: String::from("http://localhost:5000/health"), ..Health::default() }, after: vec![String::from("db")], restart: true, from_compose: false };
        let e = Editing::of(Some(0), &s);
        assert_eq!((e.does, e.other_port, e.health), (0, false, 1));
        assert_eq!(e.service(), Ok(s.clone()));
        let other = Editing::of(None, &Service { run: String::from("npm run dev"), port: Some(7001), health: Health { port: Some(9090), ..Health::default() }, ..Default::default() });
        assert_eq!((other.does, other.other_port, other.health, other.health_port.as_str()), (1, true, 3, "9090"));
        assert!(Editing { port: String::from("70000"), ..e.clone() }.service().is_err());
        assert!(Editing { health: 2, ..e }.service().is_err(), "a line to look for is needed");
        assert_eq!(id_for("API", &[s]), "api-2");
    }

    /// A service edited replaces itself even when the list changed while its dialog was open, never the service now
    /// at the place it had then.
    #[test]
    fn an_edited_service_replaces_itself_though_the_list_changed_meanwhile() {
        let named = |id: &str, name: &str| Service { id: id.into(), name: name.into(), run: String::from("a.ps1"), ..Default::default() };
        let then = [named("api", "API"), named("db", "Database")];
        let mut e = Editing::of(Some(1), &then[1]);
        e.service.name = String::from("Postgres");
        // A pull put "web" first since
        let now = vec![named("web", "Web"), named("api", "API"), named("db", "Database")];
        let names: Vec<String> = e.saved_in(&now).unwrap().into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["Web", "API", "Postgres"]);
        assert_eq!(e.now_at(&now), Some(2));
        // Delete, asked about while a pull put "web" first: the service asked about goes, and nothing waits for it
        let mut web = named("web", "Web");
        web.after = vec![String::from("db")];
        let changed = vec![named("api", "API"), web, named("db", "Database")];
        let kept = without(&changed, &then[1]).unwrap();
        assert_eq!(kept.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["api", "web"]);
        assert!(kept[1].after.is_empty());
        assert_eq!(without(&changed[..2], &then[1]), None, "gone already: nothing deleted");
        // Removed meanwhile: kept as a new one
        assert_eq!(e.saved_in(&now[..2]).unwrap().len(), 3);
    }
}
