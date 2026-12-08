//! The native Variables tool (the Hybrid Native UI Plan's Phase 3), as the web one (`wc/var-manager.js`) has it:
//! which scopes are used (`app-env-page-enabled`, `app-env-project-enabled`, `app-env-global-enabled`), and the
//! Page, Project and Global variables with their values, shown hidden until edited. Project values belong to the
//! project's environment chosen (`_environments`, `_activeEnvironment` in its data), which can be added, renamed
//! and deleted. Page variables are the page's own, which the webview reports (`UiMessage::PageVariables`) and sets.
//! Project and global variables each have a Sync switch, and their scope one for all of them (`sync.rs`).

use fabric_ui::{Ui, Variant};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// The global keys never listed: the app's own.
fn hidden_global(key: &str) -> bool {
    key.starts_with("app-")
        || key.starts_with("page-")
        || key == "webui-version"
        || key == "app-home-source"
}

/// Tokens, never copied into an environment.
const PAT_KEYS: [&str; 2] = ["git_pat", "github_pat"];

/// A value shown hidden: its first and last three characters, when it's longer than six.
pub fn masked(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= 6 {
        return value.to_string();
    }
    format!(
        "{}***{}",
        chars[..3].iter().collect::<String>(),
        chars[chars.len() - 3..].iter().collect::<String>()
    )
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
    pub managing: bool,
    pub new_env: String,
    /// Environments being renamed: their new names, by their names now.
    pub renames: Map<String, Value>,
    pub note: Option<(String, Variant)>,
    /// Which variables sync with your other computers (`sync.rs`).
    pub sync: crate::sync::SyncView,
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
            new_env: String::new(),
            renames: Map::new(),
            note: None,
            sync,
        }
    }

    fn call(&self, name: &str, args: Value, done: Option<String>) {
        let (app, inbox, wake, name) = (
            self.app.clone(),
            self.inbox.clone(),
            self.wake.clone(),
            name.to_string(),
        );
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => {
                    taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await
                }
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(result.map(|_| done.unwrap_or_default()));
            }
            wake();
        });
    }

    fn patch_app(&self, patch: Value, done: Option<String>) {
        self.call(
            "patch_app_data",
            json!({ "patch": patch, "screen": "native-variables" }),
            done,
        );
    }

    fn patch_project(&self, patch: Value, done: Option<String>) {
        let Some((id, _)) = taskproxy::shell_view::project_variables(&self.app) else {
            return;
        };
        self.call(
            "patch_project_data",
            json!({ "id": id, "patch": patch, "screen": "native-variables" }),
            done,
        );
    }

    fn data(&self, key: &str) -> Value {
        taskproxy::shell_view::project_value(&self.app, key)
            .map(|(_, v)| v)
            .unwrap_or(Value::Null)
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
        let Some((_, definitions)) = taskproxy::shell_view::project_variables(&self.app) else {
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
        sorted(taskproxy::shell_view::app_variables(&self.app))
            .iter()
            .filter(|d| !hidden_global(key_of(d)))
            .map(|d| {
                let key = key_of(d).to_string();
                let value = taskproxy::shell_view::app_value(&self.app, &key)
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
                let mut definitions = taskproxy::shell_view::app_variables(&self.app);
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
                    taskproxy::shell_view::project_variables(&self.app)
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
                let mut definitions = taskproxy::shell_view::app_variables(&self.app);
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
            let Some((_, mut definitions)) = taskproxy::shell_view::project_variables(&self.app)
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
            let mut definitions = taskproxy::shell_view::app_variables(&self.app);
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
                let Some((_, definitions)) = taskproxy::shell_view::project_variables(&self.app)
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
                let definitions: Vec<String> = taskproxy::shell_view::app_variables(&self.app)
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
        let (mut environments, active) = self.environments();
        if name == active {
            return;
        }
        let Some((_, definitions)) = taskproxy::shell_view::project_variables(&self.app) else {
            return;
        };
        let keys: Vec<String> = definitions
            .iter()
            .map(|d| key_of(d).to_string())
            .filter(|k| !PAT_KEYS.contains(&k.as_str()))
            .collect();
        for env in environments
            .iter_mut()
            .filter(|e| e["name"] == active.as_str())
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
        self.patch_project(json!({ "set": set, "remove": remove }), None);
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
            EnvChange::Delete(name) => {
                if environments.len() <= 1 {
                    return;
                }
                environments.retain(|e| e["name"] != name.as_str());
                if active == name {
                    // (The first is chosen, and its values loaded)
                    active = environments[0]["name"]
                        .as_str()
                        .unwrap_or("dev")
                        .to_string();
                    self.patch_project(json!({ "set": { "_environments": environments, "_activeEnvironment": name } }), None);
                    self.choose_environment(&active);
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
        ui.heading("Variable Manager");
        ui.horizontal_wrapped(|ui| {
            ui.label("Enabled");
            for (key, label) in [
                ("app-env-page-enabled", "Page"),
                ("app-env-project-enabled", "Project"),
                ("app-env-global-enabled", "Global"),
            ] {
                let mut on = taskproxy::shell_view::app_value(&self.app, key)
                    .as_bool()
                    .unwrap_or(true);
                if ui.toggle(&mut on, label).changed() {
                    self.patch_app(json!({ "set": { key: on } }), None);
                }
            }
        });
        if let Some((note, variant)) = self.note.clone() {
            let variant = match variant {
                Variant::Success => "success",
                Variant::Error => "danger",
                Variant::Warning => "warning",
                _ => "info",
            };
            if crate::widgets::alert(ui, &note, variant, true) {
                self.note = None;
            }
        }
        // The tab last shown in this project, read back when the project opens
        let project = taskproxy::shell_view::project_variables(&self.app).map(|(id, _)| id).unwrap_or_default();
        if project != self.scope_for {
            self.scope_for = project;
            if let Some(at) = SCOPE_NAMES.iter().position(|n| self.data(SCOPE_KEY) == *n) {
                self.scope = SCOPES[at];
            }
        }
        let mut at = SCOPES.iter().position(|s| *s == self.scope).unwrap_or(1);
        if ui.tabs(&mut at, &["Page", "Project", "Global"]).changed() {
            self.scope = SCOPES[at];
            self.editing = None;
            self.patch_project(json!({ "set": { SCOPE_KEY: SCOPE_NAMES[at] } }), None);
        }
        self.ask_ui(ui);
        match self.scope {
            Scope::Page => {
                let rows = self.page.clone();
                self.rows_ui(ui, Scope::Page, &rows);
            }
            Scope::Project => {
                if taskproxy::shell_view::project_variables(&self.app).is_none() {
                    ui.weak("Open a project to see its variables.");
                    return;
                }
                self.environments_ui(ui);
                self.sync.scope_ui(ui, true);
                ui.horizontal(|ui| {
                    // (The field, then Add to its right, as the web one's)
                    key_field(ui, &mut self.new_project_key);
                    let key = self.new_project_key.clone();
                    let r = ui.add_enabled(!key.trim().is_empty(), |ui| crate::widgets::button(ui, "Add", "success"));
                    ui.tooltip(&r, if key.trim().is_empty() { "Type a key to add" } else { "Add the variable" });
                    if r.clicked() {
                        self.add(Scope::Project, &key);
                    }
                });
                let rows = self.project_rows();
                self.rows_ui(ui, Scope::Project, &rows);
            }
            Scope::Global => {
                self.sync.scope_ui(ui, false);
                ui.horizontal(|ui| {
                    // (The field, then Add to its right, as the web one's)
                    key_field(ui, &mut self.new_global_key);
                    let key = self.new_global_key.clone();
                    let r = ui.add_enabled(!key.trim().is_empty(), |ui| crate::widgets::button(ui, "Add", "success"));
                    ui.tooltip(&r, if key.trim().is_empty() { "Type a key to add" } else { "Add the variable" });
                    if r.clicked() {
                        self.add(Scope::Global, &key);
                    }
                });
                let rows = self.global_rows();
                self.rows_ui(ui, Scope::Global, &rows);
            }
        }
        ui.add_space(8.0);
        ui.scroll_area("variables-help", f32::INFINITY, |ui| crate::webui_md::help(ui, "d/help/variable_management.md"));
    }

    fn environments_ui(&mut self, ui: &mut Ui) {
        let (environments, active) = self.environments();
        let names: Vec<String> = environments
            .iter()
            .filter_map(|e| e["name"].as_str().map(String::from))
            .collect();
        ui.horizontal_wrapped(|ui| {
            let labels: Vec<&str> = names.iter().map(String::as_str).collect();
            let mut at = names.iter().position(|n| *n == active).unwrap_or(0);
            if crate::widgets::select(ui, "Environment:", &mut at, &labels).changed() {
                let name = names[at].clone();
                self.choose_environment(&name);
            }
            let r = crate::widgets::button(ui, if self.managing { "Done" } else { "Manage" }, "primary");
            ui.tooltip(&r, "Manage Environments");
            if r.clicked() {
                self.managing = !self.managing;
            }
        });
        if !self.managing {
            return;
        }
        ui.heading("Manage Environments");
        // Where the project's websites (in its pages) keep their data: apart for each environment, or shared
        let mut shared = usize::from(self.data("_siteDataShared") == Value::Bool(true));
        ui.label("Websites in this project's pages keep their sign-ins and data");
        if ui.segmented(&mut shared, &["Apart for each environment", "Shared by every environment"]).changed() {
            self.patch_project(json!({ "set": { "_siteDataShared": shared == 1 } }), None);
        }
        let mut change = None;
        for name in &names {
            ui.horizontal_wrapped(|ui| {
                let mut text = self
                    .renames
                    .get(name)
                    .and_then(Value::as_str)
                    .unwrap_or(name)
                    .to_string();
                if ui
                    .text_edit(&mut text, &format!("Name of {name}"))
                    .changed()
                {
                    self.renames
                        .insert(name.clone(), Value::String(text.clone()));
                }
                let renamed = !text.trim().is_empty() && text != *name;
                if ui
                    .add_enabled(names.len() > 1, |ui| {
                        ui.small_button(&format!("Delete {name}"))
                    })
                    .clicked()
                {
                    change = Some(EnvChange::Delete(name.clone()));
                }
                if ui
                    .add_enabled(renamed, |ui| ui.small_button(&format!("Save {name}")))
                    .clicked()
                {
                    change = Some(EnvChange::Rename(name.clone(), text.clone()));
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.text_edit(&mut self.new_env, "New Environment Name");
            if ui
                .add_enabled(!self.new_env.trim().is_empty(), |ui| ui.button("Add New"))
                .clicked()
            {
                change = Some(EnvChange::Add(self.new_env.clone()));
            }
        });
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
            let name = match scope {
                Scope::Page => "Page",
                Scope::Project => "Project",
                Scope::Global => "Global",
            };
            ui.weak(&format!("No {name} variables defined."));
            return;
        }
        let mut copy = None;
        // The help below the list, as the web Variables has it
        let row_h = ui.theme().row_height + 6.0 + ui.theme().item_spacing.y;
        let list_h = (rows.len() as f32 * row_h + 4.0).min((ui.available_height() * 0.45).max(row_h * 3.0));
        ui.scroll_area(("variables", scope as u8), list_h, |ui| {
            for (key, value) in rows {
                // The key, its value, then what can be done with it, as the web one's row
                let row_h = ui.theme().row_height + 6.0;
                let row = ui.allocate(fabric_ui::vec2(ui.available_width(), row_h));
                // (A synced scope's rows have the Sync switch too)
                let syncs = scope != Scope::Page && self.sync.variable(scope == Scope::Project, key).is_some();
                let icons = match scope {
                    Scope::Page => 3,
                    Scope::Project => 4,
                    Scope::Global => 3,
                } as f32
                    + if syncs { 1.0 } else { 0.0 };
                let icon = 28.0;
                let key_w = ((row.width() - icons * (icon + 4.0)) * 0.42).max(60.0);
                let value_w = (row.width() - icons * (icon + 4.0) - key_w - 8.0).max(60.0);
                let key_rect = fabric_ui::Rect::from_min_size(row.min, fabric_ui::vec2(key_w, row_h));
                {
                    let bg = ui.theme().header_bg;
                    ui.paint_rect(key_rect, bg, ui.theme().radius);
                    let mut k = ui.child_ui(key_rect.expand(-3.0), fabric_ui::Direction::Vertical);
                    k.label(key);
                }
                let value_rect = fabric_ui::Rect::from_min_size(fabric_ui::vec2(key_rect.max.x + 4.0, row.min.y + 3.0), fabric_ui::vec2(value_w, row_h - 6.0));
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
                let actions = fabric_ui::Rect::from_min_max(fabric_ui::vec2(value_rect.max.x + 4.0, row.min.y + (row_h - icon) / 2.0), row.max);
                let mut a = ui.child_ui(actions, fabric_ui::Direction::Horizontal { wrap: false });
                let button = |a: &mut Ui, name: &str, label: &str, tip: &str, theme: &str| {
                    let spec = format!("circle_{name}|backing|theme:{theme}");
                    let clicked = crate::icons::button_tip(a, &spec, icon, label, tip).clicked();
                    a.add_space(4.0);
                    clicked
                };
                if scope == Scope::Page && button(&mut a, "folder", &format!("Copy {key} to Project"), "Copy Value to Project Scope", "info") {
                    self.copy_to(Scope::Project, key, value);
                }
                if scope != Scope::Global && button(&mut a, "globe", &format!("Copy {key} to Global"), "Copy Value to Global Scope", "info") {
                    self.copy_to(Scope::Global, key, value);
                }
                if syncs && self.sync.row_button(&mut a, scope == Scope::Project, key, icon) {
                    a.add_space(4.0);
                }
                if scope != Scope::Page {
                    if button(&mut a, "eraser", &format!("Clear {key}"), "Clear Value", "warning") {
                        self.ask = Some(Ask::Clear(scope, key.clone()));
                    }
                    if button(&mut a, "trash", &format!("Delete {key}"), "Delete Variable", "danger") {
                        self.ask = Some(Ask::Delete(scope, key.clone()));
                    }
                }
                if button(&mut a, "copy", &format!("Copy {key}"), "Copy Value to Clipboard", "info") {
                    copy = Some(value.clone());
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
}

/// The scope tabs, in order, and their names as each project keeps the one last shown (`_varScope`).
const SCOPES: [Scope; 3] = [Scope::Page, Scope::Project, Scope::Global];
const SCOPE_NAMES: [&str; 3] = ["page", "project", "global"];
const SCOPE_KEY: &str = "_varScope";

/// The new variable's Key field, leaving the Add button after it its room on the row.
fn key_field(ui: &mut Ui, key: &mut String) {
    let theme = ui.theme().clone();
    let add_w = ui.layout_text("Add", theme.text_size, None).size.x + theme.button_padding.x * 2.0 + theme.item_spacing.x;
    let rect = fabric_ui::Rect::from_min_size(ui.cursor(), fabric_ui::vec2((ui.available_width() - add_w).max(60.0), theme.row_height));
    let mut field = ui.child_ui(rect, fabric_ui::Direction::Vertical);
    field.text_edit(key, "Key");
    drop(field);
    ui.allocate(rect.size());
}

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
        assert!(hidden_global("app-theme") && !hidden_global("token"));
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
        tokio::time::timeout(Duration::from_secs(10), async {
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
        tokio::time::timeout(Duration::from_secs(10), async {
            while !done(v) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the services answered");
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
        tokio::time::timeout(Duration::from_secs(10), async {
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
        tokio::time::timeout(Duration::from_secs(10), async {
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
        tokio::time::timeout(Duration::from_secs(10), async {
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

    #[test]
    fn the_add_button_sits_to_the_right_of_its_key_field() {
        let mut harness = fabric_ui::Harness::new(|ui| {
            ui.horizontal(|ui| {
                let mut key = String::new();
                key_field(ui, &mut key);
                crate::widgets::button(ui, "Add", "success");
            });
        });
        harness.set_size(fabric_ui::vec2(500.0, 200.0)).step();
        let field = harness.get(fabric_ui::Role::TextInput, "Key").rect;
        let add = harness.get(fabric_ui::Role::Button, "Add").rect;
        assert!(add.min.x >= field.max.x && (add.center().y - field.center().y).abs() < 4.0, "{field:?} {add:?}");
        assert!(add.max.x <= 500.5 && field.width() > 300.0, "the field takes the rest of the row");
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
        // Global: a value set with no definition is defined as a secret
        v.set(Scope::Global, "token", "abc");
        until(&mut v, |v| {
            v.global_rows() == vec![(String::from("token"), String::from("abc"))]
        })
        .await;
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
}
