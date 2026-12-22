//! The native Variables tool (the Hybrid Native UI Plan's Phase 3), as the web one (`wc/var-manager.js`) has it:
//! which scopes are used (`app-env-page-enabled`, `app-env-project-enabled`, `app-env-global-enabled`), and the
//! Page, Project and Global variables with their values, shown hidden until edited. Project values belong to the
//! project's environment chosen (`_environments`, `_activeEnvironment` in its data), which can be added, renamed
//! and deleted. Page variables are the page's own, which the webview reports (`UiMessage::PageVariables`) and sets.
//! Project and global variables each have a Sync switch, and their scope one for all of them (`sync.rs`).

#[path = "variables_env_files.rs"]
mod env_files;

use fabric_ui::{Ui, Variant};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// The global keys never listed: the app's own, as the services tell them (2026-12-19: `session-` keys were listed as
/// global variables).
fn hidden_global(key: &str) -> bool {
    taskproxy::services::secrets::is_app_key(key)
}

/// The short label of a project variable's Environment variable checkbox (its name and tooltip say the rest).
const ENV_LABEL: &str = "Env";
/// A row's name column: as wide as a share of the room, within these.
const KEY_MIN: f32 = 60.0;
const KEY_MAX: f32 = 220.0;
/// The narrowest a row's value is before its buttons go under it.
const VALUE_MIN: f32 = 120.0;

/// Tokens, never copied into an environment.
const PAT_KEYS: [&str; 2] = ["git_pat", "github_pat"];

/// A value shown hidden: its first and last three characters, when it's longer than six.
pub fn masked(value: &str) -> String {
    taskproxy::services::secrets::secret_hint(value).unwrap_or_else(|| value.to_string())
}

/// A definition's key (`key|type|default`).
pub fn key_of(definition: &str) -> &str {
    definition.split('|').next().unwrap_or_default()
}

/// A definition's default value.
pub fn default_of(definition: &str) -> &str {
    definition.splitn(3, '|').nth(2).unwrap_or_default()
}

/// Definitions sorted as the web one sorts them: by key, ignoring case.
pub fn sorted(mut list: Vec<String>) -> Vec<String> {
    list.sort_by_key(|d| d.to_lowercase());
    list
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Page,
    Project,
    Global,
}

/// What's being asked about first.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Clear(Scope, String),
    Delete(Scope, String),
}

pub struct Variables {
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Result<String, String>>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub scope: Scope,
    /// The project the scope tab was read back for (each project keeps the tab last shown, `_varScope`).
    scope_for: String,
    /// The page's variables and their values, as the webview last said them.
    pub page: Vec<(String, String)>,
    /// Page variables set, for a native page to keep (the shell hands them over).
    pub page_sets: Vec<(String, String)>,
    pub new_project_key: String,
    pub new_global_key: String,
    /// The variable being edited, shown as it is rather than hidden, and its text.
    pub editing: Option<(Scope, String, String)>,
    pub ask: Option<Ask>,
    /// Manage Environments' dialog is open.
    pub managing: bool,
    /// Add Variable's dialog is open.
    pub adding: bool,
    /// Deleting an environment, asked first.
    pub confirm_env_delete: Option<String>,
    pub new_env: String,
    /// Environments being renamed: their new names, by their names now.
    pub renames: Map<String, Value>,
    pub note: Option<(String, Variant)>,
    /// Which variables sync with your other computers (`sync.rs`).
    pub sync: crate::sync::SyncView,
    /// Manage's `.env` files and comparison.
    pub env_files: env_files::EnvFiles,
    /// Changes sent and not yet landed, read in place of the data they change (2026-12-10: a change made before the
    /// one before it landed was built from the data without it, and its whole `_environments` or definitions put the
    /// earlier change back).
    chosen: crate::settings::Chosen,
    /// The open project's variables passed to its programs as environment variables (`get_env_variables`), by the
    /// project's id, as changed here until each change lands.
    env_marked: Arc<Mutex<EnvMarked>>,
    /// Why marking a variable didn't save, shown by its row: the variable and why.
    pub env_note: Option<(String, String)>,
}

/// The names marked as environment variables, for the project `for_project`, and the changes sent and not yet landed.
#[derive(Default)]
struct EnvMarked {
    for_project: String,
    names: Vec<String>,
    asked: bool,
    sending: usize,
    failed: Option<(String, String)>,
}

/// What `Chosen` calls the definitions of variables, beside the values' own keys.
const DEFINITIONS: &str = "\u{0}variables";

/// How a project's value (or its definitions, `DEFINITIONS`) is named in `chosen`.
fn project_key(id: &str, key: &str) -> String {
    format!("{id}\u{0}{key}")
}

/// How app data's value (or the global definitions) is named in `chosen`.
fn app_key(key: &str) -> String {
    format!("\u{0}app\u{0}{key}")
}

/// A patch's changes (`set`, `remove`, and `fields.variables` as `DEFINITIONS`), each named by `name`.
fn patch_changes(patch: &Value, name: impl Fn(&str) -> String) -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = patch["set"].as_object().into_iter().flatten().map(|(k, v)| (name(k), v.clone())).collect();
    out.extend(patch["remove"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|k| (name(k), Value::Null)));
    if let Some(definitions) = patch["fields"].get("variables") {
        out.push((name(DEFINITIONS), definitions.clone()));
    }
    out
}

impl Variables {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Variables {
        let sync = crate::sync::SyncView::new(app.clone(), wake.clone());
        Variables {
            app,
            inbox: Arc::default(),
            wake,
            scope: Scope::Project,
            scope_for: String::new(),
            page: Vec::new(),
            page_sets: Vec::new(),
            new_project_key: String::new(),
            new_global_key: String::new(),
            editing: None,
            ask: None,
            managing: false,
            adding: false,
            confirm_env_delete: None,
            env_files: env_files::EnvFiles::default(),
            chosen: crate::settings::Chosen::default(),
            env_marked: Arc::default(),
            env_note: None,
            new_env: String::new(),
            renames: Map::new(),
            note: None,
            sync,
        }
    }

    fn call(&self, name: &str, args: Value, done: Option<String>) {
        self.send(name, args, done, None);
    }

    /// Runs command `name`, saying `done` when it worked; `send` is the changes it carries, shown until it lands.
    fn send(&self, name: &str, args: Value, done: Option<String>, send: Option<u64>) {
        let (app, inbox, wake, name, chosen) = (
            self.app.clone(),
            self.inbox.clone(),
            self.wake.clone(),
            name.to_string(),
            self.chosen.clone(),
        );
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => {
                    taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await
                }
                Err(err) => Err(err),
            };
            if let Some(send) = send {
                chosen.landed(send, result.as_ref().map(|_| ()).map_err(Clone::clone));
            }
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(result.map(|_| done.unwrap_or_default()));
            }
            wake();
        });
    }

    fn patch_app(&self, patch: Value, done: Option<String>) {
        let send = self.chosen.sent(patch_changes(&patch, app_key));
        self.send(
            "patch_app_data",
            json!({ "patch": patch, "screen": "native-variables" }),
            done,
            Some(send),
        );
    }

    fn patch_project(&self, patch: Value, done: Option<String>) {
        let Some((id, _)) = self.project_definitions() else {
            return;
        };
        let send = self.chosen.sent(patch_changes(&patch, |key| project_key(&id, key)));
        self.send(
            "patch_project_data",
            json!({ "id": id, "patch": patch, "screen": "native-variables" }),
            done,
            Some(send),
        );
    }

    /// The open project's value `key`: as changed here until the change lands, then as kept.
    fn data(&self, key: &str) -> Value {
        let Some((id, kept)) = taskproxy::shell_view::project_value(&self.app, key) else {
            return Value::Null;
        };
        self.chosen.get(&project_key(&id, key)).unwrap_or(kept)
    }

    /// The open project's variables passed to its programs as environment variables: as marked here until the change
    /// lands, then as Project.json keeps them (asked for once per project, off the window's thread).
    pub fn marked_names(&mut self) -> Vec<String> {
        let Some((id, _)) = self.project_definitions() else {
            return Vec::new();
        };
        let ask = {
            let Ok(mut marked) = self.env_marked.lock() else { return Vec::new() };
            if let Some(failed) = marked.failed.take() {
                self.env_note = Some(failed);
            }
            if marked.for_project != id {
                *marked = EnvMarked { for_project: id.clone(), ..EnvMarked::default() };
            }
            let ask = !marked.asked;
            marked.asked = true;
            if !ask {
                return marked.names.clone();
            }
            ask
        };
        if ask {
            self.env_call("get_env_variables", json!({}), &id, None);
        }
        Vec::new()
    }

    /// Marks (`on`) or unmarks the open project's variable `key` to be passed to its programs, shown at once.
    pub fn mark_env(&mut self, key: &str, on: bool) {
        let Some((id, _)) = self.project_definitions() else {
            return;
        };
        if let Ok(mut marked) = self.env_marked.lock() {
            marked.names.retain(|name| name != key);
            if on {
                marked.names.push(key.to_string());
            }
            marked.sending += 1;
        }
        self.env_note = None;
        self.env_call("set_env_variable", json!({ "name": key, "on": on }), &id, Some(key.to_string()));
    }

    /// Runs `name`, whose answer is the project's marked names, kept once the last change sent has landed (`key`: the
    /// variable a change was for, to say why it failed by its row).
    fn env_call(&self, name: &str, args: Value, project: &str, key: Option<String>) {
        let (app, marked, wake, name, project) = (self.app.clone(), self.env_marked.clone(), self.wake.clone(), name.to_string(), project.to_string());
        crate::ui::spawn_command(app.turns(), true, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut marked) = marked.lock()
                && marked.for_project == project
            {
                if key.is_some() {
                    marked.sending = marked.sending.saturating_sub(1);
                }
                match result {
                    Ok(names) if marked.sending == 0 => marked.names = serde_json::from_value(names).unwrap_or_default(),
                    Ok(_) => {}
                    Err(err) => {
                        // (Read again, so what's shown is what's kept)
                        marked.asked = false;
                        if let Some(key) = key {
                            marked.failed = Some((key, err));
                        }
                    }
                }
            }
            wake();
        });
    }

    /// The open project's id and its variables' definitions, as changed here until the change lands.
    fn project_definitions(&self) -> Option<(String, Vec<String>)> {
        let (id, kept) = taskproxy::shell_view::project_variables(&self.app)?;
        let chosen = self.chosen.get(&project_key(&id, DEFINITIONS)).and_then(|v| serde_json::from_value(v).ok());
        Some((id, chosen.unwrap_or(kept)))
    }

    /// The global variables' definitions, as changed here until the change lands.
    fn global_definitions(&self) -> Vec<String> {
        self.chosen.get(&app_key(DEFINITIONS)).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_else(|| taskproxy::shell_view::app_variables(&self.app))
    }

    /// App data's value `key`, as changed here until the change lands.
    fn global_value(&self, key: &str) -> Value {
        self.chosen.or(&app_key(key), || taskproxy::shell_view::app_value(&self.app, key))
    }

    /// The project's environments, at least one, and the one chosen.
    pub fn environments(&self) -> (Vec<Value>, String) {
        let mut list = self
            .data("_environments")
            .as_array()
            .cloned()
            .unwrap_or_default();
        if list.is_empty() {
            list.push(json!({ "name": "dev", "variables": {} }));
        }
        let names: Vec<&str> = list.iter().filter_map(|e| e["name"].as_str()).collect();
        let active = self
            .data("_activeEnvironment")
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| String::from("dev"));
        let active = if names.contains(&active.as_str()) {
            active
        } else {
            names.first().copied().unwrap_or("dev").to_string()
        };
        (list, active)
    }

    /// Each project variable's key and value: the environment's, else the project's, else its default.
    pub fn project_rows(&self) -> Vec<(String, String)> {
        let Some((_, definitions)) = self.project_definitions() else {
            return Vec::new();
        };
        let (environments, active) = self.environments();
        let env = environments
            .iter()
            .find(|e| e["name"] == active.as_str())
            .cloned()
            .unwrap_or(Value::Null);
        sorted(definitions)
            .iter()
            .map(|d| {
                let key = key_of(d).to_string();
                let value = env["variables"][key.as_str()]
                    .as_str()
                    .map(String::from)
                    .or_else(|| {
                        self.data(&key)
                            .as_str()
                            .filter(|v| !v.is_empty())
                            .map(String::from)
                    })
                    .unwrap_or_else(|| default_of(d).to_string());
                (key, value)
            })
            .collect()
    }

    /// Each global variable's key and value, the app's own left out.
    pub fn global_rows(&self) -> Vec<(String, String)> {
        sorted(self.global_definitions())
            .iter()
            .filter(|d| !hidden_global(key_of(d)))
            .map(|d| {
                let key = key_of(d).to_string();
                let value = self.global_value(&key)
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .map(String::from)
                    .unwrap_or_else(|| default_of(d).to_string());
                (key, value)
            })
            .collect()
    }

    /// Sets a variable's value in its scope: a global one defined as a secret when it has no definition, a project
    /// one in its environment too, and a page one in the page.
    pub fn set(&mut self, scope: Scope, key: &str, value: &str) {
        match scope {
            Scope::Global => {
                let mut patch = json!({ "set": { key: value } });
                let mut definitions = self.global_definitions();
                if !definitions.iter().any(|d| key_of(d) == key) {
                    definitions.push(format!("{key}|secret|"));
                    patch["fields"] = json!({ "variables": sorted(definitions) });
                }
                self.patch_app(patch, None);
            }
            Scope::Project => {
                let (mut environments, active) = self.environments();
                for env in environments
                    .iter_mut()
                    .filter(|e| e["name"] == active.as_str())
                {
                    if !env["variables"].is_object() {
                        env["variables"] = json!({});
                    }
                    env["variables"][key] = Value::String(value.to_string());
                }
                self.patch_project(json!({ "set": { key: value, "_environments": environments, "_activeEnvironment": active } }), None);
            }
            Scope::Page => {
                self.page_sets.push((key.to_string(), value.to_string()));
                if let Some(row) = self.page.iter_mut().find(|(k, _)| k == key) {
                    row.1 = value.to_string();
                }
            }
        }
    }

    /// Adds a variable to a scope's definitions, as text, unless it's there already.
    pub fn add(&mut self, scope: Scope, key: &str) {
        let key = key.trim();
        if key.is_empty() {
            return;
        }
        match scope {
            Scope::Project => {
                let Some((_, mut definitions)) =
                    self.project_definitions()
                else {
                    return;
                };
                if definitions.iter().any(|d| key_of(d) == key) {
                    self.note = Some((
                        String::from("Project variable already exists"),
                        Variant::Warning,
                    ));
                    return;
                }
                definitions.push(format!("{key}|text|"));
                self.patch_project(
                    json!({ "fields": { "variables": sorted(definitions) } }),
                    None,
                );
                self.new_project_key.clear();
            }
            Scope::Global => {
                let mut definitions = self.global_definitions();
                if definitions.iter().any(|d| key_of(d) == key) {
                    self.note = Some((
                        String::from("Global variable already exists"),
                        Variant::Warning,
                    ));
                    return;
                }
                definitions.push(format!("{key}|text|"));
                self.patch_app(
                    json!({ "fields": { "variables": sorted(definitions) } }),
                    None,
                );
                self.new_global_key.clear();
            }
            Scope::Page => {}
        }
    }

    /// A page variable's value copied to the project's or the global variables.
    pub fn copy_to(&mut self, to: Scope, key: &str, value: &str) {
        if to == Scope::Project {
            let Some((_, mut definitions)) = self.project_definitions()
            else {
                return;
            };
            if !definitions.iter().any(|d| key_of(d) == key) {
                definitions.push(format!("{key}|text|"));
                self.patch_project(
                    json!({ "fields": { "variables": sorted(definitions) } }),
                    None,
                );
            }
            self.set(Scope::Project, key, value);
            self.note = Some((
                format!("Copied {key} to the project's variables."),
                Variant::Success,
            ));
        } else {
            let mut definitions = self.global_definitions();
            let mut patch = json!({ "set": { key: value } });
            if !definitions.iter().any(|d| key_of(d) == key) {
                definitions.push(format!("{key}|text|"));
                patch["fields"] = json!({ "variables": sorted(definitions) });
            }
            self.patch_app(patch, None);
            self.note = Some((
                format!("Copied {key} to the global variables."),
                Variant::Success,
            ));
        }
    }

    /// Deletes a variable: its definition and value, and in every environment of the project.
    pub fn delete(&mut self, scope: Scope, key: &str) {
        match scope {
            Scope::Project => {
                let Some((_, definitions)) = self.project_definitions()
                else {
                    return;
                };
                let definitions: Vec<String> = definitions
                    .into_iter()
                    .filter(|d| key_of(d) != key)
                    .collect();
                let (mut environments, _) = self.environments();
                for env in &mut environments {
                    if let Some(vars) = env["variables"].as_object_mut() {
                        vars.remove(key);
                    }
                }
                self.patch_project(
                    json!({ "remove": [key], "set": { "_environments": environments }, "fields": { "variables": definitions } }),
                    None,
                );
            }
            Scope::Global => {
                let definitions: Vec<String> = self.global_definitions()
                    .into_iter()
                    .filter(|d| key_of(d) != key)
                    .collect();
                self.patch_app(
                    json!({ "remove": [key], "fields": { "variables": definitions } }),
                    None,
                );
            }
            Scope::Page => {}
        }
    }

    /// Chooses another environment: the project's values now kept in the one left, and the new one's loaded.
    pub fn choose_environment(&mut self, name: &str) {
        let (environments, active) = self.environments();
        if name == active {
            return;
        }
        if let Some(patch) = self.switch_patch(environments, Some(&active), name) {
            self.patch_project(patch, None);
        }
    }

    /// The patch making `name` the environment chosen among `environments`: the project's values now kept in
    /// `leaving` (none when it's gone), and `name`'s loaded, all at once.
    fn switch_patch(&self, mut environments: Vec<Value>, leaving: Option<&str>, name: &str) -> Option<Value> {
        let (_, definitions) = self.project_definitions()?;
        let keys: Vec<String> = definitions
            .iter()
            .map(|d| key_of(d).to_string())
            .filter(|k| !PAT_KEYS.contains(&k.as_str()))
            .collect();
        for env in environments
            .iter_mut()
            .filter(|e| leaving.is_some_and(|leaving| e["name"] == leaving))
        {
            if !env["variables"].is_object() {
                env["variables"] = json!({});
            }
            for key in &keys {
                if let Some(value) = self.data(key).as_str().filter(|v| !v.is_empty()) {
                    env["variables"][key.as_str()] = Value::String(value.to_string());
                }
            }
        }
        let new = environments
            .iter()
            .find(|e| e["name"] == name)
            .cloned()
            .unwrap_or(Value::Null);
        let mut set = Map::new();
        let mut remove = Vec::new();
        for key in &keys {
            match new["variables"][key.as_str()].as_str() {
                Some(value) => {
                    set.insert(key.clone(), Value::String(value.to_string()));
                }
                None => remove.push(key.clone()),
            }
        }
        set.insert(String::from("_environments"), Value::Array(environments));
        set.insert(
            String::from("_activeEnvironment"),
            Value::String(name.to_string()),
        );
        Some(json!({ "set": set, "remove": remove }))
    }

    /// Adds, renames or deletes an environment.
    pub fn manage(&mut self, change: EnvChange) {
        let (mut environments, mut active) = self.environments();
        let exists = |list: &[Value], name: &str| {
            list.iter().any(|e| {
                e["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
            })
        };
        let note = match change {
            EnvChange::Add(name) => {
                let name = name.trim().to_string();
                if name.is_empty() {
                    return;
                }
                if exists(&environments, &name) {
                    self.note =
                        Some((String::from("Environment already exists"), Variant::Warning));
                    return;
                }
                environments.push(json!({ "name": name, "variables": {} }));
                self.new_env.clear();
                String::from("Environment added")
            }
            EnvChange::Rename(from, to) => {
                let to = to.trim().to_string();
                if to.is_empty() || to == from {
                    return;
                }
                if exists(&environments, &to) {
                    self.note = Some((
                        String::from("Environment name already exists"),
                        Variant::Warning,
                    ));
                    return;
                }
                for env in environments
                    .iter_mut()
                    .filter(|e| e["name"] == from.as_str())
                {
                    env["name"] = Value::String(to.clone());
                }
                if active == from {
                    active = to;
                }
                self.renames.remove(&from);
                String::from("Environment renamed")
            }
            EnvChange::Look(name, color, protected) => {
                for env in environments.iter_mut().filter(|e| e["name"] == name.as_str()) {
                    env["color"] = Value::String(color.clone());
                    env["protected"] = Value::Bool(protected);
                }
                if protected { format!("{name} is protected: running there asks first") } else { format!("{name} saved") }
            }
            EnvChange::Delete(name) => {
                if environments.len() <= 1 {
                    return;
                }
                environments.retain(|e| e["name"] != name.as_str());
                if active == name {
                    // (The first is chosen, and its values loaded, in one patch: two, the second made from what the
                    // first hadn't changed yet, put the environment deleted back or left its values in the project)
                    active = environments[0]["name"]
                        .as_str()
                        .unwrap_or("dev")
                        .to_string();
                    if let Some(patch) = self.switch_patch(environments, None, &active) {
                        self.patch_project(patch, None);
                    }
                    self.note = Some((format!("Environment {name} deleted"), Variant::Success));
                    return;
                }
                format!("Environment {name} deleted")
            }
        };
        self.patch_project(
            json!({ "set": { "_environments": environments, "_activeEnvironment": active } }),
            None,
        );
        self.note = Some((note, Variant::Success));
    }

    /// The tool, filling `ui`'s region.
    pub fn ui(&mut self, ui: &mut Ui) {
        // (A change that didn't land says so through its answer, below)
        let _ = self.chosen.take_failed();
        let results = self
            .inbox
            .lock()
            .map(|mut inbox| std::mem::take(&mut *inbox))
            .unwrap_or_default();
        for result in results {
            match result {
                Ok(note) if !note.is_empty() => self.note = Some((note, Variant::Success)),
                Ok(_) => {}
                Err(err) => self.note = Some((err, Variant::Error)),
            }
        }
        // The tab last shown in this project, read back when the project opens (before the header, whose Add
        // Variable is for the scope shown)
        let project = self.project_definitions().map(|(id, _)| id).unwrap_or_default();
        if project != self.scope_for {
            self.scope_for = project;
            // (What was shown and asked about was the project before's: alerts stay with the project they're for, and
            // a variable being changed, renamed or deleted was that one's)
            (self.note, self.env_note, self.confirm_env_delete, self.ask, self.editing) = (None, None, None, None, None);
            self.adding = false;
            if let Some(at) = SCOPE_NAMES.iter().position(|n| self.data(SCOPE_KEY) == *n) {
                self.scope = SCOPES[at];
            }
        }
        let can_add = match self.scope {
            Scope::Page => false,
            Scope::Project => self.project_definitions().is_some(),
            Scope::Global => true,
        };
        let actions: Vec<crate::widgets::Action> = if can_add { vec![crate::widgets::Action::icon("Add Variable", "plus", "success")] } else { Vec::new() };
        let pressed = crate::layout::screen_header(ui, "Variables", Some("Values scripts and pages use: the page's, then the project's, then the global ones."), &actions);
        if pressed.first().is_some_and(|r| r.clicked()) {
            self.adding = true;
        }
        // Which scopes are used, as toggle chips under the header
        use taskproxy::services::variable_names::{GLOBAL_ON, PAGE_ON, PROJECT_ON};
        let scopes = [(PAGE_ON, "Page"), (PROJECT_ON, "Project"), (GLOBAL_ON, "Global")];
        let on: Vec<bool> = scopes.iter().map(|(key, _)| self.global_value(key).as_bool().unwrap_or(true)).collect();
        let access: Vec<String> = scopes.iter().map(|(_, label)| format!("Use {label} variables")).collect();
        let chips: Vec<crate::layout::Chip> = scopes.iter().zip(&on).zip(&access).map(|(((_, label), on), access)| crate::layout::Chip::new(label, *on).named(access)).collect();
        let (clicked, ()) = crate::layout::chip_toggles(ui, Some("Enabled"), &chips, |_| {});
        if let Some(at) = clicked {
            self.patch_app(json!({ "set": { scopes[at].0: !on[at] } }), None);
        }
        ui.add_space(crate::layout::ROW_GAP);
        let mut at = SCOPES.iter().position(|s| *s == self.scope).unwrap_or(1);
        if ui.tabs(&mut at, &["Page", "Project", "Global"]).changed() {
            self.scope = SCOPES[at];
            self.editing = None;
            self.patch_project(json!({ "set": { SCOPE_KEY: SCOPE_NAMES[at] } }), None);
        }
        self.ask_ui(ui);
        self.add_ui(ui);
        match self.scope {
            Scope::Page => {
                let rows = self.page.clone();
                self.rows_ui(ui, Scope::Page, &rows);
            }
            Scope::Project => {
                if self.project_definitions().is_none() {
                    ui.weak("Open a project to see its variables.");
                    return;
                }
                self.environments_ui(ui);
                self.sync.scope_ui(ui, true);
                self.suggested_ui(ui, Scope::Project);
                let rows = self.project_rows();
                self.rows_ui(ui, Scope::Project, &rows);
            }
            Scope::Global => {
                self.sync.scope_ui(ui, false);
                self.suggested_ui(ui, Scope::Global);
                let rows = self.global_rows();
                self.rows_ui(ui, Scope::Global, &rows);
            }
        }
        ui.add_space(8.0);
        let app = self.app.clone();
        let mut link = None;
        ui.scroll_area("variables-help", f32::INFINITY, |ui| link = crate::app_pages::help_ui(ui, &app, "d/help/variable_management.md", true));
        if let Some(url) = link.filter(|url| !url.starts_with('/')) {
            self.call("open_url", serde_json::json!({ "url": url }), None);
        }
    }

    /// Add Variable's dialog: the key (typed, or one of those the page or another scope uses, chosen with a click),
    /// added to the scope shown.
    fn add_ui(&mut self, ui: &mut Ui) {
        if !self.adding {
            return;
        }
        let scope = self.scope;
        if scope == Scope::Page {
            self.adding = false;
            return;
        }
        let offered = self.suggested(scope);
        let mut key = if scope == Scope::Project { self.new_project_key.clone() } else { self.new_global_key.clone() };
        let ready = !key.trim().is_empty();
        let mut open = true;
        let answer = crate::layout::DialogForm::new("Add Variable", &[crate::widgets::Action::icon("Add Variable", "plus", "success").enabled(ready)])
            .width(480.0)
            .hint((!ready).then_some("Type its key, or choose one used elsewhere, to add it."))
            .show(ui, &mut open, |ui| {
                ui.wrapped_label(if scope == Scope::Project { "A project variable, with a value for each of the project's environments." } else { "A global variable, used by every project unless a project has its own." });
                crate::widgets::text_field(ui, "Key", &mut key, "Such as API_URL", false);
                let mut chosen = None;
                if !offered.is_empty() {
                    let chips: Vec<crate::layout::Chip> = offered.iter().take(crate::pickers::SHOWN).map(|k| crate::layout::Chip::new(k, *k == key.trim())).collect();
                    chosen = crate::layout::chip_toggles(ui, Some(if scope == Scope::Global { "Used by the page or project:" } else { "Used by the page or global:" }), &chips, |_| {}).0;
                }
                chosen
            });
        if let Some(Some(at)) = answer.fields {
            key = offered[at].clone();
        }
        if scope == Scope::Project {
            self.new_project_key = key.clone();
        } else {
            self.new_global_key = key.clone();
        }
        if answer.pressed == Some(0) {
            self.adding = false;
            self.add(scope, key.trim());
        } else if answer.cancelled {
            self.adding = false;
        }
    }

    /// The keys a scope is offered to add with a click: those the open page uses and the other scope has, not yet
    /// defined here.
    pub fn suggested(&self, scope: Scope) -> Vec<String> {
        let project: Vec<String> = self.project_definitions().map(|(_, d)| d.iter().map(|d| key_of(d).to_string()).collect()).unwrap_or_default();
        let global: Vec<String> = self.global_definitions().iter().map(|d| key_of(d).to_string()).filter(|k| !hidden_global(k)).collect();
        let page: Vec<String> = self.page.iter().map(|(k, _)| k.clone()).collect();
        let (here, elsewhere): (&[String], Vec<String>) = match scope {
            Scope::Global => (&global, page.into_iter().chain(project.iter().cloned()).collect()),
            _ => (&project, page.into_iter().chain(global.iter().cloned()).collect()),
        };
        let mut out: Vec<String> = Vec::new();
        for key in elsewhere {
            if !key.trim().is_empty() && !key.starts_with('_') && !here.contains(&key) && !out.contains(&key) {
                out.push(key);
            }
        }
        out
    }

    /// The keys offered to add with a click, below the Key field.
    fn suggested_ui(&mut self, ui: &mut Ui, scope: Scope) {
        let offered = self.suggested(scope);
        if offered.is_empty() {
            return;
        }
        let mut chosen = None;
        ui.horizontal_wrapped(|ui| {
            ui.weak(if scope == Scope::Global { "Used by the page or project:" } else { "Used by the page or global:" });
            for key in offered.iter().take(crate::pickers::SHOWN) {
                if ui.push_id(("suggested", key.as_str()), |ui| crate::widgets::icon_button(ui, "plus", &format!("Add {key}"), "secondary")).clicked() {
                    chosen = Some(key.clone());
                }
            }
        });
        if let Some(key) = chosen {
            self.add(scope, &key);
        }
    }

    fn environments_ui(&mut self, ui: &mut Ui) {
        let (environments, active) = self.environments();
        let names: Vec<String> = environments
            .iter()
            .filter_map(|e| e["name"].as_str().map(String::from))
            .collect();
        // The environment chosen at the left, Manage Environments at the right
        let labels: Vec<&str> = names.iter().map(String::as_str).collect();
        let icons = env_icons(&environments);
        let icons: Vec<&str> = icons.iter().map(String::as_str).collect();
        let mut at = names.iter().position(|n| *n == active).unwrap_or(0);
        let (chose, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::select_with(ui, "Environment:", &mut at, &labels, &icons, fabric_ui::TileSelect::default()).changed(), &[crate::widgets::Action::icon("Manage Environments", "sliders", "")]);
        if chose {
            let name = names[at].clone();
            self.choose_environment(&name);
        }
        if pressed[0].clicked() {
            self.managing = true;
        }
        // Deleting an environment asks first (in place of Manage's dialog, which comes back after)
        if let Some(name) = self.confirm_env_delete.clone() {
            let mut open = true;
            let answer = ui.confirm_dialog(&mut open, "Delete Environment", &format!("Delete the environment {name}, with its values? The others keep theirs."), "Delete", "Cancel");
            if answer == Some(true) {
                self.manage(EnvChange::Delete(name));
            }
            if answer.is_some() || !open {
                self.confirm_env_delete = None;
            }
            return;
        }
        if !self.managing {
            return;
        }
        let mut open = true;
        let mut change = None;
        let note = self.note.clone().map(|(text, variant)| (text, if variant == Variant::Error { "danger" } else if variant == Variant::Warning { "warning" } else { "success" }));
        let answer = crate::layout::DialogForm::new("Manage Environments", &[])
            .width(720.0)
            .cancel("Done")
            .alert(note.as_ref().map(|(t, v)| (t.as_str(), *v)))
            .show(ui, &mut open, |ui| {
                // Where the project's websites (in its pages) keep their data: apart for each environment, or shared
                crate::layout::section(ui, "Websites' Data", Some("Websites in this project's pages keep their sign-ins and data"), |ui| {
                    let mut shared = usize::from(self.data("_siteDataShared") == Value::Bool(true));
                    if ui.segmented(&mut shared, &["Apart for each environment", "Shared by every environment"]).changed() {
                        self.patch_project(json!({ "set": { "_siteDataShared": shared == 1 } }), None);
                    }
                });
                crate::layout::section(ui, "Environments", Some("Each one's name, its colour in the header, and whether running there asks first."), |ui| {
                    for name in &names {
                        ui.push_id(("env", name), |ui| {
                            let mut text = self.renames.get(name).and_then(Value::as_str).unwrap_or(name).to_string();
                            if ui.text_edit(&mut text, &format!("Name of {name}")).changed() {
                                self.renames.insert(name.clone(), Value::String(text.clone()));
                            }
                            let renamed = !text.trim().is_empty() && text != *name;
                            // Its colour (shown in the header) and whether running there asks first
                            let env = environments.iter().find(|e| e["name"] == name.as_str()).cloned().unwrap_or(Value::Null);
                            let color = env_color(&env);
                            let mut at = ENV_COLORS.iter().position(|(n, _)| *n == color).unwrap_or(0);
                            let labels: Vec<&str> = ENV_COLORS.iter().map(|(_, l)| *l).collect();
                            let mut protected = env["protected"] == true;
                            let (recolored, pressed) = crate::widgets::action_row(
                                ui,
                                |ui| {
                                    let recolored = ui.combo(&format!("Colour of {name}"), &mut at, &labels).changed();
                                    let guarded = ui.checkbox(&mut protected, &format!("Protected (running in {name} asks first)")).changed();
                                    recolored || guarded
                                },
                                &[crate::widgets::Action::icon(&format!("Save {name}"), "save", "primary").enabled(renamed), crate::widgets::Action::icon(&format!("Delete {name}"), "trash", "").enabled(names.len() > 1)],
                            );
                            if recolored {
                                change = Some(EnvChange::Look(name.clone(), ENV_COLORS[at].0.to_string(), protected));
                            }
                            if pressed[0].clicked() && renamed {
                                change = Some(EnvChange::Rename(name.clone(), text.clone()));
                            }
                            if pressed[1].clicked() && names.len() > 1 {
                                self.confirm_env_delete = Some(name.clone());
                            }
                        });
                        ui.add_space(crate::layout::ROW_GAP);
                    }
                    let ready = !self.new_env.trim().is_empty();
                    let (_, add) = crate::widgets::action_row(ui, |ui| ui.text_edit(&mut self.new_env, "New Environment Name"), &[crate::widgets::Action::icon("Add Environment", "plus", "success").enabled(ready)]);
                    if add[0].clicked() && ready {
                        change = Some(EnvChange::Add(self.new_env.clone()));
                    }
                });
                crate::layout::section(ui, ".env Files and Comparison", None, |ui| self.env_files_ui(ui));
            });
        if answer.alert_closed {
            self.note = None;
        }
        if answer.cancelled {
            self.managing = false;
        }
        if let Some(change) = change {
            self.manage(change);
        }
    }

    fn ask_ui(&mut self, ui: &mut Ui) {
        let Some(ask) = self.ask.clone() else { return };
        let (title, question, action, theme) = match &ask {
            Ask::Clear(_, key) => ("Clear Value?", format!("Clear the value of {key}?"), "Clear", "warning"),
            Ask::Delete(_, key) => (
                "Delete Variable?",
                format!("Delete the variable {key}? This can't be undone."),
                "Delete",
                "danger",
            ),
        };
        // In a dialog: Cancel at the left edge, the action at the right in its colour
        let mut open = true;
        let (mut cancel, mut act) = (false, false);
        ui.dialog(&mut open, title, |ui| {
            ui.wrapped_label(&question);
            let (cancelled, chosen) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[crate::widgets::Action::new(action, theme)]);
            cancel = cancelled;
            act = chosen[0].clicked();
        });
        if cancel || !open {
            self.ask = None;
        }
        if act {
            self.ask = None;
            match ask {
                Ask::Clear(scope, key) => self.set(scope, &key, ""),
                Ask::Delete(scope, key) => self.delete(scope, &key),
            }
        }
    }

    /// A scope's variables: each key, its value hidden until edited, and what can be done with it.
    fn rows_ui(&mut self, ui: &mut Ui, scope: Scope, rows: &[(String, String)]) {
        if rows.is_empty() {
            let (title, what) = match scope {
                Scope::Page => ("No page variables", "The page shown sets none. A page's front matter, its scripts' $variables and its {PLACEHOLDERS} show here, to set for that page."),
                Scope::Project => ("No project variables yet", "Project variables hold values for this project's scripts and pages, one for each of its environments, such as an API address."),
                Scope::Global => ("No global variables yet", "Global variables hold values every project can use, such as a token, unless a project has its own."),
            };
            let action = (scope != Scope::Page).then(|| crate::widgets::Action::icon("Add Variable", "plus", "success"));
            if crate::layout::empty_state(ui, title, what, action) {
                self.adding = true;
            }
            return;
        }
        let mut copy = None;
        // Every row has the same columns, so names and values line up: the name, its value taking what's left, then
        // what can be done with it. The buttons keep their size; when the value would be squeezed below
        // `VALUE_MIN`, the buttons go under it (2026-12-11: with the buttons' spacing left out of the sums, the last
        // button was past the pane's edge, and each row sized its name by its own buttons).
        let theme = ui.theme().clone();
        let icon = 28.0;
        let gap = theme.item_spacing.x;
        // (The Environment variable checkbox, the project's rows only: its box and short label)
        let env_w = if scope == Scope::Project { theme.row_height * 0.72 + gap + ui.layout_text(ENV_LABEL, theme.text_size, None).size.x + gap } else { 0.0 };
        let buttons = |v: &Self, key: &str| -> f32 {
            let syncs = scope != Scope::Page && v.sync.variable(scope == Scope::Project, key).is_some();
            (match scope {
                Scope::Page => 3.0,
                Scope::Project => 4.0,
                Scope::Global => 3.0,
            }) + if syncs { 1.0 } else { 0.0 }
        };
        let most = rows.iter().map(|(key, _)| buttons(self, key)).fold(0.0, f32::max);
        let actions_w = most * (icon + gap) + env_w;
        let line_h = theme.row_height + 6.0;
        // (Measured inside the list, past its scroll bar)
        let room = (ui.available_width() - theme.scrollbar_width.max(0.0) - 2.0).max(1.0);
        let key_w = ((room - actions_w) * 0.35).clamp(KEY_MIN, KEY_MAX).min(room * 0.5);
        let wraps = room - key_w - 4.0 - actions_w - 4.0 < VALUE_MIN;
        let row_h = if wraps { line_h * 2.0 + 2.0 } else { line_h };
        let marked = self.marked_names();
        // As tall as its rows, up to about half the room (three rows at least), and never past the room there is: the
        // three rows' height ran under the panel's controls in a short window, so what was below couldn't be reached
        // (2026-12-20)
        let room = ui.available_height().max(0.0);
        let list_h = (rows.len() as f32 * (row_h + theme.item_spacing.y) + 4.0).min((room * 0.45).max((row_h + theme.item_spacing.y) * 3.0)).min(room);
        ui.scroll_area(("variables", scope as u8), list_h, |ui| {
            for (key, value) in rows {
                let width = ui.available_width();
                let row = ui.allocate(fabric_ui::vec2(width, row_h));
                let syncs = scope != Scope::Page && self.sync.variable(scope == Scope::Project, key).is_some();
                let key_rect = fabric_ui::Rect::from_min_size(row.min, fabric_ui::vec2(key_w, line_h));
                {
                    let bg = ui.theme().header_bg;
                    ui.paint_rect(key_rect, bg, ui.theme().radius);
                    // (A long name ends with "…", whole in its tooltip)
                    let mut k = ui.child_ui(key_rect.expand(-3.0), fabric_ui::Direction::Vertical);
                    crate::widgets::fitted_label(&mut k, key, false, false);
                }
                let value_end = if wraps { row.max.x } else { (row.max.x - actions_w - 4.0).max(key_rect.max.x + 4.0 + 1.0) };
                let value_rect = fabric_ui::Rect::from_min_max(fabric_ui::vec2(key_rect.max.x + 4.0, row.min.y + 3.0), fabric_ui::vec2(value_end, row.min.y + line_h - 3.0));
                {
                    let mut v = ui.child_ui(value_rect, fabric_ui::Direction::Vertical);
                    let editing = self
                        .editing
                        .as_ref()
                        .filter(|(s, k, _)| *s == scope && k == key)
                        .map(|(_, _, t)| t.clone());
                    let mut text = editing.clone().unwrap_or_else(|| masked(value));
                    let r = v.text_edit(&mut text, &format!("Value of {key}"));
                    if r.has_focus && editing.is_none() {
                        // (Shown as it is while it's edited)
                        self.editing = Some((scope, key.clone(), value.clone()));
                    } else if editing.is_some() {
                        if r.changed() {
                            self.editing = Some((scope, key.clone(), text.clone()));
                            self.set(scope, key, &text);
                        }
                        if !r.has_focus {
                            self.editing = None;
                        }
                    }
                }
                // (Under the value when it wraps, to the row's end)
                let top = if wraps { row.min.y + line_h + 2.0 } else { row.min.y };
                let left = if wraps { (row.max.x - actions_w).max(row.min.x) } else { value_rect.max.x + 4.0 };
                let actions = fabric_ui::Rect::from_min_max(fabric_ui::vec2(left, top + (line_h - icon) / 2.0), fabric_ui::vec2(row.max.x, top + line_h));
                let mut a = ui.child_ui(actions, fabric_ui::Direction::Horizontal { wrap: false });
                if scope == Scope::Project {
                    let mut on = marked.iter().any(|name| name == key);
                    let r = a.checkbox(&mut on, ENV_LABEL);
                    a.access(&r, fabric_ui::Role::CheckBox, &format!("Environment variable {key}"));
                    a.tooltip(&r, &format!("Pass {key} to the programs Task Proxy runs for this project (scripts, Terminals, tests, language servers) as an environment variable named {key}, with its value for the environment chosen."));
                    if r.changed() {
                        self.mark_env(key, on);
                    }
                }
                let button = |a: &mut Ui, name: &str, label: &str, tip: &str, theme: &str| {
                    let spec = format!("circle_{name}|backing|theme:{theme}");
                    crate::icons::button_tip(a, &spec, icon, label, tip).clicked()
                };
                if scope == Scope::Page && button(&mut a, "folder", &format!("Copy {key} to Project"), "Copy Value to Project Scope", "info") {
                    self.copy_to(Scope::Project, key, value);
                }
                if scope != Scope::Global && button(&mut a, "globe", &format!("Copy {key} to Global"), "Copy Value to Global Scope", "info") {
                    self.copy_to(Scope::Global, key, value);
                }
                if syncs {
                    self.sync.row_button(&mut a, scope == Scope::Project, key, icon);
                }
                if scope != Scope::Page && button(&mut a, "eraser", &format!("Clear {key}"), "Clear Value", "warning") {
                    self.ask = Some(Ask::Clear(scope, key.clone()));
                }
                if button(&mut a, "copy", &format!("Copy {key}"), "Copy Value to Clipboard", "info") {
                    copy = Some(value.clone());
                }
                // (Delete last of the row's buttons, never the most prominent, asking first)
                if scope != Scope::Page && button(&mut a, "trash", &format!("Delete {key}"), "Delete Variable", "secondary") {
                    self.ask = Some(Ask::Delete(scope, key.clone()));
                }
                // (Why marking it didn't save, by its checkbox)
                if scope == Scope::Project
                    && let Some((_, why)) = self.env_note.clone().filter(|(k, _)| k == key)
                    && crate::widgets::alert(ui, &why, "danger", true)
                {
                    self.env_note = None;
                }
            }
        });
        if let Some(value) = copy {
            self.call(
                "copy_text",
                json!({ "text": value }),
                Some(String::from("Copied to the clipboard.")),
            );
        }
    }
}

/// A change to the project's environments.
#[derive(Clone, Debug, PartialEq)]
pub enum EnvChange {
    Add(String),
    Rename(String, String),
    Delete(String),
    /// An environment's colour (a theme's name) and whether it's protected.
    Look(String, String, bool),
}

/// The colours an environment can be shown in: theme names, and what they're called.
pub const ENV_COLORS: [(&str, &str); 6] = [("info", "Blue"), ("success", "Green"), ("warning", "Amber"), ("danger", "Red"), ("primary", "Primary"), ("secondary", "Grey")];

/// An environment's colour (a theme's name): its own, else red for one named for production, amber for staging or
/// testing, and blue for the rest.
pub fn env_color(env: &Value) -> String {
    if let Some(color) = env["color"].as_str().filter(|c| ENV_COLORS.iter().any(|(n, _)| n == c)) {
        return color.to_string();
    }
    let name = env["name"].as_str().unwrap_or_default().to_lowercase();
    if name.starts_with("prod") || name == "live" {
        String::from("danger")
    } else if ["stag", "test", "qa", "uat", "preprod"].iter().any(|w| name.starts_with(w)) {
        String::from("warning")
    } else {
        String::from("info")
    }
}

/// Each environment's icon where one is chosen, the title bar and the Project tab alike: a dot in its colour.
pub fn env_icons(environments: &[Value]) -> Vec<String> {
    environments.iter().map(|env| format!("circle|fill|theme:{}", env_color(env))).collect()
}

/// The scope tabs, in order, and their names as each project keeps the one last shown (`_varScope`).
const SCOPES: [Scope; 3] = [Scope::Page, Scope::Project, Scope::Global];
const SCOPE_NAMES: [&str; 3] = ["page", "project", "global"];
const SCOPE_KEY: &str = "_varScope";

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn values_hide_and_definitions_read_and_sort_as_the_web_one_has_them() {
        assert_eq!(masked("ghp_abcdef123"), "ghp***123");
        assert_eq!(masked("short"), "short");
        assert_eq!(
            (key_of("name|text|Erik"), default_of("name|text|Erik")),
            ("name", "Erik")
        );
        assert_eq!(default_of("a|text|x|y"), "x|y");
        assert_eq!(
            sorted(vec!["b|text|".into(), "A|text|".into()]),
            vec!["A|text|", "b|text|"]
        );
        assert!(hidden_global("app-theme") && hidden_global("session-started") && !hidden_global("token"));
    }

    async fn project() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(
            Ok(dir.path().join("data")),
            crate::host::TestHost::default(),
        );
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let args = Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args)
            .await
            .unwrap();
        (app, dir)
    }

    /// The scope tab last shown is kept with the project, and read back when the screen next draws it (after a restart
    /// too).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_scope_tab_is_kept_with_the_project() {
        let (app, _dir) = project().await;
        let shown = std::sync::Arc::new(std::sync::Mutex::new(Variables::new(app.clone(), Arc::new(|| {}))));
        let drawn = shown.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.lock().unwrap().ui(ui));
        harness.set_size(fabric_ui::vec2(600.0, 500.0)).step();
        harness.click(fabric_ui::Role::Tab, "Global").step();
        tokio::time::timeout(Duration::from_secs(60), async {
            while taskproxy::shell_view::project_value(&app, "_varScope").map(|(_, v)| v) != Some(json!("global")) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("kept with the project");
        // A new screen (a restart) opens on it
        let again = std::sync::Arc::new(std::sync::Mutex::new(Variables::new(app.clone(), Arc::new(|| {}))));
        let drawn = again.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.lock().unwrap().ui(ui));
        harness.set_size(fabric_ui::vec2(600.0, 500.0)).step();
        assert_eq!(again.lock().unwrap().scope, Scope::Global);
    }

    async fn until(v: &mut Variables, done: impl Fn(&Variables) -> bool) {
        tokio::time::timeout(Duration::from_secs(60), async {
            while !done(v) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the services answered");
    }

    /// Waits for the work this test started to end, however long it takes.
    async fn landed() {
        let work = taskproxy::app::settle::here();
        while work.going() > 0 {
            tokio::task::yield_now().await;
        }
    }

    /// Changes made before the ones before them landed are all kept, and shown as made meanwhile (2026-12-10: each
    /// was made from the data without the one before, so its whole definitions and `_environments` put that one back).
    /// The app's saves wait until the test lets them go.
    #[tokio::test(flavor = "multi_thread")]
    async fn changes_made_before_the_last_landed_are_all_kept() {
        let (app, _dir) = project().await;
        taskproxy::commands::from_window(&app, "taskproxy", "get_app_data", Args::default()).await.unwrap();
        let mut v = Variables::new(app.clone(), Arc::new(|| {}));
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        v.add(Scope::Project, "first");
        v.add(Scope::Project, "second");
        v.set(Scope::Project, "first", "1");
        v.set(Scope::Project, "second", "2");
        v.set(Scope::Global, "one", "a");
        v.set(Scope::Global, "two", "b");
        let rows = vec![(String::from("first"), String::from("1")), (String::from("second"), String::from("2"))];
        assert_eq!(v.project_rows(), rows, "shown as made before they land");
        drop(release);
        landed().await;
        assert_eq!(v.project_rows(), rows);
        let (_, definitions) = taskproxy::shell_view::project_variables(&app).unwrap();
        assert_eq!(definitions, vec!["first|text|", "second|text|"]);
        let env = v.environments().0[0]["variables"].clone();
        assert_eq!(env, json!({ "first": "1", "second": "2" }), "each environment value kept");
        assert_eq!(taskproxy::shell_view::app_variables(&app), vec!["one|secret|", "two|secret|"]);
    }

    /// A project's .env file is read into an environment: its names defined (secrets by their names) and their values
    /// set there, and now when it's the active one.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dotenv_file_is_imported_into_an_environment() {
        let (app, dir) = project().await;
        let mut v = Variables::new(app.clone(), Arc::new(|| {}));
        v.import_env(".env", env_files::parse_env("API_URL=https://dev.example.com\nAPI_TOKEN=\"t 1\"\n"), "dev");
        // (Shown at once, as made; saved once it lands)
        landed().await;
        assert_eq!(v.project_rows(), vec![(String::from("API_TOKEN"), String::from("t 1")), (String::from("API_URL"), String::from("https://dev.example.com"))]);
        let (_, definitions) = taskproxy::shell_view::project_variables(&app).unwrap();
        assert!(definitions.contains(&String::from("API_TOKEN|secret|")) && definitions.contains(&String::from("API_URL|text|")), "{definitions:?}");
        assert_eq!(v.environments().0[0]["variables"]["API_URL"], "https://dev.example.com");
        assert!(!dir.path().join("repo/.env.dev").exists(), "nothing written into the project");
    }

    /// Deleting a variable asks in a dialog (2026-12-07: the question was a line in the panel), and Cancel keeps it.
    #[tokio::test(flavor = "multi_thread")]
    async fn deleting_a_variable_asks_in_a_dialog() {
        let (app, _dir) = project().await;
        taskproxy::commands::from_window(&app, "taskproxy", "get_app_data", Args::default()).await.unwrap();
        let shown = std::sync::Arc::new(std::sync::Mutex::new(Variables::new(app.clone(), Arc::new(|| {}))));
        shown.lock().unwrap().scope = Scope::Global;
        shown.lock().unwrap().set(Scope::Global, "token", "abc");
        let drawn = shown.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let mut v = drawn.lock().unwrap();
            v.scope_for = taskproxy::shell_view::project_variables(&v.app).map(|(id, _)| id).unwrap_or_default();
            v.ui(ui)
        });
        harness.set_size(fabric_ui::vec2(700.0, 600.0)).step();
        tokio::time::timeout(Duration::from_secs(60), async {
            while {
                harness.step();
                harness.query(fabric_ui::Role::Button, "Delete token").is_none()
            } {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the row's Delete");
        harness.click(fabric_ui::Role::Button, "Delete token").steps(2);
        assert!(harness.query(fabric_ui::Role::Dialog, "Delete Variable?").is_some(), "asked in a dialog");
        harness.click(fabric_ui::Role::Button, "Cancel").steps(2);
        assert!(shown.lock().unwrap().ask.is_none());
        assert!(harness.query(fabric_ui::Role::Dialog, "Delete Variable?").is_none());
        assert!(harness.query(fabric_ui::Role::Button, "Delete token").is_some(), "kept");
    }

    /// In a narrow pane every row fits its room (2026-12-11, Erik's screenshot: the row's last button, Delete, was past
    /// the pane's edge, and a row with fewer buttons had a wider name): each row's buttons, Delete last, are inside the
    /// list and can be clicked, and every row's value starts where the others' do, a long name cut to fit.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_narrow_panes_rows_fit_their_room() {
        let (app, _dir) = project().await;
        taskproxy::commands::from_window(&app, "taskproxy", "get_app_data", Args::default()).await.unwrap();
        let shown = std::sync::Arc::new(std::sync::Mutex::new(Variables::new(app.clone(), Arc::new(|| {}))));
        let long = "a_rather_long_variable_name_that_needs_more_room";
        {
            let mut v = shown.lock().unwrap();
            v.add(Scope::Project, "a");
            v.add(Scope::Project, long);
        }
        landed().await;
        let drawn = shown.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let mut v = drawn.lock().unwrap();
            v.scope = Scope::Project;
            v.scope_for = taskproxy::shell_view::project_variables(&v.app).map(|(id, _)| id).unwrap_or_default();
            v.ui(ui)
        });
        let width = 380.0;
        harness.set_size(fabric_ui::vec2(width, 700.0)).step();
        tokio::time::timeout(Duration::from_secs(60), async {
            while {
                harness.step();
                harness.query(fabric_ui::Role::Button, &format!("Delete {long}")).is_none()
            } {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the rows");
        // (Narrow enough for the buttons to go under the values, then wide enough for one line)
        for width in [width, 700.0] {
            harness.set_size(fabric_ui::vec2(width, 700.0)).steps(2);
            // (The list's room: as wide as the header, whose Add Variable is at its end)
            let room = harness.get(fabric_ui::Role::Button, "Add Variable").rect.max.x;
            for key in ["a", long] {
                let delete = harness.get(fabric_ui::Role::Button, &format!("Delete {key}"));
                assert!(delete.rect.max.x <= room + 0.5, "{width}: Delete {key} at {:?}, the room ends at {room}", delete.rect);
                let env = harness.get(fabric_ui::Role::CheckBox, &format!("Environment variable {key}"));
                assert!(env.rect.max.x <= room + 0.5, "{width}: its checkbox at {:?}", env.rect);
            }
            let starts: Vec<f32> = ["a", long].iter().map(|key| harness.get(fabric_ui::Role::TextInput, &format!("Value of {key}")).rect.min.x).collect();
            assert!((starts[0] - starts[1]).abs() < 0.5, "{width}: values start together: {starts:?}");
        }
        harness.click(fabric_ui::Role::Button, &format!("Delete {long}")).steps(2);
        assert!(harness.query(fabric_ui::Role::Dialog, "Delete Variable?").is_some(), "Delete clicked");
    }

    /// A project variable's Environment variable checkbox keeps its name in the project's Project.json (beside its
    /// other settings, never its value), and unticking it takes the name out.
    #[tokio::test(flavor = "multi_thread")]
    async fn ticking_environment_variable_keeps_the_name_in_project_json() {
        let (app, dir) = project().await;
        taskproxy::commands::from_window(&app, "taskproxy", "get_app_data", Args::default()).await.unwrap();
        let settings = dir.path().join("repo/.taskproxy/Project.json");
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        std::fs::write(&settings, r#"{ "icon": "logo.png" }"#).unwrap();
        let shown = std::sync::Arc::new(std::sync::Mutex::new(Variables::new(app.clone(), Arc::new(|| {}))));
        {
            let mut v = shown.lock().unwrap();
            v.add(Scope::Project, "GH_PAT");
            v.set(Scope::Project, "GH_PAT", "ghp_secret");
        }
        landed().await;
        let drawn = shown.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let mut v = drawn.lock().unwrap();
            v.scope = Scope::Project;
            v.scope_for = taskproxy::shell_view::project_variables(&v.app).map(|(id, _)| id).unwrap_or_default();
            v.ui(ui)
        });
        harness.set_size(fabric_ui::vec2(900.0, 700.0)).step();
        let read = || serde_json::from_str::<Value>(&std::fs::read_to_string(&settings).unwrap()).unwrap();
        for (on, want) in [(true, json!({ "icon": "logo.png", "environmentVariables": ["GH_PAT"] })), (false, json!({ "icon": "logo.png" }))] {
            tokio::time::timeout(Duration::from_secs(60), async {
                // (Its state read from the project first)
                while {
                    harness.step();
                    landed().await;
                    harness.query(fabric_ui::Role::CheckBox, "Environment variable GH_PAT").is_none()
                } {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("the checkbox");
            crate::ui::settle(&mut harness);
            harness.click(fabric_ui::Role::CheckBox, "Environment variable GH_PAT");
            crate::ui::settle(&mut harness);
            assert_eq!(read(), want, "ticked: {on}");
            let shown_on = harness.get(fabric_ui::Role::CheckBox, "Environment variable GH_PAT").toggled;
            assert_eq!(shown_on, Some(on.into()), "shown as kept");
        }
        assert!(!std::fs::read_to_string(&settings).unwrap().contains("ghp_secret"), "never its value");
    }

    /// A global variable's row has its Sync switch, which switches it on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_variables_row_switches_its_sync_on() {
        let (app, _dir) = project().await;
        taskproxy::commands::from_window(&app, "taskproxy", "get_app_data", Args::default()).await.unwrap();
        taskproxy::shell_view::testing::play_sync_computer(&app, "Studio").unwrap();
        let shown = std::sync::Arc::new(std::sync::Mutex::new(Variables::new(app.clone(), Arc::new(|| {}))));
        shown.lock().unwrap().scope = Scope::Global;
        shown.lock().unwrap().set(Scope::Global, "token", "abc");
        let drawn = shown.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let mut v = drawn.lock().unwrap();
            v.scope_for = taskproxy::shell_view::project_variables(&v.app).map(|(id, _)| id).unwrap_or_default();
            v.ui(ui)
        });
        harness.set_size(fabric_ui::vec2(700.0, 600.0)).step();
        tokio::time::timeout(Duration::from_secs(60), async {
            while {
                harness.step();
                harness.query(fabric_ui::Role::Button, "Sync token").is_none()
            } {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the row's Sync switch");
        harness.click(fabric_ui::Role::Button, "Sync token");
        tokio::time::timeout(Duration::from_secs(60), async {
            while {
                harness.step();
                harness.query(fabric_ui::Role::Button, "Stop Syncing token").is_none()
            } {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("synced");
    }

    /// Add Variable is the header's primary action, asking for the key in a dialog with the keys used elsewhere
    /// offered as choices; one chosen is added to the scope shown.
    #[tokio::test(flavor = "multi_thread")]
    async fn add_variable_asks_in_a_dialog_with_keys_used_elsewhere_offered() {
        let (app, _dir) = project().await;
        taskproxy::commands::from_window(&app, "taskproxy", "get_app_data", Args::default()).await.unwrap();
        let shown = std::sync::Arc::new(std::sync::Mutex::new(Variables::new(app.clone(), Arc::new(|| {}))));
        shown.lock().unwrap().set(Scope::Global, "API_URL", "https://example.com");
        let drawn = shown.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let mut v = drawn.lock().unwrap();
            v.scope = Scope::Project;
            v.scope_for = taskproxy::shell_view::project_variables(&v.app).map(|(id, _)| id).unwrap_or_default();
            v.ui(ui)
        });
        harness.set_size(fabric_ui::vec2(800.0, 800.0)).step();
        let (title, add) = (harness.get(fabric_ui::Role::Heading, "Variables").rect, harness.get(fabric_ui::Role::Button, "Add Variable").rect);
        assert!(add.min.x > title.max.x, "Add Variable at the header's right");
        assert!(harness.query(fabric_ui::Role::TextInput, "Key").is_none(), "no form on the panel");
        harness.click(fabric_ui::Role::Button, "Add Variable").steps(2);
        harness.get(fabric_ui::Role::Dialog, "Add Variable");
        tokio::time::timeout(Duration::from_secs(60), async {
            while {
                harness.step();
                harness.query(fabric_ui::Role::ToggleButton, "API_URL").is_none()
            } {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("offered in the dialog");
        harness.click(fabric_ui::Role::ToggleButton, "API_URL").steps(2);
        let buttons: Vec<_> = harness.all(fabric_ui::Role::Button).into_iter().filter(|b| b.label == "Add Variable").collect();
        let primary = buttons.iter().max_by(|a, b| a.rect.min.y.total_cmp(&b.rect.min.y)).unwrap().rect;
        harness.click_at(primary.center()).steps(2);
        tokio::time::timeout(Duration::from_secs(60), async {
            while !taskproxy::shell_view::project_variables(&app).is_some_and(|(_, d)| d.iter().any(|d| key_of(d) == "API_URL")) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("added to the project");
        assert!(!shown.lock().unwrap().adding, "the dialog closed");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn project_values_belong_to_the_environment_chosen_and_global_ones_are_defined_as_secrets()
     {
        let (app, _dir) = project().await;
        let mut v = Variables::new(app.clone(), Arc::new(|| {}));
        v.add(Scope::Project, "name");
        until(&mut v, |v| v.project_rows().len() == 1).await;
        v.set(Scope::Project, "name", "Erik");
        until(&mut v, |v| {
            v.project_rows() == vec![(String::from("name"), String::from("Erik"))]
        })
        .await;
        // A second environment: its own values, and the first's kept
        v.manage(EnvChange::Add(String::from("prod")));
        until(&mut v, |v| v.environments().0.len() == 2).await;
        v.choose_environment("prod");
        until(&mut v, |v| v.environments().1 == "prod").await;
        assert_eq!(
            v.project_rows(),
            vec![(String::from("name"), String::new())]
        );
        v.set(Scope::Project, "name", "Prod");
        until(&mut v, |v| v.project_rows()[0].1 == "Prod").await;
        v.choose_environment("dev");
        until(&mut v, |v| v.project_rows()[0].1 == "Erik").await;
        // Renamed, then the one chosen deleted: the other is chosen
        v.manage(EnvChange::Rename(
            String::from("prod"),
            String::from("live"),
        ));
        until(&mut v, |v| {
            v.environments().0.iter().any(|e| e["name"] == "live")
        })
        .await;
        v.manage(EnvChange::Delete(String::from("dev")));
        until(&mut v, |v| v.environments().1 == "live").await;
        assert_eq!(v.project_rows()[0].1, "Prod");
        // The one deleted is gone, and the project's own values (what scripts get) are the one chosen's (2026-12-09:
        // a second patch, made before the first landed, put it back, or left its values in the project)
        until(&mut v, |v| {
            v.environments().0.len() == 1
                && v.data("_activeEnvironment") == json!("live")
                && v.data("name") == json!("Prod")
        })
        .await;
        // Global: a value set with no definition is defined as a secret
        v.set(Scope::Global, "token", "abc");
        until(&mut v, |v| {
            v.global_rows() == vec![(String::from("token"), String::from("abc"))]
        })
        .await;
        // (Shown as made at once: what's kept once it lands)
        landed().await;
        assert_eq!(
            taskproxy::shell_view::app_variables(&app),
            vec!["token|secret|"]
        );
        v.delete(Scope::Global, "token");
        until(&mut v, |v| v.global_rows().is_empty()).await;
        // A page value copied to the project
        v.copy_to(Scope::Project, "port", "8080");
        until(&mut v, |v| {
            v.project_rows()
                .iter()
                .any(|(k, val)| k == "port" && val == "8080")
        })
        .await;
    }

    /// A key the global scope has is offered in the project's with a click, and added there.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_key_used_elsewhere_is_added_with_a_click() {
        let (app, _dir) = project().await;
        taskproxy::commands::from_window(&app, "taskproxy", "get_app_data", Args::default()).await.unwrap();
        let shown = std::sync::Arc::new(std::sync::Mutex::new(Variables::new(app.clone(), Arc::new(|| {}))));
        shown.lock().unwrap().set(Scope::Global, "API_URL", "https://example.com");
        let drawn = shown.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let mut v = drawn.lock().unwrap();
            v.scope = Scope::Project;
            v.scope_for = taskproxy::shell_view::project_variables(&v.app).map(|(id, _)| id).unwrap_or_default();
            v.ui(ui)
        });
        harness.set_size(fabric_ui::vec2(800.0, 800.0)).step();
        tokio::time::timeout(Duration::from_secs(60), async {
            while {
                harness.step();
                harness.query(fabric_ui::Role::Button, "Add API_URL").is_none()
            } {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("offered");
        harness.click(fabric_ui::Role::Button, "Add API_URL").step();
        tokio::time::timeout(Duration::from_secs(60), async {
            while !taskproxy::shell_view::project_variables(&app).is_some_and(|(_, d)| d.iter().any(|d| key_of(d) == "API_URL")) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("added to the project");
    }
}
