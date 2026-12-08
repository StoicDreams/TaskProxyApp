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
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    #[default]
    File,
    Folder,
    Ssh,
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
    next: Mutex<u64>,
    /// How it's going: following, or why it can't.
    status: Mutex<String>,
    asked: Mutex<Option<Instant>>,
    stop: std::sync::atomic::AtomicBool,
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
        let mut lines = self.lines.lock().unwrap_or_else(|e| e.into_inner());
        lines.push_back(Line { seq, text, at, note });
        while lines.len() > MOST_LINES {
            lines.pop_front();
        }
    }

    fn set_status(&self, status: impl Into<String>) {
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = status.into();
    }

    fn stopped(&self) -> bool {
        self.stop.load(std::sync::atomic::Ordering::Relaxed)
            || self.asked.lock().ok().and_then(|a| *a).is_some_and(|at| at.elapsed() > UNASKED)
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

/// `text` with each `{NAME}` of `values` (their names any case) filled with its value.
fn fill(text: &str, values: &[(String, Value)]) -> String {
    let mut out = text.to_string();
    for (name, value) in values {
        let value = match value {
            Value::String(s) => s.clone(),
            Value::Null => continue,
            other => other.to_string(),
        };
        let token = format!("{{{name}}}");
        if let Some(at) = out.to_lowercase().find(&token.to_lowercase()) {
            out.replace_range(at..at + token.len(), &value);
        }
    }
    out
}

/// The open project's log settings (none saved: empty).
pub fn log_settings(app: &AppCtx) -> Result<LogSettings, String> {
    let file = root(app)?.join(SETTINGS_FILE);
    match std::fs::read_to_string(&file) {
        Ok(text) => serde_json::from_str(&text).map_err(|err| format!("{SETTINGS_FILE} can't be read: {err}")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(LogSettings::default()),
        Err(err) => Err(format!("{SETTINGS_FILE} can't be read: {err}")),
    }
}

/// Saves the open project's log settings: each source named and with somewhere to read, ids unique.
pub fn save_log_settings(app: &AppCtx, settings: LogSettings) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    for source in &settings.sources {
        if source.id.trim().is_empty() || !ids.insert(source.id.clone()) {
            return Err(String::from("Each log source needs an id of its own."));
        }
        if source.name.trim().is_empty() {
            return Err(String::from("Each log source needs a name."));
        }
        if source.path.trim().is_empty() {
            return Err(format!("{} needs a path.", source.name));
        }
        if source.kind == SourceKind::Ssh && !valid_host(&source.host) {
            return Err(format!("{} needs a server: a host name or address.", source.name));
        }
        if source.kind == SourceKind::Ssh && !source.user.is_empty() && !source.user.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
            return Err(format!("{}'s user name can only have letters, digits, '.', '_' and '-'.", source.name));
        }
    }
    let file = root(app)?.join(SETTINGS_FILE);
    let text = serde_json::to_string_pretty(&settings).map_err(|err| err.to_string())? + "\n";
    crate::common::write_atomic(&file, text.as_bytes()).map_err(|err| format!("{SETTINGS_FILE} can't be saved: {err}"))
}

/// A server's name as ssh takes it: letters, digits, `.`, `-`, `:` (IPv6), never starting with `-` (an option).
fn valid_host(host: &str) -> bool {
    !host.is_empty() && !host.starts_with('-') && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c))
}

/// Starts following `source` of the open project, unless it's followed already.
pub fn logs_follow(app: &AppCtx, source: String) -> Result<(), String> {
    let root = root(app)?;
    let settings = log_settings(app)?;
    let source = settings.sources.into_iter().find(|s| s.id == source).ok_or_else(|| String::from("That log source isn't in this project's sources."))?;
    let key = (root.to_string_lossy().to_string(), source.id.clone());
    let state = app.state::<LogsState>();
    let mut followed = state.0.lock().map_err(|_| String::from("The logs are busy."))?;
    if let Some(follower) = followed.get(&key)
        && !follower.stopped()
    {
        *follower.asked.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        return Ok(());
    }
    let follower = Arc::new(Follower::default());
    *follower.asked.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    follower.set_status("Starting…");
    followed.insert(key, follower.clone());
    drop(followed);
    match source.kind {
        SourceKind::File | SourceKind::Folder => {
            let home = crate::os::of(app).home();
            // (A thread of its own, never the runtime's: closing the app never waits for a log to stop)
            spawn_named("log", move || follow_local(&follower, &root, home.as_deref(), &source));
        }
        SourceKind::Ssh => {
            let spec = ssh_spec(app, &source, &format!("tail -n 500 -F -- {}", quoted(source.path.trim())))?;
            let os = crate::os::of(app);
            spawn_named("log-ssh", move || follow_ssh(&follower, os.as_ref(), &spec, &source));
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
    let follower = state.0.lock().map_err(|_| String::from("The logs are busy."))?.get(&(root, source)).cloned();
    let Some(follower) = follower else {
        return Ok(serde_json::json!({ "lines": [], "status": "Not followed.", "following": false, "missed": false }));
    };
    *follower.asked.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    let lines = follower.lines.lock().unwrap_or_else(|e| e.into_inner());
    let missed = lines.front().is_some_and(|first| first.seq > since + 1) && since > 0;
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

/// Whether `name` matches `pattern`, `*` and `?` as wildcards, case aside.
pub fn matches(pattern: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&p[1..], n) || (!n.is_empty() && go(p, &n[1..])),
            (Some('?'), Some(_)) => go(&p[1..], &n[1..]),
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b) && go(&p[1..], &n[1..]),
            _ => false,
        }
    }
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    go(&p, &n)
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
fn follow_local(f: &Follower, root: &Path, home: Option<&Path>, source: &LogSource) {
    let path = local_path(root, home, &source.path);
    // The file followed, how far it's been read, and a line not ended yet
    let mut current: Option<(PathBuf, u64)> = None;
    let mut partial: Vec<u8> = Vec::new();
    let mut waiting = None;
    while !f.stopped() {
        let target = match source.kind {
            SourceKind::Folder => newest(&path, &source.pattern),
            _ => path.is_file().then(|| path.clone()),
        };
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
                            partial.extend_from_slice(&bytes);
                            while let Some(end) = partial.iter().position(|b| *b == b'\n') {
                                let line: Vec<u8> = partial.drain(..=end).collect();
                                f.push(&String::from_utf8_lossy(&line), false);
                            }
                        }
                        Err(err) => f.set_status(format!("{} can't be read: {err}", file.display())),
                    }
                }
            }
        }
        std::thread::sleep(EVERY);
    }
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
        let values: Vec<(String, Value)> = project.into_iter().chain(global).collect();
        let key = fill(source.key.trim(), &values);
        let home = crate::os::of(app).home();
        let key = local_path(Path::new(""), home.as_deref(), &key);
        spec = spec.args(["-i".to_string(), key.to_string_lossy().to_string()]);
    }
    let target = if source.user.is_empty() { source.host.clone() } else { format!("{}@{}", source.user, source.host) };
    Ok(spec.args(["--".to_string(), target, command.to_string()]).piped_out().piped_err().own_group().end_on_drop())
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
            scope.spawn(move || {
                for line in std::io::BufReader::new(errors).lines().map_while(Result::ok) {
                    f.push(&format!("ssh: {line}"), true);
                }
            });
        }
        let reader = out.map(|out| {
            scope.spawn(move || {
                let mut out = std::io::BufReader::new(out);
                let mut line = Vec::new();
                while matches!(out.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                    f.push(&String::from_utf8_lossy(&line), false);
                    line.clear();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn project(dir: &Path) -> AppCtx {
        let (app, _) = crate::app::tests::test_app(dir);
        let root = dir.join("repo");
        std::fs::create_dir_all(&root).unwrap();
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = root.to_string_lossy().into_owned();
        app
    }

    /// Lines of `source` after `since`, waited for until `done` says they're all there.
    fn lines_until(app: &AppCtx, source: &str, done: impl Fn(&[String]) -> bool) -> Vec<String> {
        let started = Instant::now();
        loop {
            let got = logs_lines(app, source.to_string(), 0).unwrap();
            let texts: Vec<String> = got["lines"].as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap().to_string()).collect();
            if done(&texts) || started.elapsed() > Duration::from_secs(10) {
                return texts;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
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
        let settings = LogSettings { sources: vec![source.clone()], filters: vec![SavedFilter { name: String::from("Errors"), level: String::from("error"), ..Default::default() }], watches: vec![String::from("Exception")] };
        save_log_settings(&app, settings.clone()).unwrap();
        assert!(dir.path().join("repo").join(SETTINGS_FILE).is_file());
        assert_eq!(log_settings(&app).unwrap(), settings);
        let twice = LogSettings { sources: vec![source.clone(), source.clone()], ..Default::default() };
        assert!(save_log_settings(&app, twice).is_err(), "ids are unique");
        let bad_host = LogSource { id: String::from("s"), name: String::from("S"), kind: SourceKind::Ssh, host: String::from("-oProxyCommand=x"), path: String::from("/var/log/a"), ..Default::default() };
        assert!(save_log_settings(&app, LogSettings { sources: vec![bad_host], ..Default::default() }).is_err(), "a host is never an option");
    }

    #[test]
    fn a_file_is_followed_as_it_grows_and_read_again_when_it_starts_again() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path());
        let log = dir.path().join("repo/logs/app.log");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        std::fs::write(&log, "first\nsecond\n").unwrap();
        let source = LogSource { id: String::from("app"), name: String::from("App"), path: String::from("logs/app.log"), ..Default::default() };
        save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }).unwrap();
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
        save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }).unwrap();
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
        save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }).unwrap();
        logs_follow(&app, String::from("web")).unwrap();
        let lines = lines_until(&app, "web", |l| l.len() >= 2);
        assert!(lines.contains(&String::from("from the server")) && lines.contains(&String::from("ssh: Warning: added host")), "{lines:?}");
        let call = played.calls_of("ssh").pop().unwrap();
        let key = dir.path().join("home/.ssh/deploy").to_string_lossy().to_string();
        assert_eq!(call.args, ["-o", "BatchMode=yes", "-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=30", "-p", "2222", "-i", &key, "--", "deploy@web1.example.com", "tail -n 500 -F -- '/var/log/app'\\''s.log'"]);
        logs_stop(&app, String::from("web")).unwrap();
        let started = Instant::now();
        while played.is_running(call.pid) && started.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!played.is_running(call.pid), "stopping ends ssh");
    }

    use std::io::Write;
}
