//! A project's logs without a terminal: its log sources, saved once in `.taskproxy/logs/sources.json` (committed with
//! the project, so the team shares them), followed here and read by the Logs page a batch at a time.
//!
//! - **A file** of this computer (a path from the project's root, from `~`, or whole), followed as it grows, read
//!   again from its start when it's replaced or emptied (rotated).
//! - **A folder**: its newest file whose name matches `pattern` (`*.log` by default), following the next one as logs
//!   rotate.
//! - **A file on a server over SSH**: `ssh` (the computer's own, in batch mode, so a key or the user's agent signs in,
//!   never a typed password) running `tail -F`, its key file's path filled from the project's variables
//!   (`{DEPLOY_KEY}`), its errors kept as lines.
//!
//! Each source followed keeps its last `MOST_LINES` lines, numbered, so a page asks for those after the last it has
//! (`logs_lines`). One nobody asks for in a minute stops.

use crate::app::AppCtx;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Where a project keeps its log sources.
pub const SETTINGS_FILE: &str = ".taskproxy/logs/sources.json";
/// How many lines a source keeps.
pub const MOST_LINES: usize = 20_000;
/// The longest line kept, in bytes; longer ones are cut.
const MOST_LINE: usize = 16 * 1024;
/// The most a source's kept lines may hold, in bytes: the oldest are let go past it (20,000 lines of the longest kept
/// would be 320 MB for each source).
const MOST_KEPT: usize = 32 * 1024 * 1024;
/// How much of a file is read when it's first followed.
const FIRST_READ: u64 = 64 * 1024;
/// How often a file is looked at for more.
const EVERY: Duration = Duration::from_millis(250);
/// How long a source is followed with nobody asking for its lines.
const UNASKED: Duration = Duration::from_secs(60);

/// A project's log settings: its sources, its saved filters, and the patterns that raise an alert.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LogSettings {
    pub sources: Vec<LogSource>,
    pub filters: Vec<SavedFilter>,
    pub watches: Vec<String>,
    /// The runbook (a page's route) each watched pattern offers on the alert it raises.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub runbooks: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    #[default]
    File,
    Folder,
    Ssh,
    /// A log a plugin reads from its service (the spec's `logSources`): `plugin`'s log `path`.
    Plugin,
}

/// Where a log is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LogSource {
    pub id: String,
    pub name: String,
    pub kind: SourceKind,
    /// The file or folder (on the server, for SSH).
    pub path: String,
    /// A folder's files followed, by name (`*.log`).
    pub pattern: String,
    pub host: String,
    pub user: String,
    pub port: Option<u16>,
    /// The key file's path, `{VARIABLES}` filled from the project's and global values; empty for the user's agent
    /// and their own SSH settings.
    pub key: String,
    /// The plugin reading it, for a plugin's log.
    pub plugin: String,
    /// The log format its entries are read with (`log_reports`; empty: plain text).
    pub format: String,
    /// Read into the index for searches and reports while its project is open.
    pub index: bool,
}

/// A filter saved as a button: text to find, a level, and how far back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedFilter {
    pub name: String,
    pub text: String,
    /// "" for every level, else `error`, `warning`, `info` or `debug` and the levels above it.
    pub level: String,
    /// Only lines from the last so many minutes.
    pub minutes: Option<u64>,
}

/// A line of a log: its number, its text, and when it arrived (milliseconds since 1970).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Line {
    pub seq: u64,
    pub text: String,
    pub at: i64,
    /// Said by Task Proxy (following another file, an error from ssh), not the log.
    pub note: bool,
}

/// A source followed: its lines kept, and how it's going.
#[derive(Default)]
struct Follower {
    lines: Mutex<VecDeque<Line>>,
    /// The bytes `lines` hold.
    kept: std::sync::atomic::AtomicUsize,
    next: Mutex<u64>,
    /// How it's going: following, or why it can't.
    status: Mutex<String>,
    asked: Mutex<Option<Instant>>,
    stop: std::sync::atomic::AtomicBool,
    /// Nobody asked for its lines in `UNASKED`, so it stopped; set once and for good, so an ask arriving after can't
    /// make it look followed with nothing following (its lines stopped for good once the Logs page was left for a
    /// minute). `logs_lines` follows it again from where it stopped.
    lapsed: std::sync::atomic::AtomicBool,
    /// Its thread has ended.
    ended: std::sync::atomic::AtomicBool,
    /// The local file it was reading and how far, when its thread ended.
    resume: Mutex<Option<(PathBuf, u64)>>,
    /// Where a plugin's log has been read to, as the plugin says it.
    cursor: Mutex<String>,
    /// The untrusted project's folder it was started to read only inside (`kept_within`), or None when trusted.
    within: Option<PathBuf>,
    /// What it was started to read (`what_it_reads`): the source edited since is followed afresh.
    reads: LogSource,
}

/// What a source reads and how it gets there, without what only names or sorts its lines.
fn what_it_reads(source: &LogSource) -> LogSource {
    LogSource { name: String::new(), format: String::new(), index: false, ..source.clone() }
}

impl Follower {
    fn push(&self, text: &str, note: bool) {
        let mut text = text.trim_end_matches(['\r', '\n']).to_string();
        if text.len() > MOST_LINE {
            let mut cut = MOST_LINE;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
            text.push('…');
        }
        let seq = {
            let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
            *next += 1;
            *next
        };
        let at = chrono::Utc::now().timestamp_millis();
        use std::sync::atomic::Ordering::Relaxed;
        let mut lines = self.lines.lock().unwrap_or_else(|e| e.into_inner());
        self.kept.fetch_add(text.len(), Relaxed);
        lines.push_back(Line { seq, text, at, note });
        while lines.len() > MOST_LINES || (lines.len() > 1 && self.kept.load(Relaxed) > MOST_KEPT) {
            if let Some(gone) = lines.pop_front() {
                self.kept.fetch_sub(gone.text.len(), Relaxed);
            }
        }
    }

    fn set_status(&self, status: impl Into<String>) {
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = status.into();
    }

    fn stopped(&self) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        if self.stop.load(Relaxed) || self.lapsed.load(Relaxed) {
            return true;
        }
        let unasked = self.asked.lock().ok().and_then(|a| *a).is_some_and(|at| at.elapsed() > UNASKED);
        if unasked {
            self.lapsed.store(true, Relaxed);
        }
        unasked
    }

    /// Whether it stopped only because nobody asked, and its thread has ended: it can be followed again.
    fn can_resume(&self) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        self.lapsed.load(Relaxed) && self.ended.load(Relaxed) && !self.stop.load(Relaxed)
    }
}

/// Lines out of bytes as they come. A line longer than `MOST_LINE` is given cut there and the rest of it let go up to
/// its end, so a file or server writing no line ends never fills memory.
#[derive(Default)]
struct LineBuffer {
    partial: Vec<u8>,
    cutting: bool,
}

impl LineBuffer {
    fn feed(&mut self, bytes: &[u8], mut line: impl FnMut(&[u8])) {
        for chunk in bytes.split_inclusive(|b| *b == b'\n') {
            let ends = chunk.ends_with(b"\n");
            if self.cutting {
                self.cutting = !ends;
                continue;
            }
            self.partial.extend_from_slice(chunk);
            if ends || self.partial.len() > MOST_LINE {
                line(&self.partial);
                self.partial.clear();
                self.cutting = !ends;
            }
        }
    }

    fn clear(&mut self) {
        self.partial.clear();
        self.cutting = false;
    }
}

/// Each line `reader` gives as text (its line end left off) until it ends: one longer than `MOST_LINE` given cut
/// there and the rest of it let go, so a program writing no line ends (a server's error output) never fills memory.
pub(crate) fn each_line(reader: impl Read, mut each: impl FnMut(String)) {
    let mut reader = std::io::BufReader::new(reader);
    let mut lines = LineBuffer::default();
    loop {
        let got = match reader.fill_buf() {
            Ok([]) | Err(_) => break,
            Ok(got) => got,
        };
        lines.feed(got, |line| each(String::from_utf8_lossy(line).trim_end_matches(['\r', '\n']).to_string()));
        let used = got.len();
        reader.consume(used);
    }
    if !lines.partial.is_empty() {
        each(String::from_utf8_lossy(&lines.partial).trim_end_matches(['\r', '\n']).to_string());
    }
}

/// The sources followed, by project root and source id.
#[derive(Default)]
pub struct LogsState(Mutex<HashMap<(String, String), Arc<Follower>>>);

/// The open project's root.
pub(crate) fn root(app: &AppCtx) -> Result<PathBuf, String> {
    let path = app.try_state::<crate::datatypes::CurrentProject>().and_then(|p| p.lock().ok().map(|p| p.path.clone())).unwrap_or_default();
    if path.is_empty() { Err(String::from("Open a project to read its logs.")) } else { Ok(PathBuf::from(path)) }
}

/// `text` with each `{NAME}` filled with the variable it names (`variable_names::find`: the page's, the project's,
/// then the global one, the first with a value), in one pass: a value naming a `{NAME}` is left as it is, never filled
/// in turn.
pub(crate) fn fill(text: &str, values: &super::variable_names::Scopes) -> String {
    let value_of = |name: &str| super::variable_names::find(name, values).map(|f| f.text());
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let filled = after.find(['{', '}']).filter(|end| after.as_bytes()[*end] == b'}').and_then(|end| value_of(&after[..end]).map(|value| (value, end)));
        match filled {
            Some((value, end)) => {
                out.push_str(&value);
                rest = &after[end + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The open project's log settings (none saved: empty).
pub fn log_settings(app: &AppCtx) -> Result<LogSettings, String> {
    log_settings_read(app).map(|read| read.value)
}

/// The open project's log settings with the hash of the file they were read from, which a save is sent with.
pub fn log_settings_read(app: &AppCtx) -> Result<super::whole_files::Read<LogSettings>, String> {
    let (value, hash) = super::whole_files::read_json(&root(app)?, SETTINGS_FILE)?;
    Ok(super::whole_files::Read { value, hash })
}

/// Saves the open project's log settings: each source named and with somewhere to read, ids unique, unless the file
/// changed since `base` was read (`whole_files`). The new hash.
/// From a browser, a source reading outside the project must be one already saved, unchanged: a browser reads only
/// the project's files, and could otherwise point a source at any file of this computer's, or any server.
pub fn save_log_settings_from(app: &AppCtx, settings: LogSettings, base: &super::whole_files::Base, browser: bool) -> Result<String, String> {
    if browser {
        let root = root(app)?;
        let home = crate::os::of(app).home();
        let saved = log_settings(app)?;
        if let Some(source) = settings.sources.iter().find(|s| reaches_outside(&root, home.as_deref(), s) && !saved.sources.contains(s)) {
            return Err(format!("{} reads from outside the project: it can only be set up on the computer itself.", source.name));
        }
    }
    save_log_settings(app, settings, base)
}

pub fn save_log_settings(app: &AppCtx, settings: LogSettings, base: &super::whole_files::Base) -> Result<String, String> {
    let mut ids = std::collections::HashSet::new();
    for source in &settings.sources {
        if source.id.trim().is_empty() || !ids.insert(source.id.clone()) {
            return Err(String::from("Each log source needs an id of its own."));
        }
        check_source(source)?;
    }
    super::whole_files::save_json(&root(app)?, SETTINGS_FILE, &settings, base)
}

/// One source as saving checks it: named, with somewhere to read, its plugin, server and user name as they must be.
pub(crate) fn check_source(source: &LogSource) -> Result<(), String> {
    if source.name.trim().is_empty() {
        return Err(String::from("Each log source needs a name."));
    }
    if source.path.trim().is_empty() {
        return Err(format!("{} needs a path.", source.name));
    }
    if source.kind == SourceKind::Plugin && source.plugin.trim().is_empty() {
        return Err(format!("{} needs the plugin reading it.", source.name));
    }
    if source.kind == SourceKind::Ssh && !valid_host(&source.host) {
        return Err(format!("{} needs a server: a host name or address.", source.name));
    }
    if source.kind == SourceKind::Ssh && !source.user.is_empty() && !source.user.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err(format!("{}'s user name can only have letters, digits, '.', '_' and '-'.", source.name));
    }
    Ok(())
}

/// A server's name as ssh takes it: letters, digits, `.`, `-`, `:` (IPv6), never starting with `-` (an option).
pub(crate) fn valid_host(host: &str) -> bool {
    !host.is_empty() && !host.starts_with('-') && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c))
}

/// Starts following `source` of the open project, unless it's followed already as the project's trust says now: one
/// followed before the project's trust changed starts again (an untrusted project's reads only inside it).
pub fn logs_follow(app: &AppCtx, source: String) -> Result<(), String> {
    follow_from(app, source, None)
}

/// `logs_follow`, or with `lapsed` following on from a source that stopped for want of asking: its lines and their
/// numbers kept, a local file read on from where it stopped, a server's from now (its last lines aren't read again,
/// or what's watched in them would alert again).
fn follow_from(app: &AppCtx, source: String, lapsed: Option<&Arc<Follower>>) -> Result<(), String> {
    let root = root(app)?;
    let settings = log_settings(app)?;
    let source = settings.sources.into_iter().find(|s| s.id == source).ok_or_else(|| String::from("That log source isn't in this project's sources."))?;
    let within = kept_within(app, &root);
    let key = (root.to_string_lossy().to_string(), source.id.clone());
    let state = app.state::<LogsState>();
    let mut followed = state.0.lock().map_err(|_| String::from("The logs are busy."))?;
    // (Sources of projects no longer open, their threads ended, are let go with their lines)
    followed.retain(|(of, _), follower| *of == key.0 || !follower.ended.load(std::sync::atomic::Ordering::Relaxed));
    if within.is_some() && reaches_outside(&root, crate::os::of(app).home().as_deref(), &source) {
        // (Followed while the project was trusted: it stops now)
        if let Some(follower) = followed.remove(&key) {
            follower.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        return Err(String::from(OUTSIDE_UNTRUSTED));
    }
    let reads = what_it_reads(&source);
    let mut numbered = 0;
    if let Some(follower) = followed.get(&key) {
        // (Its lines' numbers go on, so whoever asks for those after the last one had still gets the new ones)
        numbered = *follower.next.lock().unwrap_or_else(|e| e.into_inner());
    }
    let lapsed = lapsed.filter(|old| old.reads == reads);
    if let Some(follower) = followed.get(&key)
        && !follower.stopped()
    {
        // (2026-12-13: a source whose path was edited went on following its old file)
        if follower.within == within && follower.reads == reads {
            *follower.asked.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
            return Ok(());
        }
        follower.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    // (2026-12-09: made before the follower is kept, as a source written straight into the file can name a bad host:
    // kept first, it stayed "Starting…" with nothing following, and every later ask said it was followed)
    let ssh = match source.kind {
        SourceKind::Ssh => Some(ssh_spec(app, &source, &format!("tail -n {} -F -- {}", if lapsed.is_some() { 0 } else { 500 }, quoted(source.path.trim())))?),
        _ => None,
    };
    let follower = Arc::new(Follower { within: within.clone(), reads, next: Mutex::new(numbered), ..Default::default() });
    *follower.asked.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    follower.set_status("Starting…");
    let mut from = None;
    if let Some(old) = lapsed {
        use std::sync::atomic::Ordering::Relaxed;
        let lines = std::mem::take(&mut *old.lines.lock().unwrap_or_else(|e| e.into_inner()));
        follower.kept.store(lines.iter().map(|l| l.text.len()).sum(), Relaxed);
        *follower.lines.lock().unwrap_or_else(|e| e.into_inner()) = lines;
        *follower.next.lock().unwrap_or_else(|e| e.into_inner()) = *old.next.lock().unwrap_or_else(|e| e.into_inner());
        // (Read on from where it stopped only as trusted as it was: kept inside now, the file is looked at again)
        if old.within == within {
            from = old.resume.lock().unwrap_or_else(|e| e.into_inner()).take();
        }
        *follower.cursor.lock().unwrap_or_else(|e| e.into_inner()) = old.cursor.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if source.kind == SourceKind::Ssh {
            follower.push("Following again: lines written while nobody was reading aren't shown.", true);
        }
    }
    followed.insert(key, follower.clone());
    drop(followed);
    match source.kind {
        SourceKind::File | SourceKind::Folder => {
            let home = crate::os::of(app).home();
            // (A thread of its own, never the runtime's: closing the app never waits for a log to stop)
            spawn_named("log", move || {
                follow_local(&follower, &root, home.as_deref(), &source, within.as_deref(), from);
                follower.ended.store(true, std::sync::atomic::Ordering::Relaxed);
            });
        }
        SourceKind::Plugin => {
            let app = app.clone();
            spawn_named("log-plugin", move || {
                follow_plugin(&follower, &app, &source);
                follower.ended.store(true, std::sync::atomic::Ordering::Relaxed);
            });
        }
        SourceKind::Ssh => {
            // (Always made above for a server's source)
            if let Some(spec) = ssh {
                let os = crate::os::of(app);
                spawn_named("log-ssh", move || {
                    follow_ssh(&follower, os.as_ref(), &spec, &source);
                    follower.ended.store(true, std::sync::atomic::Ordering::Relaxed);
                });
            }
        }
    }
    Ok(())
}

/// Runs `work` on a thread of its own.
pub(crate) fn spawn_named(name: &str, work: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.to_string()).spawn(work);
}

/// Stops following `source`.
pub fn logs_stop(app: &AppCtx, source: String) -> Result<(), String> {
    let root = root(app)?.to_string_lossy().to_string();
    let state = app.state::<LogsState>();
    if let Some(follower) = state.0.lock().map_err(|_| String::from("The logs are busy."))?.remove(&(root, source)) {
        follower.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

/// The lines of `source` after line `since`, how it's going, and whether lines were let go between.
pub fn logs_lines(app: &AppCtx, source: String, since: u64) -> Result<Value, String> {
    let root = root(app)?.to_string_lossy().to_string();
    let state = app.state::<LogsState>();
    let key = (root, source);
    let follower = state.0.lock().map_err(|_| String::from("The logs are busy."))?.get(&key).cloned();
    let Some(mut follower) = follower else {
        return Ok(serde_json::json!({ "lines": [], "status": "Not followed.", "following": false, "missed": false }));
    };
    // One that stopped because nobody asked is followed again now that someone does, as the project's trust says now
    if follower.can_resume() {
        match follow_from(app, key.1.clone(), Some(&follower)) {
            Ok(()) => follower = state.0.lock().map_err(|_| String::from("The logs are busy."))?.get(&key).cloned().unwrap_or(follower),
            Err(err) => {
                follower.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                follower.set_status(err);
            }
        }
    }
    *follower.asked.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    let lines = follower.lines.lock().unwrap_or_else(|e| e.into_inner());
    let missed = lines.front().is_some_and(|first| first.seq > since.saturating_add(1)) && since > 0;
    let after: Vec<&Line> = lines.iter().filter(|l| l.seq > since).collect();
    let status = follower.status.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Ok(serde_json::json!({ "lines": after, "status": status, "following": !follower.stopped(), "missed": missed }))
}

/// A path of this computer as a source names it: from the project's root, from `~`, or whole.
pub(crate) fn local_path(root: &Path, home: Option<&Path>, path: &str) -> PathBuf {
    let path = path.trim();
    if let (Some(rest), Some(home)) = (path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")), home) {
        return home.join(rest);
    }
    let path = Path::new(path);
    if path.is_absolute() { path.to_path_buf() } else { root.join(path) }
}

/// Whether `source` reads from outside the project: a server over ssh, or a path out of its folder (absolute, `~/`,
/// `..`, or through a link). An untrusted project's files may name such a source, so it's read only once the project
/// is trusted, and a browser can't add one.
pub(crate) fn reaches_outside(root: &Path, home: Option<&Path>, source: &LogSource) -> bool {
    matches!(source.kind, SourceKind::Ssh | SourceKind::Plugin) || !stays_within(root, &local_path(root, home, &source.path))
}

/// Whether `path`, links followed as far as it exists, is in `root`'s folder.
pub(crate) fn stays_within(root: &Path, path: &Path) -> bool {
    crate::common::real_relative(root, path).is_some()
}

/// The open project's root, when its log sources may read only inside it (it isn't trusted).
pub(crate) fn kept_within(app: &AppCtx, root: &Path) -> Option<PathBuf> {
    let trusted = app.state::<crate::datatypes::SharedAppData>().lock().is_ok_and(|global| super::page_scripts::is_trusted(&global.data, &root.to_string_lossy()));
    (!trusted).then(|| root.to_path_buf())
}

/// Why an untrusted project's `source` isn't read.
pub(crate) const OUTSIDE_UNTRUSTED: &str = "This source reads from outside the project: trust the project to read it.";

/// Whether `name` matches `pattern`, `*` and `?` as wildcards, case aside.
pub fn matches(pattern: &str, name: &str) -> bool {
    crate::common::glob_match(pattern, name, true, true)
}

/// The newest file in `dir` whose name matches `pattern`.
fn newest(dir: &Path, pattern: &str) -> Option<PathBuf> {
    let pattern = if pattern.trim().is_empty() { "*.log" } else { pattern.trim() };
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| matches(pattern, &e.file_name().to_string_lossy()))
        .filter_map(|e| {
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            Some((meta.modified().ok()?, e.path()))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
        .map(|(_, path)| path)
}

/// Every file in `dir` whose name matches `pattern`, oldest first.
pub(crate) fn matching(dir: &Path, pattern: &str) -> Vec<PathBuf> {
    let pattern = if pattern.trim().is_empty() { "*.log" } else { pattern.trim() };
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = read
        .flatten()
        .filter(|e| matches(pattern, &e.file_name().to_string_lossy()))
        .filter_map(|e| {
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            Some((meta.modified().ok()?, e.path()))
        })
        .collect();
    files.sort();
    files.into_iter().map(|(_, p)| p).collect()
}

/// Follows a file or a folder's newest file of this computer until stopped.
/// `within`: an untrusted project's folder, which every file read must be in, links followed.
/// `from`: the file and how far it was read when following it lapsed, to read on from.
fn follow_local(f: &Follower, root: &Path, home: Option<&Path>, source: &LogSource, within: Option<&Path>, from: Option<(PathBuf, u64)>) {
    let path = local_path(root, home, &source.path);
    // The file followed, how far it's been read, and a line not ended yet
    let mut current: Option<(PathBuf, u64)> = from;
    if let Some((file, _)) = &current {
        f.set_status(format!("Following {}.", file.display()));
    }
    let mut partial = LineBuffer::default();
    let mut waiting = None;
    while !f.stopped() {
        let target = match source.kind {
            SourceKind::Folder => newest(&path, &source.pattern),
            _ => path.is_file().then(|| path.clone()),
        }
        .filter(|file| within.is_none_or(|w| stays_within(w, file)));
        match target {
            None => {
                let why = match source.kind {
                    SourceKind::Folder => format!("Waiting for a file in {} matching {}.", path.display(), if source.pattern.is_empty() { "*.log" } else { &source.pattern }),
                    _ => format!("Waiting for {}.", path.display()),
                };
                if waiting.as_ref() != Some(&why) {
                    f.set_status(why.clone());
                    waiting = Some(why);
                }
            }
            Some(file) => {
                waiting = None;
                let len = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
                let changed = current.as_ref().is_none_or(|(p, _)| *p != file);
                if changed {
                    if current.is_some() {
                        f.push(&format!("Following {}.", file.display()), true);
                    }
                    current = Some((file.clone(), first_offset(&file, len)));
                    partial.clear();
                    f.set_status(format!("Following {}.", file.display()));
                }
                let Some((_, offset)) = current.as_mut() else { continue };
                if len < *offset {
                    f.push(&format!("{} started again.", file.display()), true);
                    *offset = 0;
                    partial.clear();
                }
                if len > *offset {
                    match read_from(&file, *offset, len) {
                        Ok(bytes) => {
                            *offset += bytes.len() as u64;
                            partial.feed(&bytes, |line| f.push(&String::from_utf8_lossy(line), false));
                        }
                        Err(err) => f.set_status(format!("{} can't be read: {err}", file.display())),
                    }
                }
            }
        }
        std::thread::sleep(EVERY);
    }
    // (Up to the last whole line given: a line not ended yet is read again)
    *f.resume.lock().unwrap_or_else(|e| e.into_inner()) = current.map(|(file, offset)| (file, offset.saturating_sub(partial.partial.len() as u64)));
}

/// Where a file is first read from: its last `FIRST_READ` bytes, from the start of a line.
fn first_offset(file: &Path, len: u64) -> u64 {
    if len <= FIRST_READ {
        return 0;
    }
    let from = len - FIRST_READ;
    match read_from(file, from, len) {
        Ok(bytes) => bytes.iter().position(|b| *b == b'\n').map_or(len, |at| from + at as u64 + 1),
        Err(_) => len,
    }
}

/// `file`'s bytes from `from` to `to`, at most a megabyte at a time.
pub(crate) fn read_from(file: &Path, from: u64, to: u64) -> std::io::Result<Vec<u8>> {
    let mut f = std::fs::File::open(file)?;
    f.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    f.take((to - from).min(1024 * 1024)).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// A shell's single-quoted word, for the command ssh runs on the server.
pub(crate) fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// How ssh is started for `source`: batch mode (no question it could ask), the key filled from the project's
/// values, and `tail -F` of the path on the server.
pub(crate) fn ssh_spec(app: &AppCtx, source: &LogSource, command: &str) -> Result<crate::os::Spec, String> {
    if !valid_host(&source.host) {
        return Err(format!("{} needs a server: a host name or address.", source.name));
    }
    let mut spec = crate::os::Spec::new("ssh").args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=30"]);
    if let Some(port) = source.port {
        spec = spec.args(["-p".to_string(), port.to_string()]);
    }
    if !source.key.trim().is_empty() {
        let (project, global) = crate::shell_view::variable_values(app);
        let key = fill(source.key.trim(), &super::variable_names::Scopes { page: &serde_json::Map::new(), project: &project, global: &global });
        let home = crate::os::of(app).home();
        let key = local_path(Path::new(""), home.as_deref(), &key);
        spec = spec.args(["-i".to_string(), key.to_string_lossy().to_string()]);
    }
    let target = if source.user.is_empty() { source.host.clone() } else { format!("{}@{}", source.user, source.host) };
    Ok(spec.args(["--".to_string(), target, command.to_string()]).piped_out().piped_err().own_group().end_on_drop())
}

/// How often a plugin's log is asked for its new lines (it asks its service, over the network); quick in tests.
#[cfg(not(test))]
pub(crate) const PLUGIN_EVERY: Duration = Duration::from_secs(5);
#[cfg(test)]
pub(crate) const PLUGIN_EVERY: Duration = Duration::from_millis(20);

/// Follows a plugin's log: its recent lines, then what's new every `PLUGIN_EVERY`, until stopped.
fn follow_plugin(f: &Follower, app: &AppCtx, source: &LogSource) {
    let mut cursor = f.cursor.lock().unwrap_or_else(|e| e.into_inner()).clone();
    f.set_status(format!("Reading {} through {}.", source.path, source.plugin));
    while !f.stopped() {
        match crate::app::block_on(crate::plugins::commands::log_lines_in(app, &source.plugin, source.path.trim(), &cursor)) {
            Ok((lines, next)) => {
                for line in lines {
                    f.push(&line, false);
                }
                cursor = next;
                *f.cursor.lock().unwrap_or_else(|e| e.into_inner()) = cursor.clone();
                f.set_status(format!("Following {} through {}.", source.path, source.plugin));
            }
            Err(err) => f.set_status(format!("{} couldn't be read: {err}", source.path)),
        }
        let asked = Instant::now();
        while !f.stopped() && asked.elapsed() < PLUGIN_EVERY {
            std::thread::sleep(EVERY);
        }
    }
}

/// Follows a file on a server through ssh until stopped, or ssh ends.
fn follow_ssh(f: &Follower, os: &dyn crate::os::Os, spec: &crate::os::Spec, source: &LogSource) {
    let mut started = match os.start_blocking(spec) {
        Ok(started) => started,
        Err(err) => {
            f.set_status(format!("ssh couldn't be started: {err}. Is OpenSSH installed?"));
            return;
        }
    };
    f.set_status(format!("Following {} on {}.", source.path, source.host));
    let errors = started.stderr.take();
    let out = started.stdout.take();
    std::thread::scope(|scope| {
        if let Some(errors) = errors {
            scope.spawn(move || each_line(errors, |line| f.push(&format!("ssh: {line}"), true)));
        }
        let reader = out.map(|out| {
            scope.spawn(move || {
                let mut out = std::io::BufReader::new(out);
                let mut lines = LineBuffer::default();
                loop {
                    let got = match out.fill_buf() {
                        Ok([]) | Err(_) => break,
                        Ok(got) => got,
                    };
                    lines.feed(got, |line| f.push(&String::from_utf8_lossy(line), false));
                    let used = got.len();
                    out.consume(used);
                }
                if !lines.partial.is_empty() {
                    f.push(&String::from_utf8_lossy(&lines.partial), false);
                }
            })
        });
        while !f.stopped() && !reader.as_ref().is_some_and(|r| r.is_finished()) {
            std::thread::sleep(EVERY);
        }
        started.process.kill();
    });
    let ended = started.process.wait().ok();
    if !f.stopped() {
        f.set_status(match ended {
            Some(exit) if exit.success() => String::from("ssh ended."),
            _ => format!("ssh couldn't follow {} on {}: see its messages above.", source.path, source.host),
        });
    }
}

// The AI Guide: suggesting log sources
pub mod guide;
pub use guide::logs_guide;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn project(dir: &Path) -> AppCtx {
        let (app, _) = crate::app::tests::test_app(dir);
        let root = dir.join("repo");
        std::fs::create_dir_all(&root).unwrap();
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = root.to_string_lossy().into_owned();
        app
    }

    /// A line with no end is given cut at `MOST_LINE`, the rest of it let go up to its end: what's kept never grows
    /// with it.
    #[test]
    fn a_line_with_no_end_is_cut_and_never_fills_memory() {
        let mut buffer = LineBuffer::default();
        let mut lines: Vec<Vec<u8>> = Vec::new();
        for _ in 0..50 {
            buffer.feed(&[b'x'; 4096], |line| lines.push(line.to_vec()));
            assert!(buffer.partial.len() <= MOST_LINE + 4096, "kept {}", buffer.partial.len());
        }
        buffer.feed(b"more\nnext\npart", |line| lines.push(line.to_vec()));
        assert_eq!(lines.len(), 2);
        assert!(lines[0].len() > MOST_LINE && lines[0].iter().all(|b| *b == b'x'), "the long line, cut");
        assert_eq!(lines[1], b"next\n");
        assert_eq!(buffer.partial, b"part");
    }

    /// Lines asked for after any number, the largest too, never panic.
    #[test]
    fn lines_after_the_largest_number_are_none() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let key = (root(&app).unwrap().to_string_lossy().to_string(), String::from("app"));
        let follower = Arc::new(Follower::default());
        follower.push("one", false);
        app.state::<LogsState>().0.lock().unwrap().insert(key, follower.clone());
        let got = logs_lines(&app, String::from("app"), u64::MAX).unwrap();
        assert_eq!(got["lines"], serde_json::json!([]));
        assert_eq!(got["missed"], serde_json::json!(false));
        follower.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// A source nobody asked about for a while stops, and says so however late the next ask comes; that ask follows
    /// it again from where it stopped: lines keep their numbers, none is given twice, and what was written meanwhile
    /// arrives. (Once the Logs page was left for a minute, the next ask made the stopped source look followed, and
    /// no line ever arrived again.)
    #[test]
    fn a_source_that_stopped_unasked_is_followed_again_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let log = dir.path().join("repo/app.log");
        std::fs::write(&log, "first\nsecond\n").unwrap();
        let source = LogSource { id: String::from("app"), name: String::from("App"), path: String::from("app.log"), ..Default::default() };
        save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        logs_follow(&app, String::from("app")).unwrap();
        assert_eq!(lines_until(&app, "app", |l| l.len() >= 2), ["first", "second"]);
        let key = (root(&app).unwrap().to_string_lossy().to_string(), String::from("app"));
        let follower = app.state::<LogsState>().0.lock().unwrap().get(&key).cloned().unwrap();
        // (What a minute unasked does)
        follower.lapsed.store(true, std::sync::atomic::Ordering::Relaxed);
        let started = Instant::now();
        while !follower.ended.load(std::sync::atomic::Ordering::Relaxed) && started.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(follower.stopped() && follower.can_resume(), "stopped for good, its thread ended");
        std::fs::OpenOptions::new().append(true).open(&log).unwrap().write_all(b"third\n").unwrap();
        assert_eq!(lines_until(&app, "app", |l| l.len() >= 3), ["first", "second", "third"]);
        let got = logs_lines(&app, String::from("app"), 2).unwrap();
        assert_eq!((got["lines"][0]["seq"].clone(), got["lines"][0]["text"].clone(), got["following"].clone(), got["missed"].clone()), (serde_json::json!(3), serde_json::json!("third"), serde_json::json!(true), serde_json::json!(false)));
        // One stopped on purpose stays stopped
        logs_stop(&app, String::from("app")).unwrap();
        assert_eq!(logs_lines(&app, String::from("app"), 0).unwrap()["following"], false);
    }

    /// A source edited to read another file is followed there when next asked for, its lines' numbers going on; one
    /// only renamed goes on as it was. (It went on following its old file.)
    #[test]
    fn a_source_edited_to_another_file_is_followed_there() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        std::fs::write(dir.path().join("repo/old.log"), "from old\n").unwrap();
        std::fs::write(dir.path().join("repo/new.log"), "from new\n").unwrap();
        let save = |name: &str, path: &str| {
            let source = LogSource { id: String::from("app"), name: name.into(), path: path.into(), ..Default::default() };
            save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
            logs_follow(&app, String::from("app")).unwrap();
        };
        save("App", "old.log");
        assert_eq!(lines_until(&app, "app", |l| !l.is_empty()), ["from old"]);
        save("Shop", "old.log");
        assert_eq!(logs_lines(&app, String::from("app"), 0).unwrap()["lines"][0]["text"], "from old", "renamed, its lines stay");
        save("Shop", "new.log");
        assert_eq!(lines_until(&app, "app", |l| !l.is_empty()), ["from new"]);
        assert_eq!(logs_lines(&app, String::from("app"), 1).unwrap()["lines"][0]["seq"], 2);
        logs_stop(&app, String::from("app")).unwrap();
    }

    /// What a source keeps is held to `MOST_KEPT` bytes as well as `MOST_LINES` lines: the oldest are let go.
    #[test]
    fn a_sources_kept_lines_are_held_to_a_size() {
        let follower = Follower::default();
        let long = "x".repeat(MOST_LINE);
        for _ in 0..(MOST_KEPT / MOST_LINE + 50) {
            follower.push(&long, false);
        }
        let lines = follower.lines.lock().unwrap();
        let held: usize = lines.iter().map(|l| l.text.len()).sum();
        assert!(held <= MOST_KEPT, "{held}");
        assert_eq!(held, follower.kept.load(std::sync::atomic::Ordering::Relaxed));
        assert!(lines.front().unwrap().seq > 1, "the oldest were let go");
    }

    /// Trusts the open project, as its own sources outside it need.
    pub(crate) fn trust(app: &AppCtx) {
        let root = root(app).unwrap().to_string_lossy().into_owned();
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), serde_json::json!([root]));
    }

    /// An untrusted project's sources never reach outside it: a server, a path out of its folder, or a link from in
    /// it to a file outside; trusted, they do. A browser can't add such a source, or change one.
    #[test]
    fn an_untrusted_projects_sources_stay_in_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let root = root(&app).unwrap();
        std::fs::write(dir.path().join("secret.txt"), "the key\n").unwrap();
        std::fs::write(root.join("app.log"), "fine\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join("secret.txt"), root.join("linked.log")).unwrap();
        let source = |id: &str, kind: SourceKind, path: String| LogSource { id: id.to_string(), name: id.to_string(), kind, host: String::from("web1"), path, ..Default::default() };
        let sources = vec![
            source("ssh", SourceKind::Ssh, String::from("/var/log/a")),
            source("abs", SourceKind::File, dir.path().join("secret.txt").to_string_lossy().into_owned()),
            source("up", SourceKind::File, String::from("../secret.txt")),
            source("linked", SourceKind::File, String::from("linked.log")),
            source("in", SourceKind::File, String::from("app.log")),
        ];
        save_log_settings(&app, LogSettings { sources: sources.clone(), ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        for id in ["ssh", "abs", "up"] {
            assert_eq!(logs_follow(&app, id.to_string()), Err(String::from(OUTSIDE_UNTRUSTED)), "{id}");
        }
        #[cfg(unix)]
        assert_eq!(logs_follow(&app, String::from("linked")), Err(String::from(OUTSIDE_UNTRUSTED)));
        logs_follow(&app, String::from("in")).unwrap();
        assert_eq!(lines_until(&app, "in", |l| !l.is_empty()), vec![String::from("fine")]);
        // A browser keeps what's saved, but adds or changes no source outside
        save_log_settings_from(&app, LogSettings { sources: sources.clone(), ..Default::default() }, &crate::services::whole_files::Base::unchecked(), true).unwrap();
        let mut changed = sources.clone();
        changed[1].path = String::from("/etc/shadow");
        assert!(save_log_settings_from(&app, LogSettings { sources: changed, ..Default::default() }, &crate::services::whole_files::Base::unchecked(), true).unwrap_err().contains("outside the project"));
        trust(&app);
        logs_follow(&app, String::from("up")).unwrap();
        assert_eq!(lines_until(&app, "up", |l| !l.is_empty()), vec![String::from("the key")]);
    }

    /// A source followed before the project's trust changed is followed again as its trust says now: trusting lets
    /// it read a link out of the project that appeared while it was kept inside, untrusting keeps it inside again
    /// (and stops one reaching outside altogether).
    #[cfg(unix)]
    #[test]
    fn a_followed_source_starts_again_when_the_projects_trust_changes() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let root = root(&app).unwrap();
        std::fs::write(dir.path().join("secret.txt"), "the key\n").unwrap();
        let source = |id: &str, path: &str| LogSource { id: id.to_string(), name: id.to_string(), kind: SourceKind::File, path: path.to_string(), ..Default::default() };
        let sources = vec![source("current", "current.log"), source("up", "../secret.txt")];
        save_log_settings(&app, LogSettings { sources, ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        let follower_within = |id: &str| {
            let key = (root.to_string_lossy().to_string(), id.to_string());
            app.state::<LogsState>().0.lock().unwrap().get(&key).map(|f| f.within.clone())
        };
        // Untrusted, while the file isn't there yet: kept inside, so the link that then appears isn't read
        logs_follow(&app, String::from("current")).unwrap();
        assert_eq!(follower_within("current"), Some(Some(root.clone())));
        std::os::unix::fs::symlink(dir.path().join("secret.txt"), root.join("current.log")).unwrap();
        // Trusted: followed again, and the link is read
        trust(&app);
        logs_follow(&app, String::from("current")).unwrap();
        assert_eq!(follower_within("current"), Some(None));
        assert_eq!(lines_until(&app, "current", |l| !l.is_empty()), vec![String::from("the key")]);
        logs_follow(&app, String::from("up")).unwrap();
        assert_eq!(lines_until(&app, "up", |l| !l.is_empty()), vec![String::from("the key")]);
        // Untrusted again: what reaches outside now stops
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.remove("app-trusted-projects");
        assert_eq!(logs_follow(&app, String::from("current")), Err(String::from(OUTSIDE_UNTRUSTED)));
        assert_eq!(logs_follow(&app, String::from("up")), Err(String::from(OUTSIDE_UNTRUSTED)));
        for id in ["current", "up"] {
            assert_eq!(logs_lines(&app, id.to_string(), 0).unwrap()["following"], serde_json::json!(false), "{id}");
        }
        // Trusted, then untrusted while the file isn't there: followed again kept inside
        std::fs::remove_file(root.join("current.log")).unwrap();
        trust(&app);
        logs_follow(&app, String::from("current")).unwrap();
        assert_eq!(follower_within("current"), Some(None));
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.remove("app-trusted-projects");
        logs_follow(&app, String::from("current")).unwrap();
        assert_eq!(follower_within("current"), Some(Some(root.clone())));
    }

    /// (2026-12-09) A server's source with a bad host, written straight into the file, isn't kept as followed: every
    /// ask says why, never "Starting…" with nothing following.
    #[test]
    fn a_bad_host_written_into_the_file_is_never_left_starting() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let played = crate::os::play(&app);
        trust(&app);
        let file = root(&app).unwrap().join(SETTINGS_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let source = LogSource { id: String::from("web"), name: String::from("Web"), kind: SourceKind::Ssh, host: String::from("-oProxyCommand=x"), path: String::from("/var/log/a"), ..Default::default() };
        std::fs::write(&file, serde_json::to_string(&LogSettings { sources: vec![source], ..Default::default() }).unwrap()).unwrap();
        for _ in 0..2 {
            assert_eq!(logs_follow(&app, String::from("web")), Err(String::from("Web needs a server: a host name or address.")));
            assert_eq!(logs_lines(&app, String::from("web"), 0).unwrap()["following"], serde_json::json!(false));
        }
        assert!(played.calls_of("ssh").is_empty());
    }

    /// (2026-12-09) A source's pattern of many `*`s against a long name ends at once, and matches as before.
    #[test]
    fn a_pattern_of_many_stars_ends_on_a_long_name() {
        assert!(!matches(&format!("{}b", "*a".repeat(20)), &"a".repeat(255)));
        assert!(matches("APP-??.LOG", "app-01.log"));
        assert!(!matches("app-?.log", "app-01.log"));
    }

    /// A server's error output with no line end is given a line at a time, cut at `MOST_LINE`, while ssh still runs:
    /// it's never gathered whole first (a line with no end grew without limit, and showed nothing).
    #[test]
    fn a_servers_error_output_with_no_line_end_is_cut_as_it_comes() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let played = crate::os::play(&app);
        played.program("ssh", |mut call| {
            use std::io::Write;
            let _ = call.stderr.write_all(&vec![b'x'; MOST_LINE * 4]);
            let _ = call.stderr.flush();
            call.wait_until_ended();
            0
        });
        let source = LogSource { id: String::from("web"), name: String::from("Web"), kind: SourceKind::Ssh, host: String::from("web1"), path: String::from("/var/log/a"), ..Default::default() };
        save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        trust(&app);
        logs_follow(&app, String::from("web")).unwrap();
        let lines = lines_until(&app, "web", |l| !l.is_empty());
        assert!(!lines.is_empty() && lines.iter().all(|l| l.starts_with("ssh: x") && l.len() <= MOST_LINE + 16), "{:?}", lines.iter().map(String::len).collect::<Vec<_>>());
        logs_stop(&app, String::from("web")).unwrap();
    }

    /// Lines of `source` after `since`, waited for until `done` says they're all there.
    fn lines_until(app: &AppCtx, source: &str, done: impl Fn(&[String]) -> bool) -> Vec<String> {
        let started = Instant::now();
        loop {
            let got = logs_lines(app, source.to_string(), 0).unwrap();
            let texts: Vec<String> = got["lines"].as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap().to_string()).collect();
            if done(&texts) || started.elapsed() > Duration::from_secs(60) {
                return texts;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A plugin's log (the spec's `logSources`): its sources listed, its recent lines then those after the cursor
    /// it gave followed, once the project is trusted.
    #[cfg(feature = "test-support")]
    #[test]
    fn a_plugins_log_is_followed_from_its_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let mut manifest: serde_json::Value = serde_json::from_str(include_str!("../../tests/fixtures/plugins/test/plugin.json")).unwrap();
        manifest["id"] = serde_json::json!("cloud");
        manifest["contributes"] = serde_json::json!(["logSources"]);
        let asked = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
        let heard = asked.clone();
        crate::plugins::commands::show_plugins(
            &app,
            vec![manifest],
            Box::new(|_, _, _| serde_json::Value::Null),
            Box::new(move |_, request| {
                if request.get("logSources").is_some() {
                    return serde_json::json!([{ "id": "web-prod", "name": "Web (production)" }]);
                }
                let input = request["logLines"].clone();
                heard.lock().unwrap().push(input.clone());
                match input["cursor"].as_str() {
                    Some("") => serde_json::json!({ "lines": ["2026-12-08 ERROR first", "2026-12-08 INFO second"], "cursor": "c1" }),
                    Some("c1") => serde_json::json!({ "lines": ["2026-12-08 INFO third"], "cursor": "c2" }),
                    _ => serde_json::json!({ "lines": [], "cursor": "c2" }),
                }
            }),
            Box::new(|_| Vec::new()),
            serde_json::json!([]),
        )
        .unwrap();
        let listed = crate::app::block_on(crate::plugins::commands::plugin_log_sources(app.clone())).unwrap();
        assert_eq!(listed, vec![serde_json::json!({ "plugin": "cloud", "pluginName": "Test Plugin", "id": "web-prod", "name": "Web (production)" })]);
        let source = LogSource { id: String::from("web"), name: String::from("Web"), kind: SourceKind::Plugin, plugin: String::from("cloud"), path: String::from("web-prod"), ..Default::default() };
        save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        assert_eq!(logs_follow(&app, String::from("web")), Err(String::from(OUTSIDE_UNTRUSTED)), "a service's log waits for trust");
        trust(&app);
        logs_follow(&app, String::from("web")).unwrap();
        let lines = lines_until(&app, "web", |l| l.len() >= 3);
        assert_eq!(lines, vec!["2026-12-08 ERROR first", "2026-12-08 INFO second", "2026-12-08 INFO third"]);
        assert_eq!(asked.lock().unwrap()[1], serde_json::json!({ "source": "web-prod", "cursor": "c1" }));
        logs_stop(&app, String::from("web")).unwrap();
    }

    #[test]
    fn every_place_a_value_is_named_is_filled_any_case() {
        let fill = |text: &str, values: &[(&str, Value)]| {
            let project: HashMap<String, Value> = values.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
            super::fill(text, &super::super::variable_names::Scopes { page: &serde_json::Map::new(), project: &project, global: &HashMap::new() })
        };
        let values = [("Env", serde_json::json!("prod")), ("loop", serde_json::json!("{LOOP}"))];
        assert_eq!(fill("~/.ssh/{env}/{ENV}.pem é {Env}", &values), "~/.ssh/prod/prod.pem é prod");
        assert_eq!(fill("{loop}-{loop}", &values), "{LOOP}-{LOOP}");
        assert_eq!(fill("{", &values), "{");
        // (A value naming another's token is never filled in turn)
        let chained = [("a", Value::from("{b}")), ("b", Value::from("secret"))];
        assert_eq!(fill("{a} {B}", &chained), "{b} secret");
        // (Its own name before another case of it, whichever comes first)
        let alike = [("KEY", Value::from("one")), ("key", Value::from("two"))];
        assert_eq!(fill("{key} {KEY} {Key}", &alike), "two one one");
    }

    #[test]
    fn names_match_patterns_with_wildcards_whatever_their_case() {
        assert!(matches("*.log", "app.LOG"));
        assert!(matches("app-??.log", "app-01.log"));
        assert!(!matches("*.log", "app.log.gz"));
        assert!(matches("*", "anything"));
    }

    #[test]
    fn settings_are_saved_in_the_project_and_checked() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        assert_eq!(log_settings(&app).unwrap(), LogSettings::default(), "none saved yet");
        let source = LogSource { id: String::from("api"), name: String::from("API"), path: String::from("logs/api.log"), ..Default::default() };
        let settings = LogSettings { sources: vec![source.clone()], filters: vec![SavedFilter { name: String::from("Errors"), level: String::from("error"), ..Default::default() }], watches: vec![String::from("Exception")], runbooks: [(String::from("Exception"), String::from("/runbook-page"))].into() };
        save_log_settings(&app, settings.clone(), &crate::services::whole_files::Base::unchecked()).unwrap();
        assert!(dir.path().join("repo").join(SETTINGS_FILE).is_file());
        assert_eq!(log_settings(&app).unwrap(), settings);
        let twice = LogSettings { sources: vec![source.clone(), source.clone()], ..Default::default() };
        assert!(save_log_settings(&app, twice, &crate::services::whole_files::Base::unchecked()).is_err(), "ids are unique");
        let bad_host = LogSource { id: String::from("s"), name: String::from("S"), kind: SourceKind::Ssh, host: String::from("-oProxyCommand=x"), path: String::from("/var/log/a"), ..Default::default() };
        assert!(save_log_settings(&app, LogSettings { sources: vec![bad_host], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).is_err(), "a host is never an option");
    }

    #[test]
    fn a_file_is_followed_as_it_grows_and_read_again_when_it_starts_again() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let log = dir.path().join("repo/logs/app.log");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        std::fs::write(&log, "first\nsecond\n").unwrap();
        let source = LogSource { id: String::from("app"), name: String::from("App"), path: String::from("logs/app.log"), ..Default::default() };
        save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        logs_follow(&app, String::from("app")).unwrap();
        assert_eq!(lines_until(&app, "app", |l| l.len() >= 2), ["first", "second"]);
        std::fs::OpenOptions::new().append(true).open(&log).unwrap().write_all(b"third\npart").unwrap();
        assert_eq!(lines_until(&app, "app", |l| l.len() >= 3), ["first", "second", "third"], "a line not ended waits");
        std::fs::write(&log, "new\n").unwrap();
        let lines = lines_until(&app, "app", |l| l.last().is_some_and(|l| l == "new"));
        assert!(lines.iter().any(|l| l.ends_with("started again.")) && lines.last().unwrap() == "new", "{lines:?}");
        logs_stop(&app, String::from("app")).unwrap();
        assert_eq!(logs_lines(&app, String::from("app"), 0).unwrap()["following"], false);
    }

    #[test]
    fn a_folder_follows_its_newest_matching_file() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let logs = dir.path().join("repo/logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("a.log"), "in a\n").unwrap();
        std::fs::write(logs.join("notes.txt"), "not a log\n").unwrap();
        let source = LogSource { id: String::from("all"), name: String::from("All"), kind: SourceKind::Folder, path: String::from("logs"), ..Default::default() };
        save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        logs_follow(&app, String::from("all")).unwrap();
        assert_eq!(lines_until(&app, "all", |l| !l.is_empty()), ["in a"]);
        // A newer file: followed from then on
        std::fs::write(logs.join("b.log"), "in b\n").unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options().write(true).open(logs.join("b.log")).unwrap().set_modified(later).unwrap();
        let lines = lines_until(&app, "all", |l| l.last().is_some_and(|l| l == "in b"));
        assert!(lines.iter().any(|l| l.starts_with("Following ") && l.contains("b.log")), "{lines:?}");
        assert!(!lines.iter().any(|l| l.contains("not a log")));
    }

    #[test]
    fn a_servers_file_is_followed_through_ssh_in_batch_mode_with_its_key() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let played = crate::os::play(&app);
        played.set_home(dir.path().join("home"));
        played.program("ssh", |mut call| {
            use std::io::Write;
            let _ = writeln!(call.stdout, "from the server");
            let _ = writeln!(call.stderr, "Warning: added host");
            call.wait_until_ended();
            0
        });
        let source = LogSource { id: String::from("web"), name: String::from("Web"), kind: SourceKind::Ssh, host: String::from("web1.example.com"), user: String::from("deploy"), port: Some(2222), path: String::from("/var/log/app's.log"), key: String::from("~/.ssh/deploy"), ..Default::default() };
        save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &crate::services::whole_files::Base::unchecked()).unwrap();
        trust(&app);
        logs_follow(&app, String::from("web")).unwrap();
        let lines = lines_until(&app, "web", |l| l.len() >= 2);
        assert!(lines.contains(&String::from("from the server")) && lines.contains(&String::from("ssh: Warning: added host")), "{lines:?}");
        let call = played.calls_of("ssh").pop().unwrap();
        let key = dir.path().join("home/.ssh/deploy").to_string_lossy().to_string();
        assert_eq!(call.args, ["-o", "BatchMode=yes", "-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=30", "-p", "2222", "-i", &key, "--", "deploy@web1.example.com", "tail -n 500 -F -- '/var/log/app'\\''s.log'"]);
        logs_stop(&app, String::from("web")).unwrap();
        let started = Instant::now();
        while played.is_running(call.pid) && started.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!played.is_running(call.pid), "stopping ends ssh");
    }

    use std::io::Write;
}
