//! Parts of the native Settings (`home.rs`), as the web Settings has them: Performance (`app-script-performance`,
//! the priority and CPU threads scripts started from now on may use) and the Application Updates card (check, install,
//! and checking every 6 hours, `app-update-auto-check`), and the native app's own Graphics card (`graphics.rs`).

use fabric_ui::{Ui, Variant};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

const PERFORMANCE: &str = "app-script-performance";
/// What runs PowerShell scripts and page blocks (`services::script_shell`).
const SCRIPT_SHELL: &str = "app-script-shell";
const SHELLS: [(&str, &str); 3] = [("auto", "Automatic"), ("proxy", "Proxy Terminal"), ("pwsh", "PowerShell")];

/// What a choice of shell means, as Settings says it.
pub fn shell_note(shell: &str) -> &'static str {
    match shell {
        "proxy" => "Scripts run with Proxy Terminal, built into Task Proxy, and with PowerShell only when Proxy Terminal can't translate them (when it's installed).",
        "pwsh" => "Scripts always run with PowerShell, which needs installing.",
        _ => "Scripts run with PowerShell when it's installed, and otherwise with Proxy Terminal, built into Task Proxy, which runs the PowerShell it can translate. On Windows, Windows PowerShell runs the rest.",
    }
}
const PRIORITIES: [(&str, &str); 3] = [("normal", "Normal"), ("low", "Low"), ("lowest", "Lowest")];

/// The saved performance choices: a priority offered (else Normal), and the threads (0 for every one).
pub fn performance(saved: &Value) -> (&'static str, u64) {
    let priority = PRIORITIES
        .iter()
        .find(|(id, _)| saved["priority"] == *id)
        .map_or("normal", |(id, _)| *id);
    (priority, saved["threads"].as_u64().unwrap_or(0))
}

/// What a priority means here, as the web one says it.
pub fn priority_note(priority: &str, idle: bool) -> &'static str {
    match priority {
        "low" => {
            "Scripts run below your other programs, so the computer stays responsive while they work."
        }
        "lowest" if idle => {
            "Scripts only use CPU time nothing else wants. A busy computer can slow them a lot."
        }
        "lowest" => "Scripts run at the lowest priority this computer offers.",
        _ => "Scripts run as any program you start does.",
    }
}

enum Incoming {
    Info(Value),
    /// An update check's answer, with the dialog opening it was asked in (`Settings::opened`): the app's newer release
    /// (Null: none), and the installed plugins the catalog has newer versions of.
    Update(u64, Result<Value, String>, Vec<Value>),
    /// An install's answer, with the dialog opening it was asked in.
    Installed(u64, Result<Value, String>),
}

pub struct Settings {
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// What this computer offers scripts: its threads, and whether they and the idle priority can be used.
    pub info: Option<Value>,
    asked: bool,
    /// The update found, when one was.
    pub update: Option<Value>,
    /// The installed plugins the catalog has newer versions of: each `{id, name, version, installed}`.
    pub plugin_updates: Vec<Value>,
    /// When updates were last checked for (for checking every 6 hours, `app-update-auto-check`).
    checked_at: Option<std::time::Instant>,
    pub note: Option<(String, Variant)>,
    /// The header's Check for Updates dialog, while it's open.
    pub ask: Option<Ask>,
    /// What the header's Check for Updates found when there's nothing to offer: said in an alert, not a dialog.
    pub said: Option<(String, &'static str)>,
    /// Counts the dialog's openings, so an answer to one asked in an earlier opening never moves this one.
    opened: u64,
    /// What Start Now said.
    saver_note: Option<(String, Variant)>,
    /// Choices sent to be saved, shown until they land.
    chosen: Chosen,
    /// Why a choice couldn't be kept, by the card it was made on.
    not_kept: HashMap<&'static str, String>,
}

/// Whether updates are checked for every 6 hours.
const AUTO_CHECK_KEY: &str = "app-update-auto-check";
/// How often updates are checked for with `app-update-auto-check` on.
const AUTO_CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

/// The installed plugins (`plugin_list`) the catalog (`plugin_catalog`) has a newer version of, each
/// `{id, name, version, installed}`.
pub fn plugin_updates(installed: &[Value], catalog: &[Value]) -> Vec<Value> {
    installed
        .iter()
        .filter_map(|p| {
            let entry = catalog.iter().find(|e| e["id"] == p["id"] && e["incompatible"].is_null())?;
            let (new, old) = (entry["version"].as_str()?, p["version"].as_str().unwrap_or_default());
            crate::plugins::is_newer(new, old).then(|| json!({ "id": p["id"], "name": p["name"].as_str().or(entry["name"].as_str()).unwrap_or_default(), "version": new, "installed": old }))
        })
        .collect()
}

/// This app's version without a leading "v" (`app-version` is kept as "v1.2.3").
fn current_version(app: &AppCtx) -> String {
    let version = taskproxy::shell_view::app_value(app, "app-version");
    version.as_str().unwrap_or(crate::VERSION).trim_start_matches('v').to_string()
}

/// Where the header's Check for Updates dialog is.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// Asking (no dialog shows until an update is found).
    Checking,
    /// The update found (`update`), to install or not.
    Offer,
    Installing,
    /// What installing said.
    Done(String),
    Failed(String),
}

/// An idle time offered, as Settings says it.
pub fn minutes_label(minutes: u32) -> String {
    match minutes {
        1 => String::from("1 minute"),
        m if m >= 60 && m % 60 == 0 => match m / 60 {
            1 => String::from("1 hour"),
            h => format!("{h} hours"),
        },
        m => format!("{m} minutes"),
    }
}

/// Values a screen chose and sent to be saved, shown in place of what's kept until the latest send of each lands: a
/// choice never flicks back to the one before while its save is on its way, and the next change is made from it, not
/// from data its save hasn't reached yet (2026-12-10: two quick changes, the second made from data the first hadn't
/// reached, put the first back). Keys are the screen's own names for what it sends; a send that fails gives way to
/// what's kept, and says why (`take_failed`).
#[derive(Clone, Default)]
pub struct Chosen(Arc<Mutex<ChosenState>>);

#[derive(Default)]
struct ChosenState {
    /// How many sends there were, numbering each.
    sends: u64,
    /// Each value sent, by its key, with the send it went in.
    values: HashMap<String, (u64, Value)>,
    /// Sends that failed: their keys, and why.
    failed: Vec<(Vec<String>, String)>,
}

impl Chosen {
    /// The value sent for `key` and not yet landed.
    pub fn get(&self, key: &str) -> Option<Value> {
        self.0.lock().ok().and_then(|s| s.values.get(key).map(|(_, v)| v.clone()))
    }

    /// The value sent for `key`, or else what's kept.
    pub fn or(&self, key: &str, kept: impl FnOnce() -> Value) -> Value {
        self.get(key).unwrap_or_else(kept)
    }

    /// Notes values sent together, each shown until this send (or a later one of it) lands: the send's number.
    pub fn sent(&self, values: impl IntoIterator<Item = (String, Value)>) -> u64 {
        let Ok(mut state) = self.0.lock() else { return 0 };
        state.sends += 1;
        let send = state.sends;
        for (key, value) in values {
            state.values.insert(key, (send, value));
        }
        send
    }

    /// Send `send` landed, or why it didn't: its values give way to what's kept (unless sent again since).
    pub fn landed(&self, send: u64, result: Result<(), String>) {
        let Ok(mut state) = self.0.lock() else { return };
        let keys: Vec<String> = state.values.iter().filter(|(_, (at, _))| *at == send).map(|(k, _)| k.clone()).collect();
        state.values.retain(|_, (at, _)| *at != send);
        if let Err(err) = result {
            state.failed.push((keys, err));
        }
    }

    /// Why the last send that failed didn't land, once.
    pub fn take_failed(&self) -> Option<String> {
        let mut state = self.0.lock().ok()?;
        let last = state.failed.pop().map(|(_, err)| err);
        state.failed.clear();
        last
    }

    /// Why the last send of `key` (or a field of it) that failed didn't land, once.
    pub fn take_failed_for(&self, key: &str) -> Option<String> {
        let mut state = self.0.lock().ok()?;
        let field = field_key(key, "");
        let mine = |keys: &Vec<String>| keys.iter().any(|k| k == key || k.starts_with(&field));
        let last = state.failed.iter().rev().find(|(keys, _)| mine(keys)).map(|(_, err)| err.clone());
        state.failed.retain(|(keys, _)| !mine(keys));
        last
    }

    /// Saves app data's `key` as `value`, shown as chosen until it lands; `wake` draws again then.
    pub fn save_app(&self, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, screen: &str, key: &str, value: Value) {
        let send = self.sent([(key.to_string(), value.clone())]);
        let args = json!({ "patch": { "set": { key: value } }, "screen": screen });
        let (app, wake, chosen) = (app.clone(), wake.clone(), self.clone());
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let kept = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            chosen.landed(send, kept);
            wake();
        });
    }

    /// Sets field `field` of app data's object `key` to `value` (removed when null), read and changed in its turn, once
    /// the saves sent before it have landed, so a change made elsewhere to another field is kept. Shown as chosen, by
    /// `key` and `field` (`field_key`), until it lands.
    pub fn save_app_field(&self, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, screen: &str, key: &str, field: &str, value: Value) {
        let send = self.sent([(field_key(key, field), value.clone())]);
        let (app, wake, chosen, screen, key, field) = (app.clone(), wake.clone(), self.clone(), screen.to_string(), key.to_string(), field.to_string());
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let mut next = taskproxy::shell_view::app_value(&app, &key);
            if !next.is_object() {
                next = json!({});
            }
            if value.is_null() {
                next.as_object_mut().map(|o| o.remove(&field));
            } else {
                next[&field] = value;
            }
            let kept = match Args::new(json!({ "patch": { "set": { key: next } }, "screen": screen })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            chosen.landed(send, kept);
            wake();
        });
    }
}

/// How `Chosen` names a field of an object it saves.
pub fn field_key(key: &str, field: &str) -> String {
    format!("{key}\u{0}{field}")
}

impl Settings {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Settings {
        Settings {
            app,
            inbox: Arc::default(),
            wake,
            info: None,
            asked: false,
            update: None,
            plugin_updates: Vec::new(),
            checked_at: None,
            note: None,
            ask: None,
            opened: 0,
            said: None,
            saver_note: None,
            chosen: Chosen::default(),
            not_kept: HashMap::new(),
        }
    }

    fn call(
        &self,
        name: &str,
        args: Value,
        then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static,
    ) {
        let (app, inbox, wake, name) = (
            self.app.clone(),
            self.inbox.clone(),
            self.wake.clone(),
            name.to_string(),
        );
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => {
                    taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await
                }
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    /// Saves app data's `key`, shown as chosen until it lands.
    fn save(&self, key: &str, value: Value) {
        self.chosen.save_app(&self.app, &self.wake, "native-settings", key, value);
    }

    /// App data's `key`: as chosen here until its save lands, then as kept.
    fn kept(&self, key: &str) -> Value {
        self.chosen.or(key, || taskproxy::shell_view::app_value(&self.app, key))
    }

    /// Says, on card `card`, why a choice of `keys` made on it couldn't be kept, until closed.
    fn not_kept_ui(&mut self, ui: &mut Ui, card: &'static str, keys: &[&str]) {
        for key in keys {
            if let Some(err) = self.chosen.take_failed_for(key) {
                self.not_kept.insert(card, err);
            }
        }
        if let Some(err) = self.not_kept.get(card).cloned()
            && crate::widgets::alert(ui, &format!("The choice couldn't be kept: {err}"), "danger", true)
        {
            self.not_kept.remove(card);
        }
    }

    /// The scripts' priority and threads chosen (None keeps what's chosen now), saved together.
    fn choose_performance(&self, priority: Option<&str>, threads: Option<u64>) {
        let (now_priority, now_threads) = performance(&self.kept(PERFORMANCE));
        self.save(PERFORMANCE, json!({ "priority": priority.unwrap_or(now_priority), "threads": threads.unwrap_or(now_threads) }));
    }

    /// Takes in what the services answered, and asks what this computer offers scripts the first time.
    pub fn take_incoming(&mut self) {
        let items = self
            .inbox
            .lock()
            .map(|mut i| std::mem::take(&mut *i))
            .unwrap_or_default();
        for item in items {
            match item {
                Incoming::Info(info) if !info.is_null() => self.info = Some(info),
                Incoming::Info(_) => {}
                Incoming::Update(asked, Ok(update), plugins) if update.is_null() && plugins.is_empty() => {
                    if self.asking(asked) {
                        self.ask = None;
                        self.said = Some((format!("v{} is the newest Task Proxy.", current_version(&self.app)), "info"));
                    }
                    self.update = None;
                    self.plugin_updates.clear();
                    self.note = Some((String::from("App is up to date."), Variant::Info));
                }
                Incoming::Update(asked, Ok(update), plugins) => {
                    self.asked_now(asked, Ask::Offer);
                    self.note = Some((
                        match update["version"].as_str() {
                            Some(v) => format!("Version {v} is available. Click Install Updates to proceed."),
                            None => format!("Updates for {} plugins are available.", plugins.len()),
                        },
                        Variant::Success,
                    ));
                    self.update = (!update.is_null()).then_some(update);
                    self.plugin_updates = plugins;
                }
                Incoming::Installed(asked, Ok(message)) => {
                    let message = message.as_str().unwrap_or("Installed.").to_string();
                    self.asked_now(asked, Ask::Done(message.clone()));
                    self.update = None;
                    self.plugin_updates.clear();
                    self.note = Some((message, Variant::Success));
                }
                Incoming::Update(asked, Err(err), _) if self.ask == Some(Ask::Checking) && self.asking(asked) => {
                    self.ask = None;
                    self.said = Some((format!("Task Proxy couldn't check for updates: {err}"), "danger"));
                    self.note = Some((err, Variant::Error))
                }
                Incoming::Update(asked, Err(err), _) | Incoming::Installed(asked, Err(err)) => {
                    self.asked_now(asked, Ask::Failed(err.clone()));
                    self.note = Some((err, Variant::Error))
                }
            }
        }
        if !self.asked {
            self.asked = true;
            self.call("script_performance_info", json!({}), |r| {
                Incoming::Info(r.unwrap_or(Value::Null))
            });
        }
    }

    /// Performance (a quick setting's card, under its heading): scripts' priority and CPU threads.
    pub(crate) fn performance_ui(&mut self, ui: &mut Ui) {
        self.take_incoming();
        ui.wrapped_label("These limits apply to the scripts Task Proxy runs: in Terminals, from pages, and favorites, along with everything those scripts start. A script running now keeps the limits it started with. Scripts opened in a separate terminal window are started by that window, so these can't reach them.");
        let Some(info) = self.info.clone() else {
            ui.weak("Reading what this computer offers…");
            return;
        };
        let saved = self.kept(PERFORMANCE);
        let (priority, threads) = performance(&saved);
        crate::layout::section(ui, "Priority", None, |_| {});
        let mut at = PRIORITIES
            .iter()
            .position(|(id, _)| *id == priority)
            .unwrap_or(0);
        let labels: Vec<&str> = PRIORITIES.iter().map(|(_, l)| *l).collect();
        if ui.segmented(&mut at, &labels).changed() {
            self.choose_performance(Some(PRIORITIES[at].0), None);
        }
        ui.wrapped_label(priority_note(
            priority,
            info["hasIdlePriority"].as_bool().unwrap_or(false),
        ));
        crate::layout::section(ui, "CPU Threads", None, |_| {});
        let all = info["threads"].as_u64().unwrap_or(1).max(1);
        let can = info["canLimitThreads"].as_bool().unwrap_or(false) && all >= 2;
        let mut shown = if threads > 0 && threads < all {
            threads as f32
        } else {
            all as f32
        };
        let count = if shown.round() as u64 >= all {
            format!("All {all} threads")
        } else {
            format!("{} of {all} threads", shown.round())
        };
        // A track with a thumb landing on whole threads, the count beside it, as the web one has it (what it is in
        // its tooltip and for a screen reader)
        let r = ui.horizontal(|ui| {
            let count_w = Self::count_room(ui, all) + ui.theme().item_spacing.x;
            let w = (ui.available_width() - count_w).max(80.0);
            let r = ui.add_enabled(can, |ui| ui.range_slider(&mut shown, 1.0..=all as f32, 1.0, w, "CPU threads scripts may use"));
            ui.tooltip(&r, "CPU threads scripts may use");
            ui.label(&count);
            r
        });
        if r.changed() {
            let value = shown.round() as u64;
            self.choose_performance(None, Some(if value >= all { 0 } else { value }));
        }
        ui.wrapped_label(if info["canLimitThreads"].as_bool().unwrap_or(false) {
            "Tools that size themselves to the computer, such as cargo, see only these threads and start fewer jobs."
        } else {
            "This computer can't keep scripts to some CPU threads, so only their priority can be lowered."
        });
        // Which shell runs PowerShell scripts: Automatic, Proxy Terminal or PowerShell
        crate::layout::section(ui, "Run PowerShell Scripts With", None, |_| {});
        let saved = self.kept(SCRIPT_SHELL);
        let mut at = SHELLS.iter().position(|(id, _)| saved == *id).unwrap_or(0);
        let labels: Vec<&str> = SHELLS.iter().map(|(_, l)| *l).collect();
        if ui.segmented(&mut at, &labels).changed() {
            self.save(SCRIPT_SHELL, json!(SHELLS[at].0));
        }
        ui.wrapped_label(shell_note(SHELLS[at].0));
        self.not_kept_ui(ui, "performance", &[PERFORMANCE, SCRIPT_SHELL]);
    }

    /// Graphics (a quick setting's card, under its heading): what draws the window, the graphics API asked for and
    /// waiting for the screen's refresh where the window takes them, and, once turned on, how long frames take.
    pub(crate) fn graphics_ui(&mut self, ui: &mut Ui) {
        use crate::graphics;
        ui.wrapped_label("What draws Task Proxy's window, and how long its frames take, to find out why it's slow on a computer.");
        let Some(adapter) = graphics::adapter() else {
            ui.weak("The window hasn't said what draws it yet.");
            return;
        };
        ui.wrapped_label(&adapter.line());
        if adapter.software {
            crate::widgets::alert(ui, "This computer has no graphics card Task Proxy can use, so the processor draws every frame.", "warning", false);
        }
        if adapter.choosable {
            if graphics::BACKENDS.len() > 1 {
                crate::layout::section(ui, "Graphics API", None, |_| {});
                let choice = graphics::backend_choice(&self.kept(graphics::BACKEND_KEY));
                let mut at = graphics::BACKENDS.iter().position(|(id, _)| *id == choice).unwrap_or(0);
                let labels: Vec<&str> = graphics::BACKENDS.iter().map(|(_, l)| *l).collect();
                if ui.segmented(&mut at, &labels).changed() {
                    self.save(graphics::BACKEND_KEY, json!(graphics::BACKENDS[at].0));
                }
                ui.wrapped_label("Used from the next time Task Proxy starts.");
                if let Some(name) = adapter.fell_back {
                    crate::widgets::alert(ui, &format!("{name} couldn't be used on this computer, so Automatic is used."), "warning", false);
                }
            }
            let mut wait = self.kept(graphics::WAIT_KEY).as_bool().unwrap_or(true);
            if ui.checkbox(&mut wait, "Wait for the screen to refresh").changed() {
                graphics::set_waits(wait);
                self.save(graphics::WAIT_KEY, Value::Bool(wait));
            }
            ui.wrapped_label("Turning it off shows each frame as soon as it's drawn, which can help over Remote Desktop.");
        }
        let mut on = self.kept(graphics::MEASURE_KEY).as_bool().unwrap_or(false);
        if ui.checkbox(&mut on, "Measure frames").changed() {
            graphics::set_measuring(on);
            self.save(graphics::MEASURE_KEY, Value::Bool(on));
        }
        if on {
            let summary = graphics::summary();
            if summary.is_empty() {
                ui.weak("No frames measured yet: move the pointer or type to draw some.");
            }
            for part in summary {
                ui.add_space(4.0);
                for line in part.lines() {
                    ui.wrapped_label(&line);
                }
            }
            // (The figures kept up to date while they show)
            ui.ctx().request_repaint_after(1.0);
        } else {
            ui.wrapped_label("Measuring is off, so frames aren't timed.");
        }
        self.not_kept_ui(ui, "graphics", &[graphics::BACKEND_KEY, graphics::WAIT_KEY, graphics::MEASURE_KEY]);
    }

    /// Websites in Pages (a quick setting's card, under its heading): how tall one is when its block doesn't say.
    pub(crate) fn websites_ui(&mut self, ui: &mut Ui) {
        use crate::site_view::{DEFAULT_HEIGHT, DEFAULT_HEIGHT_KEY, default_height};
        ui.wrapped_label("How tall a website in a page is when its block doesn't give a height. One you've sized by dragging its edge keeps that size.");
        let mut height = default_height(&self.kept(DEFAULT_HEIGHT_KEY));
        let r = ui.horizontal(|ui| {
            let size = ui.theme().text_size;
            let room = ui.layout_text("2000 px", size, None).size.x + ui.theme().item_spacing.x;
            let w = (ui.available_width() - room).max(80.0);
            let r = ui.range_slider(&mut height, 200.0..=2000.0, 50.0, w, "Website height");
            ui.tooltip(&r, "Website height");
            ui.label(&format!("{} px", height.round()));
            r
        });
        if r.changed() {
            self.save(DEFAULT_HEIGHT_KEY, json!(height.round()));
        }
        ui.horizontal(|ui| {
            let w = crate::widgets::icon_buttons_width(ui, &["Reset"], 0.0);
            ui.add_space((ui.available_width() - w).max(0.0));
            let r = ui.add_enabled(height != DEFAULT_HEIGHT, |ui| crate::widgets::icon_button(ui, "undo", "Reset", "secondary"));
            ui.tooltip(&r, &format!("Go back to {DEFAULT_HEIGHT} px"));
            if r.clicked() {
                self.save(DEFAULT_HEIGHT_KEY, json!(DEFAULT_HEIGHT));
            }
        });
        self.not_kept_ui(ui, "websites", &[DEFAULT_HEIGHT_KEY]);
    }

    /// The room the thread count beside the slider takes: its widest reading, "12 of 12 threads" being wider than the
    /// "All 12 threads" it was once measured from (2026-12-09: "2 of 4 thre…").
    pub(crate) fn count_room(ui: &mut Ui, all: u64) -> f32 {
        let size = ui.theme().text_size;
        let all_w = ui.layout_text(&format!("All {all} threads"), size, None).size.x;
        let most_w = ui.layout_text(&format!("{all} of {all} threads"), size, None).size.x;
        all_w.max(most_w)
    }

    /// Asks whether there's a newer app, saying so while it does.
    pub fn check_updates(&mut self) {
        self.note = Some((String::from("Checking for updates..."), Variant::Info));
        let asked = self.opened;
        self.check(asked);
    }

    /// Asks for the app's newer release and the plugins the catalog has newer versions of, together.
    fn check(&mut self, asked: u64) {
        self.checked_at = Some(std::time::Instant::now());
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let ask = |name: &'static str| {
                let app = app.clone();
                async move { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, Args::new(json!({}))?).await }
            };
            let update = ask("check_update").await;
            let installed = ask("plugin_list").await.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
            let plugins = if installed.is_empty() { Vec::new() } else { plugin_updates(&installed, &ask("plugin_catalog").await.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default()) };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Update(asked, update, plugins));
            }
            wake();
        });
    }

    /// With checking every 6 hours on (`app-update-auto-check`): checks when it's due, quietly (what it finds shows
    /// on the header's Updates icon, `updates_found`).
    pub fn auto_check(&mut self, ui: &mut Ui) {
        if crate::remote_screens::is_remote() || taskproxy::shell_view::app_value(&self.app, AUTO_CHECK_KEY) != json!(true) {
            return;
        }
        match self.checked_at {
            Some(at) if at.elapsed() < AUTO_CHECK_EVERY => {
                ui.ctx().request_repaint_after((AUTO_CHECK_EVERY - at.elapsed()).as_secs_f64());
            }
            _ => self.check(0),
        }
    }

    /// How many updates were found: the app's, and each plugin's.
    pub fn updates_found(&self) -> usize {
        usize::from(self.update.is_some()) + self.plugin_updates.len()
    }

    /// The header's Check for Updates: asks, in a dialog over the page shown, which then offers what was found.
    pub fn ask_for_updates(&mut self) {
        self.open_dialog();
        self.check_updates();
    }

    /// Opens the Check for Updates dialog afresh, checking.
    fn open_dialog(&mut self) {
        self.opened += 1;
        self.ask = Some(Ask::Checking);
    }

    /// Answers the check asked now with `update` (Null: none newer), as the update server would.
    #[cfg(test)]
    pub fn answer_for_test(&self, update: Value) {
        self.inbox.lock().unwrap().push(Incoming::Update(self.opened, Ok(update), Vec::new()));
    }

    /// Whether an answer asked in opening `asked` is for the dialog open now.
    fn asking(&self, asked: u64) -> bool {
        self.ask.is_some() && asked == self.opened
    }

    /// Moves the open dialog on to what the services answered, when it was asked in this opening of it.
    fn asked_now(&mut self, asked: u64, now: Ask) {
        if self.asking(asked) {
            self.ask = Some(now);
        }
    }

    /// Applies the updates found: the plugins first, then Task Proxy, which restarts.
    fn install(&mut self) {
        if self.ask.is_some() {
            self.ask = Some(Ask::Installing);
        }
        self.note = Some((String::from("Downloading and installing update... Please wait."), Variant::Info));
        let asked = self.opened;
        let plugins: Vec<String> = self.plugin_updates.iter().filter_map(|p| p["id"].as_str().map(String::from)).collect();
        let app_too = self.update.is_some();
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let run = |name: &'static str, args: Value| {
                let app = app.clone();
                async move { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, Args::new(args)?).await }
            };
            let mut failed = Vec::new();
            for id in &plugins {
                if let Err(err) = run("plugin_install_catalog", json!({ "id": id })).await {
                    failed.push(format!("{id}: {err}"));
                }
            }
            let result = if app_too {
                run("install_update", json!({})).await
            } else if failed.is_empty() {
                Ok(json!(format!("Updated {} plugin{}.", plugins.len(), if plugins.len() == 1 { "" } else { "s" })))
            } else {
                Err(format!("Some plugins couldn't be updated: {}", failed.join("; ")))
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Installed(asked, result));
            }
            wake();
        });
    }

    /// The Check for Updates dialog, while asked: checking, then the version found with its notes and Install
    /// Update (Cancel at the left), or that this is the newest, or why it couldn't tell. A link clicked in the notes.
    pub fn update_dialog_ui(&mut self, ui: &mut Ui) -> Option<String> {
        self.take_incoming();
        // (Nothing shows while checking: only an update found opens the dialog, and the newest is said in an alert)
        let ask = self.ask.clone().filter(|ask| *ask != Ask::Checking)?;
        let mut link = None;
        let current = current_version(&self.app);
        let title = match &ask {
            Ask::Checking | Ask::Offer => if self.updates_found() > 1 { "Updates Available" } else { "Update Available" },
            Ask::Installing | Ask::Done(_) => "Installing Update",
            Ask::Failed(_) => "Couldn't Update",
        };
        let mut open = true;
        let (mut close, mut install) = (false, false);
        let width = (ui.max_rect().width() * 0.8).clamp(320.0, 640.0);
        fabric_ui::widgets::Dialog::new(title).width(width).show(ui, &mut open, |ui| {
            match &ask {
                Ask::Checking | Ask::Offer => {
                    if let Some(found) = self.update.clone() {
                        ui.wrapped_label(&format!(
                            "Task Proxy v{} is available. This is v{current}.",
                            found["version"].as_str().unwrap_or_default().trim_start_matches('v')
                        ));
                        if let Some(notes) = found["notes"].as_str().filter(|n| !n.trim().is_empty()) {
                            link = crate::webui_md::markdown_ui(ui, notes);
                        }
                    }
                    if !self.plugin_updates.is_empty() {
                        ui.label("Plugin updates:");
                        for p in &self.plugin_updates {
                            ui.wrapped_label(&format!("{}: v{} (v{} installed)", p["name"].as_str().unwrap_or_default(), p["version"].as_str().unwrap_or_default(), p["installed"].as_str().unwrap_or_default()));
                        }
                    }
                    if self.update.is_some() {
                        ui.wrapped_label(if self.plugin_updates.is_empty() { "Installing it saves your work and restarts Task Proxy." } else { "Applying them updates the plugins, then Task Proxy, which saves your work and restarts." });
                    }
                }
                Ask::Installing => {
                    ui.wrapped_label("Downloading and installing the update… Task Proxy restarts once it's done.");
                }
                Ask::Done(message) => {
                    ui.wrapped_label(message);
                }
                Ask::Failed(why) => {
                    crate::widgets::alert(ui, why, "danger", false);
                }
            }
            if ask == Ask::Offer {
                let label = if self.plugin_updates.is_empty() { "Install Update" } else { "Apply Updates" };
                let (cancel, chosen) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[crate::widgets::Action::new(label, "success")]);
                close = cancel;
                install = chosen[0].clicked();
            } else if ask != Ask::Checking && ask != Ask::Installing {
                let ((), chosen) = crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::new("Close", "primary")]);
                close = chosen[0].clicked();
            }
        });
        if install {
            self.install();
        } else if close || !open {
            self.ask = None;
        }
        link
    }

    pub(crate) fn updates_ui(&mut self, ui: &mut Ui) {
        self.take_incoming();
        // The version at the left; Check for Updates, then Install Updates (the primary action) at the right
        let current = format!("Current Version: v{}", current_version(&self.app));
        let (_, pressed) = crate::widgets::action_row(
            ui,
            |ui| {
                crate::widgets::badge(ui, &current, "info");
            },
            &[crate::widgets::Action::icon("Check for Updates", "refresh", ""), crate::widgets::Action::icon("Install Updates", "download", "success").enabled(self.update.is_some())],
        );
        if pressed[0].clicked() {
            self.check_updates();
        }
        if pressed[1].clicked() {
            self.install();
        }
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
        let mut auto = self.kept(AUTO_CHECK_KEY).as_bool().unwrap_or(false);
        if ui
            .checkbox(&mut auto, "Check for app and plugin updates every 6 hours")
            .changed()
        {
            self.save(AUTO_CHECK_KEY, Value::Bool(auto));
        }
        self.not_kept_ui(ui, "updates", &[AUTO_CHECK_KEY]);
    }

    /// The Screen Saver card: which saver (with a preview), when it starts by itself, and Start Now. Kept in
    /// `app-screen-saver`. From a remote screen it's this computer's saver that's set, and started.
    pub(crate) fn screen_saver_ui(&mut self, ui: &mut Ui) {
        use crate::screen_saver::{Config, MINUTES, Saver};
        // (What was just chosen, until its save lands)
        let mut config = Config::read(&self.kept(crate::screen_saver::KEY));
        let mut changed = false;
        ui.wrapped_label("Black screens over every monitor while you're away, made for OLED and HDR screens: dim, nearly all true black, and nothing kept in one place, so nothing burns in. Any key, click or move of the mouse brings your screens back. It doesn't lock this computer.");
        let mut at = Saver::ALL.iter().position(|s| *s == config.saver).unwrap_or(0);
        let labels: Vec<&str> = Saver::ALL.iter().map(|s| s.label()).collect();
        if ui.combo("Screen saver", &mut at, &labels).changed() {
            config.saver = Saver::ALL[at];
            changed = true;
        }
        ui.wrapped_label(config.saver.about());
        // The preview, as it shows on the screens (quickened), still on a remote screen so it doesn't stream frames
        let w = ui.available_width().clamp(120.0, 360.0);
        let rect = ui.allocate(fabric_ui::vec2(w, w * 9.0 / 16.0));
        let t = ui.ctx().input().time;
        crate::saver_art::paint(ui, config.saver, rect, t, crate::saver_art::Pace::Preview, crate::remote_screens::is_remote());
        let theme = ui.theme().clone();
        ui.paint_stroke(rect, theme.separator, 0.0, 1.0);
        let id = ui.make_id(("screen-saver-preview", config.saver.id()));
        let r = ui.interact(rect, id, fabric_ui::Sense::HOVER);
        ui.access(&r, fabric_ui::Role::Image, &format!("Preview of {}", config.saver.label()));
        ui.add_space(6.0);
        changed |= ui.checkbox(&mut config.idle, "Start when this computer is idle").changed();
        let mut minute = MINUTES.iter().position(|m| *m == config.minutes).unwrap_or_else(|| MINUTES.iter().position(|m| *m == crate::screen_saver::DEFAULT_MINUTES).unwrap_or(0));
        let minute_labels: Vec<String> = MINUTES.iter().map(|m| minutes_label(*m)).collect();
        let minute_refs: Vec<&str> = minute_labels.iter().map(String::as_str).collect();
        if ui.add_enabled(config.idle, |ui| ui.combo("Idle for", &mut minute, &minute_refs)).changed() {
            config.minutes = MINUTES[minute];
            changed = true;
        }
        changed |= ui.checkbox(&mut config.remote, "Start while another computer or browser has screens open here").changed();
        ui.wrapped_label("Once nobody has used this computer for 30 seconds. What's done on its screens from elsewhere doesn't bring this computer's screens back, and keeps working while it shows.");
        if (config.idle || config.remote) && crate::idle::found() == Some(crate::idle::Kind::Window) {
            crate::widgets::alert(ui, "This desktop doesn't say how long it has been idle, so Task Proxy goes by its own window: the screen saver starts by itself only while Task Proxy's window is in front, or while a remote screen is open here.", "warning", false);
        }
        if changed {
            self.save(crate::screen_saver::KEY, config.to_value());
        }
        self.not_kept_ui(ui, "screen-saver", &[crate::screen_saver::KEY]);
        ui.horizontal(|ui| {
            let w = crate::widgets::buttons_width(ui, &["Start Now"]);
            ui.add_space((ui.available_width() - w).max(0.0));
            if crate::widgets::button(ui, "Start Now", "primary").clicked() {
                self.saver_note = Some(if !crate::screen_saver::start_now() {
                    (String::from("The screen saver can't show from here."), Variant::Error)
                } else if crate::remote_screens::is_remote() {
                    (String::from("Started on this computer's screens. Its screens come back once someone there moves the mouse or presses a key."), Variant::Success)
                } else {
                    (String::from("Started."), Variant::Success)
                });
            }
        });
        if let Some((note, variant)) = self.saver_note.clone() {
            let variant = if variant == Variant::Error { "danger" } else { "success" };
            if crate::widgets::alert(ui, &note, variant, true) {
                self.saver_note = None;
            }
        }
    }

    /// The title bar's side: the page's title, the favorites and the app's buttons along the window's top or its
    /// bottom.
    pub(crate) fn title_bar_ui(&mut self, ui: &mut Ui) {
        ui.wrapped_label("The bar with the page's title, the favorite scripts and the app's buttons, along the window's top or bottom.");
        let mut at = match self.chosen.get(crate::shell::TITLE_BAR_KEY) {
            Some(side) => usize::from(side != "top"),
            None => usize::from(!crate::shell::title_bar_top(&self.app)),
        };
        if ui.segmented(&mut at, &["Top", "Bottom"]).changed() {
            self.save(crate::shell::TITLE_BAR_KEY, Value::String(String::from(if at == 0 { "top" } else { "bottom" })));
        }
        self.not_kept_ui(ui, "title-bar", &[crate::shell::TITLE_BAR_KEY]);
    }

    /// How multi-line text boxes start (`look::TEXT_BOXES`): at a fixed height, dragged by their edge, or as tall as
    /// their text.
    pub(crate) fn text_boxes_ui(&mut self, ui: &mut Ui) {
        use crate::look::{FIT, TEXT_BOXES};
        ui.wrapped_label("How tall text boxes with more than one line start. The button in a box's top right corner switches that box.");
        let mut at = usize::from(self.kept(TEXT_BOXES) == FIT);
        if ui.segmented(&mut at, &["Fixed Height", "Fit the Text"]).changed() {
            self.save(TEXT_BOXES, json!(if at == 1 { FIT } else { "fixed" }));
        }
        ui.wrapped_label(if at == 1 { "Boxes are as tall as their text, growing as you type." } else { "Boxes keep their height, with a scrollbar when the text is taller. Drag a box's bottom edge to change its height." });
        self.not_kept_ui(ui, "text-boxes", &[TEXT_BOXES]);
    }

    /// The tray icon's switch (`app-tray`, off until turned on), and why it isn't shown when it couldn't be. Only the
    /// computer's own window turns it on.
    pub(crate) fn tray_ui(&mut self, ui: &mut Ui) {
        if !crate::tray::supported() {
            ui.wrapped_label("The tray icon isn't on this system yet.");
            return;
        }
        ui.wrapped_label("Task Proxy's icon in the system tray, whose menu runs the open project's favorite scripts.");
        let mut on = self.kept(crate::tray::KEY).as_bool().unwrap_or(false);
        let r = ui.add_enabled(!crate::remote_screens::is_remote(), |ui| ui.checkbox(&mut on, "Show Task Proxy in the system tray"));
        if r.changed() {
            self.save(crate::tray::KEY, Value::Bool(on));
        }
        self.not_kept_ui(ui, "tray", &[crate::tray::KEY]);
        if on && let Some(problem) = crate::tray::problem() {
            crate::widgets::alert(ui, &problem, "warning", false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The header's Check for Updates asks in a dialog: the version found, its notes and Install Update, or that this
    /// is the newest, never "vv" (2026-12-07: it went to Settings, whose badge doubled the "v").
    #[tokio::test(flavor = "multi_thread")]
    async fn check_for_updates_offers_what_it_found_in_a_dialog() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let settings = Rc::new(RefCell::new(Settings::new(app, std::sync::Arc::new(|| {}))));
        let drawn = settings.clone();
        let mut harness = Harness::new(move |ui| {
            drawn.borrow_mut().update_dialog_ui(ui);
        });
        harness.set_size(fabric_ui::vec2(1000.0, 700.0)).step();
        assert!(harness.all(Role::Dialog).is_empty(), "nothing until asked");
        // (Asked as the header asks, with the answer given here rather than by the update server)
        let answer = |settings: &Rc<RefCell<Settings>>, update: Value| {
            let asked = settings.borrow().opened;
            settings.borrow().inbox.lock().unwrap().push(Incoming::Update(asked, Ok(update), Vec::new()));
        };
        settings.borrow_mut().open_dialog();
        harness.step();
        assert!(harness.all(Role::Dialog).is_empty(), "no dialog while checking");
        answer(&settings, json!({ "version": "2.3.1", "currentVersion": "2.3.0", "notes": "Faster pages." }));
        harness.steps(2);
        harness.get(Role::Dialog, "Update Available");
        let shown = harness.tree().dump();
        assert!(shown.contains("Task Proxy v2.3.1 is available") && shown.contains("Faster pages."), "{shown}");
        assert!(!shown.contains("vv"), "{shown}");
        // (Install Update installs: the played computer has no update to download, so it may answer already)
        harness.click(Role::Button, "Install Update").step();
        assert!(matches!(settings.borrow().ask, Some(Ask::Installing | Ask::Done(_) | Ask::Failed(_))), "{:?}", settings.borrow().ask);
        // Asked again: no newer version is said in an info alert, with no dialog (2026-12-07: a dialog said so), and
        // the install's answer, coming late, never moves it (2026-12-07: it opened "Installing Update")
        let earlier = settings.borrow().opened;
        settings.borrow_mut().open_dialog();
        answer(&settings, Value::Null);
        settings.borrow().inbox.lock().unwrap().push(Incoming::Installed(earlier, Ok(json!("App is up to date."))));
        harness.steps(2);
        assert!(harness.all(Role::Dialog).is_empty(), "{}", harness.tree().dump());
        assert_eq!(settings.borrow().ask, None);
        let (said, variant) = settings.borrow_mut().said.take().expect("said");
        assert!(said.ends_with("is the newest Task Proxy.") && !said.contains("vv") && variant == "info", "{said}");
        // A check that fails says why in an alert too
        settings.borrow_mut().open_dialog();
        let asked = settings.borrow().opened;
        settings.borrow().inbox.lock().unwrap().push(Incoming::Update(asked, Err(String::from("No network.")), Vec::new()));
        harness.steps(2);
        assert!(harness.all(Role::Dialog).is_empty());
        assert_eq!(settings.borrow_mut().said.take().map(|s| s.1), Some("danger"));
    }

    /// The thread count beside the slider has room for every way it reads, so none is cut short (2026-12-09: "2 of 4
    /// thre…", its room measured from "All 4 threads").
    #[test]
    fn the_thread_count_has_room_for_every_reading() {
        let short = std::cell::Cell::new(Vec::new());
        let mut harness = Harness::new(|ui| {
            let mut cut = Vec::new();
            for all in [2u64, 4, 12, 64] {
                let room = Settings::count_room(ui, all);
                let size = ui.theme().text_size;
                for text in std::iter::once(format!("All {all} threads")).chain((1..all).map(|n| format!("{n} of {all} threads"))) {
                    if ui.layout_text(&text, size, None).size.x > room {
                        cut.push(text);
                    }
                }
            }
            short.set(cut);
        });
        harness.step();
        assert_eq!(short.take(), Vec::<String>::new());
    }

    /// Plugins the catalog has newer versions of are offered with the app's update, to apply together; a plugin
    /// the catalog says this app can't run isn't.
    #[test]
    fn plugins_with_newer_versions_in_the_catalog_are_updates() {
        let installed = [json!({ "id": "jira", "name": "Jira", "version": "2.1.0" }), json!({ "id": "github", "name": "GitHub", "version": "2.4.0" }), json!({ "id": "old", "version": "2.0.0" })];
        let catalog = [json!({ "id": "jira", "version": "2.2.0" }), json!({ "id": "github", "version": "2.4.0" }), json!({ "id": "old", "version": "3.0.0", "incompatible": "Needs a newer Task Proxy." })];
        assert_eq!(plugin_updates(&installed, &catalog), vec![json!({ "id": "jira", "name": "Jira", "version": "2.2.0", "installed": "2.1.0" })]);
    }

    /// Plugin updates alone open the dialog with Apply Updates, and count on the header's Updates icon.
    #[tokio::test(flavor = "multi_thread")]
    async fn plugin_updates_are_offered_and_counted() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let settings = Rc::new(RefCell::new(Settings::new(app, std::sync::Arc::new(|| {}))));
        let drawn = settings.clone();
        let mut harness = Harness::new(move |ui| {
            drawn.borrow_mut().update_dialog_ui(ui);
        });
        harness.set_size(fabric_ui::vec2(1000.0, 700.0)).step();
        settings.borrow_mut().open_dialog();
        let asked = settings.borrow().opened;
        let jira = json!({ "id": "jira", "name": "Jira", "version": "2.2.0", "installed": "2.1.0" });
        settings.borrow().inbox.lock().unwrap().push(Incoming::Update(asked, Ok(Value::Null), vec![jira]));
        harness.steps(2);
        harness.get(Role::Dialog, "Update Available");
        assert!(harness.tree().dump().contains("Jira: v2.2.0 (v2.1.0 installed)"));
        assert!(harness.query(Role::Button, "Apply Updates").is_some());
        assert_eq!(settings.borrow().updates_found(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_tray_switch_saves_app_tray_and_says_why_when_it_couldnt_show() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        {
            let heard = heard.clone();
            taskproxy::events::listen(&app, move |event, payload| {
                if event == "data-changed" {
                    heard.lock().unwrap().push(payload.clone());
                }
            });
        }
        let settings = Rc::new(RefCell::new(Settings::new(app.clone(), std::sync::Arc::new(|| {}))));
        let drawn = settings.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().tray_ui(ui));
        harness.step();
        if !crate::tray::supported() {
            assert!(harness.query(Role::Label, "The tray icon isn't on this system yet.").is_some());
            return;
        }
        harness.click(Role::CheckBox, "Show Task Proxy in the system tray").step();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !heard.lock().unwrap().iter().any(|p| p.to_string().contains("\"app-tray\":true")) {
                harness.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("app-tray saved as on");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_screen_saver_card_saves_its_choices_and_start_now_asks_the_window() {
        use crate::screen_saver::{Config, Saver};
        struct Heard(std::sync::Mutex<Vec<crate::ui::UiMessage>>);
        impl crate::ui::UiSender for Heard {
            fn send(&self, message: crate::ui::UiMessage) {
                self.0.lock().unwrap().push(message);
            }
        }
        let heard = Arc::new(Heard(std::sync::Mutex::new(Vec::new())));
        crate::screen_saver::attach_here(heard.clone());
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let settings = Rc::new(RefCell::new(Settings::new(app.clone(), Arc::new(|| {}))));
        let drawn = settings.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().screen_saver_ui(ui));
        harness.set_size(fabric_ui::vec2(500.0, 900.0)).step();
        assert!(harness.query(Role::Image, "Preview of Rainbow Shimmer").is_some());
        assert!(harness.get(Role::CheckBox, "Start when this computer is idle").toggled == Some(fabric_ui::Toggled::False), "off until turned on");
        harness.click(Role::ComboBox, "Screen saver").step();
        harness.click(Role::ListBoxOption, "Drifting Stars").step();
        harness.click(Role::CheckBox, "Start when this computer is idle").step();
        // (Failing after 60 s, only to end a test that would hang)
        let until = |harness: &mut Harness<'_>, done: &dyn Fn() -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while !done() {
                assert!(std::time::Instant::now() < deadline, "the choices were never saved");
                harness.step();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            crate::ui::settle(harness);
        };
        until(&mut harness, &|| {
            let kept = Config::read(&taskproxy::shell_view::app_value(&app, crate::screen_saver::KEY));
            kept.saver == Saver::Stars && kept.idle
        });
        assert!(harness.query(Role::Image, "Preview of Drifting Stars").is_some());
        harness.click(Role::Button, "Start Now").step();
        assert_eq!(*heard.0.lock().unwrap(), vec![crate::ui::UiMessage::ScreenSaver(true)]);
        assert!(harness.query(Role::Label, "Started.").is_some(), "said by the button");
    }

    /// A priority chosen, then threads before the priority's save lands, are both kept, and shown meanwhile
    /// (2026-12-10: the threads were saved with the priority read from data the first save hadn't reached, which put
    /// the priority back). The app's saves wait until the test lets them go.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_priority_and_threads_chosen_quickly_are_both_kept() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::commands::from_window(&app, "taskproxy", "get_app_data", Args::default()).await.unwrap();
        let settings = Settings::new(app.clone(), Arc::new(|| {}));
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        settings.choose_performance(Some("low"), None);
        settings.choose_performance(None, Some(4));
        assert_eq!(performance(&settings.kept(PERFORMANCE)), ("low", 4), "shown as chosen before it lands");
        drop(release);
        let work = taskproxy::app::settle::here();
        while work.going() > 0 {
            tokio::task::yield_now().await;
        }
        assert_eq!(performance(&taskproxy::shell_view::app_value(&app, PERFORMANCE)), ("low", 4));
        assert_eq!(settings.chosen.get(PERFORMANCE), None, "what's kept is shown once it lands");
    }

    #[test]
    fn idle_times_read_as_settings_says_them() {
        assert_eq!(minutes_label(1), "1 minute");
        assert_eq!(minutes_label(45), "45 minutes");
        assert_eq!(minutes_label(60), "1 hour");
        assert_eq!(minutes_label(120), "2 hours");
    }

    #[test]
    fn saved_choices_read_as_the_web_one_keeps_them() {
        assert_eq!(
            performance(&json!({ "priority": "low", "threads": 4 })),
            ("low", 4)
        );
        assert_eq!(performance(&json!({ "priority": "fast" })), ("normal", 0));
        assert_eq!(
            priority_note("lowest", true),
            "Scripts only use CPU time nothing else wants. A busy computer can slow them a lot."
        );
    }

    /// Graphics names what draws the window, warns when the processor draws it, and times frames only once Measure
    /// Frames is turned on, showing each stage's figures until it's turned off again.
    #[test]
    fn graphics_measures_frames_only_once_turned_on() {
        use crate::graphics;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let info = wgpu::AdapterInfo { name: "Test Renderer".into(), ..wgpu::AdapterInfo::new(wgpu::DeviceType::Cpu, wgpu::Backend::Vulkan) };
        graphics::set_adapter(graphics::Adapter::of(&info, true, None));
        let settings = Rc::new(RefCell::new(Settings::new(app, Arc::new(|| {}))));
        let drawn = settings.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().graphics_ui(ui));
        harness.set_size(fabric_ui::vec2(600.0, 800.0)).step();
        let shows = |harness: &Harness<'_>, text: &str| harness.tree().iter().any(|n| n.label.contains(text));
        assert!(shows(&harness, "Drawn with Test Renderer"));
        assert!(shows(&harness, "the processor draws every frame"));
        assert!(!graphics::measuring(), "off unless turned on");
        let stages = graphics::Stages { layout: 1.0, acquire: 2.0, draw: 3.0, show: 4.0 };
        let frame = graphics::Sample { at: std::time::Instant::now(), total: 10.0, stages: Some(stages), wait: None };
        graphics::record("Window", frame);
        harness.click(Role::CheckBox, "Measure frames").step();
        assert!(graphics::measuring());
        assert!(!shows(&harness, "Waiting for the screen"), "nothing was measured while it was off");
        graphics::record("Window", frame);
        harness.step();
        assert!(shows(&harness, "Waiting for the screen: 2.0 ms average"));
        harness.click(Role::CheckBox, "Measure frames").step();
        assert!(!graphics::measuring());
        assert!(graphics::summary().is_empty(), "what was measured is let go");
    }

    /// The CPU threads slider only ever shows whole threads, while it's dragged as well as once let go.
    #[test]
    fn the_cpu_threads_slider_shows_whole_threads_while_it_is_dragged() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let settings = Rc::new(RefCell::new(Settings::new(app, Arc::new(|| {}))));
        settings.borrow_mut().info = Some(json!({ "threads": 12, "canLimitThreads": true, "hasIdlePriority": true }));
        settings.borrow_mut().asked = true;
        let drawn = settings.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().performance_ui(ui));
        harness.set_size(fabric_ui::vec2(600.0, 400.0)).step();
        let track = harness.get(Role::Slider, "CPU threads scripts may use").rect;
        // Held part way along, between two whole threads
        harness.drag_hold(fabric_ui::vec2(track.max.x - 2.0, track.center().y), fabric_ui::vec2(track.min.x + track.width() * 0.61, track.center().y));
        let node = harness.get(Role::Slider, "CPU threads scripts may use");
        let value = node.numeric.as_ref().map(|n| n.value).unwrap();
        assert_eq!(value.fract(), 0.0, "{value}");
        assert!(node.value.as_deref().is_none_or(|v| !v.contains('.')), "{:?}", node.value);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_priority_shell_and_auto_check_are_saved_as_the_web_settings_keep_them() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(
            Ok(dir.path().join("data")),
            crate::host::TestHost::default(),
        );
        let settings = Rc::new(RefCell::new(Settings::new(app.clone(), Arc::new(|| {}))));
        let drawn = settings.clone();
        let mut harness = Harness::new(move |ui| {
            let mut settings = drawn.borrow_mut();
            settings.performance_ui(ui);
            settings.updates_ui(ui);
        });
        // (Failing after 60 s, only to end a test that would hang)
        let until = |harness: &mut Harness<'_>, done: &dyn Fn() -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while !done() {
                assert!(std::time::Instant::now() < deadline, "the services never answered");
                harness.step();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            crate::ui::settle(harness);
        };
        until(&mut harness, &|| settings.borrow().info.is_some());
        harness.step();
        harness.click(Role::RadioButton, "Low").step();
        until(&mut harness, &|| {
            taskproxy::shell_view::app_value(&app, PERFORMANCE)["priority"] == "low"
        });
        harness.click(Role::RadioButton, "Proxy Terminal").step();
        until(&mut harness, &|| taskproxy::shell_view::app_value(&app, SCRIPT_SHELL) == json!("proxy"));
        harness
            .click(
                Role::CheckBox,
                "Check for app and plugin updates every 6 hours",
            )
            .step();
        until(&mut harness, &|| {
            taskproxy::shell_view::app_value(&app, "app-update-auto-check") == json!(true)
        });
    }

    /// The Text Boxes card's choice is kept, and boxes everywhere start that way.
    #[tokio::test(flavor = "multi_thread")]
    async fn how_text_boxes_start_is_kept_and_every_box_follows_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut settings = Settings::new(app.clone(), Arc::new(|| {}));
        let mut text = vec!["line"; 20].join("\n");
        let mut harness = Harness::new(move |ui| {
            crate::look::apply(ui, &app);
            settings.text_boxes_ui(ui);
            crate::widgets::message_field(ui, &mut text, None, "Message", 3, "");
        });
        harness.set_size(fabric_ui::vec2(500.0, 1200.0)).steps(2);
        let tall = |h: &Harness<'_>| h.get(Role::MultilineTextInput, "Message").rect.height();
        let fixed = tall(&harness);
        harness.click_label("Fit the Text");
        crate::ui::settle(&mut harness);
        harness.steps(3);
        assert!(tall(&harness) > fixed * 4.0, "{} from {fixed}", tall(&harness));
        harness.click_label("Fixed Height");
        crate::ui::settle(&mut harness);
        harness.steps(3);
        assert_eq!(tall(&harness), fixed);
    }

    /// Websites in Pages keeps the height chosen on its slider, and Reset goes back to the usual one.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_website_height_chosen_is_kept_and_reset() {
        use crate::site_view::{DEFAULT_HEIGHT_KEY, default_height};
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut settings = Settings::new(app.clone(), Arc::new(|| {}));
        let mut harness = fabric_ui::Harness::new(move |ui| settings.websites_ui(ui));
        harness.step();
        harness.get_label("900 px");
        let kept = || default_height(&taskproxy::shell_view::app_value(&app, DEFAULT_HEIGHT_KEY));
        let started = std::time::Instant::now();
        let until = |harness: &mut fabric_ui::Harness<'_>, height: f32| {
            while kept() != height {
                assert!(started.elapsed() < std::time::Duration::from_secs(60), "kept {}", kept());
                harness.step();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            harness.step();
        };
        harness.click(fabric_ui::Role::Slider, "Website height").step();
        until(&mut harness, 1100.0);
        harness.get_label("1100 px");
        harness.click(fabric_ui::Role::Button, "Reset").step();
        until(&mut harness, 900.0);
        harness.get_label("900 px");
    }
}
