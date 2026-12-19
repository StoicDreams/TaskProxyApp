//! A page's query blocks (`taskproxy-query`, see `taskproxy::services::databases`): the query with the connection and
//! environment it runs in, Run (a query that changes data asks first, and in a protected environment asks for the
//! environment's name typed), and its results under it: a tab for each result, a table sorted by any column, a page of
//! rows at a time, Copy as CSV and Export. Tables lists the connection's tables and columns beside it, and Write with
//! AI drafts a query from a question, knowing them. A plain `sql` block runs the same way once the project has a
//! connection: on the only one, or on the one chosen in a dialog when there are several (2026-12-18).
//!
//! Each variable a block uses (`taskproxy::services::databases::sql_variables`: its `{name}`s, and a PostgreSQL `DO`
//! block's `DECLARE` lines) has a field of its own under the block: a value typed there, or a link to a Page, Project
//! or Global variable. One not set yet is linked to the variable of its name where there is one, and otherwise holds
//! the example written with it. What's set is kept for the block with the project on this computer (`SQL_FIELDS`).

use super::Pages;
use fabric_ui::Ui;
use serde_json::{Value, json};
use serde_json::Map;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use taskproxy::services::databases::SqlVariable;
use taskproxy::commands::Args;

/// Rows shown at a time.
pub const PAGE_ROWS: usize = 100;

pub enum Incoming {
    /// A block run: its key, and its answer or why not.
    Ran(String, Result<Value, String>),
    /// A block's query or tables refused as the project isn't trusted: what to do again once it is, and why.
    Refused(super::PageRetry, String),
    /// A connection's tables, by its name as the block named it.
    Tables(String, Result<Value, String>),
    /// A block's rows exported: its key, and where they were saved or why not.
    Exported(String, (String, &'static str)),
    /// The project's connections, for what they were asked for (the project and page).
    Connections(Listed, Result<Value, String>),
    /// A block's chosen connection not kept: its key, and why.
    NotKept(String, String),
    /// A block's chosen connection kept.
    Kept,
    /// A block's fields not kept: its key, and why.
    FieldsNotKept(String, String),
}

/// What the connections were asked for: the open project's folder and the page's id.
type Listed = (Option<String>, String);

/// A block's results as shown: the answer, the tab, the sort and the page of rows.
#[derive(Default)]
pub struct Shown {
    pub busy: bool,
    /// The block's text as last run, to run again as a change when a read tried to change data.
    pub code: String,
    /// The answer, shared with each frame that draws it (up to 50,000 rows).
    pub answer: Option<Result<std::rc::Rc<Value>, String>>,
    pub tab: usize,
    pub sort: Option<fabric_ui::widgets::TableSort>,
    pub page: usize,
    /// The rows' order, kept for the result and sort it was worked out for until either changes.
    order: Option<(Ordered, std::rc::Rc<Vec<usize>>)>,
    /// What Export CSV said: where the rows were saved, or why they weren't (shown by its button).
    pub exported: Option<(String, &'static str)>,
}

/// What a result's order was worked out for: its tab, and the column sorted by and whether down.
type Ordered = (usize, Option<(String, bool)>);

#[cfg(test)]
thread_local! {
    /// How many times a result's rows were put in order on this thread, for tests that check it's kept.
    pub static ORDERED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many times a block's query was judged for whether it changes data on this thread.
    pub static JUDGED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A run waiting to be asked about: the block's key and text, and the protected environment's name (typed to run).
#[derive(Clone, Debug, PartialEq)]
pub struct Asking {
    pub key: String,
    pub code: String,
    pub protected: Option<String>,
    pub typed: String,
}

#[derive(Default)]
pub struct Queries {
    inbox: Arc<Mutex<Vec<Incoming>>>,
    pub shown: HashMap<String, Shown>,
    pub asking: Option<Asking>,
    /// Tables by connection, and which blocks show them.
    pub tables: HashMap<String, Option<Result<Value, String>>>,
    pub tables_open: std::collections::HashSet<String>,
    /// A question for AI, by block, as typed.
    pub question: HashMap<String, String>,
    /// The project's connections, for the project and page they were asked for (None inside while asked), so a
    /// block is judged as its own kind of database reads it, as the service judges it.
    connections: Option<(Listed, Option<taskproxy::services::databases::Databases>)>,
    /// Whether each block's query changes data, kept by block for its query and its connection's kind until either
    /// changes (2026-12-09: it was judged for every kind of database every frame, and a SQL Server block's
    /// `WHERE path = 'C:\'` was called a change, as MySQL reads it, and asked to be confirmed).
    changes: HashMap<String, (String, Option<String>, bool)>,
    /// What was refused as the project isn't trusted, for the page to ask about.
    refused: Vec<(super::PageRetry, String)>,
    /// The connection chosen for each `sql` block, by project folder and block, when the project has several: kept
    /// with the project (`SQL_DATABASES`), and here until that save lands.
    pub chosen: HashMap<(String, String), String>,
    /// Why a block's chosen connection couldn't be kept: its key, and why.
    not_kept: Option<(String, String)>,
    /// A `sql` block asking which connection to use: its key, and what to do once one is chosen.
    pub choosing: Option<(String, Then)>,
    /// Each block's variables, for the query and connection kind they were found in (found again only when either
    /// changes, not every frame).
    variables: HashMap<String, Found>,
    /// The fields set for each block, by project folder and block: kept with the project (`SQL_FIELDS`), and here until
    /// that save lands.
    pub fields: HashMap<(String, String), Map<String, Value>>,
    /// Why a block's fields couldn't be kept: its key, and why.
    fields_not_kept: Option<(String, String)>,
}

/// The project data key holding each block's fields, by `{page id}#{block}`, then by variable: `{"text": ...}` typed,
/// or `{"scope": "page" | "project" | "global", "variable": name}` linked.
pub const SQL_FIELDS: &str = "_sqlFields";

/// A block's variables, with the query and connection kind they were found in.
type Found = (String, Option<String>, Rc<Vec<SqlVariable>>);

/// Where a field's value comes from, as its Source shows them.
const SOURCES: [&str; 4] = ["Typed", "Page", "Project", "Global"];
const SCOPES: [&str; 4] = ["", "page", "project", "global"];

/// A name as a field's variable is matched to a variable's by default: in any case, its `_`s and `-`s left out.
fn loose(name: &str) -> String {
    name.chars().filter(|c| *c != '_' && *c != '-').flat_map(char::to_lowercase).collect()
}

/// Whether `variable` is named `name`, loosely (`loose`); a `DECLARE` line's also without PL/pgSQL's `v_`, `p_` or `l_`
/// before it (`v_email` is `email`).
fn named(variable: &SqlVariable, name: &str) -> bool {
    let bare = ["v_", "p_", "l_"].iter().find_map(|p| variable.name.get(..2).filter(|s| s.eq_ignore_ascii_case(p)).map(|_| &variable.name[2..]));
    loose(name) == loose(&variable.name) || (variable.declared && bare.is_some_and(|b| loose(name) == loose(b)))
}

/// A field for `variable` not set yet: linked to the page's, project's or global variable of its name (in that order,
/// `names` by scope; `named`), else typed, holding its example.
pub fn default_field(variable: &SqlVariable, names: &[Vec<String>; 3]) -> Value {
    for (scope, list) in names.iter().enumerate() {
        if let Some(found) = list.iter().find(|n| named(variable, n)) {
            return json!({ "scope": SCOPES[scope + 1], "variable": found });
        }
    }
    json!({ "text": variable.example.clone().unwrap_or_default() })
}

/// The project data key holding the connection chosen for each `sql` block, by `{page id}#{block}`.
pub const SQL_DATABASES: &str = "_sqlDatabases";

/// What a `sql` block does once its connection is chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Then {
    Run,
    Tables,
    /// Only chosen (its database button).
    Choose,
}

/// Rows as CSV: the columns, then each row, values quoted where they need to be.
pub fn csv(columns: &[Value], rows: &[Value]) -> String {
    let cell = |v: &Value| {
        let text = match v {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        if text.contains([',', '"', '\n', '\r']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text }
    };
    let mut out = columns.iter().map(cell).collect::<Vec<_>>().join(",");
    for row in rows {
        out.push('\n');
        out.push_str(&row.as_array().map(|r| r.iter().map(cell).collect::<Vec<_>>().join(",")).unwrap_or_default());
    }
    out.push('\n');
    out
}

/// The rows' order sorted by `column` (numbers as numbers, nulls last), up or down.
pub fn sorted(rows: &[Value], column: usize, down: bool) -> Vec<usize> {
    /// A cell as it sorts: worked out once for each row, not for each comparison (50,000 rows were copied and lower
    /// cased about a million times on the window's thread).
    enum Key {
        /// Its value, and its text (as text sorts it beside text).
        Number(Option<f64>, String),
        Text(String),
        Null,
    }
    let keys: Vec<Key> = rows
        .iter()
        .map(|row| match row.get(column) {
            None | Some(Value::Null) => Key::Null,
            Some(Value::Number(n)) => Key::Number(n.as_f64(), n.to_string()),
            Some(other) => Key::Text(other.to_string().to_lowercase()),
        })
        .collect();
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|a, b| {
        let ord = match (&keys[*a], &keys[*b]) {
            (Key::Null, Key::Null) => std::cmp::Ordering::Equal,
            (Key::Null, _) => return std::cmp::Ordering::Greater,
            (_, Key::Null) => return std::cmp::Ordering::Less,
            (Key::Number(p, _), Key::Number(q, _)) => p.partial_cmp(q).unwrap_or(std::cmp::Ordering::Equal),
            (Key::Number(_, x), Key::Text(y)) => x.cmp(y),
            (Key::Text(x), Key::Number(_, y)) => x.cmp(y),
            (Key::Text(x), Key::Text(y)) => x.cmp(y),
        };
        if down { ord.reverse() } else { ord }
    });
    order
}

/// What Export CSV's answer says: the file saved (None when the save was let go, as a dialog cancelled), or why not.
fn exported_note(result: Result<Value, String>) -> Option<(String, &'static str)> {
    match result {
        Ok(saved) => saved.as_str().map(|file| (format!("Saved the rows as {file}."), "success")),
        Err(err) => Some((format!("The rows couldn't be exported: {err}"), "danger")),
    }
}

/// A value as shown in a cell.
fn cell_text(v: &Value) -> String {
    match v {
        Value::Null => String::from("NULL"),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

impl Queries {
    fn call(&self, app: &taskproxy::app::AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (app.clone(), self.inbox.clone(), wake.clone(), name.to_string());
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

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Ran(key, result) => {
                    let shown = self.shown.entry(key).or_default();
                    (shown.busy, shown.answer, shown.tab, shown.page, shown.order) = (false, Some(result.map(std::rc::Rc::new)), 0, 0, None);
                }
                Incoming::Tables(connection, result) => {
                    self.tables.insert(connection, Some(result));
                }
                Incoming::Refused(retry, err) => self.refused.push((retry, err)),
                Incoming::NotKept(key, err) => self.not_kept = Some((key, err)),
                Incoming::Kept => {}
                Incoming::FieldsNotKept(key, err) => self.fields_not_kept = Some((key, err)),
                Incoming::Exported(key, note) => self.shown.entry(key).or_default().exported = Some(note),
                Incoming::Connections(listed, result) => {
                    if self.connections.as_ref().is_some_and(|(asked, _)| *asked == listed) {
                        let databases = result.ok().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
                        self.connections = Some((listed, Some(databases)));
                    }
                }
            }
        }
    }

    /// What was refused since last asked, as the project isn't trusted.
    pub(super) fn take_refused(&mut self) -> Vec<(super::PageRetry, String)> {
        self.receive();
        std::mem::take(&mut self.refused)
    }

    /// The kind of database a block's connection is, once the project's connections are read (asked for once for each
    /// project and page shown); None until then, or when it names none.
    fn kind_for(&mut self, app: &taskproxy::app::AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, listed: Listed, connection: &str) -> Option<String> {
        taskproxy::services::databases::kind_for(self.databases(app, wake, listed)?, connection)
    }

    /// The kind of database `connection` is, when the connections are already read (none asked for).
    fn kind_known(&self, connection: &str) -> Option<String> {
        let databases = self.connections.as_ref().and_then(|(_, d)| d.as_ref())?;
        taskproxy::services::databases::kind_for(databases, connection)
    }

    /// The project's connections, once read (asked for once for each project and page shown).
    fn databases(&mut self, app: &taskproxy::app::AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, listed: Listed) -> Option<&taskproxy::services::databases::Databases> {
        self.receive();
        if self.connections.as_ref().is_none_or(|(asked, _)| *asked != listed) {
            self.connections = Some((listed.clone(), None));
            if listed.0.is_some() {
                let answer = listed.clone();
                self.call(app, wake, "databases_list", json!({}), move |r| Incoming::Connections(answer, r));
            }
        }
        self.connections.as_ref().and_then(|(_, d)| d.as_ref())
    }

    /// Whether the project's connections have been read.
    #[cfg(test)]
    pub fn connections_read(&self) -> bool {
        self.connections.as_ref().is_some_and(|(_, d)| d.is_some())
    }

    /// The names of the project's connections, read or not yet.
    fn names(&self) -> Vec<String> {
        let databases = self.connections.as_ref().and_then(|(_, d)| d.as_ref());
        databases.map(|d| d.connections.iter().map(|c| c.name.clone()).collect()).unwrap_or_default()
    }

    /// Block `key`'s variables in `sql` as a `kind` database reads it (any, when it isn't known), found again only when
    /// the query or the kind changes.
    fn variables_for(&mut self, key: &str, sql: &str, kind: Option<String>) -> Rc<Vec<SqlVariable>> {
        if let Some((found, of, variables)) = self.variables.get(key)
            && found == sql
            && *of == kind
        {
            return variables.clone();
        }
        let variables = Rc::new(taskproxy::services::databases::sql_variables(sql, kind.as_deref().unwrap_or_default()));
        self.variables.insert(key.to_string(), (sql.to_string(), kind, variables.clone()));
        variables
    }

    /// Whether block `key`'s `sql` changes data on a `kind` database (any kind, when it isn't known), worked out
    /// again only when the query or the kind changes.
    fn changes(&mut self, key: &str, sql: &str, kind: Option<String>) -> bool {
        if let Some((judged, of, changes)) = self.changes.get(key)
            && judged == sql
            && *of == kind
        {
            return *changes;
        }
        #[cfg(test)]
        JUDGED.with(|n| n.set(n.get() + 1));
        let changes = match &kind {
            Some(kind) => taskproxy::services::databases::changes_data_in(sql, kind),
            None => taskproxy::services::databases::changes_data(sql),
        };
        self.changes.insert(key.to_string(), (sql.to_string(), kind, changes));
        changes
    }
}

impl Pages {
    /// The open project's folder and the page's id, as the connections are read for.
    fn listed(&self) -> Listed {
        (taskproxy::shell_view::open_project_path(&self.app), self.loaded.as_ref().map(|l| l.id.clone()).unwrap_or_default())
    }

    /// Whether a plain `sql` block runs as a query: once the project has a database connection. Until then (or in a
    /// project with none) it's shown as code.
    pub(super) fn sql_runs(&mut self) -> bool {
        let listed = self.listed();
        self.queries.databases(&self.app, &self.wake, listed).is_some_and(|d| !d.connections.is_empty())
    }

    /// The page's values, as a query's `{NAME}`s are filled from.
    fn query_values(&self) -> Value {
        let mut out = serde_json::Map::new();
        if let Some(loaded) = &self.loaded {
            for (k, v) in &loaded.now.fields {
                out.insert(k.clone(), Value::String(v.clone()));
            }
        }
        for (k, v) in &self.values {
            out.insert(k.clone(), Value::String(v.clone()));
        }
        Value::Object(out)
    }

    /// Runs a query block: a change (`judged` one by the block's connection) asks first (`changes`), and in a protected
    /// environment its name typed.
    pub(super) fn run_query(&mut self, key: &str, code: &str, changes: bool, judged: bool) {
        if !changes && judged {
            self.queries.asking = Some(Asking { key: key.to_string(), code: code.to_string(), protected: self.protected_now(), typed: String::new() });
            return;
        }
        let shown = self.queries.shown.entry(key.to_string()).or_default();
        (shown.busy, shown.code) = (true, code.to_string());
        let page = self.loaded.as_ref().map(|l| l.id.clone());
        let args = json!({ "query": code, "page": page, "pageValues": self.query_values(), "fields": self.fields_for(key), "changes": changes, "confirmed": changes });
        let answer_key = key.to_string();
        let retry = super::PageRetry::Query { key: key.to_string(), code: code.to_string(), changes };
        self.queries.call(&self.app, &self.wake, "db_query", args, move |r| match r {
            Err(err) if crate::trust::is_refusal(&err) => Incoming::Refused(retry, err),
            r => Incoming::Ran(answer_key, r),
        });
    }

    /// Reads a connection's tables (asked to trust the project first, when it isn't).
    pub(super) fn ask_tables(&mut self, connection: &str) {
        self.queries.tables.insert(connection.to_string(), None);
        let (named, retry) = (connection.to_string(), super::PageRetry::Tables(connection.to_string()));
        self.queries.call(&self.app, &self.wake, "db_schema", json!({ "connection": connection }), move |r| match r {
            Err(err) if crate::trust::is_refusal(&err) => Incoming::Refused(retry, err),
            r => Incoming::Tables(named, r),
        });
    }

    /// A query block: its bar (Run, Tables, Write with AI), the query, and its results.
    /// A `sql` block (`plain`) runs on its own `@connection`, the only one, or the one chosen for it.
    pub(super) fn query_ui(&mut self, ui: &mut Ui, code: &str, title: &str, index: usize, plain: bool) {
        self.queries.receive();
        let key = format!("{}#{index}", self.loaded.as_ref().map(|l| l.id.as_str()).unwrap_or_default());
        let block = taskproxy::services::databases::read_block(code);
        let names = self.queries.names();
        let mut connection = block.as_ref().map(|b| b.connection.clone()).unwrap_or_default();
        // Chosen for a block naming none, when there are several (one chosen that's gone is chosen again)
        let choose = plain && connection.is_empty() && names.len() > 1;
        if choose {
            connection = self.chosen_for(&key).filter(|c| names.contains(c)).unwrap_or_default();
        }
        let theme = ui.theme().clone();
        let busy = self.queries.shown.get(&key).is_some_and(|s| s.busy);
        let name = if title.is_empty() { format!("query #{index}") } else { title.to_string() };
        let (mut run, mut tables, mut ask_ai) = (false, false, false);
        let copy = crate::code_block::bar(ui, title, "sql", "Copy query", |row| {
            let r = row.add_enabled(!busy, |row| crate::icons::button_tip(row, "play", theme.row_height, &format!("Run query: {name}"), "Run Query"));
            run = r.clicked();
            tables = crate::icons::button_tip(row, "table", theme.row_height, &format!("Tables for {name}"), "The connection's tables and columns").clicked();
            ask_ai = crate::icons::button_tip(row, "sparkles", theme.row_height, &format!("Write {name} with AI"), "Write the query with AI").clicked();
        });
        if copy {
            ui.copy_text(code);
        }
        let sql = block.as_ref().map(|b| b.sql.clone()).unwrap_or_else(|_| code.to_string());
        let listed = self.listed();
        let kind = self.queries.kind_for(&self.app, &self.wake, listed, &connection);
        let changing = self.queries.changes(&key, &sql, kind);
        let mut change_connection = false;
        ui.horizontal_wrapped(|ui| {
            let env = taskproxy::shell_view::project_value(&self.app, "_activeEnvironment").and_then(|(_, v)| v.as_str().map(String::from)).unwrap_or_else(|| String::from("dev"));
            if choose {
                let on = if connection.is_empty() { String::from("Choose a database") } else { connection.clone() };
                change_connection = crate::icons::button_tip(ui, "database", theme.row_height, &format!("Database for {name}: {on}"), "Choose which database it runs on").clicked();
                ui.weak(&format!("{on}, in {env}"));
            } else {
                let on = if connection.is_empty() { String::from("The project's connection") } else { connection.clone() };
                ui.weak(&format!("{on}, in {env}"));
            }
            if changing {
                crate::widgets::badge(ui, "Changes data", "warning");
            }
        });
        let variables = self.queries.variables_for(&key, &sql, self.queries.kind_known(&connection));
        if !variables.is_empty() {
            self.fields_ui(ui, &key, &name, &variables);
        }
        if let Some((_, err)) = self.queries.not_kept.clone().filter(|(at, _)| *at == key)
            && crate::widgets::alert(ui, &format!("The database chosen couldn't be kept for next time: {err}"), "warning", true)
        {
            self.queries.not_kept = None;
        }
        // A block naming no connection, with several to run on, asks which first
        let unchosen = choose && connection.is_empty();
        if change_connection {
            self.queries.choosing = Some((key.clone(), Then::Choose));
        }
        if unchosen && (run || tables) {
            self.queries.choosing = Some((key.clone(), if run { Then::Run } else { Then::Tables }));
            (run, tables) = (false, false);
        }
        match self.choose_ui(ui, &key, &name, &names) {
            Some((Then::Run, chosen)) => {
                run = true;
                connection = chosen;
            }
            Some((Then::Tables, chosen)) => {
                tables = true;
                connection = chosen;
            }
            Some((Then::Choose, chosen)) => connection = chosen,
            None => {}
        }
        // What runs: the block, with the connection chosen for it
        let sent = if choose && !connection.is_empty() { format!("@connection {connection}\n{code}") } else { code.to_string() };
        if let Err(err) = &block {
            crate::widgets::alert(ui, err, "danger", false);
        }
        crate::code_block::lines(ui, &sql, self.highlights.tokens(&crate::code_block::block_path("sql"), &sql));
        if run {
            self.run_query(&key, &sent, false, block.is_ok() && changing);
        }
        if tables && !self.queries.tables_open.remove(&key) {
            self.queries.tables_open.insert(key.clone());
            if !self.queries.tables.contains_key(&connection) {
                self.ask_tables(&connection);
            }
        }
        if self.queries.tables_open.contains(&key) {
            self.tables_ui(ui, &connection);
        }
        if ask_ai {
            self.queries.question.entry(key.clone()).or_default();
        }
        if self.queries.question.contains_key(&key) {
            self.query_ai_ui(ui, &key, &connection, &sql, if plain { "sql" } else { "taskproxy-query" });
        }
        self.asking_ui(ui, &key);
        self.results_ui(ui, &key);
    }

    /// The variables a field can be linked to, by scope: the page's, the project's and the global ones (the app's own
    /// left out).
    fn link_names(&self) -> [Vec<String>; 3] {
        let mut page: Vec<String> = Vec::new();
        if let Some(loaded) = &self.loaded {
            page.extend(loaded.now.fields.iter().map(|(k, _)| k.clone()));
        }
        page.extend(self.values.keys().cloned());
        let key_of = |d: &String| d.split('|').next().unwrap_or_default().to_string();
        let mut project: Vec<String> = taskproxy::shell_view::project_variables(&self.app).map(|(_, d)| d.iter().map(key_of).collect()).unwrap_or_default();
        let mut global: Vec<String> = taskproxy::shell_view::app_variables(&self.app).iter().map(key_of).filter(|k| !(k.starts_with("app-") || k.starts_with("page-") || k == "webui-version")).collect();
        for list in [&mut page, &mut project, &mut global] {
            list.retain(|k| !k.is_empty() && !k.starts_with('_'));
            list.sort_by_key(|k| k.to_lowercase());
            list.dedup();
        }
        [page, project, global]
    }

    /// The fields set for block `key` in the open project, here or kept with it.
    fn saved_fields(&self, key: &str) -> Map<String, Value> {
        let here = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        match self.queries.fields.get(&(here, key.to_string())) {
            Some(fields) => fields.clone(),
            None => taskproxy::shell_view::project_value(&self.app, SQL_FIELDS).and_then(|(_, v)| v[key].as_object().cloned()).unwrap_or_default(),
        }
    }

    /// Block `key`'s field for each of its variables, as its query is sent with: each set, or as it starts.
    fn fields_for(&self, key: &str) -> Map<String, Value> {
        let Some((_, _, variables)) = self.queries.variables.get(key) else { return Map::new() };
        let (saved, names) = (self.saved_fields(key), self.link_names());
        variables.iter().map(|v| (v.name.clone(), saved.get(&v.name).cloned().unwrap_or_else(|| default_field(v, &names)))).collect()
    }

    /// Keeps block `key`'s `fields`, with the open project so they're there after a restart.
    fn keep_fields(&mut self, key: &str, fields: Map<String, Value>) {
        let here = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        self.queries.fields.insert((here.clone(), key.to_string()), fields);
        let Some((id, mut kept)) = taskproxy::shell_view::project_value(&self.app, SQL_FIELDS) else { return };
        if !kept.is_object() {
            kept = json!({});
        }
        // (Every block's set here in this project: one whose save hasn't landed yet would be undone by this save)
        if let Some(all) = kept.as_object_mut() {
            for ((project, block), fields) in &self.queries.fields {
                if *project == here {
                    all.insert(block.clone(), Value::Object(fields.clone()));
                }
            }
        }
        self.queries.fields_not_kept = None;
        let answer = key.to_string();
        self.queries.call(&self.app, &self.wake, "patch_project_data", json!({ "id": id, "patch": { "set": { SQL_FIELDS: kept } }, "screen": "native-pages" }), move |r| match r {
            Err(err) => Incoming::FieldsNotKept(answer, err),
            Ok(_) => Incoming::Kept,
        });
    }

    /// A block's fields, one for each of its variables: its name (its help as a tooltip), where its value comes from,
    /// and the value typed or the variable linked to.
    fn fields_ui(&mut self, ui: &mut Ui, key: &str, block: &str, variables: &[SqlVariable]) {
        let names = self.link_names();
        let saved = self.saved_fields(key);
        let mut fields: Map<String, Value> = variables.iter().map(|v| (v.name.clone(), saved.get(&v.name).cloned().unwrap_or_else(|| default_field(v, &names)))).collect();
        let (project, global) = taskproxy::shell_view::variable_values(&self.app);
        let page = self.query_values();
        let mut changed = false;
        ui.push_id(("sql-fields", key), |ui| {
            for variable in variables {
                let name = variable.name.as_str();
                let Some(field) = fields.get_mut(name) else { continue };
                ui.push_id(name, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let r = ui.label(name);
                        if !variable.help.is_empty() {
                            ui.tooltip(&r, &variable.help);
                        }
                        let scope = field["scope"].as_str().unwrap_or_default();
                        let mut at = SCOPES.iter().position(|s| *s == scope).unwrap_or(0);
                        let r = ui.combo(&format!("Source of {name}"), &mut at, &SOURCES);
                        ui.tooltip(&r, &format!("Where {block}'s {name} comes from: typed here, or a Page, Project or Global variable"));
                        if r.changed() {
                            *field = if at == 0 {
                                json!({ "text": variable.example.clone().unwrap_or_default() })
                            } else {
                                let found = names[at - 1].iter().find(|n| named(variable, n)).cloned().unwrap_or_default();
                                json!({ "scope": SCOPES[at], "variable": found })
                            };
                            changed = true;
                        }
                        if at == 0 {
                            let mut text = field["text"].as_str().unwrap_or_default().to_string();
                            let hint = if variable.declared { format!("Value of {name} (null for none)") } else { format!("Value of {name}") };
                            // (One row a line, so an address or a note can be typed as it's written; Enter adds a line)
                            let rows = (text.split('\n').count()).clamp(1, 8);
                            if ui.text_edit_multiline(&mut text, &hint, rows).changed() {
                                *field = json!({ "text": text });
                                changed = true;
                            }
                        } else {
                            let mut linked = field["variable"].as_str().unwrap_or_default().to_string();
                            if crate::pickers::choose(ui, &format!("{} variable for {name}", SOURCES[at]), "Choose a variable", &names[at - 1], &mut linked) {
                                *field = json!({ "scope": SCOPES[at], "variable": linked });
                                changed = true;
                            }
                            let has = match at {
                                1 => page.get(&linked).is_some_and(|v| v.as_str().is_some_and(|s| !s.is_empty())),
                                2 => project.get(&linked).is_some_and(|v| !v.is_null() && v.as_str() != Some("")),
                                _ => global.get(&linked).is_some_and(|v| !v.is_null() && v.as_str() != Some("")),
                            };
                            if linked.is_empty() || !has {
                                crate::widgets::badge(ui, "No value", "warning");
                            }
                        }
                    });
                });
            }
        });
        if changed {
            self.keep_fields(key, fields);
        }
        if let Some((_, err)) = self.queries.fields_not_kept.clone().filter(|(at, _)| at == key)
            && crate::widgets::alert(ui, &format!("These values couldn't be kept for next time: {err}"), "warning", true)
        {
            self.queries.fields_not_kept = None;
        }
    }

    /// The connection chosen for `sql` block `key` in the open project, here or kept with it.
    fn chosen_for(&self, key: &str) -> Option<String> {
        let here = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        match self.queries.chosen.get(&(here, key.to_string())) {
            Some(chosen) => Some(chosen.clone()),
            None => taskproxy::shell_view::project_value(&self.app, SQL_DATABASES).and_then(|(_, v)| v[key].as_str().map(String::from)),
        }
    }

    /// Keeps `chosen` as `sql` block `key`'s connection, with the open project so it's chosen after a restart.
    fn keep_chosen(&mut self, key: &str, chosen: &str) {
        let here = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        self.queries.chosen.insert((here.clone(), key.to_string()), chosen.to_string());
        let Some((id, mut kept)) = taskproxy::shell_view::project_value(&self.app, SQL_DATABASES) else { return };
        if !kept.is_object() {
            kept = json!({});
        }
        // (Every one chosen here in this project: one whose save hasn't landed yet would be undone by this save)
        if let Some(all) = kept.as_object_mut() {
            for ((project, block), connection) in &self.queries.chosen {
                if *project == here {
                    all.insert(block.clone(), json!(connection));
                }
            }
        }
        self.queries.not_kept = None;
        let answer = key.to_string();
        self.queries.call(&self.app, &self.wake, "patch_project_data", json!({ "id": id, "patch": { "set": { SQL_DATABASES: kept } }, "screen": "native-pages" }), move |r| match r {
            Err(err) => Incoming::NotKept(answer, err),
            Ok(_) => Incoming::Kept,
        });
    }

    /// Asks which database a `sql` block runs on, a button for each of the project's connections: the one chosen (kept
    /// for the block) and what to do with it, once one is.
    fn choose_ui(&mut self, ui: &mut Ui, key: &str, name: &str, names: &[String]) -> Option<(Then, String)> {
        let (_, then) = self.queries.choosing.clone().filter(|(k, _)| k == key)?;
        let mut open = true;
        let (mut chosen, mut cancel) = (None, false);
        ui.dialog(&mut open, "Choose a Database", |ui| {
            ui.label(&format!("Which database should {name} run on? It's kept for this block until you choose another."));
            ui.horizontal_wrapped(|ui| {
                for each in names {
                    if crate::widgets::button(ui, each, "secondary").clicked() {
                        chosen = Some(each.clone());
                    }
                }
            });
            cancel = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[]).0;
        });
        if let Some(chosen) = &chosen {
            self.keep_chosen(key, chosen);
        }
        if chosen.is_some() || cancel || !open {
            self.queries.choosing = None;
        }
        chosen.map(|c| (then, c))
    }

    /// The connection's tables, each with its columns (a name clicked is copied).
    fn tables_ui(&mut self, ui: &mut Ui, connection: &str) {
        match self.queries.tables.get(connection) {
            None | Some(None) => {
                ui.weak("Reading the tables…");
            }
            Some(Some(Err(err))) => {
                crate::widgets::alert(ui, err, "danger", false);
            }
            Some(Some(Ok(tables))) => {
                // (Drawn from what's kept, never a copy of the schema each frame)
                let none = Vec::new();
                let tables: &Vec<Value> = tables.as_array().unwrap_or(&none);
                if tables.is_empty() {
                    ui.weak("The database has no tables.");
                }
                ui.group(|ui| {
                    for t in tables {
                        let table = t["table"].as_str().unwrap_or_default();
                        ui.collapsing(table, false, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                for c in t["columns"].as_array().into_iter().flatten() {
                                    let column = c["name"].as_str().unwrap_or_default();
                                    let r = ui.small_button(&format!("{column} {}", c["type"].as_str().unwrap_or_default()));
                                    if r.clicked() {
                                        ui.copy_text(column);
                                    }
                                }
                            });
                        });
                    }
                });
            }
        }
    }

    /// Write with AI: a question, sent with the connection's tables, for the page's AI writing to draft the block.
    fn query_ai_ui(&mut self, ui: &mut Ui, key: &str, connection: &str, sql: &str, language: &str) {
        let mut send = false;
        let mut close = false;
        ui.group(|ui| {
            ui.label("What should the query find or change?");
            let question = self.queries.question.entry(key.to_string()).or_default();
            ui.text_edit(question, "Orders over 100 this week, newest first");
            ui.horizontal(|ui| {
                close = crate::widgets::button(ui, "Cancel", "secondary").clicked();
                send = crate::widgets::button(ui, "Write the Query", "primary").clicked();
            });
        });
        if close {
            self.queries.question.remove(key);
        }
        if send && let Some(question) = self.queries.question.remove(key).filter(|q| !q.trim().is_empty()) {
            let tables = self.queries.tables.get(connection).cloned().flatten().and_then(Result::ok).map(|t| t.to_string()).unwrap_or_default();
            let more = format!("Rewrite only the {language} block whose query is:\n{sql}\nKeep its @ settings. Its tables and columns: {tables}. Write each value someone fills in as {{name}} without quotes, or {{name = 'example'}} with an example value; they're sent as parameters, and each gets a field under the block. In a PostgreSQL DO block, give each value a DECLARE line set to its example instead.");
            self.write_page_with_ai_about(&format!("A query that finds: {question}"), &more);
        }
    }

    /// Asks before a query that changes data: what it runs on, and in a protected environment its name typed.
    fn asking_ui(&mut self, ui: &mut Ui, key: &str) {
        let Some(mut asking) = self.queries.asking.clone().filter(|a| a.key == key) else { return };
        let mut open = true;
        let mut answer: Option<bool> = None;
        ui.dialog(&mut open, "Run a Change", |ui| {
            ui.label("This query changes data. It runs once you say so, and can't be undone here.");
            if let Some(env) = &asking.protected {
                crate::widgets::alert(ui, &format!("{env} is a protected environment. Type {env} to run it there."), "warning", false);
                ui.text_edit(&mut asking.typed, env);
            }
            let ready = asking.protected.as_ref().is_none_or(|env| asking.typed.trim() == env);
            let (back, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[crate::widgets::Action::new("Run Change", "danger").enabled(ready)]);
            if back {
                answer = Some(false);
            } else if pressed[0].clicked() && ready {
                answer = Some(true);
            }
        });
        match answer {
            Some(true) => {
                self.queries.asking = None;
                self.run_query(&asking.key, &asking.code, true, true);
            }
            Some(false) => self.queries.asking = None,
            None if !open => self.queries.asking = None,
            None => self.queries.asking = Some(asking),
        }
    }

    /// A block's results: running, why not, or a tab for each result with its table.
    fn results_ui(&mut self, ui: &mut Ui, key: &str) {
        let Some(shown) = self.queries.shown.get_mut(key) else { return };
        if shown.busy {
            ui.weak("Running…");
            return;
        }
        let answer = match &shown.answer {
            None => return,
            Some(Err(err)) => {
                crate::widgets::alert(ui, err, "danger", false);
                // A read that tried to change data (a function that deletes, called from a SELECT) runs again as a
                // change, asked first (2026-12-19: it couldn't be run at all)
                let again = err.starts_with(taskproxy::services::databases::TRIED_CHANGE).then(|| shown.code.clone());
                if let Some(code) = again
                    && crate::widgets::button(ui, "Run as a Change", "warning").clicked()
                {
                    self.run_query(key, &code, false, true);
                }
                return;
            }
            Some(Ok(answer)) => answer.clone(),
        };
        let none = Vec::new();
        let sets: &Vec<Value> = answer["sets"].as_array().unwrap_or(&none);
        ui.weak(&format!("{} in {}, {} ms", answer["connection"].as_str().unwrap_or_default(), answer["environment"].as_str().unwrap_or_default(), answer["ms"]));
        if sets.len() > 1 {
            let names: Vec<String> = sets.iter().enumerate().map(|(i, s)| format!("Result {} ({})", i + 1, s["rows"].as_array().map_or(0, Vec::len))).collect();
            let shown_names: Vec<&str> = names.iter().map(String::as_str).collect();
            let mut tab = shown.tab.min(sets.len() - 1);
            if ui.segmented(&mut tab, &shown_names).changed() {
                (shown.tab, shown.page, shown.sort) = (tab, 0, None);
            }
        }
        let Some(set) = sets.get(shown.tab.min(sets.len().saturating_sub(1))) else {
            ui.weak("Nothing came back.");
            return;
        };
        let columns: &Vec<Value> = set["columns"].as_array().unwrap_or(&none);
        let rows: &Vec<Value> = set["rows"].as_array().unwrap_or(&none);
        if columns.is_empty() {
            let n = set["affected"].as_u64().unwrap_or(0);
            crate::widgets::alert(ui, &format!("{n} row{} changed.", if n == 1 { "" } else { "s" }), "success", false);
            return;
        }
        let mut copy = false;
        let mut export = false;
        ui.horizontal_wrapped(|ui| {
            let more = if set["truncated"] == true { " (more were left out: say @rows to keep more)" } else { "" };
            ui.weak(&format!("{} row{}{more}", rows.len(), if rows.len() == 1 { "" } else { "s" }));
            copy = ui.small_button("Copy as CSV").clicked();
            export = ui.small_button("Export CSV").clicked();
        });
        if let Some((text, variant)) = shown.exported.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            shown.exported = None;
        }
        if copy {
            ui.copy_text(csv(columns, rows));
        }
        if export {
            // Where the rows were saved, or why they weren't, is said by the button (2026-12-09: the answer was dropped,
            // so a failed export said nothing)
            shown.exported = None;
            let (text, app, title) = (csv(columns, rows), self.app.clone(), self.loaded.as_ref().map(|l| l.now.title.clone()).unwrap_or_default());
            let (inbox, wake, key) = (self.queries.inbox.clone(), self.wake.clone(), key.to_string());
            crate::ui::spawn_command(app.turns(), false, async move {
                let headers = HashMap::from([(String::from("x-export-title"), super::bar::encode_component(&title)), (String::from("x-export-kind"), String::from("csv"))]);
                let said = exported_note(taskproxy::commands::from_window(&app, crate::host::WINDOW, "export_save", Args::raw(text.into_bytes(), headers)).await);
                if let (Some(said), Ok(mut inbox)) = (said, inbox.lock()) {
                    inbox.push(Incoming::Exported(key, said));
                }
                wake();
            });
        }
        // The rows, sorted as chosen (once for each sort, not every frame), a page at a time
        let want: Ordered = (shown.tab, shown.sort.as_ref().map(|s| (s.column.clone(), s.direction == fabric_ui::SortDirection::Descending)));
        let order = match &shown.order {
            Some((had, order)) if *had == want => order.clone(),
            _ => {
                #[cfg(test)]
                ORDERED.with(|n| n.set(n.get() + 1));
                let order = std::rc::Rc::new(match &want.1 {
                    Some((column, down)) => match columns.iter().position(|c| c.as_str() == Some(column.as_str())) {
                        Some(at) => sorted(rows, at, *down),
                        None => (0..rows.len()).collect(),
                    },
                    None => (0..rows.len()).collect(),
                });
                shown.order = Some((want, order.clone()));
                order
            }
        };
        let pages = rows.len().div_ceil(PAGE_ROWS).max(1);
        shown.page = shown.page.min(pages - 1);
        let start = shown.page * PAGE_ROWS;
        let on_page: Vec<usize> = order.iter().skip(start).take(PAGE_ROWS).copied().collect();
        let width = (ui.available_width() / columns.len().max(1) as f32).max(90.0);
        let table_columns: Vec<fabric_ui::widgets::Column> = columns.iter().map(|c| {
            let name = c.as_str().unwrap_or_default();
            fabric_ui::widgets::Column::new(name, name, width)
        }).collect();
        let height = (on_page.len() as f32 + 1.0) * (ui.theme().row_height + 10.0) + 8.0;
        let mut selection = fabric_ui::widgets::Selection::new();
        ui.table(("query-rows", key), fabric_ui::widgets::ListOptions::new("Query results", on_page.len()).height(height.min(520.0)).not_selectable(), &table_columns, &mut shown.sort, &mut selection, |ui, cell| {
            if let Some(v) = on_page.get(cell.row).and_then(|r| rows[*r].get(cell.column)) {
                let text = cell_text(v);
                if v.is_null() { ui.weak(&text) } else { ui.label(&text) };
            }
        });
        if pages > 1 {
            ui.horizontal(|ui| {
                if ui.add_enabled(shown.page > 0, |ui| ui.small_button("Previous rows")).clicked() {
                    shown.page -= 1;
                }
                ui.weak(&format!("Rows {}–{} of {}", start + 1, (start + PAGE_ROWS).min(rows.len()), rows.len()));
                if ui.add_enabled(shown.page + 1 < pages, |ui| ui.small_button("Next rows")).clicked() {
                    shown.page += 1;
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_not_set_is_linked_to_the_variable_of_its_name_else_holds_its_example() {
        let variable = |name: &str, example: Option<&str>| SqlVariable { name: name.to_string(), example: example.map(String::from), help: String::new(), declared: false };
        let names = [vec![String::from("Other")], vec![String::from("customer_id")], vec![String::from("CUSTOMERID"), String::from("Email")]];
        // (The page's first, then the project's, in any case and spelled with _ or - or not)
        assert_eq!(default_field(&variable("Customer-Id", None), &names), json!({ "scope": "project", "variable": "customer_id" }));
        assert_eq!(default_field(&variable("email", Some("x")), &names), json!({ "scope": "global", "variable": "Email" }));
        assert_eq!(default_field(&variable("who", Some("ana")), &names), json!({ "text": "ana" }));
        assert_eq!(default_field(&variable("who", None), &names), json!({ "text": "" }));
        // (A DECLARE line's v_email is email; a parameter's isn't)
        let declared = SqlVariable { declared: true, ..variable("v_email", Some("x")) };
        assert_eq!(default_field(&declared, &names), json!({ "scope": "global", "variable": "Email" }));
        assert_eq!(default_field(&variable("v_email", Some("x")), &names), json!({ "text": "x" }));
    }

    #[test]
    fn rows_become_csv_quoted_where_they_need_to_be() {
        let columns = vec![json!("id"), json!("note")];
        let rows = vec![json!([1, "plain"]), json!([2, "a, \"b\"\nc"]), json!([null, null])];
        assert_eq!(csv(&columns, &rows), "id,note\n1,plain\n2,\"a, \"\"b\"\"\nc\"\n,\n");
    }

    /// Export CSV says where the rows were saved, or why they weren't, by its button; a save let go says nothing
    /// (2026-12-09: the answer was dropped, so a failed export said nothing at all).
    #[test]
    fn export_csv_says_where_the_rows_were_saved_or_why_not() {
        assert_eq!(exported_note(Ok(json!("orders.csv"))), Some((String::from("Saved the rows as orders.csv."), "success")));
        assert_eq!(exported_note(Ok(Value::Null)), None, "no file chosen");
        assert_eq!(exported_note(Err(String::from("The disk is full."))), Some((String::from("The rows couldn't be exported: The disk is full."), "danger")));
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let pages = std::rc::Rc::new(std::cell::RefCell::new(Pages::new(app, Arc::new(|| {}))));
        let answer = json!({ "connection": "app", "environment": "dev", "ms": 1, "sets": [{ "columns": ["id"], "rows": [[1]] }] });
        pages.borrow_mut().queries.inbox.lock().unwrap().push(Incoming::Ran(String::from("q"), Ok(answer)));
        pages.borrow_mut().queries.receive();
        let drawn = pages.clone();
        let mut h = fabric_ui::Harness::new(move |ui| {
            let mut pages = drawn.borrow_mut();
            pages.queries.receive();
            pages.results_ui(ui, "q");
        });
        h.set_size(fabric_ui::vec2(800.0, 600.0)).step();
        h.click(fabric_ui::Role::Button, "Export CSV");
        crate::ui::settle(&mut h);
        assert!(pages.borrow().queries.shown["q"].exported.is_none(), "the save let go (no file chosen here) says nothing");
        pages.borrow().queries.inbox.lock().unwrap().push(Incoming::Exported(String::from("q"), (String::from("The rows couldn't be exported: The disk is full."), "danger")));
        h.step();
        h.get_label("The rows couldn't be exported: The disk is full.");
    }

    /// A result's rows are put in order once for each sort chosen, not every frame they're drawn (a result can hold
    /// 50,000 rows).
    #[test]
    fn a_results_rows_are_sorted_once_for_each_sort_not_every_frame() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let pages = std::rc::Rc::new(std::cell::RefCell::new(Pages::new(app, Arc::new(|| {}))));
        let answer = json!({ "connection": "app", "environment": "dev", "ms": 1, "sets": [{ "columns": ["id", "name"], "rows": [[2, "b"], [1, "a"], [3, "c"]] }] });
        pages.borrow_mut().queries.inbox.lock().unwrap().push(Incoming::Ran(String::from("q"), Ok(answer)));
        pages.borrow_mut().queries.receive();
        pages.borrow_mut().queries.shown.get_mut("q").unwrap().sort = Some(fabric_ui::widgets::TableSort { column: String::from("id"), direction: fabric_ui::SortDirection::Ascending });
        let drawn = pages.clone();
        let before = ORDERED.with(|n| n.get());
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().results_ui(ui, "q"));
        h.set_size(fabric_ui::vec2(800.0, 600.0)).steps(5);
        assert_eq!(ORDERED.with(|n| n.get()) - before, 1, "kept between frames");
        h.get_label("3 rows");
        // Another sort is worked out again
        pages.borrow_mut().queries.shown.get_mut("q").unwrap().sort = Some(fabric_ui::widgets::TableSort { column: String::from("name"), direction: fabric_ui::SortDirection::Descending });
        h.steps(2);
        assert_eq!(ORDERED.with(|n| n.get()) - before, 2);
    }

    /// A block is judged as its own connection's kind of database reads it, once for each query and kind rather than
    /// every frame (2026-12-09: judged for every kind every frame, a SQL Server block's `'C:\'` was a change, as MySQL
    /// reads it, and asked to be confirmed).
    #[test]
    fn a_block_is_judged_by_its_connections_kind_once_not_every_frame() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let pages = std::rc::Rc::new(std::cell::RefCell::new(Pages::new(app, Arc::new(|| {}))));
        let databases = json!({ "connections": [{ "id": "files", "name": "Files", "kind": "sqlserver", "environments": {} }, { "id": "shop", "name": "Shop", "kind": "mysql", "environments": {} }] });
        pages.borrow_mut().queries.connections = Some(((None, String::new()), Some(serde_json::from_value(databases).unwrap())));
        let code = std::rc::Rc::new(std::cell::RefCell::new(String::from("@connection Files\nSELECT * FROM t WHERE path = 'C:\\'")));
        let (drawn, text) = (pages.clone(), code.clone());
        let before = JUDGED.with(|n| n.get());
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().query_ui(ui, &text.borrow(), "Paths", 0, false));
        h.set_size(fabric_ui::vec2(800.0, 600.0)).steps(5);
        assert!(h.query(fabric_ui::Role::Label, "Changes data").is_none(), "SQL Server reads it as a read");
        assert_eq!(JUDGED.with(|n| n.get()) - before, 1, "kept between frames");
        h.click(fabric_ui::Role::Button, "Run query: Paths");
        crate::ui::settle(&mut h);
        assert!(pages.borrow().queries.asking.is_none(), "a read runs without asking");
        // The same query on MySQL is judged again, as MySQL reads it
        *code.borrow_mut() = String::from("@connection Shop\nSELECT * FROM t WHERE path = 'C:\\'");
        h.steps(2);
        assert!(h.query(fabric_ui::Role::Label, "Changes data").is_some(), "MySQL's backslash leaves the quote open");
        assert_eq!(JUDGED.with(|n| n.get()) - before, 2);
    }

    #[test]
    fn rows_sort_by_a_column_numbers_as_numbers_nulls_last() {
        let rows = vec![json!([10, "b"]), json!([9, null]), json!([100, "A"])];
        assert_eq!(sorted(&rows, 0, false), vec![1, 0, 2]);
        assert_eq!(sorted(&rows, 0, true), vec![2, 0, 1]);
        assert_eq!(sorted(&rows, 1, false), vec![2, 0, 1], "case aside, null last");
    }
}
