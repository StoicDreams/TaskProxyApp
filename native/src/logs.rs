//! Logs (`/logs`): a project's logs without a terminal. Its sources are saved once (`.taskproxy/logs/sources.json`,
//! through `taskproxy::services::logs`) and a click away: a file or folder of this computer, or a file on a server
//! over SSH. Lines arrive live (asked for a batch at a time, after the last one had), errors and warnings marked by
//! their level, JSON lines shown as their fields. Filters by text, level and time, saved as buttons; lines chosen
//! (Ctrl and Shift for more) or shown are copied; a watched pattern found in a new line raises an alert. Its Search
//! and Reports tab (`logs_reports.rs`) searches and counts the sources read into the index.

#[path = "logs_reports.rs"]
mod reports;

use fabric_ui::widgets::{ListOptions, Selection};
use fabric_ui::{Color, Rect, Role, Sense, Ui, vec2};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::log_reports::{FORMATS_FILE, LogFormat, Query, Reports};
use taskproxy::services::logs::{LogSettings, LogSource, SavedFilter, SourceKind};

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

/// A line's level: a JSON line's `level`/`severity`, else a level word written as logs write them (`ERROR`,
/// `[warn]`, `level=info`, `Exception`).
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
    // A level word on its own, upper case or bracketed or after `level=`: "error" in a sentence isn't one
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '=' || c == '[' || c == ']' || c == '"' || c == ':')) {
        let bare = token.trim_matches(|c: char| c == '[' || c == ']' || c == '"' || c == ':');
        let bare = bare.strip_prefix("level=").or_else(|| bare.strip_prefix("severity=")).unwrap_or(bare);
        let marked = token.starts_with('[') || token.contains("level=") || token.contains("severity=") || (bare.len() > 2 && bare.chars().all(|c| c.is_ascii_uppercase()));
        if marked && let Some(level) = word(bare) {
            return Some(level);
        }
    }
    if text.contains("Exception") || text.contains("Traceback") || text.contains("panicked at") {
        return Some(Level::Error);
    }
    None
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
    Settings(String, Result<LogSettings, String>),
    Lines { source: String, result: Result<Value, String> },
    Saved(Result<LogSettings, String>),
    Failed(String),
    Note(String, &'static str),
    Formats(Result<Value, String>),
    FormatsSaved(Result<(), String>),
    Reports(Result<Reports, String>),
    ReportsSaved(Result<Reports, String>, String),
    Index(Result<Value, String>),
    Answer(Query, Result<Value, String>),
    OpenFile(String),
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
    /// Asked for lines and not answered yet, and when last asked.
    asking: bool,
    asked_at: Option<Instant>,
    pub filter: Filter,
    selection: Selection,
    pub note: Option<(String, &'static str)>,
    /// The source edited (Sources), and which it replaces.
    pub editing: Option<(Option<usize>, LogSource)>,
    pub new_watch: String,
    pub filter_name: String,
    /// Alerts raised by watched patterns, for the shell.
    pub alerts: Vec<(String, String)>,
    watch_last: HashMap<String, Instant>,
    /// A source asked to be deleted.
    confirm_delete: Option<usize>,
    version: u64,
    /// The tab shown, kept per project.
    pub tab: usize,
    kept: crate::kept_tab::KeptTab,
    search: reports::Search,
    /// The formats a source can be read with (the project's, then the built-in ones), as `logs_formats` says them.
    pub formats: Option<Result<Value, String>>,
    /// A project file an entry named, for the shell to open in Files.
    pub open_file: Option<String>,
}

impl Logs {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Logs {
        Logs {
            app,
            wake,
            inbox: Arc::default(),
            project: None,
            settings: None,
            chosen: None,
            lines: Vec::new(),
            since: 0,
            status: String::new(),
            asking: false,
            asked_at: None,
            filter: Filter::default(),
            selection: Selection::new(),
            note: None,
            editing: None,
            new_watch: String::new(),
            filter_name: String::new(),
            alerts: Vec::new(),
            watch_last: HashMap::new(),
            confirm_delete: None,
            version: 0,
            tab: 0,
            kept: crate::kept_tab::KeptTab::new("_logsTab"),
            search: reports::Search::default(),
            formats: None,
            open_file: None,
        }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(ordered, async move {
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

    fn read_settings(result: Result<Value, String>) -> Result<LogSettings, String> {
        result.and_then(|v| serde_json::from_value(v).map_err(|err| err.to_string()))
    }

    /// Reads the open project's settings again when another project opens.
    fn load(&mut self) {
        let project = taskproxy::shell_view::open_project(&self.app).map(|p| p.path);
        if project == self.project {
            return;
        }
        self.project = project.clone();
        self.settings = None;
        self.chosen = None;
        self.clear_lines();
        self.formats = None;
        if let Some(project) = project {
            self.call("logs_settings", json!({}), move |r| Incoming::Settings(project, Logs::read_settings(r)));
            self.call("logs_formats", json!({}), Incoming::Formats);
        }
    }

    fn clear_lines(&mut self) {
        self.lines.clear();
        self.since = 0;
        self.selection = Selection::new();
        self.status.clear();
        self.asking = false;
        self.asked_at = None;
        self.version += 1;
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Settings(project, result) => {
                    if self.project.as_deref() == Some(project.as_str()) {
                        if self.chosen.is_none()
                            && let Ok(settings) = &result
                            && let Some(first) = settings.sources.first()
                        {
                            self.choose(&first.id.clone());
                        }
                        self.settings = Some(result);
                    }
                }
                Incoming::Saved(result) => match result {
                    Ok(settings) => {
                        if self.chosen.as_ref().is_some_and(|c| !settings.sources.iter().any(|s| s.id == *c)) {
                            self.chosen = None;
                            self.clear_lines();
                        }
                        self.settings = Some(Ok(settings));
                        self.editing = None;
                        self.note = Some((String::from("Log sources saved."), "success"));
                    }
                    Err(err) => self.note = Some((format!("The log sources couldn't be saved: {err}"), "danger")),
                },
                Incoming::Failed(err) => self.note = Some((err, "danger")),
                Incoming::Note(text, variant) => self.note = Some((text, variant)),
                Incoming::Formats(result) => self.formats = Some(result),
                Incoming::FormatsSaved(result) => match result {
                    Ok(()) => {
                        self.call("logs_formats", json!({}), Incoming::Formats);
                        crate::files::open_in_files(&self.app, FORMATS_FILE);
                        self.open_file = Some(FORMATS_FILE.to_string());
                    }
                    Err(err) => self.note = Some((format!("The log formats couldn't be saved: {err}"), "danger")),
                },
                Incoming::Reports(result) => self.search.saved = Some(result),
                Incoming::ReportsSaved(result, said) => match result {
                    Ok(reports) => {
                        self.search.saved = Some(Ok(reports));
                        self.note = Some((said, "success"));
                    }
                    Err(err) => self.note = Some((err, "danger")),
                },
                Incoming::Index(result) => self.take_index(result),
                Incoming::Answer(query, result) => self.take_answer(query, result),
                Incoming::OpenFile(path) => {
                    crate::files::open_in_files(&self.app, &path);
                    self.open_file = Some(path);
                }
                Incoming::Lines { source, result } => {
                    self.asking = false;
                    if self.chosen.as_deref() != Some(source.as_str()) {
                        continue;
                    }
                    match result {
                        Ok(got) => self.take_lines(&got),
                        Err(err) => self.status = err,
                    }
                }
            }
        }
    }

    /// Lines answered: kept, watched, the oldest let go past `MOST`.
    fn take_lines(&mut self, got: &Value) {
        self.status = got["status"].as_str().unwrap_or_default().to_string();
        if got["missed"] == true {
            self.lines.push(Shown::read(0, String::from("Lines were let go here: more arrived than are kept."), chrono::Utc::now().timestamp_millis(), true));
        }
        let watches: Vec<String> = self.settings.as_ref().and_then(|s| s.as_ref().ok()).map(|s| s.watches.clone()).unwrap_or_default();
        let name = self.source().map(|s| s.name).unwrap_or_default();
        for line in got["lines"].as_array().into_iter().flatten() {
            let seq = line["seq"].as_u64().unwrap_or(0);
            if seq <= self.since {
                continue;
            }
            self.since = seq;
            let text = line["text"].as_str().unwrap_or_default().to_string();
            let note = line["note"] == true;
            if !note {
                for watch in &watches {
                    if !watch.trim().is_empty()
                        && text.to_lowercase().contains(&watch.trim().to_lowercase())
                        && self.watch_last.get(watch).is_none_or(|at| at.elapsed() >= WATCH_QUIET)
                    {
                        self.watch_last.insert(watch.clone(), Instant::now());
                        self.alerts.push((format!("{name}: {text}"), String::from("warning")));
                    }
                }
            }
            self.lines.push(Shown::read(seq, text, line["at"].as_i64().unwrap_or(0), note));
        }
        if self.lines.len() > MOST {
            let extra = self.lines.len() - MOST;
            self.lines.drain(..extra);
            self.selection = Selection::new();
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

    fn follow(&mut self) {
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
            let since = self.since;
            let source = id.clone();
            self.call("logs_lines", json!({ "source": id, "since": since }), move |result| Incoming::Lines { source, result });
        }
        ui.ctx().request_repaint_after(EVERY.as_secs_f64());
    }

    fn save(&self, settings: LogSettings) {
        let sent = settings.clone();
        self.call("logs_save_settings", json!({ "settings": settings }), move |r| Incoming::Saved(r.map(|_| sent)));
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load();
        self.receive();
        if self.note.as_ref().is_some_and(|(n, _)| n.is_empty()) {
            self.note = None;
        }
        if self.project.is_none() {
            ui.heading("Logs");
            ui.wrapped_label("Open a project to read its logs.");
            return;
        }
        let settings = match &self.settings {
            None => {
                ui.weak("Reading the project's log sources…");
                return;
            }
            Some(Err(err)) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            Some(Ok(settings)) => settings.clone(),
        };
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        if self.editing.is_some() {
            self.editor_ui(ui, &settings);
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
            ui.wrapped_label("Add a log source: a file or folder of this computer, or a file on a server over SSH. Sources are saved in .taskproxy/logs/sources.json, so everyone working on the project has them.");
            self.watches_ui(ui, &settings);
            return;
        }
        if !self.status.is_empty() {
            ui.weak(&self.status);
        }
        self.filter_ui(ui, &settings);
        ui.collapsing("Watched patterns", false, |ui| self.watches_ui(ui, &settings));
        self.lines_part(ui);
    }

    /// The source shown, and adding and editing sources.
    fn sources_row(&mut self, ui: &mut Ui, settings: &LogSettings) {
        ui.horizontal_wrapped(|ui| {
            if settings.sources.is_empty() {
                ui.weak("No log sources yet.");
            } else {
                let names: Vec<&str> = settings.sources.iter().map(|s| s.name.as_str()).collect();
                let mut at = self.chosen.as_ref().and_then(|c| settings.sources.iter().position(|s| s.id == *c)).unwrap_or(usize::MAX);
                if ui.combo("Log source", &mut at, &names).changed()
                    && let Some(source) = settings.sources.get(at)
                {
                    self.choose(&source.id.clone());
                }
            }
            if crate::widgets::button(ui, "Add Source", "success").clicked() {
                self.editing = Some((None, LogSource { id: new_id(settings), ..Default::default() }));
            }
            if let Some(at) = self.chosen.as_ref().and_then(|c| settings.sources.iter().position(|s| s.id == *c))
                && crate::widgets::button(ui, "Edit Source", "secondary").clicked()
            {
                self.editing = Some((Some(at), settings.sources[at].clone()));
            }
        });
    }

    /// The lines shown, how many, and copying them.
    fn lines_part(&mut self, ui: &mut Ui) {
        let now = chrono::Utc::now().timestamp_millis();
        let shown: Vec<usize> = (0..self.lines.len()).filter(|i| self.filter.shows(&self.lines[*i], now)).collect();
        ui.horizontal_wrapped(|ui| {
            ui.weak(&format!("{} of {} lines", shown.len(), self.lines.len()));
            let chosen: Vec<usize> = self.selection.selected().filter(|i| *i < shown.len()).collect();
            if ui.add_enabled(!chosen.is_empty(), |ui| crate::widgets::button(ui, "Copy Selected", "secondary")).clicked() {
                let text = chosen.iter().map(|i| self.lines[shown[*i]].text.as_str()).collect::<Vec<_>>().join("\n");
                ui.copy_text(text);
                self.note = Some((copied(chosen.len(), "line"), "success"));
            }
            if ui.add_enabled(!shown.is_empty(), |ui| crate::widgets::button(ui, "Copy Shown", "secondary")).clicked() {
                let text = shown.iter().map(|i| self.lines[*i].text.as_str()).collect::<Vec<_>>().join("\n");
                ui.copy_text(text);
                self.note = Some((copied(shown.len(), "line"), "success"));
            }
            if crate::widgets::button(ui, "Clear", "secondary").clicked() {
                let since = self.since;
                self.clear_lines();
                self.since = since;
            }
        });
        self.lines_ui(ui, &shown);
    }

    /// The filter: text, level and time, and the saved filters as buttons.
    fn filter_ui(&mut self, ui: &mut Ui, settings: &LogSettings) {
        ui.horizontal_wrapped(|ui| {
            let r = ui.text_edit(&mut self.filter.text, "Filter lines");
            if r.changed() {
                self.selection = Selection::new();
            }
            let mut level = LEVELS.iter().position(|(_, l)| *l == self.filter.level).unwrap_or(0);
            let names: Vec<&str> = LEVELS.iter().map(|(n, _)| *n).collect();
            if ui.combo("Level", &mut level, &names).changed() {
                self.filter.level = LEVELS[level].1;
                self.selection = Selection::new();
            }
            let mut since = SINCE.iter().position(|(_, m)| *m == self.filter.minutes).unwrap_or(0);
            let names: Vec<&str> = SINCE.iter().map(|(n, _)| *n).collect();
            if ui.combo("Since", &mut since, &names).changed() {
                self.filter.minutes = SINCE[since].1;
                self.selection = Selection::new();
            }
        });
        ui.horizontal_wrapped(|ui| {
            for saved in &settings.filters {
                let on = Filter::of(saved) == self.filter;
                if crate::widgets::button(ui, &saved.name, if on { "primary" } else { "info" }).clicked() {
                    self.filter = Filter::of(saved);
                    self.selection = Selection::new();
                }
            }
            ui.text_edit(&mut self.filter_name, "Name this filter");
            let name = self.filter_name.trim().to_string();
            if ui.add_enabled(!name.is_empty(), |ui| crate::widgets::button(ui, "Save Filter", "success")).clicked() {
                let mut settings = settings.clone();
                settings.filters.retain(|f| f.name != name);
                settings.filters.push(SavedFilter { name, text: self.filter.text.clone(), level: self.filter.level.map(|l| l.name().to_string()).unwrap_or_default(), minutes: self.filter.minutes });
                self.filter_name.clear();
                self.save(settings);
            }
        });
    }

    /// The lines shown, newest at the bottom, chosen by click (Ctrl and Shift for more).
    fn lines_ui(&mut self, ui: &mut Ui, shown: &[usize]) {
        let lines = &self.lines;
        let options = ListOptions::new("Log lines", shown.len()).multi_select().version(self.version).reveal(shown.len().saturating_sub(1));
        ui.virtual_list("log-lines", options, &mut self.selection, |ui, row| {
            let line = &lines[shown[row.index]];
            let rect = row.rect;
            let theme = ui.theme().clone();
            if let Some(color) = line.level.and_then(Level::theme).and_then(|t| theme.named_color(t)) {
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
        let _ = Color::WHITE;
    }

    /// The source edited: its kind, where it is, and for SSH its server; Save, Cancel and Delete.
    fn editor_ui(&mut self, ui: &mut Ui, settings: &LogSettings) {
        let Some((at, mut source)) = self.editing.clone() else { return };
        ui.heading(if at.is_some() { "Edit Log Source" } else { "Add Log Source" });
        ui.label("Name");
        ui.text_edit(&mut source.name, "Name");
        let mut kind = match source.kind {
            SourceKind::File => 0,
            SourceKind::Folder => 1,
            SourceKind::Ssh => 2,
        };
        if ui.segmented(&mut kind, &["A file", "A folder's newest file", "A file on a server (SSH)"]).changed() {
            source.kind = [SourceKind::File, SourceKind::Folder, SourceKind::Ssh][kind];
        }
        match source.kind {
            SourceKind::File => {
                ui.label("Path: from the project's folder, from ~, or whole");
                ui.text_edit(&mut source.path, "Path");
            }
            SourceKind::Folder => {
                ui.label("Folder: from the project's folder, from ~, or whole");
                ui.text_edit(&mut source.path, "Folder");
                ui.label("Files followed, by name");
                ui.text_edit(&mut source.pattern, "*.log");
            }
            SourceKind::Ssh => {
                ui.label("Server");
                ui.text_edit(&mut source.host, "Server");
                ui.label("User (empty: your SSH settings')");
                ui.text_edit(&mut source.user, "User");
                let mut port = source.port.map(|p| p.to_string()).unwrap_or_default();
                ui.label("Port (empty: 22)");
                if ui.text_edit(&mut port, "Port").changed() {
                    source.port = port.trim().parse().ok();
                }
                ui.label("Path on the server");
                ui.text_edit(&mut source.path, "Path on the server");
                ui.label("Key file (empty: your SSH agent and settings). {VARIABLES} are filled from the project's values.");
                ui.text_edit(&mut source.key, "Key file");
                ui.weak("SSH signs in with a key or your agent: it never asks for a password here.");
            }
        }
        self.format_ui(ui, &mut source);
        self.editing = Some((at, source.clone()));
        let (cancel, chosen) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[crate::widgets::Action::new("Save Source", "success")]);
        if cancel {
            self.editing = None;
            return;
        }
        if at.is_some() && crate::widgets::button(ui, "Delete Source", "danger").clicked() {
            self.confirm_delete = at;
        }
        if chosen[0].clicked() {
            let mut next = settings.clone();
            match at {
                Some(at) if at < next.sources.len() => next.sources[at] = source,
                _ => next.sources.push(source),
            }
            self.save(next);
        }
        if let Some(at) = self.confirm_delete {
            let mut open = true;
            let name = settings.sources.get(at).map(|s| s.name.clone()).unwrap_or_default();
            if let Some(yes) = ui.confirm_dialog(&mut open, "Delete Log Source", &format!("Delete {name} from the project's log sources? Its log itself is left as it is."), "Delete", "Cancel") {
                if yes {
                    let mut next = settings.clone();
                    if at < next.sources.len() {
                        next.sources.remove(at);
                    }
                    self.save(next);
                }
                self.confirm_delete = None;
            } else if !open {
                self.confirm_delete = None;
            }
        }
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
        ui.label("Format: how its entries are read into fields");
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
        self.call("logs_save_formats", json!({ "formats": [example] }), |r| Incoming::FormatsSaved(r.map(|_| ())));
    }

    /// The patterns that raise an alert when a new line has them.
    fn watches_ui(&mut self, ui: &mut Ui, settings: &LogSettings) {
        ui.label("Watched patterns: a new line with one raises an alert");
        let mut removed = None;
        for (k, watch) in settings.watches.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(watch);
                if ui.push_id(("watch", k), |ui| crate::widgets::button(ui, "Remove", "secondary")).clicked() {
                    removed = Some(k);
                }
            });
        }
        if let Some(k) = removed {
            let mut next = settings.clone();
            next.watches.remove(k);
            self.save(next);
        }
        ui.horizontal(|ui| {
            ui.text_edit(&mut self.new_watch, "Pattern, as Exception");
            let watch = self.new_watch.trim().to_string();
            if ui.add_enabled(!watch.is_empty(), |ui| crate::widgets::button(ui, "Watch", "success")).clicked() {
                let mut next = settings.clone();
                if !next.watches.contains(&watch) {
                    next.watches.push(watch);
                }
                self.new_watch.clear();
                self.save(next);
            }
        });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_read_from_level_words_and_json_and_not_from_sentences() {
        assert_eq!(level_of("2026-12-07 10:00:01 ERROR Payment failed", None), Some(Level::Error));
        assert_eq!(level_of("[warn] disk almost full", None), Some(Level::Warning));
        assert_eq!(level_of("ts=1 level=info msg=started", None), Some(Level::Info));
        assert_eq!(level_of("System.NullReferenceException: Object reference", None), Some(Level::Error));
        assert_eq!(level_of("no error here, all fine", None), None, "a word in a sentence isn't a level");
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
                assert!(started.elapsed() < Duration::from_secs(10), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            h.step();
        };
        until(&mut h, "settings read", &|l| l.settings.is_some());
        h.click(Role::Button, "Add Source").step();
        h.focus(Role::TextInput, "Name");
        h.type_text("App");
        h.focus(Role::TextInput, "Path");
        h.type_text("logs/app.log");
        h.click(Role::Button, "Save Source").step();
        until(&mut h, "saved", &|l| l.editing.is_none() && l.settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.sources.len() == 1)));
        assert!(root.join(".taskproxy/logs/sources.json").is_file());
        // Followed once chosen
        logs.borrow_mut().choose("log-1");
        until(&mut h, "lines shown", &|l| l.lines.len() >= 2);
        assert!(h.query(Role::Label, "error: ERROR Payment failed").is_some(), "{}", h.tree().dump());
        // Filtered to errors, and saved as a button
        h.click(Role::ComboBox, "Level").step();
        h.step();
        h.click(Role::ListBoxOption, "Errors").step();
        h.step();
        assert!(h.query(Role::Label, "info: INFO started").is_none());
        h.focus(Role::TextInput, "Name this filter");
        h.type_text("Errors only");
        h.click(Role::Button, "Save Filter").step();
        until(&mut h, "filter saved", &|l| l.settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| s.filters.len() == 1)));
        h.get(Role::Button, "Errors only");
        h.click(Role::Button, "Copy Shown").step();
        assert_eq!(logs.borrow().note.as_ref().map(|n| n.0.as_str()), Some("Copied 1 line."));
        // A watched pattern raises an alert for a new line with it
        let mut settings = logs.borrow().settings.clone().unwrap().unwrap();
        settings.watches.push(String::from("timeout"));
        logs.borrow().save(settings);
        until(&mut h, "watch saved", &|l| l.settings.as_ref().is_some_and(|s| s.as_ref().is_ok_and(|s| !s.watches.is_empty())));
        use std::io::Write;
        std::fs::OpenOptions::new().append(true).open(root.join("logs/app.log")).unwrap().write_all(b"WARN gateway timeout\n").unwrap();
        until(&mut h, "alert raised", &|l| !l.alerts.is_empty());
        assert_eq!(logs.borrow().alerts[0], (String::from("App: WARN gateway timeout"), String::from("warning")));
    }
}
