//! Remote Connections, in the Account panel while signed in (`account.rs`), as the web Settings tab was (`remote-connections.js`): turning it on under this computer's
//! name (and off), keeping the computer awake while it's on, the browsers waiting to be approved (approved only when
//! their code matches the one on their screen), those refused, those approved (what each may do, Disconnect,
//! Remove), and what browsers did. A notice the services send goes to the alerts.
//!
//! Your Computers (Computer to Computer): the account's other computers with Remote Connections on, each connected
//! to from here as a browser connects (`peer_*` commands): this computer's code to compare while one approves it,
//! what it lets this one do once connected, and Open Screen, which shows its screens here (`peer_screen.rs`).
//! Another computer connected to this one is listed with the approved browsers, with a computer's icon. Sync
//! Variables lists the computers approved for sync (`sync.rs`).

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::cell::Cell;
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
        Some(at) => crate::clock::local(&at).format("%Y-%m-%d %H:%M:%S").to_string(),
        None => String::from("never"),
    }
}

enum Incoming {
    /// A status, with the number of the ask it answers.
    Status(u64, Value),
    /// The account's other computers, with the number of the ask it answers.
    Peers(u64, Value),
    PeersChanged,
    PeerNote(String, &'static str),
    Log(Vec<Value>),
    Note(String, &'static str),
    Changed(Option<(String, String)>),
}

pub struct Remote {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    status: Option<Value>,
    asked: bool,
    /// The number of the last status asked for (by `load` or a change), and of the newest taken in: asks are answered
    /// in any order, so an older one landing last is dropped (2026-12-09: a status asked before Turn On landed after
    /// its answer and showed it off).
    status_asks: Cell<u64>,
    status_taken: u64,
    pub name: String,
    named_from: Option<String>,
    log: Option<Vec<Value>>,
    pub note: Option<(String, &'static str)>,
    pub confirm_remove: Option<String>,
    /// A computer of Your Computers being asked about before it's forgotten, by its id.
    pub confirm_forget: Option<String>,
    /// Notices the services sent, for the shell's alerts.
    pub notices: Vec<(String, String)>,
    /// The account's other computers (`peer_list`), and whether they were asked for.
    peers: Option<Value>,
    peers_asked: bool,
    /// As `status_asks` and `status_taken`, for the list of computers.
    peers_asks: Cell<u64>,
    peers_taken: u64,
    /// What a Your Computers action said, shown by its buttons.
    pub peer_note: Option<(String, &'static str)>,
    /// A computer whose screen to open (`/computer/{id}`), for the shell.
    pub open_screen: Option<String>,
    /// Sync Variables: the computers approved for sync.
    pub sync: crate::sync::SyncView,
}

/// A small icon saying what something is (a computer or a browser), told to a screen reader as `label`.
fn kind_icon(ui: &mut Ui, name: &str, label: &str) {
    let (side, row, ink) = (ui.theme().text_size, ui.theme().row_height, ui.theme().text);
    let rect = ui.allocate(fabric_ui::vec2(side, row));
    let at = fabric_ui::Rect::from_min_size(fabric_ui::vec2(rect.min.x, rect.center().y - side / 2.0), fabric_ui::vec2(side, side));
    crate::icons::paint(ui, name, at, ink);
    let id = ui.next_id();
    let r = ui.interact(rect, id, fabric_ui::Sense::HOVER);
    ui.access(&r, fabric_ui::Role::Image, label);
    ui.tooltip(&r, label);
}

/// What a computer's state says, for Your Computers.
pub fn peer_state_text(computer: &Value) -> String {
    let name = computer["name"].as_str().unwrap_or("That computer");
    match computer["state"].as_str().unwrap_or("off") {
        "connecting" => String::from("Connecting…"),
        "approval" => format!("Waiting for someone at {name} to approve this computer."),
        "connected" => match computer["level"].as_str() {
            Some("view") => format!("Connected. {name} lets this computer look at its projects, changes, and runs."),
            Some("work") => format!("Connected. {name} lets this computer look, edit, set variables, and run trusted scripts there."),
            Some("commit") => format!("Connected. {name} lets this computer look, edit, run trusted scripts, commit, pull, push, and change branches there."),
            _ => String::from("Connected."),
        },
        // (It's only told it was refused: by someone there, or by a check. Only a check is said in that computer's
        // alerts, and only by a release that says it, so it's never promised)
        "refused" => format!("{name} refused this computer. Most often the two run different versions of Task Proxy (update both), or their clocks differ by more than 2 minutes. If someone there refused it, they can allow it to ask again. When a check refused it, {name}'s alerts say why, if it's up to date."),
        "keyChanged" => format!("{name}'s key changed since this computer first connected to it."),
        "failed" => computer["reason"].as_str().unwrap_or("It couldn't connect.").to_string(),
        _ if computer["active"].as_bool() == Some(false) => format!("{name} isn't on right now. Last seen {}.", when(computer["lastSeen"].as_i64())),
        _ => String::from("Not connected."),
    }
}

/// The number of the next ask counted by `counter`.
fn next_ask(counter: &Cell<u64>) -> u64 {
    counter.set(counter.get() + 1);
    counter.get()
}

impl Drop for Remote {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl Remote {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Remote {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                if event == "peer-changed" {
                    if let Ok(mut i) = inbox.lock() {
                        i.push(Incoming::PeersChanged);
                        if let Some(text) = payload["notice"]["text"].as_str() {
                            i.push(Incoming::PeerNote(text.to_string(), if payload["notice"]["severity"] == "warning" { "warning" } else { "info" }));
                        }
                    }
                    wake();
                    return;
                }
                if event != "remote-changed" {
                    return;
                }
                let notice = payload["notice"]["text"].as_str().map(|text| (text.to_string(), payload["notice"]["severity"].as_str().unwrap_or("info").to_string()));
                if let Ok(mut i) = inbox.lock() {
                    i.push(Incoming::Changed(notice));
                }
                wake();
            })
        };
        let sync = crate::sync::SyncView::new(app.clone(), wake.clone());
        Remote {
            listener,
            app,
            inbox,
            wake,
            status: None,
            asked: false,
            status_asks: Cell::new(0),
            status_taken: 0,
            name: String::new(),
            named_from: None,
            log: None,
            note: None,
            confirm_remove: None,
            confirm_forget: None,
            notices: Vec::new(),
            peers: None,
            peers_asked: false,
            peers_asks: Cell::new(0),
            peers_taken: 0,
            peer_note: None,
            open_screen: None,
            sync,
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

    fn load(&mut self) {
        self.asked = true;
        let ask = next_ask(&self.status_asks);
        self.call("remote_status", json!({}), move |r| Some(match r {
            Ok(v) => Incoming::Status(ask, v),
            Err(err) => Incoming::Note(err, "danger"),
        }));
    }

    /// The name of the computer `desktop_id`, as Your Computers lists it.
    pub fn peer_name(&self, desktop_id: &str) -> String {
        self.peers
            .as_ref()
            .and_then(|peers| peers["computers"].as_array()?.iter().find(|c| c["desktopId"] == desktop_id)?["name"].as_str().map(String::from))
            .unwrap_or_default()
    }

    fn load_peers(&mut self) {
        self.peers_asked = true;
        let ask = next_ask(&self.peers_asks);
        self.call("peer_list", json!({}), move |r| Some(match r {
            Ok(v) => Incoming::Peers(ask, v),
            Err(err) => Incoming::PeerNote(err, "warning"),
        }));
    }

    /// A Your Computers action; what it says goes by its buttons, and the list follows `peer-changed`.
    fn peer_act(&self, name: &str, desktop_id: &str) {
        self.call(name, json!({ "desktopId": desktop_id }), |r| r.err().map(|err| Incoming::PeerNote(err, "danger")));
    }

    /// A change whose answer is the new status.
    fn apply(&self, name: &str, args: Value) {
        let ask = next_ask(&self.status_asks);
        self.call(name, args, move |r| Some(match r {
            Ok(v) if v.is_object() && v.get("enabled").is_some() => Incoming::Status(ask, v),
            Ok(_) => Incoming::Changed(None),
            Err(err) => Incoming::Note(err, "danger"),
        }));
    }

    /// Takes in what arrived (the shell calls this each frame, for the indicator and notices).
    pub fn take_incoming(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Status(ask, status) => {
                    if ask > self.status_taken {
                        (self.status_taken, self.status) = (ask, Some(status));
                    }
                }
                Incoming::Peers(ask, peers) => {
                    if ask > self.peers_taken {
                        (self.peers_taken, self.peers) = (ask, Some(peers));
                    }
                }
                Incoming::PeersChanged => {
                    if self.peers_asked {
                        self.load_peers();
                    }
                }
                Incoming::PeerNote(text, variant) => self.peer_note = Some((text, variant)),
                Incoming::Log(entries) => self.log = Some(entries),
                Incoming::Note(text, variant) if !text.is_empty() => self.note = Some((text, variant)),
                Incoming::Note(..) => {}
                Incoming::Changed(notice) => {
                    if let Some(notice) = notice {
                        self.notices.push(notice);
                    }
                    self.load();
                    if self.peers_asked {
                        self.load_peers();
                    }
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
                // (A failure is said at the top of the screen, just above: 2026-12-09, it was dropped)
                self.call("open_url", json!({ "url": REMOTE_PAGE }), |r| r.err().map(|err| Incoming::Note(err, "danger")));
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
        crate::layout::section_header(ui, "Waiting for Approval", &[]);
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
                let (refuse, approve) = crate::widgets::action_row(ui, |ui| crate::widgets::button(ui, "Refuse", ""), &[crate::widgets::Action::new("Approve", "success")]);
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
            crate::layout::section_header(ui, "Refused", &[]);
            ui.wrapped_label("A refused browser can't ask again for 10 minutes, unless you allow it to.");
            for browser in &refused {
                self.title_ui(ui, browser, "");
                ui.small(&format!("Refused {}.", when(browser["refused"].as_i64())));
                if ui.push_id(browser["key"].as_str().unwrap_or_default(), |ui| crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::new("Allow to Ask Again", "")]).1[0].clicked()) {
                    self.apply("remote_browser_allow", json!({ "key": browser["key"] }));
                }
            }
        }
        // Approved
        crate::layout::section_header(ui, "Approved Browsers", &[]);
        let approved = status["approved"].as_array().cloned().unwrap_or_default();
        if approved.is_empty() {
            ui.wrapped_label("No browser is approved. A browser you approve above shows here, with what it may do.");
        }
        for browser in &approved {
            let key = browser["key"].as_str().unwrap_or_default().to_string();
            let connected = browser["connected"].as_bool().unwrap_or(false);
            let computer = browser["kind"] == "computer";
            let extra = match (connected, computer, browser["route"].as_str()) {
                (true, true, Some(route)) => format!("(a computer, connected to this one now: {route})"),
                (true, true, None) => String::from("(a computer, connected to this one now)"),
                (true, false, Some(route)) => format!("(connected now: {route})"),
                (true, false, None) => String::from("(connected now)"),
                (false, true, _) => String::from("(a computer)"),
                (false, false, _) => String::new(),
            };
            self.title_ui(ui, browser, &extra);
            ui.small(&format!("Added {}.", when(browser["added"].as_i64())));
            let mut level = LEVELS.iter().position(|(l, _)| browser["level"] == *l).unwrap_or(0);
            let labels: Vec<&str> = LEVELS.iter().map(|(_, d)| *d).collect();
            if ui.push_id(&key, |ui| crate::widgets::select(ui, "What it may do", &mut level, &labels)).changed() {
                self.apply("remote_browser_level", json!({ "key": key, "level": LEVELS[level].0 }));
            }
            // Its actions at the right: Disconnect while connected, and Remove last, asking first
            let mut actions = Vec::new();
            if connected {
                actions.push(crate::widgets::Action::icon("Disconnect", "power", ""));
            }
            actions.push(crate::widgets::Action::icon("Remove", "trash", ""));
            let pressed = ui.push_id(("approved", &key), |ui| crate::widgets::action_row(ui, |_| {}, &actions).1);
            if connected && pressed[0].clicked() {
                self.apply("remote_browser_disconnect", json!({ "key": key }));
            }
            if pressed.last().is_some_and(|r| r.clicked()) {
                self.confirm_remove = Some(key.clone());
            }
            if self.confirm_remove.as_deref() == Some(key.as_str()) {
                let mut open = true;
                let message = format!("Remove {} ({})? It is disconnected now. It can't connect again until it is approved again.", browser["name"].as_str().unwrap_or_default(), browser["code"].as_str().unwrap_or_default());
                let answer = ui.confirm_dialog(&mut open, "Remove Browser", &message, "Remove", "Cancel");
                if answer == Some(true) {
                    self.apply("remote_browser_remove", json!({ "key": key }));
                }
                if answer.is_some() || !open {
                    self.confirm_remove = None;
                }
            }
        }
        self.your_computers_ui(ui, enabled);
        self.sync.settings_ui(ui);
        // Activity
        let show = crate::layout::section_header(ui, "Activity", &[crate::widgets::Action::icon("Show Activity", "list", "")]);
        ui.wrapped_label("Every command a browser sends is logged here, without what it sent.");
        if show[0].clicked() {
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

    /// Your Computers: the account's other computers, connected to from here.
    fn your_computers_ui(&mut self, ui: &mut Ui, enabled: bool) {
        let refresh: Vec<crate::widgets::Action> = if enabled { vec![crate::widgets::Action::icon("Refresh", "refresh", "")] } else { Vec::new() };
        let refreshed = crate::layout::section_header(ui, "Your Computers", &refresh).first().is_some_and(|r| r.clicked());
        if !enabled {
            ui.wrapped_label("Turn on Remote Connections to connect to your other computers running Task Proxy, signed in to the same Stoic Dreams account.");
            return;
        }
        if !self.peers_asked {
            self.load_peers();
        }
        ui.wrapped_label("Your other computers with Remote Connections on. Connect to one to use it from here: someone there approves this computer once its code matches, and chooses what it may do. That computer can't use this one unless you approve it here too.");
        let peers = self.peers.clone();
        let code = peers.as_ref().and_then(|p| p["code"].as_str()).unwrap_or_default().to_string();
        let computers = peers.as_ref().and_then(|p| p["computers"].as_array().cloned()).unwrap_or_default();
        if peers.is_some() && computers.is_empty() {
            ui.wrapped_label("No other computer on your account has Remote Connections on.");
        }
        for computer in &computers {
            let id = computer["desktopId"].as_str().unwrap_or_default().to_string();
            let name = computer["name"].as_str().unwrap_or_default();
            let state = computer["state"].as_str().unwrap_or("off");
            ui.push_id(&id, |ui| {
                ui.horizontal_wrapped(|ui| {
                    kind_icon(ui, "desktop", "A computer");
                    crate::widgets::term(ui, name, "");
                    let (badge, theme) = match state {
                        "connected" => ("Connected", "success"),
                        "approval" => ("Waiting for approval", "info"),
                        "connecting" => ("Connecting", "info"),
                        "refused" => ("Refused", "danger"),
                        "keyChanged" => ("Key changed", "warning"),
                        "failed" => ("Not connected", "warning"),
                        _ if computer["active"].as_bool() == Some(false) => ("Off", "secondary"),
                        _ => ("Not connected", "secondary"),
                    };
                    crate::widgets::badge(ui, badge, theme);
                });
                ui.wrapped_label(&peer_state_text(computer));
                if state == "approval" {
                    crate::widgets::alert(ui, &format!("Approve it on {name} only when the code it shows is this computer's: {code}"), "info", false);
                }
                if state == "keyChanged" || computer["keyChanged"] == true {
                    crate::widgets::alert(ui, &format!("{name}'s key isn't the one this computer remembers for it. That happens when Task Proxy is installed again there; otherwise someone may be pretending to be it. Trust the new key only if you know why it changed."), "warning", false);
                }
                let (left, right) = match state {
                    "connected" => ("Disconnect", vec![crate::widgets::Action::new("Open Screen", "primary")]),
                    "connecting" | "approval" => ("Cancel", Vec::new()),
                    "keyChanged" => ("Forget", vec![crate::widgets::Action::new("Trust New Key", "warning")]),
                    _ => ("Forget", vec![crate::widgets::Action::new("Connect", "primary")]),
                };
                let (left_clicked, right) = crate::widgets::action_row(ui, |ui| crate::widgets::button(ui, left, "secondary"), &right);
                if left_clicked.clicked() {
                    self.peer_note = None;
                    // (Forgetting a computer asks first, as every removal does)
                    if left == "Forget" {
                        self.confirm_forget = Some(id.clone());
                    } else {
                        self.peer_act("peer_disconnect", &id);
                    }
                }
                if self.confirm_forget.as_deref() == Some(id.as_str()) {
                    let mut open = true;
                    let message = format!("Forget {name}? This computer no longer remembers its key, and connecting to it again asks it to approve this one again.");
                    let answer = ui.confirm_dialog(&mut open, "Forget Computer", &message, "Forget", "Cancel");
                    if answer == Some(true) {
                        self.peer_act("peer_forget", &id);
                    }
                    if answer.is_some() || !open {
                        self.confirm_forget = None;
                    }
                }
                if right.first().is_some_and(|r| r.clicked()) {
                    self.peer_note = None;
                    match state {
                        "connected" => self.open_screen = Some(id.clone()),
                        "keyChanged" => self.peer_act("peer_trust_key", &id),
                        _ => self.peer_act("peer_connect", &id),
                    }
                }
            });
        }
        if refreshed {
            self.peer_note = None;
            self.load_peers();
        }
        if let Some((text, variant)) = self.peer_note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.peer_note = None;
        }
    }

    /// A browser's name with its code, which is what's compared across the two screens.
    fn title_ui(&self, ui: &mut Ui, browser: &Value, extra: &str) {
        ui.horizontal_wrapped(|ui| {
            let computer = browser["kind"] == "computer";
            kind_icon(ui, if computer { "desktop" } else { "window" }, if computer { "A computer" } else { "A browser" });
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
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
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
        // (Where its label sits in it is how it looks, not what it does, so only that it's there is checked)
        harness.get(fabric_ui::Role::ComboBox, "While it's on");
    }

    /// An approved browser's Remove is the last of its actions, and asks in a dialog first.
    #[test]
    fn removing_an_approved_browser_asks_in_a_dialog() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let remote = std::rc::Rc::new(std::cell::RefCell::new(Remote::new(app, Arc::new(|| {}))));
        {
            let mut r = remote.borrow_mut();
            r.asked = true;
            r.status = Some(json!({ "enabled": true, "name": "Desk", "keepAwake": true, "waiting": [],
                "approved": [{ "key": "k1", "name": "Phone", "code": "ABC-123", "connected": true, "level": "view" }] }));
        }
        let drawn = remote.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(fabric_ui::vec2(900.0, 2000.0)).step();
        let (disconnect, remove) = (harness.get(fabric_ui::Role::Button, "Disconnect").rect, harness.get(fabric_ui::Role::Button, "Remove").rect);
        assert!(remove.min.x > disconnect.max.x, "Remove last: {disconnect:?} {remove:?}");
        harness.click(fabric_ui::Role::Button, "Remove").steps(2);
        harness.get(fabric_ui::Role::AlertDialog, "Remove Browser");
        harness.click(fabric_ui::Role::Button, "Cancel").steps(2);
        assert!(harness.query(fabric_ui::Role::AlertDialog, "Remove Browser").is_none());
        assert!(remote.borrow().confirm_remove.is_none());
    }

    /// Draws until what the screen asked for has landed and `done`, failing after 60 s (only to end a test that would
    /// hang: what a played computer answers isn't all counted by `settle`).
    async fn until(harness: &mut fabric_ui::Harness<'_>, mut done: impl FnMut(&fabric_ui::Harness<'_>) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            crate::ui::settle(harness);
            if done(harness) {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "never happened");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        crate::ui::settled(harness).await;
    }

    /// Statuses and lists of computers landing out of order: an older one landing last never replaces the newer (a
    /// status asked before Turn On showed it off).
    #[test]
    fn an_older_status_or_list_landing_last_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut remote = Remote::new(app, Arc::new(|| {}));
        remote.asked = true;
        let (older, newer) = (next_ask(&remote.status_asks), next_ask(&remote.status_asks));
        let (older_peers, newer_peers) = (next_ask(&remote.peers_asks), next_ask(&remote.peers_asks));
        remote.inbox.lock().unwrap().extend([
            Incoming::Status(newer, json!({ "enabled": true })),
            Incoming::Status(older, json!({ "enabled": false })),
            Incoming::Peers(newer_peers, json!({ "computers": [] })),
            Incoming::Peers(older_peers, json!({ "computers": [{ "desktopId": "d1", "name": "Studio" }] })),
        ]);
        remote.take_incoming();
        assert_eq!(remote.status.as_ref().unwrap()["enabled"], true, "still on");
        assert_eq!(remote.peer_name("d1"), "", "the computer gone stays gone");
        let newest = next_ask(&remote.status_asks);
        remote.inbox.lock().unwrap().push(Incoming::Status(newest, json!({ "enabled": false })));
        remote.take_incoming();
        assert_eq!(remote.status.as_ref().unwrap()["enabled"], false, "a newer one is taken");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn your_computers_connects_to_another_computer_and_shows_what_it_may_do_there() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::shell_view::testing::play_peer(&app, "d1", "Studio", "work", |_, _| Ok(Value::Null)).unwrap();
        let remote = std::rc::Rc::new(std::cell::RefCell::new(Remote::new(app, Arc::new(|| {}))));
        {
            let mut r = remote.borrow_mut();
            r.asked = true;
            r.status = Some(json!({ "enabled": true, "name": "Laptop", "keepAwake": false, "waiting": [], "approved": [] }));
        }
        let drawn = remote.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(fabric_ui::vec2(900.0, 2400.0)).step();
        until(&mut harness, |h| h.query(fabric_ui::Role::Button, "Connect").is_some()).await;
        harness.click(fabric_ui::Role::Button, "Connect");
        until(&mut harness, |h| h.query(fabric_ui::Role::Button, "Open Screen").is_some()).await;
        assert!(harness.get_label("Connected. Studio lets this computer look, edit, set variables, and run trusted scripts there.").rect.width() > 0.0);
        harness.click(fabric_ui::Role::Button, "Open Screen");
        assert_eq!(remote.borrow_mut().open_screen.take().as_deref(), Some("d1"));
        // While it waits for approval there, this computer's code shows to compare
        remote.borrow_mut().peers = Some(json!({ "code": "ABC-DEF", "computers": [{ "desktopId": "d1", "name": "Studio", "active": true, "state": "approval" }] }));
        harness.step();
        assert!(harness.query(fabric_ui::Role::Button, "Cancel").is_some());
        assert!(harness.get_label("Approve it on Studio only when the code it shows is this computer's: ABC-DEF").rect.width() > 0.0);
        // Forgetting it asks first (it went at once): Cancel keeps it
        remote.borrow_mut().peers = Some(json!({ "code": "ABC-DEF", "computers": [{ "desktopId": "d1", "name": "Studio", "active": true, "state": "off" }] }));
        harness.step();
        harness.click(fabric_ui::Role::Button, "Forget");
        harness.pass_time(1.0).steps(2);
        assert!(harness.get_label("Forget Studio? This computer no longer remembers its key, and connecting to it again asks it to approve this one again.").rect.width() > 0.0);
        assert_eq!(remote.borrow().confirm_forget.as_deref(), Some("d1"));
        harness.click(fabric_ui::Role::Button, "Cancel");
        harness.pass_time(1.0).steps(2);
        assert!(remote.borrow().confirm_forget.is_none());
        assert!(harness.query(fabric_ui::Role::Button, "Forget").is_some(), "still remembered");
    }

    #[test]
    fn a_computers_state_says_what_it_may_do_or_why_not() {
        assert_eq!(peer_state_text(&json!({ "name": "Studio", "state": "connected", "level": "view" })), "Connected. Studio lets this computer look at its projects, changes, and runs.");
        assert!(peer_state_text(&json!({ "name": "Studio", "state": "failed", "reason": "Gone." })) == "Gone.");
        let refused = peer_state_text(&json!({ "name": "Studio", "state": "refused" }));
        assert!(refused.contains("different versions of Task Proxy") && refused.contains("clocks") && refused.contains("When a check refused it, Studio's alerts say why, if it's up to date."), "{refused}");
        assert!(peer_state_text(&json!({ "name": "Studio", "state": "off", "active": false })).starts_with("Studio isn't on right now."));
    }

    #[test]
    fn times_show_in_this_computers_time_zone_or_never() {
        assert_eq!(when(None), "never");
        crate::clock::set_zone(chrono::FixedOffset::east_opt(2 * 3600).unwrap());
        assert_eq!(when(Some(1_700_000_000_000)), "2023-11-15 00:13:20");
    }

    /// Each remote screen makes its own: dropping it removes its event listener, while the app lives on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_remote_stops_listening() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> = {
            let woken = woken.clone();
            std::sync::Arc::new(move || {
                woken.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
        };
        let woken_now = || woken.load(std::sync::atomic::Ordering::SeqCst);
        let shown = crate::remote::Remote::new(app.clone(), wake);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "peer-changed", serde_json::json!({}));
        assert!(woken_now() > before, "heard while shown");
        drop(shown);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "peer-changed", serde_json::json!({}));
        assert_eq!(woken_now(), before, "not heard once dropped");
    }
}
