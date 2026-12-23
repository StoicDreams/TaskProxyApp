//! Remote Connections, in the Account panel while signed in (`account.rs`), as the web Settings tab was (`remote-connections.js`): turning it on under this computer's
//! name (and off), keeping the computer awake while it's on, Your Computers, the browsers that connected (what each
//! may do, Disconnect, Remove), those removed lately, and what browsers did. A notice the services send goes to the
//! alerts.
//!
//! Your Computers (Computer to Computer): a table of the account's other computers with Remote Connections on
//! (`peer_*` commands): each one's status, Allow (it may connect to this one, with everything, and sync variables),
//! Sync (variables, now), and Connect, with Disconnect and its screen once connected (`peer_screen.rs`). Browsers
//! signed in to the account connect without asking.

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
    /// A computer whose key is asked about before it's allowed, or its new key trusted, its code shown.
    checking: Option<KeyCheck>,
    /// A computer whose screen to open (`/computer/{id}`), for the shell.
    pub open_screen: Option<String>,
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
        "approval" => format!("{name} hasn't allowed this computer. Turn on Allow for this computer in {name}'s Your Computers: it connects as soon as it does."),
        "connected" => match computer["level"].as_str() {
            Some("view") => format!("Connected. {name} lets this computer look at its projects, changes, and runs."),
            Some("work") => format!("Connected. {name} lets this computer look, edit, set variables, and run trusted scripts there."),
            Some("commit") => format!("Connected. {name} lets this computer look, edit, run trusted scripts, commit, pull, push, and change branches there."),
            _ => String::from("Connected."),
        },
        // (It's only told it was refused: by someone there, or by a check. Only a check is said in that computer's
        // alerts, and only by a release that says it, so it's never promised)
        "refused" => format!("{name} refused this computer. Most often the two run different versions of Task Proxy (update both), or their clocks differ by more than 2 minutes. When a check refused it, {name}'s alerts say why, if it's up to date."),
        "keyChanged" => format!("{name}'s key changed since this computer first connected to it."),
        "failed" => computer["reason"].as_str().unwrap_or("It couldn't connect.").to_string(),
        _ if computer["active"].as_bool() == Some(false) => format!("{name} isn't on right now. Last seen {}.", when(computer["lastSeen"].as_i64())),
        _ => String::from("Not connected."),
    }
}

/// A computer's status in Your Computers, short, and its theme: what `peer_state_text` says in full.
pub fn status_badge(computer: &Value) -> (&'static str, &'static str) {
    match computer["state"].as_str().unwrap_or("off") {
        "connected" => ("Connected", "success"),
        "approval" => ("Not allowed there", "info"),
        "connecting" => ("Connecting", "info"),
        "refused" => ("Refused", "danger"),
        "keyChanged" => ("Key changed", "warning"),
        "failed" => ("Not connected", "warning"),
        _ if computer["asking"] == true && computer["allowed"] != true => ("Asking to connect", "info"),
        _ if computer["active"].as_bool() == Some(false) => ("Off", "secondary"),
        _ => ("Not connected", "secondary"),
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
            checking: None,
            notices: Vec::new(),
            peers: None,
            peers_asked: false,
            peers_asks: Cell::new(0),
            peers_taken: 0,
            peer_note: None,
            open_screen: None,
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
        self.your_computers_ui(ui, enabled);
        // Browsers (your computers are in the table above)
        crate::layout::section_header(ui, "Browsers", &[]);
        let approved: Vec<Value> = status["approved"].as_array().cloned().unwrap_or_default().into_iter().filter(|b| b["kind"] != "computer").collect();
        ui.wrapped_label(if approved.is_empty() {
            "No browser has connected yet. A browser signed in to your account on www.taskproxy.com connects without asking, with everything, and shows here."
        } else {
            "Browsers signed in to your account on www.taskproxy.com connect without asking. Remove one to keep it out for 10 minutes."
        });
        for browser in &approved {
            let key = browser["key"].as_str().unwrap_or_default().to_string();
            let connected = browser["connected"].as_bool().unwrap_or(false);
            let extra = match (connected, browser["route"].as_str()) {
                (true, Some(route)) => format!("(connected now: {route})"),
                (true, None) => String::from("(connected now)"),
                (false, _) => String::new(),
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
                let message = format!("Remove {} ({})? It is disconnected now, and can't connect again for 10 minutes.", browser["name"].as_str().unwrap_or_default(), browser["code"].as_str().unwrap_or_default());
                let answer = ui.confirm_dialog(&mut open, "Remove Browser", &message, "Remove", "Cancel");
                if answer == Some(true) {
                    self.apply("remote_browser_remove", json!({ "key": key }));
                }
                if answer.is_some() || !open {
                    self.confirm_remove = None;
                }
            }
        }
        // Removed lately
        let refused = status["refused"].as_array().cloned().unwrap_or_default();
        if !refused.is_empty() {
            crate::layout::section_header(ui, "Removed", &[]);
            ui.wrapped_label("A removed browser can't connect again for 10 minutes, unless you let it.");
            for browser in &refused {
                self.title_ui(ui, browser, "");
                ui.small(&format!("Removed {}.", when(browser["refused"].as_i64())));
                if ui.push_id(browser["key"].as_str().unwrap_or_default(), |ui| crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::new("Let It Connect", "")]).1[0].clicked()) {
                    self.apply("remote_browser_allow", json!({ "key": browser["key"] }));
                }
            }
        }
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

    /// Your Computers: the account's other computers with Remote Connections on, one row each: its status, whether it
    /// may connect to this one (Allow), syncing variables with it now (Sync), and connecting to it (2026-12-18: a
    /// list with its status said twice and its buttons nearer the next computer, and approvals by code, became this
    /// table).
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
        ui.wrapped_label("Allow a computer to let it connect to this one and sync variables with it. Connecting to one works once it allows this computer. Sync keeps the variables switched to Sync in the Variables tool the same on both.");
        let computers = self.peers.as_ref().and_then(|p| p["computers"].as_array().cloned()).unwrap_or_default();
        if let Some(code) = self.peers.as_ref().and_then(|p| p["code"].as_str()) {
            ui.wrapped_label(&format!("This computer's key code is {code}. Another computer shows it before it allows this one."));
        }
        if self.peers.is_some() && computers.is_empty() {
            ui.wrapped_label("No other computer on your account has Remote Connections on.");
        }
        if !computers.is_empty() {
            let mut act: Option<(&'static str, String, Value)> = None;
            let width = ui.available_width() - ui.theme().scrollbar_width - 6.0;
            let (status_w, allow_w, sync_w, connect_w) = (150.0, 70.0, 100.0, 200.0);
            // (Too narrow for every column, as in Tools at its usual width: a computer's status and its Connect go under
            // its name, never out of sight sideways, 2026-12-21)
            let narrow = width < 140.0 + status_w + allow_w + sync_w + connect_w;
            // (Too narrow even for those three, as in Tools at its narrowest: everything about a computer is under its
            // name, its Allow and Sync on a line of their own, 2026-12-22)
            let stacked = width < 140.0 + allow_w + sync_w;
            let name_w = if stacked { width } else if narrow { width - allow_w - sync_w } else { width - status_w - allow_w - sync_w - connect_w };
            let all = [
                fabric_ui::widgets::Column::new("computer", "Computer", name_w.max(140.0)).unsortable().fixed(),
                fabric_ui::widgets::Column::new("status", "Status", status_w).unsortable().fixed(),
                fabric_ui::widgets::Column::new("allow", "Allow", allow_w).unsortable().fixed(),
                fabric_ui::widgets::Column::new("sync", "Sync", sync_w).unsortable().fixed(),
                fabric_ui::widgets::Column::new("connect", "Connect", connect_w).unsortable().fixed(),
            ];
            // What each column's cells show, a line at a time, by its place in `all`
            let shown: &[&[&[usize]]] = if stacked {
                &[&[&[0], &[1], &[4], &[2, 3]]]
            } else if narrow {
                &[&[&[0], &[1], &[4]], &[&[2]], &[&[3]]]
            } else {
                &[&[&[0]], &[&[1]], &[&[2]], &[&[3]], &[&[4]]]
            };
            let columns: Vec<_> = shown.iter().map(|lines| all[lines[0][0]]).collect();
            let line = crate::widgets::button_height(ui) + 6.0;
            let row = line * shown.iter().map(|lines| lines.len()).max().unwrap_or(1) as f32;
            let theme = ui.theme().clone();
            let height = theme.row_height + 2.0 + theme.item_spacing.y + theme.scrollbar_width + computers.len() as f32 * row + 4.0;
            let (mut sort, mut selection) = (None, fabric_ui::widgets::Selection::new());
            let options = fabric_ui::widgets::ListOptions::new("Your computers", computers.len()).height(height).row_height(row).not_selectable();
            ui.table("your-computers", options, &columns, &mut sort, &mut selection, |ui, cell| {
                let Some(computer) = computers.get(cell.row) else { return };
                let id = computer["desktopId"].as_str().unwrap_or_default().to_string();
                let name = computer["name"].as_str().unwrap_or_default();
                let state = computer["state"].as_str().unwrap_or("off");
                let allowed = computer["allowed"] == true;
                let mut part_ui = |ui: &mut Ui, part: usize| ui.push_id((&id, part), |ui| match part {
                    0 => {
                        ui.horizontal(|ui| {
                            kind_icon(ui, "desktop", "A computer");
                            crate::widgets::fitted_label(ui, name, false, true);
                        });
                    }
                    1 => {
                        let (text, theme) = status_badge(computer);
                        let r = crate::widgets::badge_fitted(ui, text, theme);
                        ui.tooltip(&r, &peer_state_text(computer));
                    }
                    2 => {
                        let mut on = allowed;
                        // (Named beside it where no column's title says what it is)
                        let r = ui.toggle(&mut on, if stacked { "Allow" } else { "" });
                        let label = format!("Allow {name} to connect to this computer");
                        ui.access(&r, fabric_ui::Role::Switch, &label);
                        ui.tooltip(&r, &label);
                        if r.clicked() {
                            act = Some(("peer_allow", id.clone(), json!(on)));
                        }
                    }
                    3 => {
                        let why = if allowed { "" } else { "Allow it first, and this computer there" };
                        let r = ui.add_enabled(why.is_empty(), |ui| crate::widgets::icon_button(ui, "refresh", "Sync", ""));
                        let synced = match computer.get("lastSynced") {
                            Some(Value::Null) => String::from("Never synced"),
                            Some(at) => format!("Last synced {}", when(at.as_i64())),
                            None => String::new(),
                        };
                        ui.tooltip(&r, if why.is_empty() { &synced } else { why });
                        ui.access(&r, fabric_ui::Role::Button, &format!("Sync variables with {name}"));
                        if r.clicked() {
                            act = Some(("peer_sync", id.clone(), Value::Null));
                        }
                    }
                    _ => {
                        ui.horizontal(|ui| match state {
                            "connected" => {
                                if crate::widgets::icon_button(ui, "power", "Disconnect", "").clicked() {
                                    act = Some(("peer_disconnect", id.clone(), Value::Null));
                                }
                                let r = crate::widgets::icon_only_button(ui, "desktop", &format!("Open {name}'s screen"), "primary");
                                if r.clicked() {
                                    act = Some(("open", id.clone(), Value::Null));
                                }
                            }
                            "connecting" | "approval" => {
                                if crate::widgets::button(ui, "Cancel", "").clicked() {
                                    act = Some(("peer_disconnect", id.clone(), Value::Null));
                                }
                            }
                            "keyChanged" => {
                                if crate::widgets::button(ui, "Trust New Key", "warning").clicked() {
                                    act = Some(("peer_trust_key", id.clone(), Value::Null));
                                }
                            }
                            _ => {
                                let r = crate::widgets::icon_button(ui, "plug", "Connect", "primary");
                                ui.access(&r, fabric_ui::Role::Button, &format!("Connect to {name}"));
                                if r.clicked() {
                                    act = Some(("peer_connect", id.clone(), Value::Null));
                                }
                            }
                        });
                    }
                });
                let mut line_ui = |ui: &mut Ui, parts: &[usize]| match parts {
                    [part] => part_ui(ui, *part),
                    parts => {
                        ui.horizontal(|ui| {
                            for part in parts {
                                part_ui(ui, *part);
                            }
                        });
                    }
                };
                match shown.get(cell.column).copied().unwrap_or_default() {
                    [parts] => line_ui(ui, parts),
                    lines => ui.vertical(|ui| {
                        for parts in lines {
                            line_ui(ui, parts);
                        }
                    }),
                }
            });
            // What needs saying about a computer, under the table: why it isn't connected, or that it's asking
            for computer in &computers {
                let name = computer["name"].as_str().unwrap_or("That computer");
                let state = computer["state"].as_str().unwrap_or("off");
                if matches!(state, "failed" | "refused" | "keyChanged" | "approval") {
                    crate::widgets::alert(ui, &format!("{name}: {}", peer_state_text(computer)), if state == "approval" { "info" } else { "warning" }, false);
                }
                if computer["asking"] == true && computer["allowed"] != true {
                    crate::widgets::alert(ui, &format!("{name} is asking to connect to this computer. Turn on Allow for it to let it."), "info", false);
                }
            }
            if let Some((cmd, id, arg)) = act {
                self.peer_note = None;
                // (Its key's code is compared first: once allowed, that key may do everything here)
                let code = computers.iter().find(|c| c["desktopId"] == id.as_str()).and_then(|c| c["code"].as_str());
                let check = code.map(|code| KeyCheck { desktop_id: id.clone(), name: self.peer_name(&id), code: code.to_string(), new_key: cmd == "peer_trust_key" });
                match cmd {
                    "peer_allow" if arg == true && check.is_some() => self.checking = check,
                    "peer_trust_key" if check.is_some() => self.checking = check,
                    "open" => self.open_screen = Some(id),
                    "peer_allow" => self.call("peer_allow", json!({ "desktopId": id, "on": arg }), |r| Some(match r {
                        Ok(_) => Incoming::PeersChanged,
                        Err(err) => Incoming::PeerNote(err, "danger"),
                    })),
                    "peer_sync" => {
                        let name = self.peer_name(&id);
                        self.call("peer_sync", json!({ "desktopId": id }), move |r| Some(match r {
                            Ok(_) => Incoming::PeerNote(format!("Variables synced with {name}."), "success"),
                            Err(err) => Incoming::PeerNote(err, "danger"),
                        }));
                    }
                    _ => self.peer_act(cmd, &id),
                }
            }
        }
        if let Some(check) = &self.checking {
            let mut open = true;
            let (title, message, go) = check.asks();
            let answer = ui.confirm_dialog(&mut open, title, &message, go, "Cancel");
            if answer == Some(true) {
                let (cmd, args) = check.command();
                self.call(cmd, args, |r| Some(match r {
                    Ok(_) => Incoming::PeersChanged,
                    Err(err) => Incoming::PeerNote(err, "danger"),
                }));
            }
            if answer.is_some() || !open {
                self.checking = None;
            }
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

/// A computer's key to compare with what that computer shows, before it's allowed or its new key trusted.
struct KeyCheck {
    desktop_id: String,
    name: String,
    code: String,
    /// Its key changed, and the new one is to be trusted; else it's to be allowed.
    new_key: bool,
}

impl KeyCheck {
    /// The dialog's title, what it says, and its button.
    fn asks(&self) -> (&'static str, String, &'static str) {
        let KeyCheck { name, code, .. } = self;
        let compare = format!("{name}'s key code is {code}. Check that {name} shows the same code as its own, in Tools, Account, Your Computers.");
        if self.new_key {
            ("Trust New Key", format!("{compare} If it doesn't, choose Cancel."), "Trust New Key")
        } else {
            ("Allow Computer", format!("{compare} Once allowed, it can do everything on this computer that you can in Task Proxy."), "Allow")
        }
    }

    /// What going ahead runs: the code goes with it, so a key listed in its place since is refused.
    fn command(&self) -> (&'static str, Value) {
        if self.new_key {
            ("peer_trust_key", json!({ "desktopId": self.desktop_id, "code": self.code }))
        } else {
            ("peer_allow", json!({ "desktopId": self.desktop_id, "on": true, "code": self.code }))
        }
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
        crate::ui::settle(&mut harness);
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
        // (Your Computers' answer lands first: landing between the frame Remove was found in and the click, its note
        // moved Remove down, and the click missed it on CI)
        crate::ui::settle(&mut harness);
        let (disconnect, remove) = (harness.get(fabric_ui::Role::Button, "Disconnect").rect, harness.get(fabric_ui::Role::Button, "Remove").rect);
        assert!(remove.min.x > disconnect.max.x, "Remove last: {disconnect:?} {remove:?}");
        harness.click(fabric_ui::Role::Button, "Remove");
        crate::ui::settle(&mut harness);
        harness.get(fabric_ui::Role::AlertDialog, "Remove Browser");
        harness.click(fabric_ui::Role::Button, "Cancel");
        crate::ui::settle(&mut harness);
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

    /// Your Computers is a table, a row per computer: Allow lets it connect here, Connect connects to it, and once
    /// connected, Disconnect and its screen are in its row; why one didn't connect is said under the table, once
    /// (2026-12-18: its status was said twice, and its buttons sat nearer the next computer).
    #[tokio::test(flavor = "multi_thread")]
    async fn your_computers_allows_connects_and_says_why_one_didnt_in_a_table() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        // (Its lists and synced variables read, as at start)
        taskproxy::shell_view::testing::load_remote(&app).await;
        taskproxy::shell_view::testing::play_remote_on(&app).unwrap();
        taskproxy::shell_view::testing::play_peer(&app, "d1", "Studio", "work", |_, _| Ok(Value::Null)).unwrap();
        taskproxy::shell_view::testing::play_peer(&app, "d2", "Laptop", "work", |_, _| Ok(Value::Null)).unwrap();
        let remote = std::rc::Rc::new(std::cell::RefCell::new(Remote::new(app, Arc::new(|| {}))));
        {
            let mut r = remote.borrow_mut();
            r.asked = true;
            r.status = Some(json!({ "enabled": true, "name": "Desk", "keepAwake": false, "waiting": [], "approved": [] }));
        }
        let drawn = remote.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(fabric_ui::vec2(900.0, 2400.0)).step();
        until(&mut harness, |h| h.query(fabric_ui::Role::Button, "Connect to Studio").is_some()).await;
        harness.get(fabric_ui::Role::Table, "Your computers");
        // Allowing it shows its key's code first: Cancel allows nothing
        let code = remote.borrow().peers.as_ref().unwrap()["computers"].as_array().unwrap().iter().find(|c| c["name"] == "Studio").unwrap()["code"].as_str().unwrap().to_string();
        for go in ["Cancel", "Allow"] {
            harness.click(fabric_ui::Role::Switch, "Allow Studio to connect to this computer");
            crate::ui::settle(&mut harness);
            harness.get(fabric_ui::Role::AlertDialog, "Allow Computer");
            assert!(harness.tree().dump().contains(&format!("Studio's key code is {code}.")), "{}", harness.tree().dump());
            assert_eq!(harness.get(fabric_ui::Role::Switch, "Allow Studio to connect to this computer").toggled, Some(false.into()));
            harness.click(fabric_ui::Role::Button, go);
            crate::ui::settle(&mut harness);
            assert!(remote.borrow().checking.is_none());
        }
        // Allowed, its switch is on and its Sync can be chosen
        until(&mut harness, |h| h.query(fabric_ui::Role::Switch, "Allow Studio to connect to this computer").is_some_and(|s| s.toggled == Some(true.into()))).await;
        assert!(!harness.get(fabric_ui::Role::Button, "Sync variables with Studio").disabled);
        assert!(harness.get(fabric_ui::Role::Button, "Sync variables with Laptop").disabled, "not allowed");
        // Connected, Disconnect and its screen are in its own row
        harness.click(fabric_ui::Role::Button, "Connect to Studio");
        until(&mut harness, |h| h.query(fabric_ui::Role::Button, "Open Studio's screen").is_some()).await;
        let (studio, disconnect) = (harness.get(fabric_ui::Role::Button, "Sync variables with Studio").rect, harness.get(fabric_ui::Role::Button, "Disconnect").rect);
        assert!((disconnect.center().y - studio.center().y).abs() < 2.0, "on Studio's row: {studio:?} {disconnect:?}");
        harness.click(fabric_ui::Role::Button, "Open Studio's screen");
        assert_eq!(remote.borrow_mut().open_screen.take().as_deref(), Some("d1"));
        // Not allowed there yet: said once, under the table, with Cancel in its row
        remote.borrow_mut().peers = Some(json!({ "code": "ABC-DEF", "computers": [{ "desktopId": "d1", "name": "Studio", "active": true, "state": "approval" }] }));
        harness.step();
        assert!(harness.query(fabric_ui::Role::Button, "Cancel").is_some());
        let said = "Studio: Studio hasn't allowed this computer. Turn on Allow for this computer in Studio's Your Computers: it connects as soon as it does.";
        assert!(harness.get_label(said).rect.width() > 0.0);
        // Asking to connect here: said under the table too
        remote.borrow_mut().peers = Some(json!({ "code": "ABC-DEF", "computers": [{ "desktopId": "d1", "name": "Studio", "active": true, "state": "off", "asking": true, "allowed": false }] }));
        harness.step();
        assert!(harness.get_label("Studio is asking to connect to this computer. Turn on Allow for it to let it.").rect.width() > 0.0);
        assert!(harness.query(fabric_ui::Role::Label, "Asking to connect").is_some());
    }

    /// In Tools at its usual width each computer's Connect, and once connected its Disconnect and screen, are in sight
    /// without scrolling the table sideways (2026-12-21: the Connect column was past its right edge).
    #[tokio::test(flavor = "multi_thread")]
    async fn your_computers_connect_is_in_sight_at_tools_usual_width() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let remote = std::rc::Rc::new(std::cell::RefCell::new(Remote::new(app, Arc::new(|| {}))));
        let peers = |state: &str| json!({ "code": "ABC-DEF", "computers": [{ "desktopId": "d1", "name": "Studio", "active": true, "allowed": true, "state": state }] });
        {
            let mut r = remote.borrow_mut();
            (r.asked, r.peers_asked) = (true, true);
            r.status = Some(json!({ "enabled": true, "name": "Desk", "keepAwake": false, "waiting": [], "approved": [] }));
            r.peers = Some(peers("off"));
        }
        let drawn = remote.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        let width = crate::shell::PANEL_W - 24.0;
        harness.set_size(fabric_ui::vec2(width, 2400.0)).steps(2);
        let row = harness.all(fabric_ui::Role::Row).into_iter().find(|r| r.label.contains("Studio")).unwrap().rect;
        let shown = |label: &str| {
            let r = harness.query(fabric_ui::Role::Button, label).unwrap_or_else(|| panic!("{label}: {}", harness.tree().dump())).rect;
            assert!(r.min.x >= 0.0 && r.max.x <= width && r.min.y >= row.min.y - 0.5 && r.max.y <= row.max.y + 0.5, "{label} in its row, in sight: {r:?} {row:?}");
            r
        };
        shown("Connect to Studio");
        shown("Sync variables with Studio");
        remote.borrow_mut().peers = Some(peers("connected"));
        harness.steps(2);
        let shown = |label: &str| {
            let r = harness.query(fabric_ui::Role::Button, label).unwrap_or_else(|| panic!("{label}: {}", harness.tree().dump())).rect;
            assert!(r.max.x <= width && r.max.y <= row.max.y + 0.5, "{label} in sight: {r:?} {row:?}");
            r
        };
        let (disconnect, screen, sync) = (shown("Disconnect"), shown("Open Studio's screen"), shown("Sync variables with Studio"));
        assert!(!disconnect.intersect(&sync).is_positive() && !screen.intersect(&sync).is_positive(), "clear of Sync: {disconnect:?} {screen:?} {sync:?}");
    }

    /// In Tools at its narrowest, everything a computer's row does is in its row and in sight, in each state it can be
    /// in (2026-12-22: the table was wider than the panel, and Sync was past its right edge).
    #[test]
    fn your_computers_controls_are_in_sight_at_tools_narrowest() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let remote = std::rc::Rc::new(std::cell::RefCell::new(Remote::new(app, Arc::new(|| {}))));
        {
            let mut r = remote.borrow_mut();
            (r.asked, r.peers_asked) = (true, true);
            r.status = Some(json!({ "enabled": true, "name": "Desk", "keepAwake": false, "waiting": [], "approved": [] }));
        }
        let drawn = remote.clone();
        // (In a scroll area, as the Account tab has it, so its scrollbar's room is taken too)
        let mut harness = fabric_ui::Harness::new(move |ui| {
            ui.scroll_area("account", 2400.0, |ui| drawn.borrow_mut().ui(ui));
        });
        let width = crate::shell::TOOLS_MIN_W - 24.0;
        harness.set_size(fabric_ui::vec2(width, 2400.0));
        for (state, controls) in [("off", &["Connect to Studio"][..]), ("connected", &["Disconnect", "Open Studio's screen"]), ("connecting", &["Cancel"]), ("keyChanged", &["Trust New Key"])] {
            remote.borrow_mut().peers = Some(json!({ "code": "ABC-DEF", "computers": [{ "desktopId": "d1", "name": "Studio", "active": true, "allowed": true, "state": state }] }));
            harness.steps(3);
            let table = harness.get(fabric_ui::Role::Table, "Your computers").rect;
            let row = harness.all(fabric_ui::Role::Row).into_iter().find(|r| r.label.contains("Studio")).unwrap().rect;
            let mut rects: Vec<(&str, fabric_ui::Rect)> = Vec::new();
            for (role, label) in controls.iter().map(|c| (fabric_ui::Role::Button, *c)).chain([(fabric_ui::Role::Button, "Sync variables with Studio"), (fabric_ui::Role::Switch, "Allow Studio to connect to this computer")]) {
                let r = harness.query(role, label).unwrap_or_else(|| panic!("{state}: {label}: {}", harness.tree().dump())).rect;
                assert!(r.min.x >= table.min.x && r.max.x <= table.max.x.min(width) && r.min.y >= row.min.y - 0.5 && r.max.y <= row.max.y + 0.5, "{state}: {label} in its row, in sight: {r:?} {row:?} {table:?}");
                for (other, taken) in &rects {
                    assert!(!r.intersect(taken).is_positive(), "{state}: {label} clear of {other}");
                }
                rects.push((label, r));
            }
        }
        harness.click(fabric_ui::Role::Switch, "Allow Studio to connect to this computer");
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
