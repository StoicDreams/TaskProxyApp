//! A project's logs as reports: its log sources read into an index kept on this computer, searched and counted, so a
//! question ("was this email sent?") is a search and a recurring one a saved report.
//!
//! - **Log formats are files**: `.taskproxy/logs/formats.json` (committed, so the team shares them) says how each
//!   kind of log is read into fields: CSV columns, a regular expression's named groups, or JSON lines; where an entry
//!   starts (a stack trace's lines join the entry before); which fields hold its time; and `derived` expressions that
//!   take more fields out of one (a mail's recipient out of its message, a form's name out of a path). A project's
//!   format can `extend` another. ColdFusion's logs, JSON lines and plain text are built in.
//! - **The index**: each source marked `index` is read from its start (a folder's every matching file, a server's file
//!   over ssh) into the data folder's `log-index/`, and then as lines are written, while its project is open. A file
//!   is known by its first bytes, so a rotated one isn't read twice. Entries keep the time the log says, as written
//!   (wall clock), else when they were read in this computer's time.
//! - **Questions**: `logs_query` finds entries by words and `field:value` terms over a time, counts them by a field
//!   and by hour, day, week or month, and gives the newest; `logs_query_csv` gives every one as CSV.
//! - **Reports** are saved searches in `.taskproxy/logs/reports.json`, committed like the formats.

use super::logs::{self, LogSource, SourceKind};
use crate::app::AppCtx;
use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

/// Where a project keeps its log formats.
pub const FORMATS_FILE: &str = ".taskproxy/logs/formats.json";
/// Where a project keeps its reports.
pub const REPORTS_FILE: &str = ".taskproxy/logs/reports.json";
/// The most entries a source keeps; the oldest go first.
pub const MOST_ENTRIES: usize = 1_000_000;
/// The most all the indexed sources' entries may hold in memory together, in bytes (their text and fields): each
/// source's share is this over how many are indexed, its oldest let go past it. A million entries of the longest kept
/// would be tens of gigabytes, and a limit for each source alone grew with every source added. Small in tests, which
/// fill it.
const MOST_HELD: usize = if cfg!(test) { 2 * 1024 * 1024 } else { 256 * 1024 * 1024 };

/// A source's share of `MOST_HELD` while `sources` are indexed.
fn share_of(sources: usize) -> usize {
    MOST_HELD / sources.max(1)
}
/// The longest entry kept, in bytes.
const MOST_ENTRY: usize = 32 * 1024;
/// How much of a file is read in a pass.
const MOST_READ: u64 = 4 * 1024 * 1024;
/// How often a source is looked at for more.
const EVERY: Duration = Duration::from_millis(500);
/// How long an entry waits for more lines (a stack trace) once its file has stopped growing.
const PENDING_WAIT: Duration = if cfg!(test) { Duration::from_millis(50) } else { Duration::from_secs(2) };
/// How many bytes of a file's start know it, wherever it's moved.
const HEAD: u64 = 1024;
/// The most entries a query gives back.
const MOST_SHOWN: usize = 2_000;
/// The most bars over time.
const MOST_BUCKETS: usize = 400;

// ---------------------------------------------------------------------------------------------------------------------
// Formats

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FormatKind {
    /// Each line (or entry) is its message; a level and a leading time are found in it.
    #[default]
    Plain,
    /// JSON objects, one a line: their fields.
    Json,
    /// Comma-separated values named by `columns`, quotes as CSV has them.
    Csv,
    /// A regular expression's named groups.
    Pattern,
}

/// More fields taken out of one by a regular expression's named groups.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Derived {
    pub from: String,
    pub pattern: String,
}

/// How a kind of log is read into fields.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LogFormat {
    pub id: String,
    pub name: String,
    /// Another format's id this one starts from: its kind, columns and the rest, unless set here, and its derived
    /// fields before these.
    pub extends: String,
    pub kind: Option<FormatKind>,
    pub columns: Vec<String>,
    pub pattern: String,
    /// Where an entry starts (a regular expression); other lines join the entry before. Empty: every line.
    pub entry_start: String,
    /// Lines left out (a CSV header).
    pub skip: String,
    /// The fields holding the time, joined by a space.
    pub time: Vec<String>,
    /// How that time is written (chrono's `%Y-%m-%d %H:%M:%S`); empty: the usual ways are tried.
    pub time_format: String,
    pub derived: Vec<Derived>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Formats {
    pub formats: Vec<LogFormat>,
}

fn derived(from: &str, pattern: &str) -> Derived {
    Derived { from: from.to_string(), pattern: pattern.to_string() }
}

/// The formats every project has.
pub fn built_in() -> Vec<LogFormat> {
    vec![
        LogFormat {
            id: String::from("plain"),
            name: String::from("Plain text"),
            kind: Some(FormatKind::Plain),
            entry_start: String::from(r"^\S"),
            ..Default::default()
        },
        LogFormat {
            id: String::from("json"),
            name: String::from("JSON lines"),
            kind: Some(FormatKind::Json),
            time: vec![String::from("time"), String::from("timestamp"), String::from("@timestamp"), String::from("ts")],
            ..Default::default()
        },
        LogFormat {
            id: String::from("coldfusion"),
            name: String::from("ColdFusion (application, exception, mailsent and the others)"),
            kind: Some(FormatKind::Csv),
            columns: ["level", "thread", "date", "time", "app", "message"].map(String::from).to_vec(),
            entry_start: String::from(r#"^""#),
            skip: String::from(r#"^"Severity","#),
            time: vec![String::from("date"), String::from("time")],
            time_format: String::from("%m/%d/%y %H:%M:%S"),
            derived: vec![
                derived("message", r"^Mail:\s*'(?P<subject>.*?)'\s*From:\s*'(?P<from>.*?)'\s*To:\s*'(?P<to>.*?)'"),
                derived("message", r"The (?:specific sequence of files included or processed is|error occurred in):?\s*(?P<file>[^\s:]+\.cf[cm]l?)(?::\s*line\s*(?P<line>\d+))?"),
            ],
            ..Default::default()
        },
    ]
}

/// A format read for use: its expressions compiled, `extends` followed.
#[derive(Clone)]
struct Reader {
    kind: FormatKind,
    columns: Vec<String>,
    pattern: Option<Regex>,
    entry_start: Option<Regex>,
    skip: Option<Regex>,
    time: Vec<String>,
    time_format: String,
    derived: Vec<(String, Regex)>,
}

fn compile(pattern: &str, what: &str, format: &str) -> Result<Option<Regex>, String> {
    if pattern.is_empty() {
        return Ok(None);
    }
    Regex::new(pattern).map(Some).map_err(|err| format!("{format}'s {what} isn't a regular expression: {err}"))
}

/// `id` of `formats` (a project's first, then the built-in ones) made whole by following what it extends.
fn whole(id: &str, formats: &[LogFormat], depth: usize) -> Result<LogFormat, String> {
    let format = formats.iter().find(|f| f.id == id).ok_or_else(|| format!("There's no log format {id}."))?;
    if format.extends.is_empty() {
        return Ok(format.clone());
    }
    if depth > 8 {
        return Err(format!("{id} extends formats in a circle."));
    }
    let base = whole(&format.extends, formats, depth + 1)?;
    let or = |a: &String, b: &String| if a.is_empty() { b.clone() } else { a.clone() };
    Ok(LogFormat {
        id: format.id.clone(),
        name: format.name.clone(),
        extends: String::new(),
        kind: format.kind.or(base.kind),
        columns: if format.columns.is_empty() { base.columns } else { format.columns.clone() },
        pattern: or(&format.pattern, &base.pattern),
        entry_start: or(&format.entry_start, &base.entry_start),
        skip: or(&format.skip, &base.skip),
        time: if format.time.is_empty() { base.time } else { format.time.clone() },
        time_format: or(&format.time_format, &base.time_format),
        derived: base.derived.into_iter().chain(format.derived.iter().cloned()).collect(),
    })
}

impl Reader {
    fn of(format: &LogFormat) -> Result<Reader, String> {
        let name = if format.name.is_empty() { &format.id } else { &format.name };
        let kind = format.kind.unwrap_or_default();
        if kind == FormatKind::Pattern && format.pattern.is_empty() {
            return Err(format!("{name} needs a pattern."));
        }
        if kind == FormatKind::Csv && format.columns.is_empty() {
            return Err(format!("{name} needs its columns named."));
        }
        let mut out = Vec::new();
        for d in &format.derived {
            if let Some(re) = compile(&d.pattern, "derived field", name)? {
                out.push((d.from.clone(), re));
            }
        }
        Ok(Reader {
            kind,
            columns: format.columns.clone(),
            pattern: compile(&format.pattern, "pattern", name)?,
            entry_start: compile(&format.entry_start, "entry start", name)?,
            skip: compile(&format.skip, "lines left out", name)?,
            time: format.time.clone(),
            time_format: format.time_format.clone(),
            derived: out,
        })
    }

    /// Whether `line` starts an entry.
    fn starts(&self, line: &str) -> bool {
        self.entry_start.as_ref().is_none_or(|re| re.is_match(line))
    }

    /// An entry's fields, and its time as written (wall clock, milliseconds), from its text.
    fn read(&self, text: &str) -> (Vec<(String, String)>, Option<i64>) {
        let (first, rest) = text.split_once('\n').map_or((text, None), |(a, b)| (a, Some(b)));
        let mut fields: Vec<(String, String)> = match self.kind {
            FormatKind::Plain => {
                // (Its `key=value` pairs are fields too, as logfmt writes them: `form=contact user="Pat Lee"`)
                static PAIR: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r#"(?:^|\s)([A-Za-z_][\w.-]*)=("[^"]*"|[^\s"]+)"#).expect("a key=value pair"));
                let mut fields = vec![(String::from("message"), text.to_string())];
                for c in PAIR.captures_iter(first) {
                    let key = c[1].to_string();
                    if key != "message" && !fields.iter().any(|(k, _)| *k == key) {
                        fields.push((key, c[2].trim_matches('"').to_string()));
                    }
                }
                fields
            }
            FormatKind::Json => match serde_json::from_str::<Value>(first) {
                Ok(Value::Object(map)) => map
                    .into_iter()
                    .map(|(k, v)| {
                        let v = match v {
                            Value::String(s) => s,
                            Value::Null => String::new(),
                            other => other.to_string(),
                        };
                        (k, v)
                    })
                    .chain(rest.map(|r| (String::from("more"), r.to_string())))
                    .collect(),
                _ => vec![(String::from("message"), text.to_string())],
            },
            FormatKind::Csv => {
                let (values, used) = csv_record(text);
                let mut fields: Vec<(String, String)> = self.columns.iter().cloned().zip(values).collect();
                // (What follows the record, such as a stack trace, belongs to its last column)
                let after = text[used..].trim_start_matches(['\r', '\n']);
                if !after.is_empty() {
                    match fields.last_mut() {
                        Some((_, last)) => {
                            last.push('\n');
                            last.push_str(after);
                        }
                        None => fields.push((String::from("message"), after.to_string())),
                    }
                }
                fields
            }
            FormatKind::Pattern => match self.pattern.as_ref().and_then(|re| re.captures(first).map(|c| (re, c))) {
                Some((re, caps)) => {
                    let mut fields: Vec<(String, String)> = re.capture_names().flatten().filter_map(|n| caps.name(n).map(|m| (n.to_string(), m.as_str().to_string()))).collect();
                    if let Some(rest) = rest {
                        match fields.iter_mut().find(|(k, _)| k == "message") {
                            Some((_, message)) => {
                                message.push('\n');
                                message.push_str(rest);
                            }
                            None => fields.push((String::from("more"), rest.to_string())),
                        }
                    }
                    fields
                }
                None => vec![(String::from("message"), text.to_string())],
            },
        };
        for (from, re) in &self.derived {
            let Some(value) = fields.iter().find(|(k, _)| k == from).map(|(_, v)| v.clone()) else { continue };
            if let Some(caps) = re.captures(&value) {
                for name in re.capture_names().flatten() {
                    if let Some(m) = caps.name(name) {
                        set(&mut fields, name, m.as_str().trim());
                    }
                }
            }
        }
        // A level as one word everywhere: error, warning, info, debug
        let level = fields.iter().find(|(k, _)| k == "level" || k == "severity" || k == "lvl").map(|(_, v)| v.clone()).or_else(|| (self.kind == FormatKind::Plain).then(|| level_in(first)).flatten().map(String::from));
        if let Some(level) = level.and_then(|l| level_named(&l)) {
            set(&mut fields, "level", level);
        }
        let time = if self.time.is_empty() {
            leading_time(first)
        } else {
            let written: Vec<&str> = self.time.iter().filter_map(|t| fields.iter().find(|(k, _)| k == t).map(|(_, v)| v.as_str())).filter(|v| !v.is_empty()).collect();
            if written.is_empty() { None } else { time_from(&written.join(" "), &self.time_format) }
        };
        (fields, time)
    }
}

fn set(fields: &mut Vec<(String, String)>, name: &str, value: &str) {
    match fields.iter_mut().find(|(k, _)| k == name) {
        Some((_, v)) => *v = value.to_string(),
        None => fields.push((name.to_string(), value.to_string())),
    }
}

/// A level's one word, from the ways logs write it.
fn level_named(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "error" | "err" | "fatal" | "severe" | "critical" | "crit" | "emergency" | "alert" | "e" => Some("error"),
        "warning" | "warn" | "w" => Some("warning"),
        "information" | "info" | "notice" | "i" => Some("info"),
        "debug" | "trace" | "verbose" | "fine" | "finer" | "finest" | "d" => Some("debug"),
        _ => None,
    }
}

/// A plain line's level: a level word written as logs write them (`ERROR`, `[warn]`, `level=info`, a CSV line's
/// quoted first field as ColdFusion's `"Error","ajp-1",...`), or as compilers and test runners start a line
/// (`error:`, `error[E0599]:`, `warning:`, `fatal runtime error:`), or what a failure says (`FAILED`, an exception,
/// `panicked at`, `has overflowed its stack`, PowerShell's `TerminatingError(`, a non-zero exit code). "error" in a
/// sentence isn't one. The Logs page and the index both read levels with this (2026-12-08: each had rules of its
/// own, and a publish's log read as one error).
pub fn level_in(line: &str) -> Option<&'static str> {
    let word = |w: &str| -> Option<&'static str> {
        match w.to_ascii_lowercase().as_str() {
            "fatal" | "critical" | "crit" | "error" | "err" | "severe" | "emerg" | "emergency" | "alert" | "failed" | "failure" => Some("error"),
            "warning" | "warn" => Some("warning"),
            "info" | "information" | "notice" => Some("info"),
            "debug" | "trace" | "verbose" | "fine" => Some("debug"),
            _ => None,
        }
    };
    // Its level and a colon first, as compilers, test runners and shells write them
    let start = line.trim_start();
    let start_word: String = start.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let after = &start[start_word.len()..];
    let after = if after.starts_with('[') { after.find(']').map_or(after, |end| &after[end + 1..]) } else { after };
    let fatal_error = start_word.eq_ignore_ascii_case("fatal") && after.split(':').next().is_some_and(|rest| rest.trim().ends_with("error"));
    if (after.starts_with(':') || fatal_error)
        && !start_word.eq_ignore_ascii_case("failed")
        && let Some(level) = word(&start_word)
    {
        return Some(level);
    }
    // A level word on its own: bracketed, after `level=`, upper case, or a CSV line's quoted first field
    for token in line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '=' || c == '[' || c == ']' || c == '"' || c == ':')) {
        let bare = token.trim_matches(|c: char| c == '[' || c == ']' || c == '"' || c == ':');
        let bare = ["level=", "severity=", "lvl="].iter().find_map(|p| bare.strip_prefix(p)).unwrap_or(bare);
        let first_field = token.len() > 2 && token.starts_with('"') && token.ends_with('"') && start.strip_prefix(token).is_some_and(|rest| rest.starts_with(','));
        let marked = token.starts_with('[') || token.contains("level=") || token.contains("severity=") || token.contains("lvl=") || first_field || (bare.len() > 2 && bare.chars().all(|c| c.is_ascii_uppercase()));
        if marked && let Some(level) = word(bare) {
            return Some(level);
        }
    }
    ["Exception", "Traceback", "panicked at", "has overflowed its stack", "TerminatingError(", "non-zero exit code", "didn't exit successfully"]
        .iter()
        .any(|said| line.contains(said))
        .then_some("error")
}

/// A time at the start of a line (after a `[` perhaps): `2026-12-07 10:15:23`, ISO, Apache's.
fn leading_time(line: &str) -> Option<i64> {
    static TIME: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"^\[?(\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:[.,]\d+)?(?:Z|[+-]\d{2}:?\d{2})?|\d{2}/[A-Z][a-z]{2}/\d{4}:\d{2}:\d{2}:\d{2} [+-]\d{4})").expect("a time")
    });
    TIME.captures(line).and_then(|c| time_from(&c[1], ""))
}

/// A time as written, in `format` or the usual ways, as wall-clock milliseconds (its zone, if it says one, aside).
pub fn time_from(text: &str, format: &str) -> Option<i64> {
    let text = text.trim();
    let ms = |t: NaiveDateTime| t.and_utc().timestamp_millis();
    if !format.is_empty() {
        if let Ok(t) = NaiveDateTime::parse_from_str(text, format) {
            return Some(ms(t));
        }
        if let Ok(t) = chrono::DateTime::parse_from_str(text, format) {
            return Some(ms(t.naive_local()));
        }
        return NaiveDate::parse_from_str(text, format).ok().and_then(|d| d.and_hms_opt(0, 0, 0)).map(ms);
    }
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(&text.replacen(' ', "T", 1)) {
        return Some(ms(t.naive_local()));
    }
    let text = text.replace(',', ".");
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%m/%d/%y %H:%M:%S", "%m/%d/%Y %H:%M:%S", "%m/%d/%Y %I:%M:%S %p"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(&text, f) {
            return Some(ms(t));
        }
    }
    chrono::DateTime::parse_from_str(&text, "%d/%b/%Y:%H:%M:%S %z").ok().map(|t| ms(t.naive_local()))
}

/// The values of a CSV record at the start of `text`, quotes as CSV has them (a quoted value may hold commas, line
/// ends and doubled quotes), and how many bytes it took.
pub fn csv_record(text: &str) -> (Vec<String>, usize) {
    let mut values = Vec::new();
    let mut value = String::new();
    let mut quoted = false;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' if quoted => {
                if chars.peek().is_some_and(|(_, n)| *n == '"') {
                    value.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            }
            '"' if value.is_empty() => quoted = true,
            ',' if !quoted => values.push(std::mem::take(&mut value)),
            '\n' | '\r' if !quoted => {
                values.push(value);
                return (values, at);
            }
            c => value.push(c),
        }
    }
    values.push(value);
    (values, text.len())
}

/// A project's own formats (none saved: none).
fn project_formats(root: &Path) -> Result<Vec<LogFormat>, String> {
    project_formats_read(root).map(|(formats, _)| formats)
}

/// A project's own formats with the hash of the file they were read from.
fn project_formats_read(root: &Path) -> Result<(Vec<LogFormat>, String), String> {
    super::whole_files::read_json::<Formats>(root, FORMATS_FILE).map(|(f, hash)| (f.formats, hash))
}

/// Every format a project can use: its own, then the built-in ones it doesn't replace.
pub(crate) fn all_formats(root: &Path) -> Result<Vec<LogFormat>, String> {
    let own = project_formats(root)?;
    let built: Vec<LogFormat> = built_in().into_iter().filter(|b| !own.iter().any(|o| o.id == b.id)).collect();
    Ok(own.into_iter().chain(built).collect())
}

/// The open project's formats and the built-in ones, with the hash of the project's file, which a save is sent with.
pub fn logs_formats(app: &AppCtx) -> Result<Value, String> {
    let root = logs::root(app)?;
    let (project, hash) = project_formats_read(&root)?;
    Ok(json!({ "project": project, "builtIn": built_in(), "file": FORMATS_FILE, "hash": hash }))
}

/// Saves the open project's own formats, each checked, unless the file changed since `base` was read
/// (`whole_files`). The new hash.
pub fn logs_save_formats(app: &AppCtx, formats: Vec<LogFormat>, base: &super::whole_files::Base) -> Result<String, String> {
    let mut ids = std::collections::HashSet::new();
    for f in &formats {
        if f.id.trim().is_empty() || !ids.insert(f.id.clone()) {
            return Err(String::from("Each log format needs an id of its own."));
        }
    }
    let all: Vec<LogFormat> = formats.iter().cloned().chain(built_in().into_iter().filter(|b| !ids.contains(&b.id))).collect();
    for f in &formats {
        Reader::of(&whole(&f.id, &all, 0)?)?;
    }
    super::whole_files::save_json(&logs::root(app)?, FORMATS_FILE, &Formats { formats }, base)
}

// ---------------------------------------------------------------------------------------------------------------------
// Reports

/// A saved search: what it finds, over how long, counted by what.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Report {
    pub name: String,
    pub query: Query,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reports {
    pub reports: Vec<Report>,
}

/// The open project's saved reports with the hash of the file they were read from, which a save is sent with.
pub fn logs_reports(app: &AppCtx) -> Result<super::whole_files::Read<Reports>, String> {
    let (value, hash) = super::whole_files::read_json(&logs::root(app)?, REPORTS_FILE)?;
    Ok(super::whole_files::Read { value, hash })
}

/// Saves the open project's reports, each named, unless the file changed since `base` was read (`whole_files`). The
/// new hash.
pub fn logs_save_reports(app: &AppCtx, reports: Reports, base: &super::whole_files::Base) -> Result<String, String> {
    if reports.reports.iter().any(|r| r.name.trim().is_empty()) {
        return Err(String::from("Each report needs a name."));
    }
    super::whole_files::save_json(&logs::root(app)?, REPORTS_FILE, &reports, base)
}

// ---------------------------------------------------------------------------------------------------------------------
// The index

/// An entry of a log: when (wall clock, milliseconds), its fields, and its text.
#[derive(Clone, Debug)]
pub struct Entry {
    pub t: i64,
    pub fields: Vec<(Arc<str>, Box<str>)>,
    pub text: Box<str>,
}

impl Entry {
    fn field(&self, name: &str) -> Option<&str> {
        self.fields.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| &**v)
    }

    /// About how many bytes it holds in memory.
    fn held(&self) -> usize {
        std::mem::size_of::<Entry>() + self.text.len() + self.fields.iter().map(|(_, v)| v.len() + std::mem::size_of::<(Arc<str>, Box<str>)>()).sum::<usize>()
    }

    /// Its line in the index's file.
    fn line(&self) -> String {
        json!({ "t": self.t, "f": self.fields.iter().map(|(k, v)| [&**k, &**v]).collect::<Vec<_>>(), "x": &*self.text }).to_string()
    }
}

/// Lets the oldest of `entries` go until no more than `MOST_ENTRIES` are left, holding no more than `share` bytes
/// (`held`, kept right): whether any went.
fn let_oldest_go(entries: &mut Vec<Entry>, held: &mut usize, share: usize) -> bool {
    let mut gone = 0;
    let mut freed = 0;
    while gone < entries.len() && (entries.len() - gone > MOST_ENTRIES || held.saturating_sub(freed) > share) {
        freed += entries[gone].held();
        gone += 1;
    }
    entries.drain(..gone);
    *held = held.saturating_sub(freed);
    gone > 0
}

/// A file read so far: how far, and its first bytes' hash (and how many), which know it if it moves.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct FileState {
    offset: u64,
    head: String,
    head_len: u64,
}

/// What's been read of a source, kept beside its entries.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SourceState {
    /// The source, its format and the project's trust as they were read with; a change reads it again from the start.
    config: String,
    files: BTreeMap<String, FileState>,
}

/// A source's index: its entries and how it's going.
#[derive(Default)]
struct SourceIndex {
    name: String,
    entries: RwLock<Vec<Entry>>,
    /// The bytes `entries` hold (`Entry::held`), changed only with `entries` locked for writing.
    held: std::sync::atomic::AtomicUsize,
    status: Mutex<String>,
    stop: AtomicBool,
    /// Its thread has ended.
    ended: AtomicBool,
    config: String,
}

impl SourceIndex {
    fn set_status(&self, status: impl Into<String>) {
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = status.into();
    }
}

/// The indexes of the open project's sources: its root, each source by id, and this computer's offset from UTC (for
/// entries without a time of their own).
#[derive(Default)]
pub struct LogIndexState {
    root: Mutex<String>,
    sources: Mutex<HashMap<String, Arc<SourceIndex>>>,
    offset_ms: Arc<AtomicI64>,
    /// How many sources are indexed now, which `MOST_HELD` is shared between.
    indexed: Arc<std::sync::atomic::AtomicUsize>,
    /// The last run started on each index's files, by its entries file, whichever project or placeholder has
    /// replaced it in `sources` since: a run started on the same files waits for it to end.
    running: Mutex<HashMap<PathBuf, Arc<SourceIndex>>>,
}

/// Where the open project's index is kept.
fn index_dir(app: &AppCtx, root: &Path) -> Result<PathBuf, String> {
    use sha2::Digest;
    let hash = sha2::Sha256::digest(root.to_string_lossy().as_bytes());
    let name: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    Ok(app.data_dir()?.join("log-index").join(name))
}

/// A source id as a file name of its own: the id when it's lower-case letters, digits, `-` and `_`, else those of
/// it with a hash of the whole id, so two ids never share a file (`a/b` and `a_b` did, as `App` and `app` do where
/// names' case is ignored, and the second one's index waited for the first's for ever).
fn file_of(id: &str) -> String {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
    if !id.is_empty() && id.len() <= 80 && id.chars().all(plain) {
        return id.to_string();
    }
    use sha2::Digest;
    let hash: String = sha2::Sha256::digest(id.as_bytes()).iter().take(6).map(|b| format!("{b:02x}")).collect();
    let kept: String = id.chars().map(|c| c.to_ascii_lowercase()).map(|c| if plain(c) { c } else { '_' }).take(60).collect();
    format!("{kept}.{hash}")
}

/// Removes the index files in `dir` of sources that aren't in `wanted` any more (no longer indexed, or removed from
/// the project): what was read of their logs isn't left on the disk for good.
fn forget_unwanted(dir: &Path, wanted: &std::collections::HashSet<String>) {
    let names: std::collections::HashSet<String> = wanted.iter().map(|id| file_of(id)).collect();
    let Ok(read) = std::fs::read_dir(dir) else { return };
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let source = [".jsonl.tmp", ".jsonl", ".state.json"].iter().find_map(|end| name.strip_suffix(end));
        if source.is_some_and(|source| !names.contains(source)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Starts indexing each source of the open project marked `index` (and stops what isn't, or belongs to a project no
/// longer open), `offset` minutes east of UTC for entries with no time of their own. Says how each is going.
pub fn logs_index(app: &AppCtx, offset: i64) -> Result<Value, String> {
    let root = logs::root(app)?;
    let settings = logs::log_settings(app)?;
    let formats = all_formats(&root)?;
    let state = app.state::<LogIndexState>();
    state.offset_ms.store(offset * 60_000, Ordering::Relaxed);
    let root_name = root.to_string_lossy().to_string();
    let mut sources = state.sources.lock().map_err(|_| String::from("The log index is busy."))?;
    {
        let mut kept_root = state.root.lock().unwrap_or_else(|e| e.into_inner());
        if *kept_root != root_name {
            for index in sources.values() {
                index.stop.store(true, Ordering::Relaxed);
            }
            sources.clear();
            *kept_root = root_name.clone();
        }
    }
    let dir = index_dir(app, &root)?;
    let within = logs::kept_within(app, &root);
    let home = crate::os::of(app).home();
    let mut wanted = std::collections::HashSet::new();
    // (Before any run starts, so each keeps to its share from its first batch)
    state.indexed.store(settings.sources.iter().filter(|s| s.index).count(), Ordering::Relaxed);
    for source in settings.sources.iter().filter(|s| s.index) {
        wanted.insert(source.id.clone());
        // (Opening a project indexes its sources: an untrusted one's never reach outside it)
        if within.is_some() && logs::reaches_outside(&root, home.as_deref(), source) {
            let index = Arc::new(SourceIndex { name: source.name.clone(), ..Default::default() });
            index.set_status(logs::OUTSIDE_UNTRUSTED);
            if let Some(old) = sources.insert(source.id.clone(), index) {
                old.stop.store(true, Ordering::Relaxed);
            }
            continue;
        }
        let format_id = if source.format.is_empty() { "plain" } else { &source.format };
        let config = (|| -> Result<(String, Reader), String> {
            let format = whole(format_id, &formats, 0)?;
            let reader = Reader::of(&format)?;
            // (With the project's trust: a run started before it changed reads again, inside the project or not)
            let config = serde_json::to_string(&(source, &format, &within)).map_err(|e| e.to_string())?;
            Ok((config, reader))
        })();
        let (config, reader) = match config {
            Ok(c) => c,
            Err(err) => {
                let index = Arc::new(SourceIndex { name: source.name.clone(), ..Default::default() });
                index.set_status(err);
                if let Some(old) = sources.insert(source.id.clone(), index) {
                    old.stop.store(true, Ordering::Relaxed);
                }
                continue;
            }
        };
        if sources.get(&source.id).is_some_and(|s| s.config == config && !s.stop.load(Ordering::Relaxed)) {
            continue;
        }
        let index = Arc::new(SourceIndex { name: source.name.clone(), config: config.clone(), ..Default::default() });
        index.set_status("Starting…");
        if let Some(old) = sources.insert(source.id.clone(), index.clone()) {
            old.stop.store(true, Ordering::Relaxed);
        }
        // (A run on the same files may be mid-read, though another took its place since (a source that couldn't be
        // read, another project opened): this one waits for it to end, so the two never write the same files)
        let entries_file = dir.join(format!("{}.jsonl", file_of(&source.id)));
        let previous = {
            let mut running = state.running.lock().unwrap_or_else(|e| e.into_inner());
            running.retain(|_, run| !run.ended.load(Ordering::Relaxed));
            running.insert(entries_file.clone(), index.clone())
        };
        let run = Run {
            previous,
            app: app.clone(),
            index,
            reader,
            source: source.clone(),
            root: root.clone(),
            home: home.clone(),
            within: within.clone(),
            entries_file,
            state_file: dir.join(format!("{}.state.json", file_of(&source.id))),
            config,
            offset_ms: state.offset_ms.clone(),
            indexed: state.indexed.clone(),
        };
        match source.kind {
            SourceKind::File | SourceKind::Folder => logs::spawn_named("log-index", move || run.local()),
            SourceKind::Plugin => logs::spawn_named("log-index-plugin", move || run.plugin()),
            SourceKind::Ssh => {
                let os = crate::os::of(app);
                logs::spawn_named("log-index-ssh", move || run.ssh(os.as_ref()));
            }
        }
    }
    sources.retain(|id, index| {
        let keep = wanted.contains(id);
        if !keep {
            index.stop.store(true, Ordering::Relaxed);
        }
        keep
    });
    forget_unwanted(&dir, &wanted);
    // (Sources added since: those indexed before let their oldest go to their smaller share now, not at their next
    // batch, which a quiet log may never have)
    let share = share_of(state.indexed.load(Ordering::Relaxed));
    for index in sources.values() {
        let mut entries = index.entries.write().unwrap_or_else(|e| e.into_inner());
        let mut held = index.held.load(Ordering::Relaxed);
        if let_oldest_go(&mut entries, &mut held, share) {
            index.held.store(held, Ordering::Relaxed);
        }
    }
    Ok(status_of(&sources))
}

fn status_of(sources: &HashMap<String, Arc<SourceIndex>>) -> Value {
    let mut out: Vec<Value> = sources
        .iter()
        .map(|(id, s)| json!({ "source": id, "name": s.name, "entries": s.entries.read().map(|e| e.len()).unwrap_or(0), "status": s.status.lock().map(|s| s.clone()).unwrap_or_default() }))
        .collect();
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Value::Array(out)
}

/// Entries being put together from lines: the one not ended yet, where it started, and when its file last grew.
struct Parser {
    pending: String,
    pending_from: u64,
    partial: Vec<u8>,
    /// A line longer than `MOST_ENTRY` was cut: the rest of it is let go, up to its end.
    cutting: bool,
    grew: Instant,
}

impl Default for Parser {
    fn default() -> Self {
        Parser { pending: String::new(), pending_from: 0, partial: Vec::new(), cutting: false, grew: Instant::now() }
    }
}

/// A source being indexed.
struct Run {
    app: AppCtx,
    index: Arc<SourceIndex>,
    reader: Reader,
    source: LogSource,
    root: PathBuf,
    home: Option<PathBuf>,
    /// An untrusted project's folder, which every file read must be in, links followed.
    within: Option<PathBuf>,
    entries_file: PathBuf,
    state_file: PathBuf,
    config: String,
    offset_ms: Arc<AtomicI64>,
    /// How many sources are indexed (`LogIndexState::indexed`).
    indexed: Arc<std::sync::atomic::AtomicUsize>,
    /// The run of the same source it replaced, which it waits for to end.
    previous: Option<Arc<SourceIndex>>,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.index.ended.store(true, Ordering::Relaxed);
    }
}

impl Run {
    /// Stopped, or its project is no longer the one open.
    fn stopped(&self) -> bool {
        self.index.stop.load(Ordering::Relaxed) || logs::root(&self.app).ok().as_ref() != Some(&self.root)
    }

    /// Waits for the run this one replaced to end (its last batch kept), so the two never write the index's files at
    /// once; false when this one is stopped first.
    fn waited(&self) -> bool {
        if let Some(previous) = &self.previous
            && !previous.ended.load(Ordering::Relaxed)
        {
            self.index.set_status("Waiting for the last read to stop…");
            while !previous.ended.load(Ordering::Relaxed) {
                if self.stopped() {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            self.index.set_status("Starting…");
        }
        !self.stopped()
    }

    /// The source's state and entries kept from before, unless it was read another way.
    fn load(&self) -> SourceState {
        let state: SourceState = std::fs::read_to_string(&self.state_file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        if state.config != self.config {
            let _ = std::fs::remove_file(&self.entries_file);
            return SourceState { config: self.config.clone(), files: BTreeMap::new() };
        }
        let mut names: HashMap<String, Arc<str>> = HashMap::new();
        let mut entries = Vec::new();
        let mut held = 0usize;
        let share = self.share();
        if let Ok(file) = std::fs::File::open(&self.entries_file) {
            for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                let fields = v["f"].as_array().into_iter().flatten().filter_map(|p| {
                    let (k, val) = (p.get(0)?.as_str()?, p.get(1)?.as_str()?);
                    let k = names.entry(k.to_string()).or_insert_with(|| Arc::from(k)).clone();
                    Some((k, Box::from(val)))
                });
                let entry = Entry { t: v["t"].as_i64().unwrap_or(0), fields: fields.collect(), text: Box::from(v["x"].as_str().unwrap_or_default()) };
                held += entry.held();
                entries.push(entry);
                // (A file written before there was a limit may hold more than is kept)
                if held > share + share / 4 {
                    let_oldest_go(&mut entries, &mut held, share);
                }
            }
        }
        let_oldest_go(&mut entries, &mut held, share);
        let mut kept = self.index.entries.write().unwrap_or_else(|e| e.into_inner());
        *kept = entries;
        self.index.held.store(held, Ordering::Relaxed);
        drop(kept);
        state
    }

    /// This source's share of `MOST_HELD` now.
    fn share(&self) -> usize {
        share_of(self.indexed.load(Ordering::Relaxed))
    }

    fn save(&self, state: &SourceState) {
        if let Ok(text) = serde_json::to_string(state) {
            let _ = crate::common::write_atomic(&self.state_file, text.as_bytes());
        }
    }

    /// Writes the index's file again with only `entries`, a line at a time to a file beside it that then takes its
    /// place (the whole of it was built in memory first, as much again as the index).
    fn write_again(&self, entries: &[Entry]) -> std::io::Result<()> {
        let beside = self.entries_file.with_extension("jsonl.tmp");
        let written = (|| {
            let mut file = std::io::BufWriter::new(std::fs::File::create(&beside)?);
            for entry in entries {
                file.write_all(entry.line().as_bytes())?;
                file.write_all(b"\n")?;
            }
            file.into_inner().map_err(|err| err.into_error())?.sync_all()?;
            std::fs::rename(&beside, &self.entries_file)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&beside);
        }
        written
    }

    /// Keeps a batch: its entries written to the index's file, then `state` (how far it's read, when it changed)
    /// saved, and only then the entries put where searches see them, letting the oldest go past `MOST_ENTRIES` or
    /// its share of `MOST_HELD` bytes. (In
    /// that order, a search that sees them can never be ahead of what's saved: reading again after a restart starts
    /// past them, 2026-12-07, when a search saw entries whose state wasn't saved yet and CI's read started again
    /// from the start.)
    fn keep(&self, new: Vec<Entry>, state: Option<&SourceState>) {
        if !new.is_empty() {
            if let Some(dir) = self.entries_file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&self.entries_file) {
                let text: String = new.iter().map(|e| e.line() + "\n").collect();
                let _ = file.write_all(text.as_bytes());
            }
        }
        if let Some(state) = state {
            self.save(state);
        }
        if new.is_empty() {
            return;
        }
        let mut entries = self.index.entries.write().unwrap_or_else(|e| e.into_inner());
        let mut held = self.index.held.load(Ordering::Relaxed) + new.iter().map(Entry::held).sum::<usize>();
        entries.extend(new);
        // (Only once a quarter over, so the file isn't written again for every batch)
        let share = self.share();
        if (entries.len() > MOST_ENTRIES + MOST_ENTRIES / 4 || held > share + share / 4) && let_oldest_go(&mut entries, &mut held, share) {
            let _ = self.write_again(&entries);
        }
        self.index.held.store(held, Ordering::Relaxed);
    }

    /// An entry from its text.
    fn entry(&self, names: &mut HashMap<String, Arc<str>>, text: &str) -> Entry {
        let mut text = text.trim_end_matches(['\r', '\n']).to_string();
        if text.len() > MOST_ENTRY {
            let mut cut = MOST_ENTRY;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
            text.push('…');
        }
        let (fields, t) = self.reader.read(&text);
        let t = t.unwrap_or_else(|| chrono::Utc::now().timestamp_millis() + self.offset_ms.load(Ordering::Relaxed));
        let fields = fields.into_iter().map(|(k, v)| (names.entry(k.clone()).or_insert_with(|| Arc::from(k.as_str())).clone(), Box::from(v.as_str()))).collect();
        Entry { t, fields, text: Box::from(text) }
    }

    /// Takes `bytes` read at `from` into entries: whole lines only, an entry ended when the next starts.
    fn take(&self, parser: &mut Parser, names: &mut HashMap<String, Arc<str>>, from: u64, bytes: &[u8], out: &mut Vec<Entry>) {
        let mut at = from - parser.partial.len() as u64;
        // (Gone through from `done` on and let go once at the end: let go line by line, all that's left was moved down for
        // each line of it)
        let mut partial = std::mem::take(&mut parser.partial);
        partial.extend_from_slice(bytes);
        let mut done = 0;
        loop {
            let rest = &partial[done..];
            let newline = rest.iter().position(|b| *b == b'\n');
            if parser.cutting {
                // (The rest of a line too long to keep, let go: a file writing no line ends never fills memory)
                let end = newline.map_or(rest.len(), |end| end + 1);
                done += end;
                at += end as u64;
                parser.cutting = newline.is_none();
                if parser.cutting {
                    break;
                }
                continue;
            }
            let end = match newline {
                Some(end) => end,
                None if rest.len() > MOST_ENTRY => {
                    parser.cutting = true;
                    rest.len() - 1
                }
                None => break,
            };
            let raw = &rest[..=end];
            done += raw.len();
            let line = String::from_utf8_lossy(raw);
            let line = line.trim_end_matches(['\r', '\n']);
            let starts_at = at;
            at += raw.len() as u64;
            if self.reader.skip.as_ref().is_some_and(|re| re.is_match(line)) {
                if parser.pending.is_empty() {
                    parser.pending_from = at;
                }
                continue;
            }
            if self.reader.starts(line) || parser.pending.is_empty() {
                if !parser.pending.is_empty() {
                    out.push(self.entry(names, &parser.pending));
                }
                parser.pending = line.to_string();
                parser.pending_from = starts_at;
            } else if parser.pending.len() < MOST_ENTRY {
                parser.pending.push('\n');
                parser.pending.push_str(line);
            }
        }
        partial.drain(..done);
        parser.partial = partial;
        if !bytes.is_empty() {
            parser.grew = Instant::now();
        }
    }

    /// Ends the entry waiting for more lines once its file has stopped growing a while.
    fn flush(&self, parser: &mut Parser, names: &mut HashMap<String, Arc<str>>, out: &mut Vec<Entry>, now: bool) {
        if !parser.pending.is_empty() && (now || parser.grew.elapsed() >= PENDING_WAIT) {
            out.push(self.entry(names, &std::mem::take(&mut parser.pending)));
        }
    }

    /// How far a file has been taken into entries: up to the entry waiting for more, else all read.
    fn kept(parser: &Parser, read: u64) -> u64 {
        if parser.pending.is_empty() { read - parser.partial.len() as u64 } else { parser.pending_from }
    }

    /// Indexes a file or a folder's every matching file of this computer, until stopped.
    fn local(self) {
        if !self.waited() {
            return;
        }
        let mut state = self.load();
        let path = logs::local_path(&self.root, self.home.as_deref(), &self.source.path);
        let mut parsers: HashMap<String, (Parser, u64)> = HashMap::new();
        // Each file's size and time when last looked at: with both as they were it's the same file, its start not read
        // again (every file's was, twice a second)
        let mut looked: HashMap<String, (u64, std::time::SystemTime)> = HashMap::new();
        let mut names = HashMap::new();
        while !self.stopped() {
            let files = match self.source.kind {
                SourceKind::Folder => logs::matching(&path, &self.source.pattern),
                _ => if path.is_file() { vec![path.clone()] } else { Vec::new() },
            };
            let files: Vec<PathBuf> = files.into_iter().filter(|file| self.within.as_deref().is_none_or(|w| logs::stays_within(w, file))).collect();
            if files.is_empty() {
                self.index.set_status(format!("Waiting for {}.", path.display()));
            }
            let old = std::mem::take(&mut state.files);
            let mut busy = false;
            let mut out = Vec::new();
            for file in &files {
                let key = file.to_string_lossy().to_string();
                let meta = std::fs::metadata(file).ok();
                let len = meta.as_ref().map_or(0, |m| m.len());
                let now = meta.and_then(|m| Some((m.len(), m.modified().ok()?)));
                let unchanged = now.is_some() && looked.get(&key).copied() == now;
                match now {
                    Some(now) => looked.insert(key.clone(), now),
                    None => looked.remove(&key),
                };
                let same = |s: &FileState| len >= s.offset && head(file, s.head_len).is_some_and(|h| h == s.head);
                let mut fs = match old.get(&key).filter(|s| unchanged || same(s)) {
                    Some(s) => s.clone(),
                    None => {
                        // (Read again from its start, unless it's a file read before under another name)
                        parsers.remove(&key);
                        old.values().find(|s| s.head_len > 0 && same(s)).cloned().unwrap_or_default()
                    }
                };
                let (parser, read) = parsers.entry(key.clone()).or_insert_with(|| (Parser::default(), fs.offset));
                if *read < fs.offset || *read > len {
                    *parser = Parser::default();
                    *read = fs.offset;
                }
                if len > *read {
                    match logs::read_from(file, *read, len.min(*read + MOST_READ)) {
                        Ok(bytes) => {
                            let from = *read;
                            *read += bytes.len() as u64;
                            self.take(parser, &mut names, from, &bytes, &mut out);
                            busy |= *read < len;
                        }
                        Err(err) => self.index.set_status(format!("{} can't be read: {err}", file.display())),
                    }
                }
                self.flush(parser, &mut names, &mut out, false);
                fs.offset = Run::kept(parser, *read);
                if fs.head_len < HEAD && len > fs.head_len {
                    fs.head_len = len.min(HEAD);
                    fs.head = head(file, fs.head_len).unwrap_or_default();
                }
                state.files.insert(key, fs);
            }
            parsers.retain(|k, _| state.files.contains_key(k));
            looked.retain(|k, _| state.files.contains_key(k));
            let changed = !out.is_empty() || state.files != old;
            self.keep(out, changed.then_some(&state));
            let count = self.index.entries.read().map(|e| e.len()).unwrap_or(0);
            if !files.is_empty() {
                self.index.set_status(format!("{} {} entries{}.", if busy { "Reading:" } else { "Up to date:" }, crate::common::thousands(count as u64), if files.len() > 1 { format!(" from {} files", files.len()) } else { String::new() }));
            }
            if !busy {
                std::thread::sleep(EVERY);
            }
        }
    }

    /// Indexes a plugin's log: from the cursor kept, its new lines every `PLUGIN_EVERY`, until stopped.
    fn plugin(self) {
        if !self.waited() {
            return;
        }
        let mut state = self.load();
        let key = format!("plugin:{}:{}", self.source.plugin, self.source.path);
        let mut cursor = state.files.get(&key).map(|f| f.head.clone()).unwrap_or_default();
        let mut read = state.files.get(&key).map(|f| f.offset).unwrap_or(0);
        let mut parser = Parser { pending_from: read, ..Default::default() };
        let mut names = HashMap::new();
        self.index.set_status(format!("Reading {} through {}.", self.source.path, self.source.plugin));
        while !self.stopped() {
            match crate::app::block_on(crate::plugins::commands::log_lines_in(&self.app, &self.source.plugin, self.source.path.trim(), &cursor)) {
                Ok((lines, next)) => {
                    let mut out = Vec::new();
                    if !lines.is_empty() {
                        let mut bytes = lines.join("\n").into_bytes();
                        bytes.push(b'\n');
                        let at = read;
                        read += bytes.len() as u64;
                        self.take(&mut parser, &mut names, at, &bytes, &mut out);
                    }
                    self.flush(&mut parser, &mut names, &mut out, false);
                    cursor = next;
                    let changed = !out.is_empty();
                    if changed {
                        state.files.insert(key.clone(), FileState { offset: Run::kept(&parser, read), head: cursor.clone(), head_len: 0 });
                    }
                    self.keep(out, changed.then_some(&state));
                    let count = self.index.entries.read().map(|e| e.len()).unwrap_or(0);
                    self.index.set_status(format!("Up to date: {} entries from {} through {}.", crate::common::thousands(count as u64), self.source.path, self.source.plugin));
                }
                Err(err) => self.index.set_status(format!("{} couldn't be read: {err}", self.source.path)),
            }
            let asked = std::time::Instant::now();
            while !self.stopped() && asked.elapsed() < logs::PLUGIN_EVERY {
                std::thread::sleep(EVERY);
            }
        }
    }

    /// Indexes a server's file through ssh (`tail -c +N -F`, from where it was left), until stopped or ssh ends.
    fn ssh(self, os: &dyn crate::os::Os) {
        if !self.waited() {
            return;
        }
        let mut state = self.load();
        let key = format!("ssh:{}", self.source.path);
        let from = state.files.get(&key).map(|f| f.offset).unwrap_or(0);
        let spec = match logs::ssh_spec(&self.app, &self.source, &format!("tail -c +{} -F -- {}", from + 1, logs::quoted(self.source.path.trim()))) {
            Ok(spec) => spec,
            Err(err) => return self.index.set_status(err),
        };
        let mut started = match os.start_blocking(&spec) {
            Ok(started) => started,
            Err(err) => return self.index.set_status(format!("ssh couldn't be started: {err}. Is OpenSSH installed?")),
        };
        let (out, errors) = (started.stdout.take(), started.stderr.take());
        let restarted = Arc::new(AtomicBool::new(false));
        let said = Arc::new(Mutex::new(String::new()));
        std::thread::scope(|scope| {
            if let Some(errors) = errors {
                let (restarted, said) = (restarted.clone(), said.clone());
                scope.spawn(move || {
                    // (A line at a time, each cut at its longest: a server's error output may write no line ends)
                    logs::each_line(errors, |line| {
                        if line.contains("truncated") || line.contains("has been replaced") {
                            restarted.store(true, Ordering::Relaxed);
                        }
                        *said.lock().unwrap_or_else(|e| e.into_inner()) = line;
                    });
                });
            }
            // (Only so much waits to be taken: a server sending faster than its lines are read is made to wait, not
            // kept in memory)
            let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(64);
            if let Some(out) = out {
                scope.spawn(move || {
                    let mut out = std::io::BufReader::new(out);
                    loop {
                        let got = match out.fill_buf() {
                            Ok([]) | Err(_) => break,
                            Ok(got) => got.to_vec(),
                        };
                        out.consume(got.len());
                        if tx.send(got).is_err() {
                            break;
                        }
                    }
                });
            } else {
                drop(tx);
            }
            let mut parser = Parser { pending_from: from, ..Default::default() };
            let mut read = from;
            let mut names = HashMap::new();
            self.index.set_status(format!("Reading {} on {}.", self.source.path, self.source.host));
            loop {
                let mut out = Vec::new();
                let mut ended = false;
                loop {
                    match rx.recv_timeout(EVERY) {
                        Ok(bytes) => {
                            if restarted.swap(false, Ordering::Relaxed) {
                                self.flush(&mut parser, &mut names, &mut out, true);
                                parser = Parser::default();
                                read = 0;
                            }
                            let at = read;
                            read += bytes.len() as u64;
                            self.take(&mut parser, &mut names, at, &bytes, &mut out);
                            if out.len() > 10_000 || self.stopped() {
                                break;
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                            ended = true;
                            break;
                        }
                    }
                }
                self.flush(&mut parser, &mut names, &mut out, ended);
                let saved = Run::kept(&parser, read);
                let changed = !out.is_empty();
                if changed {
                    state.files.insert(key.clone(), FileState { offset: saved, ..Default::default() });
                }
                self.keep(out, changed.then_some(&state));
                if changed {
                    let count = self.index.entries.read().map(|e| e.len()).unwrap_or(0);
                    self.index.set_status(format!("Up to date: {} entries from {} on {}.", crate::common::thousands(count as u64), self.source.path, self.source.host));
                }
                if self.stopped() || ended {
                    break;
                }
            }
            started.process.kill();
        });
        let _ = started.process.wait();
        if !self.stopped() {
            let said = said.lock().map(|s| s.clone()).unwrap_or_default();
            self.index.set_status(if said.is_empty() { String::from("ssh ended.") } else { format!("ssh ended: {said}") });
        }
    }
}

/// The hash of `file`'s first `len` bytes (none when it's shorter).
fn head(file: &Path, len: u64) -> Option<String> {
    use sha2::Digest;
    if len == 0 {
        return Some(String::new());
    }
    let bytes = logs::read_from(file, 0, len).ok().filter(|b| b.len() as u64 == len)?;
    Some(sha2::Sha256::digest(&bytes).iter().take(16).map(|b| format!("{b:02x}")).collect())
}

// ---------------------------------------------------------------------------------------------------------------------
// Questions

/// What to find, over how long, and how to count it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Query {
    /// Words found anywhere, `field:value` (a field holding it), `field=value` (exactly it), `field:*` (any value),
    /// `-word` (not it), and
    /// "quoted words" together.
    pub search: String,
    /// The sources searched (none: every indexed one).
    pub sources: Vec<String>,
    /// Only the last so many minutes (before `to`, else now).
    pub minutes: Option<u64>,
    /// From and to, wall clock milliseconds.
    pub from: Option<i64>,
    pub to: Option<i64>,
    /// The field counted by ("" for none).
    pub group: String,
    /// `hour`, `day`, `week` or `month`, counted over time ("" for none).
    pub bucket: String,
    /// The most entries given back.
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
enum Term {
    Text(String),
    Has(String, String),
    Is(String, String),
    Not(Box<Term>),
}

/// The terms of a search. Inside quotes, `""` is a quote in the value, as in CSV (2026-12-09: every quote flipped
/// quoting, so a value with quotes in it, drilled into from a count, found nothing).
fn terms(search: &str) -> Vec<Term> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut chars = search.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                word.push('"');
            }
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    static FIELD: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"^([A-Za-z_@][\w.@-]*)([:=])(.+)$").expect("a field term"));
    words
        .into_iter()
        .map(|w| {
            let (not, w) = match w.strip_prefix('-') {
                Some(rest) if !rest.is_empty() => (true, rest.to_string()),
                _ => (false, w),
            };
            let term = match FIELD.captures(&w) {
                Some(c) if &c[2] == ":" => Term::Has(c[1].to_string(), c[3].to_lowercase()),
                Some(c) => Term::Is(c[1].to_string(), c[3].to_lowercase()),
                None => Term::Text(w.to_lowercase()),
            };
            if not { Term::Not(Box::new(term)) } else { term }
        })
        .collect()
}

fn holds(haystack: &str, needle: &str) -> bool {
    if haystack.is_ascii() && needle.is_ascii() {
        needle.is_empty() || haystack.as_bytes().windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
    } else {
        haystack.to_lowercase().contains(needle)
    }
}

fn found(term: &Term, e: &Entry) -> bool {
    match term {
        Term::Text(t) => holds(&e.text, t),
        // (`field:*`: it has the field, with something in it)
        Term::Has(f, v) if v == "*" => e.field(f).is_some_and(|x| !x.trim().is_empty()),
        Term::Has(f, v) => e.field(f).is_some_and(|x| holds(x, v)),
        Term::Is(f, v) => e.field(f).is_some_and(|x| x.to_lowercase() == *v),
        Term::Not(t) => !found(t, e),
    }
}

/// The start of the hour, day, week (Monday) or month `t` is in, and its name.
pub fn bucket_of(t: i64, bucket: &str) -> Option<(i64, String)> {
    #[cfg(test)]
    BUCKETS_MADE.with(|made| made.set(made.get() + 1));
    let at = chrono::DateTime::from_timestamp_millis(t)?.naive_utc();
    let start = match bucket {
        "hour" => at.date().and_hms_opt(at.hour(), 0, 0)?,
        "day" => at.date().and_hms_opt(0, 0, 0)?,
        "week" => at.date().checked_sub_signed(chrono::Duration::days(at.weekday().num_days_from_monday() as i64))?.and_hms_opt(0, 0, 0)?,
        "month" => NaiveDate::from_ymd_opt(at.year(), at.month(), 1)?.and_hms_opt(0, 0, 0)?,
        _ => return None,
    };
    let name = match bucket {
        "hour" => start.format("%b %-d %H:00").to_string(),
        "day" => start.format("%b %-d").to_string(),
        "week" => start.format("Week of %b %-d").to_string(),
        _ => start.format("%b %Y").to_string(),
    };
    Some((start.and_utc().timestamp_millis(), name))
}

#[cfg(test)]
thread_local! {
    static BUCKETS_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The buckets from the one `first` is in to the one `last` is in, the newest `MOST_BUCKETS` of them, oldest first:
/// counted back from the last, so entries years apart never make a bucket for every hour between.
fn bucket_starts(first: i64, last: i64, bucket: &str) -> Vec<(i64, String)> {
    let Some((oldest, _)) = bucket_of(first, bucket) else { return Vec::new() };
    let mut starts: Vec<(i64, String)> = Vec::new();
    let mut at = bucket_of(last, bucket);
    while let Some((start, name)) = at {
        if start < oldest || starts.len() == MOST_BUCKETS {
            break;
        }
        starts.push((start, name));
        at = start.checked_sub(1).and_then(|before| bucket_of(before, bucket));
    }
    starts.reverse();
    starts
}

/// The indexes a query reads.
fn chosen(app: &AppCtx, query: &Query) -> Result<Vec<(String, Arc<SourceIndex>)>, String> {
    let root = logs::root(app)?.to_string_lossy().to_string();
    let state = app.state::<LogIndexState>();
    if *state.root.lock().unwrap_or_else(|e| e.into_inner()) != root {
        return Ok(Vec::new());
    }
    let sources = state.sources.lock().map_err(|_| String::from("The log index is busy."))?;
    let mut out: Vec<(String, Arc<SourceIndex>)> = sources.iter().filter(|(id, _)| query.sources.is_empty() || query.sources.contains(id)).map(|(id, s)| (id.clone(), s.clone())).collect();
    out.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    Ok(out)
}

/// The entries of the indexes a query reads, held for reading while it's answered.
type Held<'a> = Vec<(&'a str, std::sync::RwLockReadGuard<'a, Vec<Entry>>)>;

fn held(indexes: &[(String, Arc<SourceIndex>)]) -> Held<'_> {
    indexes.iter().map(|(id, index)| (id.as_str(), index.entries.read().unwrap_or_else(|e| e.into_inner()))).collect()
}

/// Runs `each` on every entry of `held` that `query` finds, with its source's id: the entries themselves, never
/// copies (a search finding a million entries copied each one to keep the few it shows).
fn each_found<'h>(app: &AppCtx, held: &'h Held<'_>, query: &Query, mut each: impl FnMut(&'h str, &'h Entry)) {
    let terms = terms(&query.search);
    let now = chrono::Utc::now().timestamp_millis() + app.state::<LogIndexState>().offset_ms.load(Ordering::Relaxed);
    let to = query.to.unwrap_or(i64::MAX);
    let from = match query.minutes {
        Some(m) => query.from.unwrap_or(i64::MIN).max(query.to.unwrap_or(now).saturating_sub(i64::try_from(m).unwrap_or(i64::MAX).saturating_mul(60_000))),
        None => query.from.unwrap_or(i64::MIN),
    };
    for (id, entries) in held {
        for e in entries.iter().filter(|e| e.t >= from && e.t <= to && terms.iter().all(|t| found(t, e))) {
            each(id, e);
        }
    }
}

/// A part with a logs search: its id, name, the search's terms, and its ticket links to a plugin's Create page.
type PartSearch = (String, String, Vec<Term>, Vec<Value>);

/// Whether a ticket link opens a plugin's page for a new ticket (`/plugin/{id}/create...`), which an entry's lines
/// can fill (`summary`, `description`).
fn creates_ticket(to: &str) -> bool {
    let path = to.split('?').next().unwrap_or_default();
    let mut parts = path.trim_start_matches('/').split('/');
    parts.next() == Some("plugin") && parts.next().is_some_and(|id| !id.is_empty()) && parts.next() == Some("create") && parts.next().is_none()
}

/// The project's parts with a logs search.
fn part_searches(app: &AppCtx) -> Vec<PartSearch> {
    let parts = crate::services::parts::parts_list(app).map(|p| p.parts).unwrap_or_default();
    parts
        .into_iter()
        .filter(|p| !p.logs.trim().is_empty())
        .map(|p| {
            let creates = p.tickets.iter().filter(|t| creates_ticket(&t.to)).map(|t| json!({ "name": t.name, "to": t.to })).collect();
            (p.id, p.name, terms(&p.logs), creates)
        })
        .collect()
}

/// The parts (`{id, name, newTickets: [{name, to}]}`) whose logs search finds `e`: an entry of a part's form leads
/// to its view, and to a new ticket filled with it.
fn parts_of(parts: &[PartSearch], e: &Entry) -> Vec<Value> {
    parts
        .iter()
        .filter(|(_, _, t, _)| !t.is_empty() && t.iter().all(|term| found(term, e)))
        .map(|(id, name, _, creates)| json!({ "id": id, "name": name, "newTickets": creates }))
        .collect()
}

/// An entry found and its source, ordered by nothing of its own (the time and the order found order it).
struct Shown<'h>(&'h str, &'h Entry);

impl PartialEq for Shown<'_> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl Eq for Shown<'_> {}
impl PartialOrd for Shown<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Shown<'_> {
    fn cmp(&self, _: &Self) -> std::cmp::Ordering {
        std::cmp::Ordering::Equal
    }
}

#[cfg(test)]
thread_local! {
    /// How many entries this thread's searches made into answers.
    static ENTRIES_SHOWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What `query` finds: how many, the newest (`limit`, 500 by default), counts by `group` and over time, the fields
/// seen, and how each source's index is going.
pub fn logs_query(app: &AppCtx, query: Query) -> Result<Value, String> {
    let parts = part_searches(app);
    let limit = query.limit.unwrap_or(500).min(MOST_SHOWN);
    let mut total = 0u64;
    // The newest `limit` found, the oldest of them on top to give way: by time, then the earlier found first
    let mut newest: std::collections::BinaryHeap<std::cmp::Reverse<(i64, std::cmp::Reverse<u64>, Shown<'_>)>> = std::collections::BinaryHeap::new();
    let mut groups: HashMap<String, (u64, i64, i64)> = HashMap::new();
    let mut fields: BTreeMap<String, u64> = BTreeMap::new();
    let mut times: Vec<(i64, String)> = Vec::new();
    let counting = !query.group.is_empty();
    let over_time = !query.bucket.is_empty();
    let indexes = chosen(app, &query)?;
    let held = held(&indexes);
    each_found(app, &held, &query, |id, e| {
        total += 1;
        for (k, _) in &e.fields {
            match fields.get_mut(&**k) {
                Some(count) => *count += 1,
                None => {
                    fields.insert(k.to_string(), 1);
                }
            }
        }
        let key = if counting { e.field(&query.group).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).unwrap_or_else(|| String::from("(none)")) } else { String::new() };
        if counting {
            let g = groups.entry(key.clone()).or_insert((0, i64::MAX, i64::MIN));
            g.0 += 1;
            g.1 = g.1.min(e.t);
            g.2 = g.2.max(e.t);
        }
        if over_time {
            times.push((e.t, key));
        }
        if limit > 0 {
            let found = std::cmp::Reverse((e.t, std::cmp::Reverse(total), Shown(id, e)));
            if newest.len() < limit {
                newest.push(found);
            } else if newest.peek().is_some_and(|oldest| found < *oldest) {
                newest.pop();
                newest.push(found);
            }
        }
    });
    // (Newest first; only these are copied)
    let shown: Vec<Value> = newest
        .into_sorted_vec()
        .into_iter()
        .map(|std::cmp::Reverse((t, _, Shown(source, e)))| {
            #[cfg(test)]
            ENTRIES_SHOWN.with(|shown| shown.set(shown.get() + 1));
            json!({ "t": t, "source": source, "fields": e.fields.iter().map(|(k, v)| [&**k, &**v]).collect::<Vec<_>>(), "text": &*e.text, "parts": parts_of(&parts, e) })
        })
        .collect();
    // (Let go before the sources' status is read, which reads their entries' count)
    drop(held);
    let mut groups: Vec<(String, (u64, i64, i64))> = groups.into_iter().collect();
    groups.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.cmp(&b.0)));
    // Over time: a series for each of the five groups counted most, and the rest together
    let series: Vec<String> = if counting {
        let mut s: Vec<String> = groups.iter().take(5).map(|g| g.0.clone()).collect();
        if groups.len() > 5 {
            s.push(String::from("Others"));
        }
        s
    } else {
        vec![String::from("Entries")]
    };
    let mut buckets: Vec<Value> = Vec::new();
    if over_time && !times.is_empty() {
        let first = times.iter().map(|t| t.0).min().unwrap_or(0);
        let last = times.iter().map(|t| t.0).max().unwrap_or(0);
        let starts = bucket_starts(first, last, &query.bucket);
        let mut counts = vec![vec![0u64; series.len()]; starts.len()];
        for (t, key) in &times {
            let i = starts.partition_point(|s| s.0 <= *t);
            if i == 0 {
                continue;
            }
            let s = if counting { series.iter().position(|s| s == key).unwrap_or(series.len() - 1) } else { 0 };
            counts[i - 1][s] += 1;
        }
        buckets = starts.into_iter().zip(counts).map(|((start, name), counts)| json!({ "at": start, "name": name, "counts": counts })).collect();
    }
    let sources = {
        let state = app.state::<LogIndexState>();
        let sources = state.sources.lock().map_err(|_| String::from("The log index is busy."))?;
        status_of(&sources)
    };
    Ok(json!({
        "total": total,
        "entries": shown,
        "groups": groups.into_iter().take(200).map(|(key, (count, first, last))| json!({ "key": key, "count": count, "first": first, "last": last })).collect::<Vec<_>>(),
        "series": series,
        "buckets": buckets,
        "fields": fields.into_keys().collect::<Vec<_>>(),
        "sources": sources,
    }))
}

/// `work` off the runtime's threads: a search reads up to a million entries.
pub async fn off_thread<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    crate::app::spawn_blocking(work).await.map_err(|err| format!("The log index stopped: {err}"))?
}

/// A CSV value: quoted when it holds a comma, a quote or a line end.
fn csv_value(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text.to_string() }
}

/// Every entry `query` finds as CSV, oldest first: its time, its source, and each field seen (in `columns`' order
/// first, if given), so a list (who was emailed) goes to a spreadsheet.
pub fn logs_query_csv(app: &AppCtx, query: Query, columns: Vec<String>) -> Result<String, String> {
    let indexes = chosen(app, &query)?;
    let held = held(&indexes);
    let mut found: Vec<(&str, &Entry)> = Vec::new();
    each_found(app, &held, &query, |id, e| found.push((id, e)));
    found.sort_by_key(|f| f.1.t);
    let mut names: Vec<String> = columns;
    for (_, e) in &found {
        for (k, _) in &e.fields {
            if !names.iter().any(|n| n == &**k) {
                names.push(k.to_string());
            }
        }
    }
    let mut out = String::from("time,source");
    for n in &names {
        out.push(',');
        out.push_str(&csv_value(n));
    }
    out.push_str("\r\n");
    for (source, e) in &found {
        let time = chrono::DateTime::from_timestamp_millis(e.t).map(|t| t.naive_utc().format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default();
        out.push_str(&time);
        out.push(',');
        out.push_str(&csv_value(source));
        for n in &names {
            out.push(',');
            out.push_str(&csv_value(e.field(n).unwrap_or_default()));
        }
        out.push_str("\r\n");
    }
    Ok(out)
}

/// The open project's file a log names (`/var/www/site/forms/contact.cfm` → `site/forms/contact.cfm`): the one
/// ending with the most of its path, so code on a server opens here.
pub fn logs_find_file(app: &AppCtx, path: String) -> Result<Option<String>, String> {
    let root = logs::root(app)?;
    let parts: Vec<&str> = path.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    let Some(name) = parts.last() else { return Ok(None) };
    let mut best: Option<(usize, String)> = None;
    let walker = ignore::WalkBuilder::new(&root).hidden(false).filter_entry(|e| e.file_name() != ".git").build();
    for entry in walker.flatten() {
        if !entry.file_type().is_some_and(|t| t.is_file()) || !entry.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(&root) else { continue };
        let rel_parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
        let same = rel_parts.iter().rev().zip(parts.iter().rev()).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
        if best.as_ref().is_none_or(|b| same > b.0) {
            best = Some((same, rel_parts.join("/")));
        }
    }
    Ok(best.map(|b| b.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::logs::LogSettings;

    fn project(dir: &Path) -> AppCtx {
        let (app, _) = crate::app::tests::test_app(dir);
        let root = dir.join("repo");
        std::fs::create_dir_all(&root).unwrap();
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = root.to_string_lossy().into_owned();
        app
    }

    fn reader(id: &str) -> Reader {
        Reader::of(&whole(id, &built_in(), 0).unwrap()).unwrap()
    }

    /// The query's answer, asked again until `done` says it's all there (the index reads on a thread of its own).
    fn answer_until(app: &AppCtx, query: &Query, done: impl Fn(&Value) -> bool) -> Value {
        let started = Instant::now();
        loop {
            let got = logs_query(app, query.clone()).unwrap();
            if done(&got) || started.elapsed() > Duration::from_secs(60) {
                return got;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Stops every index of the open project, so a test leaves no reading thread behind for the rest of the run.
    fn stop_all(app: &AppCtx) {
        for index in app.state::<LogIndexState>().sources.lock().unwrap().values() {
            index.stop.store(true, Ordering::Relaxed);
        }
    }

    fn field<'a>(entry: &'a Value, name: &str) -> Option<&'a str> {
        entry["fields"].as_array()?.iter().find(|p| p[0] == name).and_then(|p| p[1].as_str())
    }

    /// Entries years apart counted by the hour make only the newest `MOST_BUCKETS` buckets, never one for every hour
    /// between.
    #[test]
    fn buckets_years_apart_are_only_the_newest() {
        let first = time_from("2001-01-01 00:00:00", "").unwrap();
        let last = time_from("2026-12-09 15:42:00", "").unwrap();
        BUCKETS_MADE.with(|made| made.set(0));
        let starts = bucket_starts(first, last, "hour");
        assert!(BUCKETS_MADE.with(|made| made.get()) <= MOST_BUCKETS + 2, "made {}", BUCKETS_MADE.with(|made| made.get()));
        assert_eq!(starts.len(), MOST_BUCKETS);
        assert_eq!(starts.last().unwrap().1, "Dec 9 15:00", "the newest last");
        assert!(starts.windows(2).all(|w| w[0].0 < w[1].0), "oldest first");
        assert_eq!(bucket_starts(last, last, "day").len(), 1);
    }

    /// A search over more minutes than there are never panics.
    #[test]
    fn a_search_over_any_number_of_minutes_answers() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        for minutes in [u64::MAX, u64::MAX / 2, i64::MAX as u64] {
            let got = logs_query(&app, Query { minutes: Some(minutes), to: Some(-1_000), ..Default::default() }).unwrap();
            assert_eq!(got["total"], 0);
        }
    }

    /// A run of `source` in `app`'s open project, not started.
    fn run_of(app: &AppCtx, source: LogSource) -> Run {
        let root = logs::root(app).unwrap();
        let dir = index_dir(app, &root).unwrap();
        Run {
            app: app.clone(),
            index: Arc::new(SourceIndex::default()),
            reader: reader("plain"),
            root,
            home: None,
            within: None,
            entries_file: dir.join(format!("{}.jsonl", file_of(&source.id))),
            state_file: dir.join(format!("{}.state.json", file_of(&source.id))),
            source,
            config: String::new(),
            offset_ms: Arc::new(AtomicI64::new(0)),
            indexed: Arc::new(std::sync::atomic::AtomicUsize::new(1)),
            previous: None,
        }
    }

    /// A line with no end is taken cut at `MOST_ENTRY`, the rest of it let go up to its end: what's kept of it never
    /// grows with it, and the lines after are read as ever.
    #[test]
    fn a_line_with_no_end_never_fills_memory() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let run = run_of(&app, LogSource { id: String::from("app"), ..Default::default() });
        let (mut parser, mut names, mut out) = (Parser::default(), HashMap::new(), Vec::new());
        let chunk = vec![b'x'; 8 * 1024];
        let mut read = 0u64;
        for _ in 0..40 {
            run.take(&mut parser, &mut names, read, &chunk, &mut out);
            read += chunk.len() as u64;
            assert!(parser.partial.len() <= MOST_ENTRY + chunk.len(), "kept {}", parser.partial.len());
        }
        let tail = b"end\nnext line\n";
        run.take(&mut parser, &mut names, read, tail, &mut out);
        read += tail.len() as u64;
        run.flush(&mut parser, &mut names, &mut out, true);
        let texts: Vec<&str> = out.iter().map(|e| &*e.text).collect();
        assert_eq!(texts.len(), 2, "{:?}", texts.iter().map(|t| t.len()).collect::<Vec<_>>());
        assert!(texts[0].starts_with("xxx") && texts[0].len() <= MOST_ENTRY + '…'.len_utf8(), "the long line, cut");
        assert_eq!(texts[1], "next line");
        assert_eq!(Run::kept(&parser, read), read, "all of it taken");
    }

    /// A run started on a source's files waits for the last run on them to end, though another has taken that one's
    /// place since (a source that couldn't be read for a while): the two never write the same files at once.
    #[test]
    fn a_run_waits_for_the_last_one_on_its_files_after_a_source_that_couldnt_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let root = logs::root(&app).unwrap();
        std::fs::write(root.join("app.log"), "one line\n").unwrap();
        let source = LogSource { id: String::from("app"), name: String::from("App"), kind: SourceKind::File, path: String::from("app.log"), index: true, ..Default::default() };
        logs::save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        let state = app.state::<LogIndexState>();
        *state.root.lock().unwrap() = root.to_string_lossy().to_string();
        // The run before, still going, already replaced by a source that couldn't be read (no config, no run)
        let previous = Arc::new(SourceIndex { name: String::from("App"), config: String::from("read before"), ..Default::default() });
        previous.stop.store(true, Ordering::Relaxed);
        let entries_file = index_dir(&app, &root).unwrap().join("app.jsonl");
        state.running.lock().unwrap().insert(entries_file.clone(), previous.clone());
        state.sources.lock().unwrap().insert(String::from("app"), Arc::new(SourceIndex { name: String::from("App"), ..Default::default() }));
        logs_index(&app, 0).unwrap();
        let index = state.sources.lock().unwrap().get("app").cloned().unwrap();
        let started = Instant::now();
        while *index.status.lock().unwrap() != "Waiting for the last read to stop…" {
            assert!(started.elapsed() < Duration::from_secs(60), "never waited: {}", index.status.lock().unwrap());
            std::thread::yield_now();
        }
        assert!(!entries_file.exists(), "nothing written while it waits");
        previous.ended.store(true, Ordering::Relaxed);
        assert_eq!(answer_until(&app, &Query::default(), |g| g["total"] == 1)["total"], 1);
        index.stop.store(true, Ordering::Relaxed);
    }

    /// Two sources' ids never name the same index file, whatever they hold and whether or not file names' case
    /// counts (`a/b` and `a_b` shared one, and the second's index waited for the first's to end for ever).
    #[test]
    fn two_ids_never_share_an_index_file() {
        assert_eq!(file_of("mail-2_x"), "mail-2_x", "a plain id is its own name");
        let names: Vec<String> = ["a/b", "a_b", "a.b", "App", "app", "", "..", &"x".repeat(300), &"x".repeat(301)].iter().map(|id| file_of(id)).collect();
        for (i, name) in names.iter().enumerate() {
            assert!(names.iter().enumerate().all(|(j, other)| i == j || !other.eq_ignore_ascii_case(name)), "{name} is shared");
        }
        assert!(names.iter().all(|n| n.len() < 100 && !n.contains(['/', '\\'])), "{names:?}");
    }

    /// The first days there are count into weeks without a panic.
    #[test]
    fn a_week_at_the_start_of_time_is_none_never_a_panic() {
        let first = chrono::DateTime::<chrono::Utc>::MIN_UTC.timestamp_millis();
        for day in 0..8 {
            let _ = bucket_of(first + day * 86_400_000, "week");
        }
        assert!(bucket_starts(first, first + 8 * 86_400_000, "week").len() <= 3);
    }

    /// The bytes indexes may hold are shared by every source indexed: each keeps to its share as it reads, and one
    /// indexed before more were added lets its oldest go to its smaller share at once, however quiet its log.
    #[test]
    fn every_indexed_source_shares_one_limit() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let root = logs::root(&app).unwrap();
        let text = "x".repeat(1000);
        let batch = |from: i64| (from..from + 1000).map(|t| Entry { t, fields: Vec::new(), text: Box::from(text.as_str()) }).collect::<Vec<_>>();
        // A run's own batches, with four sources indexed
        let run = run_of(&app, LogSource { id: String::from("app"), ..Default::default() });
        run.indexed.store(4, Ordering::Relaxed);
        for from in [0, 1000, 2000] {
            run.keep(batch(from), None);
        }
        assert!(run.index.held.load(Ordering::Relaxed) <= share_of(4), "{} held", run.index.held.load(Ordering::Relaxed));
        // An index read while it was the only one, then three more sources added
        let source = |id: &str| LogSource { id: id.to_string(), name: id.to_string(), kind: SourceKind::File, path: format!("{id}.log"), index: true, ..Default::default() };
        for id in ["quiet", "b", "c", "d"] {
            std::fs::write(root.join(format!("{id}.log")), "one line\n").unwrap();
        }
        logs::save_log_settings(&app, LogSettings { sources: vec![source("quiet")], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        logs_index(&app, 0).unwrap();
        answer_until(&app, &Query::default(), |g| g["total"] == 1);
        let quiet = app.state::<LogIndexState>().sources.lock().unwrap().get("quiet").cloned().unwrap();
        {
            let mut entries = quiet.entries.write().unwrap();
            *entries = batch(10_000);
            quiet.held.store(entries.iter().map(Entry::held).sum(), Ordering::Relaxed);
        }
        assert!(quiet.held.load(Ordering::Relaxed) > share_of(4));
        logs::save_log_settings(&app, LogSettings { sources: ["quiet", "b", "c", "d"].map(source).to_vec(), ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        logs_index(&app, 0).unwrap();
        let held = quiet.held.load(Ordering::Relaxed);
        assert!(held <= share_of(4) && held == quiet.entries.read().unwrap().iter().map(Entry::held).sum::<usize>(), "{held} held");
        logs::save_log_settings(&app, LogSettings::default(), &crate::services::whole_files::Base::unchecked()).unwrap();
        logs_index(&app, 0).unwrap();
    }

    /// An index holds only so many bytes of entries, the oldest let go from memory and from its file, which a
    /// restart reads back as it was left.
    #[test]
    fn an_index_holds_only_so_many_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let run = run_of(&app, LogSource { id: String::from("app"), ..Default::default() });
        let text = "x".repeat(1000);
        let batch = |from: i64| (from..from + 1000).map(|t| Entry { t, fields: Vec::new(), text: Box::from(text.as_str()) }).collect::<Vec<_>>();
        for from in [0, 1000, 2000, 3000] {
            run.keep(batch(from), None);
        }
        let (count, first, held) = {
            let entries = run.index.entries.read().unwrap();
            (entries.len(), entries[0].t, entries.iter().map(Entry::held).sum::<usize>())
        };
        assert!(held <= MOST_HELD && first > 0 && count < 4000, "{count} entries holding {held} bytes");
        assert_eq!(held, run.index.held.load(Ordering::Relaxed));
        assert_eq!(std::fs::read_to_string(&run.entries_file).unwrap().lines().count(), count, "the file holds the same");
        assert!(!run.entries_file.with_extension("jsonl.tmp").exists());
        // Read back by the next run
        let again = run_of(&app, LogSource { id: String::from("app"), ..Default::default() });
        std::fs::write(&again.state_file, "{}").unwrap();
        again.load();
        assert_eq!((again.index.entries.read().unwrap().len(), again.index.held.load(Ordering::Relaxed)), (count, held));
    }

    /// The index files of a source that's no longer indexed are removed, the others' left.
    #[test]
    fn index_files_of_sources_no_longer_indexed_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let root = logs::root(&app).unwrap();
        std::fs::write(root.join("app.log"), "one line\n").unwrap();
        let source = |id: &str| LogSource { id: id.to_string(), name: id.to_string(), kind: SourceKind::File, path: String::from("app.log"), index: true, ..Default::default() };
        logs::save_log_settings(&app, LogSettings { sources: vec![source("app"), source("other")], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        logs_index(&app, 0).unwrap();
        assert_eq!(answer_until(&app, &Query::default(), |g| g["total"] == 2)["total"], 2);
        let index = index_dir(&app, &root).unwrap();
        assert!(index.join("app.jsonl").is_file() && index.join("other.state.json").is_file());
        logs::save_log_settings(&app, LogSettings { sources: vec![source("other")], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        logs_index(&app, 0).unwrap();
        let left: std::collections::BTreeSet<String> = index.read_dir().unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        assert_eq!(left.into_iter().collect::<Vec<_>>(), ["other.jsonl", "other.state.json"]);
        logs::save_log_settings(&app, LogSettings::default(), &crate::services::whole_files::Base::unchecked()).unwrap();
        logs_index(&app, 0).unwrap();
    }

    /// A search gives the newest entries it finds, newest first (those of one time in the order found), and makes
    /// only those into its answer, however many it finds.
    #[test]
    fn a_search_makes_only_the_entries_it_shows() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let state = app.state::<LogIndexState>();
        *state.root.lock().unwrap() = logs::root(&app).unwrap().to_string_lossy().to_string();
        let index = Arc::new(SourceIndex { name: String::from("App"), ..Default::default() });
        // (Times 0, 0, 1, 1, ... in the order read)
        *index.entries.write().unwrap() = (0..1000).map(|i| Entry { t: i / 2, fields: vec![(Arc::from("n"), Box::from(i.to_string().as_str()))], text: Box::from("line") }).collect();
        state.sources.lock().unwrap().insert(String::from("app"), index);
        ENTRIES_SHOWN.with(|shown| shown.set(0));
        let got = logs_query(&app, Query { limit: Some(5), ..Default::default() }).unwrap();
        assert_eq!(got["total"], 1000);
        let shown: Vec<&str> = got["entries"].as_array().unwrap().iter().map(|e| field(e, "n").unwrap()).collect();
        assert_eq!(shown, ["998", "999", "996", "997", "994"]);
        assert_eq!(ENTRIES_SHOWN.with(|shown| shown.get()), 5);
        assert_eq!(logs_query(&app, Query { limit: Some(0), ..Default::default() }).unwrap()["entries"], json!([]));
        let csv = logs_query_csv(&app, Query { search: String::from("n=7"), ..Default::default() }, Vec::new()).unwrap();
        assert_eq!(csv, "time,source,n\r\n1970-01-01 00:00:00,app,7\r\n");
    }

    #[test]
    fn an_empty_needle_is_held_by_anything() {
        assert!(holds("abc", ""));
        assert!(holds("", ""));
        assert!(holds("aBc", "b") && !holds("abc", "d"));
    }

    /// A source read again (its format or trust changed) waits for the run it replaces to end before reading or
    /// writing anything, so the two never write its index's files at once.
    #[test]
    fn a_run_read_again_waits_for_the_one_it_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let root = logs::root(&app).unwrap();
        std::fs::write(root.join("app.log"), "one line\n").unwrap();
        let source = LogSource { id: String::from("app"), name: String::from("App"), kind: SourceKind::File, path: String::from("app.log"), index: true, ..Default::default() };
        logs::save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        // A run of the source as it was read before, still going
        let state = app.state::<LogIndexState>();
        *state.root.lock().unwrap() = root.to_string_lossy().to_string();
        let previous = Arc::new(SourceIndex { name: String::from("App"), config: String::from("read before"), ..Default::default() });
        state.sources.lock().unwrap().insert(String::from("app"), previous.clone());
        state.running.lock().unwrap().insert(index_dir(&app, &root).unwrap().join("app.jsonl"), previous.clone());
        logs_index(&app, 0).unwrap();
        assert!(previous.stop.load(Ordering::Relaxed));
        let index = state.sources.lock().unwrap().get("app").cloned().unwrap();
        let started = Instant::now();
        while *index.status.lock().unwrap() != "Waiting for the last read to stop…" {
            assert!(started.elapsed() < Duration::from_secs(60), "never waited: {}", index.status.lock().unwrap());
            std::thread::yield_now();
        }
        assert!(!index_dir(&app, &root).unwrap().join("app.jsonl").exists(), "nothing written while it waits");
        previous.ended.store(true, Ordering::Relaxed);
        let all = Query::default();
        assert_eq!(answer_until(&app, &all, |g| g["total"] == 1)["total"], 1);
        index.stop.store(true, Ordering::Relaxed);
    }

    /// An entry names the parts whose logs search finds it, every term of it; a part with no search finds none.
    #[test]
    fn an_entry_names_the_parts_whose_search_finds_it() {
        let new = vec![json!({ "name": "Jira", "to": "/plugin/jira/create?project=SHOP" })];
        let parts = vec![
            (String::from("contact"), String::from("Contact form"), terms("form=contact -debug"), Vec::new()),
            (String::from("shop"), String::from("Shop"), terms("app:shop"), new.clone()),
            (String::from("none"), String::from("None"), terms(""), Vec::new()),
        ];
        assert!(creates_ticket("/plugin/jira/create?project=SHOP") && creates_ticket("/plugin/jira/create"));
        assert!(!creates_ticket("/plugin/jira/issues?jql=x") && !creates_ticket("https://example.com/plugin/jira/create") && !creates_ticket("/plugin//create"));
        let entry = |fields: &[(&str, &str)], text: &str| Entry { t: 0, fields: fields.iter().map(|(k, v)| (Arc::from(*k), Box::from(*v))).collect(), text: Box::from(text) };
        let names = |e: &Entry| parts_of(&parts, e).iter().map(|p| p["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names(&entry(&[("form", "contact")], "ERROR sending")), ["Contact form"]);
        assert_eq!(names(&entry(&[("form", "Contact"), ("app", "shopfront")], "x")), ["Contact form", "Shop"]);
        assert!(names(&entry(&[("form", "contact")], "debug trace")).is_empty());
        assert!(names(&entry(&[], "nothing")).is_empty());
        assert_eq!(parts_of(&parts, &entry(&[("app", "shop")], "x"))[0]["newTickets"], json!(new));
    }

    #[test]
    fn csv_records_keep_quoted_commas_quotes_and_line_ends() {
        let (values, used) = csv_record("\"a, b\",\"say \"\"hi\"\"\",,plain\nnext");
        assert_eq!(values, ["a, b", "say \"hi\"", "", "plain"]);
        assert_eq!(used, 26, "the record ends at its line end");
        assert_eq!(csv_record("\"two\nlines\",x").0, ["two\nlines", "x"]);
    }

    #[test]
    fn coldfusion_logs_are_read_into_fields_with_mail_and_files_taken_out() {
        let cf = reader("coldfusion");
        let (fields, t) = cf.read(r#""Information","scheduler-1","12/07/26","09:30:01",,"Mail: 'Welcome' From:'site@example.com' To:'pat@example.com' was successfully sent using mail.example.com""#);
        let get = |n: &str| fields.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
        assert_eq!(get("level"), Some("info"));
        assert_eq!(get("to"), Some("pat@example.com"));
        assert_eq!(get("subject"), Some("Welcome"));
        assert_eq!(t, time_from("2026-12-07 09:30:01", ""));
        let (fields, _) = cf.read("\"Error\",\"ajp-1\",\"12/07/26\",\"10:00:00\",\"shop\",\"Element X is undefined. The specific sequence of files included or processed is: /var/www/shop/forms/contact.cfm, line: 42 \"\ncoldfusion.runtime.UndefinedElementException\n\tat cfcontact2ecfm.runPage");
        let get = |n: &str| fields.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
        assert_eq!(get("level"), Some("error"));
        assert_eq!(get("app"), Some("shop"));
        assert_eq!(get("file"), Some("/var/www/shop/forms/contact.cfm"));
        assert!(get("message").unwrap().ends_with("runPage"), "the stack trace stays with its entry");
    }

    /// The index reads a line's level as the Logs page does: compilers', test runners' and PowerShell's failures are
    /// errors, a word in a sentence isn't a level (2026-12-08: a publish's log read as one error).
    #[test]
    fn a_publishs_failures_read_as_errors_in_the_index_too() {
        for line in ["error: test failed, to rerun pass `-p taskproxy --lib`", "fatal runtime error: stack overflow, aborting", "test result: FAILED. 0 passed; 1 failed", "thread 't' (1) has overflowed its stack", r#">> TerminatingError(): "Program "cargo" ended with non-zero exit code: 101 (0x65).""#] {
            assert_eq!(level_in(line), Some("error"), "{line}");
        }
        assert_eq!(level_in("warning: unused import"), Some("warning"));
        assert_eq!(level_in("2026-12-07 10:00:01 INFO started"), Some("info"));
        assert_eq!(level_in("[debug] cache warm"), Some("debug"));
        assert_eq!(level_in("no error here, all fine"), None);
        assert_eq!(level_in("test a::b ... ok"), None);
    }

    #[test]
    fn plain_and_json_lines_give_their_level_and_time() {
        let (fields, t) = reader("plain").read("2026-12-07T10:15:23Z [WARN] disk nearly full form=contact user=\"Pat Lee\"");
        assert!(fields.contains(&(String::from("level"), String::from("warning"))));
        assert!(fields.contains(&(String::from("form"), String::from("contact"))) && fields.contains(&(String::from("user"), String::from("Pat Lee"))), "key=value pairs are fields: {fields:?}");
        assert_eq!(t, time_from("2026-12-07 10:15:23", ""));
        let (fields, t) = reader("json").read(r#"{"level":"ERROR","msg":"boom","time":"2026-12-07T10:15:23.500+02:00","n":3}"#);
        assert!(fields.contains(&(String::from("level"), String::from("error"))) && fields.contains(&(String::from("n"), String::from("3"))));
        assert_eq!(t, time_from("2026-12-07 10:15:23.5", ""), "the time as written, its zone aside");
    }

    #[test]
    fn a_format_extends_another_adding_its_own_fields() {
        let own = LogFormat { id: String::from("shop"), name: String::from("Shop"), extends: String::from("coldfusion"), derived: vec![derived("message", r"/forms/(?P<form>\w+)\.cfm")], ..Default::default() };
        let all: Vec<LogFormat> = std::iter::once(own).chain(built_in()).collect();
        let shop = Reader::of(&whole("shop", &all, 0).unwrap()).unwrap();
        let (fields, _) = shop.read(r#""Error","t","12/07/26","10:00:00","shop","The error occurred in /var/www/forms/contact.cfm: line 3""#);
        assert!(fields.contains(&(String::from("form"), String::from("contact"))) && fields.contains(&(String::from("line"), String::from("3"))));
        let circle = [LogFormat { id: String::from("a"), extends: String::from("b"), ..Default::default() }, LogFormat { id: String::from("b"), extends: String::from("a"), ..Default::default() }];
        assert!(whole("a", &circle, 0).is_err());
        let bad = LogFormat { id: String::from("bad"), kind: Some(FormatKind::Pattern), pattern: String::from("(unclosed"), ..Default::default() };
        assert!(Reader::of(&bad).is_err());
    }

    #[test]
    fn searches_have_words_fields_exact_values_phrases_and_nots() {
        assert_eq!(terms(r#"to:pat@example.com level=error "not found" -debug"#), [
            Term::Has(String::from("to"), String::from("pat@example.com")),
            Term::Is(String::from("level"), String::from("error")),
            Term::Text(String::from("not found")),
            Term::Not(Box::new(Term::Text(String::from("debug")))),
        ]);
    }

    /// A quote in a quoted value is written twice, as in CSV, so a value with quotes in it can be searched for
    /// exactly (2026-12-09: every quote flipped quoting, so `msg="said "hi" there"` found nothing).
    #[test]
    fn a_quote_in_a_quoted_value_is_written_twice() {
        assert_eq!(terms(r#"msg="said ""hi"" there" level=error"#), [
            Term::Is(String::from("msg"), String::from(r#"said "hi" there"#)),
            Term::Is(String::from("level"), String::from("error")),
        ]);
        assert_eq!(terms(r#"a="" b"#), [Term::Text(String::from("a=")), Term::Text(String::from("b"))], "an empty quote is still nothing");
    }

    #[test]
    fn days_weeks_and_months_start_where_people_count_them() {
        let t = time_from("2026-12-09 15:42:00", "").unwrap();
        assert_eq!(bucket_of(t, "day").unwrap(), (time_from("2026-12-09 00:00:00", "").unwrap(), String::from("Dec 9")));
        assert_eq!(bucket_of(t, "week").unwrap().0, time_from("2026-12-07 00:00:00", "").unwrap(), "weeks start on Monday");
        assert_eq!(bucket_of(t, "hour").unwrap().1, "Dec 9 15:00");
        let dec = bucket_of(t, "month").unwrap().0;
        let months: Vec<i64> = bucket_starts(dec, time_from("2027-01-05 00:00:00", "").unwrap(), "month").into_iter().map(|s| s.0).collect();
        assert_eq!(months, vec![dec, time_from("2027-01-01 00:00:00", "").unwrap()]);
    }

    #[test]
    fn a_folders_logs_are_indexed_once_even_after_rotating_and_answer_questions() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let logs = dir.path().join("repo/logs");
        std::fs::create_dir_all(&logs).unwrap();
        let header = "\"Severity\",\"ThreadID\",\"Date\",\"Time\",\"Application\",\"Message\"\n";
        let mail = |day: u32, to: &str| format!("\"Information\",\"s\",\"12/{day:02}/26\",\"09:00:00\",,\"Mail: 'Hi' From:'site@example.com' To:'{to}' was successfully sent\"\n");
        std::fs::write(logs.join("mailsent.log"), format!("{header}{}{}", mail(1, "pat@example.com"), mail(2, "sam@example.com"))).unwrap();
        let source = LogSource { id: String::from("mail"), name: String::from("Mail"), kind: SourceKind::Folder, path: String::from("logs"), format: String::from("coldfusion"), index: true, ..Default::default() };
        logs::save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        logs_index(&app, 0).unwrap();
        let everything = Query { bucket: String::from("day"), group: String::from("to"), ..Default::default() };
        let got = answer_until(&app, &everything, |g| g["total"] == 2);
        assert_eq!(got["total"], 2);
        assert_eq!(got["buckets"].as_array().unwrap().len(), 2, "a bar a day: {got}");
        assert_eq!(got["groups"][0]["count"], 1);
        // Was an email sent to Pat?
        let pat = answer_until(&app, &Query { search: String::from("to:pat@"), ..Default::default() }, |g| g["total"] == 1);
        assert_eq!(field(&pat["entries"][0], "to"), Some("pat@example.com"));
        // Rotated: the file moves aside and a new one starts; neither is read twice
        std::fs::rename(logs.join("mailsent.log"), logs.join("mailsent.1.log")).unwrap();
        std::fs::write(logs.join("mailsent.log"), format!("{header}{}", mail(3, "lee@example.com"))).unwrap();
        let got = answer_until(&app, &everything, |g| g["total"] == 3);
        assert_eq!(got["total"], 3, "{got}");
        // Kept: a new index of the same project reads what was saved, and nothing again
        let entries = std::fs::read_to_string(dir.path().join("log-index").read_dir().unwrap().next().unwrap().unwrap().path().join("mail.jsonl")).unwrap();
        assert_eq!(entries.lines().count(), 3);
        let csv = logs_query_csv(&app, Query { search: String::from("to:example.com"), ..Default::default() }, vec![String::from("to")]).unwrap();
        let mut lines = csv.lines();
        assert!(lines.next().unwrap().starts_with("time,source,to,"));
        assert!(lines.next().unwrap().starts_with("2026-12-01 09:00:00,mail,pat@example.com,"));
        // Another project open: its index stops reading (its thread ends), and starts again when it's back
        let index = app.state::<LogIndexState>().sources.lock().unwrap().get("mail").cloned().unwrap();
        let run_root = app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path.clone();
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = dir.path().join("other").to_string_lossy().into_owned();
        std::fs::write(logs.join("mailsent.log"), format!("{header}{}{}", mail(3, "lee@example.com"), mail(4, "kim@example.com"))).unwrap();
        let started = Instant::now();
        while !index.ended.load(Ordering::Relaxed) && started.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(index.ended.load(Ordering::Relaxed), "its thread ends");
        assert_eq!(index.entries.read().unwrap().len(), 3, "nothing read while another project is open");
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = run_root;
        app.state::<LogIndexState>().root.lock().unwrap().clear();
        logs_index(&app, 0).unwrap();
        let got = answer_until(&app, &everything, |g| g["total"] == 4);
        assert_eq!(got["total"], 4, "{got}");
        // Not indexed any more: its index stops
        logs::save_log_settings(&app, LogSettings::default(), &crate::services::whole_files::Base::unchecked()).unwrap();
        assert_eq!(logs_index(&app, 0).unwrap(), json!([]));
        assert_eq!(logs_query(&app, Query::default()).unwrap()["total"], 0);
    }

    /// An index started before the project's trust changed reads again as its trust says now: trusted, a link out of
    /// the project that appeared while it was kept inside is read; untrusted again, it's kept inside again.
    #[cfg(unix)]
    #[test]
    fn an_index_reads_again_when_the_projects_trust_changes() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let root = dir.path().join("repo");
        std::fs::write(dir.path().join("secret.txt"), "the key\n").unwrap();
        let source = LogSource { id: String::from("current"), name: String::from("Current"), kind: SourceKind::File, path: String::from("current.log"), index: true, ..Default::default() };
        logs::save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        let secret = Query { search: String::from("key"), ..Default::default() };
        let index = || app.state::<LogIndexState>().sources.lock().unwrap().get("current").cloned().unwrap();
        // Untrusted, while the file isn't there yet: kept inside, so the link that then appears isn't read
        logs_index(&app, 0).unwrap();
        std::os::unix::fs::symlink(dir.path().join("secret.txt"), root.join("current.log")).unwrap();
        logs::tests::trust(&app);
        logs_index(&app, 0).unwrap();
        assert_eq!(answer_until(&app, &secret, |g| g["total"] == 1)["total"], 1, "trusted");
        // Trusted, then untrusted while the file isn't there: indexed again, kept inside, what it read gone
        std::fs::remove_file(root.join("current.log")).unwrap();
        let trusted = index();
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.remove("app-trusted-projects");
        logs_index(&app, 0).unwrap();
        assert!(!Arc::ptr_eq(&trusted, &index()), "started again");
        assert!(trusted.stop.load(Ordering::Relaxed));
        assert_eq!(logs_query(&app, secret).unwrap()["total"], 0, "untrusted again");
        stop_all(&app);
    }

    #[test]
    fn an_entry_waits_for_its_stack_trace_and_the_first_line_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let log = dir.path().join("repo/exception.log");
        std::fs::write(&log, "\"Severity\",\"ThreadID\",\"Date\",\"Time\",\"Application\",\"Message\"\n\"Error\",\"t\",\"12/07/26\",\"10:00:00\",\"shop\",\"Boom\"\njava.lang.Exception\n\tat Shop.run\n").unwrap();
        let source = LogSource { id: String::from("ex"), name: String::from("Exceptions"), path: String::from("exception.log"), format: String::from("coldfusion"), index: true, ..Default::default() };
        logs::save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        logs_index(&app, 0).unwrap();
        let got = answer_until(&app, &Query::default(), |g| g["total"] == 1);
        assert_eq!(got["total"], 1, "the header is no entry");
        assert_eq!(field(&got["entries"][0], "message"), Some("Boom\njava.lang.Exception\n\tat Shop.run"));
        assert_eq!(field(&got["entries"][0], "level"), Some("error"));
        stop_all(&app);
    }

    /// A plugin's log is indexed from its recent lines, then from the cursor it gave, kept so a restart reads on.
    #[cfg(feature = "test-support")]
    #[test]
    fn a_plugins_log_is_indexed_from_its_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let mut manifest: Value = serde_json::from_str(include_str!("../../tests/fixtures/plugins/test/plugin.json")).unwrap();
        manifest["id"] = json!("cloud");
        manifest["contributes"] = json!(["logSources"]);
        let asked = Arc::new(Mutex::new(Vec::<Value>::new()));
        let heard = asked.clone();
        crate::plugins::commands::show_plugins(
            &app,
            vec![manifest],
            Box::new(|_, _, _| Value::Null),
            Box::new(move |_, request| {
                let input = request["logLines"].clone();
                heard.lock().unwrap().push(input.clone());
                match input["cursor"].as_str() {
                    Some("") => json!({ "lines": ["2026-12-07 10:00:00 ERROR one", "2026-12-07 10:01:00 INFO two"], "cursor": "c1" }),
                    _ => json!({ "lines": [], "cursor": "c1" }),
                }
            }),
            Box::new(|_| Vec::new()),
            json!([]),
        )
        .unwrap();
        let source = LogSource { id: String::from("web"), name: String::from("Web"), kind: SourceKind::Plugin, plugin: String::from("cloud"), path: String::from("web-prod"), index: true, ..Default::default() };
        logs::save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        logs::tests::trust(&app);
        logs_index(&app, 0).unwrap();
        let got = answer_until(&app, &Query::default(), |g| g["total"] == 2);
        assert_eq!(got["total"], 2);
        assert_eq!(logs_query(&app, Query { search: String::from("level:error"), ..Default::default() }).unwrap()["total"], 1);
        let started = std::time::Instant::now();
        while !asked.lock().unwrap().iter().any(|a| a["cursor"] == "c1") {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "asked from the cursor");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        stop_all(&app);
    }

    /// What ssh last said, kept to say why it ended, is cut at its longest: a server's error output with no line end
    /// is never kept whole.
    #[test]
    fn what_ssh_last_said_is_kept_cut() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let played = crate::os::play(&app);
        played.program("ssh", |mut call| {
            let _ = call.stderr.write_all(&vec![b'x'; 200_000]);
            1
        });
        let source = LogSource { id: String::from("web"), name: String::from("Web"), kind: SourceKind::Ssh, host: String::from("web1"), path: String::from("/var/log/app.log"), index: true, ..Default::default() };
        logs::save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        logs::tests::trust(&app);
        logs_index(&app, 0).unwrap();
        let index = app.state::<LogIndexState>().sources.lock().unwrap().get("web").cloned().unwrap();
        let started = Instant::now();
        while !index.status.lock().unwrap().starts_with("ssh ended") {
            assert!(started.elapsed() < Duration::from_secs(60), "{}", index.status.lock().unwrap().len());
            std::thread::sleep(Duration::from_millis(10));
        }
        let status = index.status.lock().unwrap().clone();
        assert!(status.starts_with("ssh ended: xxx") && status.len() < 64 * 1024, "{} long", status.len());
        index.stop.store(true, Ordering::Relaxed);
    }

    #[test]
    fn a_servers_log_is_indexed_through_ssh_from_where_it_was_left() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let played = crate::os::play(&app);
        played.program("ssh", |mut call| {
            let _ = call.stdout.write_all(b"2026-12-07 10:00:00 ERROR one\n2026-12-07 10:01:00 INFO two\n");
            call.wait_until_ended();
            0
        });
        let source = LogSource { id: String::from("web"), name: String::from("Web"), kind: SourceKind::Ssh, host: String::from("web1"), path: String::from("/var/log/app.log"), index: true, ..Default::default() };
        logs::save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        // (Untrusted, a server isn't read on opening the project)
        assert_eq!(logs_index(&app, 0).unwrap()[0]["status"], logs::OUTSIDE_UNTRUSTED, "untrusted");
        assert!(played.calls_of("ssh").is_empty());
        logs::tests::trust(&app);
        logs_index(&app, 0).unwrap();
        let got = answer_until(&app, &Query::default(), |g| g["total"] == 2);
        assert_eq!(got["total"], 2);
        assert_eq!(logs_query(&app, Query { search: String::from("level:error"), ..Default::default() }).unwrap()["total"], 1);
        let call = played.calls_of("ssh").pop().unwrap();
        assert_eq!(call.args.last().unwrap(), "tail -c +1 -F -- '/var/log/app.log'");
        // What a search sees is already saved as read, so a restart reads on from after it
        let index = dir.path().join("log-index").read_dir().unwrap().next().unwrap().unwrap().path();
        let state: SourceState = serde_json::from_str(&std::fs::read_to_string(index.join("web.state.json")).unwrap()).unwrap();
        assert_eq!(state.files["ssh:/var/log/app.log"].offset, 59);
        // Started again (another project, then this one): from the byte after what was read
        app.state::<LogIndexState>().root.lock().unwrap().clear();
        let started = Instant::now();
        loop {
            logs_index(&app, 0).unwrap();
            if played.calls_of("ssh").len() >= 2 || started.elapsed() > Duration::from_secs(60) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let sent = "2026-12-07 10:00:00 ERROR one\n2026-12-07 10:01:00 INFO two\n";
        let wanted = format!("tail -c +{} -F -- '/var/log/app.log'", sent.len() + 1);
        let again = played.calls_of("ssh");
        assert_eq!(again.last().unwrap().args.last().unwrap(), &wanted);
        stop_all(&app);
    }

    #[test]
    fn a_file_a_log_names_is_found_in_the_project_by_the_most_of_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let root = dir.path().join("repo");
        for p in ["site/forms/contact.cfm", "old/contact.cfm"] {
            std::fs::create_dir_all(root.join(p).parent().unwrap()).unwrap();
            std::fs::write(root.join(p), "").unwrap();
        }
        assert_eq!(logs_find_file(&app, String::from("/var/www/site/forms/contact.cfm")).unwrap().as_deref(), Some("site/forms/contact.cfm"));
        assert_eq!(logs_find_file(&app, String::from("C:\\inetpub\\nothing.cfm")).unwrap(), None);
    }

}
