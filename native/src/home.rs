//! The native Settings page, the app's home once it has a key and a project (`d/home_settings.md`), as the web one
//! is: the current project in the heading (renamed by clicking its name), Start With One Job across the page for a
//! project until it's put away, then a split (`split_collapsing`, as Terminals' Script | Terminal): the settings with
//! more to them as tabs down the left (`TABS`) with the chosen one's beside them, and the quick settings (updates,
//! plugins, performance, graphics, tray icon, screen saver) as cards in a grid, the app's links below them.

use crate::settings::Settings;
use fabric_ui::{Color, Direction, Rect, Role, Sense, TextureId, Ui, vec2};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

#[path = "home_import_ai.rs"]
mod import_ai;
#[path = "home_icon.rs"]
mod icon;

/// The settings' tabs: their names and icons, as the web Settings has them.
pub const TABS: [(&str, &str); 8] = [
    ("Projects", "folder-open"),
    ("Import", "download"),
    ("Team Notifications", "bell"),
    ("Security Key", "key"),
    ("AI", "robot"),
    ("Local Models", "microchip"),
    ("Keymap", "keyboard"),
    ("Danger", "exclamation"),
];

/// The widest a tab of settings in a column (not Projects' tiles) is drawn, so its rows stay readable.
const SETTINGS_W: f32 = 820.0;

/// A quick setting's card: the narrowest it's drawn, and the space between cards.
const QUICK_CARD_W: f32 = 340.0;
const QUICK_GAP: f32 = 12.0;
/// Where a project keeps, on this computer, its Team Notifications.
const NOTIFY_KEY: &str = taskproxy::services::team_notify::SETTINGS_KEY;

/// Where a project keeps, on this computer, that Start With One Job was put away.
const START_DONE: &str = "_startHereDone";

/// Start With One Job's jobs: the button, what it sets up, and where it goes (a route, `plugins` for Tools' Plugins,
/// `import` for Settings' Import tab).
pub const START_JOBS: [(&str, &str, &str); 5] = [
    ("Read Its Logs", "Follow the project's logs from a file, a folder or a server, without a terminal", "/logs"),
    ("Link Its Tickets", "Set up a ticket plugin, such as Jira, to see and work its tickets here", "plugins"),
    ("Keep Its Docs", "Bring a folder of markdown docs in as pages, with commands that run", "import"),
    ("Run Its Services", "Start, watch and stop the project's services together", "/services"),
    ("Check Its Setup", "See what this computer is missing for the project, and install it", "/setup"),
];

/// The Rename pencil beside a project's name, as large as the web one.
const PENCIL: f32 = 28.0;

/// Between project tiles.
const TILE_GAP: f32 = 8.0;

/// The current project's icon in the heading.
const ICON_SIDE: f32 = 44.0;

/// What `f` draws, `height` tall, centred on a row `row` tall.
fn at_middle<R>(ui: &mut Ui, row: f32, height: f32, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.add_space(((row - height) / 2.0).max(0.0));
        f(ui)
    })
}

/// The tab chosen, by name (an index, from before Remote Connections moved to the Account panel, is read by
/// `LEGACY_TABS`).
const TAB_KEY: &str = "session-settings-tab-index";
/// The tabs an index kept before named, in the order they were then.
const LEGACY_TABS: [&str; 9] = ["Projects", "Import", "Security Key", "Remote Connections", "Performance", "AI", "Local Models", "Keymap", "Danger"];

/// The tab `kept` names: a tab's name, or an index into the tabs as they were (Remote Connections, gone from
/// Settings, opens Projects).
pub fn tab_kept(kept: &Value) -> usize {
    let name = match kept {
        Value::String(name) => name.as_str(),
        Value::Number(at) => at.as_u64().and_then(|at| LEGACY_TABS.get(at as usize)).copied().unwrap_or("Projects"),
        _ => "Projects",
    };
    TABS.iter().position(|(n, _)| *n == name).unwrap_or(0)
}
/// The shortest key that can be saved.
const MIN_KEY: usize = 20;

/// The first letters of a project's name, as its tile shows them when it has no icon.
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let letters: String = match words.as_slice() {
        [] => String::new(),
        [one] => one.chars().take(2).collect(),
        [first, .., last] => first.chars().take(1).chain(last.chars().take(1)).collect(),
    };
    letters.to_uppercase()
}

/// The project's folders holding markdown files, the whole project first, each with how many it holds, as
/// Settings' Import lists them: (folder, shown as).
pub fn folder_options(docs: &[String]) -> Vec<(String, String)> {
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    counts.insert(String::new(), docs.len());
    for file in docs {
        let parts: Vec<&str> = file.split('/').collect();
        for depth in 1..parts.len() {
            *counts.entry(parts[..depth].join("/")).or_insert(0) += 1;
        }
    }
    let pages = |n: usize| format!("{n} {}", if n == 1 { "page" } else { "pages" });
    counts
        .into_iter()
        .map(|(folder, n)| {
            let shown = format!("{} ({})", if folder.is_empty() { "The whole project" } else { &folder }, pages(n));
            (folder, shown)
        })
        .collect()
}

/// Whether a project matches what Find a project has: its name or folder, ignoring case.
pub fn matches(find: &str, name: &str, path: &str) -> bool {
    let find = find.trim().to_lowercase();
    find.is_empty() || name.to_lowercase().contains(&find) || path.to_lowercase().contains(&find)
}

enum Incoming {
    Status(Value),
    Ci(Value),
    /// One project's status (false) or CI result (true), sent as each is read.
    One(bool, String, Value),
    /// The projects' icons, decoded off the window's thread (an SVG logo takes a while to draw).
    /// The projects' icons decoded, for the read they answer (by its number).
    Icons(u64, Vec<(String, fabric_ui::images::DecodedImage)>),
    /// A note for a part of the page: which, the text and its variant.
    Note(&'static str, String, &'static str),
    HasKey(bool),
    /// A tab's save landed, or why it didn't: which choice's (`Home::tab_asked`).
    TabSaved(u64, Result<(), String>),
    ImportModels(Vec<crate::ai::AiModel>),
    Suggested { id: String, key: String, result: Result<Vec<import_ai::Row>, String> },
    /// A project's images for its icon chooser, and the one it uses.
    IconImages(String, Result<(Vec<String>, Option<String>), String>),
    /// One image's pixels, for the chooser.
    IconPicture(String, String, Option<fabric_ui::images::DecodedImage>),
    /// An icon saved, or why it wasn't.
    IconSaved(Option<String>),
    /// Every project's pages written in the current page format: the report, or why not.
    Converted(Result<Value, String>),
}

pub struct Home {
    app: AppCtx,
    /// The tab chosen here and which choice it was (`tab_asked`), shown until that choice's own save lands
    /// (2026-12-09: the tab shown was read back from app data, so the one clicked showed for a frame, then the one
    /// before until the save landed; and the save of an earlier choice of the same tab, landing while a later one's
    /// was still on its way, let the tab between them show).
    tab_chosen: Option<(u64, String)>,
    /// How many tabs were chosen here, numbering each choice.
    tab_asked: u64,
    /// Its listener for the projects' markers, let go with it (a remote screen's Settings comes and goes).
    listener: u64,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// Performance and Updates, as the native Settings draws them.
    pub settings: Settings,
    read: bool,
    status: Value,
    ci: Value,
    /// Each project's icon, once read: its picture's bytes, then its texture in this page's context.
    /// Icons decoded and not yet given to the context.
    icon_images: HashMap<String, fabric_ui::images::DecodedImage>,
    icons: HashMap<String, Option<TextureId>>,
    /// The number of the last read of the icons asked: an older one's answer, landing late, is let go.
    icons_asked: u64,
    /// The icon chooser, while it's open.
    chooser: Option<icon::Chooser>,
    /// Pictures no longer shown, let go with the next frame.
    stale_textures: Vec<TextureId>,
    /// Set once an icon is saved, for the shell to read the nav picker's icons again.
    pub icons_changed: bool,
    pub find: String,
    /// The project whose name is being changed, and the name typed.
    pub renaming: Option<(String, String)>,
    pub new_name: String,
    pub key: String,
    has_key: Option<bool>,
    pub confirm_remove: bool,
    /// Add Project's dialog is open.
    pub adding: bool,
    /// Asking before every project's pages are written in the current page format, and whether that's running.
    confirm_convert: bool,
    converting: bool,
    pub confirm_delete_key: bool,
    /// Notes by the part of the page they're about.
    pub notes: HashMap<&'static str, (String, &'static str)>,
    /// The project Team Notifications' note was said in: another one's is let go.
    notify_for: String,
    /// Team Notifications' wording being changed (by message), until saved: for the project it was read for.
    pub notify_wording: Option<(String, std::collections::BTreeMap<String, String>)>,
    /// A page of the app a link went to, for the shell to show.
    pub follow: Option<String>,
    /// A tool to open (Start With One Job's tickets: Plugins), for the shell.
    pub open_tool: Option<&'static str>,
    /// The AI tab.
    pub ai: crate::ai_settings::AiSettings,
    /// The Local Models tab: Ollama and its models.
    pub local_models: crate::local_models::LocalModels,
    /// The Keymap tab.
    pub keymap: crate::keys::KeymapTab,
    /// Import's suggestions with AI.
    pub import_ai: import_ai::ImportAi,
    /// Import: the folder chosen, where the pages go (0 in a new folder, 1 at the top), the new folder's name (and the
    /// folder it was named for), and whether an import is going.
    pub import_folder: usize,
    pub import_place: usize,
    pub import_name: String,
    import_named_for: Option<String>,
    importing: Arc<Mutex<bool>>,
    /// Team Notifications' settings sent, shown until they land.
    chosen: crate::settings::Chosen,
}

impl Drop for Home {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

/// Each project's icon in `get_project_icons`' answer that can be drawn, decoded.
fn decode_icons(list: &Value) -> Vec<(String, fabric_ui::images::DecodedImage)> {
    use base64::Engine;
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let path = item["path"].as_str()?.replace('\\', "/");
            let (_, encoded) = item["icon"].as_str()?.split_once(";base64,")?;
            let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).ok()?;
            Some((path, crate::widgets::decode_picture(&bytes)?))
        })
        .collect()
}

impl Home {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Home {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            // Each project's markers as they're read: with many projects, waiting for all of them took seconds
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                if let Some((ci, path, value)) = crate::git::project_status_event(event, payload)
                    && let Ok(mut inbox) = inbox.lock()
                {
                    inbox.push(Incoming::One(ci, path, value));
                    wake();
                }
            })
        };
        Home {
            listener,
            tab_chosen: None,
            tab_asked: 0,
            settings: Settings::new(app.clone(), wake.clone()),
            ai: crate::ai_settings::AiSettings::new(app.clone(), wake.clone()),
            local_models: crate::local_models::LocalModels::new(app.clone(), wake.clone()),
            keymap: crate::keys::KeymapTab::new(wake.clone()),
            import_ai: import_ai::ImportAi::default(),
            app,
            inbox,
            wake,
            read: false,
            status: Value::Null,
            ci: Value::Null,
            icon_images: HashMap::new(),
            icons: HashMap::new(),
            icons_asked: 0,
            chooser: None,
            stale_textures: Vec::new(),
            icons_changed: false,
            find: String::new(),
            renaming: None,
            new_name: String::new(),
            key: String::new(),
            has_key: None,
            confirm_remove: false,
            adding: false,
            confirm_convert: false,
            converting: false,
            confirm_delete_key: false,
            notes: HashMap::new(),
            notify_for: String::new(),
            notify_wording: None,
            follow: None,
            open_tool: None,
            import_folder: 0,
            import_place: 0,
            import_name: String::new(),
            import_named_for: None,
            importing: Arc::default(),
            chosen: crate::settings::Chosen::default(),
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

    fn note(&mut self, part: &'static str, text: impl Into<String>, variant: &'static str) {
        self.notes.insert(part, (text.into(), variant));
    }

    /// Reads the projects' git status, CI results and icons, and whether a key is saved, as the page opens.
    /// Shows Settings' tab `name` when Settings shows next (the AI Guide's Open AI Settings).
    pub fn show_tab(&mut self, name: &str) {
        self.tab_asked += 1;
        let asked = self.tab_asked;
        self.tab_chosen = Some((asked, name.to_string()));
        self.notes.remove("tab");
        self.call("patch_app_data", json!({ "patch": { "set": { TAB_KEY: name } }, "screen": "native-home" }), move |result| {
            Some(Incoming::TabSaved(asked, result.map(|_| ())))
        });
    }

    /// The tab to show: the one chosen here until its save lands, then the one kept.
    fn tab_value(&self) -> Value {
        self.tab_chosen.as_ref().map_or_else(|| taskproxy::shell_view::app_value(&self.app, TAB_KEY), |(_, name)| json!(name))
    }

    pub fn refresh(&mut self) {
        self.read = true;
        self.call("get_project_git_status", json!({}), |r| r.ok().map(Incoming::Status));
        self.call("get_project_ci_status", json!({}), |r| r.ok().map(Incoming::Ci));
        self.call("has_securitykey", json!({}), |r| Some(Incoming::HasKey(r.ok().and_then(|v| v.as_bool()).unwrap_or(false))));
        // (Numbered, so an older read's answer landing late is let go)
        self.icons_asked += 1;
        let n = self.icons_asked;
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let asked = match Args::new(json!({})) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_project_icons", args).await,
                Err(err) => Err(err),
            };
            let Ok(list) = asked else {
                wake();
                return;
            };
            // (Decoded on a thread for blocking work, never the runtime's: a logo taking seconds held a worker from
            // every other answer)
            let icons = taskproxy::app::spawn_blocking(move || decode_icons(&list)).await.unwrap_or_default();
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Icons(n, icons));
            }
            wake();
        });
    }

    fn receive(&mut self, item: Incoming) {
        match item {
            Incoming::Status(v) => crate::git::fill_project_values(&mut self.status, v),
            Incoming::ImportModels(models) => self.import_ai.models = Some(models),
            // Only the latest choice's save lets the tab kept show. One that failed keeps the choice shown here and
            // says why it wasn't kept.
            Incoming::TabSaved(asked, result) => match result {
                Ok(()) if self.tab_chosen.as_ref().is_some_and(|(latest, _)| *latest == asked) => self.tab_chosen = None,
                Ok(()) => {}
                // (An earlier choice's failure, once another was chosen, isn't the tab shown's)
                Err(err) if asked == self.tab_asked => self.note("tab", format!("The tab chosen couldn't be kept: {err}"), "warning"),
                Err(_) => {}
            },
            Incoming::Suggested { id, key, result } => self.suggested(id, key, result),
            Incoming::Ci(v) => self.ci = v,
            Incoming::One(ci, path, value) => crate::git::set_project_value(if ci { &mut self.ci } else { &mut self.status }, path, value),
            // (An older read's, landing after the newest was asked, named the projects as they were then)
            Incoming::Icons(n, _) if n != self.icons_asked => {}
            Incoming::Icons(_, list) => {
                self.stale_textures.extend(self.icons.drain().filter_map(|(_, t)| t));
                self.icon_images = list.into_iter().collect();
            }
            Incoming::IconImages(project, result) => self.icon_images(project, result),
            Incoming::IconPicture(project, path, image) => self.icon_picture(project, path, image),
            Incoming::IconSaved(error) => self.icon_saved(error),
            Incoming::Note(part, text, variant) => self.note(part, text, variant),
            Incoming::HasKey(has) => self.has_key = Some(has),
            Incoming::Converted(result) => {
                self.converting = false;
                let (text, variant) = converted_note(result);
                self.note("convert", text, variant);
            }
        }
    }

    /// A project's icon, `side` points square: its picture, or its initials. Clicked, it opens its chooser.
    fn icon_ui(&mut self, ui: &mut Ui, path: &str, name: &str, side: f32) {
        let rect = ui.allocate(vec2(side, side));
        let id = ui.make_id(("project icon", path));
        let r = ui.interact(rect, id, fabric_ui::Sense::CLICK);
        ui.access(&r, fabric_ui::Role::Button, &format!("{name}'s icon"));
        ui.tooltip(&r, "Choose the project's icon from its images. It shows beside its name, and is saved in .taskproxy/Project.json, so everyone working on the project sees it.");
        if r.clicked() {
            if self.chooser.as_ref().is_some_and(|c| c.project == path) {
                self.close_icon_chooser();
            } else {
                self.open_icon_chooser(path, rect);
            }
        }
        let texture = match self.icons.get(path) {
            Some(t) => *t,
            None => {
                let t = self.icon_images.remove(path).and_then(|image| ui.ctx().load_image(image.width, image.height, image.rgba));
                self.icons.insert(path.to_string(), t);
                t
            }
        };
        let theme = ui.theme().clone();
        match texture {
            Some(t) => ui.paint_image(t, rect, Color::WHITE),
            None => {
                let primary = crate::widgets::color(ui, "primary").unwrap_or(theme.accent);
                ui.paint_rect(rect, primary, theme.radius);
                let g = ui.layout_text(&initials(name), (side * 0.4).max(8.0), None);
                ui.paint_galley(rect.center() - vec2(g.size.x, g.size.y) * 0.5, &g, crate::widgets::text_on(primary));
            }
        }
    }

    /// A project's name, renamed in place when clicked (its pencil says so).
    fn name_ui(&mut self, ui: &mut Ui, path: &str, name: &str, heading: bool) {
        if let Some((renaming, text)) = self.renaming.clone()
            && renaming == path
        {
            let mut text = text;
            let (_, entered) = crate::widgets::entered(ui, |ui| ui.text_edit(&mut text, &format!("New name for {name}")));
            self.renaming = Some((path.to_string(), text.clone()));
            // Cancel at the left edge, Rename at the right
            let (cancel, rename) = crate::widgets::action_row(ui, |ui| ui.small_button("Cancel"), &[crate::widgets::Action::new("Rename", "primary")]);
            if cancel.clicked() {
                self.renaming = None;
            }
            if (rename[0].clicked() || entered) && !text.trim().is_empty() {
                self.renaming = None;
                let path = path.to_string();
                self.call("rename_project", json!({ "path": path, "newName": text.trim() }), |r| {
                    Some(match r {
                        Ok(note) => Incoming::Note("projects", note.as_str().unwrap_or("Renamed.").to_string(), "success"),
                        Err(err) => Incoming::Note("projects", err, "danger"),
                    })
                });
            }
            return;
        }
        ui.horizontal(|ui| {
            let line = if heading {
                ui.heading(name).rect.height()
            } else {
                crate::widgets::term(ui, name, "");
                0.0
            };
            if at_middle(ui, line, PENCIL, |ui| crate::icons::button_tip(ui, "pencil", PENCIL, &format!("Rename {name}"), "Rename")).clicked() {
                self.renaming = Some((path.to_string(), name.to_string()));
            }
        });
    }

    /// What home shows, as the web one decides: the security key before there is one (`d/first_run.md`), adding a
    /// project before there are any (`d/home_new_project.md`), then Settings (None).
    pub fn doc(&self) -> Option<&'static str> {
        if self.has_key == Some(false) {
            Some("d/first_run.md")
        } else if taskproxy::shell_view::projects(&self.app).is_empty() {
            Some("d/home_new_project.md")
        } else {
            None
        }
    }

    /// Home's title and subtitle, as its page gives them.
    pub fn title(&self) -> (String, String) {
        match self.doc() {
            Some(file) => crate::app_pages::read(file, None).map(|page| (page.title.clone(), page.subtitle.clone())).unwrap_or_default(),
            None => (String::from("Task Proxy Settings"), String::new()),
        }
    }

    /// What the nav calls home now, as the web nav does.
    pub fn nav_name(&self) -> &'static str {
        match self.doc() {
            Some("d/first_run.md") => "Security Key",
            Some(_) => "First Project",
            None => "Settings",
        }
    }

    /// Tools' Settings tool: the quick settings, with what Home has heard taken in first, as its page does.
    pub fn settings_tool_ui(&mut self, ui: &mut Ui) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            self.receive(item);
        }
        ui.scroll_area("quick-settings", f32::INFINITY, |ui| self.quick_ui(ui));
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            self.receive(item);
        }
        for texture in std::mem::take(&mut self.stale_textures) {
            ui.ctx().free_image(texture);
        }
        if !self.read {
            self.refresh();
        }
        // Before there's a key or a project: those pages, with their parts drawn here
        if let Some(file) = self.doc() {
            let page = crate::app_pages::read(file, None).unwrap_or_default();
            let mut link = None;
            let app = self.app.clone();
            crate::layout::page_scroll_area(ui, ("home", file), |ui| {
                ui.add_space(8.0);
                let screen = std::cell::RefCell::new(&mut *self);
                link = crate::app_pages::draw(ui, &app, file, &page, &mut |ui, name| {
                    let mut home = screen.borrow_mut();
                    match name {
                        "security-key-setter" => home.key_setter_ui(ui),
                        "add-project" => {
                            home.add_project_ui(ui);
                            // (Added, home moves on to Settings)
                        }
                        "update-manager" => home.settings.updates_ui(ui),
                        _ => {}
                    }
                });
            });
            self.follow = link.filter(|l| l.starts_with('/'));
            return;
        }
        let open = taskproxy::shell_view::open_project(&self.app);
        ui.add_space(8.0);
        // The current project, in the heading
        if let Some(open) = &open {
            let line = ui.layout_heading("Ag").size.y;
            let row = line.max(ICON_SIDE);
            ui.horizontal(|ui| {
                // (Each centred on the row, as the web heading's are)
                at_middle(ui, row, line, |ui| ui.heading("Current project:"));
                at_middle(ui, row, ICON_SIDE, |ui| self.icon_ui(ui, &open.path.replace('\\', "/"), &open.name, ICON_SIDE));
                at_middle(ui, row, line, |ui| self.name_ui(ui, &open.path.replace('\\', "/"), &open.name, true));
            });
        }
        ui.add_space(8.0);
        // A project's first job to set up, across the page until it's put away
        if open.is_some() && taskproxy::shell_view::project_value(&self.app, START_DONE).is_some_and(|(_, v)| v != true) {
            self.card(ui, "Start With One Job", "flag-checkered|fill", |home, ui| home.start_ui(ui));
            ui.add_space(8.0);
        }
        // The settings' tabs (the quick settings are Tools' Settings tool, 2026-12-10: a split beside them)
        crate::layout::page_scroll_area(ui, "home", |ui| self.tabbed_ui(ui, open.as_ref()));

        // The icon chooser, over the page, while it's open
        self.icon_chooser_ui(ui);
    }

    /// The settings with more to them, a tab each down the left and the chosen one's beside them.
    fn tabbed_ui(&mut self, ui: &mut Ui, open: Option<&taskproxy::shell_view::OpenProject>) {
        let theme = ui.theme().clone();
        let width = ui.available_width();
        let start = ui.cursor();
        // (In a phone's width the tabs are in rows over what they show, each as wide as its name)
        let narrow = width < crate::shell::PHONE_W;
        let tabs_w = if narrow { width } else { 220.0_f32.min(width * 0.3) };
        let content_w = if narrow { width } else { (width - tabs_w - 12.0).max(200.0) };
        let tabs = Rect::from_min_size(start, vec2(tabs_w, 10_000.0));
        let shown: Vec<usize> = (0..TABS.len()).filter(|at| self.tab_shown(TABS[*at].0, open.is_some())).collect();
        let mut chosen = tab_kept(&self.tab_value());
        if !shown.contains(&chosen) {
            chosen = 0;
        }
        let content_w = if TABS[chosen].0 == "Projects" { content_w } else { content_w.min(SETTINGS_W) };
        let mut t = ui.child_ui(tabs, if narrow { Direction::Horizontal { wrap: true } } else { Direction::Vertical });
        for (at, (name, icon)) in shown.iter().map(|at| (*at, TABS[*at])) {
            let theme_name = if at == chosen { "active" } else { "primary" };
            let bg = crate::widgets::color(&t, theme_name).unwrap_or(theme.accent);
            let side = theme.text_size * 1.3;
            let g = t.layout_text(name, theme.text_size * 1.05, None);
            let rect = t.allocate(if narrow { vec2((22.0 + side + g.size.x + 14.0).min(tabs_w), theme.row_height + 8.0) } else { vec2(tabs_w, theme.row_height + 14.0) });
            let id = t.make_id(("settings-tab", at));
            let r = t.interact(rect, id, Sense::CLICK);
            t.paint_rect(rect, if r.hovered { fabric_ui::widgets::mix(bg, Color::WHITE, 0.85) } else { bg }, theme.radius * 2.0);
            let ink = crate::widgets::text_on(bg);
            crate::icons::paint(&mut t, icon, Rect::from_min_size(vec2(rect.min.x + 14.0, rect.center().y - side / 2.0), vec2(side, side)), ink);
            t.paint_galley(vec2(rect.min.x + 22.0 + side, rect.center().y - g.size.y / 2.0), &g, ink);
            t.access(&r, Role::Tab, name).selected = Some(at == chosen);
            if r.clicked() && at != chosen {
                chosen = at;
                self.show_tab(name);
            }
            if !narrow {
                t.add_space(4.0);
            }
        }
        let tabs_used = t.used_rect();
        drop(t);
        let at = if narrow { vec2(start.x, tabs_used.max.y + 12.0) } else { vec2(start.x + tabs_w + 12.0, start.y) };
        let content = Rect::from_min_size(at, vec2(content_w, 10_000.0));
        let mut c = ui.child_ui(content, Direction::Vertical);
        self.note_ui(&mut c, "tab");
        match TABS[chosen.min(TABS.len() - 1)].0 {
            "Projects" => self.projects_ui(&mut c),
            "Security Key" => self.key_ui(&mut c),
            "Import" => self.import_ui(&mut c),
            "AI" => self.ai.ui(&mut c),
            "Local Models" => self.local_models.ui(&mut c),
            "Keymap" => self.keymap.ui(&mut c, &self.app),
            "Team Notifications" => self.notify_ui(&mut c),
            _ => self.danger_ui(&mut c, open.map(|o| (o.name.clone(), o.path.clone()))),
        }
        let content_used = c.used_rect();
        drop(c);
        // The AI tab and the Local Models tab lead to each other
        let jump = if std::mem::take(&mut self.ai.open_local_models) {
            Some("Local Models")
        } else if std::mem::take(&mut self.local_models.open_ai) {
            Some("AI")
        } else {
            None
        };
        if let Some(name) = jump {
            self.show_tab(name);
        }
        let bottom = tabs_used.max.y.max(content_used.max.y);
        ui.reserve(Rect::from_min_max(start, vec2(start.x + width, bottom)));
    }

    /// The quick settings, as Tools' Settings tool shows them: each a card with little to it, in a grid of as many
    /// columns as fit, each card going to the column with the least in it, so none is left with a gap below a short
    /// card. The app's links below.
    pub(crate) fn quick_ui(&mut self, ui: &mut Ui) {
        let theme = ui.theme().clone();
        let width = ui.available_width();
        let start = ui.cursor();
        let columns = (((width + QUICK_GAP) / (QUICK_CARD_W + QUICK_GAP)).floor() as usize).max(1);
        let card_w = (width - QUICK_GAP * (columns - 1) as f32) / columns as f32;
        let mut heights = vec![0.0_f32; columns];
        type Body = fn(&mut Home, &mut Ui);
        let cards: [(&str, &str, Body); 9] = [
            ("Application Updates", "download|fill", |home, ui| home.settings.updates_ui(ui)),
            ("Title Bar", "window-maximize|fill", |home, ui| home.settings.title_bar_ui(ui)),
            ("Plugins", "puzzle-piece|fill", |home, ui| home.plugins_ui(ui)),
            ("Websites in Pages", "globe|fill", |home, ui| home.settings.websites_ui(ui)),
            ("Text Boxes", "align-left", |home, ui| home.settings.text_boxes_ui(ui)),
            ("Performance", "gauge|fill", |home, ui| home.settings.performance_ui(ui)),
            ("Graphics", "microchip|fill", |home, ui| home.settings.graphics_ui(ui)),
            ("Tray Icon", "inbox|fill", |home, ui| home.settings.tray_ui(ui)),
            ("Screen Saver", "moon|fill", |home, ui| home.settings.screen_saver_ui(ui)),
        ];
        for (name, icon, body) in cards {
            let column = (0..columns).min_by(|a, b| heights[*a].total_cmp(&heights[*b])).unwrap_or(0);
            let at = vec2(start.x + column as f32 * (card_w + QUICK_GAP), start.y + heights[column]);
            let mut c = ui.child_ui(Rect::from_min_size(at, vec2(card_w, 10_000.0)), Direction::Vertical);
            self.card(&mut c, name, icon, body);
            heights[column] += c.used_rect().height() + QUICK_GAP;
        }
        let tallest = heights.iter().copied().fold(0.0, f32::max);
        ui.reserve(Rect::from_min_size(start, vec2(width, tallest)));
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(12.0);
        // The app's links
        ui.horizontal_wrapped(|ui| {
            for (label, path, icon) in [
                ("About Task Proxy", "/about", "circle_exclamation|backing|bordered"),
                ("Contact Stoic Dreams", "/contact", "messages|fill|shade:tri"),
                ("Privacy", "/privacy", "shield_exclamation|backing|bordered"),
                ("Terms & Conditions", "/terms", "handshake|fill|shade|tri"),
            ] {
                let side = theme.text_size * 1.6;
                let r = ui.allocate(vec2(side, side));
                crate::icons::paint(ui, icon, r, theme.text);
                if crate::widgets::link(ui, label).clicked() {
                    self.follow = Some(path.to_string());
                }
                ui.add_space(10.0);
            }
        });
    }

    /// Plugins' quick card: where they're managed, and a way there.
    fn plugins_ui(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Plugins add integrations such as Jira. They're installed, updated and set up for each project in Tools, on its Plugins tab.");
        ui.horizontal(|ui| {
            let w = crate::widgets::icon_buttons_width(ui, &["Open Plugins"], 0.0);
            ui.add_space((ui.available_width() - w).max(0.0));
            if crate::widgets::icon_button(ui, "puzzle-piece", "Open Plugins", "primary").clicked() {
                self.open_tool = Some("plugins");
            }
        });
    }

    /// Whether Settings offers tab `name`: Team Notifications only for an open project, and only in this computer's
    /// own window (they send from this computer).
    fn tab_shown(&self, name: &str, project_open: bool) -> bool {
        name != "Team Notifications" || (project_open && !crate::remote_screens::is_remote())
    }

    /// A card, as Web UI's: a panel of its own (its background and border, apart from the page), a heading with its
    /// icon on a bar, and what it holds below.
    fn card(&mut self, ui: &mut Ui, name: &str, icon: &str, body: impl FnOnce(&mut Self, &mut Ui)) {
        let theme = ui.theme().clone();
        let info = crate::widgets::color(ui, "info").unwrap_or(theme.accent);
        let (_, frame) = ui.frame(theme.segment_bg(), 8.0, |ui| {
            ui.horizontal(|ui| {
                let side = 36.0;
                let r = ui.allocate(vec2(side, side));
                ui.paint_rect(r, info, theme.radius);
                crate::icons::paint(ui, icon, r.expand(-6.0), Color::WHITE);
                let line = ui.layout_heading("Ag").size.y;
                at_middle(ui, side, line, |ui| ui.heading(name));
            });
            ui.separator();
            body(self, ui);
        });
        ui.paint_rect(Rect::from_min_size(frame.min, vec2(frame.width(), 3.0)), info, 0.0);
        ui.paint_stroke(frame, theme.separator, theme.radius, 1.0);
        ui.add_space(4.0);
    }

    /// Start With One Job: one job to set up first in the project, the rest left for later, so a team can take
    /// Task Proxy on a job at a time. Choosing one (or Not Now) puts the card away for the project.
    fn start_ui(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Pick one job to try first in this project. The rest can wait.");
        let mut chosen = None;
        let mut later = false;
        ui.horizontal_wrapped(|ui| {
            for (label, about, go) in START_JOBS.iter().copied() {
                let r = crate::widgets::button(ui, label, "primary");
                ui.tooltip(&r, about);
                if r.clicked() {
                    chosen = Some(go);
                }
                ui.add_space(4.0);
            }
            ui.add_space(8.0);
            later = crate::widgets::link(ui, "Not Now").clicked();
        });
        if let Some(go) = chosen {
            match go {
                "plugins" => self.open_tool = Some("plugins"),
                "import" => self.show_tab("Import"),
                route => self.follow = Some(route.to_string()),
            }
            self.start_done();
        }
        if later {
            self.start_done();
        }
    }

    /// Team Notifications, for the open project on this computer: a Slack, Teams or Discord webhook (its address a
    /// secret variable's value) told of pushed commits and scripts failing or finishing, and a test message.
    fn notify_ui(&mut self, ui: &mut Ui) {
        let Some((id, kept)) = taskproxy::shell_view::project_value(&self.app, NOTIFY_KEY) else { return };
        // (What it said was about the project open then: alerts stay with the project they're for)
        if id != self.notify_for {
            self.notes.remove("notify");
            self.notify_for = id.clone();
        }
        // (As chosen here until its save lands: a switch clicked before the one before it landed was saved from the
        // settings without it, and switched it back)
        let now = self.chosen.or(&notify_key(&id), || kept);
        let mut settings: taskproxy::services::team_notify::NotifySettings = serde_json::from_value(now).unwrap_or_default();
        let before = settings.clone();
        crate::layout::screen_header(ui, "Team Notifications", Some("Tell the team's channel when this project's commits are pushed, its scripts fail, and more, from this computer. The channel's incoming webhook address is kept as a secret variable."), &[]);
        ui.toggle(&mut settings.on, "Send from this computer");
        let kinds = ["slack", "teams", "discord"];
        let mut at = kinds.iter().position(|k| *k == settings.kind).unwrap_or(0);
        // (Shown as Slack until chosen: an empty one counts as Slack when sending, so nothing's saved just by looking)
        if ui.combo("Service", &mut at, &["Slack", "Microsoft Teams", "Discord"]).changed() {
            settings.kind = kinds[at].to_string();
        }
        let names = taskproxy::shell_view::variable_names(&self.app);
        let labels: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut chosen = names.iter().position(|n| *n == settings.webhook).unwrap_or(usize::MAX);
        if ui.combo("Webhook address (a variable)", &mut chosen, &labels).changed()
            && let Some(name) = names.get(chosen)
        {
            settings.webhook = name.clone();
        }
        ui.toggle(&mut settings.commits, "Commits pushed");
        ui.toggle(&mut settings.failures, "Scripts failing");
        ui.toggle(&mut settings.finishes, "Every script finishing");
        ui.toggle(&mut settings.agents, "Agent jobs ending");
        ui.toggle(&mut settings.log_alerts, "Watched patterns found in the logs");
        ui.toggle(&mut settings.runbooks, "Runbooks run");
        ui.toggle(&mut settings.pipelines, "Pipelines finishing");
        if settings != before {
            self.save_notify(&id, &settings, None);
        }
        self.wording_ui(ui, &id, &settings);
        if ui.add_enabled(!settings.webhook.is_empty(), |ui| crate::widgets::button(ui, "Send a Test", "secondary")).clicked() {
            self.call("team_notify_test", json!({}), |r| {
                Some(match r {
                    Ok(_) => Incoming::Note("notify", String::from("Sent. Look for it in the channel."), "success"),
                    Err(err) => Incoming::Note("notify", err, "danger"),
                })
            });
        }
        self.note_ui(ui, "notify");
    }

    /// The team's wording for each message, with a preview filled with an example, saved together.
    fn wording_ui(&mut self, ui: &mut Ui, id: &str, settings: &taskproxy::services::team_notify::NotifySettings) {
        use taskproxy::services::team_notify::{FIELDS, agent_fields, commit_fields, render, run_fields};
        if self.notify_wording.as_ref().is_none_or(|(for_id, _)| for_id != id) {
            self.notify_wording = Some((id.to_string(), settings.messages.clone()));
        }
        let Some((_, mut wording)) = self.notify_wording.clone() else { return };
        ui.collapsing("Messages", false, |ui| {
            ui.wrapped_label("Each message's wording: empty is Task Proxy's. {name} puts in one of its fields, listed under it, or a project or global variable's value (a secret's masked when sent).");
            for (kind, fields, default) in FIELDS {
                let title = match kind {
                    "commit" => "Commit pushed",
                    "run" => "Script ended",
                    "agent" => "Agent job ended",
                    "runbook" => "Runbook run",
                    "pipeline" => "Pipeline finished",
                    "log" => "Watched pattern found",
                    _ => "Message",
                };
                let mut text = wording.get(kind).cloned().unwrap_or_default();
                ui.label(title);
                let r = ui.text_edit_multiline(&mut text, default, 2);
                ui.access(&r, fabric_ui::Role::MultilineTextInput, title);
                if r.changed() {
                    if text.trim().is_empty() {
                        wording.remove(kind);
                    } else {
                        wording.insert(kind.to_string(), text.clone());
                    }
                }
                // Its fields, each put in at the end with a click rather than typed
                ui.horizontal_wrapped(|ui| {
                    ui.weak("Put in:");
                    for f in fields.iter() {
                        let r = ui.push_id((kind, *f), |ui| ui.small_button(&format!("{{{f}}}")));
                        if let Some(node) = ui.access_get(r.id) {
                            node.label = format!("Add {{{f}}} to {title}");
                        }
                        ui.tooltip(&r, &format!("Put {{{f}}} at the end of the message"));
                        if r.clicked() {
                            let mut text = wording.get(kind).cloned().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| default.to_string());
                            if !text.is_empty() && !text.ends_with(char::is_whitespace) {
                                text.push(' ');
                            }
                            text.push_str(&format!("{{{f}}}"));
                            wording.insert(kind.to_string(), text);
                        }
                    }
                });
                let example = match kind {
                    "commit" => commit_fields("Shop", "main", "Fix the login", &[String::from("PROJ-12")], Some("https://example.com/commit/1")),
                    "run" => run_fields("Shop", "Build", Some(1), "error: it broke"),
                    "agent" => agent_fields("Shop", "Triage", "done", "Three errors, one cause."),
                    "runbook" => vec![("project", String::from("Shop")), ("runbook", String::from("Gateway down")), ("done", String::from("3")), ("steps", String::from("4"))],
                    "pipeline" => vec![("project", String::from("Shop")), ("repo", String::new()), ("service", String::from("GitHub Actions")), ("result", String::from("failed")), ("url", String::from("https://example.com/runs/1"))],
                    _ => vec![("project", String::from("Shop")), ("line", String::from("app.log: ERROR timeout"))],
                };
                // (Its variables left as written: a global one is secret, and isn't shown here)
                let none = std::collections::HashMap::new();
                let no_variables = taskproxy::services::variable_names::Scopes { page: &serde_json::Map::new(), project: &none, global: &none };
                let preview = render(kind, wording.get(kind).map(String::as_str), &example, &no_variables);
                crate::widgets::alert(ui, &format!("Preview: {preview}"), "info", false);
            }
            let changed = wording != settings.messages;
            if changed {
                ui.weak("The messages' wording isn't saved yet.");
            }
            if ui.add_enabled(changed, |ui| crate::widgets::button(ui, "Save Messages", "primary")).clicked() {
                let mut saved = settings.clone();
                saved.messages = wording.clone();
                self.save_notify(id, &saved, Some("The messages' wording is saved."));
            }
        });
        self.notify_wording = Some((id.to_string(), wording));
    }

    /// Saves project `id`'s Team Notifications, shown as chosen until they land, saying `done` once they have (and,
    /// always, why when they couldn't be: 2026-12-10, the wording said saved when it wasn't).
    fn save_notify(&self, id: &str, settings: &taskproxy::services::team_notify::NotifySettings, done: Option<&'static str>) {
        let value = json!(settings);
        let send = self.chosen.sent([(notify_key(id), value.clone())]);
        let chosen = self.chosen.clone();
        self.call("patch_project_data", json!({ "id": id, "patch": { "set": { NOTIFY_KEY: value } }, "screen": "native-home" }), move |r| {
            chosen.landed(send, r.as_ref().map(|_| ()).map_err(Clone::clone));
            match r {
                Ok(_) => done.map(|done| Incoming::Note("notify", done.to_string(), "success")),
                Err(err) => Some(Incoming::Note("notify", format!("The notifications couldn't be kept: {err}"), "danger")),
            }
        });
    }

    /// Asks for `command` about the security key, then whether there's a key now, in that order, saying what the
    /// first answered (2026-12-10: asked together, whether there's a key could be answered before the key was saved
    /// or deleted, so home stayed on the first run's page after a save, or left it when a delete failed).
    fn key_then_has(&self, command: &'static str, args: Value, done: &'static str) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let run = |name: &'static str, args: Value| {
                let app = app.clone();
                async move { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, Args::new(args)?).await }
            };
            let said = match run(command, args).await {
                Ok(v) => Incoming::Note("key", v.as_str().unwrap_or(done).to_string(), "success"),
                Err(err) => Incoming::Note("key", err, "danger"),
            };
            let has = Incoming::HasKey(run("has_securitykey", json!({})).await.ok().and_then(|v| v.as_bool()).unwrap_or(false));
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(said);
                inbox.push(has);
            }
            wake();
        });
    }

    /// Puts Start With One Job away for the open project.
    fn start_done(&self) {
        if let Some((id, _)) = taskproxy::shell_view::project_value(&self.app, START_DONE) {
            self.call("patch_project_data", json!({ "id": id, "patch": { "set": { START_DONE: true } }, "screen": "native-home" }), |r| {
                r.err().map(|err| Incoming::Note("tab", format!("Start With One Job couldn't be put away: {err}"), "warning"))
            });
        }
    }

    fn note_ui(&mut self, ui: &mut Ui, part: &'static str) {
        if let Some((text, variant)) = self.notes.get(part).cloned()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.notes.remove(part);
        }
    }

    /// Projects: every saved project as a tile (found by name or folder), and adding one.
    fn projects_ui(&mut self, ui: &mut Ui) {
        let theme = ui.theme().clone();
        let projects = taskproxy::shell_view::projects(&self.app);
        let current = taskproxy::shell_view::open_project(&self.app).map(|p| p.path.replace('\\', "/"));
        // The header: Git Across Repos (once there are projects), Add Multiple Projects, then Add Project at the right
        let mut actions = Vec::new();
        if !projects.is_empty() {
            actions.push(crate::widgets::Action::icon("Git Across Repos", "layers", ""));
        }
        actions.push(crate::widgets::Action::icon("Add Multiple Projects", "folder-plus", ""));
        actions.push(crate::widgets::Action::icon("Add Project", "plus", "success"));
        let pressed = crate::layout::screen_header(ui, "Your Projects", Some("The projects Task Proxy keeps, each a folder on this computer. Click a project's name to rename it, or its icon to choose one."), &actions);
        let at = |name: &str| actions.iter().position(|a| a.text == name).is_some_and(|i| pressed[i].clicked());
        if at("Git Across Repos") {
            self.follow = Some(String::from("/repos"));
        }
        if at("Add Multiple Projects") {
            self.add_many();
        }
        if at("Add Project") {
            self.adding = true;
        }
        self.note_ui(ui, "add");
        self.note_ui(ui, "projects");
        if projects.is_empty() {
            if crate::layout::empty_state(ui, "No projects yet", "A project is a folder on this computer, such as a repository, whose pages, scripts, variables and git Task Proxy keeps together.", Some(crate::widgets::Action::icon("Add Project", "plus", "success"))) {
                self.adding = true;
            }
        } else {
            let shown: Vec<_> = projects.iter().filter(|p| matches(&self.find, &p.name, &p.path)).cloned().collect();
            ui.horizontal(|ui| {
                let w = (ui.available_width() * 0.6).max(160.0);
                let field = ui.allocate(vec2(w, theme.row_height));
                ui.child_ui(field, Direction::Vertical).text_edit(&mut self.find, "Find a project");
                let noun = |n: usize| if n == 1 { "project" } else { "projects" };
                ui.label(&if shown.len() == projects.len() { format!("{} {}", projects.len(), noun(projects.len())) } else { format!("{} of {} {}", shown.len(), projects.len(), noun(projects.len())) });
            });
            if shown.is_empty() {
                ui.weak("No project matches that.");
            }
            let width = ui.available_width();
            let columns = ((width / 260.0).floor() as usize).max(1);
            let tile_w = (width - (columns as f32 - 1.0) * TILE_GAP) / columns as f32;
            for row in shown.chunks(columns) {
                ui.horizontal(|ui| {
                    for project in row {
                        let path = project.path.replace('\\', "/");
                        let is_current = current.as_deref() == Some(path.as_str());
                        let start = ui.cursor();
                        let rect = Rect::from_min_size(start, vec2(tile_w, 64.0));
                        // (Its folder cut off at its edge, as the web tile's)
                        let mut tile = ui.child_ui_clipped(rect.expand(-6.0), Direction::Horizontal { wrap: false });
                        self.icon_ui(&mut tile, &path, &project.name, 48.0);
                        tile.add_space(8.0);
                        tile.vertical(|ui| {
                            self.name_ui(ui, &path, &project.name, false);
                            let mut line = project.path.clone();
                            let marks = crate::git::repo_markers(&self.status[&project.path], &self.ci[&project.path]);
                            if !marks.is_empty() {
                                line = format!("{line}  {marks}");
                            } else if !self.status[&project.path].is_null() {
                                line = format!("{line}  Up to date");
                            }
                            let theme = ui.theme().clone();
                            // (Ended with "…" when the tile can't hold it, as the web tile's)
                            let (g, _) = ui.layout_text_fitted(&line, theme.small_text_size, ui.available_width());
                            let at = ui.allocate(vec2(ui.available_width(), g.size.y));
                            ui.paint_galley(at.min, &g, theme.weak_text);
                            let id = ui.next_id();
                            let r = ui.interact(at, id, Sense::HOVER);
                            ui.tooltip(&r, &project.path);
                            ui.access(&r, Role::Label, &line);
                        });
                        drop(tile);
                        let edge = if is_current { crate::widgets::color(ui, "info").unwrap_or(theme.accent) } else { theme.separator };
                        ui.paint_stroke(rect, edge, theme.radius, 1.0);
                        ui.allocate(vec2(tile_w, 64.0));
                        // (8 between tiles, as `tile_w` counts them, the row's own spacing included)
                        ui.add_space(TILE_GAP - ui.theme().item_spacing.x);
                    }
                });
                ui.add_space(6.0);
            }
        }
        self.add_dialog_ui(ui);
    }

    /// Add Project's dialog: the project's name (its folder's name when left empty), then Choose Folder, which asks for
    /// the folder and adds it.
    fn add_dialog_ui(&mut self, ui: &mut Ui) {
        if !self.adding {
            return;
        }
        let mut open = true;
        let answer = crate::layout::DialogForm::new("Add Project", &[crate::widgets::Action::icon("Choose Folder", "folder-open", "success")])
            .width(520.0)
            .show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Project Name", &mut self.new_name, "Its folder's name when left empty", false);
                ui.small("Choose Folder asks for the project's folder, then adds it.");
            });
        if answer.pressed == Some(0) {
            self.adding = false;
            self.add_one();
        } else if answer.cancelled {
            self.adding = false;
        }
    }

    /// Asks for a folder and adds it as a project named `new_name` (its folder's name when empty).
    fn add_one(&mut self) {
        self.note("add", "Selecting folder", "info");
        let name = std::mem::take(&mut self.new_name);
        self.call("add_project", json!({ "name": name.trim() }), |r| {
            Some(match r {
                Ok(v) if !v.is_null() => Incoming::Note("add", v.as_str().unwrap_or("Added.").to_string(), "success"),
                Ok(_) => Incoming::Note("add", String::from("No folder was chosen."), "info"),
                Err(err) => Incoming::Note("add", err, "danger"),
            })
        });
    }

    /// Asks for several folders and adds each as a project.
    fn add_many(&mut self) {
        self.note("add", "Selecting folders", "info");
        self.call("add_projects_multi", json!({}), |r| {
            Some(match r {
                Ok(Value::Array(results)) => {
                    let lines: Vec<String> = results.iter().filter_map(|m| m.as_str().map(String::from)).collect();
                    let added = lines.iter().filter(|l| l.starts_with("Added")).count();
                    let variant = if added == lines.len() { "success" } else if added == 0 { "danger" } else { "warning" };
                    Incoming::Note("add", lines.join("\n"), variant)
                }
                Ok(_) => Incoming::Note("add", String::from("No folders were chosen."), "info"),
                Err(err) => Incoming::Note("add", err, "danger"),
            })
        });
    }

    /// Adding a project (a page's `taskproxy-app` block `add-project`): its name, Select Project Folder, and Add Multiple Projects.
    fn add_project_ui(&mut self, ui: &mut Ui) {
        let theme = ui.theme().clone();
        // The name, Select Project Folder and Add Multiple Projects on one line, as the web one has them
        ui.horizontal_wrapped(|ui| {
            let buttons_w = crate::widgets::buttons_width(ui, &["Select Project Folder", "Add Multiple Projects"]) + theme.item_spacing.x;
            let field = ui.allocate(vec2((ui.available_width() - buttons_w).max(160.0), theme.row_height));
            ui.child_ui(field, Direction::Vertical).text_edit(&mut self.new_name, "Project Name");
            if crate::widgets::button(ui, "Select Project Folder", "primary").clicked() {
                self.add_one();
            }
            if crate::widgets::button(ui, "Add Multiple Projects", "secondary").clicked() {
                self.add_many();
            }
        });
        self.note_ui(ui, "add");
    }

    /// Security Key: setting a new key (typed or generated), or deleting the one in the keychain.
    fn key_ui(&mut self, ui: &mut Ui) {
        crate::layout::screen_header(ui, "Security Key", Some("Set a new security key, or delete the one saved in this computer's keychain."), &[]);
        crate::widgets::quote(ui, "Deleting your key only removes it from your keychain. Your encrypted secrets stay, and come back when you enter the same key again.", "warning");
        self.key_setter_ui(ui);
    }

    /// The key setter (a page's `taskproxy-app` block `security-key-setter`): the key typed or generated, Save Key, and Delete Key when one is saved.
    fn key_setter_ui(&mut self, ui: &mut Ui) {
        ui.text_edit_multiline(&mut self.key, "Security Key", 3);
        let ready = self.key.trim().chars().count() >= MIN_KEY;
        // Delete Key and Generate Key at the left edge, Save Key at the right
        let has_key = self.has_key == Some(true);
        let ((delete, generate), save) = crate::widgets::action_row(
            ui,
            |ui| {
                // (Delete asks first, and is never the row's most prominent button)
                let delete = has_key && crate::widgets::button(ui, "Delete Key", "").clicked();
                (delete, crate::widgets::button(ui, "Generate Key", "secondary").clicked())
            },
            &[crate::widgets::Action::new("Save Key", "primary").enabled(ready)],
        );
        if delete {
            self.confirm_delete_key = true;
        }
        if generate {
            match taskproxy::shell_view::new_security_key() {
                Ok(key) => self.key = key,
                Err(err) => self.note("key", err, "danger"),
            }
        }
        {
            let r = &save[0];
            ui.tooltip(r, if ready { "Save this security key" } else { "Type or generate a key of at least 20 characters to save it" });
            if r.clicked() {
                self.note("key", "Setting key, please wait", "info");
                let key = self.key.trim().to_string();
                // (Saved, home moves on to the first project, as the web one does)
                self.key_then_has("set_securitykey", json!({ "securityKey": key }), "Saved.");
            }
        }
        if self.confirm_delete_key {
            let mut open = true;
            let answer = ui.confirm_dialog(&mut open, "Delete Security Key", "Delete your security key from this computer's keychain? Your saved projects and variables stay encrypted, and can't be read again until you enter this exact key.", "Delete Key", "Cancel");
            if answer == Some(true) {
                self.key_then_has("delete_securitykey", json!({}), "Deleted.");
            }
            if answer.is_some() || !open {
                self.confirm_delete_key = false;
            }
        }
        self.note_ui(ui, "key");
    }

    /// Import: a folder of the project's markdown files made pages, nested in the navigation as in its subfolders,
    /// in a new folder or at the top. The files themselves are left as they are.
    fn import_ui(&mut self, ui: &mut Ui) {
        crate::layout::screen_header(ui, "Import Pages", Some("Turn a folder of markdown files in this project into pages, nested in the navigation as they are in its subfolders. The files themselves are left as they are."), &[]);
        let Some(open) = taskproxy::shell_view::open_project(&self.app) else {
            crate::layout::empty_state(ui, "No project open", "Open a project to import its markdown files as pages.", None);
            return;
        };
        let docs = taskproxy::shell_view::project_docs(&self.app);
        if docs.is_empty() {
            crate::layout::empty_state(ui, "No markdown files", "This project has no markdown files to import. Add .md files to it, and each folder of them shows here.", None);
            return;
        }
        let options = folder_options(&docs);
        self.import_folder = self.import_folder.min(options.len() - 1);
        let labels: Vec<&str> = options.iter().map(|(_, l)| l.as_str()).collect();
        crate::widgets::select_with(ui, "Folder", &mut self.import_folder, &labels, &[], fabric_ui::TileSelect { item_size: Some(ui.theme().text_size * 10.0), ..Default::default() });
        let folder = options[self.import_folder].0.clone();
        // The new folder is named after the chosen one, or the project for the whole project
        if self.import_named_for.as_deref() != Some(folder.as_str()) {
            self.import_named_for = Some(folder.clone());
            self.import_name = if folder.is_empty() { open.name.clone() } else { folder.rsplit('/').next().unwrap_or_default().to_string() };
        }
        ui.segmented(&mut self.import_place, &["In a new folder", "At the top of the navigation"]);
        if self.import_place == 0 {
            ui.text_edit(&mut self.import_name, "Folder name");
        }
        let importing = self.importing.lock().map(|i| *i).unwrap_or(false);
        let suggesting = self.import_ai_ui(ui, &folder);
        let needs_name = self.import_place == 0 && self.import_name.trim().is_empty();
        // (Import Pages at the tab's right, as a panel's primary action)
        let r = crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::new("Import Pages", "primary").enabled(!importing && !needs_name && !suggesting)]).1.remove(0);
        ui.tooltip(&r, if importing { "Importing the pages" } else if suggesting { "Waiting for the AI suggestions" } else if needs_name { "Name the folder the pages go in to import them" } else { "Import the folder's markdown files as pages" });
        if r.clicked() {
            let parent = (self.import_place == 0).then(|| self.import_name.trim().to_string());
            // Only suggestions made for this folder, in this project, are used, and then cleared
            let key = self.suggestion_key(&folder).unwrap_or_default();
            let overrides = self.import_ai.suggestions.remove(&key).map(|rows| import_ai::overrides(&rows)).unwrap_or(Value::Null);
            let (app, inbox, wake, flag) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), self.importing.clone());
            if let Ok(mut i) = flag.lock() {
                *i = true;
            }
            // (The pages and their links go to the project open now, never one opened while they're imported; in turn
            // as it's asked, onto the navigation as it is then: read when Import was clicked and saved whole after the
            // import, a change still on its way was undone)
            let project = crate::page_manage::open_project_id(&self.app).unwrap_or_default();
            let turn_app = app.clone();
            let importing = crate::page_manage::in_turn(app.turns(), async move {
                let app = turn_app;
                crate::page_manage::require_open(&app, &project)?;
                let navigation = taskproxy::shell_view::navigation_value(&app);
                let args = Args::new(json!({ "folder": folder, "parent": parent.clone(), "navigation": navigation, "overrides": overrides }))?;
                let result = taskproxy::commands::from_window(&app, crate::host::WINDOW, "import_page_folder", args).await?;
                crate::page_manage::save_navigation_now(&app, &project, crate::page_manage::Navigation::Value(result["navigation"].clone())).await?;
                Ok((result, parent))
            });
            taskproxy::app::spawn(async move {
                let said = async {
                    let (result, parent) = importing.await?;
                    let n = result["pages"].as_u64().unwrap_or(0);
                    let pages = format!("{n} {}", if n == 1 { "page" } else { "pages" });
                    let done = match &parent {
                        Some(p) => format!("Imported {pages} into {p}."),
                        None => format!("Imported {pages}."),
                    };
                    let skipped: Vec<String> = result["skipped"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect();
                    Ok::<_, String>(if skipped.is_empty() {
                        (done, "success")
                    } else {
                        (format!("{done} These files could not be read as text, so they were left out: {}", skipped.join(", ")), "warning")
                    })
                }
                .await;
                if let Ok(mut i) = flag.lock() {
                    *i = false;
                }
                if let Ok(mut i) = inbox.lock() {
                    i.push(match said {
                        Ok((text, variant)) => Incoming::Note("import", text, variant),
                        Err(err) => Incoming::Note("import", err, "danger"),
                    });
                }
                wake();
            });
        }
        self.note_ui(ui, "import");
    }

    /// Danger: removing the current project from Task Proxy, and writing every project's pages in the current page
    /// format, each asking first.
    fn danger_ui(&mut self, ui: &mut Ui, open: Option<(String, String)>) {
        crate::layout::screen_header(ui, "Danger", Some("Changes that are hard to undo. Each asks first."), &[]);
        let remove = crate::layout::section_header(ui, "Remove the Current Project", &[crate::widgets::Action::icon("Remove Project", "trash", "").enabled(open.is_some())]);
        ui.tooltip(&remove[0], if open.is_some() { "Remove the current project from Task Proxy" } else { "Open a project to remove it" });
        ui.wrapped_label("Remove the current project from Task Proxy. Its files and folders on this computer stay as they are, and you can add it again from the Projects tab.");
        if remove[0].clicked() {
            self.confirm_remove = true;
        }
        if self.confirm_remove {
            match &open {
                Some((name, path)) => {
                    let mut shown = true;
                    let answer = ui.confirm_dialog(&mut shown, "Remove Project", &format!("Remove the project {name} from Task Proxy? No files or folders are deleted, and you can add it again."), "Remove Project", "Cancel");
                    if answer == Some(true) {
                        self.call("remove_project", json!({ "path": path }), |r| {
                            Some(match r {
                                Ok(v) => Incoming::Note("danger", v.as_str().unwrap_or("Removed.").to_string(), "success"),
                                Err(err) => Incoming::Note("danger", err, "danger"),
                            })
                        });
                    }
                    if answer.is_some() || !shown {
                        self.confirm_remove = false;
                    }
                }
                None => self.confirm_remove = false,
            }
        }
        self.note_ui(ui, "danger");
        let label = if self.converting { "Updating Pages…" } else { "Update All Pages" };
        let update = crate::layout::section_header(ui, "Update Pages", &[crate::widgets::Action::icon(label, "refresh", "").enabled(!self.converting)]);
        ui.tooltip(&update[0], "Write every project's pages in the current page format");
        ui.wrapped_label("Write every page in every project in the current page format: a title and subtitle as front matter, and segments separated by <!-- segment --> lines, so pages read well in any markdown viewer. Pages in the older format are read as they are, and each is written in the new one when it's next saved; this writes them all now. Pages already in the new format aren't changed. The changed pages show in each project's Git Controller, to commit.");
        if update[0].clicked() {
            self.confirm_convert = true;
        }
        if self.confirm_convert {
            let count = taskproxy::shell_view::projects(&self.app).len();
            let mut shown = true;
            let message = format!(
                "Update the pages of all {count} {} to the current page format? This rewrites page files in each project's .taskproxy/pages folder. Their content stays the same, but git shows them as changed until you commit them.",
                if count == 1 { "project" } else { "projects" }
            );
            let answer = ui.confirm_dialog(&mut shown, "Update All Pages", &message, "Update Pages", "Cancel");
            if answer == Some(true) {
                self.converting = true;
                self.notes.remove("convert");
                self.call("convert_all_pages", json!({}), |r| Some(Incoming::Converted(r)));
            }
            if answer.is_some() || !shown {
                self.confirm_convert = false;
            }
        }
        self.note_ui(ui, "convert");
    }
}

/// How `Home::chosen` names project `id`'s Team Notifications.
fn notify_key(id: &str) -> String {
    format!("{id}\u{0}{NOTIFY_KEY}")
}

/// What Update All Pages says it did: the pages written in each project, and any it couldn't write.
fn converted_note(result: Result<Value, String>) -> (String, &'static str) {
    let report = match result {
        Ok(report) => report,
        Err(err) => return (format!("The pages weren't updated: {err}"), "danger"),
    };
    let pages = report["pages"].as_u64().unwrap_or(0);
    let mut lines = vec![match pages {
        0 => String::from("Every page was already in the current page format."),
        1 => String::from("Updated 1 page to the current page format."),
        n => format!("Updated {n} pages to the current page format."),
    }];
    let mut failed = false;
    for project in report["projects"].as_array().into_iter().flatten() {
        let name = project["name"].as_str().unwrap_or_default();
        let written = project["written"].as_array().map_or(0, Vec::len);
        if written > 0 {
            lines.push(format!("{name}: {written} {}", if written == 1 { "page" } else { "pages" }));
        }
        for reason in project["failed"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            failed = true;
            lines.push(format!("{name}: couldn't update {reason}"));
        }
    }
    (lines.join("\n"), if failed { "warning" } else { "success" })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The projects' icons are decoded on a thread for blocking work, never the runtime's (a logo taking seconds held
    /// a worker from every other answer) nor the window's. (On a runtime of this one thread, so a decode on the
    /// runtime's thread is one on this thread, which `DECODED_HERE` counts)
    #[tokio::test]
    async fn home_decodes_icons_off_the_runtimes_threads() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join(".taskproxy")).unwrap();
        std::fs::write(repo.join("logo.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8" fill="#0f766e"/></svg>"##).unwrap();
        std::fs::write(repo.join(".taskproxy/Project.json"), r#"{"icon":"logo.svg"}"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = repo.to_string_lossy().replace('\\', "/");
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &path);
        let mut home = Home::new(app, Arc::new(|| {}));
        let before = crate::widgets::DECODED_HERE.with(|n| n.get());
        home.refresh();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while home.icon_images.is_empty() {
            for item in home.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default() {
                home.receive(item);
            }
            assert!(std::time::Instant::now() < deadline, "the icon never arrived");
            tokio::task::yield_now().await;
        }
        assert_eq!(crate::widgets::DECODED_HERE.with(|n| n.get()), before, "nothing decoded on the runtime's thread");
    }

    /// Icons read before a newer read, landing after it, are let go: they named the projects as they were.
    #[test]
    fn homes_older_icons_landing_late_are_let_go() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut home = Home::new(app, Arc::new(|| {}));
        home.icons_asked = 2;
        let picture = || fabric_ui::images::DecodedImage { width: 1, height: 1, rgba: vec![0, 0, 0, 255] };
        home.receive(Incoming::Icons(2, vec![(String::from("/new"), picture())]));
        home.receive(Incoming::Icons(1, vec![(String::from("/old"), picture())]));
        assert!(home.icon_images.contains_key("/new") && !home.icon_images.contains_key("/old"), "the newest read's icons");
    }

    /// Update All Pages asks first, then writes the legacy pages of every project and says how many, by project.
    #[tokio::test(flavor = "multi_thread")]
    async fn update_all_pages_asks_then_writes_every_projects_pages_and_says_how_many() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = dir.path().join("site/.taskproxy/pages/a.md");
        std::fs::create_dir_all(page.parent().unwrap()).unwrap();
        std::fs::write(&page, "<webui-data data-page-title=\"Setup\"></webui-data>\n\n<webui-page-segment>\n\nRun it.\n\n</webui-page-segment>\n").unwrap();
        taskproxy::shell_view::testing::remember_project(&app, "Site", &dir.path().join("site").to_string_lossy());
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1400.0, 900.0)).steps(2);
        harness.click(Role::Tab, "Danger").steps(2);
        harness.click(Role::Button, "Update All Pages").steps(2);
        assert!(std::fs::read_to_string(&page).unwrap().starts_with("<webui-data"), "nothing is written before it's confirmed");
        harness.click(Role::Button, "Update Pages").step();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !home.borrow().notes.contains_key("convert") {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                harness.step();
            }
        })
        .await
        .expect("the report shows");
        let text = std::fs::read_to_string(&page).unwrap();
        assert!(text.starts_with("---\ntitle: \"Setup\""), "{text}");
        assert_eq!(home.borrow().notes["convert"], (String::from("Updated 1 page to the current page format.\nSite: 1 page"), "success"));
        harness.step();
        assert!(harness.query(Role::Button, "Update All Pages").is_some(), "it can be run again");
    }

    /// In a phone's width the settings' tabs are in rows over what they show, which has the whole width (2026-12-23:
    /// beside it, both were cut).
    #[test]
    fn a_phones_width_has_the_tabs_over_their_settings() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::shell_view::testing::remember_project(&app, "Site", &dir.path().join("site").to_string_lossy());
        let mut home = Home::new(app, Arc::new(|| {}));
        let mut harness = fabric_ui::Harness::new(move |ui| home.ui(ui));
        harness.set_size(vec2(1200.0, 1500.0)).steps(2);
        harness.click(Role::Tab, "Danger").steps(2);
        let tabs = |h: &fabric_ui::Harness| h.all(Role::Tab).into_iter().map(|n| n.rect).collect::<Vec<_>>();
        let button = |h: &fabric_ui::Harness| h.get(Role::Button, "Update All Pages").rect;
        assert!(tabs(&harness).iter().all(|t| t.max.x <= button(&harness).min.x), "beside them when wide");
        harness.set_size(vec2(376.0, 1500.0)).steps(2);
        let (all, at) = (tabs(&harness), button(&harness));
        assert!(all.iter().all(|t| t.max.y <= at.min.y && t.max.x <= 376.0), "over it: {all:?} {at:?}");
        assert!(all.windows(2).any(|t| t[0].min.y == t[1].min.y), "in rows: {all:?}");
    }

    /// Enter in a project's new name renames it, as its button does (2026-12-23: it did nothing).
    #[tokio::test(flavor = "multi_thread")]
    async fn enter_in_a_projects_new_name_renames_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app, Arc::new(|| {}))));
        home.borrow_mut().renaming = Some((String::from("/p/site"), String::from("Site")));
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().name_ui(ui, "/p/site", "Site", false));
        harness.set_size(vec2(600.0, 200.0)).step();
        harness.focus(Role::TextInput, "New name for Site");
        harness.type_text("Games").step();
        assert!(home.borrow().renaming.is_some(), "still being named");
        harness.press(fabric_ui::Key::Enter).step();
        assert!(home.borrow().renaming.is_none(), "renamed");
    }

    /// Let go (a remote screen's shell closing), Settings stops listening for the projects' markers.
    #[test]
    fn home_let_go_stops_listening() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let home = Home::new(app.clone(), Arc::new(|| {}));
        let inbox = home.inbox.clone();
        assert_eq!(Arc::strong_count(&inbox), 3, "its own, its listener's and this one");
        drop(home);
        assert_eq!(Arc::strong_count(&inbox), 1, "only this one, the app still running");
        drop(app);
    }

    #[test]
    fn a_tile_shows_initials_and_find_looks_in_the_name_and_folder() {
        assert_eq!(initials("Acme Storefront"), "AS");
        assert_eq!(initials("demo"), "DE");
        assert_eq!(initials("Acme Big Store"), "AS");
        assert!(matches("store", "Acme Storefront", "/x"));
        assert!(matches("CODE", "Acme", "/home/code/acme"));
        assert!(!matches("mobile", "Acme Storefront", "/x"));
        assert!(matches("  ", "Anything", "/x"));
    }

    #[test]
    fn import_offers_each_folder_with_its_markdown_files_the_whole_project_first() {
        let docs: Vec<String> = ["README.md", "docs/a.md", "docs/guide/b.md"].iter().map(|s| s.to_string()).collect();
        assert_eq!(folder_options(&docs), vec![
            (String::new(), String::from("The whole project (3 pages)")),
            (String::from("docs"), String::from("docs (2 pages)")),
            (String::from("docs/guide"), String::from("docs/guide (1 page)")),
        ]);
    }

    /// However many projects, their tiles stay in the settings' pane, within the window.
    async fn open_project(app: &AppCtx, root: &std::path::Path, name: &str) {
        std::fs::create_dir_all(root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        let args = taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": name, "path": path } })).unwrap();
        taskproxy::commands::from_window(app, "taskproxy", "get_project_data", args).await.unwrap();
    }

    /// What Team Notifications said is for the project it was said in: another project's Settings doesn't show it
    /// (2026-12-20).
    #[tokio::test(flavor = "multi_thread")]
    async fn team_notifications_note_stays_with_its_project() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        open_project(&app, &dir.path().join("first"), "First").await;
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().notify_ui(ui));
        harness.set_size(vec2(900.0, 900.0)).step();
        home.borrow_mut().notes.insert("notify", (String::from("Sent. Look for it in the channel."), "success"));
        harness.step();
        assert!(harness.tree().find_label("Sent. Look for it in the channel.").is_some(), "{}", harness.tree().dump());
        open_project(&app, &dir.path().join("second"), "Second").await;
        harness.step();
        assert!(harness.tree().find_label("Sent. Look for it in the channel.").is_none(), "{}", harness.tree().dump());
    }

    #[test]
    fn project_tiles_stay_in_the_settings_pane() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        for n in 0..12 {
            taskproxy::shell_view::testing::remember_project(&app, &format!("Project {n}"), &dir.path().join(format!("repo{n}")).to_string_lossy());
        }
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        let drawn = home.clone();
        let look = app.clone();
        // (In the app's own theme and spacing, as the window draws it)
        let mut harness = fabric_ui::Harness::new(move |ui| {
            crate::look::apply(ui, &look);
            // (Wide spacing, as larger text sizes give: the tiles' gap must count it)
            ui.ctx().theme.item_spacing.x = 16.0;
            drawn.borrow_mut().ui(ui)
        });
        harness.set_size(vec2(2333.0, 900.0)).step();
        harness.step();
        let paths: Vec<Rect> = harness.all(Role::Label).iter().filter(|l| l.label.contains("repo")).map(|l| l.rect).collect();
        assert_eq!(paths.len(), 12);
        let tabs = harness.get(Role::Tab, "Projects").rect.max.x;
        assert!(paths.iter().all(|r| r.min.x >= tabs && r.max.x <= 2333.0), "right of the tabs ({tabs}), in the window: {paths:?}");
        // The header: the title at the left, Add Project last at the right, Add Multiple Projects before it
        let title = harness.get(Role::Heading, "Your Projects").rect;
        let (many, add) = (harness.get(Role::Button, "Add Multiple Projects").rect, harness.get(Role::Button, "Add Project").rect);
        assert!(many.max.x < add.min.x && add.min.x > title.max.x, "{title:?} {many:?} {add:?}");
        assert!(harness.query(Role::TextInput, "Project Name").is_none(), "no form on the page");
        // Add Project asks in a dialog: its name, then Choose Folder
        harness.click(Role::Button, "Add Project").steps(2);
        harness.get(Role::Dialog, "Add Project");
        harness.get(Role::TextInput, "Project Name");
        harness.click(Role::Button, "Cancel").steps(2);
        assert!(harness.query(Role::Dialog, "Add Project").is_none());
    }

    /// Delete Key asks in a dialog first, and nothing is deleted when it's cancelled.
    #[tokio::test(flavor = "multi_thread")]
    async fn delete_key_asks_in_a_dialog_first() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app, Arc::new(|| {}))));
        home.borrow_mut().has_key = Some(true);
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().key_setter_ui(ui));
        harness.set_size(vec2(900.0, 600.0)).step();
        harness.click(Role::Button, "Delete Key").steps(2);
        harness.get(Role::AlertDialog, "Delete Security Key");
        harness.click(Role::Button, "Cancel").steps(2);
        assert!(harness.query(Role::AlertDialog, "Delete Security Key").is_none());
        assert_eq!(home.borrow().has_key, Some(true), "nothing deleted");
    }

    /// The AI tab's Manage Ollama and Its Models shows the Local Models tab, and its Open AI Settings the AI tab.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_ai_and_local_models_tabs_lead_to_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &dir.path().join("repo").to_string_lossy());
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        let kept = |want: &'static str| {
            let app = app.clone();
            async move {
                tokio::time::timeout(std::time::Duration::from_secs(60), async {
                    while taskproxy::shell_view::app_value(&app, TAB_KEY) != json!(want) {
                        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                    }
                })
                .await
                .expect("kept");
            }
        };
        home.borrow_mut().ai.open_local_models = true;
        harness.set_size(vec2(1200.0, 800.0)).step();
        kept("Local Models").await;
        assert!(!home.borrow().ai.open_local_models);
        home.borrow_mut().local_models.open_ai = true;
        harness.step();
        kept("AI").await;
    }

    /// Team Notifications are set for the open project on this computer, and a test message goes to the webhook its
    /// variable holds.
    #[tokio::test(flavor = "multi_thread")]
    async fn team_notifications_are_set_and_a_test_sent() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &path);
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        let hook = "https://hooks.slack.example.com/services/T1";
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", Args::new(json!({ "id": id, "patch": { "set": { "slack_hook": hook } }, "screen": "test" })).unwrap()).await.unwrap();
        let played = taskproxy::os::play(&app);
        played.reply(hook, taskproxy::os::HttpReply { status: 200, ..Default::default() });
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1600.0, 2800.0)).step();
        let wait = |what: &str, done: &dyn Fn() -> bool| {
            let started = std::time::Instant::now();
            while !done() {
                assert!(started.elapsed() < std::time::Duration::from_secs(60), "{what}");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        // Its own tab
        harness.click(Role::Tab, "Team Notifications").step();
        wait("the tab", &|| taskproxy::shell_view::app_value(&app, TAB_KEY) == json!("Team Notifications"));
        harness.step();
        // Looking at it saves nothing (it saved settings every frame until one landed)
        harness.steps(3);
        assert!(taskproxy::shell_view::project_value(&app, NOTIFY_KEY).is_some_and(|(_, v)| v.is_null()), "nothing saved by looking");
        harness.click(Role::Switch, "Send from this computer").step();
        wait("on", &|| taskproxy::shell_view::project_value(&app, NOTIFY_KEY).is_some_and(|(_, v)| v["on"] == true));
        harness.step();
        harness.click(Role::ComboBox, "Webhook address (a variable)").steps(2);
        harness.click(Role::ListBoxOption, "slack_hook").step();
        wait("the variable", &|| taskproxy::shell_view::project_value(&app, NOTIFY_KEY).is_some_and(|(_, v)| v["webhook"] == "slack_hook"));
        harness.step();
        harness.click(Role::Button, "Send a Test").step();
        wait("sent", &|| played.sent().len() == 1);
        assert_eq!(played.sent()[0].url, hook);
        // The team's wording, previewed, then saved
        harness.click(Role::Button, "Messages").steps(2);
        harness.focus(Role::MultilineTextInput, "Commit pushed");
        harness.type_text(":rocket:");
        harness.step();
        // Its fields put in with a click
        harness.click(Role::Button, "Add {branch} to Commit pushed").step();
        harness.click(Role::Button, "Add {message} to Commit pushed").step();
        harness.get_label("Preview: :rocket: main Fix the login");
        assert!(taskproxy::shell_view::project_value(&app, NOTIFY_KEY).is_some_and(|(_, v)| v["messages"].as_object().is_none_or(|m| m.is_empty())), "not saved until asked");
        harness.click(Role::Button, "Save Messages").step();
        wait("saved", &|| taskproxy::shell_view::project_value(&app, NOTIFY_KEY).is_some_and(|(_, v)| v["messages"]["commit"] == ":rocket: {branch} {message}"));
    }

    /// Two Team Notifications switches clicked before the first one's save lands are both kept, and shown on
    /// meanwhile (2026-12-10: the second was saved from the settings without the first, switching it back off). The
    /// app's saves wait until the test lets them go.
    #[tokio::test(flavor = "multi_thread")]
    async fn team_notification_switches_clicked_quickly_are_both_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &path);
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        home.borrow_mut().show_tab("Team Notifications");
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1600.0, 2800.0)).step();
        crate::ui::settled(&mut harness).await;
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        harness.click(Role::Switch, "Commits pushed").step();
        harness.click(Role::Switch, "Scripts failing").step();
        assert_eq!(harness.get(Role::Switch, "Commits pushed").toggled, Some(true.into()), "shown on before it lands");
        drop(release);
        crate::ui::settled(&mut harness).await;
        let kept = taskproxy::shell_view::project_value(&app, NOTIFY_KEY).unwrap().1;
        assert_eq!((kept["commits"].clone(), kept["failures"].clone()), (json!(true), json!(true)), "{kept}");
    }

    /// Start With One Job shows for a project until a job is chosen, which goes there and puts it away.
    #[tokio::test(flavor = "multi_thread")]
    async fn start_with_one_job_goes_to_the_job_chosen_and_is_put_away() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &path);
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1400.0, 1200.0)).step();
        harness.get(Role::Heading, "Start With One Job");
        harness.click(Role::Button, "Read Its Logs").step();
        assert_eq!(home.borrow_mut().follow.take().as_deref(), Some("/logs"));
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !taskproxy::shell_view::project_value(&app, START_DONE).is_some_and(|(_, v)| v == true) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("put away");
        harness.step();
        assert!(harness.query(Role::Heading, "Start With One Job").is_none());
    }

    /// A tab kept by its index before Remote Connections moved out still opens: Performance was 4, and Remote
    /// Connections itself opens Projects.
    #[test]
    fn a_tab_kept_by_its_old_index_still_opens_and_remote_connections_is_gone() {
        // (Indexes are of the tabs as they were, before Team Notifications, Updates and Desktop had tabs)
        let name = |kept: Value| TABS[tab_kept(&kept)].0;
        assert_eq!(name(json!(4)), "Projects", "Performance is a quick setting now");
        assert_eq!(name(json!(8)), "Danger");
        assert_eq!(name(json!(2)), "Security Key");
        assert_eq!(name(json!(3)), "Projects");
        assert_eq!(name(json!("Keymap")), "Keymap");
        assert_eq!(name(json!("Remote Connections")), "Projects");
        assert_eq!(name(Value::Null), "Projects");
        assert!(!TABS.iter().any(|(n, _)| *n == "Remote Connections"));
    }

    /// Settings shows its tabs alone: the quick settings are Tools' Settings tool (2026-12-10: a split beside the
    /// tabs); Team Notifications is a tab only with a project open.
    #[tokio::test(flavor = "multi_thread")]
    async fn settings_shows_its_tabs_without_the_quick_settings() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &dir.path().join("repo").to_string_lossy());
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(2000.0, 1400.0)).steps(2);
        harness.get(Role::Tab, "Projects");
        assert!(harness.query(Role::Tab, "Team Notifications").is_none(), "no project open");
        assert!(harness.query(Role::Heading, "Application Updates").is_none() && harness.query(Role::Button, "View").is_none(), "no quick settings and no split");
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        std::fs::create_dir_all(&path).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        harness.steps(2);
        harness.get(Role::Tab, "Team Notifications");
    }

    /// Tools' Settings tool is the quick settings as cards in a grid (Application Updates, Title Bar, Plugins, Websites in Pages,
    /// Performance, Graphics, Tray Icon, Screen Saver), two columns where there's room; Title Bar keeps the bar's side.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_settings_tool_holds_the_quick_settings_in_a_grid() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().settings_tool_ui(ui));
        harness.set_size(vec2(760.0, 1400.0)).steps(2);
        let heads: Vec<Rect> = ["Application Updates", "Title Bar", "Plugins", "Websites in Pages", "Performance", "Graphics", "Tray Icon", "Screen Saver"].iter().map(|h| harness.get(Role::Heading, h).rect).collect();
        let mut columns: Vec<i32> = heads.iter().map(|r| r.min.x.round() as i32).collect();
        columns.sort();
        columns.dedup();
        assert_eq!(columns.len(), 2, "a grid: {heads:?}");
        assert!(harness.query(Role::Tab, "Projects").is_none(), "no tabs");
        harness.click(Role::Button, "Open Plugins").step();
        assert_eq!(home.borrow_mut().open_tool.take(), Some("plugins"));
        // The title bar along the top, kept, and back along the bottom
        assert!(!crate::shell::title_bar_top(&app), "along the bottom until chosen");
        harness.click(Role::RadioButton, "Top").step();
        let started = std::time::Instant::now();
        while !crate::shell::title_bar_top(&app) {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "kept");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        harness.click(Role::RadioButton, "Bottom").step();
        while crate::shell::title_bar_top(&app) {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "kept");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Choosing Import, Security Key, then Import again keeps Import shown when the first Import's save lands while
    /// Security Key is kept and the last choice's save is still on its way, and a save that fails keeps the choice
    /// shown and says so (2026-12-09: the first Import's save let the kept Security Key show until the last landed,
    /// and a failed save was taken as kept). On one thread, so no save lands until the test says.
    #[tokio::test]
    async fn only_the_latest_choices_save_lets_the_kept_tab_show() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", Args::new(json!({ "patch": { "set": { TAB_KEY: "Security Key" } } })).unwrap()).await.unwrap();
        let mut home = Home::new(app, Arc::new(|| {}));
        home.show_tab("Import");
        home.show_tab("Security Key");
        home.show_tab("Import");
        home.receive(Incoming::TabSaved(1, Ok(())));
        home.receive(Incoming::TabSaved(2, Ok(())));
        assert_eq!(home.tab_value(), json!("Import"), "the latest choice, while its save is on its way");
        home.receive(Incoming::TabSaved(2, Err(String::from("An earlier choice's failure."))));
        assert!(!home.notes.contains_key("tab"), "not the choice shown");
        home.receive(Incoming::TabSaved(3, Err(String::from("The disk is full."))));
        assert_eq!(home.tab_value(), json!("Import"), "still shown when its save failed");
        assert_eq!(home.notes.get("tab").map(|(text, _)| text.as_str()), Some("The tab chosen couldn't be kept: The disk is full."));
        // A later choice, saved, shows the tab kept and lets the note go
        home.show_tab("AI");
        assert!(!home.notes.contains_key("tab"));
        home.receive(Incoming::TabSaved(4, Ok(())));
        assert_eq!(home.tab_chosen, None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_tab_chosen_is_kept_and_a_generated_key_can_be_saved() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        // Settings show once there's a project (before it, the page that adds the first one)
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &dir.path().join("repo").to_string_lossy());
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 800.0)).step();
        assert_eq!(harness.get(Role::Tab, "Projects").selected, Some(true));
        harness.click(Role::Tab, "Security Key").step();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while taskproxy::shell_view::app_value(&app, TAB_KEY) != json!("Security Key") {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("kept");
        // (Whether there's a key answered first: Delete Key comes with it, and moves Generate Key)
        crate::ui::settle(&mut harness);
        assert!(harness.get(Role::Button, "Save Key").disabled);
        harness.click(Role::Button, "Generate Key").step();
        assert_eq!(home.borrow().key.split(' ').count(), 5);
        harness.step();
        assert!(!harness.get(Role::Button, "Save Key").disabled);
    }

    /// Save Key, the key's primary action, ends at the row's right edge, with Delete Key and Generate Key at its left.
    #[tokio::test(flavor = "multi_thread")]
    async fn save_key_is_at_the_rows_right_and_delete_and_generate_at_its_left() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut home = Home::new(app, Arc::new(|| {}));
        home.has_key = Some(true);
        let row = std::rc::Rc::new(std::cell::Cell::new(fabric_ui::Rect::default()));
        let seen = row.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let (at, w) = (ui.cursor(), ui.available_width());
            home.key_setter_ui(ui);
            seen.set(fabric_ui::Rect::from_min_size(at, vec2(w, 1.0)));
        });
        harness.set_size(vec2(900.0, 600.0)).step();
        let row = row.get();
        let (delete, generate, save) = (harness.get(Role::Button, "Delete Key").rect, harness.get(Role::Button, "Generate Key").rect, harness.get(Role::Button, "Save Key").rect);
        assert!((delete.min.x - row.min.x).abs() < 0.5 && delete.max.x < generate.min.x, "Delete Key, then Generate Key, at the left: {delete:?} {generate:?}");
        assert!((save.max.x - row.max.x).abs() < 0.5, "Save Key at the right edge: {save:?} in {row:?}");
        assert!((save.center().y - delete.center().y).abs() < 0.5, "on one row");
    }

    /// A tab clicked shows at once and stays shown while its save hasn't landed (2026-12-09: the tab shown was read
    /// back from app data, so the one before came back until the save landed, and a check a frame or two after a
    /// click failed on CI).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_settings_tab_clicked_stays_shown_before_its_save_lands() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/setup.md"), "# Setup\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &path);
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_project_data", taskproxy::commands::Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 900.0)).step();
        // (The app's saves wait behind this one until it's let go)
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        harness.click(Role::Tab, "Import").steps(3);
        assert_eq!(harness.get(Role::Tab, "Import").selected, Some(true), "the tab clicked, though its save waits");
        assert!(harness.tree().dump().contains("Import Pages"), "its content");
        drop(release);
        // Once saved, it's the one kept
        crate::ui::settled(&mut harness).await;
        assert_eq!(taskproxy::shell_view::app_value(&app, TAB_KEY), json!("Import"));
        assert_eq!(harness.get(Role::Tab, "Import").selected, Some(true));
    }

    /// Import's Suggest with AI has Instructions for AI, opening the markdown import's own, as the web row does
    /// (2026-12-05: the native row had no Instructions button).
    #[tokio::test(flavor = "multi_thread")]
    async fn import_suggest_with_ai_opens_the_markdown_imports_instructions_for_ai() {
        use crate::ai_instructions::LABEL;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/setup.md"), "# Setup\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &path);
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_project_data", taskproxy::commands::Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let on = taskproxy::commands::Args::new(json!({ "patch": { "set": { "app-ai-integrations": { "markdown": true } } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", on).await.unwrap();
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        // (A provider's model, without reading the providers, which needs the keychain)
        home.borrow_mut().import_ai.models = Some(vec![crate::ai::AiModel { provider: String::from("p1"), model: String::from("m"), label: String::from("P1: m"), command: false }]);
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 900.0)).step();
        harness.click(Role::Tab, "Import").step();
        harness.step();
        assert!(harness.query(Role::Button, "Suggest with AI").is_some());
        harness.click(Role::Button, LABEL).step();
        harness.step();
        harness.get(Role::Dialog, LABEL);
        assert!(harness.query(Role::Tab, "Markdown Import").is_some(), "the markdown import's own instructions");
        assert!(harness.query(Role::Tab, "Commit Messages").is_none());
    }

    /// Settings taller than the window scroll with the wheel, to what's below.
    #[tokio::test(flavor = "multi_thread")]
    async fn settings_taller_than_the_window_scroll_with_the_wheel() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        for n in 0..40 {
            taskproxy::shell_view::testing::remember_project(&app, &format!("Project {n:02}"), &dir.path().join(format!("p{n}")).to_string_lossy());
        }
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 600.0)).steps(2);
        let before = harness.get(Role::Button, "Project 39's icon").rect;
        assert!(before.min.y > 600.0, "the last project starts below the window: {before:?}");
        for _ in 0..30 {
            // (A turn toward you, as the wheel's y is negative, scrolls down to what's below)
            harness.scroll_at(vec2(600.0, 300.0), vec2(0.0, -120.0));
        }
        let after = harness.get(Role::Button, "Project 39's icon").rect;
        assert!(after.min.y < 600.0 && after.min.y < before.min.y, "scrolled into view: {before:?} -> {after:?}");
    }

    /// A project's icon opens a grid of its images, No icon first; the one picked is saved in its Project.json, and
    /// the icons are read again for the nav's picker.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_projects_icon_is_chosen_from_its_images_and_saved_with_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join("assets")).unwrap();
        std::fs::write(repo.join("assets/logo.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8" fill="#0f766e"/></svg>"##).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = repo.to_string_lossy().replace('\\', "/");
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &path);
        let home = std::rc::Rc::new(std::cell::RefCell::new(Home::new(app.clone(), Arc::new(|| {}))));
        let drawn = home.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 800.0)).step();
        harness.click(Role::Button, "Repo's icon").step();
        crate::ui::settle(&mut harness);
        assert!(harness.query(Role::Button, "logo.svg").is_some(), "No logo.svg showed:\n{}", harness.tree().dump());
        assert_eq!(harness.get(Role::Button, "No icon").selected, Some(true));
        harness.click(Role::Button, "logo.svg").step();
        crate::ui::settle(&mut harness);
        assert!(home.borrow().chooser.is_none(), "the chooser closed once saved");
        let saved = std::fs::read_to_string(repo.join(".taskproxy/Project.json")).unwrap();
        assert!(saved.contains("assets/logo.svg"), "{saved}");
        assert!(home.borrow().icons_changed);
        assert!(harness.query(Role::Button, "logo.svg").is_none(), "the chooser closed");
    }
}
