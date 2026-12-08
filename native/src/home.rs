//! The native Settings page, the app's home once it has a key and a project (`d/home_settings.md`), as the web one
//! is: the current project in the heading (renamed by clicking its name), the settings' tabs down the left (Projects,
//! Import, Security Key, Remote Connections, Performance, AI, Local Models and Danger), the Application Updates and
//! Plugins cards on the right, and the app's links below.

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
pub const TABS: [(&str, &str); 9] = [
    ("Projects", "folder-open"),
    ("Import", "download"),
    ("Security Key", "key"),
    ("Remote Connections", "mobile"),
    ("Performance", "gauge"),
    ("AI", "robot"),
    ("Local Models", "microchip"),
    ("Keymap", "keyboard"),
    ("Danger", "exclamation"),
];
/// The tab chosen, kept as the web one keeps it.
/// The Rename pencil beside a project's name, as large as the web one.
const PENCIL: f32 = 28.0;

/// Between project tiles.
const TILE_GAP: f32 = 8.0;

/// Between the page's settings and the cards beside them.
const CARDS_GAP: f32 = 24.0;

/// The current project's icon in the heading.
const ICON_SIDE: f32 = 44.0;

/// What `f` draws, `height` tall, centred on a row `row` tall.
fn at_middle<R>(ui: &mut Ui, row: f32, height: f32, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.add_space(((row - height) / 2.0).max(0.0));
        f(ui)
    })
}

const TAB_KEY: &str = "session-settings-tab-index";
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
    Icons(Vec<(String, fabric_ui::images::DecodedImage)>),
    /// A note for a part of the page: which, the text and its variant.
    Note(&'static str, String, &'static str),
    HasKey(bool),
    ImportModels(Vec<crate::ai::AiModel>),
    Suggested { id: String, key: String, result: Result<Vec<import_ai::Row>, String> },
    /// A project's images for its icon chooser, and the one it uses.
    IconImages(String, Result<(Vec<String>, Option<String>), String>),
    /// One image's pixels, for the chooser.
    IconPicture(String, String, Option<fabric_ui::images::DecodedImage>),
    /// An icon saved, or why it wasn't.
    IconSaved(Option<String>),
    /// Every project's pages written in the native format: the report, or why not.
    Converted(Result<Value, String>),
}

pub struct Home {
    app: AppCtx,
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
    /// Asking before every project's pages are written in the native format, and whether that's running.
    confirm_convert: bool,
    converting: bool,
    pub confirm_delete_key: bool,
    /// Notes by the part of the page they're about.
    pub notes: HashMap<&'static str, (String, &'static str)>,
    /// A page of the app a link went to, for the shell to show.
    pub follow: Option<String>,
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
    /// The Remote Connections tab.
    pub remote: crate::remote::Remote,
}

impl Home {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Home {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        {
            // Each project's markers as they're read: with many projects, waiting for all of them took seconds
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                if let Some((ci, path, value)) = crate::git::project_status_event(event, payload)
                    && let Ok(mut inbox) = inbox.lock()
                {
                    inbox.push(Incoming::One(ci, path, value));
                    wake();
                }
            });
        }
        Home {
            settings: Settings::new(app.clone(), wake.clone()),
            remote: crate::remote::Remote::new(app.clone(), wake.clone()),
            ai: crate::ai_settings::AiSettings::new(app.clone(), wake.clone()),
            local_models: crate::local_models::LocalModels::new(app.clone(), wake.clone()),
            keymap: crate::keys::KeymapTab::default(),
            import_ai: import_ai::ImportAi::default(),
            app,
            inbox,
            wake,
            read: false,
            status: Value::Null,
            ci: Value::Null,
            icon_images: HashMap::new(),
            icons: HashMap::new(),
            chooser: None,
            stale_textures: Vec::new(),
            icons_changed: false,
            find: String::new(),
            renaming: None,
            new_name: String::new(),
            key: String::new(),
            has_key: None,
            confirm_remove: false,
            confirm_convert: false,
            converting: false,
            confirm_delete_key: false,
            notes: HashMap::new(),
            follow: None,
            import_folder: 0,
            import_place: 0,
            import_name: String::new(),
            import_named_for: None,
            importing: Arc::default(),
        }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Option<Incoming> + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(ordered, async move {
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
    pub fn refresh(&mut self) {
        self.read = true;
        self.call("get_project_git_status", json!({}), |r| r.ok().map(Incoming::Status));
        self.call("get_project_ci_status", json!({}), |r| r.ok().map(Incoming::Ci));
        self.call("has_securitykey", json!({}), |r| Some(Incoming::HasKey(r.ok().and_then(|v| v.as_bool()).unwrap_or(false))));
        self.call("get_project_icons", json!({}), |r| {
            let list = r.ok()?.as_array().cloned().unwrap_or_default();
            let icons = list
                .iter()
                .filter_map(|item| {
                    let path = item["path"].as_str()?.replace('\\', "/");
                    let data = item["icon"].as_str()?;
                    let (_, encoded) = data.split_once(";base64,")?;
                    use base64::Engine;
                    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).ok()?;
                    Some((path, crate::widgets::decode_picture(&bytes)?))
                })
                .collect();
            Some(Incoming::Icons(icons))
        });
    }

    fn receive(&mut self, item: Incoming) {
        match item {
            Incoming::Status(v) => self.status = v,
            Incoming::ImportModels(models) => self.import_ai.models = Some(models),
            Incoming::Suggested { id, key, result } => self.suggested(id, key, result),
            Incoming::Ci(v) => self.ci = v,
            Incoming::One(ci, path, value) => crate::git::set_project_value(if ci { &mut self.ci } else { &mut self.status }, path, value),
            Incoming::Icons(list) => {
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
            let r = ui.text_edit(&mut text, &format!("New name for {name}"));
            self.renaming = Some((path.to_string(), text.clone()));
            // Cancel at the left edge, Rename at the right
            let (cancel, rename) = crate::widgets::action_row(ui, |ui| ui.small_button("Cancel"), &[crate::widgets::Action::new("Rename", "primary")]);
            if cancel.clicked() {
                self.renaming = None;
            }
            if (rename[0].clicked() || (r.lost_focus && ui.key_pressed(fabric_ui::Key::Enter))) && !text.trim().is_empty() {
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
            Some(file) => crate::webui_md::app_file(file)
                .iter()
                .find_map(|b| match b {
                    crate::webui_md::Block::Data { title, subtitle } => Some((title.clone(), subtitle.clone())),
                    _ => None,
                })
                .unwrap_or_default(),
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
            let blocks = crate::webui_md::app_file(file);
            let mut link = None;
            ui.scroll_area(("home", file), f32::INFINITY, |ui| {
                ui.add_space(8.0);
                let screen = std::cell::RefCell::new(&mut *self);
                link = crate::webui_md::ui_with(ui, file, &blocks, &mut |ui, name| {
                    let mut home = screen.borrow_mut();
                    match name {
                        "app-security-key-setter" => home.key_setter_ui(ui),
                        "app-add-project" => {
                            home.add_project_ui(ui);
                            // (Added, home moves on to Settings)
                        }
                        "app-update-manager" => home.settings.updates_ui(ui),
                        _ => {}
                    }
                });
            });
            self.follow = link.filter(|l| l.starts_with('/'));
            return;
        }
        let open = taskproxy::shell_view::open_project(&self.app);
        let theme = ui.theme().clone();
        ui.scroll_area("home", f32::INFINITY, |ui| {
            ui.add_space(8.0);
            // The current project, in the heading
            if let Some(open) = &open {
                // (Each centred on the row, as the web heading's are)
                let line = ui.layout_heading("Ag").size.y;
                let row = line.max(ICON_SIDE);
                ui.horizontal(|ui| {
                    at_middle(ui, row, line, |ui| ui.heading("Current project:"));
                    at_middle(ui, row, ICON_SIDE, |ui| self.icon_ui(ui, &open.path.replace('\\', "/"), &open.name, ICON_SIDE));
                    at_middle(ui, row, line, |ui| self.name_ui(ui, &open.path.replace('\\', "/"), &open.name, true));
                });
            }
            ui.add_space(8.0);
            // The tabs, what the chosen one holds, and the cards on the right
            let width = ui.available_width();
            let start = ui.cursor();
            let tabs_w = 220.0_f32.min(width * 0.25);
            let side_w = 360.0_f32.min(width * 0.3);
            let content_w = (width - tabs_w - side_w - 12.0 - CARDS_GAP).max(200.0);
            let tabs = Rect::from_min_size(start, vec2(tabs_w, 10_000.0));
            let content = Rect::from_min_size(vec2(start.x + tabs_w + 12.0, start.y), vec2(content_w, 10_000.0));
            let side = Rect::from_min_size(vec2(content.max.x + CARDS_GAP, start.y), vec2(side_w, 10_000.0));
            let mut chosen = taskproxy::shell_view::app_value(&self.app, TAB_KEY).as_u64().unwrap_or(0) as usize;
            let mut t = ui.child_ui(tabs, Direction::Vertical);
            for (at, (name, icon)) in TABS.iter().enumerate() {
                let theme_name = if at == chosen { "active" } else { "primary" };
                let bg = crate::widgets::color(&t, theme_name).unwrap_or(theme.accent);
                let rect = t.allocate(vec2(tabs_w, theme.row_height + 14.0));
                let id = t.make_id(("settings-tab", at));
                let r = t.interact(rect, id, Sense::CLICK);
                t.paint_rect(rect, if r.hovered { fabric_ui::widgets::mix(bg, Color::WHITE, 0.85) } else { bg }, theme.radius * 2.0);
                let ink = crate::widgets::text_on(bg);
                let side = theme.text_size * 1.3;
                crate::icons::paint(&mut t, icon, Rect::from_min_size(vec2(rect.min.x + 14.0, rect.center().y - side / 2.0), vec2(side, side)), ink);
                let g = t.layout_text(name, theme.text_size * 1.05, None);
                t.paint_galley(vec2(rect.min.x + 22.0 + side, rect.center().y - g.size.y / 2.0), &g, ink);
                t.access(&r, Role::Tab, name).selected = Some(at == chosen);
                if r.clicked() && at != chosen {
                    chosen = at;
                    self.save_app(TAB_KEY, json!(at));
                }
                t.add_space(4.0);
            }
            let tabs_used = t.used_rect();
            drop(t);
            let mut c = ui.child_ui(content, Direction::Vertical);
            match TABS[chosen.min(TABS.len() - 1)].0 {
                "Projects" => self.projects_ui(&mut c),
                "Security Key" => self.key_ui(&mut c),
                "Import" => self.import_ui(&mut c),
                "Performance" => self.settings.performance_ui(&mut c),
                "Remote Connections" => self.remote.ui(&mut c),
                "AI" => self.ai.ui(&mut c),
                "Local Models" => self.local_models.ui(&mut c),
                "Keymap" => self.keymap.ui(&mut c, &self.app),
                _ => self.danger_ui(&mut c, open.as_ref().map(|o| (o.name.clone(), o.path.clone()))),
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
            if let Some(at) = jump.and_then(|name| TABS.iter().position(|(n, _)| *n == name)) {
                self.save_app(TAB_KEY, json!(at));
            }
            let mut s = ui.child_ui(side, Direction::Vertical);
            self.card(&mut s, "Application Updates", "download|fill", |home, ui| home.settings.updates_ui(ui));
            s.add_space(8.0);
            self.card(&mut s, "Tray Icon", "inbox|fill", |home, ui| home.settings.tray_ui(ui));
            s.add_space(8.0);
            self.card(&mut s, "Screen Saver", "moon|fill", |home, ui| home.settings.screen_saver_ui(ui));
            s.add_space(8.0);
            self.card(&mut s, "Plugins", "puzzle-piece|fill", |_, ui| {
                ui.wrapped_label("Plugins add integrations such as Jira. Manage them from Tools, the toolbox at the top right, on its Plugins tab.");
            });
            let side_used = s.used_rect();
            drop(s);
            let bottom = tabs_used.max.y.max(content_used.max.y).max(side_used.max.y);
            ui.reserve(Rect::from_min_max(start, vec2(start.x + width, bottom)));
            ui.add_space(16.0);
            ui.separator();
            ui.add_space(12.0);
            // The app's links
            ui.horizontal_wrapped(|ui| {
                ui.add_space((ui.available_width() - 620.0).max(0.0) / 2.0);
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
        });
        // The icon chooser, over the page, while it's open
        self.icon_chooser_ui(ui);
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

    fn save_app(&self, key: &str, value: Value) {
        self.call("patch_app_data", json!({ "patch": { "set": { key: value } }, "screen": "native-home" }), |_| None);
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
        ui.heading("Your projects");
        // Git across many of them at once
        if !projects.is_empty() && crate::widgets::icon_button(ui, "layers", "Git Across Repos", "info").clicked() {
            self.follow = Some(String::from("/repos"));
        }
        self.note_ui(ui, "projects");
        if projects.is_empty() {
            ui.wrapped_label("No projects yet. Add one below.");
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
        ui.add_space(12.0);
        ui.heading("Add a project");
        self.add_project_ui(ui);
    }

    /// Adding a project (`app-add-project`): its name, Select Project Folder, and Add Multiple Projects.
    fn add_project_ui(&mut self, ui: &mut Ui) {
        let theme = ui.theme().clone();
        // The name, Select Project Folder and Add Multiple Projects on one line, as the web one has them
        ui.horizontal_wrapped(|ui| {
            let buttons_w = crate::widgets::buttons_width(ui, &["Select Project Folder", "Add Multiple Projects"]) + theme.item_spacing.x;
            let field = ui.allocate(vec2((ui.available_width() - buttons_w).max(160.0), theme.row_height));
            ui.child_ui(field, Direction::Vertical).text_edit(&mut self.new_name, "Project Name");
            if crate::widgets::button(ui, "Select Project Folder", "primary").clicked() {
                self.note("add", "Selecting folder", "info");
                let name = self.new_name.clone();
                self.call("add_project", json!({ "name": name }), |r| {
                    Some(match r {
                        Ok(v) if !v.is_null() => Incoming::Note("add", v.as_str().unwrap_or("Added.").to_string(), "success"),
                        Ok(_) => Incoming::Note("add", String::from("No folder was chosen."), "info"),
                        Err(err) => Incoming::Note("add", err, "danger"),
                    })
                });
            }
            if crate::widgets::button(ui, "Add Multiple Projects", "secondary").clicked() {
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
        });
        self.note_ui(ui, "add");
    }

    /// Security Key: setting a new key (typed or generated), or deleting the one in the keychain.
    fn key_ui(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Set a new security key, or delete the one saved in this computer's keychain.");
        crate::widgets::quote(ui, "Deleting your key only removes it from your keychain. Your encrypted secrets stay, and come back when you enter the same key again.", "warning");
        self.key_setter_ui(ui);
    }

    /// The key setter (`app-security-key-setter`): the key typed or generated, Save Key, and Delete Key when one is saved.
    fn key_setter_ui(&mut self, ui: &mut Ui) {
        ui.text_edit_multiline(&mut self.key, "Security Key", 3);
        let ready = self.key.trim().chars().count() >= MIN_KEY;
        // Delete Key and Generate Key at the left edge, Save Key at the right
        let has_key = self.has_key == Some(true);
        let ((delete, generate), save) = crate::widgets::action_row(
            ui,
            |ui| {
                let delete = has_key && crate::widgets::button(ui, "Delete Key", "danger").clicked();
                (delete, crate::widgets::button(ui, "Generate Key", "secondary").clicked())
            },
            &[crate::widgets::Action::new("Save Key", "primary").enabled(ready)],
        );
        if delete {
            self.confirm_delete_key = true;
        }
        if generate {
            self.key = taskproxy::shell_view::new_security_key();
        }
        {
            let r = &save[0];
            ui.tooltip(r, if ready { "Save this security key" } else { "Type or generate a key of at least 20 characters to save it" });
            if r.clicked() {
                self.note("key", "Setting key, please wait", "info");
                let key = self.key.trim().to_string();
                self.call("set_securitykey", json!({ "securityKey": key }), |r| {
                    Some(match r {
                        Ok(v) => Incoming::Note("key", v.as_str().unwrap_or("Saved.").to_string(), "success"),
                        Err(err) => Incoming::Note("key", err, "danger"),
                    })
                });
                // (Saved, home moves on to the first project, as the web one does)
                self.call("has_securitykey", json!({}), |r| Some(Incoming::HasKey(r.ok().and_then(|v| v.as_bool()).unwrap_or(false))));
            }
        }
        if self.confirm_delete_key {
            crate::widgets::alert(ui, "Delete your security key? Your saved projects and variables cannot be read again unless you re-enter this exact key.", "danger", false);
            let (cancel, delete) = crate::widgets::action_row(ui, |ui| ui.button("Cancel"), &[crate::widgets::Action::new("Delete", "danger")]);
            if cancel.clicked() {
                self.confirm_delete_key = false;
            }
            if delete[0].clicked() {
                self.confirm_delete_key = false;
                self.call("delete_securitykey", json!({}), |r| {
                    Some(match r {
                        Ok(v) => Incoming::Note("key", v.as_str().unwrap_or("Deleted.").to_string(), "success"),
                        Err(err) => Incoming::Note("key", err, "danger"),
                    })
                });
                self.has_key = Some(false);
            }
        }
        self.note_ui(ui, "key");
    }

    /// Import: a folder of the project's markdown files made pages, nested in the navigation as in its subfolders,
    /// in a new folder or at the top. The files themselves are left as they are.
    fn import_ui(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Turn a folder of markdown files in this project into pages, nested in the navigation as they are in its subfolders. The files themselves are left as they are.");
        let Some(open) = taskproxy::shell_view::open_project(&self.app) else { return };
        let docs = taskproxy::shell_view::project_docs(&self.app);
        if docs.is_empty() {
            ui.wrapped_label("This project has no markdown files to import.");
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
            let navigation = taskproxy::shell_view::navigation_value(&self.app);
            taskproxy::app::spawn(async move {
                let said = async {
                    let args = Args::new(json!({ "folder": folder, "parent": parent, "navigation": navigation, "overrides": overrides }))?;
                    let result = taskproxy::commands::from_window(&app, crate::host::WINDOW, "import_page_folder", args).await?;
                    taskproxy::shell_view::save_navigation_value(&app, result["navigation"].clone()).await?;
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

    /// Danger: removing the current project from Task Proxy, after asking.
    fn danger_ui(&mut self, ui: &mut Ui, open: Option<(String, String)>) {
        ui.wrapped_label("Remove the current project from Task Proxy. Its files and folders on this computer stay as they are, and you can add it again from the Projects tab.");
        let r = ui.add_enabled(open.is_some(), |ui| crate::widgets::button(ui, "Remove Project", "danger"));
        ui.tooltip(&r, if open.is_some() { "Remove the current project from Task Proxy" } else { "Open a project to remove it" });
        if r.clicked() {
            self.confirm_remove = true;
        }
        if self.confirm_remove
            && let Some((name, path)) = open
        {
            ui.wrapped_label(&format!("Are you sure you want to remove the project {name}?"));
            crate::widgets::alert(ui, "This will only remove the project from Task Proxy. No files or folders will be deleted.", "danger", false);
            let (cancel, remove) = crate::widgets::action_row(ui, |ui| ui.button("Cancel"), &[crate::widgets::Action::new("Remove", "danger")]);
            if cancel.clicked() {
                self.confirm_remove = false;
            }
            if remove[0].clicked() {
                self.confirm_remove = false;
                self.call("remove_project", json!({ "path": path }), |r| {
                    Some(match r {
                        Ok(v) => Incoming::Note("danger", v.as_str().unwrap_or("Removed.").to_string(), "success"),
                        Err(err) => Incoming::Note("danger", err, "danger"),
                    })
                });
            }
        }
        self.note_ui(ui, "danger");
        ui.add_space(16.0);
        ui.heading("Update Pages");
        ui.wrapped_label("Write every page in every project in the native app's format: a title and subtitle as front matter, and segments separated by <!-- segment --> lines, so pages read well in any markdown viewer. Pages in the web app's format are read as they are, and each is written in the new one when it's next saved; this writes them all now. Pages already in the new format aren't changed. The changed pages show in each project's Git Controller, to commit.");
        let r = ui.add_enabled(!self.converting, |ui| crate::widgets::button(ui, if self.converting { "Updating Pages…" } else { "Update All Pages" }, "warning"));
        ui.tooltip(&r, "Write every project's pages in the native format");
        if r.clicked() {
            self.confirm_convert = true;
        }
        if self.confirm_convert {
            let count = taskproxy::shell_view::projects(&self.app).len();
            ui.wrapped_label(&format!("Update the pages of all {count} {} to the native format?", if count == 1 { "project" } else { "projects" }));
            crate::widgets::alert(ui, "This rewrites page files in each project's .taskproxy/pages folder. Their content stays the same, but the files change, and git shows them as changed until you commit them.", "warning", false);
            let (cancel, update) = crate::widgets::action_row(ui, |ui| ui.button("Cancel"), &[crate::widgets::Action::new("Update Pages", "warning")]);
            if cancel.clicked() {
                self.confirm_convert = false;
            }
            if update[0].clicked() {
                self.confirm_convert = false;
                self.converting = true;
                self.notes.remove("convert");
                self.call("convert_all_pages", json!({}), |r| Some(Incoming::Converted(r)));
            }
        }
        self.note_ui(ui, "convert");
    }
}

/// What Update All Pages says it did: the pages written in each project, and any it couldn't write.
fn converted_note(result: Result<Value, String>) -> (String, &'static str) {
    let report = match result {
        Ok(report) => report,
        Err(err) => return (format!("The pages weren't updated: {err}"), "danger"),
    };
    let pages = report["pages"].as_u64().unwrap_or(0);
    let mut lines = vec![match pages {
        0 => String::from("Every page was already in the native format."),
        1 => String::from("Updated 1 page to the native format."),
        n => format!("Updated {n} pages to the native format."),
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
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            while !home.borrow().notes.contains_key("convert") {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                harness.step();
            }
        })
        .await
        .expect("the report shows");
        let text = std::fs::read_to_string(&page).unwrap();
        assert!(text.starts_with("---\ntitle: \"Setup\""), "{text}");
        assert_eq!(home.borrow().notes["convert"], (String::from("Updated 1 page to the native format.\nSite: 1 page"), "success"));
        harness.step();
        assert!(harness.query(Role::Button, "Update All Pages").is_some(), "it can be run again");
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

    /// However many projects, their tiles stay in their column, clear of the cards beside it.
    #[test]
    fn project_tiles_stay_clear_of_the_cards_beside_them() {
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
        let cards = harness.get(Role::Heading, "Application Updates").rect.min.x;
        let paths: Vec<Rect> = harness.all(Role::Label).iter().filter(|l| l.label.contains("repo")).map(|l| l.rect).collect();
        assert_eq!(paths.len(), 12);
        assert!(paths.iter().all(|r| r.max.x < cards - 16.0), "{cards}: {paths:?}");
        // Adding a project: its name and both buttons on one line
        let field = harness.get(Role::TextInput, "Project Name").rect;
        for button in ["Select Project Folder", "Add Multiple Projects"] {
            let b = harness.get(Role::Button, button).rect;
            assert!(b.min.y < field.max.y && b.max.y > field.min.y && b.min.x > field.max.x, "{button} beside the name: {field:?} {b:?}");
        }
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
        let kept = |want: usize| {
            let app = app.clone();
            async move {
                tokio::time::timeout(std::time::Duration::from_secs(10), async {
                    while taskproxy::shell_view::app_value(&app, TAB_KEY) != json!(want) {
                        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                    }
                })
                .await
                .expect("kept");
            }
        };
        let at = |name: &str| TABS.iter().position(|(n, _)| *n == name).unwrap();
        home.borrow_mut().ai.open_local_models = true;
        harness.set_size(vec2(1200.0, 800.0)).step();
        kept(at("Local Models")).await;
        assert!(!home.borrow().ai.open_local_models);
        home.borrow_mut().local_models.open_ai = true;
        harness.step();
        kept(at("AI")).await;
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
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while taskproxy::shell_view::app_value(&app, TAB_KEY) != json!(2) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("kept");
        harness.step();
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
        let until = |harness: &mut fabric_ui::Harness<'_, ()>, label: &str| {
            for _ in 0..1000 {
                if harness.query(Role::Button, label).is_some() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
                harness.step();
            }
            panic!("No {label} showed:\n{}", harness.tree().dump());
        };
        until(&mut harness, "logo.svg");
        assert_eq!(harness.get(Role::Button, "No icon").selected, Some(true));
        harness.click(Role::Button, "logo.svg").step();
        for _ in 0..1000 {
            if home.borrow().chooser.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            harness.step();
        }
        let saved = std::fs::read_to_string(repo.join(".taskproxy/Project.json")).unwrap();
        assert!(saved.contains("assets/logo.svg"), "{saved}");
        assert!(home.borrow().icons_changed);
        assert!(harness.query(Role::Button, "logo.svg").is_none(), "the chooser closed");
    }
}
