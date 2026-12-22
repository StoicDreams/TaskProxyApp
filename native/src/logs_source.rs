//! The Logs page's dialog for adding or editing a log source (a child of `logs.rs`): its name and kind, then where it
//! is, chosen rather than typed. A file or folder is picked from the project's folders (`pickers::PathPicker`, what
//! git ignores included, since logs usually are), a typed path left only for one outside the project; a folder's
//! files followed are chosen from the names and patterns of the files in it; a server over SSH from the project's
//! saved servers (`servers_list`); a plugin's log from the logs its plugins read; its format from the formats there
//! are. A `DialogForm`: Cancel and Delete Source (asked first) at the left, Save Source at the right, below the fields,
//! which scroll.

use super::{Incoming, Logs};
use crate::pickers::{Ask, PathPicker, chip};
use fabric_ui::Ui;
use crate::layout::DialogForm;
use serde_json::{Value, json};
use taskproxy::services::logs::{LogSettings, LogSource, SourceKind};

/// What the dialog has found to choose from.
pub struct Form {
    file: PathPicker,
    folder: PathPicker,
    servers: Ask,
    /// The files in the folder chosen, by its path.
    names: Ask,
    /// The SSH port as typed (None: as the source has it), kept while it isn't a port so it isn't blanked under the
    /// typing (2026-12-09: it was made again each frame from the port read, so `2222x` emptied the field and the
    /// source quietly fell back to SSH's default port).
    port: Option<String>,
}

/// The port typed, read: None for none typed (SSH's own), Err when it isn't a port.
fn port_of(typed: &str) -> Result<Option<u16>, ()> {
    match typed.trim() {
        "" => Ok(None),
        typed => typed.parse::<u16>().ok().filter(|p| *p > 0).map(Some).ok_or(()),
    }
}

const PORT_HINT: &str = "Port must be 1-65535.";

/// What the dialog was answered.
pub(super) enum Reply {
    Servers(Result<Value, String>),
    Names(String, Result<Value, String>),
}

/// The names a folder's files can be followed by: a pattern for each extension (`*.log`), every file (`*`), then each
/// file's own name.
pub fn name_choices(files: &[String]) -> Vec<String> {
    let mut patterns: Vec<String> = files.iter().filter_map(|f| f.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).map(|(_, ext)| format!("*.{}", ext.to_lowercase()))).collect();
    patterns.sort();
    patterns.dedup();
    patterns.push(String::from("*"));
    patterns.extend(files.iter().cloned());
    patterns
}

/// A name for a source from where it is: its file's or folder's name.
fn name_from(path: &str) -> String {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_string()
}

impl Form {
    pub fn new(logs: &Logs) -> Form {
        Form { file: PathPicker::new(logs.app.clone(), logs.wake.clone()).with_ignored(), folder: PathPicker::new(logs.app.clone(), logs.wake.clone()).folders_only().with_ignored(), servers: Ask::default(), names: Ask::default(), port: None }
    }

    pub(super) fn receive(&mut self, reply: Reply) {
        match reply {
            Reply::Servers(r) => self.servers.answer(String::new(), r),
            Reply::Names(folder, r) => self.names.answer(folder, r),
        }
    }
}

/// A path of the project's (not from ~ or whole), which the pickers can show.
fn in_project(path: &str) -> bool {
    taskproxy::services::project_paths::inside(path)
}

impl Logs {
    /// Opens the dialog on `source` (at `at` in the list; None for a new one).
    pub(super) fn start_source(&mut self, at: Option<usize>, source: LogSource) {
        self.form = Some(Form::new(self));
        self.editing = Some((at, source));
    }

    /// Asks for what the dialog shows that's changed since.
    fn ask_source(&self, form: &mut Form, source: &LogSource) {
        if source.kind == SourceKind::Ssh && form.servers.start("") {
            self.call("servers_list", json!({}), |r| Incoming::Source(Reply::Servers(r)));
        }
        let folder = source.path.trim().trim_end_matches('/').to_string();
        if source.kind == SourceKind::Folder && in_project(&folder) && form.names.start(&folder) {
            let query = json!({ "dir": folder.clone(), "folders": false, "ignored": true, "limit": 200 });
            self.call("project_paths", json!({ "query": query }), move |r| Incoming::Source(Reply::Names(folder, r)));
        }
    }

    /// The dialog, while a source is added or edited.
    pub(super) fn editor_ui(&mut self, ui: &mut Ui, settings: &LogSettings) {
        let Some((at, mut source)) = self.editing.clone() else { return };
        let mut form = self.form.take().unwrap_or_else(|| Form::new(self));
        self.ask_source(&mut form, &source);
        let editing = at.is_some();
        let port_ok = source.kind != SourceKind::Ssh || form.port.as_deref().is_none_or(|typed| port_of(typed).is_ok());
        let placed = !source.name.trim().is_empty() && (!source.path.trim().is_empty() || source.kind == SourceKind::Plugin);
        let ready = placed && port_ok;
        let hint = if !placed { Some("Give it a name and choose where it is to save it.") } else if !port_ok { Some(PORT_HINT) } else { None };
        let mut open = true;
        let answer = DialogForm::new(if editing { "Edit Log Source" } else { "Add Log Source" }, &[crate::widgets::Action::icon("Save Source", "check", "success").enabled(ready)])
            .width(720.0)
            .danger(editing.then(|| crate::widgets::Action::icon("Delete Source", "trash", "danger")))
            .hint(hint)
            .show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Name", &mut source.name, "App", false);
                let mut kind = match source.kind {
                    SourceKind::File => 0,
                    SourceKind::Folder => 1,
                    SourceKind::Ssh => 2,
                    SourceKind::Plugin => 3,
                };
                if ui.segmented(&mut kind, &["A file", "A folder's newest file", "A file on a server (SSH)", "From a plugin"]).changed() {
                    source.kind = [SourceKind::File, SourceKind::Folder, SourceKind::Ssh, SourceKind::Plugin][kind];
                    source.path.clear();
                }
                ui.add_space(crate::layout::SECTION_GAP);
                match source.kind {
                    SourceKind::File => self.place_ui(ui, &mut form, &mut source, false),
                    SourceKind::Folder => {
                        self.place_ui(ui, &mut form, &mut source, true);
                        Self::names_ui(ui, &form, &mut source);
                    }
                    SourceKind::Ssh => Self::ssh_ui(ui, &mut form, &mut source),
                    SourceKind::Plugin => self.plugin_ui(ui, &mut source),
                }
                ui.add_space(crate::layout::SECTION_GAP);
                self.format_ui(ui, &mut source);
            });
        let (save, cancel, delete) = (answer.pressed == Some(0) && ready, answer.cancelled, answer.danger);
        if delete {
            self.confirm_delete = at.map(|_| source.clone());
        }
        if save {
            self.save(with_source(settings, at.is_some(), source.clone()));
        }
        if open && !cancel {
            self.editing = Some((at, source));
            self.form = Some(form);
        } else {
            self.editing = None;
            self.form = None;
        }
        self.delete_source_ui(ui, settings);
    }

    /// Where a file or folder source is: chosen from the project's folders, or typed when it's outside them.
    fn place_ui(&mut self, ui: &mut Ui, form: &mut Form, source: &mut LogSource, folder: bool) {
        crate::widgets::strong(ui, if folder { "Folder" } else { "File" });
        if !source.path.trim().is_empty() && chip(ui, if folder { "folder" } else { "file" }, source.path.trim()) {
            source.path.clear();
        }
        let picker = if folder { &mut form.folder } else { &mut form.file };
        let label = if folder { "Choose a Log Folder" } else { "Choose a Log File" };
        if let Some(picked) = picker.ui(ui, label, std::slice::from_ref(&source.path)).pop() {
            if source.name.trim().is_empty() {
                source.name = name_from(&picked.path);
            }
            source.path = picked.path;
        }
        ui.small("Outside the project? Type its path, from ~ or whole:");
        crate::widgets::text_field(ui, if folder { "Folder" } else { "Path" }, &mut source.path, if folder { "~/logs" } else { "/var/log/app.log" }, false);
    }

    /// Which of a folder's files are followed (the newest of them): its files' names and patterns to choose from.
    fn names_ui(ui: &mut Ui, form: &Form, source: &mut LogSource) {
        ui.add_space(crate::layout::SECTION_GAP);
        crate::widgets::strong(ui, "Files followed, by name");
        let folder = source.path.trim().trim_end_matches('/').to_string();
        if let Some(Ok(listed)) = form.names.of(&folder) {
            let files: Vec<String> = listed.as_array().into_iter().flatten().filter(|p| p["folder"] != true).filter_map(|p| p["name"].as_str()).map(String::from).collect();
            if files.is_empty() {
                ui.small("The folder has no files yet: choose a pattern its logs will match, or type one.");
            }
            let choices = name_choices(&files);
            ui.horizontal_wrapped(|ui| {
                for choice in choices.iter().take(16) {
                    let on = source.pattern.trim() == choice || (source.pattern.trim().is_empty() && choice == "*");
                    if ui.push_id(("name", choice.as_str()), |ui| ui.selectable(on, choice)).clicked() {
                        source.pattern = if choice == "*" { String::new() } else { choice.clone() };
                    }
                }
            });
        } else if !folder.is_empty() && in_project(&folder) {
            ui.small("Reading the folder's files…");
        }
        crate::widgets::text_field(ui, "Pattern", &mut source.pattern, "*.log", false);
    }

    /// A server over SSH: one of the project's saved servers, or one typed.
    fn ssh_ui(ui: &mut Ui, form: &mut Form, source: &mut LogSource) {
        crate::widgets::strong(ui, "Server");
        match form.servers.of("") {
            None => {
                ui.small("Reading the project's servers…");
            }
            Some(Err(err)) => {
                ui.small(&err.clone());
            }
            Some(Ok(got)) => {
                let servers: Vec<Value> = got["servers"].as_array().cloned().unwrap_or_default();
                if servers.is_empty() {
                    ui.small("No servers are saved for the project: add them on the Servers page, or type one below.");
                } else {
                    let names: Vec<String> = servers.iter().map(|s| format!("{} ({})", s["name"].as_str().unwrap_or_default(), s["host"].as_str().unwrap_or_default())).collect();
                    let names: Vec<&str> = names.iter().map(String::as_str).collect();
                    let mut at = servers.iter().position(|s| s["host"] == source.host.as_str() && s["user"] == source.user.as_str()).unwrap_or(usize::MAX);
                    if ui.combo("Saved server", &mut at, &names).changed()
                        && let Some(s) = servers.get(at)
                    {
                        source.host = s["host"].as_str().unwrap_or_default().to_string();
                        source.user = s["user"].as_str().unwrap_or_default().to_string();
                        source.port = s["port"].as_u64().and_then(|p| u16::try_from(p).ok());
                        form.port = None;
                        source.key = s["key"].as_str().unwrap_or_default().to_string();
                    }
                }
            }
        }
        crate::widgets::text_field(ui, "Host", &mut source.host, "logs.example.com", false);
        crate::widgets::text_field(ui, "User", &mut source.user, "Your SSH settings'", false);
        let mut port = form.port.clone().unwrap_or_else(|| source.port.map(|p| p.to_string()).unwrap_or_default());
        if crate::widgets::text_field(ui, "Port", &mut port, "22", false).changed() {
            if let Ok(read) = port_of(&port) {
                source.port = read;
            }
            form.port = Some(port.clone());
        }
        crate::widgets::text_field(ui, "Path on the server", &mut source.path, "/var/log/app.log", false);
        crate::widgets::text_field(ui, "Key file", &mut source.key, "Your SSH agent and settings", false);
        ui.small("{VARIABLES} in the key file are filled from the project's values. SSH signs in with a key or your agent: it never asks for a password here.");
    }

    /// A log a plugin of the project reads from its service.
    fn plugin_ui(&mut self, ui: &mut Ui, source: &mut LogSource) {
        // (The logs set-up plugins read from their services, asked for once for each project opened)
        if self.plugin_sources.is_none() {
            self.plugin_sources = Some(Ok(Vec::new()));
            let project = self.project.clone();
            self.call("logs_plugin_sources", json!({}), move |r| Incoming::PluginSources(project, r));
        }
        let listed: Vec<Value> = match &self.plugin_sources {
            Some(Ok(list)) => list.clone(),
            Some(Err(err)) => {
                ui.wrapped_label(&format!("The plugins' logs couldn't be listed: {err}"));
                Vec::new()
            }
            None => Vec::new(),
        };
        for failed in listed.iter().filter(|s| s.get("error").is_some()) {
            ui.weak(&format!("{}: {}", failed["pluginName"].as_str().unwrap_or_default(), failed["error"].as_str().unwrap_or_default()));
        }
        let choices: Vec<&Value> = listed.iter().filter(|s| s.get("error").is_none()).collect();
        if choices.is_empty() {
            ui.wrapped_label("No plugin set up in this project reads logs from its service. Plugins that do list theirs here.");
        } else {
            let names: Vec<String> = choices.iter().map(|s| format!("{}: {}", s["pluginName"].as_str().unwrap_or_default(), s["name"].as_str().unwrap_or_default())).collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let mut chosen = choices.iter().position(|s| s["plugin"] == source.plugin.as_str() && s["id"] == source.path.as_str()).unwrap_or(usize::MAX);
            if chosen == usize::MAX {
                chosen = 0;
                source.plugin = choices[0]["plugin"].as_str().unwrap_or_default().to_string();
                source.path = choices[0]["id"].as_str().unwrap_or_default().to_string();
            }
            if ui.combo("Log", &mut chosen, &names).changed() {
                source.plugin = choices[chosen]["plugin"].as_str().unwrap_or_default().to_string();
                source.path = choices[chosen]["id"].as_str().unwrap_or_default().to_string();
            }
        }
        ui.small("Read through the plugin, from its service, every few seconds while followed or indexed, once the project is trusted.");
    }

    /// Asks before deleting the source asked to be.
    fn delete_source_ui(&mut self, ui: &mut Ui, settings: &LogSettings) {
        let Some(was) = self.confirm_delete.clone() else { return };
        let mut open = true;
        let name = settings.sources.iter().find(|s| s.id == was.id).map_or(was.name.clone(), |s| s.name.clone());
        if let Some(yes) = ui.confirm_dialog(&mut open, "Delete Log Source", &format!("Delete {name} from the project's log sources? Its log itself is left as it is."), "Delete", "Cancel") {
            // (Gone meanwhile: nothing to delete)
            if let Some(next) = without_source(settings, &was).filter(|_| yes) {
                self.save(next);
            }
            self.confirm_delete = None;
        } else if !open {
            self.confirm_delete = None;
        }
    }
}

/// The settings with `source` saved: in the place of the source with its id (its id never changes in the dialog,
/// and the list may have changed while it was open), else added.
fn with_source(settings: &LogSettings, editing: bool, source: LogSource) -> LogSettings {
    let mut next = settings.clone();
    match next.sources.iter().position(|s| editing && s.id == source.id) {
        Some(at) => next.sources[at] = source,
        None => next.sources.push(source),
    }
    next
}

/// The settings without the source `was`, found by its id; None when it's gone meanwhile, so nothing else is deleted.
fn without_source(settings: &LogSettings, was: &LogSource) -> Option<LogSettings> {
    let at = settings.sources.iter().position(|s| s.id == was.id)?;
    let mut next = settings.clone();
    next.sources.remove(at);
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Delete and Save went by the place the source had when its dialog opened, so a list changed meanwhile (a pull,
    /// another screen) had another source deleted or written over.
    #[test]
    fn a_source_is_saved_and_deleted_by_its_id_though_the_list_changed_meanwhile() {
        let named = |id: &str, name: &str| LogSource { id: id.into(), name: name.into(), path: String::from("app.log"), ..Default::default() };
        let now = LogSettings { sources: vec![named("web", "Web"), named("api", "Api")], ..Default::default() };
        let left = without_source(&now, &named("api", "Api (renamed)")).unwrap();
        assert_eq!(left.sources.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["web"]);
        assert!(without_source(&LogSettings { sources: vec![named("web", "Web")], ..Default::default() }, &named("api", "Api")).is_none(), "gone meanwhile: nothing deleted");
        let saved = with_source(&now, true, named("api", "Api 2"));
        assert_eq!(saved.sources.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Web", "Api 2"]);
        assert_eq!(with_source(&now, false, named("db", "Db")).sources.len(), 3);
    }

    /// A port typed that isn't one stays as typed, says why, and keeps the source from being saved, instead of the
    /// field emptying and the source falling back to SSH's default port (2026-12-09).
    #[test]
    fn a_port_that_isnt_one_stays_typed_and_keeps_save_off() {
        use fabric_ui::{Harness, Role};
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let logs = std::rc::Rc::new(std::cell::RefCell::new(Logs::new(app, std::sync::Arc::new(|| {}))));
        let source = LogSource { id: String::from("web"), name: String::from("Web"), kind: SourceKind::Ssh, host: String::from("logs.example.com"), path: String::from("/var/log/app.log"), ..Default::default() };
        logs.borrow_mut().start_source(None, source);
        let drawn = logs.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().editor_ui(ui, &LogSettings::default()));
        h.set_size(fabric_ui::vec2(1000.0, 900.0)).step();
        h.pass_time(1.0).step();
        let port = |logs: &Logs| logs.editing.as_ref().and_then(|(_, s)| s.port);
        h.focus(Role::TextInput, "Port");
        h.type_text("2222");
        h.step();
        assert_eq!(port(&logs.borrow()), Some(2222));
        assert!(!h.get(Role::Button, "Save Source").disabled);
        for (typed, field) in [("x", "2222x"), ("", "2222x")] {
            h.type_text(typed);
            h.step();
            assert_eq!(h.get(Role::TextInput, "Port").value.as_deref(), Some(field), "kept as typed");
            assert!(h.get(Role::Button, "Save Source").disabled, "not saved with a port that isn't one");
            h.get_label(PORT_HINT);
        }
        // Too large isn't one either; a port again is
        h.press(fabric_ui::Key::Backspace);
        h.type_text("0");
        h.step();
        assert_eq!(h.get(Role::TextInput, "Port").value.as_deref(), Some("22220"));
        assert_eq!(port(&logs.borrow()), Some(22220));
        h.type_text("0");
        h.step();
        assert!(h.get(Role::Button, "Save Source").disabled, "70000 and up isn't a port");
        h.press(fabric_ui::Key::Backspace);
        h.step();
        assert!(!h.get(Role::Button, "Save Source").disabled);
        assert_eq!(port(&logs.borrow()), Some(22220));
    }

    #[test]
    fn a_folders_files_are_offered_by_their_patterns_then_their_names() {
        let files = [String::from("app-1.log"), String::from("app-2.LOG"), String::from("audit.json"), String::from("README")];
        assert_eq!(name_choices(&files), ["*.json", "*.log", "*", "app-1.log", "app-2.LOG", "audit.json", "README"]);
        assert_eq!(name_choices(&[]), ["*"]);
        assert_eq!(name_from("logs/web/"), "web");
    }
}
