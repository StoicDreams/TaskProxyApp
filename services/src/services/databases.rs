//! Database queries in pages. A project's connections are kept in `.taskproxy/databases.json` and committed with it, so
//! the team shares them: SQL Server, PostgreSQL, MySQL, SQLite and SurrealDB, with one place per environment (Dev,
//! Prod, ...), each password named as a variable (a secret), never written there. A page's `taskproxy-query` block,
//!
//! ```text
//! @connection Orders      (which connection, by its name or id; the only one when there's one)
//! @rows 500               (the most rows kept from each result, 1000 by default)
//! @timeout 30             (seconds, 30 by default)
//! SELECT * FROM orders WHERE customer = {CUSTOMER}
//! ```
//!
//! runs against the active environment's place. Its `{NAME}`s, outside quotes, are filled from the page's, project's
//! and global values as page scripts' are, but passed to the database as parameters, never pasted into the text.
//!
//! Safety: a query is read only unless it changes data (`changes_data`), and a read runs inside a transaction that's
//! rolled back (SQLite's is also opened read only), so a read can't change anything even if it's misjudged. A query
//! that changes data runs only when asked with `changes`, and in a protected environment also `confirmed`. Only a
//! trusted project's queries run, as only its scripts do; a browser runs only a block saved on one of its pages, and
//! gets the answer with every known secret masked. What ran, where and when is kept with the project, on this computer
//! (`_queryLog`, by page).

use crate::app::AppCtx;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant};

mod drivers;

/// Where a project lists its database connections.
pub const DATABASES_FILE: &str = ".taskproxy/databases.json";
/// The project value keeping what ran, by page.
pub const LOG_KEY: &str = "_queryLog";
/// The most entries kept for each page.
const MOST_LOGGED: usize = 100;
/// Rows kept from each result unless the block says, and the most it may say.
const ROWS: usize = 1000;
const MOST_ROWS: usize = 50_000;
/// How long a query may take unless the block says, and the longest it may say.
const TIMEOUT: Duration = Duration::from_secs(30);
const MOST_TIMEOUT: Duration = Duration::from_secs(600);

/// The kinds of database a connection can be.
pub const KINDS: [(&str, &str); 5] = [("sqlserver", "SQL Server"), ("postgres", "PostgreSQL"), ("mysql", "MySQL"), ("sqlite", "SQLite"), ("surrealdb", "SurrealDB")];

/// Where a connection reaches its database in one environment.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Place {
    pub host: String,
    pub port: Option<u16>,
    pub database: String,
    pub user: String,
    /// The variable holding the password (a secret), by its name; empty for none.
    pub password: String,
    /// SQLite: the database file, from the project's folder.
    pub file: String,
    /// SurrealDB: the namespace.
    pub namespace: String,
    /// `require`, `prefer` (the default) or `disable`.
    pub tls: String,
    /// The server's certificate is accepted whoever signed it (a company's own, or a server's own).
    pub trust_cert: bool,
}

/// A database connection: its kind, and where it is in each environment (`*` for every environment not named).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Connection {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub environments: std::collections::BTreeMap<String, Place>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Databases {
    pub connections: Vec<Connection>,
}

/// One result: its columns, its rows (as many as kept), whether more were left out, and the rows changed when it was
/// a change.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultSet {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub truncated: bool,
    pub affected: Option<u64>,
}

/// A query block read.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub connection: String,
    pub rows: usize,
    pub timeout: Duration,
    pub sql: String,
}

/// A query block's text read: its settings (`@connection`, `@rows`, `@timeout`) and its SQL.
pub fn read_block(text: &str) -> Result<Block, String> {
    let mut block = Block { connection: String::new(), rows: ROWS, timeout: TIMEOUT, sql: String::new() };
    let mut sql = Vec::new();
    let text = text.replace("\r\n", "\n");
    for line in text.lines() {
        let trimmed = line.trim();
        if sql.is_empty() && let Some(setting) = trimmed.strip_prefix('@') {
            let (name, value) = setting.split_once(char::is_whitespace).unwrap_or((setting, ""));
            let value = value.trim();
            match name.to_lowercase().as_str() {
                "connection" => block.connection = value.to_string(),
                "rows" => block.rows = value.parse::<usize>().map_err(|_| format!("@rows {value}: a number of rows."))?.clamp(1, MOST_ROWS),
                "timeout" => block.timeout = Duration::from_secs(value.parse::<u64>().map_err(|_| format!("@timeout {value}: a number of seconds."))?.max(1)).min(MOST_TIMEOUT),
                other => return Err(format!("@{other} isn't a query setting: @connection, @rows or @timeout.")),
            }
            continue;
        }
        if sql.is_empty() && trimmed.is_empty() {
            continue;
        }
        sql.push(line);
    }
    block.sql = sql.join("\n").trim_end().to_string();
    if block.sql.trim().is_empty() {
        return Err(String::from("The block has no query."));
    }
    Ok(block)
}

/// SQL's parts outside quotes and comments, for judging it and finding its `{NAME}`s: each char with whether it's code.
fn code_chars(sql: &str) -> Vec<(char, bool)> {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '\'' | '"' | '`' => {
                out.push((c, false));
                i += 1;
                while i < chars.len() {
                    out.push((chars[i], false));
                    if chars[i] == c {
                        // (A quote written twice is one in the text)
                        if chars.get(i + 1) == Some(&c) {
                            out.push((c, false));
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            '-' if next == Some('-') => {
                while i < chars.len() && chars[i] != '\n' {
                    out.push((chars[i], false));
                    i += 1;
                }
            }
            '/' if next == Some('*') => {
                out.push(('/', false));
                out.push(('*', false));
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    out.push((chars[i], false));
                    i += 1;
                }
                if i < chars.len() {
                    out.push(('*', false));
                    out.push(('/', false));
                    i += 2;
                }
            }
            _ => {
                out.push((c, true));
                i += 1;
            }
        }
    }
    out
}

/// Words that change data, or the database, or the session.
const CHANGING: [&str; 30] = [
    "INSERT", "UPDATE", "DELETE", "MERGE", "UPSERT", "REPLACE", "DROP", "CREATE", "ALTER", "TRUNCATE", "RENAME", "GRANT", "REVOKE", "DENY", "EXEC",
    "EXECUTE", "CALL", "DO", "INTO", "SET", "LOCK", "COPY", "VACUUM", "REINDEX", "ATTACH", "DETACH", "RELATE", "DEFINE", "REMOVE", "KILL",
];
/// How a statement that only reads starts.
const READING: [&str; 10] = ["SELECT", "WITH", "SHOW", "EXPLAIN", "DESCRIBE", "DESC", "VALUES", "TABLE", "PRAGMA", "INFO"];

/// Whether `sql` may change something: a statement that doesn't start as a read, or any word that changes (an
/// `INSERT` in a `WITH`, a `SELECT ... INTO`), outside quotes and comments. Judged warily: what it can't tell is a
/// change, which asks first.
pub fn changes_data(sql: &str) -> bool {
    let code: String = code_chars(sql).into_iter().map(|(c, code)| if code { c } else { ' ' }).collect();
    let mut statements = 0;
    for statement in code.split(';') {
        let words: Vec<String> = statement.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).map(str::to_uppercase).collect();
        let Some(first) = words.first() else { continue };
        statements += 1;
        if !READING.contains(&first.as_str()) || words.iter().any(|w| CHANGING.contains(&w.as_str())) {
            return true;
        }
        // (A PRAGMA that sets something)
        if first == "PRAGMA" && statement.contains('=') {
            return true;
        }
    }
    statements == 0
}

/// How a database writes its parameters: SQL Server `@P1`, PostgreSQL `$1`, SQLite `?1`, MySQL `?` (one for each use),
/// SurrealDB `$p1`.
fn placeholder(kind: &str, n: usize) -> String {
    match kind {
        "sqlserver" => format!("@P{n}"),
        "postgres" => format!("${n}"),
        "sqlite" => format!("?{n}"),
        "surrealdb" => format!("$p{n}"),
        _ => String::from("?"),
    }
}

/// `sql` with its `{NAME}`s outside quotes and comments replaced by `kind`'s parameters, and the names each stands
/// for, in order (MySQL's: one for each use; the others: one for each name, used again where it's named again).
pub fn with_parameters(sql: &str, kind: &str) -> (String, Vec<String>) {
    let chars = code_chars(sql);
    let mut out = String::with_capacity(sql.len());
    let mut names: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (c, code) = chars[i];
        if code && c == '{' {
            let rest: String = chars[i + 1..].iter().take_while(|(c, code)| *code && *c != '}' && *c != '\n').map(|(c, _)| *c).collect();
            let closed = chars.get(i + 1 + rest.chars().count()).is_some_and(|(c, _)| *c == '}');
            let named = !rest.is_empty() && rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if closed && named {
                let n = if kind == "mysql" {
                    names.push(rest.clone());
                    names.len()
                } else {
                    match names.iter().position(|n| *n == rest) {
                        Some(at) => at + 1,
                        None => {
                            names.push(rest.clone());
                            names.len()
                        }
                    }
                };
                out.push_str(&placeholder(kind, n));
                i += rest.chars().count() + 2;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    (out, names)
}

/// The open project's connections (none listed: none).
pub fn databases_list(app: &AppCtx) -> Result<Databases, String> {
    let root = super::logs::root(app)?;
    match std::fs::read_to_string(root.join(DATABASES_FILE)) {
        Ok(text) => serde_json::from_str(&text).map_err(|err| format!("{DATABASES_FILE} can't be read: {err}")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Databases::default()),
        Err(err) => Err(format!("{DATABASES_FILE} can't be read: {err}")),
    }
}

/// Whether `name` can name a variable.
fn variable_name(name: &str) -> bool {
    name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// What's wrong with `databases`, if anything.
pub fn check(databases: &Databases) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    for c in &databases.connections {
        if c.id.trim().is_empty() || !ids.insert(c.id.clone()) {
            return Err(String::from("Each connection needs an id of its own."));
        }
        if c.name.trim().is_empty() {
            return Err(String::from("Each connection needs a name."));
        }
        if !KINDS.iter().any(|(k, _)| *k == c.kind) {
            return Err(format!("{}: choose which kind of database it is.", c.name));
        }
        if c.environments.is_empty() {
            return Err(format!("{}: say where it is, for every environment or one.", c.name));
        }
        for (env, place) in &c.environments {
            let in_env = if env == "*" { String::new() } else { format!(" in {env}") };
            if c.kind == "sqlite" {
                crate::common::safe_relative_path(&place.file).map_err(|_| format!("{}{in_env}: choose the database file, in the project's folder.", c.name))?;
            } else if !super::logs::valid_host(&place.host) {
                return Err(format!("{}{in_env} needs a server: a host name or address.", c.name));
            }
            if !variable_name(&place.password) {
                return Err(format!("{}{in_env}: the password is a variable's name, such as DB_PASSWORD.", c.name));
            }
            if !["", "prefer", "require", "disable"].contains(&place.tls.as_str()) {
                return Err(format!("{}{in_env}: TLS is require, prefer or disable.", c.name));
            }
        }
    }
    Ok(())
}

/// Saves the open project's connections.
pub fn databases_save(app: &AppCtx, databases: Databases) -> Result<(), String> {
    check(&databases)?;
    let root = super::logs::root(app)?;
    let text = serde_json::to_string_pretty(&databases).map_err(|err| err.to_string())? + "\n";
    crate::common::write_in_project(&root, &root.join(DATABASES_FILE), text.as_bytes()).map_err(|err| format!("{DATABASES_FILE} can't be saved: {err}"))
}

/// The connection a block names (by name or id, any case), or the only one.
fn connection_for<'a>(databases: &'a Databases, named: &str) -> Result<&'a Connection, String> {
    if named.is_empty() {
        return match databases.connections.as_slice() {
            [only] => Ok(only),
            [] => Err(String::from("The project has no database connections yet: add one in Databases.")),
            _ => Err(String::from("Say which connection with @connection, as the project has several.")),
        };
    }
    databases
        .connections
        .iter()
        .find(|c| c.id.eq_ignore_ascii_case(named) || c.name.eq_ignore_ascii_case(named))
        .ok_or_else(|| format!("The project has no connection named {named}."))
}

/// The open project's active environment's name.
fn active_environment(project: &std::collections::HashMap<String, Value>) -> String {
    crate::remote::variable_sync::environments(project).1
}

/// Where `connection` is in `env`, else for every environment (`*`).
fn place_in<'a>(connection: &'a Connection, env: &str) -> Result<&'a Place, String> {
    connection
        .environments
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(env))
        .or_else(|| connection.environments.iter().find(|(name, _)| *name == "*"))
        .map(|(_, place)| place)
        .ok_or_else(|| format!("{} has no place in {env}: add it in Databases.", connection.name))
}

/// Where a query goes, everything a driver needs.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    pub file: PathBuf,
    pub namespace: String,
    pub tls: String,
    pub trust_cert: bool,
    /// Where to connect instead of `host:port`: a port forward through the project's VPN (`vpn::through`). TLS
    /// still checks the certificate against `host`.
    pub via: Option<(String, u16)>,
}

impl Target {
    /// The address connected to: the VPN's forward when there is one, else the database's own.
    pub(crate) fn connect_to(&self) -> (&str, u16) {
        match &self.via {
            Some((host, port)) => (host.as_str(), *port),
            None => (self.host.as_str(), self.port),
        }
    }

    /// Sends the connection through the open project's VPN when its routes reach the database.
    async fn through_vpn(mut self, app: &AppCtx) -> Result<Target, String> {
        if matches!(self.kind.as_str(), "postgres" | "sqlserver" | "mysql" | "surrealdb") {
            self.via = crate::services::vpn::through(app, &self.host, self.port).await?;
        }
        Ok(self)
    }
}

/// A query asked of a driver.
#[derive(Clone, Debug)]
pub(crate) struct Ask {
    pub sql: String,
    pub params: Vec<String>,
    /// Run in a transaction that's rolled back.
    pub read_only: bool,
    pub rows: usize,
}

/// The port a kind of database listens on unless told.
fn default_port(kind: &str) -> u16 {
    match kind {
        "sqlserver" => 1433,
        "postgres" => 5432,
        "mysql" => 3306,
        "surrealdb" => 8000,
        _ => 0,
    }
}

/// A value of the open project's or global ones, by name (any case, `DB_PASSWORD` matching `dbPassword`).
fn value_named(name: &str, project: &std::collections::HashMap<String, Value>, global: &std::collections::HashMap<String, Value>) -> Option<String> {
    let plain = |n: &str| n.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect::<String>();
    let want = plain(name);
    let find = |map: &std::collections::HashMap<String, Value>| map.iter().find(|(k, _)| !k.starts_with('_') && !crate::services::secrets::is_app_key(k) && plain(k) == want).and_then(|(_, v)| v.as_str().map(String::from));
    find(project).or_else(|| find(global))
}

/// The target `connection` reaches in `env`, its password read from its variable.
fn target_of(root: &std::path::Path, connection: &Connection, env: &str, project: &std::collections::HashMap<String, Value>, global: &std::collections::HashMap<String, Value>) -> Result<Target, String> {
    let place = place_in(connection, env)?;
    let password = if place.password.is_empty() {
        String::new()
    } else {
        value_named(&place.password, project, global).ok_or_else(|| format!("{}'s password variable {} has no value here: set it in Variables.", connection.name, place.password))?
    };
    let file = if connection.kind == "sqlite" {
        let full = root.join(crate::common::safe_relative_path(&place.file)?);
        crate::common::ensure_inside_root(root, &full)?;
        full
    } else {
        PathBuf::new()
    };
    Ok(Target {
        kind: connection.kind.clone(),
        host: place.host.trim().to_string(),
        port: place.port.unwrap_or_else(|| default_port(&connection.kind)),
        database: place.database.clone(),
        user: place.user.clone(),
        password,
        file,
        namespace: place.namespace.clone(),
        tls: if place.tls.is_empty() { String::from("prefer") } else { place.tls.clone() },
        trust_cert: place.trust_cert,
        via: None,
    })
}

/// Runs a query block of the open project's pages against its connection in the active environment, once the project
/// is trusted. A query that changes data runs only with `changes`, and in a protected environment only `confirmed`
/// too. Answers `{sets, ms, changes, connection, environment}`; with `redact` (a browser), every secret known is masked
/// in it. What ran is kept with the project's `page`.
pub async fn db_query(app: &AppCtx, text: String, page: Option<String>, page_values: Option<Map<String, Value>>, changes: bool, confirmed: bool, redact: bool) -> Result<Value, String> {
    let (path, project, definitions, global) = super::page_requests::current(app)?;
    if path.is_empty() {
        return Err(String::from("Open a project first."));
    }
    if !crate::services::page_scripts::is_trusted(&global, &path) {
        return Err(String::from("This project is not trusted to run its pages' queries yet."));
    }
    let root = PathBuf::from(&path);
    let block = read_block(&text)?;
    let databases = databases_list(app)?;
    let connection = connection_for(&databases, &block.connection)?.clone();
    let env = active_environment(&project);
    let changing = changes_data(&block.sql);
    if changing && !changes {
        return Err(format!("{CHANGES}{} in {env}.", connection.name));
    }
    if changing {
        crate::services::page_scripts::require_confirmed(app.state::<crate::datatypes::CurrentProject>(), confirmed)?;
    }
    let target = target_of(&root, &connection, &env, &project, &global)?.through_vpn(app).await?;
    // The query's names, filled as parameters
    let (sql, names) = with_parameters(&block.sql, &target.kind);
    let values = super::page_requests::values_for(&names.iter().map(|n| format!("{{{n}}}")).collect::<String>(), &page_values.unwrap_or_default(), &project, &definitions, &global);
    let mut params = Vec::new();
    for name in &names {
        let filled = values.get(name).ok_or_else(|| format!("{{{name}}} has no value: set it on the page or in Variables."))?;
        params.push(filled.text.clone());
    }
    let mut secrets: Vec<String> = values.values().filter(|f| f.secret && !f.text.is_empty()).map(|f| f.text.clone()).collect();
    if !target.password.is_empty() {
        secrets.push(target.password.clone());
    }
    crate::services::secrets::remember_filled(secrets);
    let ask = Ask { sql, params, read_only: !changing, rows: block.rows };
    let started = Instant::now();
    let os = crate::os::of(app);
    let ran = match tokio::time::timeout(block.timeout, drivers::run(os, target, ask)).await {
        Ok(result) => result,
        Err(_) => Err(format!("The query took longer than {} s, and was stopped.", block.timeout.as_secs())),
    };
    let ms = started.elapsed().as_millis() as u64;
    let known = crate::services::secrets::known_values_now(app);
    if let Some(page) = page.filter(|p| !p.is_empty()) {
        let entry = json!({
            "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true), "connection": connection.name, "environment": env, "changes": changing, "ms": ms,
            "rows": ran.as_ref().map(|sets| sets.iter().map(|s| s.rows.len()).sum::<usize>()).unwrap_or(0),
            "error": ran.as_ref().err().map(|err| crate::services::secrets::redact_text(err, &known)),
            "query": crate::services::secrets::redact_text(&block.sql.chars().take(400).collect::<String>(), &known),
        });
        let _ = crate::services::shared_data::change_project_value(app, LOG_KEY, "databases", |kept| {
            let mut all = kept.and_then(Value::as_object).cloned().unwrap_or_default();
            let mut list = all.get(&page).and_then(Value::as_array).cloned().unwrap_or_default();
            list.insert(0, entry);
            list.truncate(MOST_LOGGED);
            all.insert(page.clone(), Value::Array(list));
            Some(Value::Object(all))
        });
    }
    let sets = ran.map_err(|err| if redact { crate::services::secrets::redact_text(&err, &known) } else { err })?;
    let mut answer = json!({ "sets": sets, "ms": ms, "changes": changing, "connection": connection.name, "environment": env });
    if redact {
        crate::services::secrets::redact_strings(&mut answer, &known);
    }
    Ok(answer)
}

/// The start of the refusal of a change not asked for, which the window reads to ask first.
pub const CHANGES: &str = "This query changes data: ";

/// A connection's tables and their columns in the active environment, for writing queries: `[{table, columns: [{name,
/// type}]}]`.
pub async fn db_schema(app: &AppCtx, connection: String) -> Result<Value, String> {
    let (path, project, _, global) = super::page_requests::current(app)?;
    if !crate::services::page_scripts::is_trusted(&global, &path) {
        return Err(String::from("This project is not trusted to reach its databases yet."));
    }
    let databases = databases_list(app)?;
    let connection = connection_for(&databases, &connection)?.clone();
    let env = active_environment(&project);
    let target = target_of(&PathBuf::from(&path), &connection, &env, &project, &global)?.through_vpn(app).await?;
    if !target.password.is_empty() {
        crate::services::secrets::remember_filled([target.password.clone()]);
    }
    let os = crate::os::of(app);
    match tokio::time::timeout(TIMEOUT, drivers::schema(os, target)).await {
        Ok(tables) => tables,
        Err(_) => Err(String::from("The database didn't list its tables in time.")),
    }
}

/// The SQLite databases in the open project's folder (by their names' endings), to choose from: paths from its folder.
pub fn database_files(app: &AppCtx) -> Result<Vec<String>, String> {
    let root = super::logs::root(app)?;
    Ok(sqlite_files(&root))
}

/// The SQLite databases under `root`, ignored files included (a database is often left out of git), `.git` and
/// `node_modules` not.
pub fn sqlite_files(root: &std::path::Path) -> Vec<String> {
    const ENDINGS: [&str; 5] = ["db", "sqlite", "sqlite3", "db3", "s3db"];
    let mut found = Vec::new();
    let walker = ignore::WalkBuilder::new(root).standard_filters(false).hidden(false).max_depth(Some(8)).filter_entry(|e| !matches!(e.file_name().to_str(), Some(".git" | "node_modules" | "target"))).build();
    for entry in walker.flatten() {
        let path = entry.path();
        if path.is_file()
            && path.extension().and_then(|e| e.to_str()).is_some_and(|e| ENDINGS.contains(&e.to_lowercase().as_str()))
            && let Ok(rel) = path.strip_prefix(root)
        {
            found.push(rel.to_string_lossy().replace('\\', "/"));
        }
        if found.len() >= 500 {
            break;
        }
    }
    found.sort();
    found
}

/// What ran from `page`, newest first.
pub fn db_query_log(app: &AppCtx, page: String) -> Result<Value, String> {
    let project = app.state::<crate::datatypes::CurrentProject>();
    let project = project.lock().map_err(|e| e.to_string())?;
    Ok(project.data.get(LOG_KEY).and_then(|all| all.get(&page)).cloned().unwrap_or(json!([])))
}

/// Tables read into the answer's shape from rows of (table, column, type).
pub(crate) fn tables_of(rows: Vec<(String, String, String)>) -> Value {
    let mut tables: Vec<(String, Vec<Value>)> = Vec::new();
    for (table, column, kind) in rows {
        let col = json!({ "name": column, "type": kind });
        match tables.last_mut() {
            Some((name, cols)) if *name == table => cols.push(col),
            _ => tables.push((table, vec![col])),
        }
    }
    Value::Array(tables.into_iter().map(|(table, columns)| json!({ "table": table, "columns": columns })).collect())
}

#[cfg(test)]
mod tests;
