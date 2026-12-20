//! A project's Servers page (`/servers`): the servers saved in `.taskproxy/servers.json`, each a card with Edit and its
//! saved commands as buttons, run with ssh in Terminals (`server_run`), and adding, editing and deleting them (Delete
//! asked first) in a dialog of choices: hosts and users the project already names (its other servers, its database connections), the port
//! typed only when it isn't SSH's own, the key file picked from the project or this computer, and the commands as
//! rows of a name and a command.

use crate::pickers::{PathPicker, chip};
use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::servers::{SERVERS_FILE, Server, ServerAction, Servers};

enum Incoming {
    /// The servers read, with their file's hash, for the project asked in.
    Servers(String, Result<(Servers, String), String>),
    /// Saved (the file's new hash), in the project it was saved in.
    Saved(Option<String>, Result<String, String>),
    /// A command started, in this terminal.
    Started(String),
    /// A command refused until asked: the project it was asked in, the server's id, the action's name, and the
    /// protected environment.
    Protected(Option<String>, String, String, String),
    /// A command refused as the project isn't trusted: what to send again once it is (server, action, terminal,
    /// confirmed), and why.
    Refused((String, String, String, bool), String),
    /// The hosts the project's database connections are on.
    Hosts(Vec<String>),
    /// A key file chosen in the desktop's dialog.
    KeyFile(String),
}

/// A server as the dialog edits it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Editing {
    /// Which server it replaces; None for a new one.
    pub at: Option<usize>,
    /// The server as the dialog opened on it (None for a new one): it's found again by its id, or as it was, since
    /// the list may have changed meanwhile.
    pub was: Option<Server>,
    pub server: Server,
    /// A port other than SSH's own, as typed (only when `other_port`).
    pub port: String,
    pub other_port: bool,
    /// The commands, a row each.
    pub commands: Vec<ServerAction>,
    /// Why the last save failed, shown above the dialog's buttons.
    pub error: Option<String>,
}

impl Editing {
    /// The dialog on `server`, at `at` in the list (None: a new one).
    pub fn of(at: Option<usize>, server: &Server) -> Editing {
        Editing { at, was: at.map(|_| server.clone()), server: server.clone(), port: server.port.map(|p| p.to_string()).unwrap_or_default(), other_port: server.port.is_some_and(|p| p != 22), commands: server.actions.clone(), error: None }
    }

    /// The port typed, when one is: None when it's SSH's own; Err when it isn't a port.
    pub fn port(&self) -> Result<Option<u16>, ()> {
        let typed = self.port.trim();
        if !self.other_port || typed.is_empty() {
            return Ok(None);
        }
        typed.parse::<u16>().ok().filter(|p| *p > 0).map(Some).ok_or(())
    }

    /// `servers` with this one saved: in the place of the one it edits, wherever that is now, else added; a new one
    /// given an id first.
    pub fn saved_in(&self, servers: &Servers) -> Servers {
        let mut server = self.server();
        if server.id.is_empty() {
            server.id = id_for(&server.name, servers);
        }
        Servers { servers: crate::pickers::put(&servers.servers, edited_at(servers, self.was.as_ref()), server) }
    }

    /// The server saved: trimmed, its commands those with a command (a command without a name named by it).
    pub fn server(&self) -> Server {
        let mut server = self.server.clone();
        server.port = self.port().ok().flatten();
        server.host = server.host.trim().to_string();
        server.user = server.user.trim().to_string();
        server.key = server.key.trim().to_string();
        server.actions = self
            .commands
            .iter()
            .filter(|a| !a.command.trim().is_empty())
            .map(|a| ServerAction { name: if a.name.trim().is_empty() { a.command.trim().to_string() } else { a.name.trim().to_string() }, command: a.command.trim().to_string() })
            .collect();
        server
    }

    /// A name two of its commands would be saved with: a command is found by its name, so the second's button would
    /// run the first (2026-12-09).
    pub fn repeated_name(&self) -> Option<String> {
        let actions = self.server().actions;
        actions.iter().enumerate().find(|(i, a)| actions[..*i].iter().any(|b| b.name == a.name)).map(|(_, a)| a.name.clone())
    }
}

/// Where `was` (a server an Edit dialog opened on) is in `servers` now.
fn edited_at(servers: &Servers, was: Option<&Server>) -> Option<usize> {
    crate::pickers::edited_at(&servers.servers, was, |s| s.id.as_str())
}

/// What the dialog offers: hosts and users the project names, and a key file picker.
struct Form {
    key: PathPicker,
    /// The database connections' hosts, once read.
    db_hosts: Option<Vec<String>>,
}

/// The hosts offered for a server: the project's other servers' and its database connections', each once.
pub fn hosts_offered(servers: &Servers, db_hosts: &[String], except: Option<usize>) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    let others = servers.servers.iter().enumerate().filter(|(i, _)| Some(*i) != except).map(|(_, s)| s.host.clone());
    for host in others.chain(db_hosts.iter().cloned()) {
        let host = host.trim().to_string();
        if !host.is_empty() && !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    hosts
}

/// The users the project's other servers sign in as, each once.
pub fn users_offered(servers: &Servers, except: Option<usize>) -> Vec<String> {
    let mut users: Vec<String> = Vec::new();
    for (i, s) in servers.servers.iter().enumerate() {
        let user = s.user.trim().to_string();
        if Some(i) != except && !user.is_empty() && !users.contains(&user) {
            users.push(user);
        }
    }
    users
}

/// A path as a key file is written: from `~` when it's in `home`.
pub fn key_path(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(inside) => format!("~/{}", inside.to_string_lossy().replace('\\', "/")),
        None => path.to_string_lossy().replace('\\', "/"),
    }
}

pub struct ServersPage {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    project: Option<String>,
    pub servers: Option<Result<Servers, String>>,
    /// The server edited in the dialog.
    pub editing: Option<Editing>,
    /// The servers file's saves, against the copy read (`save_conflict`): a save refused as the file changed since is
    /// kept, and shown (in the dialog while it's open), until Reload or Save Anyway.
    saves: crate::save_conflict::Saves<Servers>,
    form: Option<Form>,
    /// The server asked to be deleted, as its dialog had it (found again by its id).
    confirm_delete: Option<Server>,
    pub note: Option<(String, &'static str)>,
    /// The question asked when the project isn't trusted to run its servers' commands.
    trust: crate::trust::TrustAsk<(String, String, String, bool)>,
    /// A command started, for the shell to show in Terminals.
    pub started: Option<String>,
    /// A command waiting for the protected environment's question: the server's id and the action's name.
    pub confirm: crate::protect::Confirm<(String, String)>,
}

/// An id for a new server named `name`, not one the project has.
fn id_for(name: &str, servers: &Servers) -> String {
    crate::pickers::unique_id(name, "server", |id| servers.servers.iter().any(|s| s.id == id))
}

/// Where a server is, as people write it: `user@host:port`.
pub fn address(server: &Server) -> String {
    let user = if server.user.is_empty() { String::new() } else { format!("{}@", server.user) };
    let port = server.port.map(|p| format!(":{p}")).unwrap_or_default();
    format!("{user}{}{port}", server.host)
}

impl ServersPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> ServersPage {
        ServersPage { app, wake, inbox: Arc::default(), project: None, servers: None, editing: None, saves: crate::save_conflict::Saves::default(), form: None, confirm_delete: None, note: None, trust: crate::trust::TrustAsk::default(), started: None, confirm: crate::protect::Confirm::default() }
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

    fn load(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project == self.project {
            return;
        }
        self.project = project.clone();
        self.servers = None;
        self.editing = None;
        self.form = None;
        // (A Delete asked about in the project before is that one's: Yes here would delete this one's like it. So is a
        // command waiting on its protected environment's question: Yes here ran this project's command of that name,
        // confirmed, without asking about this project's environment)
        self.confirm_delete = None;
        self.confirm = crate::protect::Confirm::default();
        // (Its alert was the project before's: alerts stay with the project they're for)
        self.note = None;
        self.saves.reset();
        self.read();
    }

    /// Reads the open project's servers, with their file's hash.
    fn read(&self) {
        if let Some(project) = self.project.clone() {
            self.call("servers_list", json!({}), move |r| {
                Incoming::Servers(
                    project,
                    r.and_then(|v| {
                        let hash = v["hash"].as_str().unwrap_or(crate::save_conflict::NO_FILE).to_string();
                        serde_json::from_value(v).map(|servers| (servers, hash)).map_err(|e| e.to_string())
                    }),
                )
            });
        }
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Servers(project, result) => {
                    // (While a save is on its way, or refused, what's listed stays as it was read: an answer landing
                    // meanwhile may be older than the save, and the conflict keeps the read it was made from)
                    if self.project.as_deref() == Some(project.as_str()) && !self.saves.saving() && self.saves.conflict.is_none() {
                        if let Ok((_, hash)) = &result {
                            self.saves.read(hash);
                        }
                        self.servers = Some(result.map(|(servers, _)| servers));
                    }
                }
                Incoming::Saved(project, _) if project != self.project => {}
                Incoming::Saved(_, result) => match self.saves.answered(result) {
                    crate::save_conflict::Answered::Saved(Some(next)) => self.send_save(next),
                    crate::save_conflict::Answered::Saved(None) => {
                        self.editing = None;
                        self.form = None;
                        self.note = Some((String::from("Servers saved."), "success"));
                        self.read();
                    }
                    // (Said in the dialog while it's open, with Reload and Save Anyway; else by the page's note)
                    crate::save_conflict::Answered::Conflict => self.note = None,
                    // (Said in the dialog, by Save Server, while it's open; what the file holds shown again)
                    crate::save_conflict::Answered::Failed(err) => {
                        match self.editing.as_mut() {
                            Some(e) => e.error = Some(format!("The server couldn't be saved: {err}")),
                            None => self.note = Some((format!("The servers couldn't be saved: {err}"), "danger")),
                        }
                        self.read();
                    }
                },
                Incoming::Started(terminal) => self.started = Some(terminal),
                // (Asked in another project: its question isn't this one's)
                Incoming::Protected(project, ..) if project != self.project => {}
                Incoming::Protected(_, server, action, env) => {
                    // (A command that looks like it deletes data asks for the environment's name typed)
                    let command = self.servers.as_ref().and_then(|s| s.as_ref().ok()).and_then(|s| s.servers.iter().find(|x| x.id == server)).and_then(|s| s.actions.iter().find(|a| a.name == action)).map(|a| a.command.clone()).unwrap_or_default();
                    self.confirm.ask((server, action), env, crate::protect::deletes_data(&command));
                }
                Incoming::Refused(asked, err) => {
                    if !self.trust.ask_if_refused(&self.app, &err, asked.clone()) {
                        self.note = Some((format!("{} couldn't start: {err}", asked.2), "danger"));
                    }
                }
                Incoming::Hosts(hosts) => {
                    if let Some(form) = self.form.as_mut() {
                        form.db_hosts = Some(hosts);
                    }
                }
                Incoming::KeyFile(path) => {
                    if let Some(e) = self.editing.as_mut() {
                        e.server.key = path;
                    }
                }
            }
        }
    }

    /// Saves `servers` against the file as read: one at a time, a refusal kept as the conflict. (What's listed
    /// stays the file's, read again once saved: the dialog places its server in it, so a change shown before it's
    /// saved would be placed twice)
    fn save(&mut self, servers: Servers) {
        if let Some(next) = self.saves.save(servers) {
            self.send_save(next);
        }
    }

    /// Sends a save: the servers, the hash of the file they were made from, and whether to write over a newer one.
    fn send_save(&self, (servers, base, force): (Servers, String, bool)) {
        let project = self.project.clone();
        self.call("servers_save", json!({ "servers": servers, "base": base, "force": force }), move |r| Incoming::Saved(project, r.map(|v| v.as_str().unwrap_or_default().to_string())));
    }

    /// A save refused as the servers file changed since it was read, by the page's note while no dialog is open:
    /// Reload reads the file again, Save Anyway writes the change over it.
    fn conflict_ui(&mut self, ui: &mut Ui) {
        if self.editing.is_some() {
            return;
        }
        match self.saves.ui(ui, SERVERS_FILE) {
            Some(crate::save_conflict::Choice::Reload) => self.read(),
            Some(crate::save_conflict::Choice::SaveAnyway) => {
                if let Some(next) = self.saves.save_anyway() {
                    self.send_save(next);
                }
            }
            None => {}
        }
    }

    fn run(&self, server: &Server, action: &ServerAction) {
        let terminal = taskproxy::services::servers::terminal_of(server, action);
        self.send(server.id.clone(), action.name.clone(), terminal, false);
    }

    fn send(&self, server: String, action: String, terminal: String, confirmed: bool) {
        let (asked, project) = ((server.clone(), action.clone()), self.project.clone());
        let again = (server.clone(), action.clone(), terminal.clone(), confirmed);
        self.call("server_run", json!({ "server": server, "action": action, "confirmed": confirmed }), move |r| match r {
            Ok(_) => Incoming::Started(terminal),
            Err(err) => match crate::protect::refused_env(&err) {
                Some(env) => Incoming::Protected(project, asked.0, asked.1, env),
                None => Incoming::Refused(again, err),
            },
        });
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load();
        self.receive();
        let wake = self.wake.clone();
        if let Some((server, action, terminal, confirmed)) = self.trust.ui(ui, &self.app, &wake) {
            self.send(server, action, terminal, confirmed);
        }
        if let Some((server, action)) = self.confirm.ui(ui, "run this on the server") {
            let found = self.servers.as_ref().and_then(|s| s.as_ref().ok()).and_then(|s| s.servers.iter().find(|x| x.id == server).cloned());
            if let Some(found) = found
                && let Some(a) = found.actions.iter().find(|a| a.name == action)
            {
                let terminal = taskproxy::services::servers::terminal_of(&found, a);
                self.send(server, action, terminal, true);
            }
        }
        let servers = match &self.servers {
            Some(Ok(servers)) if self.project.is_some() => Some(servers.clone()),
            _ => None,
        };
        let actions = if servers.is_some() { vec![crate::widgets::Action::icon("Add Server", "plus", "success")] } else { Vec::new() };
        let pressed = crate::layout::screen_header(ui, "Servers", Some("The servers the project works on, each with the commands you run there often, run with ssh in Terminals."), &actions);
        if pressed.first().is_some_and(|p| p.clicked()) {
            self.open_editor(None, &Server::default());
        }
        if self.project.is_none() {
            ui.wrapped_label("Open a project to see its servers.");
            return;
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        self.conflict_ui(ui);
        let servers = match (&self.servers, servers) {
            (_, Some(servers)) => servers,
            (Some(Err(err)), _) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            _ => {
                ui.weak("Reading the project's servers…");
                return;
            }
        };
        self.editor_ui(ui, &servers);
        self.delete_ui(ui, &servers);
        if servers.servers.is_empty() {
            let what = format!("Save the servers you work on, each with the commands you run there often: restarting a service, clearing a cache, checking disk space. Each command is then a button, run with ssh in Terminals, where its output is kept. They're saved in {SERVERS_FILE}, so everyone working on the project has them.");
            if crate::layout::empty_state(ui, "No servers yet", &what, Some(crate::widgets::Action::icon("Add Server", "plus", "success"))) {
                self.open_editor(None, &Server::default());
            }
            return;
        }
        let mut edit = None;
        let mut run = None;
        crate::layout::page_scroll_area(ui, "servers", |ui| {
            for (at, server) in servers.servers.iter().enumerate() {
                if at > 0 {
                    ui.add_space(crate::layout::ROW_GAP);
                }
                ui.push_id(("server", &server.id), |ui| {
                    crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, None, |ui| {
                        crate::widgets::strong(ui, &server.name);
                        ui.weak(&address(server));
                        if server.actions.is_empty() {
                            ui.small("No commands yet: add them with Edit.");
                        }
                        // Edit, then its commands, each run with a click
                        let mut actions = vec![crate::widgets::Action::icon("Edit", "pencil", "secondary")];
                        actions.extend(server.actions.iter().map(|a| crate::widgets::Action::icon(&a.name, "terminal", "primary")));
                        let (_, pressed) = crate::widgets::action_row(ui, |_| {}, &actions);
                        ui.access(&pressed[0], fabric_ui::Role::Button, &format!("Edit {}", server.name));
                        if pressed[0].clicked() {
                            edit = Some(at);
                        }
                        for (i, (r, action)) in pressed[1..].iter().zip(&server.actions).enumerate() {
                            ui.tooltip(r, &action.command);
                            if r.clicked() {
                                run = Some((at, i));
                            }
                        }
                    });
                });
            }
        });
        if let Some(at) = edit {
            self.open_editor(Some(at), &servers.servers[at]);
        }
        if let Some((at, i)) = run {
            self.run(&servers.servers[at], &servers.servers[at].actions[i]);
        }
    }

    /// Opens the dialog on `server` (at `at`; None for a new one), asking for the hosts the project's database
    /// connections are on.
    fn open_editor(&mut self, at: Option<usize>, server: &Server) {
        self.editing = Some(Editing::of(at, server));
        self.form = Some(Form { key: PathPicker::new(self.app.clone(), self.wake.clone()).files_only().with_ignored(), db_hosts: None });
        self.call("databases_list", json!({}), |r| {
            let listed = r.unwrap_or(Value::Null);
            let mut hosts: Vec<String> = Vec::new();
            for c in listed["connections"].as_array().into_iter().flatten() {
                for place in c["environments"].as_object().into_iter().flat_map(|m| m.values()) {
                    if let Some(host) = place["host"].as_str().map(str::trim).filter(|h| !h.is_empty() && !hosts.iter().any(|x| x == h)) {
                        hosts.push(host.to_string());
                    }
                }
            }
            Incoming::Hosts(hosts)
        });
    }

    /// Asks for a key file in the desktop's own dialog (any file: keys rarely have an extension).
    fn pick_key(&self) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        crate::ui::spawn_command(app.turns(), false, async move {
            let home = taskproxy::os::of(&app).home();
            // (Opening in ~/.ssh, where keys are kept)
            let start = home.as_ref().map(|h| h.join(".ssh"));
            if let Some(path) = app.host().pick_file_from(String::from("Choose a key file"), (String::from("Key file"), Vec::new()), start).await {
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Incoming::KeyFile(key_path(&path, home.as_deref())));
                }
                wake();
            }
        });
    }

    /// The dialog, while a server is added or edited: its name, where it is, how it signs in, and its commands, which
    /// scroll; Cancel (and Delete Server, asked first, when editing) at the left and Save Server at the right.
    fn editor_ui(&mut self, ui: &mut Ui, servers: &Servers) {
        let Some(mut e) = self.editing.take() else { return };
        let mut form = self.form.take().unwrap_or_else(|| Form { key: PathPicker::new(self.app.clone(), self.wake.clone()).files_only().with_ignored(), db_hosts: None });
        let hosts = hosts_offered(servers, form.db_hosts.as_deref().unwrap_or_default(), edited_at(servers, e.was.as_ref()));
        let users = users_offered(servers, edited_at(servers, e.was.as_ref()));
        let remote = crate::remote_screens::is_remote();
        let (mut open, mut pick) = (true, false);
        let port = e.port();
        let ready = !e.server.name.trim().is_empty() && !e.server.host.trim().is_empty() && port.is_ok();
        // (A save refused as the file changed since it was read: said here, with Reload and Save Anyway)
        let conflict = self.saves.conflict.is_some();
        let error = if conflict { Some(crate::save_conflict::conflict_text(SERVERS_FILE)) } else { e.error.clone() };
        let title = if e.at.is_some() { "Edit Server" } else { "Add Server" };
        let ready = ready && !self.saves.saving();
        let actions = if conflict {
            vec![crate::widgets::Action::icon("Reload", "refresh", "secondary"), crate::widgets::Action::icon("Save Anyway", "save", "danger").enabled(ready)]
        } else {
            vec![crate::widgets::Action::icon("Save Server", "check", "success").enabled(ready)]
        };
        let answer = crate::layout::DialogForm::new(title, &actions)
            .width(720.0)
            .danger(e.at.is_some().then(|| crate::widgets::Action::icon("Delete Server", "trash", "danger")))
            .hint((!ready).then_some("Give it a name and a host to save it."))
            .alert(error.as_deref().map(|err| (err, if conflict { "warning" } else { "danger" })))
            .show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Name", &mut e.server.name, "Web 1", false);
                crate::layout::section(ui, "Where it is", None, |_| {});
                if !hosts.is_empty() {
                    crate::pickers::choose(ui, "A host the project knows", "Another host", &hosts, &mut e.server.host);
                }
                crate::widgets::text_field(ui, "Host", &mut e.server.host, "web1.example.com", false);
                if !users.is_empty() {
                    crate::pickers::choose(ui, "A user the project's servers use", "Your SSH settings'", &users, &mut e.server.user);
                }
                crate::widgets::text_field(ui, "User", &mut e.server.user, "Your SSH settings'", false);
                let mut which = usize::from(e.other_port);
                ui.horizontal_wrapped(|ui| {
                    crate::widgets::row_label(ui, "Port");
                    if ui.segmented(&mut which, &["SSH's own (22, or your SSH settings')", "Another port"]).changed() {
                        e.other_port = which == 1;
                    }
                });
                if e.other_port {
                    crate::widgets::text_field(ui, "Port number", &mut e.port, "2222", false);
                    if port.is_err() {
                        crate::widgets::alert(ui, "The port is a number from 1 to 65535.", "warning", false);
                    }
                }
                crate::layout::section(ui, "Key file", None, |_| {});
                if e.server.key.trim().is_empty() {
                    ui.small("None chosen: your SSH agent or settings sign in.");
                } else if chip(ui, "key", e.server.key.trim()) {
                    e.server.key.clear();
                }
                // (A desktop's own dialog reaches ~/.ssh, which the project's picker can't; never on a remote screen)
                if !remote && crate::widgets::icon_button(ui, "folder-open", "Choose a Key File on This Computer", "secondary").clicked() {
                    pick = true;
                }
                ui.small("Or one kept in the project:");
                if let Some(picked) = form.key.ui(ui, "Find a key file in the project", std::slice::from_ref(&e.server.key)) {
                    e.server.key = picked.path;
                }
                crate::widgets::text_field(ui, "Key file path", &mut e.server.key, "~/.ssh/id_ed25519", false);
                ui.small("{VARIABLES} in the key file's path are filled from the project's values.");
                crate::layout::section(ui, "Commands", Some("Each is a button on the page, run by the server's shell as written."), |_| {});
                let mut removed = None;
                for (i, action) in e.commands.iter_mut().enumerate() {
                    ui.push_id(("command", i), |ui| {
                        ui.horizontal(|ui| {
                            let w = (ui.available_width() - 40.0).max(120.0);
                            ui.vertical_sized(w, |ui| {
                                crate::widgets::text_field(ui, &format!("Name of command {}", i + 1), &mut action.name, "Disk space", false);
                                crate::widgets::text_field(ui, &format!("Command {}", i + 1), &mut action.command, "df -h", false);
                            });
                            if crate::widgets::icon_only_button(ui, "trash", &format!("Remove command {}", i + 1), "secondary").clicked() {
                                removed = Some(i);
                            }
                        });
                    });
                    ui.add_space(crate::layout::ROW_GAP);
                }
                if let Some(i) = removed {
                    e.commands.remove(i);
                }
                if crate::widgets::icon_button(ui, "plus", "Add Command", "secondary").clicked() {
                    e.commands.push(ServerAction::default());
                }
            });
        if pick {
            self.pick_key();
        }
        if answer.alert_closed {
            e.error = None;
        }
        // Delete: the dialog closes, and it's asked first
        if answer.danger {
            self.confirm_delete = e.was.clone();
            self.form = None;
            return;
        }
        // Reload, asked first: the dialog closes and the file's servers are read again, this change lost
        if conflict && answer.pressed == Some(0) {
            self.saves.ask_reload();
        }
        if self.saves.reload_question(ui, SERVERS_FILE) {
            (self.editing, self.form) = (None, None);
            self.read();
            return;
        }
        let anyway = conflict && answer.pressed == Some(1);
        if (anyway || (!conflict && answer.pressed == Some(0))) && ready {
            match e.repeated_name() {
                Some(name) => e.error = Some(format!("Two commands are named {name}: give each a name of its own.")),
                None => {
                    let next = e.saved_in(servers);
                    e.error = None;
                    if anyway {
                        // (The dialog's change as it is now, over the file as it is now)
                        if let Some(next) = self.saves.save_anyway_with(next) {
                            self.send_save(next);
                        }
                    } else {
                        self.save(next);
                    }
                }
            }
        }
        if open && answer.stays_open() {
            self.editing = Some(e);
            self.form = Some(form);
        } else {
            self.form = None;
        }
    }

    /// Asks before deleting the server asked to be.
    fn delete_ui(&mut self, ui: &mut Ui, servers: &Servers) {
        let Some(was) = self.confirm_delete.clone() else { return };
        let at = edited_at(servers, Some(&was));
        let mut open = true;
        let name = at.map_or(was.name, |at| servers.servers[at].name.clone());
        if let Some(yes) = ui.confirm_dialog(&mut open, "Delete Server", &format!("Delete {name} and its commands from the project's servers? Nothing on the server changes."), "Delete", "Cancel") {
            if yes {
                // (Gone meanwhile: nothing to delete)
                if let Some(at) = at {
                    let mut next = servers.clone();
                    next.servers.remove(at);
                    self.save(next);
                }
            }
            self.confirm_delete = None;
        } else if !open {
            self.confirm_delete = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use std::time::{Duration, Instant};

    /// A Delete asked about in one project stayed asked once another opened, and Yes deleted that one's server with
    /// the same id.
    #[test]
    fn a_delete_asked_about_in_another_project_is_not_asked_here() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = ServersPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/projects/before"));
        page.confirm_delete = Some(Server { id: String::from("db"), ..Default::default() });
        page.load();
        assert!(page.confirm_delete.is_none());
    }

    /// A command waiting on one project's protected environment was asked again in the next project opened, and its
    /// Yes ran that project's command of the same server and name, confirmed, never asking about its own environment;
    /// a refusal answered for the project before raised the question in the next too.
    #[test]
    fn a_command_question_from_another_project_is_not_asked_here() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = ServersPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/projects/before"));
        page.confirm.ask((String::from("web"), String::from("Restart")), String::from("prod"), false);
        page.load();
        assert!(page.confirm.pending.is_none(), "asked in the project before");
        page.inbox.lock().unwrap().push(Incoming::Protected(Some(String::from("/projects/before")), String::from("web"), String::from("Restart"), String::from("prod")));
        page.receive();
        assert!(page.confirm.pending.is_none(), "refused in the project before");
        page.inbox.lock().unwrap().push(Incoming::Protected(None, String::from("web"), String::from("Restart"), String::from("prod")));
        page.receive();
        assert!(page.confirm.pending.is_some(), "refused here: asked");
    }

    /// A server edited replaces itself even when the list changed while its dialog was open, never the server now at
    /// the place it had then; Delete finds it the same way.
    #[test]
    fn an_edited_server_replaces_itself_though_the_list_changed_meanwhile() {
        let named = |id: &str, name: &str| Server { id: id.into(), name: name.into(), host: format!("{id}.example.com"), ..Default::default() };
        let was = named("db", "Database");
        let mut e = Editing::of(Some(0), &was);
        e.server.name = String::from("Postgres");
        // A pull put "web" first since
        let now = Servers { servers: vec![named("web", "Web"), was.clone()] };
        assert_eq!(e.saved_in(&now).servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Web", "Postgres"]);
        assert_eq!(edited_at(&now, Some(&was)), Some(1));
        assert_eq!(e.saved_in(&Servers { servers: vec![named("web", "Web")] }).servers.len(), 2, "removed meanwhile: kept as a new one");
    }

    #[test]
    fn servers_are_named_and_offer_what_the_project_knows() {
        let servers = Servers { servers: vec![Server { id: String::from("web-1"), host: String::from("web1"), user: String::from("deploy"), ..Default::default() }, Server { id: String::from("db"), host: String::from("db1"), ..Default::default() }] };
        assert_eq!(id_for("Web 1", &servers), "web-1-2");
        assert_eq!(id_for("  ", &servers), "server");
        let s = Server { host: String::from("web1"), user: String::from("deploy"), port: Some(2222), ..Default::default() };
        assert_eq!(address(&s), "deploy@web1:2222");
        assert_eq!(address(&Server { host: String::from("web1"), ..Default::default() }), "web1");
        assert_eq!(hosts_offered(&servers, &[String::from("db1"), String::from("pg.example.com")], Some(0)), ["db1", "pg.example.com"], "its own host left out, each once");
        assert_eq!(users_offered(&servers, None), ["deploy"]);
        let home = std::path::Path::new("/home/me");
        assert_eq!(key_path(&home.join(".ssh/id_ed25519"), Some(home)), "~/.ssh/id_ed25519");
        assert_eq!(key_path(std::path::Path::new("/keys/web.pem"), Some(home)), "/keys/web.pem");
        // A command with no name is named by itself; an empty row is left out; SSH's own port saves none
        let e = Editing { server: Server { name: String::from("Web"), host: String::from(" web1 "), ..Default::default() }, port: String::from("2222"), other_port: false, commands: vec![ServerAction { name: String::new(), command: String::from("uptime") }, ServerAction::default()], at: None, was: None, error: None };
        let saved = e.server();
        assert_eq!((saved.host.as_str(), saved.port, saved.actions.len(), saved.actions[0].name.as_str()), ("web1", None, 1, "uptime"));
        assert_eq!(Editing { other_port: true, port: String::from("70000"), ..e }.port(), Err(()));
    }

    /// A server saved after the servers file changed on disk (a pull) is refused, its dialog staying open with the
    /// conflict and the file left as it is; Reload (asked first) closes it and reads the file, and Save Anyway writes
    /// the dialog's server over the file.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_saved_over_a_file_changed_since_is_a_conflict_in_its_dialog() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(SERVERS_FILE), r#"{ "servers": [] }"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(ServersPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1200.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>, &ServersPage) -> bool| {
            let started = Instant::now();
            while !done(h, &page.borrow()) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        until(&mut h, "read", &|_, p| p.servers.is_some());
        let theirs = r#"{ "servers": [{ "id": "db1", "name": "Db", "host": "db1" }] }"#;
        let add = |page: &std::rc::Rc<std::cell::RefCell<ServersPage>>| page.borrow_mut().editing = Some(Editing { server: Server { name: String::from("Web"), host: String::from("web1"), ..Default::default() }, port: String::new(), other_port: false, commands: Vec::new(), at: None, was: None, error: None });
        std::fs::write(root.join(SERVERS_FILE), theirs).unwrap();
        add(&page);
        crate::ui::settle(&mut h);
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Save Server");
        until(&mut h, "the conflict", &|h, _| h.query(Role::Button, "Save Anyway").is_some());
        h.get(Role::Dialog, "Add Server");
        assert_eq!(std::fs::read_to_string(root.join(SERVERS_FILE)).unwrap(), theirs, "nothing written over it");
        h.click(Role::Button, "Reload");
        crate::ui::settle(&mut h);
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Discard My Change");
        until(&mut h, "read again", &|_, p| p.editing.is_none() && p.servers.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.servers.iter().map(|s| s.name.as_str()).eq(["Db"]))));
        std::fs::write(root.join(SERVERS_FILE), r#"{ "servers": [] }"#).unwrap();
        add(&page);
        crate::ui::settle(&mut h);
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Save Server");
        until(&mut h, "the conflict again", &|h, _| h.query(Role::Button, "Save Anyway").is_some());
        h.click(Role::Button, "Save Anyway");
        until(&mut h, "saved anyway", &|_, p| p.editing.is_none());
        let saved: Servers = serde_json::from_str(&std::fs::read_to_string(root.join(SERVERS_FILE)).unwrap()).unwrap();
        assert_eq!(saved.servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Db", "Web"]);
    }

    /// Save Server refuses two commands of one name, saying so in the dialog, since a command is found by its name and
    /// the second's button ran the first (2026-12-09); a command named by itself counts by that name.
    #[tokio::test(flavor = "multi_thread")]
    async fn two_commands_of_one_name_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(ServersPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1200.0)).step();
        crate::ui::settle(&mut h);
        let commands = vec![ServerAction { name: String::from("df -h"), command: String::from("df -h /") }, ServerAction { name: String::new(), command: String::from("df -h") }];
        page.borrow_mut().editing = Some(Editing { server: Server { name: String::from("Web"), host: String::from("web1"), ..Default::default() }, port: String::new(), other_port: false, commands, at: None, was: None, error: None });
        crate::ui::settle(&mut h);
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Save Server");
        crate::ui::settle(&mut h);
        assert_eq!(page.borrow().editing.as_ref().and_then(|e| e.error.clone()), Some(String::from("Two commands are named df -h: give each a name of its own.")));
        assert!(!root.join(SERVERS_FILE).exists(), "nothing saved");
        // Named apart: saved
        page.borrow_mut().editing.as_mut().unwrap().commands[1].name = String::from("Disk");
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Save Server");
        crate::ui::settle(&mut h);
        assert!(page.borrow().editing.is_none() && root.join(SERVERS_FILE).exists());
    }

    /// A server is added in its dialog, its host chosen from those the project already names (a database
    /// connection's) and its commands as rows, saved with the project, a command clicked runs in a trusted project, and
    /// it's deleted from its Edit dialog after asking.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_is_added_and_its_command_run_from_a_button() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(".taskproxy/databases.json"), r#"{ "connections": [{ "id": "orders", "name": "Orders", "kind": "postgres", "environments": { "*": { "host": "web1.example.com", "database": "orders" } } }] }"#).unwrap();
        let host = crate::host::TestHost::default();
        let asked = host.asked.clone();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), host);
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        let played = taskproxy::shell_view::testing::play_computer(&app);
        played.set_home(dir.path().join("home"));
        std::fs::create_dir_all(dir.path().join("home/.ssh")).unwrap();
        let pwsh = crate::testing::play_pwsh_on(&played, |_, _| 0);
        let page = std::rc::Rc::new(std::cell::RefCell::new(ServersPage::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1000.0, 1200.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&ServersPage) -> bool| {
            let started = Instant::now();
            while !done(&page.borrow()) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        until(&mut h, "read", &|p| p.servers.is_some());
        h.click(Role::Button, "Add Server");
        crate::ui::settle(&mut h);
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        h.focus(Role::TextInput, "Name");
        h.type_text("Web 1");
        h.step();
        until(&mut h, "the hosts the project knows", &|p| p.form.as_ref().is_some_and(|f| f.db_hosts.is_some()));
        h.click(Role::ComboBox, "A host the project knows");
        crate::ui::settle(&mut h);
        h.click(Role::ListBoxOption, "web1.example.com");
        crate::ui::settle(&mut h);
        h.focus(Role::TextInput, "User");
        h.type_text("deploy");
        h.click(Role::RadioButton, "Another port");
        crate::ui::settle(&mut h);
        h.focus(Role::TextInput, "Port number");
        h.type_text("2222");
        h.step();
        h.click(Role::Button, "Choose a Key File on This Computer");
        crate::ui::settle(&mut h);
        let started = Instant::now();
        while !asked.lock().unwrap().iter().any(|a| a == "pick file Choose a key file") {
            assert!(started.elapsed() < Duration::from_secs(60), "the desktop's dialog asked");
            crate::ui::settle(&mut h);
        }
        let ssh = format!("pick file in {}", dir.path().join("home/.ssh").display());
        assert!(asked.lock().unwrap().contains(&ssh), "opened in ~/.ssh: {:?}", asked.lock().unwrap());
        h.click(Role::Button, "Add Command");
        crate::ui::settle(&mut h);
        h.focus(Role::TextInput, "Name of command 1");
        h.type_text("Disk");
        h.focus(Role::TextInput, "Command 1");
        h.type_text("df -h /");
        h.step();
        h.click(Role::Button, "Add Command");
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Remove command 2");
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Save Server");
        crate::ui::settle(&mut h);
        until(&mut h, "saved", &|p| p.editing.is_none() && p.servers.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.servers.len() == 1)));
        let saved = std::fs::read_to_string(root.join(SERVERS_FILE)).unwrap();
        assert!(saved.contains("\"host\": \"web1.example.com\"") && saved.contains("\"command\": \"df -h /\""), "{saved}");
        // Not trusted yet: asked to trust it (2026-12-12: only a note said to), and once trusted, ssh runs in
        // Terminals with the command as written
        h.click(Role::Button, "Disk");
        crate::ui::settle(&mut h);
        until(&mut h, "asked", &|p| p.trust.asking());
        h.click(Role::Button, "Trust Project");
        crate::ui::settle(&mut h);
        until(&mut h, "started", &|p| p.started.is_some());
        assert!(taskproxy::shell_view::open_project_trusted(&app));
        assert_eq!(page.borrow().started.as_deref(), Some("Web 1: Disk"));
        let started = Instant::now();
        let ran = || pwsh.lock().unwrap().iter().map(|r| r.script.clone()).collect::<Vec<_>>();
        while !ran().iter().any(|s| s.contains("& ssh -o ConnectTimeout=15 -t -p 2222 -- 'deploy@web1.example.com' 'df -h /'")) {
            assert!(started.elapsed() < Duration::from_secs(60), "{:?}", ran());
            crate::ui::settle(&mut h);
        }
        // (Its run ended before the next, which would otherwise be refused as already running)
        let started = Instant::now();
        loop {
            let runs = taskproxy::commands::from_window(&app, "taskproxy", "get_runs", Args::new(json!({})).unwrap()).await.unwrap();
            if !runs.as_array().into_iter().flatten().any(|r| r["status"] == "Running") {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "the run never ended: {runs}");
            tokio::task::yield_now().await;
        }
        // In a protected environment: asked first, naming it, and run once confirmed
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        let protect = json!({ "id": id, "patch": { "set": { "_environments": [{ "name": "prod", "protected": true }] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", Args::new(protect).unwrap()).await.unwrap();
        page.borrow_mut().started = None;
        let before = ran().len();
        h.click(Role::Button, "Disk");
        crate::ui::settle(&mut h);
        until(&mut h, "asked", &|p| p.confirm.pending.is_some());
        assert_eq!(ran().len(), before, "not run before it's confirmed");
        h.steps(2);
        h.click(Role::Button, "Yes, in prod");
        crate::ui::settle(&mut h);
        until(&mut h, "started once confirmed", &|p| p.started.is_some());
        // Deleted from its Edit dialog, asked first, leaving what servers are for
        h.click(Role::Button, "Edit Web 1");
        crate::ui::settle(&mut h);
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Delete Server");
        crate::ui::settle(&mut h);
        h.pass_time(1.0);
        crate::ui::settle(&mut h);
        assert!(page.borrow().editing.is_none(), "the Edit dialog closed for the question");
        h.click(Role::Button, "Delete");
        crate::ui::settle(&mut h);
        until(&mut h, "deleted", &|p| p.servers.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.servers.is_empty())));
        h.get_label("No servers yet");
    }
}
