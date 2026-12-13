//! The Plugins tool's Languages tab, as the web one is (`language-manager.js`): a card for each language pack installed
//! (saying whether its server was found, with the steps that install it, or collapsed those that update it, each run in
//! Terminals with its Run button) and for each in the catalog to install.

use crate::widgets::PADDING;
use fabric_ui::{Rect, Ui, vec2};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// What a pack's state is called, as the web tab says it.
pub fn state_of(pack: &Value) -> (&'static str, &'static str) {
    if !pack["server"].is_null() && pack["server"].as_str().is_some_and(|s| !s.is_empty()) {
        ("Ready", "success")
    } else if pack["problem"].as_str().is_some_and(|p| !p.is_empty()) {
        ("Server doesn't run", "danger")
    } else {
        ("Needs its server", "warning")
    }
}

/// What the pack says of its server.
pub fn server_line(pack: &Value) -> String {
    let command = pack["command"].as_str().unwrap_or_default();
    match (pack["server"].as_str().filter(|s| !s.is_empty()), pack["problem"].as_str().filter(|p| !p.is_empty())) {
        (Some(server), _) => format!("Its server, {command}, is at {server}."),
        (None, Some(problem)) => format!("Its server, {command}, was found but doesn't run: {problem} Install it with the steps below, then check again."),
        _ => format!("Its server, {command}, wasn't found. Install it with the steps below, then check again."),
    }
}

enum Incoming {
    /// The packs installed and the catalog, for read `ask`.
    Loaded { ask: u64, installed: Result<Vec<Value>, String>, catalog: Result<Vec<Value>, String> },
    Note(String, &'static str),
    /// A pack installed or removed (or why not): said, and the packs read again now that it's done.
    Changed(String, &'static str),
    Started(String),
}

#[cfg(test)]
thread_local! {
    /// How many times the packs were read on this thread, for tests that check when they are.
    pub static LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Packs as listed (installed, or in the catalog), or why they couldn't be.
type Listed = Result<Vec<Value>, String>;

pub struct Languages {
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    loaded: Option<(Listed, Listed)>,
    asked: bool,
    /// The last read of the packs: only its answer is taken, so one asked before an install can't land after the
    /// read that follows it and show the pack missing (2026-12-10).
    load_ask: u64,
    pub note: Option<(String, &'static str)>,
    /// A step just started: its terminal, for Terminals to show.
    pub started: Option<String>,
    /// Remove asking first: the pack's id and name.
    pub confirm_remove: Option<(Value, String)>,
}

impl Languages {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Languages {
        Languages { app, inbox: Arc::default(), wake, loaded: None, asked: false, load_ask: 0, note: None, started: None, confirm_remove: None }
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

    /// Reads the packs installed and the catalog again (Check Again).
    pub fn load(&mut self) {
        self.asked = true;
        #[cfg(test)]
        LOADS.with(|n| n.set(n.get() + 1));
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
            let installed = ask("language_installed").await;
            let catalog = ask("language_catalog").await;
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
            Incoming::Note(text, variant) if !text.is_empty() => self.note = Some((text, variant)),
            Incoming::Note(..) => {}
            Incoming::Changed(text, variant) => {
                self.note = Some((text, variant));
                self.load();
            }
            Incoming::Started(name) => self.started = Some(name),
        }
    }

    fn draw(&mut self, ui: &mut Ui) {
        if !self.asked {
            self.load();
        }
        ui.wrapped_label("Language packs give the Files editor completion, errors as you type, go to definition, rename and more, from each language's own language server. A server starts only in projects you trust, since it reads the project and can run its code.");
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        let Some((installed, catalog)) = self.loaded.clone() else {
            ui.label("Loading…");
            return;
        };
        let installed_list = installed.clone().unwrap_or_default();
        crate::layout::section_header(ui, &if installed_list.is_empty() { String::from("Installed") } else { format!("Installed ({})", installed_list.len()) }, &[]);
        match &installed {
            Err(err) => {
                ui.wrapped_label(err);
            }
            Ok(list) if list.is_empty() => {
                crate::layout::empty_state(ui, "No language packs yet", "Install one from those available below, and the Files editor completes, checks and finds your code in that language.", None);
            }
            Ok(list) => {
                for pack in list {
                    let listed = catalog.as_ref().ok().and_then(|c| c.iter().find(|e| e["id"] == pack["id"]).cloned());
                    ui.push_id(pack["id"].as_str().unwrap_or_default(), |ui| self.installed_ui(ui, pack, listed.as_ref()));
                    ui.add_space(PADDING * 0.5);
                }
            }
        }
        match &catalog {
            Err(err) => {
                crate::layout::section_header(ui, "Available", &[]);
                crate::widgets::alert(ui, &format!("The language catalog couldn't be reached. {err}"), "warning", false);
            }
            Ok(list) => {
                let left: Vec<&Value> = list.iter().filter(|e| !installed_list.iter().any(|p| p["id"] == e["id"])).collect();
                crate::layout::section_header(ui, &if left.is_empty() { String::from("Available") } else { format!("Available ({})", left.len()) }, &[]);
                if left.is_empty() {
                    ui.wrapped_label("Every pack in the catalog is installed.");
                }
                for entry in left {
                    let entry = entry.clone();
                    ui.push_id(entry["id"].as_str().unwrap_or_default(), |ui| {
                        crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, Some(ui.theme().text.alpha(0.4)), |ui| {
                            card_head(ui, &entry, "Not installed", None);
                            if crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon("Install", "download", "success")]).1[0].clicked() {
                                self.install(&entry["id"]);
                            }
                        });
                    });
                    ui.add_space(PADDING * 0.5);
                }
            }
        }
    }

    /// An installed pack's card: what it is, whether its server was found, the steps that install it (or, collapsed,
    /// update it), and Remove, Website, Check Again and Update Pack at its foot, on the right.
    fn installed_ui(&mut self, ui: &mut Ui, pack: &Value, listed: Option<&Value>) {
        let (state, theme) = state_of(pack);
        let found = pack["server"].as_str().is_some_and(|s| !s.is_empty());
        // (A ready pack's side in Web UI's success colour, one still needing its server in its warning colour)
        let accent = crate::widgets::color(ui, theme);
        crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, accent, |ui| self.installed_body(ui, pack, listed, state, found));
    }

    fn installed_body(&mut self, ui: &mut Ui, pack: &Value, listed: Option<&Value>, state: &str, found: bool) {
        let warning = crate::widgets::color(ui, "warning").unwrap_or(ui.theme().accent);
        card_head(ui, pack, state, crate::widgets::color(ui, if found { "success" } else { "warning" }));
        let name = pack["name"].as_str().unwrap_or_default().to_string();
        let command = pack["command"].as_str().unwrap_or_default().to_string();
        // Said in the card, not in an alert, since it stays true until the server is installed
        if found {
            ui.weak(&server_line(pack));
        } else {
            let (_, rect) = ui.frame(warning.alpha(0.15), PADDING * 0.5, |ui| crate::widgets::inset(ui, 3.0, 0.0, |ui| ui.wrapped_label(&server_line(pack))));
            ui.paint_rect(Rect::from_min_size(rect.min, vec2(3.0, rect.height())), warning, 2.0);
        }
        // What the server's install needs first, when it isn't installed: offered with its own steps
        if !found {
            for need in pack["needs"].as_array().into_iter().flatten() {
                let what = need["name"].as_str().unwrap_or_default().to_string();
                let install: Vec<Value> = need["install"].as_array().cloned().unwrap_or_default();
                ui.wrapped_label(&if install.is_empty() {
                    format!("It needs {what}, which isn't installed here. Install it, then check again.")
                } else {
                    format!("It needs {what}, which isn't installed here. Install it with these steps first, if you want to:")
                });
                if let Some(run) = ui.push_id(("need", &what), |ui| steps_ui(ui, &install)) {
                    self.run_step(&format!("Install {what}"), &run);
                }
            }
            if let Some(list) = pack["install"].as_array().filter(|l| !l.is_empty()) {
                crate::widgets::strong(ui, &format!("Install {command}"));
                if let Some(run) = ui.push_id("install", |ui| steps_ui(ui, list)) {
                    self.run_step(&format!("Install {name}"), &run);
                }
            }
        } else if let Some(list) = pack["update"].as_array().filter(|l| !l.is_empty()) {
            // (Collapsed, as the web card's `<details>`)
            let shown = ui.collapsing_with_id("update", &format!("Update {command}"), false, |ui| steps_ui(ui, list));
            if let Some(Some(run)) = shown.body {
                self.run_step(&format!("Update {name}"), &run);
            }
        }
        // Its actions at the right: Website, Check Again, Update Pack (the primary one), and Remove last, asking first
        let check = if found { "Check Again" } else { "Check for the Server" };
        let newer = listed
            .and_then(|l| l["version"].as_str())
            .filter(|v| crate::plugins::is_newer(v, pack["version"].as_str().unwrap_or_default()))
            .map(|v| format!("Update Pack to {v}"));
        let site = pack["homepage"].as_str().map(String::from);
        let mut actions = Vec::new();
        if site.is_some() {
            actions.push(crate::widgets::Action::icon("Website", "globe", ""));
        }
        actions.push(crate::widgets::Action::icon(check, "refresh", ""));
        if let Some(newer) = &newer {
            actions.push(crate::widgets::Action::icon(newer, "download", "primary"));
        }
        actions.push(crate::widgets::Action::icon("Remove", "trash", ""));
        let pressed = crate::widgets::action_row(ui, |_| {}, &actions).1;
        let clicked = |text: &str| actions.iter().position(|a| a.text == text).is_some_and(|i| pressed[i].clicked());
        if clicked("Remove") {
            self.confirm_remove = Some((pack["id"].clone(), name.clone()));
        }
        if let Some(site) = site
            && clicked("Website")
        {
            self.call("open_url", json!({ "url": site }), |r| r.err().map(|err| Incoming::Note(format!("The website couldn't be opened: {err}"), "danger")));
        }
        if clicked(check) {
            self.load();
        }
        if let Some(newer) = &newer
            && clicked(newer)
        {
            self.install(&pack["id"]);
        }
        if self.confirm_remove.as_ref().is_some_and(|(id, _)| *id == pack["id"]) {
            let mut open = true;
            let answer = ui.confirm_dialog(&mut open, "Remove Language Pack", &format!("Remove {name}? Its server stays installed on this computer, and you can install the pack again."), "Remove", "Cancel");
            if answer == Some(true) {
                let msg = format!("{name} was removed. Its server stays installed on this computer.");
                // (Read again once it's removed: read at once, the list could come back before the pack went)
                self.call("language_remove", json!({ "id": pack["id"] }), move |r| Some(match r {
                    Ok(_) => Incoming::Changed(msg, "success"),
                    Err(err) => Incoming::Changed(err, "danger"),
                }));
            }
            if answer.is_some() || !open {
                self.confirm_remove = None;
            }
        }
    }

    fn install(&mut self, id: &Value) {
        let id = id.clone();
        // (Read again once it's installed: read at once, the list could come back before the pack was there)
        self.call("language_install", json!({ "id": id }), |r| Some(match r {
            Ok(done) => Incoming::Changed(
                format!(
                    "{} {} is installed.{}",
                    done["name"].as_str().unwrap_or_default(),
                    done["version"].as_str().unwrap_or_default(),
                    if done["server"].as_str().is_some_and(|s| !s.is_empty()) { "" } else { " Install its server with the steps above." }
                ),
                "success",
            ),
            Err(err) => Incoming::Changed(err, "danger"),
        }));
    }

    /// Runs a step's command in Terminals (named for the pack), in the open project.
    fn run_step(&mut self, name: &str, command: &str) {
        if taskproxy::shell_view::open_project(&self.app).is_none() {
            self.note = Some((String::from("Open a project first. Its commands run in Terminals."), "warning"));
            return;
        }
        let terminal = name.to_string();
        self.call("run_script", json!({ "terminalId": name, "scriptContent": command, "args": [], "inSeparateWindow": false, "queue": false, "isPageScript": false }), move |r| Some(match r {
            Ok(_) => Incoming::Started(terminal),
            Err(err) => Incoming::Note(err, "danger"),
        }));
    }
}

/// A pack's head (its name, the pack's version, and a word on its state at the right, in `state_color`), what it's for,
/// and the files it's for as code chips.
fn card_head(ui: &mut Ui, pack: &Value, state: &str, state_color: Option<fabric_ui::Color>) {
    let t = ui.theme().clone();
    let name = pack["name"].as_str().unwrap_or_default();
    let version = format!("Pack {}", pack["version"].as_str().unwrap_or_default());
    let color = state_color.unwrap_or(t.text);
    ui.horizontal_wrapped(|ui| {
        crate::widgets::strong_sized(ui, name, (t.text_size * 1.15).round());
        ui.add_space(PADDING - t.item_spacing.x);
        let r = crate::widgets::weak_sized(ui, &version, (t.text_size * 0.9).round());
        ui.tooltip(&r, "The language pack's version, not its server's");
        let pill = crate::widgets::outlined_pill_width(ui, state);
        ui.add_space((ui.available_width() - pill - t.item_spacing.x).max(0.0));
        crate::widgets::outlined_pill(ui, state, color);
    });
    if let Some(about) = pack["description"].as_str() {
        ui.wrapped_label(about);
    }
    let extensions: Vec<&str> = pack["extensions"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !extensions.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for ext in extensions {
                crate::widgets::code_chip(ui, ext);
            }
        });
    }
}

/// A pack's steps, numbered, each its title and its command (in code, wrapped) with a Run button beside it: the
/// command whose Run was clicked.
pub fn steps_ui(ui: &mut Ui, steps: &[Value]) -> Option<String> {
    let t = ui.theme().clone();
    let mut run = None;
    for (n, step) in steps.iter().enumerate() {
        ui.push_id(n, |ui| {
            crate::widgets::inset(ui, (t.text_size * 1.5).round(), 0.0, |ui| {
                ui.label(&format!("{}. {}", n + 1, step["title"].as_str().unwrap_or_default()));
                let code = step["command"].as_str().unwrap_or_default().to_string();
                let clicked = crate::widgets::command_run(ui, &code);
                if clicked {
                    run = Some(code);
                }
            });
        });
    }
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a missing server needs first is offered with its steps, each run in Terminals as the web tab runs them.
    #[test]
    fn what_a_missing_server_needs_is_offered_with_its_steps() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let languages = std::rc::Rc::new(std::cell::RefCell::new(Languages::new(app, Arc::new(|| {}))));
        let pack = json!({ "id": "rust", "name": "Rust", "command": "rust-analyzer", "server": null,
            "install": [{ "title": "Install rust-analyzer", "command": "rustup component add rust-analyzer" }],
            "needs": [{ "name": "rustup", "install": [{ "title": "Install rustup", "command": "winget install --exact --id Rustlang.Rustup" }] }] });
        let drawn = languages.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().installed_ui(ui, &pack, None));
        harness.step();
        harness.get_label("It needs rustup, which isn't installed here. Install it with these steps first, if you want to:");
        harness.get_label("1. Install rustup");
        assert_eq!(harness.all(fabric_ui::Role::Button).iter().filter(|b| b.label == "Run").count(), 2);
    }

    /// A ready pack's card shows its files and server, its update steps collapsed until opened (then each with Run),
    /// and Remove, Website and Check Again.
    #[test]
    fn a_ready_packs_update_steps_stay_collapsed_until_opened() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let languages = std::rc::Rc::new(std::cell::RefCell::new(Languages::new(app, Arc::new(|| {}))));
        let pack = json!({ "id": "biome", "name": "Biome", "version": "2.1.2", "command": "biome", "server": "/usr/bin/biome",
            "homepage": "https://biomejs.dev", "extensions": [".js", ".ts"],
            "update": [{ "title": "Update biome", "command": "npm install --global @biomejs/biome@latest" }] });
        let drawn = languages.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().installed_ui(ui, &pack, None));
        harness.step();
        harness.get_label(".ts");
        harness.get_label("Ready");
        harness.get_label("Its server, biome, is at /usr/bin/biome.");
        assert_eq!(harness.get(fabric_ui::Role::Button, "Update biome").expanded, Some(false));
        assert!(harness.query(fabric_ui::Role::Button, "Run").is_none(), "collapsed");
        for button in ["Remove", "Website", "Check Again"] {
            harness.get(fabric_ui::Role::Button, button);
        }
        harness.click(fabric_ui::Role::Button, "Update biome").step();
        harness.get(fabric_ui::Role::Button, "Run");
        harness.get_label("npm install --global @biomejs/biome@latest");
    }

    /// A pack installed is read again once its install is done, not as it starts: read at once, the list came back
    /// before the pack was there, and showed it missing until checked again.
    #[test]
    fn the_packs_are_read_again_once_an_install_is_done_not_as_it_starts() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let languages = std::rc::Rc::new(std::cell::RefCell::new(Languages::new(app, Arc::new(|| {}))));
        languages.borrow_mut().asked = true;
        let before = LOADS.with(|n| n.get());
        languages.borrow_mut().install(&json!("rust"));
        assert_eq!(LOADS.with(|n| n.get()), before, "not while it installs");
        // Its answer arrives (here a refusal: the played computer has no network): said, and read again
        let inbox = languages.borrow().inbox.clone();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while inbox.lock().unwrap().is_empty() {
            assert!(std::time::Instant::now() < deadline, "the install answered");
            std::thread::yield_now();
        }
        let drawn = languages.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.step();
        assert_eq!(LOADS.with(|n| n.get()), before + 1);
        assert!(languages.borrow().note.is_some(), "what the install said shows");
    }

    /// The packs read before an install, landing after the read that followed it, are left out: they showed the pack
    /// just installed as missing.
    #[test]
    fn an_older_reads_packs_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut languages = Languages::new(app, Arc::new(|| {}));
        languages.load_ask = 2;
        languages.receive(Incoming::Loaded { ask: 2, installed: Ok(vec![json!({ "id": "rust" })]), catalog: Ok(Vec::new()) });
        languages.receive(Incoming::Loaded { ask: 1, installed: Ok(Vec::new()), catalog: Ok(Vec::new()) });
        assert_eq!(languages.loaded.as_ref().and_then(|(installed, _)| installed.as_ref().ok()).map(Vec::len), Some(1));
    }

    #[test]
    fn a_packs_state_and_server_read_as_the_web_tab_says_them() {
        let ready = json!({ "command": "rust-analyzer", "server": "/usr/bin/rust-analyzer" });
        assert_eq!(state_of(&ready).0, "Ready");
        assert_eq!(server_line(&ready), "Its server, rust-analyzer, is at /usr/bin/rust-analyzer.");
        let broken = json!({ "command": "biome", "problem": "It exited." });
        assert_eq!(state_of(&broken).0, "Server doesn't run");
        assert!(server_line(&broken).contains("doesn't run: It exited."));
        assert_eq!(state_of(&json!({ "command": "x" })).0, "Needs its server");
    }
}
