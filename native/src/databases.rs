//! A project's Databases page (`/databases`): its database connections (`.taskproxy/databases.json`, the services'
//! `databases`), each a card with where it is in each environment, Edit and Test (its tables listed). A connection is
//! made, changed and deleted in a dialog from choices: its kind, the project's environments, its saved servers' hosts, its SQLite files,
//! and the variables that can hold its password (never typed here). Pages run queries on them with `taskproxy-query`
//! blocks (`page_queries.rs`).

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::databases::{Connection, Databases, KINDS, Place};

enum Incoming {
    Listed(String, Result<Databases, String>),
    Saved(Option<String>, Result<Databases, String>),
    /// What the dialog chooses from: the project's SQLite files and saved servers' hosts.
    Files(Vec<String>),
    Hosts(Vec<String>),
    /// A connection tested: its id, and its tables or why not.
    Tested(String, Result<Value, String>),
}

/// The environment a place for every environment is kept under.
pub const EVERY: &str = "*";

/// A connection being made or changed in the dialog: which it replaces, and the connection as chosen so far.
#[derive(Clone, Debug)]
pub struct Editing {
    pub at: Option<usize>,
    /// The connection as the dialog opened on it (None for a new one): it's found again by its id, or as it was,
    /// since the list may have changed meanwhile.
    pub was: Option<Connection>,
    pub connection: Connection,
    /// Ports as typed, by environment.
    pub ports: BTreeMap<String, String>,
    /// Why the last save failed, shown above the dialog's buttons.
    pub error: Option<String>,
}

pub struct DatabasesPage {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    project: Option<String>,
    pub databases: Option<Result<Databases, String>>,
    pub editing: Option<Editing>,
    /// The connection asked to be deleted, as its dialog had it (found again by its id).
    deleting: Option<Connection>,
    files: Option<Vec<String>>,
    hosts: Option<Vec<String>>,
    /// Each connection tested: its tables, or why not.
    pub tested: BTreeMap<String, Result<Value, String>>,
    pub note: Option<(String, &'static str)>,
}

/// The saved servers' hosts, each once, in the servers' order.
fn hosts_of(servers: &Value) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for host in servers.as_array().into_iter().flatten().filter_map(|s| s["host"].as_str()) {
        if !hosts.iter().any(|h| h == host) {
            hosts.push(host.to_string());
        }
    }
    hosts
}

/// An id for a new connection named `name`, not one the project has.
fn id_for(name: &str, databases: &Databases) -> String {
    crate::pickers::unique_id(name, "database", |id| databases.connections.iter().any(|c| c.id == id))
}

/// Where `was` (a connection an Edit dialog opened on) is in `databases` now.
fn edited_at(databases: &Databases, was: Option<&Connection>) -> Option<usize> {
    crate::pickers::edited_at(&databases.connections, was, |c| c.id.as_str())
}

/// `databases` with `connection` saved: in the place of the one its dialog opened on (`was`), wherever that is now,
/// else added; a new one given an id first.
fn placed(databases: &Databases, was: Option<&Connection>, mut connection: Connection) -> Databases {
    if connection.id.is_empty() {
        connection.id = id_for(&connection.name, databases);
    }
    Databases { connections: crate::pickers::put(&databases.connections, edited_at(databases, was), connection) }
}

/// The kind's name as people say it.
pub fn kind_name(kind: &str) -> &str {
    KINDS.iter().find(|(k, _)| *k == kind).map(|(_, name)| *name).unwrap_or(kind)
}

/// Where a place is, as people write it.
pub fn place_text(kind: &str, place: &Place) -> String {
    if kind == "sqlite" {
        return place.file.clone();
    }
    let port = place.port.map(|p| format!(":{p}")).unwrap_or_default();
    let database = if place.database.is_empty() { String::new() } else { format!("/{}", place.database) };
    format!("{}{port}{database}", place.host)
}

impl DatabasesPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> DatabasesPage {
        DatabasesPage { app, wake, inbox: Arc::default(), project: None, databases: None, editing: None, deleting: None, files: None, hosts: None, tested: BTreeMap::new(), note: None }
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
        // (A connection asked to be deleted was the other project's: never one of this one's at its place)
        (self.databases, self.editing, self.deleting, self.files, self.hosts) = (None, None, None, None, None);
        self.tested.clear();
        if let Some(project) = project {
            self.call("databases_list", json!({}), move |r| Incoming::Listed(project, r.and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))));
        }
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Listed(project, result) => {
                    if self.project.as_deref() == Some(project.as_str()) {
                        self.databases = Some(result);
                    }
                }
                Incoming::Saved(project, _) if project != self.project => {}
                Incoming::Saved(_, Ok(databases)) => {
                    self.databases = Some(Ok(databases));
                    self.editing = None;
                    self.note = Some((String::from("Connections saved."), "success"));
                }
                // (Said in the dialog, by Save Connection, while it's open)
                Incoming::Saved(_, Err(err)) => match self.editing.as_mut() {
                    Some(e) => e.error = Some(format!("The connection couldn't be saved: {err}")),
                    None => self.note = Some((format!("The connections couldn't be saved: {err}"), "danger")),
                },
                Incoming::Files(files) => self.files = Some(files),
                Incoming::Hosts(hosts) => self.hosts = Some(hosts),
                Incoming::Tested(id, result) => {
                    self.tested.insert(id, result);
                }
            }
        }
    }

    fn save(&self, databases: Databases) {
        let (sent, project) = (databases.clone(), self.project.clone());
        self.call("databases_save", json!({ "databases": databases }), move |r| Incoming::Saved(project, r.map(|_| sent)));
    }

    /// The project's environments by name, as the Variables tool keeps them.
    fn environments(&self) -> Vec<String> {
        let list = taskproxy::shell_view::project_value(&self.app, "_environments").map(|(_, v)| v).unwrap_or(Value::Null);
        let names: Vec<String> = list.as_array().into_iter().flatten().filter_map(|e| e["name"].as_str().map(String::from)).collect();
        if names.is_empty() { vec![String::from("dev")] } else { names }
    }

    /// The variables that can hold a password: the project's secret ones first, then the rest of the project's and
    /// the global ones, by name.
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
        let databases = match &self.databases {
            Some(Ok(d)) if self.project.is_some() => Some(d.clone()),
            _ => None,
        };
        let actions = if databases.is_some() { vec![crate::widgets::Action::icon("New Connection", "plus", "success")] } else { Vec::new() };
        let pressed = crate::layout::screen_header(ui, "Databases", Some("The project's databases, for query blocks on its pages. Saved in the project, so the team shares them; passwords stay in each person's variables."), &actions);
        if let Some(d) = &databases
            && pressed.first().is_some_and(|p| p.clicked())
        {
            self.open_editor(None, d);
        }
        if self.project.is_none() {
            ui.wrapped_label("Open a project to see its databases.");
            return;
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        let databases = match (&self.databases, databases) {
            (_, Some(d)) => d,
            (Some(Err(err)), _) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            _ => {
                ui.weak("Reading the project's connections…");
                return;
            }
        };
        self.editor_ui(ui, &databases);
        self.delete_ui(ui, &databases);
        if databases.connections.is_empty() {
            if crate::layout::empty_state(ui, "No connections yet", "A connection is a database the project's pages can query: SQL Server, PostgreSQL, MySQL, SQLite or SurrealDB, in each of the project's environments.", Some(crate::widgets::Action::icon("New Connection", "plus", "success"))) {
                self.open_editor(None, &databases);
            }
            return;
        }
        let mut act: Option<(&str, usize)> = None;
        ui.scroll_area("databases", f32::INFINITY, |ui| {
            for (i, c) in databases.connections.iter().enumerate() {
                if i > 0 {
                    ui.add_space(crate::layout::ROW_GAP);
                }
                ui.push_id(("connection", i), |ui| {
                    crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, None, |ui| {
                        crate::widgets::strong(ui, &c.name);
                        ui.weak(kind_name(&c.kind));
                        for (env, place) in &c.environments {
                            let env = if env == EVERY { "Every environment" } else { env.as_str() };
                            let password = if place.password.is_empty() { String::new() } else { format!(", password from {}", place.password) };
                            ui.weak(&format!("{env}: {}{password}", place_text(&c.kind, place)));
                        }
                        let test = format!("Test {}", c.name);
                        let (_, pressed) = crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon("Edit", "pencil", "secondary"), crate::widgets::Action::icon(&test, "plug", "primary")]);
                        ui.access(&pressed[0], fabric_ui::Role::Button, &format!("Edit {}", c.name));
                        if pressed[0].clicked() {
                            act = Some(("edit", i));
                        }
                        if pressed[1].clicked() {
                            act = Some(("test", i));
                        }
                        // What Test said, under its button
                        match self.tested.get(&c.id) {
                            Some(Ok(tables)) => {
                                let count = tables.as_array().map_or(0, Vec::len);
                                crate::widgets::alert(ui, &format!("Connected: {count} table{}.", if count == 1 { "" } else { "s" }), "success", false);
                            }
                            Some(Err(err)) => {
                                crate::widgets::alert(ui, err, "danger", false);
                            }
                            None => {}
                        }
                    });
                });
            }
        });
        match act {
            Some(("test", i)) => {
                let id = databases.connections[i].id.clone();
                self.tested.remove(&id);
                self.call("db_schema", json!({ "connection": id }), move |r| Incoming::Tested(id, r));
            }
            Some(("edit", i)) => self.open_editor(Some(i), &databases),
            _ => {}
        }
    }

    /// Asks before deleting the connection asked to be (from its Edit dialog).
    fn delete_ui(&mut self, ui: &mut Ui, databases: &Databases) {
        let Some(was) = self.deleting.clone() else { return };
        let at = edited_at(databases, Some(&was));
        let name = at.map_or(was.name, |i| databases.connections[i].name.clone());
        let mut open = true;
        match ui.confirm_dialog(&mut open, "Delete Connection", &format!("Delete {name} from the project's connections? Query blocks naming it stop working; the database itself is left as it is."), "Delete", "Cancel") {
            Some(true) => {
                // (Gone meanwhile: nothing to delete)
                if let Some(i) = at {
                    let mut kept = databases.clone();
                    kept.connections.remove(i);
                    self.save(kept);
                }
                self.deleting = None;
            }
            Some(false) => self.deleting = None,
            None if !open => self.deleting = None,
            None => {}
        }
    }

    /// Opens the dialog for connection `at` (or a new one), asking for what it chooses from.
    fn open_editor(&mut self, at: Option<usize>, databases: &Databases) {
        let connection = match at.and_then(|i| databases.connections.get(i)) {
            Some(c) => c.clone(),
            None => Connection { kind: String::from("postgres"), environments: BTreeMap::from([(String::from(EVERY), Place::default())]), ..Connection::default() },
        };
        let ports = connection.environments.iter().map(|(env, p)| (env.clone(), p.port.map(|p| p.to_string()).unwrap_or_default())).collect();
        let was = at.map(|_| connection.clone());
        self.editing = Some(Editing { at, was, connection, ports, error: None });
        if self.files.is_none() {
            self.call("database_files", json!({}), |r| Incoming::Files(r.ok().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()));
        }
        if self.hosts.is_none() {
            self.call("servers_list", json!({}), |r| {
                let servers = r.ok().map(|v| v["servers"].clone()).unwrap_or(Value::Null);
                Incoming::Hosts(hosts_of(&servers))
            });
        }
    }

    /// The dialog making or changing a connection: its fields scrolling, Cancel (and Delete Connection, asked first,
    /// when changing one) at the left and Save Connection at the right.
    fn editor_ui(&mut self, ui: &mut Ui, databases: &Databases) {
        let Some(mut e) = self.editing.take() else { return };
        let environments = self.environments();
        let passwords = self.password_variables();
        let files = self.files.clone().unwrap_or_default();
        let hosts = self.hosts.clone().unwrap_or_default();
        let mut open = true;
        let ready = !e.connection.name.trim().is_empty();
        let error = e.error.clone();
        let title = if e.at.is_some() { "Edit Connection" } else { "New Connection" };
        let answer = crate::layout::DialogForm::new(title, &[crate::widgets::Action::icon("Save Connection", "check", "success").enabled(ready)])
            .width(720.0)
            .danger(e.at.is_some().then(|| crate::widgets::Action::icon("Delete Connection", "trash", "danger")))
            .hint((!ready).then_some("Give it a name to save it."))
            .alert(error.as_deref().map(|err| (err, "danger")))
            .show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Name", &mut e.connection.name, "Orders", false);
                let mut kind = KINDS.iter().position(|(k, _)| *k == e.connection.kind).unwrap_or(0);
                let names: Vec<&str> = KINDS.iter().map(|(_, n)| *n).collect();
                if ui.combo("Kind", &mut kind, &names).changed() {
                    e.connection.kind = KINDS[kind].0.to_string();
                }
                // Where it is: for every environment, or one place for each
                crate::layout::section(ui, "Where it is", None, |_| {});
                let mut apart = !e.connection.environments.contains_key(EVERY);
                if ui.checkbox(&mut apart, "A different database in each environment").changed() {
                    let first = e.connection.environments.values().next().cloned().unwrap_or_default();
                    e.connection.environments = if apart { environments.iter().map(|env| (env.clone(), first.clone())).collect() } else { BTreeMap::from([(String::from(EVERY), first)]) };
                }
                let kind = e.connection.kind.clone();
                let envs: Vec<String> = e.connection.environments.keys().cloned().collect();
                for env in envs {
                    ui.push_id(("place", &env), |ui| {
                        if env != EVERY {
                            ui.add_space(crate::layout::ROW_GAP);
                            crate::widgets::strong(ui, &env);
                        }
                        let Some(place) = e.connection.environments.get_mut(&env) else { return };
                        if kind == "sqlite" {
                            // The project's SQLite files to choose from
                            let mut options: Vec<String> = files.clone();
                            if !place.file.is_empty() && !options.contains(&place.file) {
                                options.insert(0, place.file.clone());
                            }
                            if options.is_empty() {
                                ui.weak("No SQLite files in the project's folder (.db, .sqlite, .sqlite3).");
                            } else {
                                let mut at = options.iter().position(|f| *f == place.file).unwrap_or(usize::MAX);
                                let shown: Vec<&str> = options.iter().map(String::as_str).collect();
                                if at == usize::MAX {
                                    at = 0;
                                    place.file = options[0].clone();
                                }
                                if ui.combo("Database file", &mut at, &shown).changed() {
                                    place.file = options[at].clone();
                                }
                            }
                            return;
                        }
                        // The server: one the project's Servers page has, or another typed
                        if !hosts.is_empty() {
                            crate::pickers::choose(ui, "A saved server", "Another server", &hosts, &mut place.host);
                        }
                        crate::widgets::text_field(ui, "Server", &mut place.host, "db.example.com", false);
                        // The port: the kind's own, or another typed
                        let default = match kind.as_str() {
                            "sqlserver" => "1433",
                            "postgres" => "5432",
                            "mysql" => "3306",
                            _ => "8000",
                        };
                        let port = e.ports.entry(env.clone()).or_default();
                        let mut which = usize::from(place.port.is_some() || !port.trim().is_empty());
                        let own = format!("The kind's own ({default})");
                        ui.horizontal_wrapped(|ui| {
                            crate::widgets::row_label(ui, "Port");
                            if ui.segmented(&mut which, &[own.as_str(), "Another port"]).changed() {
                                // (Another starts from the kind's own, to change)
                                *port = if which == 0 { String::new() } else { default.to_string() };
                                place.port = port.trim().parse().ok();
                            }
                        });
                        if which == 1 && crate::widgets::text_field(ui, "Port number", port, default, false).changed() {
                            place.port = port.trim().parse().ok();
                        }
                        crate::widgets::text_field(ui, "Database", &mut place.database, "orders", false);
                        if kind == "surrealdb" {
                            crate::widgets::text_field(ui, "Namespace", &mut place.namespace, "app", false);
                        }
                        crate::widgets::text_field(ui, "User", &mut place.user, "reader", false);
                        // The password: a variable's, chosen, never typed here
                        let mut options = vec![String::from("No password")];
                        options.extend(passwords.iter().cloned());
                        if !place.password.is_empty() && !options.contains(&place.password) {
                            options.push(place.password.clone());
                        }
                        let mut at = if place.password.is_empty() { 0 } else { options.iter().position(|p| *p == place.password).unwrap_or(0) };
                        let shown: Vec<&str> = options.iter().map(String::as_str).collect();
                        if ui.combo("Password from", &mut at, &shown).changed() {
                            place.password = if at == 0 { String::new() } else { options[at].clone() };
                        }
                        if passwords.is_empty() {
                            ui.small("Add a secret variable for the password in Variables, then choose it here.");
                        }
                        let mut tls = match place.tls.as_str() {
                            "require" => 1,
                            "disable" => 2,
                            _ => 0,
                        };
                        ui.horizontal_wrapped(|ui| {
                            crate::widgets::row_label(ui, "Encryption");
                            if ui.segmented(&mut tls, &["When offered", "Required", "Off"]).changed() {
                                place.tls = [String::from("prefer"), String::from("require"), String::from("disable")][tls].clone();
                            }
                        });
                        ui.checkbox(&mut place.trust_cert, "Trust the server's own certificate");
                    });
                }
            });
        if answer.alert_closed {
            e.error = None;
        }
        // Delete: the dialog closes, and it's asked first
        if answer.danger {
            self.deleting = e.was.clone();
            return;
        }
        if answer.pressed == Some(0) {
            if e.connection.id.is_empty() {
                e.connection.id = id_for(&e.connection.name, databases);
            }
            let kept = placed(databases, e.was.as_ref(), e.connection.clone());
            e.error = None;
            self.save(kept);
        }
        if open && answer.stays_open() {
            self.editing = Some(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use std::time::{Duration, Instant};

    #[test]
    fn places_read_as_people_write_them() {
        assert_eq!(place_text("postgres", &Place { host: String::from("db"), port: Some(6543), database: String::from("orders"), ..Place::default() }), "db:6543/orders");
        assert_eq!(place_text("sqlite", &Place { file: String::from("data/app.db"), ..Place::default() }), "data/app.db");
        assert_eq!(kind_name("sqlserver"), "SQL Server");
        let databases = Databases { connections: vec![Connection { id: String::from("orders"), ..Connection::default() }] };
        assert_eq!(id_for("Orders", &databases), "orders-2");
    }

    /// Each saved server's host is offered once, however the servers are ordered.
    #[test]
    fn each_saved_servers_host_is_offered_once() {
        let servers = json!([{ "host": "db1" }, { "host": "web" }, { "host": "db1" }, { "name": "no host" }]);
        assert_eq!(hosts_of(&servers), vec![String::from("db1"), String::from("web")]);
    }

    /// A connection edited replaces itself even when the list changed while its dialog was open, never the one now at
    /// the place it had then; Delete finds it the same way.
    #[test]
    fn an_edited_connection_replaces_itself_though_the_list_changed_meanwhile() {
        let named = |id: &str, name: &str| Connection { id: id.into(), name: name.into(), kind: String::from("postgres"), ..Connection::default() };
        let was = named("shop", "Shop");
        // Opened on "shop" at 0; a pull put "crm" first since
        let now = Databases { connections: vec![named("crm", "CRM"), was.clone()] };
        let saved = placed(&now, Some(&was), named("shop", "Store"));
        assert_eq!(saved.connections.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["CRM", "Store"]);
        assert_eq!(edited_at(&now, Some(&was)), Some(1));
        assert_eq!(placed(&Databases { connections: vec![named("crm", "CRM")] }, Some(&was), was.clone()).connections.len(), 2, "removed meanwhile: kept as a new one");
        assert_eq!(placed(&now, None, named("", "Shop")).connections[2].id, "shop-2");
    }

    /// A connection asked to be deleted in one project is never deleted at its place in the next project opened.
    #[test]
    fn a_delete_asked_in_one_project_is_dropped_when_another_opens() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = DatabasesPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/elsewhere/first"));
        page.deleting = Some(Connection::default());
        page.load();
        assert_eq!(page.project, None);
        assert_eq!(page.deleting, None);
    }

    /// A connection is made from choices (its kind, a SQLite file of the project's, a password variable), saved to
    /// the project, tested (its tables listed), and deleted from its Edit dialog after asking.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_connection_is_made_from_choices_tested_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::create_dir_all(root.join("data")).unwrap();
        rusqlite::Connection::open(root.join("data/shop.db")).unwrap().execute_batch("CREATE TABLE orders (id INTEGER, total REAL);").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(DatabasesPage::new(app, Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| ui.scroll_area("page", f32::INFINITY, |ui| drawn.borrow_mut().ui(ui)));
        h.set_size(vec2(1100.0, 900.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>, &DatabasesPage) -> bool| {
            let started = Instant::now();
            while !done(h, &page.borrow()) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&mut h, "read", &|h, _| h.query(Role::Button, "New Connection").is_some());
        h.click(Role::Button, "New Connection").step();
        h.pass_time(1.0).steps(2);
        h.focus(Role::TextInput, "Name");
        h.type_text("Shop");
        h.step();
        h.click(Role::ComboBox, "Kind").steps(2);
        h.click(Role::ListBoxOption, "SQLite").steps(2);
        until(&mut h, "its files", &|h, _| h.query(Role::ComboBox, "Database file").is_some());
        assert_eq!(page.borrow().editing.as_ref().unwrap().connection.environments[EVERY].file, "data/shop.db", "the project's only one, chosen");
        h.click(Role::Button, "Save Connection").step();
        until(&mut h, "saved", &|h, _| h.query(Role::Button, "Test Shop").is_some());
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(root.join(".taskproxy/databases.json")).unwrap()).unwrap();
        assert_eq!(saved["connections"][0]["kind"], "sqlite");
        assert_eq!(saved["connections"][0]["environments"]["*"]["file"], "data/shop.db");
        h.click(Role::Button, "Test Shop").step();
        until(&mut h, "tested", &|_, p| p.tested.contains_key("shop"));
        assert_eq!(page.borrow().tested["shop"].as_ref().unwrap()[0]["table"], "orders");
        // Deleted from its Edit dialog, asked first
        h.click(Role::Button, "Edit Shop").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Delete Connection").step();
        h.pass_time(1.0).steps(2);
        assert!(page.borrow().editing.is_none(), "the Edit dialog closed for the question");
        h.get(Role::AlertDialog, "Delete Connection");
        h.click(Role::Button, "Delete").step();
        until(&mut h, "deleted", &|h, _| h.query(Role::Button, "Test Shop").is_none());
    }
}
