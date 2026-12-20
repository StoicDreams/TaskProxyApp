//! Logs (`/logs`): a project's logs without a terminal. Its sources are saved once (`.taskproxy/logs/sources.json`,
//! through `taskproxy::services::logs`) and a click away: a file or folder of this computer, or a file on a server
//! over SSH. Lines arrive live (asked for a batch at a time, after the last one had), errors and warnings marked by
//! their level, JSON lines shown as their fields. Filters by text, and by level and time as chip rows, saved as chips
//! (named in a dialog); lines chosen (Ctrl and Shift for more) or shown are copied; a watched pattern found in a new
//! line raises an alert (patterns added and edited in a dialog). Its Search
//! and Reports tab (`logs_reports.rs`) searches and counts the sources read into the index.

#[path = "logs_reports.rs"]
pub(crate) mod reports;
#[path = "logs_source.rs"]
mod source_form;

use crate::save_conflict;
use fabric_ui::widgets::{ListOptions, Selection};
use fabric_ui::{Rect, Role, Sense, Ui, vec2};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::log_reports::{FORMATS_FILE, LogFormat, Query, Reports};
use taskproxy::services::logs::{LogSettings, LogSource, SavedFilter};

/// How often a source followed is asked for its new lines.
const EVERY: Duration = Duration::from_millis(400);
/// The most lines kept here.
const MOST: usize = taskproxy::services::logs::MOST_LINES;
/// How long a watched pattern waits before it raises another alert.
const WATCH_QUIET: Duration = Duration::from_secs(10);

/// A line's level, least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warning,
    Error,
}

impl Level {
    /// The level a saved filter names (`error`, `warning`, `info`, `debug`).
    fn named(name: &str) -> Option<Level> {
        match name.to_lowercase().as_str() {
            "error" => Some(Level::Error),
            "warning" => Some(Level::Warning),
            "info" => Some(Level::Info),
            "debug" => Some(Level::Debug),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warning => "warning",
            Level::Info => "info",
            Level::Debug => "debug",
        }
    }

    /// The theme colour its lines are marked with.
    fn theme(self) -> Option<&'static str> {
        match self {
            Level::Error => Some("danger"),
            Level::Warning => Some("warning"),
            Level::Info => Some("info"),
            Level::Debug => None,
        }
    }
}

/// A line's level: a JSON line's `level`/`severity`, else as its text says it (`log_reports::level_in`, which the
/// index reads levels with too).
pub fn level_of(text: &str, fields: Option<&[(String, String)]>) -> Option<Level> {
    let word = |w: &str| -> Option<Level> {
        match w.to_lowercase().as_str() {
            "fatal" | "critical" | "crit" | "error" | "err" | "severe" | "emerg" | "alert" => Some(Level::Error),
            "warning" | "warn" => Some(Level::Warning),
            "info" | "information" | "notice" => Some(Level::Info),
            "debug" | "trace" | "verbose" | "fine" => Some(Level::Debug),
            _ => None,
        }
    };
    if let Some(fields) = fields
        && let Some(level) = fields.iter().find(|(k, _)| ["level", "severity", "lvl", "loglevel"].contains(&k.to_lowercase().as_str())).and_then(|(_, v)| word(v))
    {
        return Some(level);
    }
    match taskproxy::services::log_reports::level_in(text)? {
        "error" => Some(Level::Error),
        "warning" => Some(Level::Warning),
        "info" => Some(Level::Info),
        _ => Some(Level::Debug),
    }
}

/// A JSON object's fields, as `name: value`, its message first.
pub fn json_fields(text: &str) -> Option<Vec<(String, String)>> {
    let trimmed = text.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let Value::Object(map) = serde_json::from_str::<Value>(trimmed).ok()? else { return None };
    let mut fields: Vec<(String, String)> = map
        .into_iter()
        .map(|(k, v)| {
            let v = match v {
                Value::String(s) => s,
                other => other.to_string(),
            };
            (k, v)
        })
        .collect();
    fields.sort_by_key(|(k, _)| !["msg", "message", "@m", "text"].contains(&k.to_lowercase().as_str()));
    Some(fields)
}

/// When a line says it was written (a timestamp at its start, or a JSON line's time), in milliseconds since 1970;
/// else when it arrived (`at`).
pub fn time_of(text: &str, fields: Option<&[(String, String)]>, at: i64) -> i64 {
    let parse = |s: &str| -> Option<i64> {
        let s = s.trim().trim_start_matches('[');
        if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
            return Some(t.timestamp_millis());
        }
        for format in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S", "%m/%d/%Y %H:%M:%S"] {
            if let Ok(t) = chrono::NaiveDateTime::parse_from_str(s, format) {
                return crate::clock::local_to_utc(t).map(|t| t.timestamp_millis());
            }
        }
        None
    };
    if let Some(fields) = fields
        && let Some(t) = fields.iter().find(|(k, _)| ["time", "timestamp", "@t", "ts", "date"].contains(&k.to_lowercase().as_str())).and_then(|(_, v)| parse(v))
    {
        return t;
    }
    // The first two words (date and time), or the first
    let mut words = text.split_whitespace();
    let (a, b) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
    parse(&format!("{a} {b}").replace(['[', ']', ','], "").replace("  ", " ")).or_else(|| parse(a.trim_end_matches(']'))).unwrap_or(at)
}

/// A line as it's shown: its level, its fields when it's JSON, and its time.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub seq: u64,
    pub text: String,
    pub note: bool,
    pub level: Option<Level>,
    pub fields: Option<Vec<(String, String)>>,
    pub time: i64,
}

impl Shown {
    pub fn read(seq: u64, text: String, at: i64, note: bool) -> Shown {
        let fields = if note { None } else { json_fields(&text) };
        let level = if note { None } else { level_of(&text, fields.as_deref()) };
        let time = time_of(&text, fields.as_deref(), at);
        Shown { seq, text, note, level, fields, time }
    }

    /// What its row says: a JSON line's fields, else its text.
    pub fn line(&self) -> String {
        match &self.fields {
            Some(fields) => fields.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("   "),
            None => self.text.clone(),
        }
    }
}

/// A batch of lines as `logs_lines` answers it, read into what's shown (fields, level, time) where the answer lands,
/// off the window's thread: a first batch holds a log's whole backlog (up to `MOST` lines of 16 KB).
pub struct Batch {
    pub status: String,
    pub missed: bool,
    pub lines: Vec<Shown>,
}

impl Batch {
    pub fn read(got: &Value) -> Batch {
        let lines = got["lines"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|line| Shown::read(line["seq"].as_u64().unwrap_or(0), line["text"].as_str().unwrap_or_default().to_string(), line["at"].as_i64().unwrap_or(0), line["note"] == true))
            .collect();
        Batch { status: got["status"].as_str().unwrap_or_default().to_string(), missed: got["missed"] == true, lines }
    }
}

/// What lines show: text found (any case), at this level or above, from the last so many minutes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub text: String,
    pub level: Option<Level>,
    pub minutes: Option<u64>,
}

impl Filter {
    pub fn shows(&self, line: &Shown, now: i64) -> bool {
        if let Some(least) = self.level
            && (line.note || line.level.is_none_or(|l| l < least))
        {
            return false;
        }
        if let Some(minutes) = self.minutes
            && line.time < now - minutes as i64 * 60_000
        {
            return false;
        }
        let text = self.text.trim().to_lowercase();
        text.is_empty() || line.text.to_lowercase().contains(&text)
    }

    fn of(saved: &SavedFilter) -> Filter {
        Filter { text: saved.text.clone(), level: Level::named(&saved.level), minutes: saved.minutes }
    }
}

const LEVELS: [(&str, Option<Level>); 5] = [("Every level", None), ("Errors", Some(Level::Error)), ("Warnings and errors", Some(Level::Warning)), ("Info and up", Some(Level::Info)), ("Debug and up", Some(Level::Debug))];
pub(crate) const SINCE: [(&str, Option<u64>); 5] = [("Any time", None), ("Last 15 minutes", Some(15)), ("Last hour", Some(60)), ("Last day", Some(24 * 60)), ("Last week", Some(7 * 24 * 60))];

enum Incoming {
    /// The settings read, with their file's hash, for the project asked in.
    Settings(String, Result<(LogSettings, String), String>),
    /// A source's lines, for the project they were asked in (source ids are the same in every project), and the
    /// following they were asked in (`Logs::follows`).
    Lines { project: Option<String>, source: String, asked: u64, result: Result<Batch, String> },
    /// A save's answer (the file's new hash), for the project it was made in.
    Saved(Option<String>, Result<String, String>),
    Failed(String),
    Note(String, &'static str),
    /// A watched pattern's alert the team couldn't be told of, and why: said with the app's alerts, as the alert is.
    NotTold(String),
    /// The formats, and the example format saved (the file's new hash), each for the project asked in.
    Formats(Option<String>, Result<Value, String>),
    FormatsSaved(Option<String>, Result<String, String>),
    /// The saved reports with their file's hash, a save of them (the new hash, and what to say), and the index's
    /// state, each for the project asked in.
    Reports(Option<String>, Result<(Reports, String), String>),
    ReportsSaved(Option<String>, Result<String, String>, String),
    Index(Option<String>, Result<Value, String>),
    /// A search's answer, a file an entry named, and the logs set-up plugins read from their services
    /// (`logs_plugin_sources`), each for the project asked in.
    Answer(Option<String>, Query, Result<Value, String>),
    OpenFile(Option<String>, String),
    PluginSources(Option<String>, Result<Value, String>),
    /// An answer for the Add Log Source dialog.
    Source(source_form::Reply),
}

/// A watched pattern in its dialog: which it replaces (None: a new one), the pattern, and the runbook chosen (0: none,
/// else the navigation's page at that place less one).
#[derive(Clone, Debug, Default)]
struct WatchForm {
    at: Option<usize>,
    pattern: String,
    runbook: usize,
}

/// The page's tabs, kept per project (`_logsTab`).
const TABS: [&str; 2] = ["Live", "Search and Reports"];

pub struct Logs {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    /// The project the settings were read for.
    project: Option<String>,
    pub settings: Option<Result<LogSettings, String>>,
    /// The source shown, by id.
    pub chosen: Option<String>,
    pub lines: Vec<Shown>,
    since: u64,
    pub status: String,
    /// The logs set-up plugins read, once asked for (a source from a plugin being edited).
    pub plugin_sources: Option<Result<Vec<Value>, String>>,
    /// Asked for lines and not answered yet, and when last asked.
    asking: bool,
    /// Which following of the source the lines asked for are: each Clear or source chosen starts another, so lines
    /// asked for before it (from where the list was then) aren't taken into the list started since.
    follows: u64,
    asked_at: Option<Instant>,
    /// The source chosen waits for the save on its way to be followed: until then the sources file may not have it.
    follow_once_saved: bool,
    pub filter: Filter,
    selection: Selection,
    pub note: Option<(String, &'static str)>,
    /// The source edited (Sources), and which it replaces.
    pub editing: Option<(Option<usize>, LogSource)>,
    /// What the source's dialog has found to choose from, while it's open.
    form: Option<source_form::Form>,
    /// The watched pattern being added or edited (its dialog open), and one asked to stop being watched.
    watch_form: Option<WatchForm>,
    confirm_watch: Option<usize>,
    /// The name the filter shown is being saved as (its dialog open).
    pub filter_form: Option<String>,
    /// What copying said, shown by the buttons that copy.
    pub row_note: Option<(String, &'static str)>,
    /// Alerts raised by watched patterns, for the shell.
    pub alerts: Vec<(String, String)>,
    /// What an alert raised offers: its text, the button's words, and the route it opens (a watched pattern's runbook).
    pub alert_actions: Vec<(String, String, String)>,
    watch_last: HashMap<String, Instant>,
    /// A source asked to be deleted, as its dialog had it (found again by its id).
    confirm_delete: Option<LogSource>,
    version: u64,
    /// The tab shown, kept per project.
    pub tab: usize,
    kept: crate::kept_tab::KeptTab,
    search: reports::Search,
    /// The formats a source can be read with (the project's, then the built-in ones), as `logs_formats` says them.
    pub formats: Option<Result<Value, String>>,
    /// A project file an entry named, for the shell to open in Files.
    pub open_file: Option<String>,
    /// A part an entry is of (its id), for the shell to show in Parts.
    pub open_part: Option<String>,
    /// A route for the shell to open (a plugin's new ticket filled with entries).
    pub follow: Option<String>,
    /// A link's lines being looked for: the first line's text (as cut in links) and how many.
    pub finding: Option<(String, usize)>,
    /// The row to bring into sight once (the newest when lines arrive, or a link's).
    reveal: Option<usize>,
    /// Lines were read and an answer since brought no more: what the source had is here.
    caught_up: bool,
    /// The AI Guide's Suggest Log Sources, reviewed here.
    pub guide: crate::ai_guide::Review,
    /// The sources file's saves, against the copy read (`save_conflict`): a save refused as the file changed since
    /// is kept, and shown, until Reload or Save Anyway.
    saves: save_conflict::Saves<LogSettings>,
    /// The formats file's: Add Example Format's save.
    format_saves: save_conflict::Saves<Vec<LogFormat>>,
    /// The lines the filter shows, kept until the lines, the filter or (for a time filter) the second change.
    shown: Option<(u64, Filter, i64, std::rc::Rc<Vec<usize>>)>,
}

#[cfg(test)]
thread_local! {
    /// How many times the filter was run over the lines on this thread, for tests that check it's kept.
    pub static FILTERED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A new ticket's address `to` (a plugin's Create page), filled with entries' text: the first line as its summary,
/// and every entry in a code block as its description.
pub fn new_ticket(to: &str, texts: &[&str]) -> String {
    let first = texts.first().and_then(|t| t.lines().map(str::trim).find(|l| !l.is_empty())).unwrap_or_default();
    let summary: String = first.chars().take(120).collect();
    let description = format!("From the logs:\n\n```\n{}\n```", texts.join("\n"));
    let query = url::form_urlencoded::Serializer::new(String::new()).append_pair("summary", &summary).append_pair("description", &description).finish();
    format!("{to}{}{query}", if to.contains('?') { "&" } else { "?" })
}

/// How much of a line's text a link carries.
const LINK_TEXT: usize = 160;

/// A link to `count` lines of the source `source`, from the line `first`: `/logs?source=…&line=…&count=…`, which the
/// app opens at those lines (in a page, a commit or a ticket shown in Task Proxy).
pub fn link_to(source: &str, first: &str, count: usize) -> String {
    let line: String = first.chars().take(LINK_TEXT).collect();
    let query = url::form_urlencoded::Serializer::new(String::new()).append_pair("source", source).append_pair("line", &line).append_pair("count", &count.to_string()).finish();
    format!("/logs?{query}")
}

/// A link to lines read back: the source, the first line's text, and how many.
pub fn parse_link(path: &str) -> Option<(String, String, usize)> {
    let url = url::Url::parse(&format!("http://local{path}")).ok()?;
    if url.path() != "/logs" {
        return None;
    }
    let get = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    let source = get("source").filter(|s| !s.is_empty())?;
    let line = get("line").filter(|l| !l.is_empty())?;
    let count = get("count").and_then(|c| c.parse().ok()).unwrap_or(1usize).clamp(1, MOST);
    Some((source, line, count))
}

impl Logs {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Logs {
        Logs {
            inbox: Arc::default(),
            project: None,
            settings: None,
            chosen: None,
            lines: Vec::new(),
            since: 0,
            status: String::new(),
            plugin_sources: None,
            asking: false,
            follows: 0,
            asked_at: None,
            follow_once_saved: false,
            filter: Filter::default(),
            selection: Selection::new(),
            note: None,
            editing: None,
            form: None,
            watch_form: None,
            confirm_watch: None,
            filter_form: None,
            row_note: None,
            alerts: Vec::new(),
            alert_actions: Vec::new(),
            watch_last: HashMap::new(),
            confirm_delete: None,
            version: 0,
            tab: 0,
            kept: crate::kept_tab::KeptTab::new("_logsTab"),
            search: reports::Search::default(),
            formats: None,
            open_file: None,
            open_part: None,
            follow: None,
            finding: None,
            reveal: None,
            caught_up: false,
            guide: crate::ai_guide::Review::new(app.clone(), wake.clone()),
            saves: save_conflict::Saves::default(),
            format_saves: save_conflict::Saves::default(),
            shown: None,
            app,
            wake,
        }
    }

    /// The AI Guide's guided actions here, while a project is open.
    pub fn guide_actions(&self) -> Vec<crate::ai_guide::GuideAction> {
        crate::ai_guide::actions_of(&self.app, &[&crate::ai_guide::LOGS])
    }

    /// Runs one of `guide_actions` by its id.
    pub fn guide_run(&mut self, id: &str) {
        if id == crate::ai_guide::LOGS.id {
            self.guide.start(&crate::ai_guide::LOGS);
        }
    }

    /// Opens the Live tab at a link's lines (`parse_link`): its source chosen, the filter cleared, and the lines chosen
    /// once they're read. Lines no longer kept are searched for in Search and Reports instead.
    pub fn open_link(&mut self, source: &str, line: &str, count: usize) {
        self.tab = 0;
        self.kept.keep(&self.app, TABS[0]);
        self.filter = Filter::default();
        self.finding = Some((line.to_string(), count));
        if self.chosen.as_deref() == Some(source) {
            self.find_linked();
        } else {
            self.chosen = Some(source.to_string());
            self.clear_lines();
            self.follow();
        }
    }

    /// Chooses a link's lines when they're here; once lines were read and it isn't, searches for it.
    fn find_linked(&mut self) {
        let Some((text, count)) = self.finding.clone() else { return };
        let found = self.lines.iter().rposition(|l| !l.note && l.text.chars().take(LINK_TEXT).eq(text.chars()));
        match found {
            Some(at) => {
                self.finding = None;
                let last = (at + count - 1).min(self.lines.len() - 1);
                self.selection = Selection::new();
                self.selection.select_only(at);
                self.selection.select_range_to(last);
                self.reveal = Some(at);
            }
            None if self.caught_up => {
                self.finding = None;
                self.note = Some((String::from("Those lines aren't in the live view any more, so they're searched for here."), "info"));
                self.show_search(&text);
            }
            None => {}
        }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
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

    /// The settings as `logs_settings` answers them, with their file's hash.
    fn read_settings(result: Result<Value, String>) -> Result<(LogSettings, String), String> {
        let value = result?;
        let hash = value["hash"].as_str().unwrap_or(save_conflict::NO_FILE).to_string();
        serde_json::from_value(value).map(|settings| (settings, hash)).map_err(|err| err.to_string())
    }

    /// Reads the open project's settings again.
    fn read_again(&self) {
        if let Some(project) = self.project.clone() {
            self.call("logs_settings", json!({}), move |r| Incoming::Settings(project, Logs::read_settings(r)));
        }
    }

    /// Reads the open project's settings again when another project opens.
    fn load(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project == self.project {
            return;
        }
        self.project = project.clone();
        self.settings = None;
        self.saves.reset();
        self.follow_once_saved = false;
        self.format_saves.reset();
        self.chosen = None;
        // (A Delete asked about in the project before is that one's: Yes here would delete this one's like it)
        self.confirm_delete = None;
        self.editing = None;
        self.form = None;
        // (So was a watch pattern being changed or asked to be stopped, by its place in that project's list)
        (self.watch_form, self.confirm_watch) = (None, None);
        // (Its alert was the project before's: alerts stay with the project they're for)
        self.note = None;
        self.guide.reset();
        // (Plugins are set up per project: this one's logs are asked for again)
        self.plugin_sources = None;
        self.clear_lines();
        self.formats = None;
        if let Some(project) = project {
            self.call("logs_settings", json!({}), move |r| Incoming::Settings(project, Logs::read_settings(r)));
            self.ask_formats();
        }
    }

    fn clear_lines(&mut self) {
        self.caught_up = false;
        self.lines.clear();
        self.since = 0;
        self.selection = Selection::new();
        self.status.clear();
        self.asking = false;
        self.asked_at = None;
        self.follows += 1;
        self.version += 1;
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Settings(project, result) => {
                    // (While a save is on its way, or refused, the screen keeps showing its own change)
                    if self.project.as_deref() == Some(project.as_str()) && !self.saves.saving() && self.saves.conflict.is_none() {
                        if self.chosen.is_none()
                            && let Ok((settings, _)) = &result
                            && let Some(first) = settings.sources.first()
                        {
                            self.choose(&first.id.clone());
                        }
                        if let Ok((_, hash)) = &result {
                            self.saves.read(hash);
                        }
                        self.settings = Some(result.map(|(settings, _)| settings));
                    }
                }
                // (A save's or the formats' answer for a project left since lands nowhere)
                Incoming::Saved(project, _)
                | Incoming::Formats(project, _)
                | Incoming::FormatsSaved(project, _)
                | Incoming::Reports(project, _)
                | Incoming::ReportsSaved(project, _, _)
                | Incoming::Index(project, _)
                | Incoming::Answer(project, ..)
                | Incoming::OpenFile(project, _)
                | Incoming::PluginSources(project, _)
                    if project != self.project => {}
                Incoming::Saved(_, result) => {
                    match self.saves.answered(result) {
                        save_conflict::Answered::Saved(Some(next)) => self.send(next),
                        save_conflict::Answered::Saved(None) => {
                            self.editing = None;
                            self.note = Some((String::from("Log sources saved."), "success"));
                        }
                        save_conflict::Answered::Conflict => self.note = None,
                        save_conflict::Answered::Failed(err) => {
                            self.note = Some((format!("The log sources couldn't be saved: {err}"), "danger"));
                            // (What the file holds shown again, in place of the change that wasn't saved)
                            self.read_again();
                        }
                    }
                    if self.follow_once_saved && !self.saves.saving() {
                        // (Lines read meanwhile were the source's as it was before)
                        self.clear_lines();
                        self.follow();
                    }
                }
                Incoming::Failed(err) => self.note = Some((err, "danger")),
                Incoming::Note(text, variant) if !text.is_empty() => self.note = Some((text, variant)),
                Incoming::Note(..) => {}
                Incoming::NotTold(said) => self.alerts.push((said, String::from("warning"))),
                Incoming::Formats(_, result) => {
                    if let Ok(got) = &result {
                        self.format_saves.read(got["hash"].as_str().unwrap_or(save_conflict::NO_FILE));
                    }
                    self.formats = Some(result);
                }
                Incoming::FormatsSaved(_, result) => match self.format_saves.answered(result) {
                    save_conflict::Answered::Saved(Some(next)) => self.send_formats(next),
                    save_conflict::Answered::Saved(None) => {
                        self.ask_formats();
                        crate::files::open_in_files(&self.app, FORMATS_FILE);
                        self.open_file = Some(FORMATS_FILE.to_string());
                    }
                    save_conflict::Answered::Conflict => {}
                    save_conflict::Answered::Failed(err) => self.note = Some((format!("The log formats couldn't be saved: {err}"), "danger")),
                },
                Incoming::Reports(_, result) => self.search.read(result),
                Incoming::ReportsSaved(_, result, said) => {
                    if let Some(next) = self.search.answered(result, said, &mut self.note) {
                        self.send_reports(next);
                    }
                    if std::mem::take(&mut self.search.read_again) {
                        self.ask_reports();
                    }
                }
                Incoming::Index(_, result) => self.take_index(result),
                Incoming::Answer(_, query, result) => self.take_answer(query, result),
                Incoming::PluginSources(_, result) => self.plugin_sources = Some(result.map(|v| v.as_array().cloned().unwrap_or_default())),
                Incoming::Source(reply) => {
                    if let Some(form) = self.form.as_mut() {
                        form.receive(reply);
                    }
                }
                Incoming::OpenFile(_, path) => {
                    crate::files::open_in_files(&self.app, &path);
                    self.open_file = Some(path);
                }
                Incoming::Lines { project, source, asked, result } => {
                    if project != self.project || self.chosen.as_deref() != Some(source.as_str()) || asked != self.follows {
                        continue;
                    }
                    self.asking = false;
                    let since = self.since;
                    match result {
                        Ok(got) => {
                            self.take_batch(got);
                            self.caught_up |= since > 0 && self.since == since;
                        }
                        Err(err) => self.status = err,
                    }
                    // The newest brought into sight as lines arrive, unless lines are chosen (being read). New lines
                    // are told by the last one read, not the count (2026-12-09: once `MOST` were kept, each batch let
                    // as many old ones go as arrived, the count stayed, and the newest stopped scrolling into sight).
                    if self.since != since && self.selection.is_empty() {
                        self.reveal = self.lines.len().checked_sub(1);
                    }
                    self.find_linked();
                }
            }
        }
    }

    /// Lines answered, as `logs_lines` says them (read here: for tests).
    #[cfg(test)]
    fn take_lines(&mut self, got: &Value) {
        self.take_batch(Batch::read(got));
    }

    /// Lines answered: kept, watched, the oldest let go past `MOST`.
    fn take_batch(&mut self, got: Batch) {
        self.status = got.status;
        if got.missed {
            self.lines.push(Shown::read(0, String::from("Lines were let go here: more arrived than are kept."), chrono::Utc::now().timestamp_millis(), true));
        }
        let watches: Vec<String> = self.settings.as_ref().and_then(|s| s.as_ref().ok()).map(|s| s.watches.clone()).unwrap_or_default();
        let runbooks = self.settings.as_ref().and_then(|s| s.as_ref().ok()).map(|s| s.runbooks.clone()).unwrap_or_default();
        let name = self.source().map(|s| s.name).unwrap_or_default();
        // (The first batch after following starts is the log's backlog: what's watched is only what's new since)
        let backlog = self.since == 0;
        for line in got.lines {
            if line.seq <= self.since {
                continue;
            }
            self.since = line.seq;
            let text = &line.text;
            if !line.note && !backlog && !watches.is_empty() {
                let lower = text.to_lowercase();
                for watch in &watches {
                    if !watch.trim().is_empty()
                        && lower.contains(&watch.trim().to_lowercase())
                        && self.watch_last.get(watch).is_none_or(|at| at.elapsed() >= WATCH_QUIET)
                    {
                        self.watch_last.insert(watch.clone(), Instant::now());
                        self.alerts.push((format!("{name}: {text}"), String::from("warning")));
                        // (Its runbook offered on the alert)
                        if let Some(route) = runbooks.get(watch).filter(|r| !r.is_empty()) {
                            self.alert_actions.push((format!("{name}: {text}"), String::from("Open Runbook"), route.clone()));
                        }
                        // (And the team, where the project's set to; one that couldn't be told is said beside the alert,
                        // 2026-12-09: the failure was dropped, so a webhook that stopped working went unnoticed)
                        let said = format!("{name}: {text}");
                        self.call("team_notify_log_alert", serde_json::json!({ "text": said.clone() }), move |result| match result {
                            Ok(_) => Incoming::Note(String::new(), "info"),
                            Err(err) => Incoming::NotTold(format!("Team Notifications couldn't tell the team of \"{said}\": {err}")),
                        });
                    }
                }
            }
            self.lines.push(line);
        }
        if self.lines.len() > MOST {
            let extra = self.lines.len() - MOST;
            self.lines.drain(..extra);
            // The lines chosen stay chosen, moved up with their rows (2026-12-09: the selection was cleared, so once
            // `MOST` were kept every batch wiped what was being read)
            self.selection = shifted_up(&self.selection, extra);
            self.reveal = self.reveal.and_then(|at| at.checked_sub(extra));
        }
        self.version += 1;
    }

    /// The source shown.
    fn source(&self) -> Option<LogSource> {
        let id = self.chosen.as_ref()?;
        self.settings.as_ref()?.as_ref().ok()?.sources.iter().find(|s| s.id == *id).cloned()
    }

    /// Shows `id`'s lines, following it.
    pub fn choose(&mut self, id: &str) {
        if self.chosen.as_deref() == Some(id) {
            return;
        }
        self.chosen = Some(id.to_string());
        self.clear_lines();
        self.follow();
    }

    /// Has the source chosen followed, once a save on its way has landed (2026-12-13: one just added, chosen before
    /// then, was refused as not in the project's sources, and nothing followed it until another was chosen).
    fn follow(&mut self) {
        self.follow_once_saved = self.saves.saving();
        if self.follow_once_saved {
            return;
        }
        let Some(id) = self.chosen.clone() else { return };
        self.call("logs_follow", json!({ "source": id }), |r| match r {
            Ok(_) => Incoming::Failed(String::new()),
            Err(err) => Incoming::Failed(format!("The log couldn't be followed: {err}")),
        });
    }

    /// Asks for the lines after the last one had, when it's time.
    fn poll(&mut self, ui: &mut Ui) {
        let Some(id) = self.chosen.clone() else { return };
        if !self.asking && self.asked_at.is_none_or(|at| at.elapsed() >= EVERY) {
            self.asking = true;
            self.asked_at = Some(Instant::now());
            let (since, asked) = (self.since, self.follows);
            let (source, project) = (id.clone(), self.project.clone());
            // (Read into lines as shown where the answer lands, off the window's thread)
            self.call("logs_lines", json!({ "source": id, "since": since }), move |result| Incoming::Lines { project, source, asked, result: result.map(|got| Batch::read(&got)) });
        }
        ui.ctx().request_repaint_after(EVERY.as_secs_f64());
    }

    /// Saves `settings`, shown at once, against the file as read: one at a time, a refusal kept as the conflict.
    fn save(&mut self, settings: LogSettings) {
        if self.chosen.as_ref().is_some_and(|c| !settings.sources.iter().any(|s| s.id == *c)) {
            self.chosen = None;
            self.clear_lines();
        }
        // (The source shown, edited, is followed again as it is now; renamed or read otherwise, its lines stay)
        let place = |s: LogSource| LogSource { name: String::new(), format: String::new(), index: false, ..s };
        let was = self.source().map(place);
        self.settings = Some(Ok(settings.clone()));
        let moved = self.chosen.is_some() && self.source().map(place) != was;
        if let Some(next) = self.saves.save(settings) {
            self.send(next);
        }
        if moved {
            self.clear_lines();
            self.follow();
        }
    }

    /// Sends a save: the settings, the hash of the file they were made from, and whether to write over a newer one.
    fn send(&self, (settings, base, force): (LogSettings, String, bool)) {
        let project = self.project.clone();
        self.call("logs_save_settings", json!({ "settings": settings, "base": base, "force": force }), move |r| Incoming::Saved(project, r.map(|v| v.as_str().unwrap_or_default().to_string())));
    }

    /// The sources file's conflict, by the screen's saves: Reload reads the file again, Save Anyway writes the
    /// change over it.
    fn conflict_ui(&mut self, ui: &mut Ui) {
        match self.saves.ui(ui, taskproxy::services::logs::SETTINGS_FILE) {
            Some(save_conflict::Choice::Reload) => self.read_again(),
            Some(save_conflict::Choice::SaveAnyway) => {
                if let Some(next) = self.saves.save_anyway() {
                    self.send(next);
                }
            }
            None => {}
        }
        match self.format_saves.ui(ui, FORMATS_FILE) {
            Some(save_conflict::Choice::Reload) => self.ask_formats(),
            Some(save_conflict::Choice::SaveAnyway) => {
                if let Some(next) = self.format_saves.save_anyway() {
                    self.send_formats(next);
                }
            }
            None => {}
        }
    }

    /// Sends a save of the project's own formats, as `send` does the settings.
    fn send_formats(&self, (formats, base, force): (Vec<LogFormat>, String, bool)) {
        let project = self.project.clone();
        self.call("logs_save_formats", json!({ "formats": formats, "base": base, "force": force }), move |r| Incoming::FormatsSaved(project, r.map(|v| v.as_str().unwrap_or_default().to_string())));
    }

    /// Asks for the open project's log formats.
    fn ask_formats(&self) {
        let project = self.project.clone();
        self.call("logs_formats", json!({}), move |r| Incoming::Formats(project, r));
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load();
        self.receive();
        if self.note.as_ref().is_some_and(|(n, _)| n.is_empty()) {
            self.note = None;
        }
        const WHAT: &str = "The project's logs, followed live, and searched and counted once indexed.";
        if self.project.is_none() {
            crate::layout::screen_header(ui, "Logs", Some(WHAT), &[]);
            ui.wrapped_label("Open a project to read its logs.");
            return;
        }
        let settings = match &self.settings {
            None => {
                crate::layout::screen_header(ui, "Logs", Some(WHAT), &[]);
                ui.weak("Reading the project's log sources…");
                return;
            }
            Some(Err(err)) => {
                let err = err.clone();
                crate::layout::screen_header(ui, "Logs", Some(WHAT), &[]);
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            Some(Ok(settings)) => settings.clone(),
        };
        let add = crate::widgets::Action::icon("Add Log Source", "plus", "success");
        if crate::layout::screen_header(ui, "Logs", Some(WHAT), &[add])[0].clicked() {
            self.start_source(None, LogSource { id: new_id(&settings), ..Default::default() });
        }
        // (What saving sources, filters and patterns said, under the header's actions)
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        self.conflict_ui(ui);
        // The AI Guide's proposal, and the sources read again once what was chosen is saved
        if self.guide.ui(ui) {
            self.read_again();
        }
        self.editor_ui(ui, &settings);
        self.watch_form_ui(ui, &settings);
        self.filter_form_ui(ui, &settings);
        if settings.sources.is_empty() {
            let what = "A log source is a file or folder of this computer, a file on a server over SSH, or a log a plugin reads. Sources are saved in .taskproxy/logs/sources.json, so everyone working on the project has them.";
            if crate::layout::empty_state(ui, "No log sources yet", what, Some(add)) {
                self.start_source(None, LogSource { id: new_id(&settings), ..Default::default() });
            }
            return;
        }
        self.kept.tabs(ui, &self.app, &mut self.tab, &TABS);
        if self.tab == 1 {
            self.sources_row(ui, &settings);
            self.search_ui(ui);
            return;
        }
        self.poll(ui);
        self.sources_row(ui, &settings);
        if self.chosen.is_none() {
            ui.weak("Choose a log source to follow its lines.");
            return;
        }
        if !self.status.is_empty() {
            ui.weak(&self.status);
        }
        self.filter_ui(ui, &settings);
        ui.collapsing("Watched patterns", false, |ui| self.watches_ui(ui, &settings));
        self.lines_part(ui);
    }

    /// The source shown, chosen from the project's, with Edit Source at the right.
    fn sources_row(&mut self, ui: &mut Ui, settings: &LogSettings) {
        let chosen = self.chosen.as_ref().and_then(|c| settings.sources.iter().position(|s| s.id == *c));
        let actions: Vec<crate::widgets::Action> = chosen.iter().map(|_| crate::widgets::Action::icon("Edit Source", "pencil", "secondary")).collect();
        let (picked, pressed) = crate::layout::toolbar(
            ui,
            |ui| {
                let names: Vec<&str> = settings.sources.iter().map(|s| s.name.as_str()).collect();
                let mut at = chosen.unwrap_or(usize::MAX);
                if ui.combo("Log source", &mut at, &names).changed() { settings.sources.get(at).map(|s| s.id.clone()) } else { None }
            },
            &actions,
        );
        if let Some(id) = picked {
            self.choose(&id);
        }
        if let (Some(at), Some(edit)) = (chosen, pressed.first())
            && edit.clicked()
        {
            self.start_source(Some(at), settings.sources[at].clone());
        }
    }

    /// The lines the filter shows (their places in `lines`), read again only when the lines or the filter change, or
    /// each second while it filters by time.
    fn shown_rows(&mut self, now: i64) -> std::rc::Rc<Vec<usize>> {
        let second = if self.filter.minutes.is_some() { now / 1000 } else { 0 };
        if let Some((version, filter, at, rows)) = &self.shown
            && *version == self.version
            && *filter == self.filter
            && *at == second
        {
            return rows.clone();
        }
        #[cfg(test)]
        FILTERED.with(|n| n.set(n.get() + 1));
        let rows = std::rc::Rc::new((0..self.lines.len()).filter(|i| self.filter.shows(&self.lines[*i], now)).collect::<Vec<usize>>());
        self.shown = Some((self.version, self.filter.clone(), second, rows.clone()));
        rows
    }

    /// The lines shown, how many, and copying them.
    fn lines_part(&mut self, ui: &mut Ui) {
        let now = chrono::Utc::now().timestamp_millis();
        let shown = self.shown_rows(now);
        let chosen: Vec<usize> = self.selection.selected().filter(|i| *i < shown.len()).collect();
        let actions = [
            crate::widgets::Action::new("Clear", "secondary"),
            crate::widgets::Action::new("Copy Link", "secondary").enabled(!chosen.is_empty()),
            crate::widgets::Action::new("Copy Selected", "secondary").enabled(!chosen.is_empty()),
            crate::widgets::Action::new("Copy Shown", "secondary").enabled(!shown.is_empty()),
        ];
        let count = format!("{} of {} lines", shown.len(), self.lines.len());
        let (_, pressed) = crate::layout::toolbar(
            ui,
            |ui| {
                crate::widgets::row_label(ui, &count);
            },
            &actions,
        );
        ui.tooltip(&pressed[1], "A link that opens the Logs page at the lines chosen, for a page, a commit or a ticket");
        if pressed[0].clicked() {
            let since = self.since;
            self.clear_lines();
            self.since = since;
        }
        if pressed[1].clicked()
            && let (Some(first), Some(source)) = (chosen.iter().min(), self.chosen.clone())
        {
            let count = chosen.iter().max().map(|last| shown[*last] - shown[*first] + 1).unwrap_or(1);
            ui.copy_text(link_to(&source, &self.lines[shown[*first]].text, count));
            self.row_note = Some((String::from("Copied a link to the lines chosen."), "success"));
        }
        if pressed[2].clicked() && !chosen.is_empty() {
            let text = chosen.iter().map(|i| self.lines[shown[*i]].text.as_str()).collect::<Vec<_>>().join("\n");
            ui.copy_text(text);
            self.row_note = Some((copied(chosen.len(), "line"), "success"));
        }
        if pressed[3].clicked() && !shown.is_empty() {
            let text = shown.iter().map(|i| self.lines[*i].text.as_str()).collect::<Vec<_>>().join("\n");
            ui.copy_text(text);
            self.row_note = Some((copied(shown.len(), "line"), "success"));
        }
        self.row_note_ui(ui);
        // (The lines as they are now: cleared above, the rows found before name lines no longer there)
        let shown = self.shown_rows(now);
        self.lines_ui(ui, &shown);
    }

    /// What copying said, under the buttons that copy.
    fn row_note_ui(&mut self, ui: &mut Ui) {
        if let Some((text, variant)) = self.row_note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.row_note = None;
        }
    }

    /// The filter: text, then the level, the time and the saved filters as rows of toggle chips, the filter shown
    /// saved by name.
    fn filter_ui(&mut self, ui: &mut Ui, settings: &LogSettings) {
        if ui.text_edit(&mut self.filter.text, "Filter lines").changed() {
            self.selection = Selection::new();
        }
        let level = LEVELS.iter().position(|(_, l)| *l == self.filter.level).unwrap_or(0);
        let chips: Vec<crate::layout::Chip> = LEVELS.iter().enumerate().map(|(i, (n, _))| crate::layout::Chip::new(n, i == level)).collect();
        if let (Some(at), _) = crate::layout::chip_toggles(ui, Some("Level"), &chips, |_| {}) {
            self.filter.level = LEVELS[at].1;
            self.selection = Selection::new();
        }
        let since = SINCE.iter().position(|(_, m)| *m == self.filter.minutes).unwrap_or(0);
        let chips: Vec<crate::layout::Chip> = SINCE.iter().enumerate().map(|(i, (n, _))| crate::layout::Chip::new(n, i == since)).collect();
        if let (Some(at), _) = crate::layout::chip_toggles(ui, Some("Since"), &chips, |_| {}) {
            self.filter.minutes = SINCE[at].1;
            self.selection = Selection::new();
        }
        let chips: Vec<crate::layout::Chip> = settings.filters.iter().map(|f| crate::layout::Chip::new(&f.name, Filter::of(f) == self.filter)).collect();
        let (clicked, save) = crate::layout::chip_toggles(ui, Some("Saved"), &chips, |ui| ui.push_id("save-filter", |ui| crate::widgets::button(ui, "Save as Filter", "secondary")).clicked());
        if let Some(at) = clicked {
            // (A saved filter on is turned off: every line again)
            self.filter = if chips[at].on { Filter::default() } else { Filter::of(&settings.filters[at]) };
            self.selection = Selection::new();
        }
        if save {
            let current = settings.filters.iter().find(|f| Filter::of(f) == self.filter).map(|f| f.name.clone());
            self.filter_form = Some(current.unwrap_or_default());
        }
    }

    /// The dialog saving the filter shown by name, while it's open.
    fn filter_form_ui(&mut self, ui: &mut Ui, settings: &LogSettings) {
        let Some(mut name) = self.filter_form.take() else { return };
        let trimmed = name.trim().to_string();
        let replaces = settings.filters.iter().any(|f| f.name == trimmed);
        let hint = if trimmed.is_empty() {
            Some(String::from("Give it a name to save it."))
        } else if replaces {
            Some(format!("Replaces the saved filter {trimmed}."))
        } else {
            None
        };
        let mut open = true;
        let answer = crate::layout::DialogForm::new("Save Filter", &[crate::widgets::Action::icon("Save Filter", "check", "success").enabled(!trimmed.is_empty())]).width(480.0).hint(hint.as_deref()).show(ui, &mut open, |ui| {
            ui.small("The filter shown (its text, level and time) as a chip under the filter, for everyone working on the project.");
            crate::widgets::text_field(ui, "Filter name", &mut name, "Upload errors", false);
        });
        if answer.pressed == Some(0) {
            let mut next = settings.clone();
            next.filters.retain(|f| f.name != trimmed);
            next.filters.push(SavedFilter { name: trimmed, text: self.filter.text.clone(), level: self.filter.level.map(|l| l.name().to_string()).unwrap_or_default(), minutes: self.filter.minutes });
            self.save(next);
        } else if answer.stays_open() && open {
            self.filter_form = Some(name);
        }
    }

    /// The lines shown, newest at the bottom, chosen by click (Ctrl and Shift for more).
    fn lines_ui(&mut self, ui: &mut Ui, shown: &[usize]) {
        let lines = &self.lines;
        // (The rest of the page, or the least a list needs in a short window, where the page scrolls to it)
        let height = crate::layout::rest_of_page(ui, crate::layout::PAGE_FILL_LEAST);
        let mut options = ListOptions::new("Log lines", shown.len()).multi_select().version(self.version).height(height);
        if let Some(at) = self.reveal.take().and_then(|at| shown.iter().position(|i| *i >= at)) {
            options = options.reveal(at);
        }
        ui.virtual_list("log-lines", options, &mut self.selection, |ui, row| {
            let line = &lines[shown[row.index]];
            let rect = row.rect;
            let theme = ui.theme().clone();
            let level_color = line.level.and_then(Level::theme).and_then(|t| theme.named_color(t));
            // Every other line a shade apart, so a long line is followed across; errors and warnings tinted in their
            // colour (a line chosen keeps the list's own highlight)
            if !row.selected {
                let back = match (line.level, level_color) {
                    (Some(Level::Error | Level::Warning), Some(color)) => Some(color.alpha(if row.index % 2 == 1 { 0.16 } else { 0.11 })),
                    _ => (row.index % 2 == 1).then(|| theme.text.alpha(0.05)),
                };
                if let Some(back) = back {
                    ui.paint_rect(rect, back, 0.0);
                }
            }
            if let Some(color) = level_color {
                ui.paint_rect(Rect::from_min_size(rect.min, vec2(4.0, rect.height())), color, 0.0);
            }
            let text = line.line();
            let ink = if line.note || line.level == Some(Level::Debug) { theme.weak_text } else { theme.text };
            let (galley, cut) = ui.layout_text_fitted(&text, theme.text_size * 0.9, (rect.width() - 12.0).max(1.0));
            let at = vec2(rect.min.x + 10.0, rect.center().y - galley.size.y / 2.0);
            ui.paint_galley(at, &galley, ink);
            let r = ui.interact(rect, ui.make_id(("log-line", line.seq)), Sense::HOVER);
            let label = match line.level {
                Some(level) => format!("{}: {}", level.name(), line.text),
                None => line.text.clone(),
            };
            ui.access(&r, Role::Label, &label);
            if cut {
                ui.tooltip(&r, &line.text);
            }
        });
    }

    /// How a source's entries are read (its format), and whether it's indexed for searches and reports.
    fn format_ui(&mut self, ui: &mut Ui, source: &mut LogSource) {
        let formats: Vec<LogFormat> = match &self.formats {
            Some(Ok(got)) => ["project", "builtIn"].iter().flat_map(|k| got[*k].as_array().cloned().unwrap_or_default()).filter_map(|f| serde_json::from_value(f).ok()).collect(),
            Some(Err(err)) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                Vec::new()
            }
            None => Vec::new(),
        };
        // (A project's own format replaces a built-in one of the same id)
        let mut seen = std::collections::HashSet::new();
        let formats: Vec<LogFormat> = formats.into_iter().filter(|f| seen.insert(f.id.clone())).collect();
        crate::widgets::strong(ui, "Format");
        ui.small("How its entries are read into fields.");
        ui.horizontal_wrapped(|ui| {
            let names: Vec<String> = formats.iter().map(|f| if f.name.is_empty() { f.id.clone() } else { f.name.clone() }).collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let current = if source.format.is_empty() { "plain" } else { source.format.as_str() };
            let mut at = formats.iter().position(|f| f.id == current).unwrap_or(usize::MAX);
            if ui.combo("Format", &mut at, &names).changed()
                && let Some(f) = formats.get(at)
            {
                source.format = if f.id == "plain" { String::new() } else { f.id.clone() };
            }
            if crate::widgets::button(ui, "Edit Formats", "secondary").clicked() {
                self.edit_formats();
            }
        });
        ui.checkbox(&mut source.index, "Index for searches and reports");
        ui.weak("An indexed source is read from its start into an index on this computer, then as it's written while the project is open.");
    }

    /// Shows the Search and Reports tab searching for `search` (a part's entries, from Parts).
    pub fn show_search(&mut self, search: &str) {
        // (The project's search made first: made on the tab's first draw, it would replace this one)
        self.load();
        self.search_for_project();
        self.tab = 1;
        self.kept.keep(&self.app, TABS[1]);
        self.search.query = Query { search: search.to_string(), ..Default::default() };
        self.search.narrowed = None;
    }

    /// Opens the project's formats file in Files, writing one with an example first when there's none.
    fn edit_formats(&mut self) {
        let has_own = matches!(&self.formats, Some(Ok(got)) if got["project"].as_array().is_some_and(|f| !f.is_empty()));
        let exists = taskproxy::shell_view::open_project(&self.app).is_some_and(|p| std::path::Path::new(&p.path).join(FORMATS_FILE).is_file());
        if has_own || exists {
            crate::files::open_in_files(&self.app, FORMATS_FILE);
            self.open_file = Some(FORMATS_FILE.to_string());
            return;
        }
        let example = LogFormat {
            id: String::from("my-app"),
            name: String::from("My app (ColdFusion, with its forms)"),
            extends: String::from("coldfusion"),
            derived: vec![taskproxy::services::log_reports::Derived { from: String::from("message"), pattern: String::from(r"/forms/(?P<form>\w+)\.cfm") }],
            ..Default::default()
        };
        if let Some(next) = self.format_saves.save(vec![example]) {
            self.send_formats(next);
        }
    }

    /// The patterns that raise an alert when a new line has them: each with its runbook and Edit at its right, and
    /// Watch a Pattern.
    fn watches_ui(&mut self, ui: &mut Ui, settings: &LogSettings) {
        ui.small("A new line with one raises an alert, offering its runbook when it has one.");
        let pages = crate::parts::nav_pages(&taskproxy::shell_view::navigation_value(&self.app));
        if settings.watches.is_empty() {
            ui.weak("No patterns watched yet.");
        }
        for (k, watch) in settings.watches.iter().enumerate() {
            let runbook = settings.runbooks.get(watch).and_then(|route| pages.iter().find(|(_, r)| r == route)).map(|(name, _)| format!("Runbook: {name}"));
            let edit = format!("Edit {watch}");
            let (_, pressed) = ui.push_id(("watch", k), |ui| {
                crate::widgets::action_row(
                    ui,
                    |ui| {
                        crate::widgets::row_strong(ui, watch);
                        if let Some(runbook) = &runbook {
                            crate::widgets::row_label(ui, runbook);
                        }
                    },
                    &[crate::widgets::Action::icon(&edit, "pencil", "secondary")],
                )
            });
            if pressed[0].clicked() {
                let runbook = settings.runbooks.get(watch).and_then(|route| pages.iter().position(|(_, r)| r == route)).map_or(0, |p| p + 1);
                self.watch_form = Some(WatchForm { at: Some(k), pattern: watch.clone(), runbook });
            }
        }
        let (_, pressed) = crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon("Watch a Pattern", "plus", "success")]);
        if pressed[0].clicked() {
            self.watch_form = Some(WatchForm::default());
        }
    }

    /// The dialog adding or editing a watched pattern (Stop Watching in it, asked first), while it's open.
    fn watch_form_ui(&mut self, ui: &mut Ui, settings: &LogSettings) {
        if let Some(k) = self.confirm_watch {
            let mut open = true;
            let watch = settings.watches.get(k).cloned().unwrap_or_default();
            if let Some(yes) = ui.confirm_dialog(&mut open, "Stop Watching", &format!("Stop watching {watch}? New lines with it no longer raise alerts; the lines already read are kept."), "Stop Watching", "Cancel") {
                if yes && k < settings.watches.len() {
                    let mut next = settings.clone();
                    let gone = next.watches.remove(k);
                    next.runbooks.remove(&gone);
                    self.save(next);
                }
                self.confirm_watch = None;
            } else if !open {
                self.confirm_watch = None;
            }
        }
        let Some(mut form) = self.watch_form.take() else { return };
        let pages = crate::parts::nav_pages(&taskproxy::shell_view::navigation_value(&self.app));
        let mut names: Vec<&str> = vec!["No runbook"];
        names.extend(pages.iter().map(|(name, _)| name.as_str()));
        let pattern = form.pattern.trim().to_string();
        let taken = settings.watches.iter().enumerate().any(|(i, w)| *w == pattern && Some(i) != form.at);
        let hint = if pattern.is_empty() {
            Some("Give it a pattern to watch for.")
        } else if taken {
            Some("That pattern is watched already.")
        } else {
            None
        };
        let ready = hint.is_none();
        let editing = form.at.is_some();
        let title = if editing { "Edit Watched Pattern" } else { "Watch a Pattern" };
        let save = crate::widgets::Action::icon(if editing { "Save Pattern" } else { "Watch" }, "check", "success").enabled(ready);
        let mut open = true;
        let answer = crate::layout::DialogForm::new(title, &[save])
            .width(520.0)
            .danger(editing.then(|| crate::widgets::Action::icon("Stop Watching", "trash", "danger")))
            .hint(hint)
            .show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Pattern", &mut form.pattern, "Exception", false);
                ui.small("Found in a new line, in any case.");
                ui.add_space(crate::layout::ROW_GAP);
                crate::widgets::select(ui, "Runbook", &mut form.runbook, &names);
                ui.small("A page the alert offers to open, with the steps for handling it.");
            });
        if answer.danger {
            self.confirm_watch = form.at;
            return;
        }
        if answer.pressed == Some(0) {
            let mut next = settings.clone();
            if let Some(at) = form.at.filter(|at| *at < next.watches.len()) {
                let was = std::mem::replace(&mut next.watches[at], pattern.clone());
                next.runbooks.remove(&was);
            } else {
                next.watches.push(pattern.clone());
            }
            match pages.get(form.runbook.wrapping_sub(1)) {
                Some((_, route)) if form.runbook > 0 => {
                    next.runbooks.insert(pattern, route.clone());
                }
                _ => {
                    next.runbooks.remove(&pattern);
                }
            }
            self.save(next);
            return;
        }
        if answer.stays_open() && open {
            self.watch_form = Some(form);
        }
    }
}

/// What an index entry's row says (its time, short fields and first line), as the Search and Reports tab lists it.
pub fn entry_summary(entry: &Value) -> String {
    reports::summary(entry)
}

/// "Copied 1 line." or "Copied 3 lines."
pub(crate) fn copied(count: usize, what: &str) -> String {
    format!("Copied {count} {what}{}.", if count == 1 { "" } else { "s" })
}

/// An id no source of `settings` has.
fn new_id(settings: &LogSettings) -> String {
    (1..).map(|n| format!("log-{n}")).find(|id| !settings.sources.iter().any(|s| s.id == *id)).unwrap_or_default()
}

/// `selection` with `by` rows let go from the top: each row chosen moves up `by`, those let go are no longer chosen,
/// and the keyboard's row moves with them.
fn shifted_up(selection: &Selection, by: usize) -> Selection {
    let rows: Vec<usize> = selection.selected().filter_map(|r| r.checked_sub(by)).collect();
    let cursor = selection.cursor().and_then(|c| c.checked_sub(by));
    let mut moved = Selection::new();
    match (rows.first(), rows.last(), cursor) {
        // One run with the keyboard at an end (a click, or Shift from one row to another): chosen as a range from the
        // other end, so Shift goes on from where it did
        (Some(&first), Some(&last), Some(at)) if last - first + 1 == rows.len() && (at == first || at == last) => {
            moved.select_only(if at == first { last } else { first });
            moved.select_range_to(at);
        }
        _ => {
            for &row in &rows {
                moved.toggle(row);
            }
            moved.set_cursor(cursor);
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;
    use taskproxy::services::logs::SourceKind;

    /// A Delete (or an edit) asked about in one project stayed once another opened, and Yes deleted that one's source
    /// at the same place.
    #[test]
    fn a_delete_asked_about_in_another_project_is_not_asked_here() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut logs = Logs::new(app, Arc::new(|| {}));
        logs.project = Some(String::from("/projects/before"));
        logs.confirm_delete = Some(LogSource { id: String::from("web"), ..Default::default() });
        logs.editing = Some((Some(0), LogSource { id: String::from("web"), ..Default::default() }));
        logs.load();
        assert!(logs.confirm_delete.is_none());
        assert!(logs.editing.is_none());
    }

    #[test]
    fn levels_are_read_from_level_words_and_json_and_not_from_sentences() {
        assert_eq!(level_of("2026-12-07 10:00:01 ERROR Payment failed", None), Some(Level::Error));
        assert_eq!(level_of("[warn] disk almost full", None), Some(Level::Warning));
        assert_eq!(level_of("ts=1 level=info msg=started", None), Some(Level::Info));
        assert_eq!(level_of("System.NullReferenceException: Object reference", None), Some(Level::Error));
        assert_eq!(level_of("no error here, all fine", None), None, "a word in a sentence isn't a level");
        // A publish's log, as cargo, the test runner and PowerShell write it (2026-12-08: only its last line read as
        // an error)
        for line in [
            "error: test failed, to rerun pass `-p taskproxy --lib`",
            "error[E0599]: no method named `ui` found",
            "fatal runtime error: stack overflow, aborting",
            "thread 'tests::a_test' (1794698) has overflowed its stack",
            "thread 'main' panicked at src/main.rs:3:5:",
            "test result: FAILED. 0 passed; 1 failed",
            "  process didn't exit successfully: `target/debug/app` (signal: 6, SIGABRT: process abort signal)",
            r#">> TerminatingError(): "Program "cargo" ended with non-zero exit code: 101 (0x65).""#,
        ] {
            assert_eq!(level_of(line, None), Some(Level::Error), "{line}");
        }
        assert_eq!(level_of("warning: unused import: `Rect`", None), Some(Level::Warning));
        assert_eq!(level_of("test services::tasks::tests::a_test ... ok", None), None);
        assert_eq!(level_of("Caused by:", None), None);
        assert_eq!(level_of("errors: none found today", None), None, "only a level word starts one");
        // ColdFusion's logs: the severity is a CSV line's quoted first field
        assert_eq!(level_of(r#""Error","ajp-nio-8016-exec-3","12/08/26","10:38:22","FORMS","Element FILEUPLOAD is undefined in FORM.""#, None), Some(Level::Error));
        assert_eq!(level_of(r#""Information","scheduler-2","12/08/26","09:30:01",,"Mail: 'Welcome' was sent""#, None), Some(Level::Info));
        assert_eq!(level_of(r#""Warning","t","12/08/26","10:00:00","FORMS","slow""#, None), Some(Level::Warning));
        assert_eq!(level_of(r#"said "error", then went on"#, None), None, "a quoted word inside a line isn't a level");
        let fields = json_fields(r#"{"level":"warning","msg":"slow","ms":812}"#).unwrap();
        assert_eq!(fields[0], (String::from("msg"), String::from("slow")), "the message first");
        assert_eq!(level_of("", Some(&fields)), Some(Level::Warning));
        assert_eq!(json_fields("not json {"), None);
    }

    #[test]
    fn a_lines_time_is_the_one_it_says_else_when_it_arrived() {
        crate::clock::set_zone(chrono::FixedOffset::east_opt(0).unwrap());
        let at = 5;
        assert_eq!(time_of("2026-12-07T10:00:00Z ERROR x", None, at), chrono::DateTime::parse_from_rfc3339("2026-12-07T10:00:00Z").unwrap().timestamp_millis());
        assert_eq!(time_of("2026-12-07 10:00:00 INFO x", None, at), chrono::DateTime::parse_from_rfc3339("2026-12-07T10:00:00Z").unwrap().timestamp_millis());
        assert_eq!(time_of("no time here", None, at), at);
    }

    #[test]
    fn a_filter_shows_lines_with_its_text_at_its_level_from_its_time() {
        let now = 10 * 60_000;
        let line = |text: &str, time: i64| Shown { time, ..Shown::read(1, text.to_string(), time, false) };
        let error = line("ERROR Payment failed for 42", now - 60_000);
        let info = line("INFO started", now - 60_000);
        let old = line("ERROR long ago", 0);
        let errors = Filter { level: Some(Level::Error), ..Default::default() };
        assert!(errors.shows(&error, now) && !errors.shows(&info, now));
        assert!(Filter { text: String::from("payment"), ..Default::default() }.shows(&error, now), "any case");
        let recent = Filter { minutes: Some(5), ..Default::default() };
        assert!(recent.shows(&error, now) && !recent.shows(&old, now));
    }

    /// A source from a plugin: the logs set-up plugins read are offered, the first chosen, and saved as the plugin's.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_source_from_a_plugin_is_chosen_from_its_logs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let manifest = json!({ "id": "cloud", "name": "Cloud", "version": "2.3.0", "apiVersion": 1, "description": "", "category": "logs", "icon": "cloud", "permissions": {}, "pages": [], "contributes": ["logSources"] });
        taskproxy::shell_view::testing::show_plugins(&app, vec![manifest], |_, _, _| Value::Null, |_, r| if r.get("logSources").is_some() { json!([{ "id": "web-prod", "name": "Web (production)" }, { "id": "api-prod", "name": "API (production)" }]) } else { json!({}) }, |_| Vec::new(), json!([])).unwrap();
        let logs = std::rc::Rc::new(std::cell::RefCell::new(Logs::new(app, Arc::new(|| {}))));
        let drawn = logs.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 900.0)).step();
        let until = |h: &mut fabric_ui::Harness<'_>, what: &str, done: &dyn Fn(&fabric_ui::Harness<'_>, &Logs) -> bool| {
            let started = Instant::now();
            while !done(h, &logs.borrow()) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "settings read", &|_, l| l.settings.is_some());
        h.click(Role::Button, "Add Log Source").step();
        h.focus(Role::TextInput, "Name");
        h.type_text("Web");
        h.click(Role::RadioButton, "From a plugin").step();
        until(&mut h, "its logs listed", &|h, _| h.tree().dump().contains("Cloud: Web (production)"));
        h.click(Role::Button, "Save Source").step();
        until(&mut h, "saved", &|_, l| l.settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.sources.len() == 1)));
        let saved = logs.borrow().settings.clone().unwrap().unwrap().sources[0].clone();
        assert_eq!((saved.kind, saved.plugin.as_str(), saved.path.as_str()), (SourceKind::Plugin, "cloud", "web-prod"));
    }

    /// The Logs page: a source added and saved in the project, its lines followed and shown with their level, a
    /// filter applied and saved as a button, lines copied, and a watched pattern raising an alert.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_source_is_added_followed_filtered_and_watched() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::write(root.join("logs/app.log"), "INFO started\nERROR Payment failed\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let logs = std::rc::Rc::new(std::cell::RefCell::new(Logs::new(app, Arc::new(|| {}))));
        let drawn = logs.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 900.0)).step();
        let until = |h: &mut fabric_ui::Harness<'_>, what: &str, done: &dyn Fn(&Logs) -> bool| {
            let started = Instant::now();
            while !done(&logs.borrow()) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "settings read", &|l| l.settings.is_some());
        h.click(Role::Button, "Add Log Source").step();
        h.focus(Role::TextInput, "Name");
        h.type_text("App");
        // The file chosen from the project's folders
        let started = Instant::now();
        while h.query(Role::Button, "logs").is_none() {
            assert!(started.elapsed() < Duration::from_secs(60), "{}", h.tree().dump());
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        h.click(Role::Button, "logs").step();
        while h.query(Role::Button, "app.log").is_none() {
            assert!(started.elapsed() < Duration::from_secs(60), "{}", h.tree().dump());
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        h.click(Role::Button, "app.log").step();
        h.get(Role::Label, "logs/app.log");
        h.click(Role::Button, "Save Source").step();
        until(&mut h, "saved", &|l| l.editing.is_none() && l.settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.sources.len() == 1)));
        assert!(root.join(".taskproxy/logs/sources.json").is_file());
        // Followed once chosen
        logs.borrow_mut().choose("log-1");
        until(&mut h, "lines shown", &|l| l.lines.len() >= 2);
        assert!(h.query(Role::Label, "error: ERROR Payment failed").is_some(), "{}", h.tree().dump());
        // Filtered to errors by its chip, and saved by name in a dialog as a chip of its own
        h.click(Role::ToggleButton, "Errors").step();
        h.step();
        assert_eq!(h.get(Role::ToggleButton, "Errors").selected, Some(true));
        assert!(h.query(Role::Label, "info: INFO started").is_none());
        h.click(Role::Button, "Save as Filter").step();
        h.pass_time(1.0).steps(2);
        assert!(h.get(Role::Button, "Save Filter").disabled, "not without a name");
        h.focus(Role::TextInput, "Filter name");
        h.type_text("Errors only");
        h.step();
        h.click(Role::Button, "Save Filter").step();
        until(&mut h, "filter saved", &|l| l.settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.filters.len() == 1)));
        assert_eq!(h.get(Role::ToggleButton, "Errors only").selected, Some(true), "the filter shown is the one saved");
        // Turned off, every line shows again; on again, only errors
        h.click(Role::ToggleButton, "Errors only").step();
        assert_eq!(logs.borrow().filter, Filter::default());
        h.click(Role::ToggleButton, "Errors only").step();
        h.step();
        h.click(Role::Button, "Copy Shown").step();
        assert_eq!(logs.borrow().row_note.as_ref().map(|n| n.0.as_str()), Some("Copied 1 line."), "said by the button");
        // A watched pattern raises an alert for a new line with it
        let mut settings = logs.borrow().settings.clone().unwrap().unwrap();
        settings.watches.push(String::from("timeout"));
        logs.borrow_mut().save(settings);
        until(&mut h, "watch saved", &|l| l.settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| !s.watches.is_empty())));
        use std::io::Write;
        std::fs::OpenOptions::new().append(true).open(root.join("logs/app.log")).unwrap().write_all(b"WARN gateway timeout\n").unwrap();
        until(&mut h, "alert raised", &|l| !l.alerts.is_empty());
        assert_eq!(logs.borrow().alerts[0], (String::from("App: WARN gateway timeout"), String::from("warning")));
        assert!(logs.borrow().alert_actions.is_empty(), "no runbook linked");
        // Linked to a runbook: its alert offers it
        let mut settings = logs.borrow().settings.clone().unwrap().unwrap();
        settings.watches.push(String::from("deadlock"));
        settings.runbooks.insert(String::from("deadlock"), String::from("/db-deadlock"));
        logs.borrow_mut().save(settings);
        until(&mut h, "runbook saved", &|l| l.settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| !s.runbooks.is_empty())));
        std::fs::OpenOptions::new().append(true).open(root.join("logs/app.log")).unwrap().write_all(b"ERROR deadlock found\n").unwrap();
        until(&mut h, "runbook offered", &|l| !l.alert_actions.is_empty());
        assert_eq!(logs.borrow().alert_actions[0], (String::from("App: ERROR deadlock found"), String::from("Open Runbook"), String::from("/db-deadlock")));
    }

    /// Waits (a frame at a time) for `done`.
    fn wait_for(h: &mut fabric_ui::Harness<'_>, what: &str, done: impl Fn(&fabric_ui::Harness<'_>) -> bool) {
        let started = Instant::now();
        while !done(h) {
            assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        crate::ui::settle(h);
    }

    /// A folder source: the folder chosen from the project's folders (ignored by git, as logs are), its files
    /// followed chosen from its files' patterns, and both saved.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_source_is_chosen_with_the_picker_and_its_files_by_pattern() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("var/logs")).unwrap();
        std::fs::write(root.join("var/logs/web-1.log"), "x\n").unwrap();
        std::fs::write(root.join("var/logs/web-2.log"), "x\n").unwrap();
        std::fs::write(root.join(".gitignore"), "var/\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let logs = std::rc::Rc::new(std::cell::RefCell::new(Logs::new(app, Arc::new(|| {}))));
        let drawn = logs.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 1400.0)).step();
        wait_for(&mut h, "settings read", |h| h.query(Role::Button, "Add Log Source").is_some());
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Add Log Source");
        crate::ui::settle(&mut h);
        crate::ui::settle(&mut h);
        h.click(Role::RadioButton, "A folder's newest file");
        crate::ui::settle(&mut h);
        wait_for(&mut h, "the project's folders", |h| h.query(Role::Button, "var").is_some());
        crate::ui::settle(&mut h);
        h.click(Role::Button, "var");
        crate::ui::settle(&mut h);
        wait_for(&mut h, "var's folders", |h| h.query(Role::Button, "Choose var/logs").is_some());
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Choose var/logs");
        crate::ui::settle(&mut h);
        assert_eq!(logs.borrow().editing.as_ref().map(|(_, s)| (s.path.clone(), s.name.clone())), Some((String::from("var/logs"), String::from("logs"))), "named after it while unnamed");
        wait_for(&mut h, "its files' patterns", |h| h.query(Role::ToggleButton, "*.log").is_some());
        assert!(h.query(Role::ToggleButton, "web-2.log").is_some());
        crate::ui::settle(&mut h);
        h.click(Role::ToggleButton, "*.log");
        crate::ui::settle(&mut h);
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Save Source");
        crate::ui::settle(&mut h);
        wait_for(&mut h, "saved", |_| logs.borrow().settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.sources.len() == 1)));
        let saved = logs.borrow().settings.clone().unwrap().unwrap().sources[0].clone();
        assert_eq!((saved.kind, saved.path.as_str(), saved.pattern.as_str(), saved.name.as_str()), (SourceKind::Folder, "var/logs", "*.log", "logs"));
        assert!(logs.borrow().editing.is_none(), "the dialog closes once saved");
    }

    /// A server over SSH is one of the project's saved servers; deleting a source asks first.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_ssh_source_takes_a_saved_server_and_is_deleted_after_asking() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(".taskproxy/servers.json"), json!({ "servers": [{ "id": "web", "name": "Web", "host": "web.example.com", "user": "deploy", "port": 2222, "key": "~/.ssh/web", "actions": [] }] }).to_string()).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let logs = std::rc::Rc::new(std::cell::RefCell::new(Logs::new(app, Arc::new(|| {}))));
        let drawn = logs.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 1400.0)).step();
        wait_for(&mut h, "settings read", |h| h.query(Role::Button, "Add Log Source").is_some());
        h.click(Role::Button, "Add Log Source").step();
        h.focus(Role::TextInput, "Name");
        h.type_text("Web");
        h.click(Role::RadioButton, "A file on a server (SSH)").step();
        wait_for(&mut h, "its servers", |h| h.query(Role::ComboBox, "Saved server").is_some());
        h.click(Role::ComboBox, "Saved server").step();
        h.step();
        h.click(Role::ListBoxOption, "Web (web.example.com)").step();
        h.focus(Role::TextInput, "Path on the server");
        h.type_text("/var/log/web.log");
        h.click(Role::Button, "Save Source").step();
        wait_for(&mut h, "saved", |_| logs.borrow().settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.sources.len() == 1)));
        let saved = logs.borrow().settings.clone().unwrap().unwrap().sources[0].clone();
        assert_eq!((saved.host.as_str(), saved.user.as_str(), saved.port, saved.key.as_str(), saved.path.as_str()), ("web.example.com", "deploy", Some(2222), "~/.ssh/web", "/var/log/web.log"));
        // Deleted only once asked
        logs.borrow_mut().choose(&saved.id);
        wait_for(&mut h, "its edit button", |h| h.query(Role::Button, "Edit Source").is_some());
        h.click(Role::Button, "Edit Source").step();
        h.click(Role::Button, "Delete Source").step();
        h.get(Role::Button, "Delete");
        h.press(fabric_ui::Key::Escape).step();
        assert_eq!(logs.borrow().settings.clone().unwrap().unwrap().sources.len(), 1);
        h.click(Role::Button, "Delete Source").step();
        h.click(Role::Button, "Delete").step();
        wait_for(&mut h, "deleted", |_| logs.borrow().settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.sources.is_empty())));
    }

    /// A watch saved after the sources file changed on disk (a pull) is refused and shown as a conflict, the file
    /// left as it is; Reload (asked first) shows the file's sources, and Save Anyway writes the change over it. A
    /// report saved after the reports file changed, the same.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_save_over_log_sources_or_reports_changed_since_is_a_conflict_until_reloaded_or_saved_anyway() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::create_dir_all(root.join(".taskproxy/logs")).unwrap();
        std::fs::write(root.join("logs/app.log"), "INFO started\n").unwrap();
        let sources = root.join(".taskproxy/logs/sources.json");
        let with = |watch: &str| json!({ "sources": [{ "id": "app", "name": "App", "path": "logs/app.log", "index": true }], "watches": [watch] }).to_string();
        std::fs::write(&sources, with("first")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let logs = std::rc::Rc::new(std::cell::RefCell::new(Logs::new(app.clone(), Arc::new(|| {}))));
        let drawn = logs.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 1000.0)).step();
        let watches = |logs: &std::rc::Rc<std::cell::RefCell<Logs>>| logs.borrow().settings.clone().and_then(Result::ok).map(|s| s.watches).unwrap_or_default();
        let until = |h: &mut fabric_ui::Harness<'_>, what: &str, done: &dyn Fn(&fabric_ui::Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        until(&mut h, "read", &|_| watches(&logs) == ["first"]);
        // A pull changes the sources meanwhile: a watch added here is refused, the file left as it is
        std::fs::write(&sources, with("theirs")).unwrap();
        let mine = |logs: &std::rc::Rc<std::cell::RefCell<Logs>>| LogSettings { watches: vec![String::from("mine")], ..logs.borrow().settings.clone().unwrap().unwrap() };
        let settings = mine(&logs);
        logs.borrow_mut().save(settings);
        until(&mut h, "the conflict", &|h| h.query(Role::Button, "Save Anyway").is_some());
        assert_eq!(std::fs::read_to_string(&sources).unwrap(), with("theirs"), "nothing written over it");
        assert_eq!(watches(&logs), ["mine"], "the change kept until chosen");
        // Reload asks first, then shows what the file holds
        h.click(Role::Button, "Reload").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Discard My Change").step();
        until(&mut h, "read again", &|h| h.query(Role::Button, "Save Anyway").is_none() && watches(&logs) == ["theirs"]);
        // Changed again: Save Anyway writes the change over it
        std::fs::write(&sources, with("again")).unwrap();
        let settings = mine(&logs);
        logs.borrow_mut().save(settings);
        until(&mut h, "the conflict again", &|h| h.query(Role::Button, "Save Anyway").is_some());
        h.click(Role::Button, "Save Anyway").step();
        until(&mut h, "saved anyway", &|h| h.query(Role::Label, "Log sources saved.").is_some());
        let saved: LogSettings = serde_json::from_str(&std::fs::read_to_string(&sources).unwrap()).unwrap();
        assert_eq!(saved.watches, ["mine"]);
        // A report saved after the reports file changed: the same, by Save as Report
        let reports = root.join(".taskproxy/logs/reports.json");
        let theirs = json!({ "reports": [{ "name": "Theirs" }] }).to_string();
        h.click(Role::Tab, "Search and Reports").step();
        until(&mut h, "the reports read", &|_| logs.borrow().search.saved.is_some());
        std::fs::write(&reports, &theirs).unwrap();
        let named = |names: &[&str]| Reports { reports: names.iter().map(|n| taskproxy::services::log_reports::Report { name: n.to_string(), ..Default::default() }).collect() };
        logs.borrow_mut().save_reports(named(&["Mine"]), String::from("Saved the report Mine."));
        until(&mut h, "the reports' conflict", &|h| h.query(Role::Button, "Save Anyway").is_some());
        assert_eq!(std::fs::read_to_string(&reports).unwrap(), theirs);
        h.click(Role::Button, "Reload").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Discard My Change").step();
        until(&mut h, "the reports read again", &|_| logs.borrow().search.saved == Some(Ok(named(&["Theirs"]))));
        std::fs::write(&reports, json!({ "reports": [] }).to_string()).unwrap();
        logs.borrow_mut().save_reports(named(&["Mine"]), String::from("Saved the report Mine."));
        until(&mut h, "the reports' conflict again", &|h| h.query(Role::Button, "Save Anyway").is_some());
        h.click(Role::Button, "Save Anyway").step();
        until(&mut h, "the report saved anyway", &|h| h.query(Role::Label, "Saved the report Mine.").is_some());
        let saved: Reports = serde_json::from_str(&std::fs::read_to_string(&reports).unwrap()).unwrap();
        assert_eq!(saved, named(&["Mine"]));
    }

    /// The page with no sources says what one is and offers the first; a watched pattern is added in a dialog with
    /// its runbook chosen from the project's pages, edited, and stopped only once asked.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_watched_pattern_is_added_and_edited_in_a_dialog_and_stopped_after_asking() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::write(root.join("logs/app.log"), "INFO started\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let logs = std::rc::Rc::new(std::cell::RefCell::new(Logs::new(app.clone(), Arc::new(|| {}))));
        let drawn = logs.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 1000.0)).step();
        wait_for(&mut h, "the empty state", |h| h.query(Role::Label, "No log sources yet").is_some());
        let source = LogSource { id: String::from("app"), name: String::from("App"), path: String::from("logs/app.log"), ..Default::default() };
        taskproxy::services::logs::save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &taskproxy::services::whole_files::Base::unchecked()).unwrap();
        logs.borrow_mut().project = None;
        // (Once its lines are read, so nothing moves the rows under the pointer)
        wait_for(&mut h, "the source followed", |h| h.query(Role::Label, "1 of 1 lines").is_some());
        h.steps(2);
        h.click(Role::Button, "Watched patterns").step();
        h.pass_time(1.0).steps(2);
        h.get_label("No patterns watched yet.");
        h.click(Role::Button, "Watch a Pattern").step();
        h.pass_time(1.0).steps(2);
        assert!(h.get(Role::Button, "Watch").disabled, "not without a pattern");
        h.focus(Role::TextInput, "Pattern");
        h.type_text("timeout");
        h.step();
        h.click(Role::Button, "Watch").step();
        wait_for(&mut h, "watched", |_| logs.borrow().settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.watches == ["timeout"])));
        // Edited: the pattern changed in its dialog
        wait_for(&mut h, "its row", |h| h.query(Role::Button, "Edit timeout").is_some());
        h.click(Role::Button, "Edit timeout").step();
        h.pass_time(1.0).steps(2);
        h.focus(Role::TextInput, "Pattern");
        h.press(fabric_ui::Key::End);
        h.type_text(" expired");
        h.step();
        h.click(Role::Button, "Save Pattern").step();
        wait_for(&mut h, "edited", |_| logs.borrow().settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.watches == ["timeout expired"])));
        // Stopped from its dialog, only once asked
        wait_for(&mut h, "its row", |h| h.query(Role::Button, "Edit timeout expired").is_some());
        h.click(Role::Button, "Edit timeout expired").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Stop Watching").step();
        h.pass_time(1.0).steps(2);
        assert_eq!(logs.borrow().settings.clone().unwrap().unwrap().watches.len(), 1, "asked first");
        h.get_label("Stop watching timeout expired? New lines with it no longer raise alerts; the lines already read are kept.");
        h.click(Role::Button, "Stop Watching").step();
        wait_for(&mut h, "stopped", |_| logs.borrow().settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.watches.is_empty())));
    }

    /// A watched pattern in the backlog shown when following starts raises nothing (it did, again each time a source
    /// was chosen); one in a line that's new does.
    #[test]
    fn a_watch_raises_alerts_for_new_lines_only() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut logs = Logs::new(app, Arc::new(|| {}));
        logs.settings = Some(Ok(LogSettings { watches: vec![String::from("boom")], ..Default::default() }));
        logs.take_lines(&json!({ "lines": [{ "seq": 1, "text": "old boom", "at": 0 }] }));
        assert!(logs.alerts.is_empty(), "the backlog");
        logs.take_lines(&json!({ "lines": [{ "seq": 2, "text": "new boom", "at": 0 }] }));
        assert_eq!(logs.alerts.len(), 1);
    }

    /// Once the most lines kept are here, each batch lets as many old ones go as arrive: the newest is still brought
    /// into sight, and the lines chosen stay chosen, moved up with their rows (2026-12-09: the count stayed the same,
    /// so the newest stopped scrolling into sight, and the selection was wiped by every batch).
    #[test]
    fn lines_past_the_most_kept_still_reveal_the_newest_and_keep_the_lines_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut logs = Logs::new(app, Arc::new(|| {}));
        logs.chosen = Some(String::from("log-1"));
        let batch = |from: u64, count: u64| -> Value { json!({ "lines": (from..from + count).map(|seq| json!({ "seq": seq, "text": format!("line {seq}"), "at": 0 })).collect::<Vec<_>>() }) };
        let deliver = |logs: &mut Logs, got: Value| {
            let (project, asked) = (logs.project.clone(), logs.follows);
            logs.inbox.lock().unwrap().push(Incoming::Lines { project, source: String::from("log-1"), asked, result: Ok(Batch::read(&got)) });
            logs.receive();
        };
        deliver(&mut logs, batch(1, MOST as u64));
        assert_eq!(logs.lines.len(), MOST);
        logs.reveal = None;
        // Full: the next batch still brings the newest into sight
        deliver(&mut logs, batch(MOST as u64 + 1, 3));
        assert_eq!(logs.lines.len(), MOST);
        assert_eq!(logs.reveal, Some(MOST - 1), "the newest brought into sight");
        // Lines chosen while reading stay chosen as old ones are let go, on the same lines
        logs.reveal = None;
        logs.selection.select_only(100);
        logs.selection.select_range_to(102);
        let chosen: Vec<String> = logs.selection.selected().map(|i| logs.lines[i].text.clone()).collect();
        deliver(&mut logs, batch(MOST as u64 + 4, 5));
        let still: Vec<String> = logs.selection.selected().map(|i| logs.lines[i].text.clone()).collect();
        assert_eq!(still, chosen, "the same lines chosen");
        assert_eq!(logs.selection.cursor(), Some(97), "the keyboard moved with them");
        assert_eq!(logs.reveal, None, "lines chosen aren't scrolled away from");
        // Lines let go are no longer chosen
        logs.selection.select_only(1);
        deliver(&mut logs, batch(MOST as u64 + 9, 2));
        assert!(logs.selection.is_empty(), "{:?}", logs.selection);
    }

    /// The newest line is brought into sight as lines arrive, not every frame, so the list can be scrolled up to read.
    #[test]
    fn the_lines_can_be_scrolled_up_between_arrivals() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let logs = std::rc::Rc::new(std::cell::RefCell::new(Logs::new(app, Arc::new(|| {}))));
        for i in 0..200 {
            logs.borrow_mut().lines.push(Shown::read(i + 1, format!("line {i}"), 0, false));
        }
        logs.borrow_mut().reveal = Some(199);
        let drawn = logs.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().lines_part(ui));
        h.set_size(vec2(800.0, 300.0)).steps(3);
        assert!(h.query(Role::Label, "line 0").is_none(), "the newest in sight, the oldest not: {}", h.tree().dump());
        for _ in 0..20 {
            h.scroll(Role::ListBox, "Log lines", vec2(0.0, 2000.0)).step();
        }
        h.steps(3);
        assert!(h.query(Role::Label, "line 0").is_some(), "scrolled to the top and left there: {}", h.tree().dump());
    }

    /// Clear empties the lines in the frame it's pressed, which then draws none, never the rows found before it.
    #[test]
    fn clearing_the_lines_draws_none_in_that_frame() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let logs = std::rc::Rc::new(std::cell::RefCell::new(Logs::new(app, Arc::new(|| {}))));
        logs.borrow_mut().take_lines(&json!({ "lines": [{ "seq": 1, "text": "ERROR boom", "at": 0 }, { "seq": 2, "text": "all well", "at": 0 }] }));
        let drawn = logs.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().lines_part(ui));
        h.set_size(vec2(800.0, 300.0)).steps(2);
        h.get_label("all well");
        h.click(Role::Button, "Clear").step();
        assert!(logs.borrow().lines.is_empty());
        assert!(h.query(Role::Label, "all well").is_none());
    }

    /// The filter runs over the (up to 20,000) lines when they or it change, not every frame the lines draw.
    #[test]
    fn the_lines_shown_are_filtered_once_until_the_lines_or_filter_change() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut logs = Logs::new(app, Arc::new(|| {}));
        logs.take_lines(&json!({ "lines": [{ "seq": 1, "text": "ERROR boom", "at": 0 }, { "seq": 2, "text": "all well", "at": 0 }] }));
        let filtered = || FILTERED.with(|n| n.get());
        let before = filtered();
        for _ in 0..3 {
            assert_eq!(*logs.shown_rows(0), [0, 1]);
        }
        assert_eq!(filtered() - before, 1, "kept between frames");
        logs.take_lines(&json!({ "lines": [{ "seq": 3, "text": "ERROR again", "at": 0 }] }));
        assert_eq!(*logs.shown_rows(0), [0, 1, 2]);
        logs.filter.text = String::from("error");
        assert_eq!(*logs.shown_rows(0), [0, 2]);
        assert_eq!(filtered() - before, 3, "read again for new lines and a new filter");
    }

    #[test]
    fn a_new_ticket_is_filled_with_the_entries() {
        let url = new_ticket("/plugin/jira/create?project=SHOP", &["  ERROR Payment failed\n  at Shop.pay", "WARN retry"]);
        let (plugin, page, params) = crate::plugin_page::parse_url(&url).unwrap();
        assert_eq!((plugin.as_str(), page.as_str()), ("jira", "create"));
        assert_eq!(params["project"], "SHOP");
        assert_eq!(params["summary"], "ERROR Payment failed");
        assert_eq!(params["description"], "From the logs:\n\n```\n  ERROR Payment failed\n  at Shop.pay\nWARN retry\n```");
        assert!(new_ticket("/plugin/jira/create", &["x"]).starts_with("/plugin/jira/create?summary=x&"));
    }

    #[test]
    fn a_link_to_lines_is_read_back() {
        let link = link_to("app", "ERROR Payment failed for order #12 & more", 3);
        assert!(link.starts_with("/logs?source=app&"), "{link}");
        assert_eq!(parse_link(&link), Some((String::from("app"), String::from("ERROR Payment failed for order #12 & more"), 3)));
        let long = "x".repeat(500);
        assert_eq!(parse_link(&link_to("app", &long, 1)).unwrap().1.len(), LINK_TEXT);
        assert_eq!(parse_link("/logs"), None);
        assert_eq!(parse_link("/logsx?source=a&line=b"), None);
        assert_eq!(parse_link("/logs?source=a&line=b").map(|l| l.2), Some(1));
    }

    /// A link opens the Live tab at its lines (filter cleared, lines chosen), and one to lines no longer kept
    /// searches for them instead.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_link_opens_at_its_lines_or_searches_for_them() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::write(root.join("logs/app.log"), "INFO started\nERROR Payment failed\nINFO retried\nINFO done\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let source = LogSource { id: String::from("app"), name: String::from("App"), path: String::from("logs/app.log"), ..Default::default() };
        taskproxy::services::logs::save_log_settings(&app, LogSettings { sources: vec![source], ..Default::default() }, &taskproxy::services::whole_files::Base::unchecked()).unwrap();
        let logs = std::rc::Rc::new(std::cell::RefCell::new(Logs::new(app, Arc::new(|| {}))));
        let drawn = logs.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 900.0)).step();
        let until = |h: &mut fabric_ui::Harness<'_>, what: &str, done: &dyn Fn(&Logs) -> bool| {
            let started = Instant::now();
            while !done(&logs.borrow()) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "settings read", &|l| l.settings.is_some());
        logs.borrow_mut().filter.text = String::from("started");
        let (source, line, count) = parse_link(&link_to("app", "ERROR Payment failed", 2)).unwrap();
        logs.borrow_mut().open_link(&source, &line, count);
        until(&mut h, "the linked lines chosen", &|l| l.finding.is_none());
        let chosen: Vec<usize> = logs.borrow().selection.selected().collect();
        assert_eq!(chosen, vec![1, 2]);
        assert_eq!(logs.borrow().filter, Filter::default());
        assert_eq!(logs.borrow().tab, 0);
        // Lines no longer kept: searched for
        logs.borrow_mut().open_link("app", "ERROR Gone long ago", 1);
        until(&mut h, "searched for", &|l| l.finding.is_none());
        assert_eq!(logs.borrow().tab, 1);
        assert_eq!(logs.borrow().search.query.search, "ERROR Gone long ago");
    }

    /// The AI Guide's Suggest Log Sources: where the project writes logs goes to the played model, its proposal shows in
    /// a dialog with what's new checked; one unchecked, Apply saves only the rest beside the watched patterns, and the
    /// page reads its sources again.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_ai_guide_proposes_log_sources_and_saves_only_those_checked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::write(root.join("logs/api.log"), "started\n").unwrap();
        let file = root.join(taskproxy::services::logs::SETTINGS_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{ "sources": [{ "id": "web", "name": "Web", "kind": "file", "path": "web.log" }], "watches": ["Exception"] }"#).unwrap();
        let (app, sent) = crate::ai_guide::tests::played(dir.path(), &root, r#"[{ "name": "API", "kind": "folder", "path": "logs", "pattern": "api*.log", "reason": "Its logs are there" }, { "name": "Worker", "kind": "file", "path": "worker.log" }]"#).await;
        let page = std::rc::Rc::new(std::cell::RefCell::new(Logs::new(app.clone(), Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(fabric_ui::vec2(1100.0, 1200.0)).step();
        assert_eq!(page.borrow().guide_actions().iter().map(|a| a.0).collect::<Vec<_>>(), vec![crate::ai_guide::LOGS.id]);
        crate::ai_guide::tests::until(&mut h, "the sources read", &|_| page.borrow().settings.is_some());
        page.borrow_mut().guide_run(crate::ai_guide::LOGS.id);
        h.step();
        let saved = crate::ai_guide::tests::review_flow(&mut h, &crate::ai_guide::LOGS, "Worker", &file, &|v| v["sources"].as_array().is_some_and(|l| l.len() > 1));
        let ids: Vec<&str> = saved["sources"].as_array().unwrap().iter().filter_map(|s| s["id"].as_str()).collect();
        assert_eq!(ids, vec!["web", "api"], "only the one left checked is added");
        assert_eq!((saved["sources"][1]["kind"].as_str(), saved["sources"][1]["pattern"].as_str()), (Some("folder"), Some("api*.log")));
        assert_eq!(saved["watches"], json!(["Exception"]), "the other settings kept");
        assert!(sent.lock().unwrap().contains("- logs/api.log"), "{}", sent.lock().unwrap());
        crate::ai_guide::tests::until(&mut h, "said and read again", &|h| {
            h.query(fabric_ui::Role::Label, crate::ai_guide::LOGS.saved).is_some() && h.query(fabric_ui::Role::Dialog, crate::ai_guide::LOGS.title).is_none() && page.borrow().settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.sources.len() == 2))
        });
    }

    /// A watched pattern's alert the team couldn't be told of says why with the alerts (2026-12-09: the failure was
    /// dropped, so a webhook that stopped working went unnoticed).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_alert_the_team_couldnt_be_told_of_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let call = |name: &'static str, args: Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, "taskproxy", name, taskproxy::commands::Args::new(args).unwrap()).await.unwrap() }
        };
        let project = call("get_project_data", json!({ "project": { "name": "Repo", "path": path } })).await;
        let notify = json!({ "on": true, "kind": "slack", "webhook": "team_hook", "logAlerts": true });
        call("patch_project_data", json!({ "id": project["id"], "patch": { "set": { "team_hook": "http://hooks.example.com/x", taskproxy::services::team_notify::SETTINGS_KEY: notify } }, "screen": "test" })).await;
        let mut logs = Logs::new(app, Arc::new(|| {}));
        logs.settings = Some(Ok(LogSettings { watches: vec![String::from("boom")], ..Default::default() }));
        logs.since = 1;
        logs.take_lines(&json!({ "lines": [{ "seq": 2, "text": "boom at the gate", "at": 0 }] }));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !logs.alerts.iter().any(|(text, _)| text.starts_with("Team Notifications couldn't tell the team")) {
            assert!(std::time::Instant::now() < deadline, "never said: {:?}", logs.alerts);
            tokio::task::yield_now().await;
            logs.receive();
        }
        assert!(logs.alerts.iter().any(|(text, _)| text.contains("https://")), "{:?}", logs.alerts);
    }

    /// A save's answer, or the formats', reports' or index's, for a project left since lands nowhere (it replaced the open project's
    /// sources and said they were saved); the open project's own does.
    #[test]
    fn a_saves_answer_from_a_project_left_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut logs = Logs::new(app, Arc::new(|| {}));
        logs.project = Some(String::from("/now"));
        logs.settings = Some(Ok(LogSettings { watches: vec![String::from("here")], ..Default::default() }));
        let left = || Some(String::from("/left"));
        logs.inbox.lock().unwrap().extend([
            Incoming::Saved(left(), Ok(String::from("theirs"))),
            Incoming::Formats(left(), Ok(json!([]))),
            Incoming::Reports(left(), Ok((Reports::default(), String::from("theirs")))),
            Incoming::ReportsSaved(left(), Ok(String::from("theirs")), String::from("Report saved.")),
            Incoming::Index(left(), Ok(json!([{ "name": "there" }]))),
        ]);
        logs.receive();
        assert!(logs.settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.watches == ["here"])));
        assert!(logs.note.is_none() && logs.formats.is_none() && logs.search.saved.is_none());
        assert!(logs.search.status.is_empty(), "the index of the project open now kept");
        // (On its way only here: sent, its own answer, with no project open, could land after this one)
        let saved = LogSettings { watches: vec![String::from("saved")], ..Default::default() };
        logs.settings = Some(Ok(saved.clone()));
        logs.saves.save(saved);
        logs.inbox.lock().unwrap().push(Incoming::Saved(Some(String::from("/now")), Ok(String::from("mine"))));
        logs.receive();
        assert!(logs.settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.watches == ["saved"])));
        assert_eq!((logs.saves.base.as_str(), logs.note.as_ref().map(|n| n.0.as_str())), ("mine", Some("Log sources saved.")));
    }

    /// A source chosen while its save is on its way is followed once that has landed: the sources file didn't have it
    /// yet, so following it was refused, and it stayed not followed until another was chosen.
    #[test]
    fn a_source_chosen_before_its_save_lands_is_followed_once_it_has() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut logs = Logs::new(app, Arc::new(|| {}));
        logs.saves.save(LogSettings::default());
        logs.choose("log-1");
        assert!(logs.follow_once_saved, "waits for the save");
        logs.inbox.lock().unwrap().push(Incoming::Saved(None, Ok(String::from("saved"))));
        logs.receive();
        assert!(!logs.follow_once_saved, "followed once saved");
        // With no save on its way, at once
        logs.choose("log-2");
        assert!(!logs.follow_once_saved);
    }

    /// The source shown, edited to read another file, starts its lines again and is followed there once saved; only
    /// renamed, its lines stay.
    #[test]
    fn the_source_shown_edited_to_another_file_is_followed_again() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut logs = Logs::new(app, Arc::new(|| {}));
        let with = |name: &str, path: &str| LogSettings { sources: vec![LogSource { id: String::from("log-1"), name: name.into(), path: path.into(), ..Default::default() }], ..Default::default() };
        logs.settings = Some(Ok(with("App", "old.log")));
        logs.chosen = Some(String::from("log-1"));
        logs.take_lines(&json!({ "lines": [{ "seq": 1, "text": "from old", "at": 0 }] }));
        logs.save(with("Shop", "old.log"));
        assert!(!logs.lines.is_empty() && !logs.follow_once_saved, "renamed");
        logs.save(with("Shop", "new.log"));
        assert!(logs.lines.is_empty() && logs.follow_once_saved, "followed again once saved");
    }

    /// Lines asked for before Clear (or before the source was chosen again) answer from where the list was then: they
    /// were taken into the list started since, which then skipped the lines before them.
    #[test]
    fn lines_asked_for_before_a_clear_are_left() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut logs = Logs::new(app, Arc::new(|| {}));
        logs.chosen = Some(String::from("log-1"));
        let batch = |from: u64| Batch::read(&json!({ "lines": (from..from + 3).map(|seq| json!({ "seq": seq, "text": format!("line {seq}"), "at": 0 })).collect::<Vec<_>>() }));
        let before = logs.follows;
        logs.clear_lines();
        logs.inbox.lock().unwrap().push(Incoming::Lines { project: None, source: String::from("log-1"), asked: before, result: Ok(batch(5)) });
        logs.receive();
        assert!(logs.lines.is_empty() && logs.since == 0, "the older answer is left: {:?}", logs.lines.iter().map(|l| l.seq).collect::<Vec<_>>());
        logs.inbox.lock().unwrap().push(Incoming::Lines { project: None, source: String::from("log-1"), asked: logs.follows, result: Ok(batch(1)) });
        logs.receive();
        assert_eq!(logs.lines.iter().map(|l| l.seq).collect::<Vec<_>>(), [1, 2, 3]);
    }

    /// A search's answer, a file an entry named, or the plugins' logs, asked in a project left since, land nowhere
    /// (they showed the other project's entries, opened its file's path here, and offered its plugins' logs); the
    /// plugins' logs are asked for again in the project opened.
    #[test]
    fn answers_for_a_project_left_are_left_and_its_plugins_logs_asked_again() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut logs = Logs::new(app, Arc::new(|| {}));
        logs.project = Some(String::from("/now"));
        // (This project's search asks the same query, as a project's first search does)
        logs.search.asked = Some(Query::default());
        let left = || Some(String::from("/left"));
        logs.inbox.lock().unwrap().extend([
            Incoming::Answer(left(), Query::default(), Ok(json!({ "total": 1, "entries": [{ "text": "theirs" }] }))),
            Incoming::OpenFile(left(), String::from("site/theirs.cfm")),
            Incoming::PluginSources(left(), Ok(json!([{ "plugin": "cloud", "id": "theirs" }]))),
        ]);
        logs.receive();
        assert!(logs.search.answer.is_none() && logs.open_file.is_none() && logs.plugin_sources.is_none());
        // Opened in a project, then another: the first one's plugins' logs aren't offered in the next
        logs.plugin_sources = Some(Ok(vec![json!({ "plugin": "cloud", "id": "theirs" })]));
        logs.load();
        assert!(logs.plugin_sources.is_none(), "asked again for the project open now");
    }

    /// A batch's lines are read (fields, level, time) as it's taken from the answer, before it reaches the window.
    #[test]
    fn a_batch_is_read_into_lines_as_shown() {
        let batch = Batch::read(&json!({ "status": "Following", "missed": true, "lines": [{ "seq": 7, "text": r#"{"level":"error","msg":"boom"}"#, "at": 5 }, { "seq": 8, "text": "note", "at": 6, "note": true }] }));
        assert_eq!((batch.status.as_str(), batch.missed, batch.lines.len()), ("Following", true, 2));
        assert_eq!((batch.lines[0].seq, batch.lines[0].level, batch.lines[0].line()), (7, Some(Level::Error), String::from("msg: boom   level: error")));
        assert!(batch.lines[1].note && batch.lines[1].level.is_none());
    }
}
