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
//! runs against the active environment's place. Its `{NAME}`s (or `{NAME = 'example'}`s), outside quotes, are passed
//! to the database as parameters, never pasted into the text: each from its field under the block (typed, or linked to
//! a page, project or global variable), else the page's, project's or global value of its name, else its example. A
//! PostgreSQL `DO` block's `DECLARE` lines set to plain values take their fields' values quoted (`variables`).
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
mod import;
mod variables;
pub(crate) use import::password_patch;
pub use import::{OtherConnection, Others, PasswordHere, databases_others};
pub use variables::{SqlVariable, fill_declared, sql_variables};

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
/// How much longer than its limit a SQLite query is waited for, to hear that it stopped itself.
const SQLITE_GRACE: Duration = Duration::from_secs(10);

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
    /// `require`, `prefer` (the default) or `disable`: a choice only for a database `on_local_network`, as every other
    /// is always `require`.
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

/// How one database reads quotes and comments, which differs enough between them to hide a statement from a generic
/// reading (2026-12-09: `SELECT $$'$$; COMMIT; DELETE FROM t; -- '` in PostgreSQL, `SELECT 'x\'' ; COMMIT; ...` in
/// MySQL and `SELECT 1 AS [']; COMMIT TRANSACTION; ...` in SQL Server were judged reads, and the COMMIT ended the
/// read's transaction before the DELETE ran).
#[derive(Clone, Copy, Default)]
struct Lexing {
    /// A backslash in a string escapes the next character (MySQL's default, PostgreSQL's old strings, SurrealDB's).
    backslash: bool,
    /// `--` starts a comment only when a space follows (MySQL).
    mysql_comments: bool,
    /// `#` starts a comment to the line's end (MySQL, SurrealDB).
    hash_comments: bool,
    /// `//` starts a comment to the line's end (SurrealDB).
    slash_comments: bool,
    /// `/*! ... */` and MariaDB's `/*M! ... */` are run, not comments (MySQL), so they can't be judged.
    bang_runs: bool,
    /// `E'...'` strings take backslash escapes, and `$tag$ ... $tag$` quotes text (PostgreSQL).
    postgres_quotes: bool,
    /// `[...]` names something (SQL Server, SQLite).
    brackets: bool,
    /// `⟨...⟩` names something (SurrealDB).
    chevrons: bool,
    /// `/* /* */ */` nests (PostgreSQL, SQL Server).
    nested_comments: bool,
    /// What a read can call isn't held back by a transaction: its own functions (`fn::`), scripts (`function()`) and
    /// web requests (`http::`) run whatever they hold, and `/.../` may be a pattern with a quote in it (SurrealDB).
    calls_run: bool,
}

/// The ways `kind` may read a query: two where a setting changes how it reads strings (MySQL's
/// NO_BACKSLASH_ESCAPES, PostgreSQL's standard_conforming_strings), so a query is judged by both.
/// (2026-12-09: SurrealDB's `#` and `//` comments and `⟨...⟩` names weren't read, so `SELECT * FROM t # '` then a
/// DELETE on the next line was judged a read, and SurrealDB has no read-only transaction to stop it.)
fn readings(kind: &str) -> Vec<Lexing> {
    match kind {
        "mysql" => {
            let mysql = Lexing { backslash: true, mysql_comments: true, hash_comments: true, bang_runs: true, ..Lexing::default() };
            vec![mysql, Lexing { backslash: false, ..mysql }]
        }
        "postgres" => {
            let postgres = Lexing { postgres_quotes: true, nested_comments: true, ..Lexing::default() };
            vec![postgres, Lexing { backslash: true, ..postgres }]
        }
        "sqlserver" => vec![Lexing { brackets: true, nested_comments: true, ..Lexing::default() }],
        "sqlite" => vec![Lexing { brackets: true, ..Lexing::default() }],
        "surrealdb" => {
            let surrealdb = Lexing { hash_comments: true, slash_comments: true, chevrons: true, calls_run: true, ..Lexing::default() };
            vec![surrealdb, Lexing { backslash: true, ..surrealdb }]
        }
        _ => vec![Lexing::default()],
    }
}

/// Whether `c` can be part of a name, so a quote right after it isn't a new string's start. Every character outside
/// ASCII can, letter or not, as PostgreSQL reads them (`SELECT 1 AS →$$; COMMIT; DELETE FROM t; SELECT 1 AS →$$`
/// was judged a read: `→$$` is a name there, not a dollar quote's start).
fn in_name(c: Option<char>) -> bool {
    c.is_some_and(name_char)
}

/// Whether `c` can be inside a PostgreSQL name or a dollar quote's tag (`$` aside).
fn name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$' || !c.is_ascii()
}

/// Whether `c` ends a line for some database but not for every one (PostgreSQL ends a `--` comment at a lone carriage
/// return, MySQL and SQLite don't; SurrealDB ends one at Unicode's line ends too), so a comment holding one can't be
/// judged: `SELECT 1 -- \r; COMMIT; DELETE FROM t` was a read with a long comment to one and three statements to
/// another.
fn unsure_line_end(c: char, next: Option<char>) -> bool {
    matches!(c, '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}') || (c == '\r' && next != Some('\n'))
}

/// The tag of a PostgreSQL dollar quote starting at `i` (`$$` or `$tag$`): its length, `$`s included.
fn dollar_tag(chars: &[char], i: usize) -> Option<usize> {
    let mut end = i + 1;
    while end < chars.len() && chars[end] != '$' && name_char(chars[end]) {
        end += 1;
    }
    let first = chars.get(i + 1).copied();
    let named = end == i + 1 || first.is_some_and(|c| !c.is_ascii_digit());
    (named && chars.get(end) == Some(&'$')).then_some(end + 1 - i)
}

/// SQL's parts outside quotes and comments, for judging it and finding its `{NAME}`s: each char with whether it's code,
/// and whether everything was clear (a quote or comment left open, or MySQL's `/*!`, isn't).
fn code_chars(sql: &str, lexing: Lexing) -> (Vec<(char, bool)>, bool) {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut clear = true;
    let mut i = 0;
    // Text up to the end of a quote that ends with `close` (written twice, it's one in the text), with `escapes` when a
    // backslash escapes the next character. Answers where it ends, or None when it never does.
    let quoted = |out: &mut Vec<(char, bool)>, from: usize, close: char, escapes: bool| -> Option<usize> {
        let mut i = from;
        while i < chars.len() {
            out.push((chars[i], false));
            if escapes && chars[i] == '\\' {
                if let Some(&next) = chars.get(i + 1) {
                    out.push((next, false));
                }
                i += 2;
                continue;
            }
            if chars[i] == close {
                if chars.get(i + 1) == Some(&close) {
                    out.push((close, false));
                    i += 2;
                    continue;
                }
                return Some(i + 1);
            }
            i += 1;
        }
        None
    };
    // A comment to the line's end, from `from`: where it ends. One holding a line end only some databases read as one
    // isn't clear.
    let line_comment = |out: &mut Vec<(char, bool)>, clear: &mut bool, from: usize| -> usize {
        let mut i = from;
        while i < chars.len() && chars[i] != '\n' {
            if unsure_line_end(chars[i], chars.get(i + 1).copied()) {
                *clear = false;
            }
            out.push((chars[i], false));
            i += 1;
        }
        i
    };
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let before = i.checked_sub(1).map(|at| chars[at]);
        let ended = match c {
            '\'' | '"' | '`' => {
                // (PostgreSQL's `U&"d\0062link_exec"` names a function with escapes no word list can see through)
                if c == '"' && lexing.postgres_quotes && before == Some('&') && i >= 2 && matches!(chars[i - 2], 'U' | 'u') {
                    clear = false;
                }
                out.push((c, false));
                // (A backslash escapes inside SurrealDB's backticked names, never inside MySQL's)
                quoted(&mut out, i + 1, c, lexing.backslash && (c != '`' || lexing.chevrons))
            }
            'E' | 'e' if lexing.postgres_quotes && next == Some('\'') && !in_name(before) => {
                out.push((c, false));
                out.push(('\'', false));
                quoted(&mut out, i + 2, '\'', true)
            }
            '$' if lexing.postgres_quotes && !in_name(before) && dollar_tag(&chars, i).is_some() => {
                let tag: Vec<char> = chars[i..i + dollar_tag(&chars, i).unwrap_or(0)].to_vec();
                out.extend(tag.iter().map(|&c| (c, false)));
                let mut at = i + tag.len();
                loop {
                    if at >= chars.len() {
                        break None;
                    }
                    if chars[at..].starts_with(&tag) {
                        out.extend(tag.iter().map(|&c| (c, false)));
                        break Some(at + tag.len());
                    }
                    out.push((chars[at], false));
                    at += 1;
                }
            }
            '[' if lexing.brackets => {
                out.push((c, false));
                quoted(&mut out, i + 1, ']', false)
            }
            '⟨' if lexing.chevrons => {
                out.push((c, false));
                quoted(&mut out, i + 1, '⟩', lexing.backslash)
            }
            // (MySQL's `--` needs an ASCII space or control character after it: a no-break space isn't one to it)
            '-' if next == Some('-')
                && (!lexing.mysql_comments || chars.get(i + 2).is_none_or(|c| c.is_ascii_whitespace() || c.is_ascii_control())) =>
            {
                Some(line_comment(&mut out, &mut clear, i))
            }
            '#' if lexing.hash_comments => Some(line_comment(&mut out, &mut clear, i)),
            '/' if lexing.slash_comments && next == Some('/') => Some(line_comment(&mut out, &mut clear, i)),
            '/' if next == Some('*') => {
                // (2026-12-09: MariaDB runs `/*M! ... */` too, so a COMMIT in one hid from a read.)
                let runs = chars.get(i + 2) == Some(&'!') || (chars.get(i + 2) == Some(&'M') && chars.get(i + 3) == Some(&'!'));
                if lexing.bang_runs && runs {
                    clear = false;
                }
                out.push(('/', false));
                out.push(('*', false));
                let mut depth = 1;
                let mut at = i + 2;
                while at < chars.len() && depth > 0 {
                    if chars[at] == '*' && chars.get(at + 1) == Some(&'/') {
                        depth -= 1;
                        out.push(('*', false));
                        out.push(('/', false));
                        at += 2;
                    } else if lexing.nested_comments && chars[at] == '/' && chars.get(at + 1) == Some(&'*') {
                        depth += 1;
                        out.push(('/', false));
                        out.push(('*', false));
                        at += 2;
                    } else {
                        out.push((chars[at], false));
                        at += 1;
                    }
                }
                (depth == 0).then_some(at)
            }
            _ => {
                // (A second `/` after this one may close a pattern, whose quotes aren't strings' quotes)
                if c == '/' && lexing.calls_run && chars[i + 1..].contains(&'/') {
                    clear = false;
                }
                out.push((c, true));
                Some(i + 1)
            }
        };
        match ended {
            Some(at) => i = at,
            None => {
                clear = false;
                break;
            }
        }
    }
    (out, clear)
}

/// Words that change data, or the database, or the session, or end the transaction a read runs in (COMMIT and the
/// like: what follows them isn't in it). START and END change only as a statement's start, which isn't a read's
/// (END also closes every CASE).
const CHANGING: [&str; 48] = [
    "INSERT", "UPDATE", "DELETE", "MERGE", "UPSERT", "REPLACE", "DROP", "CREATE", "ALTER", "TRUNCATE", "RENAME", "GRANT", "REVOKE", "DENY", "EXEC",
    "EXECUTE", "CALL", "DO", "INTO", "SET", "LOCK", "COPY", "VACUUM", "REINDEX", "ATTACH", "DETACH", "RELATE", "DEFINE", "REMOVE", "KILL",
    "COMMIT", "ROLLBACK", "BEGIN", "ABORT", "SAVEPOINT", "RELEASE", "USE", "PREPARE", "DEALLOCATE", "HANDLER", "LOAD", "SHUTDOWN", "BACKUP",
    "RESTORE", "DBCC", "BULK", "RECONFIGURE", "REBUILD",
];
/// Functions a read's transaction can't hold back: they reach another connection or server (`dblink_exec`, SQL
/// Server's `OPENQUERY`), another session, or the server's own files, whatever is rolled back after. Found anywhere
/// in the text, quotes too, as a quoted name (`"dblink_exec"(...)`) calls one as well as a bare one does.
const REACHING_OUT: [&str; 41] = [
    "DBLINK", "DBLINK_EXEC", "DBLINK_SEND_QUERY", "DBLINK_OPEN", "DBLINK_CONNECT", "PG_TERMINATE_BACKEND", "PG_CANCEL_BACKEND", "PG_RELOAD_CONF",
    "PG_ROTATE_LOGFILE", "LO_IMPORT", "LO_EXPORT", "LO_UNLINK", "LO_PUT", "PG_LOGICAL_EMIT_MESSAGE", "PG_SWITCH_WAL", "PG_PROMOTE",
    "PG_CREATE_RESTORE_POINT", "PG_CREATE_LOGICAL_REPLICATION_SLOT", "PG_CREATE_PHYSICAL_REPLICATION_SLOT", "PG_DROP_REPLICATION_SLOT",
    "PG_FILE_WRITE", "PG_FILE_UNLINK", "PG_FILE_RENAME", "OPENQUERY", "OPENROWSET", "OPENDATASOURCE", "PG_FILE_SYNC",
    "PG_LOGICAL_SLOT_GET_CHANGES", "PG_LOGICAL_SLOT_GET_BINARY_CHANGES", "PG_REPLICATION_SLOT_ADVANCE", "PG_STAT_RESET", "PG_STAT_RESET_SHARED",
    "PG_STAT_RESET_SINGLE_TABLE_COUNTERS", "PG_STAT_RESET_SINGLE_FUNCTION_COUNTERS", "PG_STAT_RESET_SLRU", "PG_STAT_RESET_REPLICATION_SLOT",
    "PG_STAT_STATEMENTS_RESET", "PG_WAL_REPLAY_PAUSE", "PG_WAL_REPLAY_RESUME", "PG_BACKUP_START", "PG_BACKUP_STOP",
];
/// How a statement that only reads starts.
const READING: [&str; 10] = ["SELECT", "WITH", "SHOW", "EXPLAIN", "DESCRIBE", "DESC", "VALUES", "TABLE", "PRAGMA", "INFO"];

/// Whether `sql` may change something on any kind of database (for a query whose connection isn't known yet):
/// `changes_data_in` for each.
pub fn changes_data(sql: &str) -> bool {
    KINDS.iter().any(|(kind, _)| changes_data_in(sql, kind))
}

/// Whether `sql` may change something on a `kind` database: a statement that doesn't start as a read, or any word
/// that changes (an `INSERT` in a `WITH`, a `SELECT ... INTO`, a `COMMIT`), outside quotes and comments as it reads
/// them. Judged warily: what it can't tell, such as a quote left open, is a change, which asks first.
pub fn changes_data_in(sql: &str, kind: &str) -> bool {
    readings(kind).into_iter().any(|lexing| changes_as(sql, lexing))
}

fn changes_as(sql: &str, lexing: Lexing) -> bool {
    let (chars, clear) = code_chars(sql, lexing);
    if !clear {
        return true;
    }
    if sql.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(|w| REACHING_OUT.iter().any(|f| f.eq_ignore_ascii_case(w))) {
        return true;
    }
    let code: String = chars.into_iter().map(|(c, code)| if code { c } else { ' ' }).collect();
    if lexing.calls_run {
        // (Space around `::` and before `(` aside: `fn :: purge ()` calls as `fn::purge()` does)
        let mut joined = code.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        for (spaced, close) in [(" ::", "::"), (":: ", "::"), (" (", "(")] {
            joined = joined.replace(spaced, close);
        }
        // (As words of their own: `my_function(` is no script, `tofn::x` no function of the database's)
        let called = |call: &str| joined.match_indices(call).any(|(at, _)| !joined[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_'));
        // (`api::invoke` runs an API defined in the database, whatever it does)
        if ["fn::", "http::", "api::", "function("].iter().any(|call| called(call)) {
            return true;
        }
    }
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
    let chars = code_chars(sql, readings(kind)[0]).0;
    let mut out = String::with_capacity(sql.len());
    let mut names: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (c, code) = chars[i];
        if code && c == '{' {
            // (`{NAME}`, or `{NAME = 'example'}` with its example value: see `variables`)
            if let Some((rest, _, end)) = variables::placeholder_at(&chars, i) {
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
                i = end;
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
    databases_read(app).map(|read| read.value)
}

/// The open project's connections with the hash of the file they were read from, which a save is sent with.
pub fn databases_read(app: &AppCtx) -> Result<super::whole_files::Read<Databases>, String> {
    let (value, hash) = super::whole_files::read_json(&super::logs::root(app)?, DATABASES_FILE)?;
    Ok(super::whole_files::Read { value, hash })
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

/// Saves the open project's connections, unless the file changed since `base` was read (`whole_files`). The new hash.
pub fn databases_save(app: &AppCtx, databases: Databases, base: &super::whole_files::Base) -> Result<String, String> {
    check(&databases)?;
    super::whole_files::save_json(&super::logs::root(app)?, DATABASES_FILE, &databases, base)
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

/// The kind of database a block's `@connection` names (empty: the only one), as `db_query` judges it by; None when
/// it names none, for a page to judge as any kind would.
pub fn kind_for(databases: &Databases, named: &str) -> Option<String> {
    connection_for(databases, named).ok().map(|c| c.kind.clone())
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
    /// How long it may take: SQLite, which runs on a thread of its own, stops itself then.
    pub timeout: Duration,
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

/// Whether `host` is this computer (`localhost`) or an address on a private network. Any other name counts as elsewhere,
/// even one that leads to such an address here: where it leads can change.
pub fn on_local_network(host: &str) -> bool {
    let host = host.trim().trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
    host == "localhost" || host.ends_with(".localhost") || host.parse().is_ok_and(crate::remote::webrtc::is_local)
}

/// The encryption a connection to `place` uses: always required, whatever its file says, unless the database is on
/// this computer or a local address (2026-12-22).
fn tls_for(place: &Place) -> String {
    let chosen = match place.tls.as_str() {
        _ if !on_local_network(&place.host) => "require",
        "" => "prefer",
        chosen => chosen,
    };
    String::from(chosen)
}

/// The target `connection` reaches in `env`, its password read from its variable.
fn target_of(root: &std::path::Path, connection: &Connection, env: &str, project: &std::collections::HashMap<String, Value>, global: &std::collections::HashMap<String, Value>) -> Result<Target, String> {
    let place = place_in(connection, env)?;
    let password = if place.password.is_empty() {
        String::new()
    } else {
        super::variable_names::value_named(&place.password, project, global).ok_or_else(|| format!("{}'s password variable {} has no value here: set it in Variables.", connection.name, place.password))?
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
        tls: tls_for(place),
        trust_cert: place.trust_cert,
        via: None,
    })
}

/// Runs a query block of the open project's pages against its connection in the active environment, once the project
/// is trusted. A query that changes data runs only with `changes`, and in a protected environment only `confirmed`
/// too. Answers `{sets, ms, changes, connection, environment}`; with `redact` (a browser), every secret known is masked
/// in it. What ran is kept with the project's `page`.
pub async fn db_query(app: &AppCtx, text: String, page: Option<String>, page_values: Option<Map<String, Value>>, changes: bool, confirmed: bool, redact: bool) -> Result<Value, String> {
    db_query_with(app, text, page, page_values, None, changes, confirmed, redact).await
}

/// Where a block's variable got its value: typed in its field, a Page, Project or Global variable (named as it's
/// written there), or its example in the block.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Input,
    Page(String),
    Project(String),
    Global(String),
    Example,
}

/// A block's variable's value: its text, whether it's secret, and where it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Derived {
    pub text: String,
    pub secret: bool,
    pub from: Source,
}

/// The value `variable` takes, with `input` typed in its field: that, when it's not empty; else the page's,
/// project's or global variable of its name, in that order (a `DECLARE` line's also without PL/pgSQL's `v_`, `p_` or
/// `l_` before it, so `v_email` takes `email`); else its example. None when it has none of them.
pub fn derived_value(input: &str, variable: &SqlVariable, page: &Map<String, Value>, project: &std::collections::HashMap<String, Value>, definitions: &[String], global: &std::collections::HashMap<String, Value>) -> Option<Derived> {
    use super::variable_names::{Scope, Scopes, find};
    if !input.is_empty() {
        return Some(Derived { text: input.to_string(), secret: false, from: Source::Input });
    }
    let bare = variable.declared.then(|| ["v_", "p_", "l_"].iter().find_map(|p| variable.name.get(..2).filter(|s| s.eq_ignore_ascii_case(p)).map(|_| &variable.name[2..]))).flatten();
    for name in std::iter::once(variable.name.as_str()).chain(bare) {
        if let Some(found) = find(name, &Scopes { page, project, global }) {
            let key = found.key.to_string();
            let from = match found.scope {
                Scope::Page => Source::Page(key),
                Scope::Project => Source::Project(key),
                Scope::Global => Source::Global(key),
            };
            return Some(Derived { text: found.text(), secret: found.secret(definitions), from });
        }
    }
    variable.example.clone().map(|text| Derived { text, secret: false, from: Source::Example })
}

/// What's typed in a block's field: kept as text, or (as fields were first kept) `{"text": ...}`; nothing for a field
/// kept linked to a variable, which now takes the variable of its name unless something is typed.
fn typed(field: &Value) -> &str {
    field.as_str().or_else(|| field["text"].as_str()).unwrap_or_default()
}

/// `db_query`, with what's typed in the block's fields (`fields`, by variable name) giving its variables' values: a
/// variable with nothing typed takes the page's, project's or global value of its name, else its example
/// (`derived_value`); a `DO` block's `DECLARE` line left at its example stays as written.
#[allow(clippy::too_many_arguments)]
pub async fn db_query_with(app: &AppCtx, text: String, page: Option<String>, page_values: Option<Map<String, Value>>, fields: Option<Map<String, Value>>, changes: bool, confirmed: bool, redact: bool) -> Result<Value, String> {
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
    let changing = changes_data_in(&block.sql, &connection.kind);
    if changing && !changes {
        return Err(format!("{CHANGES}{} in {env}.", connection.name));
    }
    // (A read asked to run as a change is one: what it changes is kept, and a protected environment confirms it first)
    let changing = changing || changes;
    if changing {
        crate::services::page_scripts::require_confirmed(app.state::<crate::datatypes::CurrentProject>(), confirmed)?;
    }
    let target = target_of(&root, &connection, &env, &project, &global)?.through_vpn(app).await?;
    // Each variable's value: typed in its field, else the page's, project's or global variable of its name, else its
    // example
    let page_values = page_values.unwrap_or_default();
    let fields = fields.unwrap_or_default();
    let variables = sql_variables(&block.sql, &target.kind);
    let mut filled: std::collections::HashMap<String, Derived> = std::collections::HashMap::new();
    for variable in &variables {
        let input = fields.iter().find(|(k, _)| k.eq_ignore_ascii_case(&variable.name)).map(|(_, f)| typed(f)).unwrap_or_default();
        if let Some(derived) = derived_value(input, variable, &page_values, &project, &definitions, &global) {
            filled.insert(variable.name.to_lowercase(), derived);
        }
    }
    // A DO block's DECLARE lines set to theirs (one left at its example stays as written), then the query's names
    // filled as parameters
    let declared: std::collections::HashMap<String, String> = variables
        .iter()
        .filter(|v| v.declared)
        .filter_map(|v| filled.get(&v.name.to_lowercase()).filter(|d| d.from != Source::Example).map(|d| (v.name.clone(), d.text.clone())))
        .collect();
    let (sql, names) = with_parameters(&fill_declared(&block.sql, &declared), &target.kind);
    let mut params = Vec::new();
    for name in &names {
        match filled.get(&name.to_lowercase()) {
            Some(derived) => params.push(derived.text.clone()),
            None => return Err(format!("{{{name}}} has no value: type one in its field, or set it on the page or in Variables.")),
        }
    }
    let mut secrets: Vec<String> = filled.values().filter(|f| f.secret && !f.text.is_empty()).map(|f| f.text.clone()).collect();
    if !target.password.is_empty() {
        secrets.push(target.password.clone());
    }
    crate::services::secrets::remember_filled(secrets);
    let ask = Ask { sql, params, read_only: !changing, rows: block.rows, timeout: block.timeout };
    let started = Instant::now();
    let os = crate::os::of(app);
    // (SQLite stops itself at the limit and says so, rolled back: waiting a little longer for it here means a change
    // is never called stopped while its thread goes on to commit it)
    let wait = if target.kind == "sqlite" { block.timeout + SQLITE_GRACE } else { block.timeout };
    let ran = match tokio::time::timeout(wait, drivers::run(os, target, ask)).await {
        Ok(result) => result,
        Err(_) => Err(format!("The query took longer than {} s, and was stopped.", block.timeout.as_secs())),
    };
    // A read that tried to change data (a function that deletes, called from a SELECT) says it can run as a change
    let ran = ran.map_err(|err| if !changing && tried_change(&err) { format!("{TRIED_CHANGE}{err}") } else { err });
    let ms = started.elapsed().as_millis() as u64;
    let known = crate::services::secrets::known_values_now(app);
    if let Some(page) = page.filter(|p| !p.is_empty()) {
        let entry = json!({
            "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true), "connection": connection.name, "environment": env, "changes": changing, "ms": ms,
            "rows": ran.as_ref().map(|sets| sets.iter().map(|s| s.rows.len()).sum::<usize>()).unwrap_or(0),
            "error": ran.as_ref().err().map(|err| crate::services::secrets::redact_text(err, &known)),
            "query": crate::services::secrets::redact_text(&block.sql.chars().take(400).collect::<String>(), &known),
        });
        keep_in_log(app, &path, &page, entry);
    }
    let sets = ran.map_err(|err| if redact { crate::services::secrets::redact_text(&err, &known) } else { err })?;
    let mut answer = json!({ "sets": sets, "ms": ms, "changes": changing, "connection": connection.name, "environment": env });
    if redact {
        crate::services::secrets::redact_strings(&mut answer, &known);
    }
    Ok(answer)
}

/// Keeps what ran from `page` with the project at `path`, the one the query ran in, only while it's still open: another
/// may have been opened while the query ran (2026-12-09: the entry went into that one's log).
fn keep_in_log(app: &AppCtx, path: &str, page: &str, entry: Value) {
    let _ = crate::services::shared_data::change_project_value(app, path, LOG_KEY, "databases", |kept| {
        let mut all = kept.and_then(Value::as_object).cloned().unwrap_or_default();
        let mut list = all.get(page).and_then(Value::as_array).cloned().unwrap_or_default();
        list.insert(0, entry);
        list.truncate(MOST_LOGGED);
        all.insert(page.to_string(), Value::Array(list));
        Some(Value::Object(all))
    });
}

/// The start of the refusal of a change not asked for, which the window reads to ask first.
pub const CHANGES: &str = "This query changes data: ";

/// Whether PostgreSQL `sql` is only a procedure called: one statement, `CALL` (a `;` after it aside).
pub(crate) fn lone_call(sql: &str) -> bool {
    let (chars, clear) = code_chars(sql, readings("postgres")[0]);
    let code: String = chars.iter().map(|&(c, code)| if code { c } else { ' ' }).collect();
    let code = code.trim().trim_end_matches(';');
    clear && !code.contains(';') && code.split_whitespace().next().is_some_and(|w| w.eq_ignore_ascii_case("call"))
}

/// The statements of PostgreSQL `sql` that can answer with rows (a read, or a change `RETURNING` them), split at the
/// `;` between statements, not those in text, quoted names or comments.
pub(crate) fn row_statements(sql: &str) -> Vec<String> {
    const READS: [&str; 7] = ["select", "with", "values", "table", "show", "explain", "fetch"];
    let (chars, _) = code_chars(sql, readings("postgres")[0]);
    let mut all = Vec::new();
    let (mut text, mut code) = (String::new(), String::new());
    for (c, is_code) in chars.into_iter().chain([(';', true)]) {
        if c == ';' && is_code {
            let words: Vec<String> = code.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
            if words.first().is_some_and(|w| READS.contains(&w.as_str())) || words.iter().any(|w| w == "returning") {
                all.push(text.trim().to_string());
            }
            text.clear();
            code.clear();
        } else {
            text.push(c);
            code.push(if is_code { c } else { ' ' });
        }
    }
    all
}

/// What starts the error of a read that tried to change data, which can run again as a change.
pub const TRIED_CHANGE: &str = "This query tried to change data, which a read can't. Run it as a change to let it: ";

/// Whether `err` is a database refusing a change because it was run as a read: PostgreSQL's and MySQL's read-only
/// transaction, SQLite's database opened read only (2026-12-19: `SELECT featurerequests.DeletePost(...)` is judged a
/// read, as only its function deletes, and couldn't be run at all).
pub fn tried_change(err: &str) -> bool {
    let err = err.to_lowercase();
    ["read-only transaction", "read only transaction", "readonly database"].iter().any(|said| err.contains(said))
}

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
