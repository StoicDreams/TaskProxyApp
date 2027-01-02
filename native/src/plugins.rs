//! The Tools drawer's Plugins tab, as the web one is (`plugins-drawer.js`, `plugin-manager.js`,
//! `plugin-settings.js`): Installed (each plugin's state, Update, Turn on or off, Remove, its settings for the open
//! project, and what it can reach), Available (the catalog, with Install or Update), and From a folder. Settings belong
//! to projects: one project uses a sign-in, perhaps one another project uses; secrets are typed as dots and never come
//! back. The Languages tab beside it is `languages.rs`.

use crate::widgets::PADDING;
use fabric_ui::widgets::{SplitOptions, SplitPane};
use fabric_ui::{CursorIcon, Direction, Rect, Response, Role, Sense, Ui, vec2};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// The tabs as each project keeps the one last shown.
const TAB_IDS: [&str; 3] = ["installed", "available", "folder"];

/// Whether version `a` is newer than `b`, both as 1.2.3.
pub fn is_newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> { v.split('.').map(|p| p.trim().parse().unwrap_or(0)).collect() };
    let (x, y) = (parts(a), parts(b));
    for i in 0..3 {
        let (p, q) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if p != q {
            return p > q;
        }
    }
    false
}

/// What a plugin may reach, in plain words, as the web manager lists it.
pub fn permissions(manifest: &Value) -> Vec<String> {
    let p = &manifest["permissions"];
    let mut out = Vec::new();
    let hosts: Vec<&str> = p["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !hosts.is_empty() {
        out.push(format!("Connect to {}", hosts.join(", ")));
    }
    let vars: Vec<String> = p["variables"].as_array().into_iter().flatten().map(|v| v["label"].as_str().or(v["key"].as_str()).unwrap_or_default().to_string()).collect();
    if !vars.is_empty() {
        out.push(format!("Read its settings: {}", vars.join(", ")));
    }
    for git in p["git"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        out.push(match git {
            "currentBranch" => String::from("Read the current branch"),
            "createBranch" => String::from("Create a branch when you click its button"),
            "remotes" => String::from("Read the project's repos and their remote addresses"),
            "commitMessage" => String::from("Add a line to your commit message when you click its button"),
            other => other.to_string(),
        });
    }
    for ai in p["ai"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        out.push(match ai {
            "write" => String::from("Send text to your AI provider, when you turn AI on for plugins"),
            other => other.to_string(),
        });
    }
    for tasks in p["tasks"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        out.push(match tasks {
            "read" => String::from("Read the open project's problems, solutions, stories and your tasks"),
            "write" => String::from("Add, change, publish and delete them"),
            other => other.to_string(),
        });
    }
    for service in p["account"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        out.push(match service {
            "task-story" => String::from("Use Task Story as you, with your Stoic Dreams sign-in, which it never sees"),
            other => other.to_string(),
        });
    }
    out.push(format!("Save its own data, and files in the open project's .taskproxy/plugins/{} folder", manifest["id"].as_str().unwrap_or_default()));
    out
}

/// A plugin's name, as its manifest gives it, or its id.
fn name_of(plugin: &Value) -> String {
    plugin["manifest"]["name"].as_str().or(plugin["name"].as_str()).or(plugin["id"].as_str()).unwrap_or_default().to_string()
}

enum Incoming {
    /// The plugins and the catalog, for read `ask`.
    Loaded { ask: u64, plugins: Vec<Value>, catalog: Option<Vec<Value>> },
    /// A plugin's settings, for the project open when they were asked, and the read that asked.
    Settings(Option<String>, String, u64, Value),
    Inspected { folder: String, manifest: Value },
    Note(&'static str, String, &'static str),
    /// The settings typed saved, or why not.
    Saved(Result<(), String>),
    /// A change made (an install, a switch): its note, then the plugins read again, only once it's done (read at the
    /// same time, the list came back before an install had finished, without the plugin just installed).
    Changed(&'static str, String, &'static str),
}

/// An install waiting for its confirmation: what it is, and from where.
#[derive(Clone)]
enum Pending {
    Catalog(Value),
    Folder(String, Value),
}

pub struct Plugins {
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    plugins: Vec<Value>,
    catalog: Option<Vec<Value>>,
    loaded: bool,
    asked: bool,
    pub chosen_installed: Option<String>,
    pub chosen_available: Option<String>,
    /// The chosen plugin's settings for the open project, as read.
    settings: Option<(String, Value)>,
    /// What's typed into its settings, by key.
    typed: Map<String, Value>,
    pub sign_in_choice: usize,
    pub notes: std::collections::HashMap<&'static str, (String, &'static str)>,
    pending: Option<Pending>,
    pub confirm_remove: Option<String>,
    /// The tabs show just their icons (Web UI's tabs' toggle).
    pub tab_icons: bool,
    /// The tab shown, kept with the project (`_pluginsTab`).
    tab: usize,
    kept_tab: crate::kept_tab::KeptTab,
    /// A plugin's settings for the open project changed, for the nav to list its pages again.
    pub changed: bool,
    /// The project the settings shown, and those typed, are for.
    for_project: Option<String>,
    /// The last read of the plugins, and of the chosen plugin's settings: only its answer is taken, so an older one
    /// landing later can't bring back what changed since (2026-12-10).
    load_ask: u64,
    settings_ask: u64,
    /// What Save sent, while it's saved (`Sending`), then once saved (`Saved`): what's typed stays shown until the
    /// settings read after the save have it, and only what was saved is taken out of what's typed then (2026-12-10:
    /// cleared as Save was clicked, the fields showed the old values until the save landed, and a save that failed
    /// lost what was typed).
    sent: Option<(bool, Map<String, Value>)>,
}

impl Plugins {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Plugins {
        Plugins {
            app,
            inbox: Arc::default(),
            wake,
            plugins: Vec::new(),
            catalog: None,
            loaded: false,
            asked: false,
            chosen_installed: None,
            chosen_available: None,
            settings: None,
            typed: Map::new(),
            sign_in_choice: 0,
            notes: std::collections::HashMap::new(),
            pending: None,
            confirm_remove: None,
            tab_icons: false,
            tab: 0,
            kept_tab: crate::kept_tab::KeptTab::new("_pluginsTab"),
            changed: false,
            for_project: None,
            load_ask: 0,
            settings_ask: 0,
            sent: None,
        }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Option<Incoming> + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Some(item) = then(result)
                && let Ok(mut inbox) = inbox.lock()
            {
                inbox.push(item);
            }
            wake();
        });
    }

    /// Reads the installed plugins and the catalog again.
    pub fn load(&mut self) {
        self.asked = true;
        self.load_ask += 1;
        let this_read = self.load_ask;
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let ask = |name: &'static str| {
                let app = app.clone();
                async move { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, Args::new(json!({}))?).await }
            };
            let plugins = ask("plugin_list").await.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
            let catalog = ask("plugin_catalog").await.ok().and_then(|v| v.as_array().cloned());
            if let Ok(mut i) = inbox.lock() {
                i.push(Incoming::Loaded { ask: this_read, plugins, catalog });
            }
            wake();
        });
    }

    /// Reads plugin `id`'s settings for the open project. What's typed is for the plugin shown, so it goes when
    /// another plugin's are read.
    fn read_settings(&mut self, id: &str) {
        if self.settings.as_ref().is_none_or(|(shown, _)| shown != id) {
            self.typed.clear();
            self.sent = None;
        }
        self.settings_ask += 1;
        let (id, ask) = (id.to_string(), self.settings_ask);
        let project = self.for_project.clone();
        self.call("plugin_settings", json!({ "id": id }), move |r| r.ok().map(|v| Incoming::Settings(project, id, ask, v)));
    }

    /// Settings belong to a project: another opened, what was shown and typed for the one before goes (typed there,
    /// it could be saved for this one), and the chosen plugin's are read for this one.
    fn follow_project(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project == self.for_project {
            return;
        }
        self.for_project = project;
        self.typed.clear();
        self.sent = None;
        self.settings = None;
        self.notes.remove("settings");
        self.notes.remove("save");
        if let Some(id) = self.chosen_installed.clone() {
            self.read_settings(&id);
        }
    }

    fn note(&mut self, part: &'static str, text: impl Into<String>, variant: &'static str) {
        self.notes.insert(part, (text.into(), variant));
    }

    fn receive(&mut self, item: Incoming) {
        match item {
            Incoming::Loaded { ask, .. } if ask != self.load_ask => {}
            Incoming::Loaded { plugins, catalog, .. } => {
                self.plugins = plugins;
                self.catalog = catalog;
                self.loaded = true;
                if !self.plugins.iter().any(|p| p["id"].as_str() == self.chosen_installed.as_deref()) {
                    self.chosen_installed = self.plugins.first().and_then(|p| p["id"].as_str()).map(String::from);
                }
                if let Some(id) = self.chosen_installed.clone() {
                    self.read_settings(&id);
                }
            }
            Incoming::Settings(project, id, ask, view) => {
                if ask == self.settings_ask && self.chosen_installed.as_deref() == Some(id.as_str()) && project == self.for_project {
                    self.settings = Some((id, view));
                    // (What was saved is shown as read now; what was typed since stays)
                    if let Some((true, sent)) = self.sent.take() {
                        self.typed.retain(|key, value| sent.get(key) != Some(value));
                    }
                }
            }
            Incoming::Inspected { folder, manifest } => self.pending = Some(Pending::Folder(folder, manifest)),
            Incoming::Note(part, text, variant) => {
                // (Settings saved or cleared may set the project up for the plugin, or no longer)
                let saved = matches!(part, "settings" | "save") && variant == "success";
                self.changed |= saved;
                self.note(part, text, variant);
                // (Read again once the change is made: read beside it, the settings could come back as they were)
                if saved && let Some(id) = self.chosen_installed.clone() {
                    self.read_settings(&id);
                }
            }
            Incoming::Saved(result) => {
                // (Once saved, what was sent goes from what's typed when the settings read again have it)
                self.sent = self.sent.take().filter(|_| result.is_ok()).map(|(_, sent)| (true, sent));
                self.receive(match result {
                    Ok(()) => Incoming::Note("save", String::from("Settings saved."), "success"),
                    Err(err) => Incoming::Note("save", format!("Settings weren't saved: {err}"), "danger"),
                });
            }
            Incoming::Changed(part, text, variant) => {
                // (The nav's plugin pages read again too)
                self.changed |= variant == "success";
                self.note(part, text, variant);
                self.load();
            }
        }
    }

    /// A plugin page's setup for the open project, as the page shows it when the plugin isn't set up there: true
    /// once a change was saved, so the page loads again.
    pub fn setup_ui(&mut self, ui: &mut Ui, id: &str) -> bool {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        let mut saved = false;
        for item in items {
            saved |= matches!(item, Incoming::Note("settings" | "save", _, "success") | Incoming::Saved(Ok(())));
            self.receive(item);
        }
        self.follow_project();
        if self.chosen_installed.as_deref() != Some(id) {
            self.chosen_installed = Some(id.to_string());
            self.settings = None;
            self.read_settings(id);
        }
        self.settings_ui(ui, id);
        saved
    }

    /// The updates the catalog has for installed plugins, by id.
    fn updates(&self) -> Vec<Value> {
        self.catalog
            .iter()
            .flatten()
            .filter(|entry| {
                entry["incompatible"].is_null()
                    && self.plugins.iter().any(|p| p["id"] == entry["id"] && is_newer(entry["version"].as_str().unwrap_or_default(), p["version"].as_str().unwrap_or_default()))
            })
            .cloned()
            .collect()
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            self.receive(item);
        }
        self.follow_project();
        if !self.asked {
            self.load();
        }
        ui.wrapped_label("Plugins add integrations to Task Proxy, such as Jira. Each one is installed for you on this computer, never by opening a project, and can only reach what it lists.");
        ui.add_space(PADDING * 0.5);
        if let Some((text, variant)) = self.notes.get("manager").cloned()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.notes.remove("manager");
        }
        if let Some(pending) = self.pending.clone() {
            self.confirm_ui(ui, &pending);
        }
        let updates = self.updates();
        self.kept_tab.restore(&self.app, &TAB_IDS, &mut self.tab);
        let mut tab = self.tab;
        let installed = format!("Installed ({})", self.plugins.len());
        let available = match updates.len() {
            0 => String::from("Available"),
            1 => String::from("Available (1 update)"),
            n => format!("Available ({n} updates)"),
        };
        let tabs = [(installed.as_str(), "cloud_puzzle-piece"), (available.as_str(), "download"), ("From a folder", "folder-open")];
        if crate::widgets::web_tabs(ui, &mut tab, &tabs, &mut self.tab_icons, "secondary") {
            self.tab = tab;
            self.kept_tab.keep(&self.app, TAB_IDS[tab]);
        }
        // What the tab shows, in Web UI's tabs' frame, a padding below the bar (`.plugin-tab-content`)
        let top = ui.cursor().y;
        ui.add_space(PADDING);
        match tab {
            0 => self.installed_ui(ui, &updates),
            1 => self.available_ui(ui),
            _ => {
                crate::widgets::inset(ui, PADDING, PADDING, |ui| self.folder_ui(ui));
            }
        }
        crate::widgets::tab_frame(ui, top, "secondary");
    }

    /// A list of plugins beside the one chosen (the web manager's `webui-split-panes`, 35% for the list, each at least
    /// 220 points): too narrow for both, the chosen one covers the list, and the strip beside it brings the list back.
    fn split_ui(&mut self, ui: &mut Ui, key: &'static str, list_label: &str, list: impl FnOnce(&mut Plugins, &mut Ui) -> bool, detail: impl FnOnce(&mut Plugins, &mut Ui)) {
        // (Down to the bottom of what shows, so each pane scrolls by itself)
        let height = (ui.clip_rect().max.y - ui.cursor().y - PADDING * 2.0).max(320.0);
        let width = ui.available_width();
        let me = std::cell::RefCell::new(self);
        let options = SplitOptions::horizontal(list_label, (width * 0.35).max(220.0)).min(220.0, 220.0).height(height);
        let shown = ui.split_collapsing(
            key,
            options,
            (list_label, "Details"),
            false,
            |ui| {
                // (`.plugin-picker`: a little room round the list, none on the left)
                ui.scroll_area((key, "list"), f32::INFINITY, |ui| crate::widgets::inset(ui, 0.0, PADDING, |ui| list(&mut me.borrow_mut(), ui)))
            },
            |ui| {
                // (`.plugin-detail`: 0.75em in from the list, 0.25em from the edge)
                ui.scroll_area((key, "detail"), f32::INFINITY, |ui| crate::widgets::inset(ui, 12.0, 4.0, |ui| detail(&mut me.borrow_mut(), ui)));
            },
        );
        // Chosen from the list while it shows alone, the chosen plugin shows in its place
        if shown.first == Some(true) && shown.alone == Some(SplitPane::First) {
            ui.show_split_pane(key, SplitPane::Second);
        }
    }

    /// Installed: each plugin with its state, beside the one chosen in full.
    fn installed_ui(&mut self, ui: &mut Ui, updates: &[Value]) {
        if !self.loaded {
            crate::widgets::inset(ui, PADDING, PADDING, |ui| ui.weak("Reading the plugins…"));
            return;
        }
        if self.plugins.is_empty() {
            let browse = crate::widgets::inset(ui, PADDING, PADDING, |ui| {
                crate::layout::empty_state(ui, "No plugins yet", "Plugins add integrations to Task Proxy, such as Jira. Install one from those available.", Some(crate::widgets::Action::icon("Browse Available", "download", "success")))
            });
            if browse {
                self.tab = 1;
                self.kept_tab.keep(&self.app, TAB_IDS[1]);
            }
            return;
        }
        let updates = updates.to_vec();
        let list_updates = updates.clone();
        self.split_ui(
            ui,
            "plugins-installed",
            "Installed plugins",
            move |me, ui| {
                let mut picked = false;
                let list = ui.make_id("installed-list");
                let start = ui.cursor();
                ui.access_node(list, Rect::from_min_size(start, vec2(ui.available_width(), 0.0)), Role::ListBox, "Installed plugins");
                ui.with_access_parent(list, |ui| for plugin in me.plugins.clone() {
                    let id = plugin["id"].as_str().unwrap_or_default().to_string();
                    let mut states: Vec<(&str, &str)> = Vec::new();
                    if plugin["manifest"].is_null() {
                        states.push(("Can't be read", "danger"));
                    } else if !plugin["enabled"].as_bool().unwrap_or(false) {
                        states.push(("Turned off", "secondary"));
                    } else if plugin["configured"].as_bool().unwrap_or(false) {
                        states.push(("Set up here", "success"));
                    } else {
                        states.push(("Not set up here", "info"));
                    }
                    if list_updates.iter().any(|u| u["id"] == plugin["id"]) {
                        states.push(("Update", "primary"));
                    }
                    let chosen = me.chosen_installed.as_deref() == Some(id.as_str());
                    let icon = plugin["manifest"]["icon"].as_str().unwrap_or("cloud_puzzle-piece").to_string();
                    if pick_ui(ui, &icon, &name_of(&plugin), plugin["version"].as_str().unwrap_or_default(), &states, chosen).clicked() {
                        picked = true;
                        if !chosen {
                            me.chosen_installed = Some(id.clone());
                            me.settings = None;
                            me.read_settings(&id);
                        }
                    }
                });
                let end = ui.cursor().y;
                ui.set_access_rect(list, Rect::from_min_max(start, vec2(start.x + ui.available_width(), end)));
                picked
            },
            move |me, ui| {
                let Some(plugin) = me.plugins.iter().find(|p| p["id"].as_str() == me.chosen_installed.as_deref()).cloned() else { return };
                me.plugin_ui(ui, &plugin, &updates);
            },
        );
    }

    /// One installed plugin: its name and state, Update, Turn on or off, Remove, its settings here, and what it can do.
    fn plugin_ui(&mut self, ui: &mut Ui, plugin: &Value, updates: &[Value]) {
        let id = plugin["id"].as_str().unwrap_or_default().to_string();
        let name = name_of(plugin);
        let enabled = plugin["enabled"].as_bool().unwrap_or(false);
        // Its name, and its actions at the right: Turn on or off, Update (when there is one), and Remove last
        let update = updates.iter().find(|u| u["id"] == plugin["id"]).cloned();
        let update_text = update.as_ref().map(|u| format!("Update to v{}", u["version"].as_str().unwrap_or_default()));
        let mut actions = vec![crate::widgets::Action::icon(if enabled { "Turn off" } else { "Turn on" }, if enabled { "pause" } else { "play" }, "")];
        if let Some(text) = &update_text {
            actions.push(crate::widgets::Action::icon(text, "refresh", "primary"));
        }
        actions.push(crate::widgets::Action::icon("Remove", "trash", ""));
        let (_, pressed) = crate::widgets::action_row(
            ui,
            |ui| {
                ui.heading(&name);
            },
            &actions,
        );
        ui.horizontal_wrapped(|ui| {
            ui.weak(&format!("v{}", plugin["version"].as_str().unwrap_or_default()));
            let signed = plugin["signed"].as_bool().unwrap_or(false);
            crate::widgets::badge(ui, if signed { "Signed" } else { "From a folder" }, if signed { "success" } else { "warning" });
            if !enabled {
                crate::widgets::badge(ui, "Turned off", "secondary");
            }
        });
        ui.add_space(GAP);
        let manifest = &plugin["manifest"];
        if manifest.is_null() {
            crate::widgets::alert(ui, plugin["error"].as_str().unwrap_or("This plugin cannot be read."), "danger", false);
        } else if let Some(about) = manifest["description"].as_str() {
            ui.wrapped_label(about);
        }
        if pressed[0].clicked() {
            let msg = format!("{name} is turned {}.", if enabled { "off" } else { "on" });
            self.call("plugin_set_enabled", json!({ "id": id, "enabled": !enabled }), move |r| {
                Some(match r {
                    Ok(_) => Incoming::Changed("manager", msg, "success"),
                    Err(err) => Incoming::Changed("manager", err, "danger"),
                })
            });
        }
        if let Some(update) = update
            && pressed.len() == 3
            && pressed[1].clicked()
        {
            self.pending = Some(Pending::Catalog(update));
        }
        if pressed.last().is_some_and(|r| r.clicked()) {
            self.confirm_remove = Some(id.clone());
        }
        if self.confirm_remove.as_deref() == Some(id.as_str()) {
            let mut open = true;
            let answer = ui.confirm_dialog(&mut open, "Remove Plugin", &format!("Remove {name}, with its settings and saved data? You can install it again, but its settings are gone."), "Remove", "Cancel");
            if answer == Some(true) {
                // (Said once it's removed: said as it started, it said so of a plugin that then couldn't be)
                let msg = format!("{name} was removed.");
                self.call("plugin_remove", json!({ "id": id }), move |r| {
                    Some(match r {
                        Ok(_) => Incoming::Changed("manager", msg, "success"),
                        Err(err) => Incoming::Note("manager", err, "danger"),
                    })
                });
            }
            if answer.is_some() || !open {
                self.confirm_remove = None;
            }
        }
        if manifest.is_null() {
            return;
        }
        // Each project is set up for a plugin on its own (`.plugin-project`: a line above it)
        let has_settings = manifest["permissions"]["variables"].as_array().is_some_and(|v| !v.is_empty());
        crate::layout::section(ui, if has_settings { "Settings for This Project" } else { "Use in This Project" }, Some(if plugin["configured"].as_bool().unwrap_or(false) { "Set up" } else { "Not set up" }), |ui| self.settings_ui(ui, &id));
        crate::layout::section(ui, "It Can", None, |ui| permissions_ui(ui, manifest));
    }

    /// The plugin's settings for the open project, as `plugin-settings.js` draws them.
    fn settings_ui(&mut self, ui: &mut Ui, id: &str) {
        let Some((_, view)) = self.settings.clone().filter(|(i, _)| i == id) else {
            ui.weak("Reading its settings…");
            return;
        };
        if let Some((text, variant)) = self.notes.get("settings").cloned()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.notes.remove("settings");
        }
        let project = taskproxy::shell_view::open_project(&self.app).map(|p| p.name).unwrap_or_else(|| String::from("this project"));
        if !view["hasProject"].as_bool().unwrap_or(false) {
            ui.weak("Settings belong to a project. Open one to set this plugin up for it.");
            return;
        }
        let settings: Vec<Value> = view["settings"].as_array().cloned().unwrap_or_default();
        let sign_ins: Vec<Value> = view["signIns"].as_array().cloned().unwrap_or_default();
        let id_owned = id.to_string();
        // (Read again once it's done, by the note it gives: read beside it, the settings could come back as they were)
        let changed_then = |ok: String| move |r: Result<Value, String>| Some(match r {
            Ok(_) => Incoming::Note("settings", ok, "success"),
            Err(err) => Incoming::Note("settings", err, "danger"),
        });
        if settings.is_empty() {
            let used = view["used"].as_bool().unwrap_or(false);
            ui.weak(&if used { format!("This plugin is on for {project}.") } else { format!("This plugin is off for {project}, so it stays out of its menu. Turn it on to use it here.") });
            let (icon, text, theme) = if used { ("xmark", "Stop using it in this project", "secondary") } else { ("link", "Use in this project", "primary") };
            if crate::widgets::icon_button(ui, icon, text, theme).clicked() {
                self.call("plugin_use_in_project", json!({ "id": id_owned, "used": !used }), changed_then(format!("Turned {} for {project}.", if used { "off" } else { "on" })));
            }
            return;
        }
        if let Some(sign_in) = view["signIn"].as_str() {
            let others = sign_ins.iter().find(|s| s["id"] == sign_in).and_then(|s| s["projects"].as_u64()).unwrap_or(1).saturating_sub(1);
            ui.weak(&match others {
                0 => format!("These settings are for {project} only."),
                1 => format!("{project} uses these settings, as one other project does. Changes here change them there too."),
                n => format!("{project} uses these settings, as {n} other projects do. Changes here change them there too."),
            });
            self.fields_ui(ui, id, &settings, "Save settings");
            if crate::widgets::icon_button(ui, "xmark", "Stop using them in this project", "secondary").clicked() {
                self.call("plugin_use_sign_in", json!({ "id": id_owned, "signIn": Value::Null }), changed_then(format!("{project} no longer uses those settings.")));
            }
        } else {
            if !sign_ins.is_empty() {
                crate::widgets::strong(ui, "Use settings from another project");
                let labels: Vec<String> = sign_ins
                    .iter()
                    .map(|s| format!("{} ({})", s["label"].as_str().unwrap_or_default(), match s["projects"].as_u64().unwrap_or(0) { 1 => String::from("1 project"), n => format!("{n} projects") }))
                    .collect();
                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                // The select taking the row (at least 16em) and Use these after it, or below it when there's no room
                let use_w = crate::widgets::icon_buttons_width(ui, &["Use these"], 0.0);
                let w = ui.available_width();
                let beside = w >= 256.0 + PADDING + use_w;
                let choice = &mut self.sign_in_choice;
                let used = if beside {
                    ui.horizontal(|ui| {
                        let field = ui.allocate(vec2(w - use_w - PADDING, ui.theme().row_height.max(ui.theme().text_size * 2.0)));
                        crate::widgets::select_with(&mut ui.child_ui(field, Direction::Vertical), "Settings", choice, &refs, &[], fabric_ui::TileSelect::default());
                        ui.add_space(PADDING - ui.theme().item_spacing.x * 2.0);
                        crate::widgets::icon_button(ui, "link", "Use these", "primary").clicked()
                    })
                } else {
                    crate::widgets::select_with(ui, "Settings", choice, &refs, &[], fabric_ui::TileSelect::default());
                    crate::widgets::icon_button(ui, "link", "Use these", "primary").clicked()
                };
                if used && let Some(choice) = sign_ins.get(self.sign_in_choice).and_then(|s| s["id"].as_str()) {
                    self.call("plugin_use_sign_in", json!({ "id": id_owned, "signIn": choice }), changed_then(format!("{project} now uses those settings.")));
                }
                ui.add_space(GAP * 0.5);
                crate::widgets::strong(ui, "Or enter new settings for this project");
            } else {
                ui.weak(&format!("Enter the settings for {project}. Other projects keep their own."));
            }
            self.fields_ui(ui, id, &settings, "Save for this project");
        }
        ui.small("Saved encrypted, for this plugin only. A project variable with the same name takes its place.");
    }

    /// The settings' fields (secrets as dots), each with its help under it, Save while one changed, and Clear for each
    /// secret saved.
    fn fields_ui(&mut self, ui: &mut Ui, id: &str, settings: &[Value], save_label: &str) {
        for setting in settings {
            let key = setting["key"].as_str().unwrap_or_default().to_string();
            let label = setting["label"].as_str().unwrap_or(&key).to_string();
            let secret = setting["secret"].as_bool().unwrap_or(false);
            let saved = setting["value"].as_str().unwrap_or_default().to_string();
            let mut text = self.typed.get(&key).and_then(Value::as_str).map(String::from).unwrap_or_else(|| if secret { String::new() } else { saved.clone() });
            // (Only a saved secret has a placeholder, as the web field has)
            let hint = if secret && setting["isSet"].as_bool().unwrap_or(false) { "Saved. Type a new value to replace it." } else { "" };
            if ui.push_id(("setting", &key), |ui| crate::widgets::text_field(ui, &label, &mut text, hint, secret)).changed() {
                self.typed.insert(key.clone(), Value::String(text));
            }
            if let Some(help) = setting["help"].as_str() {
                ui.small(help);
            }
            ui.add_space(GAP * 0.5);
        }
        let changed = settings.iter().any(|s| {
            let key = s["key"].as_str().unwrap_or_default();
            match self.typed.get(key).and_then(Value::as_str) {
                Some(v) if s["secret"].as_bool().unwrap_or(false) => !v.is_empty(),
                Some(v) => v != s["value"].as_str().unwrap_or_default(),
                None => false,
            }
        });
        // Clear for each secret saved, then Save (the primary action) at the right
        let clears: Vec<(String, String)> = settings
            .iter()
            .filter(|s| s["secret"].as_bool().unwrap_or(false) && s["isSet"].as_bool().unwrap_or(false))
            .map(|s| (s["key"].as_str().unwrap_or_default().to_string(), s["label"].as_str().unwrap_or_default().to_string()))
            .collect();
        let clear_texts: Vec<String> = clears.iter().map(|(_, label)| format!("Clear {label}")).collect();
        let mut actions: Vec<crate::widgets::Action> = clear_texts.iter().map(|t| crate::widgets::Action::icon(t, "eraser", "")).collect();
        actions.push(crate::widgets::Action::icon(save_label, "save", "primary").enabled(changed));
        let pressed = crate::widgets::action_row(ui, |_| {}, &actions).1;
        let save = &pressed[pressed.len() - 1];
        ui.tooltip(save, if changed { "Save these settings" } else { "Change a setting to save it" });
        if save.clicked() && changed {
            // (A secret left empty keeps what's saved)
            let is_secret = |k: &str| settings.iter().any(|s| s["key"] == k && s["secret"].as_bool().unwrap_or(false));
            let values: Map<String, Value> = self
                .typed
                .iter()
                .filter(|(k, v)| !(is_secret(k) && v.as_str() == Some("")))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            // (Read again once saved, by the note it gives)
            self.sent = Some((false, values.clone()));
            self.call("plugin_save_settings", json!({ "id": id, "values": values }), |r| Some(Incoming::Saved(r.map(|_| ()))));
        }
        for ((key, label), r) in clears.into_iter().zip(&pressed) {
            if r.clicked() {
                self.call("plugin_save_settings", json!({ "id": id, "values": { key: "" } }), move |r| Some(match r {
                    Ok(_) => Incoming::Note("save", format!("Cleared the saved {label}."), "success"),
                    Err(err) => Incoming::Note("save", format!("{label} wasn't cleared: {err}"), "danger"),
                }));
            }
        }
        // (What saving did, after the row of the button that did it)
        if let Some((text, variant)) = self.notes.get("save").cloned()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.notes.remove("save");
        }
    }

    /// Available: the catalog, each with its state, beside the one chosen with Install or Update.
    fn available_ui(&mut self, ui: &mut Ui) {
        let Some(catalog) = self.catalog.clone().filter(|c| !c.is_empty()) else {
            let text = if self.catalog.is_some() { "No plugins are published yet." } else { "The plugin catalog could not be reached. Check your connection and open Plugins again." };
            crate::widgets::inset(ui, PADDING, PADDING, |ui| ui.weak(text));
            return;
        };
        if !catalog.iter().any(|e| e["id"].as_str() == self.chosen_available.as_deref()) {
            self.chosen_available = catalog[0]["id"].as_str().map(String::from);
        }
        let list_catalog = catalog.clone();
        let updates = self.updates();
        self.split_ui(
            ui,
            "plugins-available",
            "Available plugins",
            move |me, ui| {
                let mut picked = false;
                let list = ui.make_id("available-list");
                let start = ui.cursor();
                ui.access_node(list, Rect::from_min_size(start, vec2(ui.available_width(), 0.0)), Role::ListBox, "Available plugins");
                ui.with_access_parent(list, |ui| for entry in &list_catalog {
                    let id = entry["id"].as_str().unwrap_or_default().to_string();
                    let installed = me.plugins.iter().any(|p| p["id"] == entry["id"]);
                    let update = updates.iter().any(|u| u["id"] == entry["id"]);
                    let states: Vec<(&str, &str)> = if entry["incompatible"].as_str().is_some() {
                        vec![("Needs a newer Task Proxy", "warning")]
                    } else if update {
                        vec![("Update", "primary")]
                    } else if installed {
                        vec![("Installed", "success")]
                    } else {
                        Vec::new()
                    };
                    let chosen = me.chosen_available.as_deref() == Some(id.as_str());
                    let icon = entry["icon"].as_str().unwrap_or("cloud_puzzle-piece").to_string();
                    if pick_ui(ui, &icon, entry["name"].as_str().unwrap_or_default(), entry["version"].as_str().unwrap_or_default(), &states, chosen).clicked() {
                        picked = true;
                        me.chosen_available = Some(id);
                    }
                });
                let end = ui.cursor().y;
                ui.set_access_rect(list, Rect::from_min_max(start, vec2(start.x + ui.available_width(), end)));
                picked
            },
            move |me, ui| {
                let Some(entry) = catalog.iter().find(|e| e["id"].as_str() == me.chosen_available.as_deref()).cloned() else { return };
                me.entry_ui(ui, &entry);
            },
        );
    }

    /// A catalog plugin, with what it would reach, and its Install or Update button.
    fn entry_ui(&mut self, ui: &mut Ui, entry: &Value) {
        let installed = self.plugins.iter().find(|p| p["id"] == entry["id"]).cloned();
        let update = installed.as_ref().is_some_and(|p| is_newer(entry["version"].as_str().unwrap_or_default(), p["version"].as_str().unwrap_or_default()));
        // Its name, with Install or Update at the right when it can be
        let offer = entry["incompatible"].is_null() && (installed.is_none() || update);
        let text = if update { format!("Update to v{}", entry["version"].as_str().unwrap_or_default()) } else { String::from("Install") };
        let actions: Vec<crate::widgets::Action> = if offer { vec![crate::widgets::Action::icon(&text, if update { "refresh" } else { "download" }, "primary")] } else { Vec::new() };
        let (_, pressed) = crate::widgets::action_row(
            ui,
            |ui| {
                ui.heading(entry["name"].as_str().unwrap_or_default());
            },
            &actions,
        );
        if pressed.first().is_some_and(|r| r.clicked()) {
            self.pending = Some(Pending::Catalog(entry.clone()));
        }
        ui.weak(&format!("v{}", entry["version"].as_str().unwrap_or_default()));
        ui.add_space(GAP);
        if let Some(about) = entry["description"].as_str() {
            ui.wrapped_label(about);
            ui.add_space(GAP);
        }
        if let Some(why) = entry["incompatible"].as_str() {
            ui.weak(why);
        } else if let (Some(p), false) = (&installed, update) {
            crate::widgets::badge(ui, &format!("Installed (v{})", p["version"].as_str().unwrap_or_default()), "success");
        }
        if !entry["permissions"].is_null() {
            ui.add_space(GAP);
            crate::widgets::strong(ui, if installed.is_some() { "It can" } else { "It would be able to" });
            permissions_ui(ui, entry);
        }
    }

    /// From a folder: a plugin built by hand, inspected before it's installed.
    fn folder_ui(&mut self, ui: &mut Ui) {
        ui.wrapped_label("For plugins you build yourself: choose the folder with plugin.json and plugin.wasm. A plugin installed from a folder is not signed by Stoic Dreams, so only install plugins you trust.");
        // (Install from folder at the right, as the tab's primary action)
        if !crate::remote_screens::is_remote() && crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon("Install from folder", "folder-open", "primary")]).1[0].clicked() {
            let (inbox, wake, app) = (self.inbox.clone(), self.wake.clone(), self.app.clone());
            taskproxy::app::spawn(async move {
                // (Through the app's host: a remote screen's refuses, so no dialog opens on this computer's desktop)
                let Some(folder) = app.host().pick_folders(false).await.and_then(|f| f.into_iter().next()) else { return };
                let folder = folder.to_string_lossy().to_string();
                let found = match Args::new(json!({ "folder": folder })) {
                    Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "plugin_inspect_folder", args).await,
                    Err(err) => Err(err),
                };
                if let Ok(mut i) = inbox.lock() {
                    i.push(match found {
                        Ok(manifest) => Incoming::Inspected { folder, manifest },
                        Err(err) => Incoming::Note("manager", err, "danger"),
                    });
                }
                wake();
            });
        }
    }

    /// Asks before installing, in a dialog showing what the plugin will be able to do.
    fn confirm_ui(&mut self, ui: &mut Ui, pending: &Pending) {
        let (manifest, signed) = match pending {
            Pending::Catalog(entry) => (entry.clone(), true),
            Pending::Folder(_, manifest) => (manifest.clone(), false),
        };
        let mut open = true;
        let warning = (!signed).then_some(("This plugin is installed from a folder, so it is not signed by Stoic Dreams. Only install plugins you trust.", "warning"));
        let answer = crate::layout::DialogForm::new("Install Plugin", &[crate::widgets::Action::icon("Install", "download", "primary")])
            .width(560.0)
            .alert(warning)
            .show(ui, &mut open, |ui| {
                crate::widgets::strong(ui, &format!("{} {}", manifest["name"].as_str().unwrap_or_default(), manifest["version"].as_str().unwrap_or_default()));
                if let Some(about) = manifest["description"].as_str() {
                    ui.wrapped_label(about);
                }
                ui.add_space(GAP);
                ui.label("It will be able to:");
                permissions_ui(ui, &manifest);
                if signed {
                    ui.label("Signed by Stoic Dreams.");
                }
            });
        if answer.cancelled {
            self.pending = None;
        }
        if answer.pressed == Some(0) {
            self.pending = None;
            let name = format!("{} {} is installed.", manifest["name"].as_str().unwrap_or_default(), manifest["version"].as_str().unwrap_or_default());
            let id = manifest["id"].as_str().map(String::from);
            let (command, args) = match pending {
                Pending::Catalog(entry) => ("plugin_install_catalog", json!({ "id": entry["id"] })),
                Pending::Folder(folder, manifest) => ("plugin_install_folder", json!({ "folder": folder, "manifest": manifest })),
            };
            self.chosen_installed = id;
            self.call(command, args, move |r| Some(match r {
                Ok(_) => Incoming::Changed("manager", name, "success"),
                Err(err) => Incoming::Changed("manager", err, "danger"),
            }));
            self.tab = 0;
            self.kept_tab.keep(&self.app, TAB_IDS[0]);
        }
    }
}

/// The space between a plugin's parts (`.plugin-detail > .plugin-card`'s gap, 0.75em, less the spacing between rows).
const GAP: f32 = 6.0;

/// What a plugin may reach, as a bullet list.
fn permissions_ui(ui: &mut Ui, manifest: &Value) {
    ui.indent(|ui| {
        for line in permissions(manifest) {
            ui.wrapped_label(&format!("• {line}"));
        }
    });
}

/// A row of a plugin list (`.plugin-pick`): its icon, its name and version (ending with "…" when too long), and the
/// badges saying what state it's in; the one `chosen` outlined and tinted in Web UI's info colour. An option of the
/// list to a screen reader, selected when chosen.
fn pick_ui(ui: &mut Ui, icon: &str, name: &str, version: &str, states: &[(&str, &str)], chosen: bool) -> Response {
    let t = ui.theme().clone();
    let em = t.text_size;
    let (pad_x, pad_y, gap) = ((em * 0.75).round(), (em * 0.5).round(), (em * 0.75).round());
    let side = (em * 1.5).round();
    let w = ui.available_width();
    let text_x = pad_x + side + gap;
    let room = (w - text_x - pad_x).max(0.0);
    // The badges' places, wrapping onto more rows when they don't fit
    let badge_size = t.text_size;
    let galleys: Vec<_> = states.iter().map(|(label, _)| ui.layout_text(label, badge_size, None)).collect();
    let badge_h = galleys.iter().map(|g| g.size.y + 2.0).fold(0.0, f32::max);
    let mut places = Vec::new();
    let (mut x, mut y) = (0.0_f32, 0.0_f32);
    for g in &galleys {
        let bw = (g.size.x + 10.0).min(room);
        if x > 0.0 && x + bw > room {
            (x, y) = (0.0, y + badge_h + 4.0);
        }
        places.push((x, y, bw));
        x += bw + 4.0;
    }
    let name_h = t.row_height.min(em * 1.5);
    let text_h = name_h + if states.is_empty() { 0.0 } else { 4.0 + y + badge_h };
    let h = pad_y * 2.0 + text_h.max(side);
    let rect = ui.allocate(vec2(w, h));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    let info = crate::widgets::color(ui, "info").unwrap_or(t.accent);
    if chosen {
        ui.paint_rect(rect, info.alpha(0.15), PADDING);
        ui.paint_stroke(rect, info, PADDING, 1.0);
    } else if r.hovered {
        ui.paint_rect(rect, t.text.alpha(0.08), PADDING);
    }
    if r.hovered {
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    let top = rect.min.y + pad_y;
    let icon_y = rect.center().y - side * 0.5;
    crate::icons::paint(ui, icon, Rect::from_min_size(vec2(rect.min.x + pad_x, icon_y), vec2(side, side)), t.text);
    // Its name in bold, then its version, dimmer, on one line that ends with "…" when it's too long
    let left = rect.min.x + text_x;
    let version = if version.is_empty() { String::new() } else { format!(" v{version}") };
    let (name_g, name_cut) = ui.layout_text_fitted(name, em, room);
    ui.paint_galley(vec2(left, top), &name_g, t.strong_text);
    ui.paint_galley(vec2(left + 0.6, top), &name_g, t.strong_text);
    let after = name_g.size.x + 0.6;
    // (Anything cut short, the name, its version or a badge, puts the whole in the row's tooltip: the version and
    // badges were cut with none, 2026-12-10)
    let mut cut = name_cut || (after >= room && !version.is_empty());
    if !name_cut && after < room && !version.is_empty() {
        let (vg, version_cut) = ui.layout_text_fitted(&version, em, room - after);
        cut |= version_cut;
        ui.paint_galley(vec2(left + after, top), &vg, t.weak_text);
    }
    for ((label, theme), (g, (bx, by, bw))) in states.iter().zip(galleys.iter().zip(&places)) {
        let at = Rect::from_min_size(vec2(left + bx, top + name_h + 4.0 + by), vec2(*bw, badge_h));
        let (bg, ink) = crate::widgets::filled(ui, theme).unwrap_or((t.badge.bg, crate::widgets::text_on(t.badge.bg)));
        ui.paint_rect(at, bg, t.radius);
        let badge_cut = g.size.x > bw - 10.0 + 0.5;
        cut |= badge_cut;
        let g = if badge_cut { ui.layout_text_fitted(label, badge_size, (bw - 10.0).max(0.0)).0 } else { g.clone() };
        ui.paint_galley(vec2(at.min.x + 5.0, at.min.y + 1.0), &g, ink);
        ui.access_node(id.with(("state", *label)), at, Role::Label, label);
    }
    let states_said: Vec<&str> = states.iter().map(|(label, _)| *label).collect();
    let said = if states_said.is_empty() { format!("{name}{version}") } else { format!("{name}{version}, {}", states_said.join(", ")) };
    ui.access(&r, Role::ListBoxOption, name).selected = Some(chosen);
    if cut {
        ui.tooltip(&r, &said);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    use fabric_ui::Harness;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A manager showing two installed plugins, read as `plugin_list` gives them, the first chosen and its settings
    /// for the open project read: nothing is asked of the services until something is clicked.
    fn manager() -> (tempfile::TempDir, Rc<RefCell<Plugins>>) {
        taskproxy::shell_view::testing::use_throwaway_key();
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut plugins = Plugins::new(app, Arc::new(|| {}));
        let jira = json!({ "id": "jira", "version": "2.1.0", "enabled": true, "configured": false, "signed": true,
            "manifest": { "id": "jira", "name": "Jira", "icon": "cloud_puzzle-piece", "description": "Your Jira issues.",
                "permissions": { "hosts": ["*.atlassian.net"], "variables": [{ "key": "jira_email", "label": "Email" }, { "key": "jira_api_token", "label": "API token", "secret": true }] } } });
        let notes = json!({ "id": "notes", "version": "2.0.3", "enabled": false, "configured": false, "signed": false,
            "manifest": { "id": "notes", "name": "Notes", "description": "Notes of your own.", "permissions": {} } });
        plugins.plugins = vec![jira, notes];
        plugins.catalog = Some(Vec::new());
        (plugins.loaded, plugins.asked) = (true, true);
        plugins.chosen_installed = Some(String::from("jira"));
        plugins.settings = Some((String::from("jira"), json!({ "hasProject": true, "signIn": null,
            "signIns": [{ "id": "s1", "label": "https://atlas.atlassian.net · sam@atlas.test", "projects": 2 }],
            "settings": [{ "key": "jira_email", "label": "Email", "help": "The email you sign in to Jira with." }, { "key": "jira_api_token", "label": "API token", "secret": true, "isSet": false }] })));
        (dir, Rc::new(RefCell::new(plugins)))
    }

    /// Installed lists each plugin beside the one chosen, as the web manager's split panes do: its actions, its
    /// settings here (from another project's, or typed in labelled fields), and what it can reach.
    #[test]
    fn installed_plugins_are_listed_beside_the_one_chosen_with_its_settings() {
        let (_dir, plugins) = manager();
        let drawn = plugins.clone();
        let mut harness = Harness::new(move |ui| ui.scroll_area("plugins", f32::INFINITY, |ui| drawn.borrow_mut().ui(ui)));
        harness.set_size(vec2(1000.0, 900.0)).step();
        harness.step();
        for (tab, on) in [("Installed (2)", true), ("Available", false), ("From a folder", false)] {
            assert_eq!(harness.get(Role::Tab, tab).selected, Some(on), "{tab}");
        }
        assert_eq!(harness.get(Role::ListBoxOption, "Jira").selected, Some(true));
        assert_eq!(harness.get(Role::ListBoxOption, "Notes").selected, Some(false));
        harness.get_label("Not set up here");
        for button in ["Turn off", "Remove", "Use these", "Save for this project"] {
            harness.get(Role::Button, button);
        }
        harness.get(Role::ComboBox, "Settings");
        harness.get_label("The email you sign in to Jira with.");
        harness.get_label("• Connect to *.atlassian.net");
        // Save is on once a setting is typed
        assert!(harness.get(Role::Button, "Save for this project").disabled);
        harness.click(Role::TextInput, "Email").step();
        harness.type_text("sam@atlas.test").step();
        assert!(!harness.get(Role::Button, "Save for this project").disabled);
        // Another plugin chosen from the list shows in its place
        harness.click(Role::ListBoxOption, "Notes").step();
        harness.step();
        assert_eq!(harness.get(Role::ListBoxOption, "Notes").selected, Some(true));
        harness.get(Role::Button, "Turn on");
        harness.get(Role::Heading, "Notes");
        // Its actions at the right of its name, Remove last
        let (heading, turn_on, remove) = (harness.get(Role::Heading, "Notes").rect, harness.get(Role::Button, "Turn on").rect, harness.get(Role::Button, "Remove").rect);
        assert!(turn_on.min.x > heading.max.x && remove.min.x > turn_on.max.x, "{heading:?} {turn_on:?} {remove:?}");
        // Remove asks first, in a dialog
        harness.click(Role::Button, "Remove").steps(2);
        harness.get(Role::AlertDialog, "Remove Plugin");
        harness.get_label("Remove Notes, with its settings and saved data? You can install it again, but its settings are gone.");
        harness.click(Role::Button, "Cancel").steps(2);
        assert!(harness.query(Role::AlertDialog, "Remove Plugin").is_none());
        assert!(plugins.borrow().confirm_remove.is_none());
    }

    /// A plugin installed shows in Installed once the install is done, chosen (2026-12-08: the list was read again at
    /// the same time as the install, so it came back without it).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_plugin_installed_shows_in_installed_once_its_done() {
        let (_dir, plugins) = manager();
        plugins.borrow_mut().plugins.clear();
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../services/tests/fixtures/plugins/test");
        let manifest: Value = serde_json::from_str(&std::fs::read_to_string(folder.join("plugin.json")).unwrap()).unwrap();
        plugins.borrow_mut().pending = Some(Pending::Folder(folder.to_string_lossy().to_string(), manifest));
        let drawn = plugins.clone();
        let mut harness = Harness::new(move |ui| ui.scroll_area("plugins", f32::INFINITY, |ui| drawn.borrow_mut().ui(ui)));
        harness.set_size(vec2(1000.0, 900.0)).steps(2);
        harness.click(Role::Button, "Install").step();
        let started = std::time::Instant::now();
        while harness.query(Role::ListBoxOption, "Test Plugin").is_none() {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{}", harness.tree().dump());
            harness.step();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(harness.get(Role::ListBoxOption, "Test Plugin").selected, Some(true));
        harness.get(Role::Tab, "Installed (1)");
    }

    /// Settings saved for the project mark the plugins changed, so the nav lists the plugin's pages again
    /// (2026-12-08: a GitHub token saved left no GitHub pages in the nav).
    #[test]
    fn settings_saved_mark_the_plugins_changed() {
        let (_dir, plugins) = manager();
        plugins.borrow_mut().receive(Incoming::Note("save", String::from("Settings saved."), "success"));
        assert!(plugins.borrow().changed);
        plugins.borrow_mut().changed = false;
        plugins.borrow_mut().receive(Incoming::Note("save", String::from("Settings weren't saved."), "danger"));
        assert!(!plugins.borrow().changed);
    }

    /// What was typed into a plugin's settings stayed when another project opened, and Save sent it to that one.
    #[test]
    fn settings_typed_for_one_project_go_when_another_opens() {
        let (_dir, plugins) = manager();
        plugins.borrow_mut().for_project = Some(String::from("/projects/before"));
        plugins.borrow_mut().typed.insert(String::from("jira_api_token"), json!("typed for the project before"));
        let drawn = plugins.clone();
        let mut harness = Harness::new(move |ui| ui.scroll_area("plugins", f32::INFINITY, |ui| drawn.borrow_mut().ui(ui)));
        harness.set_size(vec2(1000.0, 900.0)).step();
        assert!(plugins.borrow().typed.is_empty());
        assert!(plugins.borrow().settings.is_none(), "the settings shown were the other project's");
        // (An answer asked in the project before is left out)
        let ask = plugins.borrow().settings_ask;
        plugins.borrow_mut().receive(Incoming::Settings(Some(String::from("/projects/before")), String::from("jira"), ask, json!({ "hasProject": true })));
        assert!(plugins.borrow().settings.is_none());
    }

    /// What's typed stays shown while it's saved, and stays when the save fails; once saved, the settings read again
    /// show it: it was cleared as Save was clicked, so the fields went back to the old values until the save landed,
    /// and a save that failed lost what was typed (2026-12-10).
    #[test]
    fn what_is_typed_stays_until_the_settings_read_after_its_save_have_it() {
        let (_dir, plugins) = manager();
        let drawn = plugins.clone();
        let mut harness = Harness::new(move |ui| ui.scroll_area("plugins", f32::INFINITY, |ui| drawn.borrow_mut().ui(ui)));
        harness.set_size(vec2(1000.0, 900.0)).step();
        harness.click(Role::TextInput, "Email").step();
        harness.type_text("sam@atlas.test").step();
        harness.click(Role::Button, "Save for this project").step();
        assert_eq!(harness.get(Role::TextInput, "Email").value.as_deref(), Some("sam@atlas.test"), "shown while it's saved");
        // (No project is open here, so the save fails: what was typed is kept to try again)
        crate::ui::settle(&mut harness);
        assert_eq!(plugins.borrow().typed.get("jira_email"), Some(&json!("sam@atlas.test")));
        assert_eq!(plugins.borrow().notes.get("save").map(|n| n.1), Some("danger"));
        // Saved: what was saved goes from what's typed once the settings read after it land, what's typed since stays
        plugins.borrow_mut().sent = Some((false, Map::from_iter([(String::from("jira_email"), json!("sam@atlas.test"))])));
        plugins.borrow_mut().receive(Incoming::Saved(Ok(())));
        plugins.borrow_mut().typed.insert(String::from("jira_api_token"), json!("typed since"));
        let (project, ask) = (plugins.borrow().for_project.clone(), plugins.borrow().settings_ask);
        let read = json!({ "hasProject": true, "settings": [{ "key": "jira_email", "label": "Email", "value": "sam@atlas.test" }] });
        plugins.borrow_mut().receive(Incoming::Settings(project, String::from("jira"), ask, read));
        let typed = plugins.borrow().typed.clone();
        assert_eq!(typed, Map::from_iter([(String::from("jira_api_token"), json!("typed since"))]));
    }

    /// An answer to an older read lands after a newer one's and is left out: it brought back the plugins, or a
    /// plugin's settings, as they were before a change.
    #[test]
    fn an_older_reads_answer_is_left_out() {
        let (_dir, plugins) = manager();
        let mut p = plugins.borrow_mut();
        p.read_settings("jira");
        let older = p.settings_ask;
        p.read_settings("jira");
        let (project, newer) = (p.for_project.clone(), p.settings_ask);
        p.receive(Incoming::Settings(project.clone(), String::from("jira"), newer, json!({ "hasProject": true, "used": true })));
        p.receive(Incoming::Settings(project, String::from("jira"), older, json!({ "hasProject": true, "used": false })));
        assert_eq!(p.settings.as_ref().map(|s| s.1["used"].clone()), Some(json!(true)));
        p.load_ask = 2;
        p.receive(Incoming::Loaded { ask: 2, plugins: vec![json!({ "id": "jira", "version": "3.0.0" })], catalog: None });
        p.receive(Incoming::Loaded { ask: 1, plugins: Vec::new(), catalog: None });
        assert_eq!(p.plugins.len(), 1, "the newer list kept");
    }

    /// A plugin in the catalog that needs a newer plugin spec than this Task Proxy supports says Task Proxy needs
    /// the update, not the plugin (it read "Needs an update" on plugins that weren't even installed).
    #[test]
    fn a_plugin_too_new_for_this_task_proxy_says_task_proxy_needs_updating() {
        let (_dir, plugins) = manager();
        plugins.borrow_mut().catalog = Some(vec![json!({ "id": "tdx", "name": "TeamDynamix", "version": "2.0.0", "description": "Tickets.",
            "incompatible": "TeamDynamix supports plugin spec 2.9.0, and this version of Task Proxy supports 2.1.0. Update Task Proxy to use it." })]);
        let drawn = plugins.clone();
        let mut harness = Harness::new(move |ui| ui.scroll_area("plugins", f32::INFINITY, |ui| drawn.borrow_mut().ui(ui)));
        harness.set_size(vec2(1000.0, 900.0)).step();
        harness.click(Role::Tab, "Available").steps(2);
        let tree = harness.tree().dump();
        assert!(tree.contains("Needs a newer Task Proxy"), "{tree}");
        assert!(!tree.contains("Needs an update"), "{tree}");
    }

    /// Too narrow for both panes, the chosen plugin covers the list, and the strip beside it brings the list back;
    /// choosing from the list shows the plugin again.
    #[test]
    fn too_narrow_for_both_the_chosen_plugin_covers_the_list() {
        let (_dir, plugins) = manager();
        let drawn = plugins.clone();
        let mut harness = Harness::new(move |ui| ui.scroll_area("plugins", f32::INFINITY, |ui| drawn.borrow_mut().ui(ui)));
        harness.set_size(vec2(400.0, 900.0)).step();
        harness.step();
        harness.get(Role::Heading, "Jira");
        assert!(harness.query(Role::ListBoxOption, "Notes").is_none(), "the list is covered");
        harness.click(Role::Button, "Installed plugins").step();
        harness.step();
        harness.click(Role::ListBoxOption, "Notes").step();
        harness.step();
        harness.get(Role::Heading, "Notes");
        assert!(harness.query(Role::ListBoxOption, "Jira").is_none(), "the chosen one shows in the list's place");
    }

    /// The tabs' toggle shows them as just their icons, each still a tab by its name, and back.
    #[test]
    fn the_tabs_toggle_between_their_names_and_icons() {
        let (_dir, plugins) = manager();
        let drawn = plugins.clone();
        let mut harness = Harness::new(move |ui| ui.scroll_area("plugins", f32::INFINITY, |ui| drawn.borrow_mut().ui(ui)));
        harness.set_size(vec2(1000.0, 900.0)).step();
        harness.click(Role::ToggleButton, "Show tabs as icons").step();
        assert!(plugins.borrow().tab_icons);
        harness.get(Role::Tab, "From a folder");
        harness.click(Role::ToggleButton, "Show tab names").step();
        assert!(!plugins.borrow().tab_icons);
    }

    /// A remote browser's screen offers no Install from folder: its folder dialog would open on this computer's desktop.
    #[test]
    fn a_browsers_screen_has_no_install_from_folder() {
        let shown = |remote: bool| {
            std::thread::spawn(move || {
                if remote {
                    crate::remote_screens::testing_mark_remote();
                }
                let (_dir, plugins) = manager();
                let drawn = plugins.clone();
                let mut harness = Harness::new(move |ui| ui.scroll_area("plugins", f32::INFINITY, |ui| drawn.borrow_mut().ui(ui)));
                harness.set_size(vec2(1000.0, 900.0)).step();
                harness.click(Role::Tab, "From a folder").step();
                harness.query(Role::Button, "Install from folder").is_some()
            })
            .join()
            .unwrap()
        };
        assert!(shown(false));
        assert!(!shown(true));
    }

    /// A plugin's row whose version or badge is cut short has the whole as its tooltip, as one whose name is cut
    /// does: they were cut with none, so what they said couldn't be read.
    #[test]
    fn a_rows_version_or_badge_cut_short_is_its_tooltip() {
        let mut harness = Harness::new(|ui| {
            ui.vertical_sized(200.0, |ui| {
                pick_ui(ui, "cloud_puzzle-piece", "Jira", "2.1.0-preview.20261210.long-build-name", &[], false);
                pick_ui(ui, "cloud_puzzle-piece", "Notes", "", &[("Not set up in this project at all yet", "info")], false);
                pick_ui(ui, "cloud_puzzle-piece", "Tdx", "1.0.0", &[], false);
            });
        });
        harness.step();
        let tip = |name: &str| harness.get(Role::ListBoxOption, name).description.clone();
        assert_eq!(tip("Jira").as_deref(), Some("Jira v2.1.0-preview.20261210.long-build-name"));
        assert_eq!(tip("Notes").as_deref(), Some("Notes, Not set up in this project at all yet"));
        assert_eq!(tip("Tdx"), None, "nothing cut");
    }

    #[test]
    fn versions_compare_and_what_a_plugin_reaches_reads_plainly() {
        assert!(is_newer("2.2.10", "2.2.9"));
        assert!(!is_newer("2.2.0", "2.2"));
        assert!(!is_newer("2.0.0", "3.0.0"));
        let manifest = json!({ "id": "jira", "permissions": { "hosts": ["*.atlassian.net"], "variables": [{ "key": "jira_token", "label": "Token" }], "git": ["currentBranch"] } });
        assert_eq!(permissions(&manifest), vec![
            "Connect to *.atlassian.net",
            "Read its settings: Token",
            "Read the current branch",
            "Save its own data, and files in the open project's .taskproxy/plugins/jira folder",
        ]);
        let manifest = json!({ "id": "story", "permissions": { "tasks": ["read", "write"], "account": ["task-story"] } });
        assert_eq!(permissions(&manifest)[..3], [
            "Read the open project's problems, solutions, stories and your tasks",
            "Add, change, publish and delete them",
            "Use Task Story as you, with your Stoic Dreams sign-in, which it never sees",
        ]);
        let manifest = json!({ "id": "github", "permissions": { "git": ["remotes", "commitMessage"], "ai": ["write"] } });
        assert_eq!(permissions(&manifest), vec![
            "Read the project's repos and their remote addresses",
            "Add a line to your commit message when you click its button",
            "Send text to your AI provider, when you turn AI on for plugins",
            "Save its own data, and files in the open project's .taskproxy/plugins/github folder",
        ]);
    }
}

