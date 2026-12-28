//! A project's VPN page (`/vpn`): its OpenVPN profile imported from a file (kept encrypted on this computer, never in
//! the project), the username, the variable holding the password (chosen, never typed here) or asked each time,
//! Connect and Disconnect, its state and time connected, what the server pushed (address, routes, DNS), and port
//! forwards, each made, changed and deleted (asked first) in a dialog from the project's database connections or typed. The services' `vpn` does the
//! work; its tunnel only carries Task Proxy's own connections.

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::vpn::{PortForward, VpnSettings};

enum Incoming {
    /// The status, from a command (with the project it was asked for, and whether it was `vpn_status` itself) or an
    /// event.
    Status(Option<String>, Result<Value, String>, bool),
    Changed(Value),
    /// The database connections' places, to make forwards from: (label, host, port).
    Places(Vec<(String, String, u16)>),
}

/// A forward being made or changed in the dialog.
#[derive(Clone, Debug, Default)]
pub struct Editing {
    pub at: Option<usize>,
    pub forward: PortForward,
    pub local: String,
    pub remote: String,
}

pub struct VpnPage {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    project: Option<String>,
    pub status: Option<Result<Value, String>>,
    /// The settings as edited (saved with Save).
    pub draft: Option<VpnSettings>,
    pub editing: Option<Editing>,
    places: Option<Vec<(String, String, u16)>>,
    /// The password and one-time code typed to connect, when asked each time: let go once Connect sends them, and
    /// when another project opens (2026-12-10: both were kept until a connection succeeded, a failed one leaving the
    /// password in memory, and the next project's Connect sending the one typed for the project before).
    password: String,
    code: String,
    pub busy: bool,
    pub note: Option<(String, &'static str)>,
    /// What's being asked about before it goes: the profile, or a forward (from its Edit dialog).
    removing: Option<Removing>,
}

/// What the VPN page asks about before removing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Removing {
    Profile,
    Forward(usize),
}

/// The default port of a kind of database.
fn default_port(kind: &str) -> u16 {
    match kind {
        "sqlserver" => 1433,
        "postgres" => 5432,
        "mysql" => 3306,
        _ => 8000,
    }
}

/// The database connections' places to choose a forward's target from: "Orders (prod)" and its host and port.
pub fn places_of(databases: &Value) -> Vec<(String, String, u16)> {
    let mut out = Vec::new();
    for c in databases["connections"].as_array().into_iter().flatten() {
        let (name, kind) = (c["name"].as_str().unwrap_or_default(), c["kind"].as_str().unwrap_or_default());
        if kind == "sqlite" {
            continue;
        }
        for (env, place) in c["environments"].as_object().into_iter().flatten() {
            let host = place["host"].as_str().unwrap_or_default().trim();
            if host.is_empty() {
                continue;
            }
            let port = place["port"].as_u64().map(|p| p as u16).unwrap_or_else(|| default_port(kind));
            let label = if env == "*" { name.to_string() } else { format!("{name} ({env})") };
            if !out.iter().any(|(_, h, p): &(String, String, u16)| h == host && *p == port) {
                out.push((label, host.to_string(), port));
            }
        }
    }
    out
}

/// A local port to suggest for a forward to `port`: 10000 above it when that's a port, and not taken.
pub fn suggest_local(port: u16, taken: &[u16]) -> u16 {
    let mut local = if port < 55535 { port + 10000 } else { 15000 };
    while taken.contains(&local) {
        local = if local == u16::MAX { 15000 } else { local + 1 };
    }
    local
}

/// How long since `since` (RFC 3339), as people say it.
pub fn connected_for(since: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let Ok(since) = chrono::DateTime::parse_from_rfc3339(since) else { return String::new() };
    let secs = (now - since.with_timezone(&chrono::Utc)).num_seconds().max(0);
    match secs {
        0..60 => String::from("under a minute"),
        60..3600 => format!("{} min", secs / 60),
        _ => format!("{} h {} min", secs / 3600, (secs % 3600) / 60),
    }
}

impl Drop for VpnPage {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl VpnPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> VpnPage {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                if event == taskproxy::services::vpn::CHANGED
                    && let Ok(mut inbox) = inbox.lock()
                {
                    inbox.push(Incoming::Changed(payload.clone()));
                    wake();
                }
            })
        };
        VpnPage { listener, app, wake, inbox, project: None, status: None, draft: None, editing: None, places: None, password: String::new(), code: String::new(), busy: false, note: None, removing: None }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        crate::ui::spawn_command(app.turns(), false, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    /// Sends `name` and takes the status it answers.
    fn act(&mut self, name: &str, args: Value) {
        self.busy = true;
        let project = self.project.clone();
        let read = name == "vpn_status";
        self.call(name, args, move |r| Incoming::Status(project, r, read));
    }

    fn load(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project == self.project {
            return;
        }
        self.project = project.clone();
        (self.status, self.draft, self.editing, self.places, self.note, self.removing) = (None, None, None, None, None, None);
        self.password.clear();
        self.code.clear();
        if project.is_some() {
            self.act("vpn_status", json!({}));
        }
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Status(project, ..) if project != self.project => {}
                Incoming::Status(_, result, read) => {
                    self.busy = false;
                    match result {
                        Ok(status) => {
                            let profile = self.status.as_ref().and_then(|s| s.as_ref().ok()).map(|s| s["profile"].clone());
                            self.take_status(status, profile);
                        }
                        // (What an action left read again, but never a failed read itself: that asked again forever)
                        Err(err) => {
                            self.note = Some((err, "danger"));
                            if !read {
                                self.act("vpn_status", json!({}));
                            }
                        }
                    }
                }
                Incoming::Changed(status) => {
                    if status["project"].as_str() == self.project.as_deref() {
                        // (Events leave the profile out: the one known stays)
                        let profile = self.status.as_ref().and_then(|s| s.as_ref().ok()).map(|s| s["profile"].clone());
                        self.take_status(status, profile);
                    }
                }
                Incoming::Places(places) => self.places = Some(places),
            }
        }
    }

    fn take_status(&mut self, mut status: Value, profile: Option<Value>) {
        if status.get("profile").is_none()
            && let Some(profile) = profile
        {
            status["profile"] = profile;
        }
        if self.draft.is_none() {
            self.draft = serde_json::from_value(status["settings"].clone()).ok();
        }
        self.status = Some(Ok(status));
    }

    /// The header's word for the VPN's state, and its icon's colour; none while it's off.
    pub fn header_state(&self) -> Option<(&'static str, &'static str)> {
        let status = self.status.as_ref()?.as_ref().ok()?;
        match status["state"].as_str()? {
            "connected" => Some(("VPN connected", "success")),
            "connecting" => Some(("VPN connecting", "warning")),
            "code" => Some(("VPN waiting for a code", "warning")),
            _ => None,
        }
    }

    /// The VPN in the header while it's connected or connecting: a shield, said in its tooltip. Whether it was
    /// clicked (the VPN page opens).
    pub fn header_ui(&mut self, ui: &mut Ui) -> bool {
        self.load();
        self.receive();
        let Some((text, theme)) = self.header_state() else { return false };
        crate::icons::button_tip(ui, &format!("shield|theme:{theme}|fill|backing|bordered"), 38.0, text, text).clicked()
    }

    /// The variables that can hold the password: the project's secret ones first, then the rest.
    fn password_variables(&self) -> Vec<String> {
        let name_of = |d: &String| d.split('|').next().unwrap_or_default().to_string();
        let project = taskproxy::shell_view::project_variables(&self.app).map(|(_, v)| v).unwrap_or_default();
        let mut names: Vec<String> = project.iter().filter(|d| d.split('|').nth(1) == Some("secret")).map(name_of).collect();
        for d in project.iter().chain(taskproxy::shell_view::app_variables(&self.app).iter()) {
            let name = name_of(d);
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load();
        self.receive();
        let remote = crate::remote_screens::is_remote();
        let status = match &self.status {
            Some(Ok(s)) if self.project.is_some() && !remote => Some(s.clone()),
            _ => None,
        };
        let profile = status.as_ref().is_some_and(|s| !s["profile"].is_null());
        let actions = match &status {
            None => Vec::new(),
            Some(_) if profile => vec![crate::widgets::Action::icon("Import Another Profile", "upload", "secondary")],
            Some(_) => vec![crate::widgets::Action::icon("Import Profile", "upload", "success")],
        };
        let pressed = crate::layout::screen_header(ui, "VPN", Some("A VPN only Task Proxy uses for this project: its database queries and port forwards go through it, and the rest of the computer doesn't. Nothing on the computer changes, and it needs no admin rights."), &actions);
        if pressed.first().is_some_and(|p| p.clicked()) {
            self.act("vpn_import", json!({}));
        }
        if remote {
            ui.wrapped_label("The VPN is set up and connected on the computer's own screen.");
            return;
        }
        if self.project.is_none() {
            ui.wrapped_label("Open a project to set up its VPN.");
            return;
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        let status = match (&self.status, status) {
            (_, Some(s)) => s,
            (Some(Err(err)), _) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            _ => {
                ui.weak("Reading…");
                return;
            }
        };
        self.editor_ui(ui);
        self.remove_ui(ui, &status);
        if !profile {
            if crate::layout::empty_state(ui, "No profile yet", "Import the .ovpn profile the AWS VPN Client (or another OpenVPN client) uses. It's kept encrypted on this computer, never in the project's files.", Some(crate::widgets::Action::icon("Import Profile", "upload", "success"))) {
                self.act("vpn_import", json!({}));
            }
            return;
        }
        crate::layout::page_scroll_area(ui, "vpn", |ui| {
            self.profile_ui(ui, &status);
            self.connection_ui(ui, &status);
            self.settings_ui(ui, &status);
            self.forwards_ui(ui, &status);
        });
    }

    /// The profile imported: its name and what it holds, with Remove Profile (asked first) at its title's right.
    fn profile_ui(&mut self, ui: &mut Ui, status: &Value) {
        let pressed = crate::layout::section_header(ui, "Profile", &[crate::widgets::Action::icon("Remove Profile", "trash", "secondary")]);
        if pressed[0].clicked() {
            self.removing = Some(Removing::Profile);
        }
        let name = status["settings"]["profileName"].as_str().unwrap_or_default();
        ui.weak(&format!("{name}: {}", status["profile"]["summary"].as_str().unwrap_or_default()));
    }

    /// Asks before removing the profile, or a forward from its Edit dialog.
    fn remove_ui(&mut self, ui: &mut Ui, status: &Value) {
        let Some(removing) = self.removing else { return };
        let mut open = true;
        let (title, message) = match removing {
            Removing::Profile => (String::from("Remove Profile"), format!("Forget the VPN profile {} on this computer? It disconnects, and its forwards and sign-in stay for a profile imported again. The .ovpn file itself is left as it is.", status["settings"]["profileName"].as_str().unwrap_or_default())),
            Removing::Forward(i) => {
                let name = self.saved_settings(status).and_then(|s| s.forwards.get(i).map(|f| f.name.clone())).unwrap_or_default();
                (String::from("Delete Port Forward"), format!("Delete the forward {name}? Tools using its address on this computer can no longer reach it."))
            }
        };
        if let Some(yes) = ui.confirm_dialog(&mut open, &title, &message, if removing == Removing::Profile { "Remove" } else { "Delete" }, "Cancel") {
            if yes {
                match removing {
                    Removing::Profile => self.act("vpn_remove_profile", json!({})),
                    Removing::Forward(i) => {
                        let mut kept = self.saved_settings(status).unwrap_or_default();
                        if i < kept.forwards.len() {
                            kept.forwards.remove(i);
                        }
                        // (Sign-in edits not saved yet stay as typed)
                        let mut draft = self.draft.clone().unwrap_or_default();
                        draft.forwards = kept.forwards.clone();
                        self.save(kept);
                        self.draft = Some(draft);
                    }
                }
            }
            self.removing = None;
        } else if !open {
            self.removing = None;
        }
    }

    fn connection_ui(&mut self, ui: &mut Ui, status: &Value) {
        let state = status["state"].as_str().unwrap_or("off");
        // (The password asked each time, unless the server asks for a code alone: its challenge answers for the
        // password given before it)
        let challenge = status["challenge"].as_str().map(String::from);
        let asked = self.draft.as_ref().is_some_and(|d| d.password.is_empty()) && challenge.is_none();
        let code_prompt = status["profile"]["asksCode"].as_str().map(String::from).or(challenge);
        crate::layout::section(ui, "Connection", None, |_| {});
        match state {
            "connected" => {
                let since = status["since"].as_str().map(|s| connected_for(s, chrono::Utc::now())).unwrap_or_default();
                crate::widgets::alert(ui, &format!("Connected for {since}, as {}.", status["address"].as_str().unwrap_or("?")), "success", false);
                ui.weak(&format!("Routes: {}", if status["everything"] == true { String::from("everything") } else { list(&status["routes"]) }));
                ui.weak(&format!("DNS: {}{}", list(&status["dns"]), if status["domains"].as_array().is_some_and(|d| !d.is_empty()) { format!(" for {}", list(&status["domains"])) } else { String::new() }));
                if crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon("Disconnect", "power", "warning")]).1[0].clicked() {
                    self.act("vpn_disconnect", json!({}));
                }
            }
            "connecting" => {
                crate::widgets::alert(ui, "Connecting…", "info", false);
                if crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon("Disconnect", "power", "warning")]).1[0].clicked() {
                    self.act("vpn_disconnect", json!({}));
                }
            }
            _ => {
                if let Some(message) = status["message"].as_str() {
                    crate::widgets::alert(ui, message, if message.starts_with("Disconnected") { "info" } else { "warning" }, false);
                }
                ui.small("It connects by itself when a query needs it, and disconnects after the time unused set under Sign In.");
                if asked {
                    crate::widgets::text_field(ui, "Password", &mut self.password, "The VPN's password", true);
                }
                if let Some(prompt) = &code_prompt {
                    crate::widgets::text_field(ui, prompt, &mut self.code, "123456", false);
                }
                let ready = !self.busy && (!asked || !self.password.is_empty()) && (code_prompt.is_none() || !self.code.trim().is_empty());
                if crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon("Connect", "power", "success").enabled(ready)]).1[0].clicked() && ready {
                    // (Sent once, then let go: a code is good for one try, and a password isn't kept after use)
                    let password = (asked && !self.password.is_empty()).then(|| std::mem::take(&mut self.password));
                    let code = (code_prompt.is_some() && !self.code.trim().is_empty()).then(|| self.code.trim().to_string());
                    self.password.clear();
                    self.code.clear();
                    self.act("vpn_connect", json!({ "password": password, "code": code }));
                }
            }
        }
    }

    /// Signing in: the username, where the password comes from, and when it disconnects; saved together, with a
    /// warning while there are changes and Revert to discard them.
    fn settings_ui(&mut self, ui: &mut Ui, status: &Value) {
        let Some(mut draft) = self.draft.clone() else { return };
        let saved: Option<VpnSettings> = serde_json::from_value(status["settings"].clone()).ok();
        let passwords = self.password_variables();
        crate::layout::section(ui, "Sign In", (status["profile"]["signsIn"] == false).then_some("This profile signs in with its certificate alone."), |_| {});
        crate::widgets::text_field(ui, "Username", &mut draft.username, "name@company.com", false);
        let mut options = vec![String::from("Ask each time")];
        options.extend(passwords.iter().cloned());
        if !draft.password.is_empty() && !options.contains(&draft.password) {
            options.push(draft.password.clone());
        }
        let mut at = if draft.password.is_empty() { 0 } else { options.iter().position(|p| *p == draft.password).unwrap_or(0) };
        let shown: Vec<&str> = options.iter().map(String::as_str).collect();
        if ui.combo("Password from", &mut at, &shown).changed() {
            draft.password = if at == 0 { String::new() } else { options[at].clone() };
        }
        if passwords.is_empty() {
            ui.small("Add a secret variable for the password in Variables to choose it here, or it's asked each time.");
        }
        let minutes = [0u64, 5, 15, 30, 60, 120, 480];
        let names = ["Never", "5 minutes", "15 minutes", "30 minutes", "1 hour", "2 hours", "8 hours"];
        let mut idle = minutes.iter().position(|m| *m == draft.idle_minutes).unwrap_or(2);
        if ui.combo("Disconnect when unused for", &mut idle, &names).changed() {
            draft.idle_minutes = minutes[idle];
        }
        let changed = saved.as_ref().is_none_or(|s| s.username != draft.username || s.password != draft.password || s.idle_minutes != draft.idle_minutes);
        if changed {
            crate::widgets::alert(ui, "The sign-in has changes that aren't saved.", "warning", false);
        }
        let (revert, pressed) = crate::widgets::action_row(
            ui,
            |ui| changed && saved.is_some() && crate::widgets::button(ui, "Revert", "secondary").clicked(),
            &[crate::widgets::Action::icon("Save Sign In", "check", "success").enabled(changed && !self.busy)],
        );
        if revert && let Some(saved) = &saved {
            draft.username = saved.username.clone();
            draft.password = saved.password.clone();
            draft.idle_minutes = saved.idle_minutes;
        }
        self.draft = Some(draft.clone());
        if pressed[0].clicked() && changed && !self.busy {
            self.save(draft);
        }
    }

    fn save(&mut self, settings: VpnSettings) {
        self.draft = Some(settings.clone());
        self.act("vpn_save", json!({ "settings": settings }));
    }

    /// The forwards, each with its address, where it leads, its state and Edit (where Delete is), with Add Port
    /// Forward at the right of the section's title.
    fn forwards_ui(&mut self, ui: &mut Ui, status: &Value) {
        let Some(draft) = self.draft.clone() else { return };
        let mut act: Option<usize> = None;
        let add = crate::layout::section_header(ui, "Port Forwards", &[crate::widgets::Action::icon("Add Port Forward", "plus", "success")]);
        ui.small("An address on this computer that leads through the VPN, for other tools: a SQL editor, or a script's psql.");
        if draft.forwards.is_empty() {
            ui.weak("No forwards yet.");
        }
        for (i, f) in draft.forwards.iter().enumerate() {
            let live = status["forwards"].as_array().and_then(|l| l.iter().find(|x| x["id"] == f.id.as_str()));
            let state = match live {
                Some(l) if l["port"].is_u64() => String::from("listening"),
                Some(l) if l["error"].is_string() => l["error"].as_str().unwrap_or_default().to_string(),
                _ => String::from("when connected"),
            };
            ui.add_space(crate::layout::ROW_GAP);
            ui.push_id(("forward", i), |ui| {
                crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, None, |ui| {
                    crate::widgets::strong(ui, &f.name);
                    let (_, pressed) = crate::widgets::action_row(
                        ui,
                        |ui| {
                            ui.weak(&format!("127.0.0.1:{} → {}:{} ({state})", f.local_port, f.host, f.port));
                        },
                        &[crate::widgets::Action::icon("Edit", "pencil", "secondary")],
                    );
                    ui.access(&pressed[0], fabric_ui::Role::Button, &format!("Edit {}", f.name));
                    if pressed[0].clicked() {
                        act = Some(i);
                    }
                });
            });
        }
        if add[0].clicked() {
            self.open_editor(None, &draft);
        }
        if let Some(i) = act {
            self.open_editor(Some(i), &draft);
        }
    }

    /// The settings as saved, for changes to forwards (which save at once, leaving sign-in edits as they are).
    fn saved_settings(&self, status: &Value) -> Option<VpnSettings> {
        serde_json::from_value(status["settings"].clone()).ok()
    }

    fn open_editor(&mut self, at: Option<usize>, draft: &VpnSettings) {
        let forward = at.and_then(|i| draft.forwards.get(i)).cloned().unwrap_or_default();
        let (local, remote) = if at.is_some() { (forward.local_port.to_string(), forward.port.to_string()) } else { (String::new(), String::new()) };
        self.editing = Some(Editing { at, forward, local, remote });
        if self.places.is_none() {
            self.call("databases_list", json!({}), |r| Incoming::Places(r.map(|v| places_of(&v)).unwrap_or_default()));
        }
    }

    /// The dialog making or changing a forward: where it leads (a database connection chosen, or typed), and its port
    /// on this computer; Cancel (and Delete Forward, asked first, when changing one) at the left, Save Forward at the
    /// right.
    fn editor_ui(&mut self, ui: &mut Ui) {
        let Some(mut e) = self.editing.take() else { return };
        let Some(Ok(status)) = self.status.clone() else { return };
        let places = self.places.clone().unwrap_or_default();
        let saved = self.saved_settings(&status).unwrap_or_default();
        let taken: Vec<u16> = saved.forwards.iter().enumerate().filter(|(i, _)| Some(*i) != e.at).map(|(_, f)| f.local_port).collect();
        let mut open = true;
        let local = e.local.trim().parse::<u16>().ok().filter(|p| *p > 0);
        let remote = e.remote.trim().parse::<u16>().ok().filter(|p| *p > 0);
        let clash = local.is_some_and(|l| taken.contains(&l));
        let ready = local.is_some() && remote.is_some() && !clash && !e.forward.host.trim().is_empty() && !e.forward.name.trim().is_empty();
        let hint = if clash {
            Some("Another forward uses that port on this computer: choose another.")
        } else if !ready {
            Some("Give it a name, where it leads (a host and port) and its port on this computer to save it.")
        } else {
            None
        };
        let title = if e.at.is_some() { "Edit Port Forward" } else { "New Port Forward" };
        let answer = crate::layout::DialogForm::new(title, &[crate::widgets::Action::icon("Save Forward", "check", "success").enabled(ready)])
            .width(600.0)
            .danger(e.at.is_some().then(|| crate::widgets::Action::icon("Delete Forward", "trash", "danger")))
            .hint(hint)
            .show(ui, &mut open, |ui| {
                if !places.is_empty() {
                    let mut chosen = 0;
                    let mut options = vec![String::from("A database connection…")];
                    options.extend(places.iter().map(|(label, host, port)| format!("{label}: {host}:{port}")));
                    let shown: Vec<&str> = options.iter().map(String::as_str).collect();
                    if ui.combo("Leads to", &mut chosen, &shown).changed() && chosen > 0 {
                        let (label, host, port) = places[chosen - 1].clone();
                        if e.forward.name.is_empty() {
                            e.forward.name = label;
                        }
                        e.forward.host = host;
                        e.remote = port.to_string();
                        if e.local.is_empty() {
                            e.local = suggest_local(port, &taken).to_string();
                        }
                    }
                }
                crate::widgets::text_field(ui, "Name", &mut e.forward.name, "Orders database", false);
                crate::widgets::text_field(ui, "Host", &mut e.forward.host, "orders.db.internal", false);
                crate::widgets::text_field(ui, "Port", &mut e.remote, "5432", false);
                let hint = e.remote.parse::<u16>().map(|p| suggest_local(p, &taken).to_string()).unwrap_or_else(|_| String::from("15432"));
                crate::widgets::text_field(ui, "Port on this computer (127.0.0.1)", &mut e.local, &hint, false);
            });
        // Delete: the dialog closes, and it's asked first
        if answer.danger {
            self.removing = e.at.map(Removing::Forward);
            return;
        }
        if answer.pressed == Some(0)
            && let (Some(l), Some(r)) = (local, remote)
        {
            e.forward.local_port = l;
            e.forward.port = r;
            let mut kept = saved;
            e.forward.host = e.forward.host.trim().to_string();
            if e.forward.id.is_empty() {
                e.forward.id = uuid::Uuid::new_v4().to_string();
            }
            match e.at {
                Some(i) if i < kept.forwards.len() => kept.forwards[i] = e.forward.clone(),
                _ => kept.forwards.push(e.forward.clone()),
            }
            // (Sign-in edits not saved yet stay as typed)
            let mut draft = self.draft.clone().unwrap_or_default();
            draft.forwards = kept.forwards.clone();
            self.save(kept);
            self.draft = Some(draft);
            return;
        }
        if open && answer.stays_open() {
            self.editing = Some(e);
        }
    }
}

/// A list of strings as text.
fn list(value: &Value) -> String {
    let items: Vec<&str> = value.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if items.is_empty() { String::from("none") } else { items.join(", ") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use std::time::{Duration, Instant};

    #[test]
    fn forwards_are_offered_from_the_projects_database_connections() {
        let databases = json!({ "connections": [
            { "name": "Orders", "kind": "postgres", "environments": { "dev": { "host": "dev.db" }, "prod": { "host": "prod.db", "port": 6543 } } },
            { "name": "Local", "kind": "sqlite", "environments": { "*": { "file": "a.db" } } },
            { "name": "Legacy", "kind": "sqlserver", "environments": { "*": { "host": "sql.corp" } } },
        ] });
        assert_eq!(
            places_of(&databases),
            vec![(String::from("Orders (dev)"), String::from("dev.db"), 5432), (String::from("Orders (prod)"), String::from("prod.db"), 6543), (String::from("Legacy"), String::from("sql.corp"), 1433)]
        );
        assert_eq!(suggest_local(5432, &[]), 15432);
        assert_eq!(suggest_local(5432, &[15432]), 15433);
        assert_eq!(suggest_local(60000, &[]), 15000);
    }

    /// VPN is one of the project's screens, at its own route with its help.
    #[test]
    fn vpn_is_a_projects_screen_with_its_help() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        assert!(crate::shell::PROJECT_LINKS.iter().any(|(name, path, _)| *name == "VPN" && *path == "/vpn"));
        let mut shell = crate::shell::Shell::new(app, Arc::new(|| {}));
        shell.go("/vpn");
        assert_eq!(shell.native_page, Some(crate::shell::NativePage::Vpn));
        assert_eq!(shell.help_of().map(|h| h.0), Some("VPN Help"));
        assert!(crate::assets::page("d/help/vpn.md").is_some());
    }

    /// The header shows the VPN only while it's connected or on its way, said in its tooltip, and opens its page.
    #[test]
    fn the_header_shows_the_vpn_only_while_its_on() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(VpnPage::new(app, Arc::new(|| {}))));
        let clicked = std::rc::Rc::new(std::cell::Cell::new(false));
        let (drawn, seen) = (page.clone(), clicked.clone());
        let mut h = Harness::new(move |ui| {
            if drawn.borrow_mut().header_ui(ui) {
                seen.set(true);
            }
        });
        h.set_size(vec2(400.0, 100.0)).step();
        assert!(h.query(Role::Button, "VPN connected").is_none(), "off: nothing");
        for (state, label) in [("connecting", "VPN connecting"), ("code", "VPN waiting for a code"), ("connected", "VPN connected")] {
            page.borrow_mut().status = Some(Ok(json!({ "state": state })));
            h.step();
            h.get(Role::Button, label);
        }
        h.click(Role::Button, "VPN connected").step();
        assert!(clicked.get());
        page.borrow_mut().status = Some(Ok(json!({ "state": "off" })));
        h.step();
        assert!(h.query(Role::Button, "VPN connected").is_none());
    }

    /// A status that can't be read is said, and not asked for again at once: it was, forever, each answer asking
    /// again (an action that fails still reads the status after it).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_status_that_cant_be_read_isnt_asked_for_again_and_again() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let mut page = VpnPage::new(app, Arc::new(|| {}));
        // (A project as the page last saw it, no longer open: the services refuse to read its status)
        page.project = Some(String::from("/gone"));
        page.act("vpn_status", json!({}));
        let started = Instant::now();
        while page.note.is_none() {
            assert!(started.elapsed() < Duration::from_secs(60), "the refusal never came");
            page.receive();
            tokio::task::yield_now().await;
        }
        assert!(!page.busy, "not asked again");
        // An action refused reads the status after it
        page.note = None;
        page.inbox.lock().unwrap().push(Incoming::Status(page.project.clone(), Err(String::from("refused")), false));
        page.receive();
        assert!(page.busy, "the status read again after an action");
    }

    /// The password and code typed to connect were kept until a connection succeeded (a failed one left them), and
    /// kept when another project opened, whose Connect then sent them. Each is let go once sent, and when the project
    /// changes; a challenge's code is asked alone. On one thread, so no answer lands until the test waits.
    #[tokio::test]
    async fn the_password_and_code_typed_are_let_go_once_sent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(VpnPage::new(app.clone(), Arc::new(|| {}))));
        let settings = VpnSettings { username: String::from("pat"), ..Default::default() };
        let shown = |challenge: Value| json!({ "project": taskproxy::shell_view::open_project_path(&app), "state": "off", "profile": { "summary": "corp", "asksCode": null }, "challenge": challenge, "settings": settings });
        {
            let mut p = page.borrow_mut();
            p.project = taskproxy::shell_view::open_project_path(&app);
            (p.status, p.draft) = (Some(Ok(shown(Value::Null))), Some(settings.clone()));
            p.password = String::from("typed-password");
        }
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1100.0, 1400.0)).step();
        h.get(Role::TextInput, "Password");
        h.click(Role::Button, "Connect").step();
        assert!(page.borrow().password.is_empty(), "let go once sent");
        // A challenge: its code alone, the password not asked
        {
            let mut p = page.borrow_mut();
            (p.status, p.busy) = (Some(Ok(shown(json!("Enter your code")))), false);
            p.code = String::from("123456");
        }
        h.step();
        assert!(h.query(Role::TextInput, "Password").is_none(), "a challenge asks for its code alone");
        assert!(!h.get(Role::Button, "Connect").disabled, "ready with the code alone");
        h.click(Role::Button, "Connect").step();
        assert!(page.borrow().code.is_empty(), "a code is good for one try");
        // Another project opened: what was typed for this one goes
        {
            let mut p = page.borrow_mut();
            (p.password, p.code) = (String::from("typed-password"), String::from("654321"));
            p.project = Some(String::from("/projects/before"));
            p.load();
        }
        assert!(page.borrow().password.is_empty() && page.borrow().code.is_empty());
    }

    #[test]
    fn time_connected_reads_as_people_say_it() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-08T12:00:00Z").unwrap().with_timezone(&chrono::Utc);
        assert_eq!(connected_for("2026-12-08T11:59:30Z", now), "under a minute");
        assert_eq!(connected_for("2026-12-08T11:48:00Z", now), "12 min");
        assert_eq!(connected_for("2026-12-08T09:30:00Z", now), "2 h 30 min");
    }

    /// The page offers Import first; with a profile, the password is chosen from the project's secret variables (or
    /// asked each time), saved, and a forward is made from a database connection in its dialog, then deleted from it
    /// after asking.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_profile_is_imported_and_a_forward_made_from_choices() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(".taskproxy/databases.json"), json!({ "connections": [{ "id": "pg", "name": "Orders", "kind": "postgres", "environments": { "*": { "host": "orders.db.internal" } } }] }).to_string()).unwrap();
        let host = crate::host::TestHost::default();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), host.clone());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", Args::new(json!({ "id": id, "patch": { "fields": { "variables": ["vpnPassword|secret|"] } }, "screen": "test" })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(VpnPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| ui.scroll_area("page", f32::INFINITY, |ui| drawn.borrow_mut().ui(ui)));
        h.set_size(vec2(1100.0, 1200.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>, &VpnPage) -> bool| {
            let started = Instant::now();
            while !done(h, &page.borrow()) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        until(&mut h, "read", &|h, _| h.query(Role::Button, "Import Profile").is_some());
        h.click(Role::Button, "Import Profile");
        crate::ui::settle(&mut h);
        until(&mut h, "the dialog asked", &|_, _| host.asked.lock().unwrap().iter().any(|a| a.starts_with("pick file")));
        // (The test host's dialog is cancelled: the profile comes as if chosen)
        // (A certificate authority made for this test, which only signs nothing)
        let ca = "-----BEGIN CERTIFICATE-----\nMIIBYTCCAQigAwIBAgIULi0rMhijyFcpGVKB9nNrR+5MF+QwCgYIKoZIzj0EAwIw\nFjEUMBIGA1UEAwwLVGVzdCBWUE4gQ0EwIBcNMjYxMjA4MTcyMzI1WhgPMjEyNjEx\nMTQxNzIzMjVaMBYxFDASBgNVBAMMC1Rlc3QgVlBOIENBMFkwEwYHKoZIzj0CAQYI\nKoZIzj0DAQcDQgAE5ZrhgU/GR3TKYkpcLmBVeIg7wE92y+uS3hhQFgNYBcHe3LO8\n7KAqelgqKbBrEMsL4yLmF0RQzCCUtOUBlDfkAaMyMDAwHQYDVR0OBBYEFNDV24TO\nDwA3S976XiBfIxGMjkupMA8GA1UdEwEB/wQFMAMBAf8wCgYIKoZIzj0EAwIDRwAw\nRAIgFJsA0bsuQ4Zm3QaEdysnf4L0AX4zI9rvuMpTDhXlfJsCIG4tcO7+Du9Drp0A\nhGaRLlBg9y66KhPi7r6YPGft0/eu\n-----END CERTIFICATE-----\n";
        taskproxy::services::vpn::import_text(&app, "corp.ovpn", &format!("remote vpn.example.com 443\nproto udp\nauth-user-pass\n<ca>\n{ca}</ca>\n")).await.unwrap();
        page.borrow_mut().project = None;
        until(&mut h, "the profile", &|h, _| h.query(Role::Button, "Remove Profile").is_some());
        h.click(Role::ComboBox, "Password from");
        crate::ui::settle(&mut h);
        h.click(Role::ListBoxOption, "vpnPassword");
        crate::ui::settle(&mut h);
        h.focus(Role::TextInput, "Username");
        h.type_text("pat");
        h.step();
        h.click(Role::Button, "Save Sign In");
        crate::ui::settle(&mut h);
        until(&mut h, "saved", &|_, p| p.status.as_ref().and_then(|s| s.as_ref().ok()).is_some_and(|s| s["settings"]["password"] == "vpnPassword"));
        h.click(Role::Button, "Add Port Forward");
        crate::ui::settle(&mut h);
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        until(&mut h, "the connections", &|h, _| h.query(Role::ComboBox, "Leads to").is_some());
        h.click(Role::ComboBox, "Leads to");
        crate::ui::settle(&mut h);
        h.click(Role::ListBoxOption, "Orders: orders.db.internal:5432");
        crate::ui::settle(&mut h);
        assert_eq!(page.borrow().editing.as_ref().unwrap().local, "15432");
        h.click(Role::Button, "Save Forward");
        crate::ui::settle(&mut h);
        until(&mut h, "the forward saved", &|_, p| p.status.as_ref().and_then(|s| s.as_ref().ok()).is_some_and(|s| s["settings"]["forwards"][0]["localPort"] == 15432));
        assert_eq!(page.borrow().draft.as_ref().unwrap().forwards[0].host, "orders.db.internal");
        // Deleted from its Edit dialog, asked first
        until(&mut h, "listed", &|h, _| h.query(Role::Button, "Edit Orders").is_some());
        h.click(Role::Button, "Edit Orders");
        crate::ui::settle(&mut h);
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Delete Forward");
        crate::ui::settle(&mut h);
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        assert!(page.borrow().editing.is_none(), "the Edit dialog closed for the question");
        h.get(Role::AlertDialog, "Delete Port Forward");
        h.click(Role::Button, "Delete");
        crate::ui::settle(&mut h);
        until(&mut h, "the forward deleted", &|_, p| p.status.as_ref().and_then(|s| s.as_ref().ok()).is_some_and(|s| s["settings"]["forwards"].as_array().is_some_and(Vec::is_empty)));
    }

    /// Each remote screen makes its own: dropping it removes its event listener, while the app lives on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_vpnpage_stops_listening() {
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
        let shown = crate::vpn::VpnPage::new(app.clone(), wake);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, taskproxy::services::vpn::CHANGED, serde_json::json!({}));
        assert!(woken_now() > before, "heard while shown");
        drop(shown);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, taskproxy::services::vpn::CHANGED, serde_json::json!({}));
        assert_eq!(woken_now(), before, "not heard once dropped");
    }
}
