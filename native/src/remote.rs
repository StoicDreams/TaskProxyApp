//! Settings' Remote Connections tab, as the web one is (`remote-connections.js`): turning it on under this computer's
//! name (and off), keeping the computer awake while it's on, the browsers waiting to be approved (approved only when
//! their code matches the one on their screen), those refused, those approved (what each may do, Disconnect,
//! Remove), and what browsers did. A notice the services send goes to the alerts.

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

const REMOTE_PAGE: &str = "https://www.taskproxy.com/remote/";
/// What an approved browser may do: its level and how it's described.
pub const LEVELS: [(&str, &str); 3] = [
    ("view", "View: look at projects, changes, and runs"),
    ("work", "Work: also edit, set variables, and run trusted scripts"),
    ("commit", "Commit: also commit, pull, push, and change branches"),
];

/// A time in milliseconds since 1970 as this computer shows times, or "never".
pub fn when(ms: Option<i64>) -> String {
    match ms.and_then(chrono::DateTime::from_timestamp_millis) {
        Some(at) => at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string(),
        None => String::from("never"),
    }
}

enum Incoming {
    Status(Value),
    Log(Vec<Value>),
    Note(String, &'static str),
    Changed(Option<(String, String)>),
}

pub struct Remote {
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    status: Option<Value>,
    asked: bool,
    pub name: String,
    named_from: Option<String>,
    log: Option<Vec<Value>>,
    pub note: Option<(String, &'static str)>,
    pub confirm_remove: Option<String>,
    /// Notices the services sent, for the shell's alerts.
    pub notices: Vec<(String, String)>,
}

impl Remote {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Remote {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                if event != "remote-changed" {
                    return;
                }
                let notice = payload["notice"]["text"].as_str().map(|text| (text.to_string(), payload["notice"]["severity"].as_str().unwrap_or("info").to_string()));
                if let Ok(mut i) = inbox.lock() {
                    i.push(Incoming::Changed(notice));
                }
                wake();
            });
        }
        Remote { app, inbox, wake, status: None, asked: false, name: String::new(), named_from: None, log: None, note: None, confirm_remove: None, notices: Vec::new() }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Option<Incoming> + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        taskproxy::app::spawn(async move {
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

    fn load(&mut self) {
        self.asked = true;
        self.call("remote_status", json!({}), |r| Some(match r {
            Ok(v) => Incoming::Status(v),
            Err(err) => Incoming::Note(err, "danger"),
        }));
    }

    /// A change whose answer is the new status.
    fn apply(&self, name: &str, args: Value) {
        self.call(name, args, |r| Some(match r {
            Ok(v) if v.is_object() && v.get("enabled").is_some() => Incoming::Status(v),
            Ok(_) => Incoming::Changed(None),
            Err(err) => Incoming::Note(err, "danger"),
        }));
    }

    /// Takes in what arrived (the shell calls this each frame, for the indicator and notices).
    pub fn take_incoming(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Status(status) => self.status = Some(status),
                Incoming::Log(entries) => self.log = Some(entries),
                Incoming::Note(text, variant) => self.note = Some((text, variant)),
                Incoming::Changed(notice) => {
                    if let Some(notice) = notice {
                        self.notices.push(notice);
                    }
                    self.load();
                }
            }
        }
        if !self.asked {
            self.load();
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.take_incoming();
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        let Some(status) = self.status.clone() else {
            ui.weak("Reading…");
            return;
        };
        let enabled = status["enabled"].as_bool().unwrap_or(false);
        let computer = status["name"].as_str().unwrap_or_default().to_string();
        if self.named_from.as_deref() != Some(computer.as_str()) {
            self.named_from = Some(computer.clone());
            self.name = computer.clone();
        }
        // On or off, under this computer's name
        ui.wrapped_label(&if enabled {
            format!("Remote Connections is on. {computer} is listed on www.taskproxy.com for your Stoic Dreams account, and browsers you approve here can use its Task Proxy.")
        } else {
            String::from("Remote Connections is off. Turn it on to use this computer's Task Proxy from a browser on www.taskproxy.com, signed in to the same Stoic Dreams account.")
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Connect from");
            if crate::widgets::link(ui, "www.taskproxy.com/remote/").clicked() {
                self.call("open_url", json!({ "url": REMOTE_PAGE }), |_| None);
            }
            ui.label(", or from Account at the top of www.taskproxy.com once signed in.");
        });
        if enabled && let Some(err) = status["reachability"]["error"].as_str() {
            crate::widgets::alert(ui, &format!("api.myfi.ws can't be reached right now, so browsers can't ask to connect: {err}"), "warning", false);
        }
        if enabled && status["keepAwake"].as_bool().unwrap_or(false) {
            if let Some(err) = status["awakeError"].as_str() {
                crate::widgets::alert(ui, &format!("{err} It may sleep, and browsers can't reach it while it does."), "warning", false);
            } else if status["awake"].as_bool().unwrap_or(false) {
                ui.wrapped_label("This computer is kept awake, so your browsers can reach it. Its screen can still turn off.");
            }
        }
        let typed = self.name.trim().to_string();
        // The name, its field and its buttons on one line, as the web one has them
        ui.horizontal_wrapped(|ui| {
            ui.label("This computer's name");
            let buttons: &[&str] = if enabled { &["Save Name", "Turn Off"] } else { &["Turn On"] };
            let buttons_w = crate::widgets::icon_buttons_width(ui, buttons, ui.theme().item_spacing.x) + ui.theme().item_spacing.x;
            let field_w = (ui.available_width() - buttons_w).clamp(160.0, 360.0);
            let rect = fabric_ui::Rect::from_min_size(ui.cursor(), fabric_ui::vec2(field_w, ui.theme().row_height));
            {
                let mut field = ui.child_ui(rect, fabric_ui::Direction::Vertical);
                field.text_edit(&mut self.name, "This computer's name");
            }
            ui.allocate(rect.size());
            if enabled {
                let why = if typed.is_empty() { "Type a name for this computer to save it" } else if typed == computer.trim() { "Type a new name to save it" } else { "" };
                let r = ui.add_enabled(why.is_empty(), |ui| crate::widgets::icon_button(ui, "save", "Save Name", "info"));
                ui.tooltip(&r, if why.is_empty() { "Save this computer's new name" } else { why });
                if r.clicked() {
                    self.apply("remote_set_enabled", json!({ "enabled": true, "name": typed }));
                }
                if crate::widgets::icon_button(ui, "power", "Turn Off", "secondary").clicked() {
                    self.apply("remote_set_enabled", json!({ "enabled": false, "name": Value::Null }));
                }
            } else if crate::widgets::icon_button(ui, "power", "Turn On", "primary").clicked() {
                self.apply("remote_set_enabled", json!({ "enabled": true, "name": typed }));
            }
        });
        // Its label beside it, not across the row from it
        let mut keep = usize::from(!status["keepAwake"].as_bool().unwrap_or(true));
        if ui.horizontal(|ui| crate::widgets::select(ui, "While it's on", &mut keep, &["Keep this computer awake", "Let this computer sleep as usual"])).changed() {
            self.apply("remote_settings", json!({ "settings": { "keepAwake": keep == 0 } }));
        }
        // Waiting
        ui.heading("Waiting for Approval");
        let waiting = status["waiting"].as_array().cloned().unwrap_or_default();
        if waiting.is_empty() {
            ui.wrapped_label(if enabled { "No browser is waiting. A new browser shows here when it tries to connect from www.taskproxy.com." } else { "No browser is waiting." });
        } else {
            ui.wrapped_label("Approve a browser only when its code here matches the code on that browser's screen.");
            for browser in &waiting {
                self.title_ui(ui, browser, "");
                ui.small(&format!("Asked {}.", when(browser["asked"].as_i64())));
                let key = browser["key"].clone();
                // (Refuse at the left edge, Approve at the right)
                let (refuse, approve) = crate::widgets::action_row(ui, |ui| crate::widgets::button(ui, "Refuse", "danger"), &[crate::widgets::Action::new("Approve", "success")]);
                if approve[0].clicked() {
                    self.apply("remote_browser_approve", json!({ "key": key }));
                }
                if refuse.clicked() {
                    self.apply("remote_browser_remove", json!({ "key": key }));
                }
            }
        }
        // Refused
        let refused = status["refused"].as_array().cloned().unwrap_or_default();
        if !refused.is_empty() {
            ui.heading("Refused");
            ui.wrapped_label("A refused browser can't ask again for 10 minutes, unless you allow it to.");
            for browser in &refused {
                self.title_ui(ui, browser, "");
                ui.small(&format!("Refused {}.", when(browser["refused"].as_i64())));
                if crate::widgets::button(ui, "Allow to Ask Again", "info").clicked() {
                    self.apply("remote_browser_allow", json!({ "key": browser["key"] }));
                }
            }
        }
        // Approved
        ui.heading("Approved Browsers");
        let approved = status["approved"].as_array().cloned().unwrap_or_default();
        if approved.is_empty() {
            ui.wrapped_label("No browser is approved.");
        }
        for browser in &approved {
            let key = browser["key"].as_str().unwrap_or_default().to_string();
            let connected = browser["connected"].as_bool().unwrap_or(false);
            let extra = if connected {
                match browser["route"].as_str() {
                    Some(route) => format!("(connected now: {route})"),
                    None => String::from("(connected now)"),
                }
            } else {
                String::new()
            };
            self.title_ui(ui, browser, &extra);
            ui.small(&format!("Added {}.", when(browser["added"].as_i64())));
            let mut level = LEVELS.iter().position(|(l, _)| browser["level"] == *l).unwrap_or(0);
            let labels: Vec<&str> = LEVELS.iter().map(|(_, d)| *d).collect();
            if ui.push_id(&key, |ui| crate::widgets::select(ui, "What it may do", &mut level, &labels)).changed() {
                self.apply("remote_browser_level", json!({ "key": key, "level": LEVELS[level].0 }));
            }
            ui.horizontal(|ui| {
                if connected && crate::widgets::button(ui, "Disconnect", "warning").clicked() {
                    self.apply("remote_browser_disconnect", json!({ "key": key }));
                }
                if crate::widgets::button(ui, "Remove", "danger").clicked() {
                    self.confirm_remove = Some(key.clone());
                }
            });
            if self.confirm_remove.as_deref() == Some(key.as_str()) {
                crate::widgets::alert(ui, &format!("Remove {} ({})? It is disconnected now. It can't connect again until it is approved again.", browser["name"].as_str().unwrap_or_default(), browser["code"].as_str().unwrap_or_default()), "danger", false);
                let (cancel, remove) = crate::widgets::action_row(ui, |ui| ui.button("Cancel"), &[crate::widgets::Action::new("Remove", "danger")]);
                if cancel.clicked() {
                    self.confirm_remove = None;
                }
                if remove[0].clicked() {
                    self.confirm_remove = None;
                    self.apply("remote_browser_remove", json!({ "key": key }));
                }
            }
        }
        // Activity
        ui.heading("Activity");
        ui.wrapped_label("Every command a browser sends is logged here, without what it sent.");
        if crate::widgets::icon_button(ui, "list", "Show Activity", "info").clicked() {
            self.call("remote_log", json!({}), |r| Some(match r {
                Ok(v) => Incoming::Log(v.as_array().cloned().unwrap_or_default()),
                Err(err) => Incoming::Note(err, "danger"),
            }));
        }
        if let Some(entries) = &self.log {
            if entries.is_empty() {
                ui.wrapped_label("No browser has done anything yet.");
            }
            for entry in entries {
                let who = match entry["browser"].as_str() {
                    Some(code) => format!("{} ({code})", entry["browserName"].as_str().unwrap_or("A browser")),
                    None => entry["browserName"].as_str().unwrap_or("A browser").to_string(),
                };
                let line = format!(
                    "{}: {who} {}{}",
                    when(entry["at"].as_i64()),
                    entry["cmd"].as_str().unwrap_or_default(),
                    if entry["ok"].as_bool().unwrap_or(false) { String::new() } else { format!(", refused: {}", entry["error"].as_str().unwrap_or("no reason given")) }
                );
                ui.small(&line);
            }
        }
    }

    /// A browser's name with its code, which is what's compared across the two screens.
    fn title_ui(&self, ui: &mut Ui, browser: &Value, extra: &str) {
        ui.horizontal_wrapped(|ui| {
            crate::widgets::term(ui, browser["name"].as_str().unwrap_or_default(), "");
            crate::widgets::badge(ui, browser["code"].as_str().unwrap_or_default(), "secondary");
            if !extra.is_empty() {
                ui.label(extra);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The computer's name, its field and its buttons share one line, and "While it's on" sits beside its choice, as
    /// the web one had them.
    #[test]
    fn the_name_and_its_buttons_and_the_awake_choice_are_each_on_one_line() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::NativeHost::default());
        let remote = std::rc::Rc::new(std::cell::RefCell::new(Remote::new(app, Arc::new(|| {}))));
        {
            let mut r = remote.borrow_mut();
            r.asked = true;
            r.status = Some(json!({ "enabled": true, "name": "Desk", "keepAwake": true, "waiting": [], "approved": [] }));
        }
        let drawn = remote.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(fabric_ui::vec2(900.0, 700.0)).step();
        harness.step();
        let field = harness.get(fabric_ui::Role::TextInput, "This computer's name").rect;
        for button in ["Save Name", "Turn Off"] {
            let b = harness.get(fabric_ui::Role::Button, button).rect;
            assert!(b.min.y < field.max.y && b.max.y > field.min.y && b.min.x > field.max.x, "{button} beside the field: {field:?} {b:?}");
        }
        // (Sized to its label and the option shown, not across the row with the label at its far end)
        let choice = harness.get(fabric_ui::Role::ComboBox, "While it's on").rect;
        assert!(choice.width() < 500.0, "the choice beside its label: {choice:?}");
    }

    #[test]
    fn times_show_in_this_computers_time_zone_or_never() {
        assert_eq!(when(None), "never");
        let shown = when(Some(1_700_000_000_000));
        assert!(shown.starts_with("2023-11-1") && shown.len() == 19, "{shown}");
    }
}
