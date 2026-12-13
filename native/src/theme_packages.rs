//! The Plugins tool's Themes tab: a card for each theme package installed (what it adds, its themes as the Theme tool
//! shows them, to choose one, and whose work they're based on) and for each in the catalog to install. Theme packages
//! are the app's, for every project, and their themes are chosen in the Theme tool too.

use crate::look::{self, Choice};
use crate::widgets::PADDING;
use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::theme_packages::ThemePackage;

enum Incoming {
    /// The packages installed and the catalog, for read `ask`.
    Loaded { ask: u64, installed: Listed, catalog: Listed },
    /// A package installed or removed (or why not): said by the package, and the packages read again now that it's
    /// done. With the theme to choose once it's installed.
    Changed { id: String, text: String, variant: &'static str, choose: Option<String> },
}

/// Packages as listed (installed, or in the catalog), or why they couldn't be.
type Listed = Result<Vec<Value>, String>;

pub struct ThemePackages {
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    loaded: Option<(Listed, Listed)>,
    asked: bool,
    /// The last read of the packages: only its answer is taken, so one asked before an install can't land after the
    /// read that follows it and show the package missing.
    load_ask: u64,
    /// What an install or removal said, by the package's card: its id, the text and its variant.
    pub note: Option<(String, String, &'static str)>,
    /// Remove asking first: the package's id and name.
    pub confirm_remove: Option<(String, String)>,
}

/// The package as a theme package, to make its themes (a catalog entry has the same fields, with its themes).
fn package_of(value: &Value) -> Option<ThemePackage> {
    serde_json::from_value(value.clone()).ok()
}

impl ThemePackages {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> ThemePackages {
        ThemePackages { app, inbox: Arc::default(), wake, loaded: None, asked: false, load_ask: 0, note: None, confirm_remove: None }
    }

    /// Reads the packages installed and the catalog again.
    pub fn load(&mut self) {
        self.asked = true;
        self.load_ask += 1;
        let this_read = self.load_ask;
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let ask = |name: &'static str| {
                let app = app.clone();
                async move {
                    let v = taskproxy::commands::from_window(&app, crate::host::WINDOW, name, Args::new(json!({}))?).await?;
                    Ok::<_, String>(v.as_array().cloned().unwrap_or_default())
                }
            };
            let installed = ask("theme_installed").await;
            let catalog = ask("theme_catalog").await;
            if let Ok(mut i) = inbox.lock() {
                i.push(Incoming::Loaded { ask: this_read, installed, catalog });
            }
            wake();
        });
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            self.receive(item);
        }
        self.draw(ui);
    }

    fn receive(&mut self, item: Incoming) {
        match item {
            Incoming::Loaded { ask, .. } if ask != self.load_ask => {}
            Incoming::Loaded { installed, catalog, .. } => self.loaded = Some((installed, catalog)),
            Incoming::Changed { id, text, variant, choose } => {
                if let Some(theme) = choose {
                    look::choose(&self.app, &theme);
                }
                self.note = Some((id, text, variant));
                self.load();
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui) {
        if !self.asked {
            self.load();
        }
        ui.wrapped_label("Theme packages add themes to the Theme tool, in new categories or Task Proxy's own, for every project. Click a theme to choose it.");
        let Some((installed, catalog)) = self.loaded.clone() else {
            ui.label("Loading…");
            return;
        };
        let installed_list = installed.clone().unwrap_or_default();
        crate::layout::section_header(ui, &if installed_list.is_empty() { String::from("Installed") } else { format!("Installed ({})", installed_list.len()) }, &[]);
        match &installed {
            Err(err) => {
                crate::widgets::alert(ui, &format!("The theme packages installed couldn't be read. {err}"), "danger", false);
            }
            Ok(list) if list.is_empty() => {
                crate::layout::empty_state(ui, "No theme packages yet", "Install one from those available below, and its themes show in the Theme tool.", None);
            }
            Ok(list) => {
                for package in list {
                    let listed = catalog.as_ref().ok().and_then(|c| c.iter().find(|e| e["id"] == package["id"]).cloned());
                    ui.push_id(package["id"].as_str().unwrap_or_default(), |ui| self.card(ui, package, true, listed.as_ref()));
                    ui.add_space(PADDING * 0.5);
                }
            }
        }
        match &catalog {
            Err(err) => {
                crate::layout::section_header(ui, "Available", &[]);
                crate::widgets::alert(ui, &format!("The theme catalog couldn't be reached. {err}"), "warning", false);
            }
            Ok(list) => {
                let left: Vec<&Value> = list.iter().filter(|e| !installed_list.iter().any(|p| p["id"] == e["id"])).collect();
                crate::layout::section_header(ui, &if left.is_empty() { String::from("Available") } else { format!("Available ({})", left.len()) }, &[]);
                if left.is_empty() {
                    ui.wrapped_label("Every theme package in the catalog is installed.");
                }
                for entry in left {
                    let entry = entry.clone();
                    ui.push_id(entry["id"].as_str().unwrap_or_default(), |ui| self.card(ui, &entry, false, None));
                    ui.add_space(PADDING * 0.5);
                }
            }
        }
    }

    /// A package's card: its name, version and what it is, the categories it adds to, its themes as tiles (choosing
    /// one, or installing the package and choosing it), whose work they're based on, and its actions at the foot.
    fn card(&mut self, ui: &mut Ui, package: &Value, installed: bool, listed: Option<&Value>) {
        let edge = if installed { crate::widgets::color(ui, "success") } else { Some(ui.theme().text.alpha(0.4)) };
        crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, edge, |ui| self.card_body(ui, package, installed, listed));
    }

    fn card_body(&mut self, ui: &mut Ui, package: &Value, installed: bool, listed: Option<&Value>) {
        let t = ui.theme().clone();
        let id = package["id"].as_str().unwrap_or_default().to_string();
        let name = package["name"].as_str().unwrap_or_default().to_string();
        ui.horizontal_wrapped(|ui| {
            crate::widgets::strong_sized(ui, &name, (t.text_size * 1.15).round());
            ui.add_space(PADDING - t.item_spacing.x);
            crate::widgets::weak_sized(ui, &format!("Package {}", package["version"].as_str().unwrap_or_default()), (t.text_size * 0.9).round());
            let state = if installed { "Installed" } else { "Not installed" };
            let pill = crate::widgets::outlined_pill_width(ui, state);
            ui.add_space((ui.available_width() - pill - t.item_spacing.x).max(0.0));
            let color = if installed { crate::widgets::color(ui, "success").unwrap_or(t.text) } else { t.text };
            crate::widgets::outlined_pill(ui, state, color);
        });
        if let Some(about) = package["description"].as_str().filter(|a| !a.is_empty()) {
            ui.wrapped_label(about);
        }
        let Some(read) = package_of(package) else {
            ui.weak("Its themes couldn't be read.");
            return;
        };
        // The categories its themes are in: its own, then Task Proxy's
        let categories = categories_of(&read);
        if !categories.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.weak("Categories:");
                for category in &categories {
                    crate::widgets::code_chip(ui, category);
                }
            });
        }
        // Its themes, as the Theme tool shows them: those it can't draw or that don't read well left out, and said
        let mut choices = Vec::new();
        let mut left_out = Vec::new();
        for theme in &read.themes {
            match Choice::from_package(&read, theme) {
                Ok(choice) => choices.push(choice),
                Err(why) => left_out.push(format!("{} ({why})", theme.name)),
            }
        }
        let chosen = look::chosen(&self.app);
        let shown: Vec<&Choice> = choices.iter().collect();
        let picked = look::scheme_ui(ui, &format!("Themes ({})", choices.len()), &shown, &|c: &Choice| installed && c.saved_as() == chosen).map(|c| c.id.clone());
        if !left_out.is_empty() {
            ui.wrapped_label(&format!("Not offered here: {}.", left_out.join(", ")));
        }
        for credit in &read.credits {
            let by = [credit.author.as_str(), credit.license.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(", ");
            let text = if by.is_empty() { format!("Based on {}", credit.name) } else { format!("Based on {} ({by})", credit.name) };
            if credit.url.starts_with("https://") {
                if crate::widgets::link(ui, &text).clicked() {
                    let url = credit.url.clone();
                    self.call("open_url", json!({ "url": url }), &id, None, |r| r.err().map(|err| (format!("The website couldn't be opened: {err}"), "danger")));
                }
            } else {
                ui.weak(&text);
            }
        }
        // What an install or removal of this package said, by it
        if let Some((_, text, variant)) = self.note.clone().filter(|(of, ..)| *of == id)
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        if let Some(theme) = picked {
            if installed {
                look::choose(&self.app, &theme);
            } else {
                self.install(&id, &name, Some(theme));
            }
        }
        // Its actions at the right: Update (the primary one) and Remove, or Install
        let newer = listed
            .and_then(|l| l["version"].as_str())
            .filter(|v| crate::plugins::is_newer(v, package["version"].as_str().unwrap_or_default()))
            .map(|v| format!("Update Package to {v}"));
        let mut actions = Vec::new();
        if installed {
            actions.push(crate::widgets::Action::icon("Remove", "trash", ""));
            if let Some(newer) = &newer {
                actions.push(crate::widgets::Action::icon(newer, "download", "primary"));
            }
        } else {
            actions.push(crate::widgets::Action::icon("Install", "download", "success"));
        }
        let pressed = crate::widgets::action_row(ui, |_| {}, &actions).1;
        let clicked = |text: &str| actions.iter().position(|a| a.text == text).is_some_and(|i| pressed[i].clicked());
        if clicked("Install") || newer.as_deref().is_some_and(clicked) {
            self.install(&id, &name, None);
        }
        if clicked("Remove") {
            self.confirm_remove = Some((id.clone(), name.clone()));
        }
        if self.confirm_remove.as_ref().is_some_and(|(of, _)| *of == id) {
            let mut open = true;
            let uses = chosen.starts_with(&format!("{id}."));
            let also = if uses { " The theme you chose is one of its own, so Task Proxy's own theme is shown in its place." } else { "" };
            let answer = ui.confirm_dialog(&mut open, "Remove Theme Package", &format!("Remove {name}? Its themes leave the Theme tool, and you can install it again.{also}"), "Remove", "Cancel");
            if answer == Some(true) {
                let msg = format!("{name} was removed.");
                // (Read again once it's removed: read at once, the list could come back before the package went)
                self.call("theme_remove", json!({ "id": id }), &id, None, move |r| Some(match r {
                    Ok(_) => (msg, "success"),
                    Err(err) => (err, "danger"),
                }));
            }
            if answer.is_some() || !open {
                self.confirm_remove = None;
            }
        }
    }

    /// Installs or updates a package, choosing `then` (a theme's saved id) once it's installed.
    fn install(&mut self, id: &str, name: &str, then: Option<String>) {
        let name = name.to_string();
        self.call("theme_install", json!({ "id": id }), id, then, move |r| Some(match r {
            Ok(done) => (format!("{} {} is installed. Its themes are in the Theme tool.", done["name"].as_str().unwrap_or(&name), done["version"].as_str().unwrap_or_default()), "success"),
            Err(err) => (err, "danger"),
        }));
    }

    /// Runs command `name` for the package `id`: what `said` makes of its answer is shown by the package, which is
    /// read again then; `choose` is chosen when it went well.
    fn call(&self, name: &str, args: Value, id: &str, choose: Option<String>, said: impl FnOnce(Result<Value, String>) -> Option<(String, &'static str)> + Send + 'static) {
        let (app, inbox, wake, name, id) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string(), id.to_string());
        crate::ui::spawn_command(app.turns(), false, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            let ok = result.is_ok();
            if let Some((text, variant)) = said(result)
                && let Ok(mut inbox) = inbox.lock()
            {
                inbox.push(Incoming::Changed { id, text, variant, choose: choose.filter(|_| ok) });
            }
            wake();
        });
    }
}

/// The names of the categories a package's themes are in: those it adds, then Task Proxy's own it adds to.
fn categories_of(package: &ThemePackage) -> Vec<String> {
    let mut names: Vec<String> = package.categories.iter().map(|c| c.name.clone()).collect();
    for theme in &package.themes {
        if let Some(own) = fabric_ui::themes::Category::from_id(&theme.category)
            && !names.iter().any(|n| n == own.name())
        {
            names.push(own.name().to_string());
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};

    fn app() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        (app, dir)
    }

    fn package() -> Value {
        json!({
            "id": "arcade", "name": "Arcade", "version": "1.0.0", "description": "Arcade themes.",
            "credits": [{ "name": "Sample Palette", "author": "Someone", "license": "MIT", "url": "https://example.com" }],
            "categories": [{ "id": "arcade", "name": "Arcade" }],
            "themes": [
                { "id": "vector", "name": "Vector", "category": "arcade", "dark": true,
                  "colors": { "background": "#05070d", "title": "#0b1a2a", "primary": "#39ff88", "secondary": "#1c2c3c", "tertiary": "#ff3df2", "active": "#39d0ff", "button": "#1f8f5a" },
                  "look": { "headingFont": "tech", "segment": "neon", "glows": "both" } },
                { "id": "token", "name": "Token", "category": "space", "dark": false,
                  "colors": { "background": "#f4f1e8", "title": "#d9d2bd", "primary": "#8a2be2", "secondary": "#e6dfcc", "tertiary": "#b8461b", "active": "#1d6f42", "button": "#2b4c9a" } },
                { "id": "pixel", "name": "Pixel", "category": "arcade", "dark": true,
                  "colors": { "background": "#05070d", "title": "#0b1a2a", "primary": "#39ff88", "secondary": "#1c2c3c", "tertiary": "#ff3df2", "active": "#39d0ff", "button": "#1f8f5a" },
                  "look": { "mark": "hedgehog" } },
            ],
        })
    }

    fn shown(app: &AppCtx, installed: Vec<Value>, catalog: Vec<Value>) -> (Arc<Mutex<ThemePackages>>, Harness<'_>) {
        let tab = Arc::new(Mutex::new(ThemePackages::new(app.clone(), Arc::new(|| {}))));
        {
            let mut t = tab.lock().unwrap();
            t.asked = true;
            t.receive(Incoming::Loaded { ask: 0, installed: Ok(installed), catalog: Ok(catalog) });
        }
        let drawn = tab.clone();
        let mut harness = Harness::new(move |ui| drawn.lock().unwrap().ui(ui));
        harness.set_size(fabric_ui::vec2(700.0, 1400.0)).step();
        (tab, harness)
    }

    /// An installed package shows what it adds, its themes as tiles (a look Task Proxy doesn't have left out and
    /// said), whose work they're based on, and Remove; clicking a theme chooses it, saved as `package.theme`.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_installed_packages_themes_show_and_one_clicked_is_chosen() {
        let (app, _dir) = app();
        let (_, mut harness) = shown(&app, vec![package()], Vec::new());
        harness.get_label("Arcade themes.");
        harness.get_label("Arcade");
        harness.get_label("Space");
        harness.get(Role::ToggleButton, "Vector");
        harness.get(Role::ToggleButton, "Token");
        assert!(harness.query(Role::ToggleButton, "Pixel").is_none(), "an unknown mark isn't drawn");
        harness.get_label("Not offered here: Pixel (Task Proxy has no mark called hedgehog).");
        harness.get(Role::Link, "Based on Sample Palette (Someone, MIT)");
        harness.get(Role::Button, "Remove");
        assert!(harness.query(Role::Button, "Install").is_none());
        harness.click(Role::ToggleButton, "Vector");
        crate::ui::settle(&mut harness);
        assert_eq!(look::chosen(&app), "arcade.vector");
        assert_eq!(harness.get(Role::ToggleButton, "Vector").selected, Some(true));
    }

    /// A package in the catalog shows its themes before it's installed, with Install; an installed one a newer
    /// version is listed for offers to update.
    #[test]
    fn the_catalogs_packages_show_their_themes_and_offer_install_or_update() {
        let (app, _dir) = app();
        let mut gems = package();
        gems["id"] = json!("gems");
        gems["name"] = json!("Gems & Metals");
        let mut newer = package();
        newer["version"] = json!("1.1.0");
        let (_, harness) = shown(&app, vec![package()], vec![newer, gems]);
        harness.get_label("Available (1)");
        harness.get_label("Gems & Metals");
        assert_eq!(harness.all(Role::Button).iter().filter(|b| b.label == "Install").count(), 1);
        harness.get(Role::Button, "Update Package to 1.1.0");
        assert_eq!(harness.all(Role::ToggleButton).iter().filter(|b| b.label == "Vector").count(), 2, "on both cards");
    }

    /// Removing a package asks first, saying when the theme chosen is one of its own.
    #[test]
    fn removing_the_package_of_the_theme_chosen_says_so_first() {
        let (app, _dir) = app();
        let (tab, mut harness) = shown(&app, vec![package()], Vec::new());
        look::choose(&app, "arcade.vector");
        harness.click(Role::Button, "Remove");
        harness.step();
        assert!(tab.lock().unwrap().confirm_remove.is_some());
        harness.get_label("Remove Arcade? Its themes leave the Theme tool, and you can install it again. The theme you chose is one of its own, so Task Proxy's own theme is shown in its place.");
    }

    #[test]
    fn a_packages_categories_are_its_own_then_task_proxys() {
        let read = package_of(&package()).unwrap();
        assert_eq!(categories_of(&read), ["Arcade", "Space"]);
    }
}
