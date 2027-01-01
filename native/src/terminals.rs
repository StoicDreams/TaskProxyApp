//! The native Terminals (the Hybrid Native UI Plan's Phase 3): the scripts run in every project, each one's output
//! drawn from its own emulator, typed into while it runs, and the Live Command and saved scripts to run. They are
//! the same runs the web Terminals shows, from the same commands and events (`runs.rs`), so the two agree.

#[path = "terminals_ai.rs"]
mod terminals_ai;

use crate::emulator::{Emulator, key_bytes};
use fabric_ui::Ui;
use fabric_ui::widgets::{TerminalGrid, TerminalInput, TerminalViewState};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// The window's label, as the services know it.
const WINDOW: &str = crate::host::WINDOW;
/// Where a run starts before its panel knows its size.
const START_SIZE: (usize, usize) = (100, 30);

/// A run as the services describe it (`RunInfo`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub id: String,
    pub name: String,
    pub project_id: String,
    pub project_name: String,
    pub running: bool,
    pub exit_code: Option<i32>,
    pub stopped: bool,
    pub started_at: u64,
    pub ended_at: Option<u64>,
    pub is_page_script: bool,
    pub is_live: bool,
    pub interactive: bool,
    /// What ran it: "PowerShell" or "Proxy Terminal" (empty until it started)
    pub shell: String,
    pub run: u64,
    pub cleared: u64,
    /// The script it ran (a page script's with its values masked).
    pub script: String,
}

impl Run {
    fn from_value(value: &Value) -> Option<Run> {
        let text = |name: &str| value[name].as_str().unwrap_or_default().to_string();
        Some(Run {
            id: value["id"].as_str()?.to_string(),
            name: text("name"),
            project_id: text("projectId"),
            project_name: text("projectName"),
            running: value["status"].as_str() == Some("Running"),
            exit_code: value["exitCode"].as_i64().map(|code| code as i32),
            stopped: value["stopped"].as_bool().unwrap_or(false),
            started_at: value["startedAt"].as_u64().unwrap_or(0),
            ended_at: value["endedAt"].as_u64(),
            is_page_script: value["isPageScript"].as_bool().unwrap_or(false),
            is_live: value["isLive"].as_bool().unwrap_or(false),
            interactive: value["interactive"].as_bool().unwrap_or(false),
            shell: text("shell"),
            run: value["run"].as_u64().unwrap_or(0),
            cleared: value["cleared"].as_u64().unwrap_or(0),
            script: text("script"),
        })
    }

    fn key(&self) -> Key {
        (self.project_id.clone(), self.id.clone())
    }

    /// Whether it ran a script with no file of its own to read: a page's, or one named for what it's for, such as a
    /// commit's Before Commit or a terminal a script opened (2026-12-28: Before Commit was read as a file, and said
    /// it couldn't be found).
    fn has_no_file(&self) -> bool {
        self.is_page_script || !is_script_file(&self.id)
    }

    /// Whether it failed: stopped, or ended with a code other than 0.
    pub fn failed(&self) -> bool {
        !self.running && (self.stopped || self.exit_code.is_some_and(|code| code != 0))
    }

    /// Running, Failed or Finished, as Terminals names its state.
    pub fn state(&self) -> &'static str {
        if self.running {
            "Running"
        } else if self.failed() {
            "Failed"
        } else {
            "Finished"
        }
    }

    /// Its state, how long it ran and what ran it, as Terminals says it: `Running 00:00:01.234 in Proxy Terminal`.
    pub fn status(&self, now_ms: u64) -> String {
        let end = if self.running { now_ms } else { self.ended_at.unwrap_or(now_ms) };
        let ran = format!("{} {}", self.state(), elapsed(end.saturating_sub(self.started_at)));
        if self.shell.is_empty() { ran } else { format!("{ran} in {}", self.shell) }
    }
}

/// What `Run::shell` says when Proxy Terminal ran it.
const PROXY_TERMINAL: &str = "Proxy Terminal";

/// How often a running script's time is drawn again, in seconds.
const TIMER_STEP: f64 = 0.1;

/// A duration as hours, minutes, seconds and milliseconds, as in 00:23:45.473.
pub fn elapsed(ms: u64) -> String {
    format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, (ms / 60_000) % 60, (ms / 1000) % 60, ms % 1000)
}

/// How a run on another computer names its project here: `peer:{desktopId}|{projectId}` (Computer to Computer).
const PEER: &str = "peer:";

/// The project id a run on the computer `peer` has here.
pub fn peer_project(peer: &str, project: &str) -> String {
    format!("{PEER}{peer}|{project}")
}

/// The computer and its project id, for a run on another computer.
pub fn split_peer(project: &str) -> Option<(&str, &str)> {
    project.strip_prefix(PEER)?.split_once('|')
}

/// The terminals whose output is taken in: those with a screen (the one shown, and any waiting for what's typed).
type Watched = Arc<Mutex<std::collections::HashSet<Key>>>;

/// Runs on other computers this one follows: by computer, project and terminal, the computer's name.
type Followed = Arc<Mutex<HashMap<(String, String, String), String>>>;

/// Another computer's event as this one's Terminals takes it, when it's of a run followed here: its project named as
/// `peer_project`, and the run's project named by the computer.
fn peer_event(followed: &Followed, payload: &Value) -> Option<(String, Value)> {
    let peer = payload["peer"].as_str()?;
    let event = payload["event"].as_str()?;
    if event != "run-changed" && event != "terminal-data" {
        return None;
    }
    let mut inner = payload["payload"].clone();
    let (project, terminal) = (inner["projectId"].as_str()?.to_string(), inner["terminalId"].as_str()?.to_string());
    let name = followed.lock().ok()?.get(&(peer.to_string(), project.clone(), terminal))?.clone();
    inner["projectId"] = json!(peer_project(peer, &project));
    if inner["run"].is_object() {
        inner["run"]["projectId"] = json!(peer_project(peer, &project));
        inner["run"]["projectName"] = json!(name);
    }
    Some((event.to_string(), inner))
}

/// What Terminals's Script list can include, each turned on and off by itself: the live terminal, the
/// project's saved scripts, its page scripts, what runs in it or in every project, and what has ended.
pub const FILTERS: [&str; 6] = ["Live", "Saved", "Page", "Running", "All Running", "Finished"];
const RUNNING: usize = 3;
const ALL_RUNNING: usize = 4;
/// Which kinds the list includes, by `FILTERS`.
pub type Shown = [bool; 6];
/// What the list includes before any is chosen: the live terminal, the saved scripts and what runs in the project.
const SHOWN_AT_FIRST: Shown = [true, true, false, true, false, false];
/// Where Terminals keeps what its list includes, and whether it shows one pane at a time.
const FILTER_KEY: &str = "app-terminals-filter";
const SINGLE_KEY: &str = "app-terminal-single";

/// What the list includes, as kept: the names of the kinds turned on, or one name as the views before kept it.
fn read_shown(kept: &Value) -> Shown {
    let named = |name: &str| FILTERS.iter().position(|f| *f == name);
    let mut shown = [false; 6];
    match kept {
        Value::Array(names) => {
            for at in names.iter().filter_map(Value::as_str).filter_map(named) {
                shown[at] = true;
            }
        }
        Value::String(name) => match named(name) {
            Some(at) => shown[at] = true,
            None => return SHOWN_AT_FIRST,
        },
        _ => return SHOWN_AT_FIRST,
    }
    if shown[RUNNING] && shown[ALL_RUNNING] {
        shown[RUNNING] = false;
    }
    shown
}

fn shown_value(shown: &Shown) -> Value {
    Value::Array(FILTERS.iter().zip(shown).filter(|(_, on)| **on).map(|(name, _)| json!(name)).collect())
}

/// Turns kind `at` on or off; Running and All Running are never on together, so turning one on turns the other off.
fn set_shown(shown: &mut Shown, at: usize, on: bool) {
    shown[at] = on;
    if on && at == RUNNING {
        shown[ALL_RUNNING] = false;
    } else if on && at == ALL_RUNNING {
        shown[RUNNING] = false;
    }
}

/// Web UI's `--padding`.
const PADDING: f32 = 8.0;
/// The least each of the script and the terminal is given side by side (the web split's `min`): narrower than both,
/// one shows at a time.
const SPLIT_MIN: f32 = 320.0;

/// Web UI's name for a variant's colour.
fn variant_name(variant: fabric_ui::Variant) -> &'static str {
    match variant {
        fabric_ui::Variant::Success => "success",
        fabric_ui::Variant::Warning => "warning",
        fabric_ui::Variant::Error => "danger",
        _ => "info",
    }
}

/// A terminal's text as Select All copies it: each line's trailing spaces and the blank lines left out.
pub fn copied(text: &str) -> String {
    text.lines().map(str::trim_end).filter(|line| !line.trim().is_empty()).collect::<Vec<_>>().join("\n").trim().to_string()
}

/// Bold text as tall as a button, centred on it, as the web rows' bold labels sit beside their buttons.
pub fn bold_label(ui: &mut Ui, text: &str) -> fabric_ui::Response {
    let t = ui.theme().clone();
    let galley = ui.layout_text(text, t.text_size, None);
    let rect = ui.allocate(fabric_ui::vec2(galley.size.x + 1.0, t.row_height.max(galley.size.y)));
    let at = fabric_ui::vec2(rect.min.x, rect.center().y - galley.size.y / 2.0);
    let id = ui.next_id();
    let r = ui.interact(rect, id, fabric_ui::Sense::HOVER);
    let selected = ui.select_painted(&r, at, &galley, text);
    // (Drawn twice, a little apart, as the default font has no bold face)
    ui.paint_galley(at, &galley, t.strong_text);
    ui.paint_galley(at + fabric_ui::vec2(0.6, 0.0), &galley, t.strong_text);
    ui.access(&r, fabric_ui::Role::Label, text).text_selection = selected;
    r
}

/// How wide a button with `text` is drawn.
fn button_w(ui: &mut Ui, text: &str) -> f32 {
    let t = ui.theme();
    let (size, pad) = (t.text_size, t.button_padding.x);
    ui.layout_text(text, size, None).size.x + pad * 2.0
}

/// `f` with small text and padding, as a small button has them (Web UI's switches are in small text).
fn small<R>(ui: &mut Ui, f: impl FnOnce(&mut Ui) -> R) -> R {
    crate::widgets::small(ui, f)
}

/// How wide `toggle_icon` draws one named `label`.
fn toggle_icon_w(ui: &mut Ui, label: &str) -> f32 {
    let size = ui.theme().text_size;
    let text = if label.is_empty() { 0.0 } else { ui.layout_text(label, size, None).size.x + PADDING };
    text + size + PADDING * 2.0
}

/// Web UI's `webui-toggle-icon`: `label` then `icon` on one button, filled with `theme_on`'s colour while it's on (when
/// given). With `tip` (what clicking does, as the web one's titles say), that's its tooltip; without, a screen reader
/// is told whether it's on.
fn toggle_icon(ui: &mut Ui, label: &str, icon: &str, theme_on: Option<&str>, tip: Option<&str>) -> fabric_ui::Response {
    let t = ui.theme().clone();
    let galley = ui.layout_text(label, t.text_size, None);
    let side = t.text_size;
    let w = toggle_icon_w(ui, label);
    let rect = ui.allocate(fabric_ui::vec2(w, t.row_height));
    let id = ui.next_id();
    let r = ui.interact(rect, id, fabric_ui::Sense::CLICK);
    let fill = theme_on.and_then(|name| crate::widgets::filled(ui, name));
    let (bg, ink) = (fill.map(|f| f.0), fill.map_or(t.text, |f| f.1));
    if let Some(bg) = bg {
        ui.paint_rect(rect, bg, rect.height() / 2.0);
    } else if r.hovered && r.enabled {
        ui.paint_rect(rect, t.button.hovered.bg.alpha(0.5), rect.height() / 2.0);
    }
    if r.hovered && r.enabled {
        ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
    }
    let mut x = rect.min.x + PADDING;
    if !label.is_empty() {
        ui.paint_galley(fabric_ui::vec2(x, rect.center().y - galley.size.y / 2.0), &galley, ink);
        x += galley.size.x + PADDING;
    }
    crate::icons::paint(ui, icon, fabric_ui::Rect::from_min_size(fabric_ui::vec2(x, rect.center().y - side / 2.0), fabric_ui::vec2(side, side)), ink);
    match tip {
        Some(tip) => {
            ui.access(&r, fabric_ui::Role::Button, label);
            ui.tooltip(&r, tip);
        }
        None => ui.access(&r, fabric_ui::Role::ToggleButton, label).selected = Some(bg.is_some()),
    }
    r
}

/// One script the Script list offers: its terminal, and how it's listed.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub key: (String, String),
    pub display: String,
    pub title: String,
}

/// A path's file name.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(path)
}

/// What the Script list offers with the kinds `shown` on, in `FILTERS`' order, each once: `open` is the open project's
/// id, `scripts` its saved scripts, and `watching` the terminal shown, which stays listed while it's shown.
pub fn choices(runs: &[Run], scripts: &[String], shown: &Shown, open: &str, watching: Option<&Key>) -> Vec<Choice> {
    let mut out: Vec<Choice> = Vec::new();
    let mut add = |key: Key, display: String, title: String| {
        if !out.iter().any(|c| c.key == key) {
            out.push(Choice { key, display, title });
        }
    };
    let short = |run: &Run| {
        if run.is_live {
            String::from("Live Command")
        } else if run.is_page_script {
            run.name.clone()
        } else {
            file_name(&run.name).to_string()
        }
    };
    let other = |run: &Run| run.project_id != open;
    let name_of = |run: &Run| {
        if other(run) {
            format!("{}: {}", if run.project_name.is_empty() { "Another project" } else { &run.project_name }, short(run))
        } else {
            short(run)
        }
    };
    let title_of = |run: &Run| {
        let name = if run.is_live { String::from("Live Command") } else { run.name.clone() };
        if other(run) {
            format!("{}: {name}", if run.project_name.is_empty() { "Another project" } else { &run.project_name })
        } else {
            name
        }
    };
    let watched = |run: &Run| watching == Some(&run.key());
    let listed = |run: &Run| run.running || watched(run);
    for filter in FILTERS.iter().zip(shown).filter(|(_, on)| **on).map(|(name, _)| *name) {
    match filter {
        "Live" => add((open.to_string(), String::from("live")), String::from("Live Command"), String::from("The live terminal, for commands typed in it")),
        "Saved" => {
            for path in scripts.iter().filter(|p| !p.contains("taskproxy_tmp_")) {
                let key = (open.to_string(), path.clone());
                let state = runs.iter().find(|r| r.key() == key).map_or("Ready", Run::state);
                add(key, format!("{} ({state})", file_name(path)), path.clone());
            }
        }
        "Page" => {
            for run in runs.iter().filter(|r| !other(r) && r.is_page_script) {
                add(run.key(), format!("{} ({})", run.name, run.state()), run.name.clone());
            }
        }
        "Running" => {
            for run in runs.iter().filter(|r| !other(r) && listed(r)) {
                add(run.key(), format!("{} ({})", name_of(run), run.state()), title_of(run));
            }
        }
        "All Running" => {
            for run in runs.iter().filter(|r| listed(r)) {
                add(run.key(), format!("{} ({})", name_of(run), run.state()), title_of(run));
            }
        }
        "Finished" => {
            let mut ended: Vec<&Run> = runs.iter().filter(|r| r.started_at > 0 && (!r.running || watched(r))).collect();
            ended.sort_by(|a, b| b.ended_at.unwrap_or(u64::MAX).cmp(&a.ended_at.unwrap_or(u64::MAX)));
            for run in ended {
                add(run.key(), format!("{} ({})", name_of(run), run.state()), title_of(run));
            }
        }
        _ => {}
    }
    }
    out
}

/// The script shown beside its terminal, as the web Terminals's script runner holds it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Runner {
    /// The terminal it belongs to.
    pub key: Option<Key>,
    pub text: String,
    /// A saved script's text as its file has it (None while it's read, or for a script with no file).
    pub saved: Option<String>,
    /// Shown only, as a page script or another project's is.
    pub read_only: bool,
    /// Its parameters' values, by name.
    pub values: serde_json::Map<String, Value>,
    pub full_path: bool,
    /// What its buttons last did.
    pub note: Option<(String, fabric_ui::Variant)>,
    /// Save As's name, while it's asked for.
    pub save_as: Option<String>,
    /// Why a saved script's file couldn't be read: shown, and the runner read-only, so Save can't write the empty text
    /// over the file.
    pub unread: Option<String>,
}

/// Whether a terminal's id is a saved script's path.
fn is_script_file(id: &str) -> bool {
    id.to_lowercase().ends_with(".ps1")
}

impl Runner {
    /// Whether it's a saved script of the project (a `.ps1` that isn't a page script), which saves to its file.
    pub fn is_file(&self) -> bool {
        !self.read_only && self.key.as_ref().is_some_and(|key| is_script_file(&key.1))
    }

    /// Whether it has changes Save or Reset would act on.
    pub fn changed(&self) -> bool {
        if self.is_file() { self.saved.as_ref().is_some_and(|saved| *saved != self.text) } else { !self.text.is_empty() }
    }
}

/// A terminal, by its project and id.
type Key = (String, String);

/// The runner's parameters and the command they give, kept with what they were worked out from.
struct RunnerDerived {
    text: String,
    key: Option<Key>,
    full_path: bool,
    values: serde_json::Map<String, Value>,
    /// What runs it (`Terminals::runner_shell`).
    shell: String,
    params: std::rc::Rc<Vec<crate::script::Param>>,
    command: std::rc::Rc<String>,
}

/// What would run the runner's script, for its command's label: looked for off the window's thread, as finding
/// PowerShell starts programs.
#[derive(Default)]
struct WouldRun {
    /// Its name ("PowerShell", "Windows PowerShell" or "Proxy Terminal"), empty until it's known.
    name: String,
    /// What it was last looked for: the script's terminal and text, and Settings' choice.
    asked: Option<(Option<Key>, String, Value)>,
    asking: bool,
    /// When the script last changed by typing, waited out before looking again.
    typed: Option<std::time::Instant>,
}

/// How long typing in the script is waited out before what would run it is looked for again.
const SHELL_DELAY: std::time::Duration = std::time::Duration::from_millis(400);

/// The app data key holding what Settings chose to run scripts with (`services::script_shell`).
const SCRIPT_SHELL: &str = "app-script-shell";

#[cfg(test)]
thread_local! {
    /// How many times the runner's script's parameters were read from its text, on this thread.
    static RUNNER_PARAMS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What reached the panel from other threads: events and commands' answers.
#[derive(Debug, PartialEq)]
enum Incoming {
    Runs(Vec<Value>),
    /// The runs asked for at the start couldn't be read (why, when it says).
    RunsUnread(Option<String>),
    Changed {
        key: Key,
        run: Option<Value>,
    },
    Data {
        key: Key,
        run: u64,
        seq: u64,
        data: String,
    },
    Output {
        key: Key,
        output: Option<Value>,
    },
    Scripts(Vec<String>),
    /// What would run the runner's script (`WouldRun`).
    WouldRun(String),
    /// A run started on another computer, to follow here.
    RemoteStarted(crate::run_on::RemoteRun),
    /// A saved script's text, read for the runner, or why it couldn't be.
    ScriptText {
        key: Key,
        text: Result<String, String>,
    },
    /// The runner's script saved to its file: the text that was saved, the services' note (None when it was saved to
    /// run), and the file's hash now.
    RunnerSaved {
        key: Key,
        text: String,
        note: Option<String>,
        hash: String,
    },
    /// The runner's script couldn't be saved to its file, or was refused as the file changed since it was read
    /// (`save_conflict`).
    RunnerSaveFailed {
        key: Key,
        err: String,
    },
    /// What a runner button did.
    Note(String, fabric_ui::Variant),
    /// A script saved as a new file: its path, and its hash.
    SavedAs(String, String),
    Failed(String),
    /// A run refused until the project is trusted to run its scripts.
    NeedsTrust(RunRequest),
    /// The run was refused in a protected environment: asked, then sent again confirmed.
    Protected(RunRequest, String),
    /// The models the AI providers have.
    AiModels(Result<Vec<terminals_ai::AiModel>, String>),
    /// The project was trusted for Write with AI: what was asked, to write now.
    AiTrusted(String),
    /// A draft written with AI, for the request `id`.
    Written {
        id: String,
        result: Result<String, String>,
    },
}

/// Whether one of the app's switches is on (`app-script-queue`, ...), as the web app reads them: true, or "true".
pub fn switch_on(app: &AppCtx, key: &str) -> bool {
    let value = taskproxy::shell_view::app_value(app, key);
    value == json!(true) || value == json!("true")
}

/// A script to run from the runner: `run_script`'s arguments, and a saved script's file to save first.
#[derive(Clone, Debug, PartialEq)]
pub struct RunRequest {
    pub run: Value,
    /// The saved script (by its terminal), its text and the hash of its file as read (`base`): saved before it runs,
    /// since what runs is its file.
    pub save: Option<(Key, String, String)>,
    /// The other computer it runs on, from its own copy of the file (`run`'s `terminalId` and `args`); None for this one.
    pub on: Option<crate::run_on::Match>,
}

/// A terminal's screen: its emulator, the run it shows, and the last batch of output it read.
struct Screen {
    emulator: Emulator,
    run: u64,
    cleared: u64,
    seq: u64,
    /// Waiting for the output kept so far.
    loading: bool,
    /// The batches that arrived meanwhile (run, seq, data): those after what the output read has are shown once it
    /// comes (2026-12-10: all were dropped, so a batch printed after the read and before its answer was never shown
    /// until the program printed again). At most `HELD_MOST` bytes: past that, the output is read again.
    held: Vec<(u64, u64, String)>,
    held_bytes: usize,
    held_over: bool,
}

/// The most output held for a screen while its kept output is read.
const HELD_MOST: usize = 4 * 1024 * 1024;

impl Screen {
    fn new(cols: usize, rows: usize, run: u64, cleared: u64) -> Screen {
        Screen { emulator: Emulator::new(cols, rows), run, cleared, seq: 0, loading: true, held: Vec::new(), held_bytes: 0, held_over: false }
    }

    /// Lets go of the batches held while the output was read.
    fn drop_held(&mut self) {
        self.held.clear();
        self.held_bytes = 0;
        self.held_over = false;
    }
}

pub struct Terminals {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    /// Draws the panel again once something arrives.
    wake: Arc<dyn Fn() + Send + Sync>,
    pub runs: Vec<Run>,
    pub selected: Option<(String, String)>,
    screens: HashMap<Key, Screen>,
    watched: Watched,
    grid: TerminalGrid,
    view: TerminalViewState,
    pub live: String,
    pub scripts: Vec<String>,
    /// Which kinds the Script list includes (by `FILTERS`), and whether one pane shows at a time.
    pub shown: Shown,
    pub single: bool,
    pub runner: Runner,
    /// The runner's saves of its script's file, one at a time against the file as read: one refused as the file
    /// changed meanwhile (a pull, an editor) is kept, with Reload and Save Anyway by Save (2026-12-10: saved without
    /// it, the script wrote over the file as changed).
    runner_saves: crate::save_conflict::Saves<String>,
    /// A terminal waiting to be shown until the script's unsaved changes are kept or discarded.
    pub asking: Option<Option<Key>>,
    /// Kill All asking first.
    pub confirm_kill: bool,
    /// What went wrong with the last command, said in the panel: in the project open then (`problem_for`).
    pub problem: Option<String>,
    problem_for: String,
    started: bool,
    /// The runs' changes heard while the runs asked for at the start are on their way, laid over them once they
    /// arrive: that answer was read before them (2026-12-09: it replaced the runs, dropping a run heard of since).
    heard_while_asking: Option<Vec<(Key, Option<Value>)>>,
    /// Whether the kinds the list includes were read as kept (`read_kept`).
    kept_read: bool,
    /// A terminal to show once its run is heard of, as one just started: its project (any, when none was open) and
    /// terminal.
    pub(crate) pending_select: Option<(Option<String>, String)>,
    /// Commands sent and not answered yet.
    in_flight: Arc<std::sync::atomic::AtomicUsize>,
    /// A run waiting for the project to be trusted to run its scripts.
    pub ask_trust: Option<RunRequest>,
    /// A run waiting for the protected environment's question.
    pub confirm: crate::protect::Confirm<RunRequest>,
    /// The runner's Write with AI.
    pub ai: terminals_ai::AiState,
    /// Plugins' pages offered for the terminal's selected text (`fromText`), as the shell's plugin nav lists them,
    /// and the address of one chosen, for the shell to open.
    pub text_pages: Vec<crate::plugin_page::TextPage>,
    pub open_page: Option<String>,
    /// The command shown over the script, highlighted: its text and each line's runs.
    highlights: crate::code_block::Highlights,
    would_run: WouldRun,
    /// The runner's parameters and command, and what they were worked out from.
    derived: Option<RunnerDerived>,
    /// Runs on other computers shown here.
    followed: Followed,
    /// Where the runner's saved script runs.
    pub run_on: crate::run_on::RunOn,
}

impl Drop for Terminals {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl Terminals {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Terminals {
        let app_for_run_on = app.clone();
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let followed: Followed = Arc::default();
        let watched: Watched = Arc::default();
        let listener = {
            let (inbox, wake, followed, watched) = (inbox.clone(), wake.clone(), followed.clone(), watched.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                // Another computer's run followed here, as this computer's own
                let from_peer = if event == "peer-event" { peer_event(&followed, payload) } else { None };
                let (event, payload) = match &from_peer {
                    Some((event, payload)) => (event.as_str(), payload),
                    None if event == "peer-event" => return,
                    None => (event, payload),
                };
                let key = || {
                    (
                        payload["projectId"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                        payload["terminalId"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    )
                };
                let incoming = match event {
                    // (Another's output, many times a second, changes nothing shown: it's read when it's chosen)
                    "terminal-data" if !watched.lock().is_ok_and(|w| w.contains(&key())) => return,
                    "run-changed" => Incoming::Changed {
                        key: key(),
                        run: Some(payload["run"].clone()).filter(|run| !run.is_null()),
                    },
                    "terminal-data" => Incoming::Data {
                        key: key(),
                        run: payload["run"].as_u64().unwrap_or(0),
                        seq: payload["seq"].as_u64().unwrap_or(0),
                        data: payload["data"].as_str().unwrap_or_default().to_string(),
                    },
                    _ => return,
                };
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(incoming);
                }
                wake();
            })
        };
        Terminals {
            listener,
            app,
            inbox,
            wake: wake.clone(),
            runs: Vec::new(),
            selected: None,
            screens: HashMap::new(),
            watched,
            grid: TerminalGrid::default(),
            view: {
                let mut view = TerminalViewState::default();
                view.label = String::from("Terminal output");
                view
            },
            live: String::new(),
            scripts: Vec::new(),
            shown: SHOWN_AT_FIRST,
            single: false,
            runner: Runner::default(),
            runner_saves: crate::save_conflict::Saves::default(),
            asking: None,
            confirm_kill: false,
            problem: None,
            problem_for: String::new(),
            started: false,
            heard_while_asking: None,
            kept_read: false,
            pending_select: None,
            in_flight: Arc::default(),
            ask_trust: None,
            confirm: crate::protect::Confirm::default(),
            ai: terminals_ai::AiState::default(),
            highlights: crate::code_block::Highlights::new(wake.clone()),
            derived: None,
            would_run: WouldRun::default(),
            text_pages: Vec::new(),
            open_page: None,
            followed,
            run_on: crate::run_on::RunOn::new(app_for_run_on, wake.clone()),
        }
    }

    /// Follows a run started on another computer: listed here as "<computer>: <terminal>", its output and stopping
    /// sent on to that computer, at the level it gave this one.
    pub fn follow_remote(&mut self, run: &crate::run_on::RemoteRun) {
        if let Ok(mut followed) = self.followed.lock() {
            followed.insert((run.peer.clone(), run.project_id.clone(), run.terminal_id.clone()), run.name.clone());
        }
        let key: Key = (peer_project(&run.peer, &run.project_id), run.terminal_id.clone());
        let (followed, peer, wanted) = (self.followed.clone(), run.peer.clone(), (run.project_id.clone(), run.terminal_id.clone()));
        self.call("get_runs", json!({ "projectId": key.0 }), move |result| {
            let runs = result.ok()?;
            let found = runs.as_array()?.iter().find(|r| r["projectId"] == wanted.0.as_str() && r["id"] == wanted.1.as_str())?.clone();
            let payload = json!({ "peer": peer, "event": "run-changed", "payload": { "projectId": wanted.0, "terminalId": wanted.1, "run": found } });
            let (_, inner) = peer_event(&followed, &payload)?;
            Some(Incoming::Changed { key: (inner["projectId"].as_str()?.to_string(), wanted.1), run: Some(inner["run"].clone()) })
        });
        self.pending_select = Some((Some(key.0), key.1));
    }

    /// Runs a command in the background, and puts what `then` makes of its answer in the inbox.
    fn call(
        &self,
        name: &str,
        args: Value,
        then: impl FnOnce(Result<Value, String>) -> Option<Incoming> + Send + 'static,
    ) {
        let (app, inbox, wake, name) = (
            self.app.clone(),
            self.inbox.clone(),
            self.wake.clone(),
            name.to_string(),
        );
        let in_flight = self.in_flight.clone();
        in_flight.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // A run on another computer: the command goes on to it, naming the run's project as it has it there
        let (name, args) = match args["projectId"].as_str().and_then(split_peer) {
            Some((peer, project)) => {
                let mut inner = args.clone();
                inner["projectId"] = json!(project);
                (String::from("peer_request"), json!({ "peer": peer, "cmd": name, "args": inner }))
            }
            None => (name, args),
        };
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Some(incoming) = then(result)
                && let Ok(mut inbox) = inbox.lock()
            {
                inbox.push(incoming);
            }
            in_flight.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            wake();
        });
    }

    /// A command whose answer doesn't matter, even when it fails: telling a terminal its size, or answering what its
    /// program asked, as the web terminal does (`.catch(() => {})`). A run that ended meanwhile refuses both.
    fn quiet(&self, name: &str, args: Value) {
        self.call(name, args, |_| None);
    }

    /// A command whose answer only matters when it fails.
    fn act(&self, name: &str, args: Value) {
        self.call(name, args, |result| result.err().map(Incoming::Failed));
    }

    /// Reads what the list includes and whether one pane shows at a time, as kept, once: before the panel is first
    /// drawn, or before a script shown turns on the kind that lists it, whichever comes first.
    fn read_kept(&mut self) {
        if self.kept_read {
            return;
        }
        self.kept_read = true;
        self.shown = read_shown(&taskproxy::shell_view::app_value(&self.app, FILTER_KEY));
        self.single = taskproxy::shell_view::app_value(&self.app, SINGLE_KEY) == json!(true);
    }

    /// Asks for the runs and the open project's scripts, the first time the panel is shown.
    pub fn start(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        self.heard_while_asking = Some(Vec::new());
        self.call("get_runs", json!({}), |result| match result {
            Ok(Value::Array(runs)) => Some(Incoming::Runs(runs)),
            Ok(_) => Some(Incoming::RunsUnread(None)),
            Err(err) => Some(Incoming::RunsUnread(Some(err))),
        });
        self.refresh_scripts();
    }

    fn refresh_scripts(&self) {
        self.call("get_scripts", json!({}), |result| match result {
            Ok(Value::Array(scripts)) => Some(Incoming::Scripts(
                scripts
                    .iter()
                    .filter_map(|script| script.as_str().map(String::from))
                    .collect(),
            )),
            _ => Some(Incoming::Scripts(Vec::new())),
        });
    }

    /// Shows a terminal, reading the output it has kept.
    pub fn select(&mut self, key: Key) {
        self.selected = Some(key.clone());
        self.view.selection = None;
        let run = self
            .runs
            .iter()
            .find(|run| run.key() == key)
            .map(|run| (run.run, run.cleared))
            .unwrap_or_default();
        let (cols, rows) = self
            .screens
            .get(&key)
            .map(|screen| (screen.emulator.cols, screen.emulator.rows))
            .unwrap_or(START_SIZE);
        // (The others' screens go: one is read again when it's chosen. One that may wait for an answer stays)
        let runs = &self.runs;
        self.screens.retain(|other, _| runs.iter().any(|run| run.key() == *other && run.running && run.interactive));
        self.screens.insert(key.clone(), Screen::new(cols, rows, run.0, run.1));
        self.watch();
        self.load_output(&key);
    }

    /// Has the listener take the output of the terminals with a screen, and no other's.
    fn watch(&self) {
        if let Ok(mut watched) = self.watched.lock() {
            *watched = self.screens.keys().cloned().collect();
        }
    }

    fn load_output(&self, key: &Key) {
        let key = key.clone();
        let args = json!({ "terminalId": key.1, "projectId": key.0 });
        self.call("get_run_output", args, move |result| match result {
            Ok(output) => Some(Incoming::Output {
                key,
                output: Some(output).filter(|output| !output.is_null()),
            }),
            Err(err) => Some(Incoming::Failed(err)),
        });
    }

    /// Takes in what arrived since the last frame.
    pub fn take_incoming(&mut self) {
        let incoming = self
            .inbox
            .lock()
            .map(|mut inbox| std::mem::take(&mut *inbox))
            .unwrap_or_default();
        for item in incoming {
            self.receive(item);
        }
    }

    fn receive(&mut self, item: Incoming) {
        match item {
            Incoming::RunsUnread(err) => {
                self.heard_while_asking = None;
                if let Some(err) = err {
                    self.receive(Incoming::Failed(err));
                }
            }
            Incoming::Runs(list) => {
                self.runs = list.iter().filter_map(Run::from_value).collect();
                // The changes heard meanwhile were shown as they came, screens included: only the list, read before
                // them, takes each run's last one (2026-12-09: each was heard again, and an older run heard again
                // started its screen over, then the newer one did, erasing the output already shown).
                let mut last: Vec<(Key, Option<Value>)> = Vec::new();
                for (key, run) in self.heard_while_asking.take().unwrap_or_default() {
                    last.retain(|(heard, _)| *heard != key);
                    last.push((key, run));
                }
                for (key, run) in last {
                    self.runs.retain(|known| known.key() != key);
                    self.runs.extend(run.as_ref().and_then(Run::from_value));
                }
                self.sort();
            }
            Incoming::Changed { key, run } => {
                if let Some(heard) = &mut self.heard_while_asking {
                    heard.push((key.clone(), run.clone()));
                }
                self.runs.retain(|known| known.key() != key);
                match run.as_ref().and_then(Run::from_value) {
                    Some(run) => {
                        // (A script that ended may have installed PowerShell: what would run one is looked for again)
                        if !run.running {
                            self.would_run.asked = None;
                        }
                        // A new run, or its output cleared, starts its screen again.
                        if let Some(screen) = self.screens.get_mut(&key)
                            && (screen.run != run.run || screen.cleared != run.cleared)
                        {
                            screen.emulator =
                                Emulator::new(screen.emulator.cols, screen.emulator.rows);
                            (screen.run, screen.cleared, screen.seq) = (run.run, run.cleared, 0);
                            screen.drop_held();
                        }
                        let show =
                            self.pending_select.as_ref().is_some_and(|(project, id)| *id == key.1 && project.as_ref().is_none_or(|p| *p == key.0)) && run.running;
                        self.runs.push(run);
                        self.sort();
                        if show {
                            self.pending_select = None;
                            self.follow(key);
                        }
                    }
                    None => {
                        self.screens.remove(&key);
                        self.watch();
                        if self.selected.as_ref() == Some(&key) {
                            self.selected = None;
                        }
                        // A run on another computer gone from there is followed no more (one started again is
                        // followed afresh, through `follow_remote`)
                        if let Some((peer, project)) = split_peer(&key.0)
                            && let Ok(mut followed) = self.followed.lock()
                        {
                            followed.remove(&(peer.to_string(), project.to_string(), key.1.clone()));
                        }
                    }
                }
            }
            Incoming::Data {
                key,
                run,
                seq,
                data,
            } => {
                let interactive = self
                    .runs
                    .iter()
                    .any(|known| known.key() == key && known.running && known.interactive);
                let Some(screen) = self.screens.get_mut(&key) else {
                    return;
                };
                if run != screen.run || seq <= screen.seq {
                    return;
                }
                // (Held while the output kept so far is read: shown after it, unless it already has it)
                if screen.loading {
                    if screen.held_bytes + data.len() <= HELD_MOST {
                        screen.held_bytes += data.len();
                        screen.held.push((run, seq, data));
                    } else {
                        screen.held_over = true;
                    }
                    return;
                }
                // A batch missed, as when the window was busy: read what is kept again.
                if screen.seq > 0 && seq != screen.seq + 1 {
                    screen.loading = true;
                    self.load_output(&key);
                    return;
                }
                screen.seq = seq;
                let replies = screen.emulator.feed(&data);
                if interactive {
                    self.answer(&key, replies);
                }
            }
            Incoming::Output { key, output } => {
                let Some(screen) = self.screens.get_mut(&key) else {
                    return;
                };
                // (An answer for a run older than the one the screen shows, asked before that run started, is read
                // again: taken, it set the screen back to the old run, and every batch of the new one was dropped,
                // 2026-12-09)
                if let Some(run) = output.as_ref().and_then(|o| o["run"].as_u64())
                    && run < screen.run
                {
                    self.load_output(&key);
                    return;
                }
                screen.loading = false;
                if let Some(output) = output {
                    screen.emulator = Emulator::new(screen.emulator.cols, screen.emulator.rows);
                    screen.run = output["run"].as_u64().unwrap_or(screen.run);
                    screen.seq = output["seq"].as_u64().unwrap_or(0);
                    // Replayed: what it asked was answered when it first came.
                    screen
                        .emulator
                        .feed(output["data"].as_str().unwrap_or_default());
                }
                // The batches held meanwhile that came after what was read, in order; a gap among them, or more
                // than could be held, reads the output again
                let (mut held, over) = (std::mem::take(&mut screen.held), screen.held_over);
                screen.drop_held();
                held.retain(|(run, seq, _)| *run == screen.run && *seq > screen.seq);
                held.sort_by_key(|(_, seq, _)| *seq);
                held.dedup_by_key(|(_, seq, _)| *seq);
                let mut replies = Vec::new();
                let mut again = over;
                for (_, seq, data) in held {
                    if screen.seq > 0 && seq != screen.seq + 1 {
                        again = true;
                        break;
                    }
                    screen.seq = seq;
                    replies.extend(screen.emulator.feed(&data));
                }
                if again {
                    screen.loading = true;
                    self.load_output(&key);
                    return;
                }
                let interactive = self.runs.iter().any(|known| known.key() == key && known.running && known.interactive);
                if interactive {
                    self.answer(&key, replies);
                }
            }
            Incoming::Scripts(scripts) => self.scripts = scripts,
            Incoming::WouldRun(name) => {
                self.would_run.asking = false;
                self.would_run.name = name;
            }
            Incoming::RemoteStarted(run) => {
                self.runner.note = Some((format!("Script started on {}.", run.name), fabric_ui::Variant::Success));
                self.follow_remote(&run);
            }
            Incoming::ScriptText { key, text } => {
                if self.runner.key.as_ref() == Some(&key) {
                    match text {
                        Ok(text) => {
                            self.runner_saves.read(&taskproxy::services::whole_files::hash_of(text.as_bytes()));
                            self.runner.text = text.clone();
                            self.runner.saved = Some(text);
                        }
                        // (Not read: shown read-only with why, never as an empty script Save would write over the
                        // file, 2026-12-09)
                        Err(err) => {
                            self.runner.saved = None;
                            self.runner.read_only = true;
                            self.runner.unread = Some(format!("{} couldn't be read: {err}", key.1));
                        }
                    }
                }
            }
            Incoming::RunnerSaved { key, text, note, hash } => {
                if self.runner.key.as_ref() == Some(&key) {
                    self.runner.saved = Some(text);
                    if let crate::save_conflict::Answered::Saved(Some((next, base, force))) = self.runner_saves.answered(Ok(hash)) {
                        self.send_runner_save(key, next, base, force);
                    }
                }
                if let Some(note) = note {
                    self.runner.note = Some((note, fabric_ui::Variant::Success));
                }
            }
            Incoming::RunnerSaveFailed { key, err } => {
                if self.runner.key.as_ref() != Some(&key) {
                    self.runner.note = Some((err, fabric_ui::Variant::Error));
                } else if let crate::save_conflict::Answered::Failed(err) = self.runner_saves.answered(Err(err)) {
                    self.runner.note = Some((err, fabric_ui::Variant::Error));
                } else {
                    // (Refused as the file changed: said by its alert, with Reload and Save Anyway)
                    self.runner.note = None;
                }
            }
            Incoming::Note(note, variant) => self.runner.note = Some((note, variant)),
            Incoming::SavedAs(path, hash) => {
                if let Some(key) = self.runner.key.as_mut() {
                    key.1 = path.clone();
                }
                self.runner_saves.reset();
                self.runner_saves.read(&hash);
                self.runner.saved = Some(self.runner.text.clone());
                self.runner.note = Some((format!("Saved {path}."), fabric_ui::Variant::Success));
                self.refresh_scripts();
            }
            Incoming::Failed(err) => self.problem = Some(err),
            Incoming::NeedsTrust(request) => self.ask_trust = Some(request),
            Incoming::Protected(request, env) => self.confirm.pending = Some((request, env)),
            Incoming::AiModels(result) => self.ai_models_read(result),
            Incoming::Written { id, result } => self.written(id, result),
            Incoming::AiTrusted(asked) => self.write_with_ai(&asked),
        }
    }

    /// Sends a terminal's program the answers to what its live output asked.
    fn answer(&self, key: &Key, replies: Vec<String>) {
        for reply in replies {
            self.quiet("write_terminal_input", json!({ "terminalId": key.1, "projectId": key.0, "data": reply }));
        }
    }

    /// The running first, then the newest.
    fn sort(&mut self) {
        self.runs.sort_by(|a, b| {
            b.running
                .cmp(&a.running)
                .then(b.started_at.cmp(&a.started_at))
        });
    }

    fn selected_run(&self) -> Option<&Run> {
        let key = self.selected.as_ref()?;
        self.runs.iter().find(|run| run.key() == *key)
    }

    /// Shows the terminal `id` in `project` (the open one when None), as the page asks when a script starts there.
    pub fn show(&mut self, id: Option<&str>, project: Option<&str>) {
        let Some(id) = id else { return };
        // (No project named: the open project's, where the screens that don't name one run their scripts, not an
        // older run of the same name in another project)
        let open = Some(self.open_id()).filter(|open| !open.is_empty());
        let project = project.map(String::from).or(open);
        let found = self.runs.iter().find(|run| run.id == id && project.as_ref().is_none_or(|p| run.project_id == *p)).map(Run::key);
        match found {
            Some(key) => self.follow(key),
            None => self.pending_select = Some((project, id.to_string())),
        }
    }

    /// Shows `key`'s terminal and script, turning on the kind of script that lists it when none on does, as the web
    /// one does when a script starts: Running (All Running for another project's), Page for a page script that ended,
    /// else Saved.
    fn follow(&mut self, key: Key) {
        let open = self.open_id();
        let run = self.runs.iter().find(|r| r.key() == key).cloned();
        let listed = choices(&self.runs, &self.scripts, &self.shown, &open, None).iter().any(|c| c.key == key);
        if !listed {
            let filter = match &run {
                _ if key.1 == "live" && key.0 == open => "Live",
                Some(run) if run.running && key.0 == open => "Running",
                Some(run) if run.running => "All Running",
                Some(run) if run.is_page_script => "Page",
                _ if key.0 == open => "Saved",
                _ => "Finished",
            };
            self.include(filter);
        }
        self.load_runner(Some(key.clone()));
        if self.selected.as_ref() != Some(&key) {
            self.select(key);
        }
    }

    /// The open project's id, as runs name their project.
    fn open_id(&self) -> String {
        taskproxy::shell_view::open_project(&self.app).map(|p| p.id).unwrap_or_default()
    }

    /// Saves one of Terminals's choices where the web one keeps it.
    fn keep(&self, key: &str, value: Value) {
        self.quiet("patch_app_data", json!({ "patch": { "set": { key: value } }, "screen": "native-terminals" }));
    }

    /// Shows `key`'s terminal and its script beside it (nothing for None), unless the script shown has changes not
    /// saved, which asks first.
    pub fn show_script(&mut self, key: Option<Key>) {
        if self.runner.key == key {
            return;
        }
        if self.runner.changed() && !self.runner.read_only && self.runner.key.as_ref().is_some_and(|k| k.1 != "live") {
            self.asking = Some(key);
            return;
        }
        self.load_runner(key);
    }

    /// Puts `key`'s script in the runner: the Live Command, a saved script read from its file, or a run's script
    /// shown only (a page script, or another project's).
    fn load_runner(&mut self, key: Option<Key>) {
        let open = self.open_id();
        let run = key.as_ref().and_then(|k| self.runs.iter().find(|r| r.key() == *k)).cloned();
        let values = self.runner.values.clone();
        let full_path = self.runner.full_path;
        self.runner = Runner { key: key.clone(), values, full_path, ..Runner::default() };
        self.runner_saves.reset();
        let Some(key) = key else {
            self.selected = None;
            return;
        };
        if self.selected.as_ref() != Some(&key) {
            self.select(key.clone());
        }
        if key.1 == "live" {
            self.runner.text = self.live.clone();
        } else if key.0 != open || run.as_ref().is_some_and(Run::has_no_file) {
            self.runner.read_only = true;
            self.runner.text = run.map(|r| r.script).unwrap_or_default();
        } else {
            let k = key.clone();
            self.call("get_project_file", json!({ "filePath": key.1 }), move |result| {
                Some(Incoming::ScriptText { key: k, text: result.and_then(|v| v.as_str().map(String::from).ok_or_else(|| String::from("it isn't text"))) })
            });
        }
    }

    /// The runner's script's parameters' arguments.
    fn runner_args(&self) -> Vec<String> {
        crate::script::args(&crate::script::params(&self.runner.text), &self.runner.values)
    }

    /// Whether one of the app's switches is on (`app-script-queue`, `app-script-separate-window`), as the web runner
    /// reads them: true, or "true".
    fn setting(&self, key: &str) -> bool {
        switch_on(&self.app, key)
    }

    /// Sets one of the app's switches, for every screen (`patch_app_data`).
    fn set_setting(&self, key: &str, on: bool) {
        let args = json!({ "patch": { "set": { key: on } }, "screen": "native-terminals" });
        let app = self.app.clone();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            if let Ok(args) = Args::new(args) {
                let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await;
            }
        });
    }

    /// What running the runner's script sends: its terminal, text and arguments, in a separate window or the queue
    /// as the app's settings say.
    pub fn run_request(&self) -> RunRequest {
        let text = self.runner.text.clone();
        let id = self.runner.key.as_ref().map(|k| k.1.clone()).unwrap_or_default();
        let (cols, rows) = (self.grid.cols.max(START_SIZE.0), self.grid.rows.max(START_SIZE.1));
        let run = json!({
            "terminalId": id, "scriptContent": text, "args": self.runner_args(),
            "inSeparateWindow": self.setting("app-script-separate-window"), "queue": self.setting("app-script-queue"),
            "cols": cols, "rows": rows,
        });
        // (What's saved first, if anything, is added by `run_runner`)
        RunRequest { run, save: None, on: None }
    }

    /// Runs the runner's script: a saved script is saved first, since what runs is its file.
    pub fn run_runner(&mut self) {
        let text = self.runner.text.clone();
        if text.trim().is_empty() || self.runner.read_only {
            self.runner.note = Some((String::from("Script is empty."), fabric_ui::Variant::Warning));
            return;
        }
        if self.runner.key.as_ref().is_some_and(|k| k.1 == "live") {
            self.live = text.clone();
        }
        let request = self.run_request();
        // On another computer, its own copy of the file runs: what's typed here isn't sent
        if let Some(target) = self.runner.is_file().then(|| self.run_on.target()).flatten() {
            if self.runner.changed() {
                self.runner.note = Some((format!("Save the script first: {} runs its own copy of {}.", target.name, target.project_name), fabric_ui::Variant::Warning));
                return;
            }
            self.runner.note = None;
            let path = self.runner.key.as_ref().map(|k| k.1.clone()).unwrap_or_default();
            self.start_there(RunRequest { run: json!({ "terminalId": path, "args": self.runner_args() }), save: None, on: Some(target) });
            return;
        }
        let mut request = request;
        // A saved script changed here is saved first, against its file as read (unchanged, its file runs as it is)
        if self.runner.is_file() && self.runner.changed() {
            let Some(key) = self.runner.key.clone() else { return };
            match self.runner_saves.save(text) {
                Some((text, base, _)) => request.save = Some((key, text, base)),
                None => {
                    self.runner.note = Some((String::from("The script is still saving: run it once it's saved."), fabric_ui::Variant::Info));
                    return;
                }
            }
        }
        self.runner.note = None;
        self.start_run(request, None);
    }

    /// Starts `request` on the other computer it names, from that computer's own copy of the file. That computer
    /// refuses one in a protected environment of its own until it's confirmed, so it's asked here, naming the
    /// environment and the computer, and sent again confirmed after Yes (2026-12-10: refused there, it could never be
    /// confirmed).
    fn start_there(&self, request: RunRequest) {
        let Some(target) = request.on.clone() else { return };
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        let path = request.run["terminalId"].as_str().unwrap_or_default().to_string();
        let args: Vec<String> = request.run["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect();
        let confirmed = request.run["confirmed"] == true;
        taskproxy::app::spawn(async move {
            let item = match crate::run_on::run_script(&app, &target, &path, args, confirmed).await {
                Ok(run) => Incoming::RemoteStarted(run),
                Err(err) => match crate::run_on::refused_there(&err, &target).filter(|_| !confirmed) {
                    Some(env) => Incoming::Protected(request, env),
                    None => Incoming::Note(err, fabric_ui::Variant::Warning),
                },
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(item);
            }
            wake();
        });
    }

    /// The protected environment's question while a run waits for it; Yes sends it again confirmed, where it was to run.
    fn confirm_ui(&mut self, ui: &mut Ui) {
        if let Some(mut request) = self.confirm.ui(ui, "run this script") {
            request.run["confirmed"] = Value::Bool(true);
            if request.on.is_some() {
                self.start_there(request);
            } else {
                self.start_run(request, None);
            }
        }
    }

    /// Starts `request`, trusting the project at the path `trusted` first, when given. A run the
    /// services refuse until the project is trusted asks first, as the web runner does.
    fn start_run(&self, request: RunRequest, trusted: Option<String>) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        let in_flight = self.in_flight.clone();
        in_flight.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let ask = |name: &'static str, args: Value| {
                let app = app.clone();
                async move { taskproxy::commands::from_window(&app, WINDOW, name, Args::new(args)?).await }
            };
            let separate = request.run["inSeparateWindow"].as_bool().unwrap_or(false);
            let asked_trust = trusted.is_some();
            let mut request = request;
            // The script's file saved first (against the file as read): saved or not, the runner hears it
            if let Some((key, text, base)) = request.save.take() {
                let saved = ask("save_project_file", json!({ "filePath": key.1, "contents": text, "base": base })).await;
                let heard = match saved {
                    Ok(answer) => Incoming::RunnerSaved { key, text, note: None, hash: answer["hash"].as_str().unwrap_or_default().to_string() },
                    Err(err) => Incoming::RunnerSaveFailed { key, err },
                };
                let failed = matches!(heard, Incoming::RunnerSaveFailed { .. });
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(heard);
                }
                if failed {
                    in_flight.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    wake();
                    return;
                }
            }
            let said = async {
                // (Added by the services to the trusted projects as they are then: the list as this screen saw it
                // dropped a project trusted meanwhile, 2026-12-09)
                if let Some(path) = trusted {
                    ask("trust_project", json!({ "path": path, "screen": "native-terminals" })).await?;
                }
                let started = ask("run_script", request.run.clone()).await?;
                Ok::<_, String>(if started["result"].as_str() == Some("Queued") {
                    Incoming::Note(String::from("Script added to queue."), fabric_ui::Variant::Info)
                } else if separate {
                    Incoming::Note(String::from("Script launched in separate window."), fabric_ui::Variant::Success)
                } else {
                    Incoming::Note(String::from("Script started in Terminals."), fabric_ui::Variant::Success)
                })
            }
            .await;
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(match said {
                    Ok(note) => note,
                    Err(err) if !asked_trust && err.contains("before running its scripts") => Incoming::NeedsTrust(request),
                    Err(err) if err.starts_with(taskproxy::shell_view::PROTECTED) => {
                        let env = taskproxy::shell_view::protected_environment(&app).unwrap_or_default();
                        Incoming::Protected(request, env)
                    }
                    Err(err) => Incoming::Note(err, fabric_ui::Variant::Warning),
                });
            }
            in_flight.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            wake();
        });
    }

    /// Trusts the open project to run its scripts, then runs the script that waited for it.
    pub fn trust_and_run(&mut self) {
        let Some(request) = self.ask_trust.take() else { return };
        let path = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        self.start_run(request, Some(path));
    }

    /// Saves the runner's saved script, or asks for a name for one that has no file.
    pub fn save_runner(&mut self) {
        if !self.runner.is_file() {
            self.runner.save_as = Some(String::new());
            return;
        }
        let Some(key) = self.runner.key.clone() else { return };
        // (Saved only once the save answers: set before, a save that failed left the edits looking saved, and choosing
        // another script dropped them without asking, 2026-12-09)
        if let Some((text, base, force)) = self.runner_saves.save(self.runner.text.clone()) {
            self.send_runner_save(key, text, base, force);
        }
    }

    /// Sends a save of the runner's script's file against the file as read (`base`), or over it (`force`).
    fn send_runner_save(&self, key: Key, text: String, base: String, force: bool) {
        let path = key.1.clone();
        self.call("save_project_file", json!({ "filePath": path, "contents": text, "base": base, "force": force }), move |result| {
            Some(match result {
                Ok(answer) => {
                    let note = answer["note"].as_str().unwrap_or("Saved.").to_string();
                    Incoming::RunnerSaved { key, text, note: Some(note), hash: answer["hash"].as_str().unwrap_or_default().to_string() }
                }
                Err(err) => Incoming::RunnerSaveFailed { key, err },
            })
        });
    }

    /// The alert of a save refused as the script's file changed since it was read, by Save: Reload (asked first: the
    /// changes here are lost) reads the file again; Save Anyway writes the script as it is now over it.
    fn runner_conflict_ui(&mut self, ui: &mut Ui) {
        let Some(key) = self.runner.key.clone() else { return };
        match self.runner_saves.ui(ui, &key.1) {
            Some(crate::save_conflict::Choice::Reload) => self.load_runner(Some(key)),
            Some(crate::save_conflict::Choice::SaveAnyway) => {
                if let Some((text, base, force)) = self.runner_saves.save_anyway_with(self.runner.text.clone()) {
                    self.send_runner_save(key, text, base, force);
                }
            }
            None => {}
        }
    }

    /// Saves the runner's script as `.taskproxy/scripts/{name}.ps1`, unless one is there by that name.
    pub fn save_as(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            self.runner.note = Some((String::from("Script name cannot be empty."), fabric_ui::Variant::Warning));
            return;
        }
        let path = format!(".taskproxy/scripts/{name}.ps1");
        if self.scripts.contains(&path) {
            self.runner.note = Some((String::from("A script with that name already exists."), fabric_ui::Variant::Warning));
            return;
        }
        self.runner.save_as = None;
        let saved = path.clone();
        // (A new file: never over one made meanwhile)
        let args = json!({ "filePath": path, "contents": self.runner.text, "base": taskproxy::services::whole_files::NO_FILE });
        self.call("save_project_file", args, move |result| {
            Some(match result {
                Ok(answer) => Incoming::SavedAs(saved, answer["hash"].as_str().unwrap_or_default().to_string()),
                Err(err) => Incoming::Note(err, fabric_ui::Variant::Error),
            })
        });
    }

    /// Puts the runner's script back as it's saved (empties one with no file).
    pub fn reset_runner(&mut self) {
        if self.runner.is_file() {
            if let Some(saved) = self.runner.saved.clone() {
                self.runner.text = saved;
            }
        } else {
            self.runner.text.clear();
        }
        self.runner.note = None;
    }

    /// The Terminals, filling `ui`'s region, as the web one is: its name with View and Show scripts at the
    /// right, the Script list with Kill All and Remove, then the script and its terminal side by side, or one at a
    /// time with a strip at the side to show the other when there isn't room for both (or View asks for one).
    pub fn ui(&mut self, ui: &mut Ui, now_ms: u64) {
        self.read_kept();
        self.start();
        self.take_incoming();
        let open = self.open_id();
        // Another project opened: what went wrong there, and a run of its waiting on a question, stay with it
        // (2026-12-20: alerts stayed with the screen, not the project they were for)
        if open != self.problem_for {
            self.problem_for = open.clone();
            (self.problem, self.ask_trust) = (None, None);
            self.confirm = crate::protect::Confirm::default();
        }
        self.header_ui(ui);
        if let Some(problem) = self.problem.clone()
            && crate::widgets::alert(ui, &problem, "danger", true)
        {
            self.problem = None;
        }
        // What the list offers, and which shows: the one shown when it's listed, or the first
        let list = choices(&self.runs, &self.scripts, &self.shown, &open, self.runner.key.as_ref());
        let target = if let Some(key) = self.runner.key.clone().filter(|k| list.iter().any(|c| c.key == *k)) {
            Some(key)
        } else {
            list.first().map(|c| c.key.clone())
        };
        if self.asking.is_none() && target != self.runner.key {
            self.show_script(target);
        }
        self.discard_ui(ui, &list);
        self.trust_ui(ui);
        self.confirm_ui(ui);
        self.script_row_ui(ui, &list, &open);
        let screen = std::cell::RefCell::new(self);
        let options = fabric_ui::widgets::SplitOptions::horizontal("Script and terminal", 320.0).min(SPLIT_MIN, SPLIT_MIN);
        let single = screen.borrow().single;
        ui.split_collapsing(
            "term-split",
            options,
            ("Script", "Terminal"),
            single,
            |ui| {
                // (Padded from the bar between, as the web panes are)
                let whole = ui.max_rect();
                let inner = fabric_ui::Rect::from_min_max(whole.min, fabric_ui::vec2((whole.max.x - PADDING).max(whole.min.x), whole.max.y));
                let mut pane = ui.child_ui(inner, fabric_ui::Direction::Vertical);
                screen.borrow_mut().runner_ui(&mut pane)
            },
            |ui| {
                let whole = ui.max_rect();
                let inner = fabric_ui::Rect::from_min_max(fabric_ui::vec2((whole.min.x + PADDING).min(whole.max.x), whole.min.y), whole.max);
                let mut pane = ui.child_ui(inner, fabric_ui::Direction::Vertical);
                screen.borrow_mut().terminal_pane_ui(&mut pane, now_ms)
            },
        );
    }

    /// "Terminals", and at the row's right View and the Show scripts switch, as the web drawer's header has
    /// them; under the name when there isn't room beside it.
    fn header_ui(&mut self, ui: &mut Ui) {
        let t = ui.theme().clone();
        let spacing = t.item_spacing.x;
        let heading_w = ui.layout_heading("Terminals").size.x + spacing * 2.0;
        let view_w = toggle_icon_w(ui, "View");
        let switch_w = small(ui, |ui| FILTERS.iter().map(|o| button_w(ui, o)).sum::<f32>());
        let group_w = view_w + spacing + switch_w;
        let room = ui.available_width();
        if room >= heading_w + group_w {
            ui.horizontal(|ui| {
                ui.heading("Terminals");
                ui.add_space((ui.available_width() - group_w - 1.0).max(0.0));
                self.view_and_filter_ui(ui);
            });
        } else {
            // (Under the name, and the switch under View when it can't be beside it, wrapping only when it can't fit)
            ui.heading("Terminals");
            if room >= group_w {
                ui.horizontal(|ui| self.view_and_filter_ui(ui));
            } else {
                self.view_ui(ui);
                self.filter_ui(ui);
            }
        }
    }

    /// View (the script and terminal side by side, or one at a time) and the Show scripts switch.
    fn view_and_filter_ui(&mut self, ui: &mut Ui) {
        self.view_ui(ui);
        self.filter_ui(ui);
    }

    /// View: the script and terminal side by side, or one at a time.
    fn view_ui(&mut self, ui: &mut Ui) {
        let tip = if self.single {
            "Showing the script or the terminal, one at a time. Click to show them side by side."
        } else {
            "Showing the script and the terminal side by side. Click to show one at a time."
        };
        let icon = if self.single { "square" } else { "table-columns" };
        if toggle_icon(ui, "View", icon, None, Some(tip)).clicked() {
            self.single = !self.single;
            self.keep(SINGLE_KEY, Value::Bool(self.single));
        }
    }

    /// What the Script list includes: a switch for each kind, in small text, one row, wrapping only where it can't
    /// fit. Running and All Running are never on together.
    fn filter_ui(&mut self, ui: &mut Ui) {
        let before = self.shown;
        let mut flags = self.shown;
        let r = small(ui, |ui| ui.segmented_flags(&mut flags, &FILTERS));
        ui.tooltip(&r, "What the Script list includes. Live: the live terminal. Saved: the scripts saved in this project. Page: the scripts run from this project's pages. Running: what is running in this project. All Running: what is running in every project. Finished: the runs that have ended, in every project.");
        if let Some(at) = (0..FILTERS.len()).find(|&at| flags[at] != before[at]) {
            set_shown(&mut self.shown, at, flags[at]);
            self.keep(FILTER_KEY, shown_value(&self.shown));
        }
    }

    /// Turns kind `filter` (one of `FILTERS`) on in the Script list, and keeps it.
    fn include(&mut self, filter: &str) {
        let Some(at) = FILTERS.iter().position(|f| *f == filter) else { return };
        // (Onto the kinds kept, read first, or reading them later would turn this one off again)
        self.read_kept();
        if !self.shown[at] {
            set_shown(&mut self.shown, at, true);
            self.keep(FILTER_KEY, shown_value(&self.shown));
        }
    }

    /// The Script list (its runs' tiles), Kill All, Remove, and Remove Finished Page Scripts, the list taking the
    /// room the buttons leave, at least 15em, as the web row does.
    fn script_row_ui(&mut self, ui: &mut Ui, list: &[Choice], open: &str) {
        let current = self.selected_run().cloned();
        let mut names: Vec<&str> = list.iter().map(|c| c.display.as_str()).collect();
        let mut icons: Vec<&str> = Vec::new();
        let none = list.is_empty();
        if none {
            names = vec!["None"];
            icons = vec!["xmark"];
        }
        let titles: Vec<&str> = list.iter().map(|c| c.title.as_str()).collect();
        let mut at = list.iter().position(|c| Some(&c.key) == self.runner.key.as_ref()).unwrap_or(0);
        let spacing = ui.theme().item_spacing.x;
        let label_w = ui.layout_text("Script", ui.theme().text_size, None).size.x + spacing;
        let least = label_w + ui.theme().text_size * 10.0;
        let room = ui.available_width();
        // It removes the open project's page scripts, so it's hidden while another project's script shows
        let finished = current.as_ref().is_none_or(|r| r.project_id == open)
            && self.runs.iter().any(|r| r.project_id == open && r.is_page_script && !r.running);
        let remove = current.as_ref().is_some_and(|r| r.is_page_script);
        let mut buttons_w = button_w(ui, "Kill All") + spacing;
        if remove {
            buttons_w += button_w(ui, "Remove") + spacing;
        }
        // (Remove Finished Page Scripts on the row too when it fits, else on the next)
        let finished_w = button_w(ui, "Remove Finished Page Scripts") + spacing;
        if finished && room >= least + buttons_w + finished_w {
            buttons_w += finished_w;
        }
        // The list takes the room the buttons leave, or the whole row with the buttons under it
        let beside = room >= least + buttons_w;
        let select_w = if beside { room - buttons_w - 1.0 } else { room };
        let look = fabric_ui::TileSelect { titles: (!none).then_some(titles.as_slice()), ..Default::default() };
        let mut picked = fabric_ui::Response::default();
        let mut select = |ui: &mut Ui| {
            ui.horizontal(|ui| {
                ui.label("Script");
                let field_w = (select_w - label_w).max(0.0);
                let r = ui.vertical_sized(field_w, |ui| ui.add_enabled(!none, |ui| crate::widgets::select_with(ui, "", &mut at, &names, &icons, look)));
                ui.access(&r, fabric_ui::Role::ComboBox, "Script");
                picked = r;
            });
        };
        if !beside {
            ui.vertical_sized(select_w, &mut select);
        }
        ui.horizontal_wrapped(|ui| {
            if beside {
                ui.vertical_sized(select_w, &mut select);
            }
            let any_running = self.runs.iter().any(|r| r.running && r.project_id == open);
            // (Never the row's most prominent button, and asking first)
            let kill = ui.add_enabled(any_running, |ui| crate::widgets::button(ui, "Kill All", ""));
            ui.tooltip(&kill, if any_running { "End every running script now" } else { "No scripts are running in this project" });
            if kill.clicked() {
                self.confirm_kill = true;
            }
            if let Some(run) = current.as_ref().filter(|r| r.is_page_script) {
                let r = ui.add_enabled(!run.running, |ui| crate::widgets::button(ui, "Remove", "secondary"));
                ui.tooltip(&r, "Remove this finished page script from the list");
                if r.clicked() {
                    self.act("remove_run", json!({ "terminalId": run.id, "projectId": run.project_id }));
                }
            }
            if finished && crate::widgets::button(ui, "Remove Finished Page Scripts", "secondary").clicked() {
                self.act("remove_finished_page_scripts", json!({}));
            }
        });
        if picked.changed()
            && !none
            && let Some(choice) = list.get(at)
        {
            self.show_script(Some(choice.key.clone()));
        }
        if self.confirm_kill {
            let mut open = true;
            let answer = ui.confirm_dialog(&mut open, "Kill All Scripts", &self.kill_question(), "Kill All", "Cancel");
            if answer == Some(true) {
                self.act("kill_all_scripts", json!({}));
            }
            if answer.is_some() || !open {
                self.confirm_kill = false;
            }
        }
    }

    /// What Kill All asks: the scripts it ends, by name.
    fn kill_question(&self) -> String {
        let open = self.open_id();
        let running: Vec<&str> = self.runs.iter().filter(|r| r.running && r.project_id == open).map(|r| r.name.as_str()).collect();
        let project = crate::trust::project_name(&self.app);
        match running.len() {
            0 => format!("End every script running in {project} now? None is running."),
            1 => format!("End {}, running in {project}, now? Its output stays.", running[0]),
            n => format!("End the {n} scripts running in {project} now? They are {}. Their output stays.", running.join(", ")),
        }
    }

    /// Asks whether to discard the script's unsaved changes before showing another, as the web runner's dialog does:
    /// Keep Editing keeps it shown (and the list goes back to it), Discard shows the other.
    fn discard_ui(&mut self, ui: &mut Ui, list: &[Choice]) {
        let Some(next) = self.asking.clone() else { return };
        let name = self.runner.key.as_ref().map(|k| k.1.clone()).unwrap_or_default();
        let mut open = true;
        let (mut keep, mut discard) = (false, false);
        ui.dialog(&mut open, "Discard Unsaved Changes?", |ui| {
            let text = if name.is_empty() { String::from("The script has changes that aren't saved. Discard them?") } else { format!("The script {name} has changes that aren't saved. Discard them?") };
            ui.wrapped_label(&text);
            let (cancel, chosen) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Keep Editing"), &[crate::widgets::Action::new("Discard", "primary")]);
            keep = cancel;
            discard = chosen[0].clicked();
        });
        if discard {
            self.asking = None;
            self.load_runner(next);
        } else if keep || !open {
            self.asking = None;
            // (The list goes back to the script kept)
            if let Some(key) = &self.runner.key
                && !list.iter().any(|c| c.key == *key)
            {
                self.include("Saved");
            }
        }
    }

    /// Asks to trust the project before running its script, as the web runner does.
    fn trust_ui(&mut self, ui: &mut Ui) {
        let Some(request) = self.ask_trust.clone() else { return };
        let path = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        let mut open = true;
        let mut run = false;
        ui.dialog(&mut open, "Run Script From This Project?", |ui| {
            ui.wrapped_label(&format!("This script comes from the files in {path} and can do anything your user account can do. Only continue if you trust this project."));
            ui.text_view(request.run["scriptContent"].as_str().unwrap_or_default(), "The script", fabric_ui::widgets::TextBoxOptions { rows: 10, most: 480.0, ..Default::default() });
            let (cancel, trust) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[crate::widgets::Action::new("Trust Project & Run", "primary")]);
            if cancel {
                self.ask_trust = None;
                self.runner.note = Some((String::from("Cancelled: the project isn't trusted to run its scripts."), fabric_ui::Variant::Warning));
            }
            run = trust[0].clicked();
        });
        if !open {
            self.ask_trust = None;
        }
        if run {
            self.trust_and_run();
        }
    }

    /// Save Script As: the new script's name, Cancel on the left and Save on the right, saying here why it can't.
    fn save_as_ui(&mut self, ui: &mut Ui) {
        let Some(mut name) = self.runner.save_as.clone() else { return };
        let mut open = true;
        let note = self.runner.note.clone();
        let ready = !name.trim().is_empty();
        let answer = crate::layout::DialogForm::new("Save Script As", &[crate::widgets::Action::icon("Save", "save", "primary").enabled(ready)])
            .width(480.0)
            .hint((!ready).then_some("Name the script to save it."))
            .alert(note.as_ref().map(|(text, variant)| (text.as_str(), variant_name(*variant))))
            .show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Script Name (without .ps1)", &mut name, "Such as build", false);
            });
        if answer.alert_closed {
            self.runner.note = None;
        }
        if answer.cancelled {
            self.runner.save_as = None;
            return;
        }
        self.runner.save_as = Some(name.clone());
        if answer.pressed == Some(0) {
            self.save_as(&name);
        }
    }

    /// The script beside the terminal, as the web script runner: "Script Content:" with Run, Reset, Save, Save As,
    /// Clear Params, Full Path and Write with AI (all hidden for a script only shown), its parameters, the command it
    /// runs as (with Copy), and its text.
    /// The runner's switches: Queue (a script run while another runs in the project waits its turn) and Separate
    /// Window (it runs in a terminal window of its own), as the web runner had them, kept with the app.
    fn switches_ui(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for (key, label, tip) in [
                ("app-script-queue", "Queue", "A script run while another runs in this project waits for it to end"),
                ("app-script-separate-window", "Separate Window", "Run scripts in a terminal window of their own"),
            ] {
                let mut on = self.setting(key);
                let r = ui.checkbox(&mut on, label);
                ui.tooltip(&r, tip);
                if r.changed() {
                    self.set_setting(key, on);
                }
            }
        });
    }

    fn runner_ui(&mut self, ui: &mut Ui) {
        self.save_as_ui(ui);
        if let Some(unread) = &self.runner.unread {
            crate::widgets::alert(ui, unread, "danger", false);
        } else if self.runner.read_only {
            let run = self.runner.key.as_ref().and_then(|key| self.runs.iter().find(|r| r.key() == *key));
            let note = match run {
                Some(run) if !run.is_page_script && run.has_no_file() => String::from("This is what ran. It has no script file of its own, so it can't be changed or run from here."),
                // (Another project's saved script was called a page's, 2026-12-28)
                Some(run) if !run.is_page_script => format!("This is {}'s script. Open that project to change it or run it.", run.project_name),
                _ => String::from("Page scripts run from their page, which fills in their variables. Values are masked here."),
            };
            ui.wrapped_label(&note);
        }
        let shell = self.runner_shell(ui);
        let (params, command) = self.runner_derived(&shell);
        let has_values = params.iter().any(|p| match self.runner.values.get(&p.name) {
            Some(Value::Bool(on)) => *on,
            Some(Value::String(v)) => !v.is_empty(),
            _ => false,
        });
        let changed = self.runner.changed();
        let editable = !self.runner.read_only;
        let is_file = self.runner.is_file();
        // A saved script can run on another computer that has the project too
        if is_file {
            self.run_on.ui(ui, "Run on");
        }
        if editable {
            self.switches_ui(ui);
        }
        ui.horizontal_wrapped(|ui| {
            bold_label(ui, "Script Content:");
            if !editable {
                return;
            }
            let has_text = !self.runner.text.trim().is_empty();
            // The script's own options first, then Reset, Save As and Save, and Run (the primary action) last
            if toggle_icon(ui, "Full Path", if self.runner.full_path { "toggle-on|fill" } else { "toggle-off" }, self.runner.full_path.then_some("primary"), None).clicked() {
                self.runner.full_path = !self.runner.full_path;
            }
            self.ai_button_ui(ui);
            let clear = ui.add_enabled(has_values, |ui| crate::widgets::button(ui, "Clear Params", ""));
            ui.tooltip(&clear, if has_values { "Clear every parameter's value" } else if params.is_empty() { "This script has no parameters" } else { "No parameter has a value to clear" });
            if clear.clicked() {
                for p in params.iter() {
                    self.runner.values.insert(p.name.clone(), if p.switch { Value::Bool(false) } else { Value::String(String::new()) });
                }
            }
            let reset = ui.add_enabled(changed, |ui| crate::widgets::button(ui, "Reset", ""));
            ui.tooltip(&reset, match (changed, is_file) {
                (true, true) => "Put the script back as it is saved",
                (true, false) => "Empty the script",
                (false, true) => "This script has no changes to reset",
                (false, false) => "The script is already empty",
            });
            if reset.clicked() {
                self.reset_runner();
            }
            if crate::widgets::button(ui, "Save As", "").clicked() {
                self.runner.note = None;
                self.runner.save_as = Some(String::new());
            }
            let save = ui.add_enabled(changed, |ui| crate::widgets::button(ui, "Save", "success"));
            ui.tooltip(&save, match (changed, is_file) {
                (true, true) => "Save the script",
                (true, false) => "Save the script as a new file",
                (false, true) => "This script has no changes to save",
                (false, false) => "Write a script to save",
            });
            if save.clicked() {
                self.save_runner();
            }
            let run = ui.add_enabled(has_text, |ui| crate::widgets::button(ui, "Run", "primary"));
            ui.tooltip(&run, if has_text { "Run the script" } else { "Write a script to run" });
            if run.clicked() {
                self.run_runner();
            }
        });
        if editable {
            self.ai_note_ui(ui);
        }
        if let Some((note, variant)) = self.runner.note.clone().filter(|_| self.runner.save_as.is_none())
            && crate::widgets::alert(ui, &note, variant_name(variant), true)
        {
            self.runner.note = None;
        }
        if editable {
            self.runner_conflict_ui(ui);
        }
        if editable && !params.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for param in params.iter() {
                    if param.switch {
                        let on = self.runner.values.get(&param.name).and_then(Value::as_bool).unwrap_or(false);
                        if toggle_icon(ui, &param.name, if on { "toggle-on|fill" } else { "toggle-off" }, on.then_some("primary"), None).clicked() {
                            self.runner.values.insert(param.name.clone(), Value::Bool(!on));
                        }
                    } else {
                        let mut value = self.runner.values.get(&param.name).and_then(Value::as_str).unwrap_or_default().to_string();
                        if ui.text_edit(&mut value, &param.name).changed() {
                            self.runner.values.insert(param.name.clone(), Value::String(value));
                        }
                    }
                }
            });
        }
        // The command it runs as, under a bar with Copy and what runs it (empty with no script shown). A script with no
        // file has no command, so its bar is over the script itself, which Copy copies
        self.code_block_ui(ui, &shell, &command);
        // (It fills the rest of the pane, which doesn't scroll: a longer script scrolls in its box. At most 40 rows of
        // it, it left the rest of a tall pane empty, 2027-01-01)
        let size = ui.theme().text_size;
        let line = ui.layout_text("M", size, None).size.y.max(1.0);
        let most = ui.available_height().max(ui.theme().row_height * 4.0);
        let rows = (((most - 12.0) / line) as usize).max(4);
        let options = fabric_ui::widgets::TextBoxOptions { rows, most, read_only: !editable, ..Default::default() };
        let edited = crate::widgets::message_box(ui, &mut self.runner.text, None, "Script", options, "");
        if edited.changed() && self.runner.key.as_ref().is_some_and(|k| k.1 == "live") {
            self.live = self.runner.text.clone();
        }
    }

    /// The runner's script's parameters and the command they give, worked out again only when the script, its
    /// values, Full Path or the terminal changed (2026-12-09: the script was read, the command made and the project's
    /// path asked for every frame).
    fn runner_derived(&mut self, shell: &str) -> (std::rc::Rc<Vec<crate::script::Param>>, std::rc::Rc<String>) {
        let r = &self.runner;
        if let Some(d) = &self.derived
            && d.text == r.text
            && d.key == r.key
            && d.full_path == r.full_path
            && d.values == r.values
            && d.shell == shell
        {
            return (d.params.clone(), d.command.clone());
        }
        let params = match &self.derived {
            Some(d) if d.text == r.text => d.params.clone(),
            _ => {
                #[cfg(test)]
                RUNNER_PARAMS_READ.with(|n| n.set(n.get() + 1));
                std::rc::Rc::new(crate::script::params(&r.text))
            }
        };
        let command = std::rc::Rc::new(match &r.key {
            Some(key) if is_script_file(&key.1) => {
                let root = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
                let command = crate::script::command(&key.1, &root, r.full_path, &params, &r.values);
                if shell == PROXY_TERMINAL { crate::script::proxy_command(&command) } else { command }
            }
            _ => String::new(),
        });
        self.derived = Some(RunnerDerived { text: r.text.clone(), key: r.key.clone(), full_path: r.full_path, values: r.values.clone(), shell: shell.to_string(), params: params.clone(), command: command.clone() });
        (params, command)
    }

    /// What runs the runner's script, for its command's label: what runs or ran it when it's running or only shown,
    /// else what would run it now, by Settings and what's installed (2026-12-28: the label said PowerShell whatever
    /// ran it). Empty until it's known.
    fn runner_shell(&mut self, ui: &mut Ui) -> String {
        let Some(key) = &self.runner.key else {
            return String::new();
        };
        if let Some(run) = self.runs.iter().find(|r| r.key() == *key)
            && !run.shell.is_empty()
            && (run.running || self.runner.read_only)
        {
            return run.shell.clone();
        }
        // (Not known before it starts, or kept by a run that never did)
        if self.runner.read_only {
            return String::new();
        }
        let choice = taskproxy::shell_view::app_value(&self.app, SCRIPT_SHELL);
        let w = &mut self.would_run;
        let same = w.asked.as_ref().is_some_and(|(k, text, chose)| *k == self.runner.key && *text == self.runner.text && *chose == choice);
        if !w.asking && !same {
            // Typing is waited out; anything else (another script, its file read, Settings) is looked for at once
            let typing = w.asked.as_ref().is_some_and(|(k, _, chose)| *k == self.runner.key && *chose == choice) && self.runner.saved.as_ref() != Some(&self.runner.text);
            let changed = self.derived.as_ref().is_none_or(|d| d.text != self.runner.text);
            if typing && (changed || w.typed.is_none()) {
                w.typed = Some(std::time::Instant::now());
            }
            let left = w.typed.filter(|_| typing).map_or(std::time::Duration::ZERO, |at| SHELL_DELAY.saturating_sub(at.elapsed()));
            if left.is_zero() {
                self.look_for_shell(choice);
            } else {
                ui.ctx().request_repaint_after(left.as_secs_f64());
            }
        }
        self.would_run.name.clone()
    }

    /// Looks for what would run the runner's script, off the window's thread.
    fn look_for_shell(&mut self, choice: Value) {
        let (key, text) = (self.runner.key.clone(), self.runner.text.clone());
        let file = key.as_ref().map(|k| k.1.clone()).filter(|id| is_script_file(id));
        self.would_run.typed = None;
        self.would_run.asking = true;
        self.would_run.asked = Some((key, text.clone(), choice));
        let (app, inbox, wake, in_flight) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), self.in_flight.clone());
        in_flight.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        taskproxy::app::spawn_blocking(move || {
            let name = taskproxy::shell_view::script_shell(&app, &text, file.as_deref());
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::WouldRun(name.to_string()));
            }
            in_flight.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            wake();
        });
    }

    /// A block as Web UI's `webui-code` draws one: a bar with Copy and what runs the script (`shell`) over `command`,
    /// highlighted as its language, drawn as pages draw theirs. With no command, only the bar, whose Copy copies the
    /// script beneath it.
    fn code_block_ui(&mut self, ui: &mut Ui, shell: &str, command: &str) {
        let code = if command.is_empty() { self.runner.text.as_str() } else { command };
        if crate::code_block::bar(ui, "", shell, "Copy code", |_| {}) {
            self.call("copy_text", json!({ "text": code }), |result| result.err().map(Incoming::Failed));
        }
        if !command.is_empty() {
            let tokens = self.highlights.tokens(if shell == PROXY_TERMINAL { "command.proxsh" } else { "command.ps1" }, command);
            crate::code_block::lines(ui, command, tokens);
        }
    }

    /// The terminal: "Terminal:" and its run's state, Stop, Select All and Clear Output at the right, then its
    /// output.
    fn terminal_pane_ui(&mut self, ui: &mut Ui, now_ms: u64) {
        let run = self.selected_run().cloned();
        let spacing = ui.theme().item_spacing.x;
        let buttons_w = button_w(ui, "Stop") + button_w(ui, "Select All") + button_w(ui, "Clear Output") + spacing * 2.0;
        ui.horizontal_wrapped(|ui| {
            let r = bold_label(ui, "Terminal:");
            ui.tooltip(&r, "Click the terminal and type to answer a running script's prompts. Ctrl+C copies selected text, and otherwise stops the script.");
            if let Some(run) = &run {
                let theme = match run.state() {
                    "Running" => "info",
                    "Failed" => "danger",
                    _ => "success",
                };
                let c = crate::widgets::color(ui, theme).unwrap_or(ui.theme().text);
                let shown = fabric_ui::widgets::mix(c, ui.theme().text, 0.6);
                ui.colored_label(shown, &run.status(now_ms));
                // (A running script's time counts on while nothing else draws: no output, no pointer, 2026-12-10)
                if run.running {
                    ui.ctx().request_repaint_after(TIMER_STEP);
                }
            }
            // (The buttons at the right, after the space the state takes)
            let left = ui.available_width() - buttons_w - 1.0;
            if left > 0.0 {
                ui.add_space(left);
            }
            let running = run.as_ref().is_some_and(|r| r.running);
            let stop = ui.add_enabled(running, |ui| crate::widgets::button(ui, "Stop", "warning"));
            ui.tooltip(&stop, "Stop the script the way Ctrl+C does, and force it to end if it is still running after a few seconds");
            if stop.clicked()
                && let Some(run) = &run
            {
                self.act("stop_run", json!({ "terminalId": run.id, "projectId": run.project_id }));
            }
            let all = crate::widgets::button(ui, "Select All", "secondary");
            ui.tooltip(&all, "Select all of this terminal's output and copy it to the clipboard");
            if all.clicked()
                && let Some(key) = &self.selected
                && let Some(screen) = self.screens.get(key)
            {
                // The terminal pads rows with spaces and keeps blank rows, so only the lines with text are copied
                let text = copied(&screen.emulator.all_text());
                if !text.is_empty() {
                    self.call("copy_text", json!({ "text": text }), |result| {
                        Some(match result {
                            Ok(_) => Incoming::Note(String::from("Copied the terminal output."), fabric_ui::Variant::Success),
                            Err(err) => Incoming::Failed(format!("The terminal output could not be copied: {err}")),
                        })
                    });
                }
            }
            if crate::widgets::button(ui, "Clear Output", "secondary").clicked()
                && let Some(run) = &run
            {
                self.act("clear_run_output", json!({ "terminalId": run.id, "projectId": run.project_id }));
            }
        });
        // The terminal's own box, filling the rest of the pane, as the web terminal view's frame: its background, a
        // line round it, and "No terminal output." in it while there's none
        let theme = ui.theme().clone();
        let w = ui.available_width();
        let h = ui.available_height().max(140.0);
        let frame = ui.allocate(fabric_ui::vec2(w, h));
        ui.paint_rect(frame, theme.terminal.bg, 4.0);
        ui.paint_stroke(frame, theme.separator, 4.0, 1.0);
        let inner = frame.expand(-(theme.text_size * 0.4).round().max(1.0));
        let mut boxed = ui.child_ui_clipped(inner, fabric_ui::Direction::Vertical);
        match run {
            Some(run) => self.terminal_ui(&mut boxed, &run),
            None => {
                boxed.add_space(theme.text_size * 0.2);
                let placeholder = fabric_ui::widgets::RichText::new().italic("No terminal output.").color(fabric_ui::hex(0x888888));
                boxed.rich_label(&placeholder);
            }
        }
    }

    fn terminal_ui(&mut self, ui: &mut Ui, run: &Run) {
        let key = run.key();
        let Some(screen) = self.screens.get_mut(&key) else {
            return;
        };
        screen.emulator.to_grid(&mut self.grid);
        // A project service's errors stand out in its output
        if run.id.starts_with("Service: ") {
            mark_errors(&mut self.grid);
        }
        let response = ui.terminal_with_history(&self.grid, &mut self.view, &screen.emulator);
        // The selected text's menu offers the plugins' pages that start from it, such as a new issue from a failed
        // run's lines
        if !self.text_pages.is_empty()
            && let Some(selected) = self.view.selected_text(&self.grid).map(|text| copied(&text)).filter(|text| !text.is_empty())
        {
            let (pages, open) = (&self.text_pages, &mut self.open_page);
            ui.context_menu(&response.response, |ui| {
                for page in pages {
                    if ui.menu_item(&page.label).clicked() {
                        *open = Some(page.url(&selected));
                    }
                }
            });
        }
        let (cols, rows) = response.size;
        let resized =
            cols > 1 && rows > 0 && (cols, rows) != (screen.emulator.cols, screen.emulator.rows);
        if resized {
            screen.emulator.resize(cols, rows);
        }
        if response.scroll_lines != 0 {
            let moved = screen.emulator.scroll(response.scroll_lines);
            self.view.scrolled(moved, &self.grid);
        }
        let (app_cursor, bracketed) = (
            screen.emulator.app_cursor(),
            screen.emulator.bracketed_paste(),
        );
        // Only a script running in a pseudo-terminal takes input, or is told its size.
        if !(run.running && run.interactive) {
            return;
        }
        let terminal = json!({ "terminalId": key.1, "projectId": key.0 });
        if resized {
            self.quiet(
                "resize_terminal",
                with(&terminal, json!({ "cols": cols, "rows": rows })),
            );
        }
        let typed = typed(response.input, app_cursor, bracketed);
        if !typed.is_empty() {
            self.act(
                "write_terminal_input",
                with(&terminal, json!({ "data": typed })),
            );
        }
    }
}

/// What an error line says: a level or a failure named as a word, not a count of none (`0 errors`).
static ERROR_LINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)\b(error|err|fatal|critical|crit|exception|panic(ked)?|traceback|unhandled|failed|failure)\b").expect("the error words")
});
static NO_ERRORS: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)\b(0|no)\s+(errors?|failures?|failed)\b").expect("no errors"));

/// The background an error line is marked with, under the terminal's own colours.
const ERROR_MARK: fabric_ui::widgets::TermColor = fabric_ui::widgets::TermColor::Rgb(0x4a, 0x16, 0x16);

/// Whether a line of output reads as an error.
pub fn is_error_line(text: &str) -> bool {
    ERROR_LINE.is_match(text) && !NO_ERRORS.is_match(text)
}

/// Marks the rows of `grid` whose line (rows joined where they wrapped) reads as an error, behind the cells that have
/// no background of their own.
pub fn mark_errors(grid: &mut TerminalGrid) {
    let mut row = 0;
    while row < grid.rows {
        let mut end = row;
        while grid.wrapped.get(end).copied().unwrap_or(false) && end + 1 < grid.rows {
            end += 1;
        }
        let text: String = (row..=end).flat_map(|r| (0..grid.cols).map(move |c| (r, c))).filter_map(|(r, c)| grid.cell(c, r).map(|cell| cell.ch)).collect();
        if is_error_line(&text) {
            for r in row..=end {
                for c in 0..grid.cols {
                    if let Some(cell) = grid.cell_mut(c, r)
                        && cell.bg == fabric_ui::widgets::TermColor::Default
                    {
                        cell.bg = ERROR_MARK;
                    }
                }
            }
        }
        row = end + 1;
    }
}

/// `base`'s fields with `more`'s.
fn with(base: &Value, more: Value) -> Value {
    let mut merged = base.clone();
    if let (Some(merged), Value::Object(more)) = (merged.as_object_mut(), more) {
        merged.extend(more);
    }
    merged
}

/// Where a bracketed paste ends, as the program reads it.
const PASTE_END: &str = "\x1b[201~";

/// A paste with every bracket end marker left out, including one that leaving another out puts together: in one
/// pass, each marker taken off as it's completed (2026-12-10: replaced again until none was left, markers nested in
/// each other took a pass each, so a pasted page of them held the window for minutes).
fn without_paste_end(text: String) -> String {
    #[cfg(test)]
    PASTE_PASSES.with(|n| n.set(n.get() + 1));
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        out.push(c);
        if out.ends_with(PASTE_END) {
            out.truncate(out.len() - PASTE_END.len());
        }
    }
    out
}

#[cfg(test)]
thread_local! {
    /// How many passes over pastes were made on this thread, for the test that checks it's one each.
    static PASTE_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What was typed into a terminal, as the bytes its program reads. A paste is bracketed when the program asked.
pub fn typed(input: Vec<TerminalInput>, app_cursor: bool, bracketed: bool) -> String {
    let mut typed = String::new();
    for input in input {
        match input {
            TerminalInput::Text(text) => typed.push_str(&text),
            // (A paste can't end the bracket itself: its own end marker is left out, as xterm does, or what follows
            // it in the clipboard would reach the program as typed, a command run by its line end)
            TerminalInput::Paste(text) if bracketed => {
                typed.push_str(&format!("\x1b[200~{}\x1b[201~", without_paste_end(text)))
            }
            TerminalInput::Paste(text) => typed.push_str(&text),
            TerminalInput::Key(key, modifiers) => {
                if let Some(bytes) = key_bytes(key, modifiers, app_cursor) {
                    typed.push_str(&bytes);
                }
            }
        }
    }
    typed
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_services_error_lines_are_marked_and_others_left() {
        assert!(is_error_line("2026-12-08 10:00:01 ERROR db: connection refused"));
        assert!(is_error_line("Unhandled exception. System.Exception: boom"));
        assert!(is_error_line("thread 'main' panicked at src/main.rs:3"));
        assert!(!is_error_line("Build succeeded. 0 errors, 2 warnings"));
        assert!(!is_error_line("INFO listening on :8080"));
        let mut grid = TerminalGrid::new(12, 3);
        for (row, text) in ["INFO ready", "ERROR: it b", "roke"].iter().enumerate() {
            for (col, ch) in text.chars().enumerate() {
                grid.cell_mut(col, row).unwrap().ch = ch;
            }
        }
        grid.wrapped = vec![false, true, false];
        grid.cell_mut(0, 2).unwrap().bg = fabric_ui::widgets::TermColor::Rgb(1, 2, 3);
        mark_errors(&mut grid);
        assert_eq!(grid.cell(0, 0).unwrap().bg, fabric_ui::widgets::TermColor::Default);
        assert_eq!(grid.cell(0, 1).unwrap().bg, ERROR_MARK);
        assert_eq!(grid.cell(5, 2).unwrap().bg, ERROR_MARK, "the wrapped row too");
        assert_eq!(grid.cell(0, 2).unwrap().bg, fabric_ui::widgets::TermColor::Rgb(1, 2, 3), "its own background kept");
    }

    use super::*;
    use fabric_ui::{Harness, Role};

    fn terminals() -> (Terminals, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(
            Ok(dir.path().to_path_buf()),
            crate::host::TestHost::default(),
        );
        (Terminals::new(app, Arc::new(|| {})), dir)
    }

    fn run(id: &str, running: bool, started_at: u64, run: u64) -> Value {
        json!({
            "id": id, "name": id, "projectId": "p", "projectName": "Repo",
            "status": if running { "Running" } else { "Finished" },
            "exitCode": if running { Value::Null } else { json!(0) },
            "stopped": false, "startedAt": started_at, "endedAt": if running { Value::Null } else { json!(started_at + 1500) },
            "isPageScript": false, "isLive": false, "interactive": true, "run": run, "cleared": 0,
        })
    }

    fn key(id: &str) -> Key {
        (String::from("p"), String::from(id))
    }

    /// A run started on another computer is listed by that computer's name, its output read and its stop sent there,
    /// and its events followed as this computer's own.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_on_another_computer_is_followed_here_and_stopped_there() {
        let (mut terminals, _dir) = terminals();
        let sent = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
        let kept = sent.clone();
        taskproxy::shell_view::testing::play_peer(&terminals.app, "d1", "Studio", "work", move |cmd, args| {
            kept.lock().unwrap().push((cmd.to_string(), args.clone()));
            Ok(match cmd {
                "get_runs" => json!([run("build", true, 5, 2)]),
                "get_run_output" => json!({ "run": 2, "seq": 1, "data": "from the studio" }),
                _ => Value::Null,
            })
        })
        .unwrap();
        taskproxy::commands::from_window(&terminals.app, WINDOW, "peer_connect", Args::new(json!({ "desktopId": "d1" })).unwrap()).await.unwrap();
        let remote = crate::run_on::RemoteRun { peer: "d1".into(), name: "Studio".into(), project_id: "p".into(), terminal_id: "build".into() };
        terminals.follow_remote(&remote);
        let there: Key = (peer_project("d1", "p"), String::from("build"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while std::time::Instant::now() < deadline {
            terminals.take_incoming();
            if terminals.runs.iter().any(|r| r.key() == there) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let listed = terminals.runs.iter().find(|r| r.key() == there).cloned().expect("listed");
        assert_eq!(listed.project_name, "Studio");
        let all = choices(&terminals.runs, &[], &only("All Running"), "here", None);
        assert_eq!(all[0].display, "Studio: build (Running)");
        // Its events reach it as this computer's own; another computer's runs not followed don't
        taskproxy::shell_view::testing::play_peer_event(&terminals.app, "d1", "run-changed", json!({ "projectId": "p", "terminalId": "other", "run": run("other", true, 1, 1) }));
        taskproxy::shell_view::testing::play_peer_event(&terminals.app, "d1", "run-changed", json!({ "projectId": "p", "terminalId": "build", "run": run("build", false, 5, 2) }));
        terminals.take_incoming();
        assert!(!terminals.runs.iter().any(|r| r.id == "other"));
        assert!(!terminals.runs.iter().find(|r| r.key() == there).unwrap().running, "ended there");
        // Its stop goes to the computer it runs on, naming the project as it has it there
        terminals.act("stop_run", json!({ "terminalId": "build", "projectId": there.0 }));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while std::time::Instant::now() < deadline {
            if sent.lock().unwrap().iter().any(|(cmd, _)| cmd == "stop_run") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let stop = sent.lock().unwrap().iter().find(|(cmd, _)| cmd == "stop_run").cloned().expect("sent there");
        assert_eq!(stop.1, json!({ "terminalId": "build", "projectId": "p" }));
        // Removed there, it's followed no more: the runs followed were kept for as long as Terminals was
        taskproxy::shell_view::testing::play_peer_event(&terminals.app, "d1", "run-changed", json!({ "projectId": "p", "terminalId": "build", "run": null }));
        terminals.take_incoming();
        assert!(!terminals.runs.iter().any(|r| r.key() == there), "gone here too");
        assert!(terminals.followed.lock().unwrap().is_empty(), "followed no more");
    }

    #[test]
    fn a_runs_project_on_another_computer_is_named_with_that_computer() {
        assert_eq!(split_peer(&peer_project("d1", "p|q")), Some(("d1", "p|q")));
        assert_eq!(split_peer("p"), None);
    }

    fn shown(terminals: &mut Terminals, id: &str) -> String {
        let screen = terminals.screens.get(&key(id)).unwrap();
        let mut grid = TerminalGrid::default();
        screen.emulator.to_grid(&mut grid);
        grid.text().trim().to_string()
    }

    #[test]
    fn runs_are_listed_running_first_then_newest_with_their_state() {
        let (mut terminals, _dir) = terminals();
        terminals.receive(Incoming::Runs(vec![
            run("old", false, 1000, 1),
            run("new", false, 5000, 2),
            run("busy", true, 2000, 3),
        ]));
        let ids: Vec<&str> = terminals.runs.iter().map(|run| run.id.as_str()).collect();
        assert_eq!(ids, vec!["busy", "new", "old"]);
        assert_eq!(terminals.runs[0].status(4500), "Running 00:00:02.500");
        assert_eq!(terminals.runs[1].status(0), "Finished 00:00:01.500");
        let mut failed = Run::from_value(&run("x", false, 0, 1)).unwrap();
        failed.exit_code = Some(2);
        assert_eq!(failed.status(0), "Failed 00:00:01.500");
        failed.exit_code = Some(0);
        failed.stopped = true;
        assert_eq!(failed.state(), "Failed");
        assert_eq!(elapsed(3_723_004), "01:02:03.004");
    }

    #[tokio::test]
    async fn a_shown_terminal_reads_its_kept_output_then_what_arrives_and_starts_again_for_a_new_run()
     {
        let (mut terminals, _dir) = terminals();
        terminals.receive(Incoming::Runs(vec![run("build", true, 0, 7)]));
        terminals.select(key("build"));
        // A batch arriving while the kept output loads that the output has is shown once, as part of it.
        terminals.receive(Incoming::Data {
            key: key("build"),
            run: 7,
            seq: 2,
            data: String::from("late"),
        });
        terminals.receive(Incoming::Output {
            key: key("build"),
            output: Some(json!({ "run": 7, "seq": 2, "data": "kept\r\n", "reset": true })),
        });
        terminals.receive(Incoming::Data {
            key: key("build"),
            run: 7,
            seq: 3,
            data: String::from("live"),
        });
        // An old batch, or one of another run, is left out.
        terminals.receive(Incoming::Data {
            key: key("build"),
            run: 7,
            seq: 3,
            data: String::from("again"),
        });
        terminals.receive(Incoming::Data {
            key: key("build"),
            run: 6,
            seq: 4,
            data: String::from("old run"),
        });
        assert_eq!(shown(&mut terminals, "build"), "kept\nlive");
        // The terminal runs again: its screen starts empty.
        terminals.receive(Incoming::Changed {
            key: key("build"),
            run: Some(run("build", true, 9, 8)),
        });
        terminals.receive(Incoming::Data {
            key: key("build"),
            run: 8,
            seq: 1,
            data: String::from("second"),
        });
        assert_eq!(shown(&mut terminals, "build"), "second");
    }

    /// A batch printed after the kept output was read, arriving before that answer, is shown after it, as are those
    /// that follow: it was dropped, so the last lines a program printed before going quiet never showed (2026-12-10).
    #[tokio::test]
    async fn a_batch_arriving_before_the_kept_output_it_follows_is_shown_after_it() {
        let (mut terminals, _dir) = terminals();
        terminals.receive(Incoming::Runs(vec![run("build", true, 0, 7)]));
        terminals.select(key("build"));
        terminals.receive(Incoming::Data { key: key("build"), run: 7, seq: 4, data: String::from(" two") });
        terminals.receive(Incoming::Data { key: key("build"), run: 7, seq: 3, data: String::from("one") });
        terminals.receive(Incoming::Output { key: key("build"), output: Some(json!({ "run": 7, "seq": 2, "data": "kept\r\n" })) });
        assert_eq!(shown(&mut terminals, "build"), "kept\none two");
        let screen = &terminals.screens[&key("build")];
        assert!(!screen.loading && screen.seq == 4 && screen.held.is_empty());
        terminals.receive(Incoming::Data { key: key("build"), run: 7, seq: 5, data: String::from(" three") });
        assert_eq!(shown(&mut terminals, "build"), "kept\none two three");
        // A gap among those held reads the output again
        terminals.select(key("build"));
        terminals.receive(Incoming::Data { key: key("build"), run: 7, seq: 7, data: String::from("seven") });
        terminals.receive(Incoming::Output { key: key("build"), output: Some(json!({ "run": 7, "seq": 5, "data": "all\r\n" })) });
        assert!(terminals.screens[&key("build")].loading, "read again");
    }

    /// Only a terminal with a screen has its output taken in: another's, printing many times a second, neither draws the
    /// window again nor waits in the inbox; and choosing another terminal lets the last one's screen go.
    #[tokio::test]
    async fn output_of_a_terminal_not_shown_draws_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = woken.clone();
        let mut terminals = Terminals::new(app.clone(), Arc::new(move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        let ended = |id: &str| {
            let mut run = run(id, true, 0, 1);
            run["interactive"] = json!(false);
            run
        };
        terminals.receive(Incoming::Runs(vec![ended("build"), ended("watch")]));
        terminals.select(key("build"));
        terminals.select(key("watch"));
        assert_eq!(terminals.screens.keys().cloned().collect::<Vec<_>>(), [key("watch")]);
        terminals.inbox.lock().unwrap().clear();
        let print = |id: &str| taskproxy::shell_view::testing::send_event(&app, "terminal-data", json!({ "projectId": "p", "terminalId": id, "run": 1, "seq": 1, "data": "x" }));
        let before = woken.load(std::sync::atomic::Ordering::SeqCst);
        let data = |t: &Terminals| t.inbox.lock().unwrap().iter().filter(|i| matches!(i, Incoming::Data { .. })).count();
        print("build");
        assert_eq!(data(&terminals), 0);
        print("watch");
        assert_eq!(data(&terminals), 1);
        assert!(woken.load(std::sync::atomic::Ordering::SeqCst) > before);
    }

    /// A kept output for the run before the one shown, asked before the new run started, is read again rather than
    /// taken: taken, it set the screen back to the old run, and every batch of the new one was dropped (2026-12-09).
    #[tokio::test]
    async fn an_older_runs_kept_output_landing_after_a_new_run_is_read_again() {
        let (mut terminals, _dir) = terminals();
        terminals.receive(Incoming::Runs(vec![run("build", true, 0, 7)]));
        terminals.select(key("build"));
        terminals.receive(Incoming::Changed { key: key("build"), run: Some(run("build", true, 9, 8)) });
        terminals.receive(Incoming::Output { key: key("build"), output: Some(json!({ "run": 7, "seq": 5, "data": "old\r\n" })) });
        assert!(terminals.screens[&key("build")].loading, "still reading the new run's");
        terminals.receive(Incoming::Output { key: key("build"), output: Some(json!({ "run": 8, "seq": 1, "data": "new\r\n" })) });
        terminals.receive(Incoming::Data { key: key("build"), run: 8, seq: 2, data: String::from("more") });
        assert_eq!(shown(&mut terminals, "build"), "new\nmore");
    }

    #[tokio::test]
    async fn a_missed_batch_reads_the_kept_output_again_and_a_removed_run_is_no_longer_shown() {
        let (mut terminals, _dir) = terminals();
        terminals.receive(Incoming::Runs(vec![run("build", true, 0, 1)]));
        terminals.select(key("build"));
        terminals.receive(Incoming::Output {
            key: key("build"),
            output: Some(json!({ "run": 1, "seq": 1, "data": "a" })),
        });
        terminals.receive(Incoming::Data {
            key: key("build"),
            run: 1,
            seq: 3,
            data: String::from("c"),
        });
        assert!(terminals.screens[&key("build")].loading);
        assert_eq!(shown(&mut terminals, "build"), "a");
        terminals.receive(Incoming::Changed {
            key: key("build"),
            run: None,
        });
        assert!(
            terminals.runs.is_empty()
                && terminals.selected.is_none()
                && terminals.screens.is_empty()
        );
    }

    #[test]
    fn a_script_just_started_is_shown_once_its_run_is_heard_of() {
        let (mut terminals, _dir) = terminals();
        terminals.show(Some("deploy.ps1"), None);
        assert_eq!(terminals.selected, None);
        let mut started = run("deploy.ps1", true, 0, 1);
        started["id"] = json!("deploy.ps1");
        terminals.receive(Incoming::Changed {
            key: key("deploy.ps1"),
            run: Some(started),
        });
        assert_eq!(terminals.selected, Some(key("deploy.ps1")));
    }

    /// A quick script that ended before Terminals was first drawn stays shown once it is: the kind of script that
    /// lists it, turned on to show it, isn't turned off again by the kinds kept from before (2026-12-08: the first
    /// draw read them back over it, and showed the list's first script instead).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_shown_before_the_panel_is_first_drawn_stays_shown() {
        let (terminals, dir) = terminals();
        let app = terminals.app.clone();
        let call = |name: &'static str, args: Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, WINDOW, name, Args::new(args).unwrap()).await.unwrap() }
        };
        let path = dir.path().to_string_lossy().replace('\\', "/");
        call("get_project_data", json!({ "project": { "name": "Repo", "path": path } })).await;
        let open = taskproxy::shell_view::open_project(&app).unwrap().id;
        // (Only saved scripts listed, as kept from before)
        call("patch_app_data", json!({ "patch": { "set": { FILTER_KEY: ["Saved"] } }, "screen": "test" })).await;
        let mut terminals = terminals;
        read_runs(&mut terminals).await;
        let terminals = std::rc::Rc::new(std::cell::RefCell::new(terminals));
        let mut page = run("Repo - Dev - Run it:", false, 5, 1);
        page["isPageScript"] = json!(true);
        page["projectId"] = json!(open);
        let shown: Key = (open.clone(), String::from("Repo - Dev - Run it:"));
        terminals.borrow_mut().receive(Incoming::Changed { key: shown.clone(), run: Some(page) });
        terminals.borrow_mut().show(Some("Repo - Dev - Run it:"), Some(&open));
        assert_eq!(terminals.borrow().selected, Some(shown.clone()));
        let drawn = terminals.clone();
        let mut panel = Harness::new(move |ui| drawn.borrow_mut().ui(ui, 1000));
        panel.set_size(fabric_ui::vec2(640.0, 700.0)).steps(3);
        let t = terminals.borrow();
        assert_eq!(t.selected, Some(shown.clone()));
        assert_eq!(t.runner.key, Some(shown), "its script shown");
        assert_eq!(t.shown, [false, true, true, false, false, false], "Page turned on, onto what was kept");
    }

    /// A running script's time is drawn again on its own, not only when output comes or the pointer moves, and a
    /// finished one's asks for nothing (2026-12-10: the time stood still between lines of output).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_running_scripts_time_is_drawn_again_on_its_own() {
        let (mut terminals, dir) = terminals();
        let path = dir.path().to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&terminals.app, WINDOW, "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let open = taskproxy::shell_view::open_project(&terminals.app).unwrap().id;
        read_runs(&mut terminals).await;
        let key: Key = (open.clone(), String::from("scripts/Deploy.ps1"));
        let mut running = run("scripts/Deploy.ps1", true, 5, 1);
        running["projectId"] = json!(open);
        terminals.receive(Incoming::Changed { key: key.clone(), run: Some(running) });
        terminals.show(Some("scripts/Deploy.ps1"), Some(&open));
        assert_eq!(terminals.selected, Some(key.clone()));
        let terminals = std::rc::Rc::new(std::cell::RefCell::new(terminals));
        let drawn = terminals.clone();
        let mut panel = Harness::new(move |ui| drawn.borrow_mut().ui(ui, 1000));
        panel.set_size(fabric_ui::vec2(640.0, 700.0)).steps(3);
        let after = panel.step().repaint_after;
        assert!(after.is_some_and(|s| s <= TIMER_STEP), "drawn again while it runs: {after:?}");
        let mut ended = run("scripts/Deploy.ps1", false, 5, 1);
        ended["projectId"] = json!(open);
        terminals.borrow_mut().receive(Incoming::Changed { key, run: Some(ended) });
        panel.steps(3);
        assert!(panel.step().repaint_after.is_none_or(|s| s > TIMER_STEP), "nothing asked for once it ended");
    }

    /// A saved script whose file changed since it was read (a pull, an editor) isn't saved over, by Save or by Run:
    /// the save is refused, the changes kept, with Reload and Save Anyway by Save; Save Anyway writes the script as it
    /// is now (2026-12-10: saved without the hash it was read with, it wrote over the changed file).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_script_changed_on_disk_since_it_was_read_is_not_saved_over() {
        let (terminals, dir) = terminals();
        let path = dir.path().to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&terminals.app, WINDOW, "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let open = taskproxy::shell_view::open_project(&terminals.app).unwrap().id;
        let file = dir.path().join("scripts/deploy.ps1");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "Write-Host ours\n").unwrap();
        let terminals = std::rc::Rc::new(std::cell::RefCell::new(terminals));
        terminals.borrow_mut().started = true;
        let drawn = terminals.clone();
        let mut panel = Harness::new(move |ui| drawn.borrow_mut().ui(ui, 1000));
        panel.set_size(fabric_ui::vec2(1400.0, 900.0));
        crate::ui::settle(&mut panel);
        {
            let mut t = terminals.borrow_mut();
            t.shown = only("Saved");
            t.scripts = vec![String::from("scripts/deploy.ps1")];
            t.show_script(Some((open, String::from("scripts/deploy.ps1"))));
        }
        crate::ui::settle(&mut panel);
        assert_eq!(terminals.borrow().runner.saved.as_deref(), Some("Write-Host ours\n"), "{:?}", terminals.borrow().runner);
        terminals.borrow_mut().runner.text = String::from("Write-Host mine\n");
        // (A pull changes it, unheard)
        std::fs::write(&file, "Write-Host theirs\n").unwrap();
        panel.click(Role::Button, "Save").step();
        crate::ui::settle(&mut panel);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "Write-Host theirs\n", "saved over by Save");
        assert!(panel.query(Role::Button, "Save Anyway").is_some(), "{}", panel.tree().dump());
        terminals.borrow_mut().run_runner();
        crate::ui::settle(&mut panel);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "Write-Host theirs\n", "saved over by Run");
        assert!(terminals.borrow().runner.changed(), "the changes kept");
        panel.click(Role::Button, "Save Anyway").step();
        crate::ui::settle(&mut panel);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "Write-Host mine\n");
        assert!(!terminals.borrow().runner.changed());
    }

    /// A script shown without naming its project is the open project's run, never an older run of the same name in
    /// another project (2026-12-08: the first run of that name in any project was shown).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_script_shown_without_its_project_is_the_open_projects_run() {
        let (mut terminals, dir) = terminals();
        let path = dir.path().to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&terminals.app, WINDOW, "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let open = taskproxy::shell_view::open_project(&terminals.app).unwrap().id;
        let mut elsewhere = run("scripts/Deploy.ps1", false, 5, 1);
        elsewhere["projectId"] = json!("other");
        terminals.receive(Incoming::Changed { key: (String::from("other"), String::from("scripts/Deploy.ps1")), run: Some(elsewhere) });
        terminals.show(Some("scripts/Deploy.ps1"), None);
        assert_eq!(terminals.selected, None, "not the other project's");
        // (Nor its run of that name starting again meanwhile)
        let mut again = run("scripts/Deploy.ps1", true, 7, 3);
        again["projectId"] = json!("other");
        terminals.receive(Incoming::Changed { key: (String::from("other"), String::from("scripts/Deploy.ps1")), run: Some(again) });
        assert_eq!(terminals.selected, None, "not the other project's new run");
        let mut here = run("scripts/Deploy.ps1", true, 9, 2);
        here["projectId"] = json!(open);
        terminals.receive(Incoming::Changed { key: (open.clone(), String::from("scripts/Deploy.ps1")), run: Some(here) });
        assert_eq!(terminals.selected, Some((open, String::from("scripts/Deploy.ps1"))));
    }

    #[test]
    fn each_list_offers_what_the_web_terminal_manager_lists() {
        let mut page = Run::from_value(&run("Install", false, 1000, 1)).unwrap();
        page.is_page_script = true;
        let mine = Run::from_value(&run("build.ps1", true, 2000, 2)).unwrap();
        let mut other = Run::from_value(&run("deploy.ps1", true, 3000, 3)).unwrap();
        other.project_id = String::from("q");
        other.project_name = String::from("Other");
        let mut ended = Run::from_value(&run("old.ps1", false, 500, 4)).unwrap();
        ended.exit_code = Some(1);
        let runs = vec![page, mine, other, ended];
        let scripts = vec![String::from(".taskproxy/scripts/build.ps1"), String::from("tools/taskproxy_tmp_1.ps1"), String::from("lint.ps1")];
        let shown = |filter: &str| choices(&runs, &scripts, &only(filter), "p", None).into_iter().map(|c| c.display).collect::<Vec<_>>();
        assert_eq!(shown("Saved"), vec!["build.ps1 (Ready)", "lint.ps1 (Ready)"]);
        assert_eq!(shown("Page"), vec!["Install (Finished)"]);
        assert_eq!(shown("Running"), vec!["build.ps1 (Running)"]);
        assert_eq!(shown("All Running"), vec!["build.ps1 (Running)", "Other: deploy.ps1 (Running)"]);
        // Ended, the latest first
        assert_eq!(shown("Finished"), vec!["Install (Finished)", "old.ps1 (Failed)"]);
        assert_eq!(shown("Live"), vec!["Live Command"]);
        // The one shown stays listed in Running after it ends
        let watching = key("Install");
        let listed = choices(&runs, &scripts, &only("Running"), "p", Some(&watching));
        assert!(listed.iter().any(|c| c.key == watching));
    }

    /// The list with only kind `filter` on.
    fn only(filter: &str) -> Shown {
        let mut shown = [false; 6];
        shown[FILTERS.iter().position(|f| *f == filter).unwrap()] = true;
        shown
    }

    /// The kinds turned on add their scripts to one list, in order, each script once.
    #[test]
    fn the_kinds_turned_on_add_their_scripts_to_one_list() {
        let mut page = Run::from_value(&run("Install", false, 1000, 1)).unwrap();
        page.is_page_script = true;
        let mine = Run::from_value(&run("build.ps1", true, 2000, 2)).unwrap();
        let runs = vec![page, mine];
        let scripts = vec![String::from("lint.ps1")];
        let mut shown = [false; 6];
        for kind in ["Live", "Saved", "Page", "Running", "Finished"] {
            shown[FILTERS.iter().position(|f| *f == kind).unwrap()] = true;
        }
        let listed: Vec<String> = choices(&runs, &scripts, &shown, "p", None).into_iter().map(|c| c.display).collect();
        assert_eq!(listed, vec!["Live Command", "lint.ps1 (Ready)", "Install (Finished)", "build.ps1 (Running)"]);
        assert!(choices(&runs, &scripts, &[false; 6], "p", None).is_empty());
    }

    /// Running and All Running are never on together; either can be off, and the rest turn on and off by themselves.
    #[test]
    fn running_and_all_running_turn_each_other_off() {
        let mut shown = SHOWN_AT_FIRST;
        set_shown(&mut shown, ALL_RUNNING, true);
        assert!(shown[ALL_RUNNING] && !shown[RUNNING]);
        set_shown(&mut shown, RUNNING, true);
        assert!(shown[RUNNING] && !shown[ALL_RUNNING]);
        set_shown(&mut shown, RUNNING, false);
        assert!(!shown[RUNNING] && !shown[ALL_RUNNING]);
        set_shown(&mut shown, 5, true);
        assert!(shown[0] && shown[1] && shown[5]);
        // Kept as the names turned on; the one name the views kept before reads as only that one
        assert_eq!(read_shown(&shown_value(&shown)), shown);
        assert_eq!(read_shown(&json!("Finished")), only("Finished"));
        assert_eq!(read_shown(&Value::Null), SHOWN_AT_FIRST);
        assert_eq!(read_shown(&json!(["Running", "All Running"])), only("All Running"));
    }

    #[test]
    fn a_saved_script_has_changes_once_its_text_differs_from_its_file() {
        let mut runner = Runner { key: Some(key("a.ps1")), text: String::from("x"), saved: Some(String::from("x")), ..Runner::default() };
        assert!(runner.is_file() && !runner.changed());
        runner.text.push('y');
        assert!(runner.changed());
        let live = Runner { key: Some(key("live")), text: String::from("ls"), ..Runner::default() };
        assert!(!live.is_file() && live.changed());
    }

    #[test]
    fn typing_keys_and_pastes_become_what_the_program_reads() {
        let ctrl = fabric_ui::Modifiers {
            ctrl: true,
            command: true,
            ..fabric_ui::Modifiers::NONE
        };
        let input = vec![
            TerminalInput::Text(String::from("ls")),
            TerminalInput::Key(fabric_ui::Key::Enter, fabric_ui::Modifiers::NONE),
            TerminalInput::Key(fabric_ui::Key::C, ctrl),
            TerminalInput::Paste(String::from("x")),
        ];
        assert_eq!(typed(input.clone(), false, false), "ls\r\x03x");
        assert_eq!(typed(input, false, true), "ls\r\x03\x1b[200~x\x1b[201~");
    }

    /// A bracketed paste holding the bracket's own end marker can't end it early: what came after it in the clipboard
    /// reached the program as typed, so a line end ran it as a command.
    #[test]
    fn a_paste_cant_end_its_own_bracket() {
        let pasted = vec![TerminalInput::Paste(String::from("safe\x1b[201~rm -rf ~\r"))];
        assert_eq!(typed(pasted, false, true), "\x1b[200~saferm -rf ~\r\x1b[201~");
        // (Nor one that leaving a marker out puts together)
        let nested = vec![TerminalInput::Paste(String::from("safe\x1b[20\x1b[201~1~rm -rf ~\r"))];
        assert_eq!(typed(nested, false, true), "\x1b[200~saferm -rf ~\r\x1b[201~");
    }

    /// Markers nested in each other are taken out in one pass over the paste, however deep: a pass each held the
    /// window for as long as a page of them took.
    #[test]
    fn markers_nested_in_a_paste_are_taken_out_in_one_pass() {
        let depth = 500;
        let nested = format!("a{}{}b", "\x1b[20".repeat(depth), "1~".repeat(depth));
        let before = PASTE_PASSES.with(|n| n.get());
        assert_eq!(without_paste_end(nested), "ab");
        assert_eq!(PASTE_PASSES.with(|n| n.get()) - before, 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_panel_lists_runs_shows_the_one_clicked_stops_it_and_says_what_a_command_refused() {
        let (terminals, _dir) = terminals();
        let terminals = std::rc::Rc::new(std::cell::RefCell::new(terminals));
        // The runs as the services would list them, without asking them for theirs, which here are none.
        terminals.borrow_mut().started = true;
        terminals
            .borrow_mut()
            .receive(Incoming::Runs(vec![run("build", true, 0, 1)]));
        let drawn = terminals.clone();
        let mut panel = Harness::new(move |ui| drawn.borrow_mut().ui(ui, 1000));
        panel.set_size(fabric_ui::vec2(640.0, 700.0)).step();
        // Another project's run is listed in All Running, and shown as the first there with the other kinds off
        panel.click(Role::ToggleButton, "Live").step();
        panel.click(Role::ToggleButton, "Saved").step();
        panel.click(Role::ToggleButton, "All Running").step();
        assert_eq!(terminals.borrow().shown, only("All Running"), "All Running turned Running off");
        panel.step();
        assert_eq!(panel.get(Role::ComboBox, "Script").value.as_deref(), Some("Repo: build (Running)"));
        assert_eq!(terminals.borrow().selected, Some(key("build")));
        // (Shown only: it's another project's)
        assert!(terminals.borrow().runner.read_only);
        // Stop goes to the services. Telling the terminal its size, which they refuse here as no process runs, is
        // quiet, as in the web terminal.
        panel.click(Role::Button, "Stop").step();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while terminals
                .borrow()
                .in_flight
                .load(std::sync::atomic::Ordering::SeqCst)
                > 0
            {
                panel.step();
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the services answer");
        panel.step();
        assert_eq!(terminals.borrow().problem, None);
        // What a command refused is said in the panel until it's dismissed.
        terminals
            .borrow_mut()
            .receive(Incoming::Failed(String::from(
                "The run could not be stopped.",
            )));
        panel.step();
        assert!(
            panel
                .query(Role::Label, "The run could not be stopped.")
                .is_some()
        );
        panel.click(Role::Button, "Close").step();
        assert_eq!(terminals.borrow().problem, None);
    }

    /// Starts `terminals` and waits until the services' runs it asked for have landed, so a run a test then hands in
    /// is heard after them, as a run started later is (2026-12-09: their answer, landing after a test's run, replaced
    /// it on a slow computer). The limit only ends a test that would otherwise wait forever.
    async fn read_runs(terminals: &mut Terminals) {
        terminals.start();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while terminals.heard_while_asking.is_some() {
            assert!(std::time::Instant::now() < deadline, "the runs were never read");
            tokio::task::yield_now().await;
            terminals.take_incoming();
        }
    }

    /// A run heard of while the runs asked for at the start are on their way stays, once their answer (read before
    /// it) arrives.
    #[test]
    fn a_run_heard_of_while_the_runs_are_read_stays_once_they_arrive() {
        let (mut terminals, _dir) = terminals();
        terminals.start();
        terminals.receive(Incoming::Changed { key: key("deploy.ps1"), run: Some(run("deploy.ps1", true, 0, 1)) });
        terminals.receive(Incoming::Runs(vec![run("build", false, 0, 1)]));
        let ids: Vec<&str> = terminals.runs.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["deploy.ps1", "build"]);
        // Changes heard after are no longer kept for it
        assert!(terminals.heard_while_asking.is_none());
    }

    /// A terminal shown while the runs are read keeps its output when their answer arrives, however many runs of
    /// it were heard of meanwhile (2026-12-09: each change was heard again, an older run starting the screen over and
    /// then the newer one, so the output already shown was gone).
    #[tokio::test]
    async fn a_shown_terminal_keeps_its_output_when_the_runs_read_arrive() {
        let (mut terminals, _dir) = terminals();
        terminals.start();
        terminals.receive(Incoming::Changed { key: key("build"), run: Some(run("build", true, 0, 5)) });
        terminals.select(key("build"));
        terminals.receive(Incoming::Changed { key: key("build"), run: Some(run("build", true, 0, 6)) });
        terminals.receive(Incoming::Output { key: key("build"), output: Some(json!({ "run": 6, "seq": 1, "data": "kept\r\n" })) });
        terminals.receive(Incoming::Data { key: key("build"), run: 6, seq: 2, data: String::from("live") });
        terminals.receive(Incoming::Runs(vec![run("build", true, 0, 4), run("old", false, 0, 1)]));
        assert_eq!(shown(&mut terminals, "build"), "kept\nlive");
        let screen = terminals.screens.get(&key("build")).unwrap();
        assert_eq!((screen.run, screen.seq), (6, 2));
        let runs: Vec<(&str, u64)> = terminals.runs.iter().map(|r| (r.id.as_str(), r.run)).collect();
        assert_eq!(runs, [("build", 6), ("old", 1)], "the last run heard of, once");
        // Output that comes after carries on from it
        terminals.receive(Incoming::Data { key: key("build"), run: 6, seq: 3, data: String::from(" more") });
        assert_eq!(shown(&mut terminals, "build"), "kept\nlive more");
    }

    /// A run heard of, then gone, while the runs are read stays gone once they arrive.
    #[test]
    fn a_run_gone_while_the_runs_are_read_stays_gone_once_they_arrive() {
        let (mut terminals, _dir) = terminals();
        terminals.start();
        terminals.receive(Incoming::Changed { key: key("build"), run: Some(run("build", true, 0, 2)) });
        terminals.receive(Incoming::Changed { key: key("build"), run: None });
        terminals.receive(Incoming::Runs(vec![run("build", true, 0, 1)]));
        assert!(terminals.runs.is_empty());
    }

    /// The panel drawn by a harness `width` wide, with the runs given and nothing asked of the services.
    fn panel(runs: Vec<Value>, width: f32) -> (std::rc::Rc<std::cell::RefCell<Terminals>>, Harness<'static>, tempfile::TempDir) {
        let (terminals, dir) = terminals();
        let terminals = std::rc::Rc::new(std::cell::RefCell::new(terminals));
        terminals.borrow_mut().started = true;
        terminals.borrow_mut().receive(Incoming::Runs(runs));
        let drawn = terminals.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui, 1000));
        harness.set_size(fabric_ui::vec2(width, 800.0)).steps(3);
        (terminals, harness, dir)
    }

    /// Text selected in a terminal offers the plugins' pages that start from it, and choosing one asks the shell to
    /// open it with the selection.
    #[tokio::test(flavor = "multi_thread")]
    async fn selected_output_offers_the_plugins_pages_for_text() {
        let (terminals, mut harness, _dir) = panel(vec![run("build", false, 0, 1)], 1000.0);
        terminals.borrow_mut().select(key("build"));
        terminals.borrow_mut().receive(Incoming::Output { key: key("build"), output: Some(json!({ "run": 1, "seq": 1, "data": "error: it failed" })) });
        harness.steps(2);
        let page = crate::plugin_page::TextPage { label: String::from("GitHub: New issue"), plugin: String::from("github"), page: String::from("new-issue") };
        terminals.borrow_mut().text_pages = vec![page.clone()];
        // Nothing selected: no menu
        harness.right_click(Role::Terminal, "Terminal output").step();
        assert!(harness.query(Role::MenuItem, "GitHub: New issue").is_none());
        harness.press(fabric_ui::Key::Escape).step();
        terminals.borrow_mut().view.selection = Some((fabric_ui::widgets::GridPoint { col: 0, row: 0 }, fabric_ui::widgets::GridPoint { col: 15, row: 0 }));
        harness.right_click(Role::Terminal, "Terminal output").step();
        harness.click(Role::MenuItem, "GitHub: New issue").step();
        assert_eq!(terminals.borrow_mut().open_page.take(), Some(page.url("error: it failed")));
    }

    /// The script's box fills a tall pane, and its button fits it to a short script (2027-01-01: it stopped at 40 rows,
    /// and the button changed nothing but its tooltip).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_scripts_box_fills_the_pane_and_fits_a_short_script() {
        let (_terminals, mut panel, _dir) = panel(vec![], 420.0);
        panel.set_size(fabric_ui::vec2(420.0, 2000.0)).steps(2);
        if panel.query(Role::Label, "Script Content:").is_none() {
            panel.click(Role::Button, "Script").steps(2);
        }
        let field = |panel: &Harness<'static>| panel.get(Role::MultilineTextInput, "Script").rect;
        let strip = panel.get(Role::Button, "Terminal").rect;
        let filled = field(&panel);
        assert!(filled.max.y > strip.max.y - 40.0, "{filled:?} beside {strip:?}");
        panel.click(Role::Button, "Fit height to text").steps(2);
        assert!(field(&panel).height() < 60.0, "{:?}", field(&panel));
        panel.click(Role::Button, "Fit height to text").steps(2);
        assert_eq!(field(&panel), filled);
    }

    /// A terminal's minimap scrolls it: a click at its top shows the oldest output, one at its bottom the newest.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_click_on_the_minimap_scrolls_the_terminal() {
        let (terminals, mut harness, _dir) = panel(vec![run("build", false, 0, 1)], 1000.0);
        terminals.borrow_mut().select(key("build"));
        let output = (0..500).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\r\n");
        terminals.borrow_mut().receive(Incoming::Output { key: key("build"), output: Some(json!({ "run": 1, "seq": 1, "data": output })) });
        harness.steps(2);
        let shown = harness.get(Role::Terminal, "Terminal output").rect;
        let first = |terminals: &std::rc::Rc<std::cell::RefCell<Terminals>>| {
            let terminals = terminals.borrow();
            terminals.grid.row_text(0, 0, terminals.grid.cols).trim_end().to_string()
        };
        harness.click_at(fabric_ui::vec2(shown.max.x + 20.0, shown.min.y + 1.0)).steps(2);
        assert_eq!(first(&terminals), "line 0");
        harness.click_at(fabric_ui::vec2(shown.max.x + 20.0, shown.max.y - 1.0)).steps(2);
        let rows = terminals.borrow().grid.rows;
        assert_eq!(first(&terminals), format!("line {}", 500 - rows));
    }

    /// The script and the terminal one at a time, too narrow for both (the Tools drawer) or with View: the strip at
    /// the side of the one shown, named for the other, shows the other, as the web split panes do (2026-12-05: the
    /// native panel had a Script | Terminal switch at the top that didn't switch, and no strips).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_strip_beside_the_script_or_the_terminal_shows_the_other() {
        let (terminals, mut panel, _dir) = panel(vec![run("build", true, 0, 1)], 420.0);
        // The terminal shows first, with the strip to the script
        assert!(panel.query(Role::Button, "Stop").is_some());
        assert!(panel.query(Role::Label, "Script Content:").is_none());
        panel.click(Role::Button, "Script").steps(2);
        assert!(panel.query(Role::Label, "Script Content:").is_some());
        assert!(panel.query(Role::Button, "Stop").is_none());
        panel.click(Role::Button, "Terminal").steps(2);
        assert!(panel.query(Role::Button, "Stop").is_some());
        assert!(panel.query(Role::Label, "Script Content:").is_none());
        // Wide enough, both show side by side; View shows one at a time, and is kept
        panel.set_size(fabric_ui::vec2(1200.0, 800.0)).steps(3);
        assert!(panel.query(Role::Button, "Stop").is_some() && panel.query(Role::Label, "Script Content:").is_some());
        assert!(panel.query(Role::Button, "Script").is_none());
        panel.click(Role::Button, "View").steps(2);
        assert!(terminals.borrow().single);
        assert!(panel.query(Role::Button, "Script").is_some());
        assert!(panel.query(Role::Label, "Script Content:").is_none());
    }

    /// The Show scripts switch is one row of options, and the Script list has Kill All beside it, in the drawer at its
    /// usual width (2026-12-05: the switch's options were stacked one per row, and Kill All wrapped under the list).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_switch_is_one_row_and_kill_all_is_beside_the_script_list() {
        let (_terminals, panel, _dir) = panel(vec![run("build", true, 0, 1)], 496.0);
        let rows: Vec<f32> = FILTERS.iter().map(|f| panel.get(Role::ToggleButton, f).rect.center().y).collect();
        assert!(rows.iter().all(|y| (*y - rows[0]).abs() < 1.0), "{rows:?}");
        let (list, kill) = (panel.get(Role::ComboBox, "Script").rect, panel.get(Role::Button, "Kill All").rect);
        assert!(kill.min.x >= list.max.x && kill.min.y < list.max.y && kill.max.y > list.min.y, "{list:?} {kill:?}");
    }

    /// A script only shown (another project's, or a page script) has the web runner's note and the command it ran as
    /// with Copy, but none of the buttons that run, save or change it (2026-12-05: they were shown, turned off).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_script_only_shown_has_no_buttons_to_run_or_change_it() {
        let (terminals, mut panel, _dir) = panel(vec![run("build", true, 0, 1)], 1200.0);
        terminals.borrow_mut().shown = only("All Running");
        panel.steps(3);
        assert!(terminals.borrow().runner.read_only);
        assert!(panel.query(Role::Label, "This is what ran. It has no script file of its own, so it can't be changed or run from here.").is_some());
        assert!(panel.query(Role::Label, "Script Content:").is_some());
        assert!(panel.query(Role::Button, "Copy code").is_some());
        for button in ["Run", "Reset", "Save", "Save As", "Clear Params"] {
            assert!(panel.query(Role::Button, button).is_none(), "{button}");
        }
        assert!(panel.query(Role::ToggleButton, "Full Path").is_none());
    }

    /// The script's bar names what runs it: what would, by Settings and what's installed, and what did for a run only
    /// shown (2026-12-28: it said PowerShell whatever ran it). In Proxy Terminal, the command is in its language.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_scripts_bar_names_what_runs_it() {
        let (terminals, mut panel, _dir) = panel(Vec::new(), 1200.0);
        let app = terminals.borrow().app.clone();
        let computer = taskproxy::shell_view::testing::play_computer(&app);
        // No PowerShell is installed: Proxy Terminal would run it
        {
            let mut t = terminals.borrow_mut();
            (t.shown, t.scripts) = (only("Saved"), vec![String::from("a.ps1")]);
            t.selected = Some((String::new(), String::from("a.ps1")));
            t.runner = Runner { key: t.selected.clone(), text: String::from("Write-Host 'a'"), saved: Some(String::from("Write-Host 'a'")), ..Runner::default() };
        }
        crate::ui::settle(&mut panel);
        assert!(panel.query(Role::Label, "Proxy Terminal").is_some(), "{}", panel.tree().dump());
        assert!(panel.query(Role::Label, "PowerShell").is_none());
        let command = terminals.borrow().derived.as_ref().unwrap().command.clone();
        assert_eq!(*command, crate::script::proxy_command("& './a.ps1'"));
        // PowerShell is installed by a script that ran: it would now
        computer.pwsh(|_| 0);
        terminals.borrow_mut().receive(Incoming::Changed { key: key("install"), run: Some(run("install", false, 0, 1)) });
        crate::ui::settle(&mut panel);
        assert!(panel.query(Role::Label, "PowerShell").is_some(), "{}", panel.tree().dump());
        assert_eq!(**terminals.borrow().derived.as_ref().unwrap().command, *"& './a.ps1'");
        // Settings' choice is followed at once
        let args = Args::new(json!({ "patch": { "set": { "app-script-shell": "proxy" } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&app, WINDOW, "patch_app_data", args).await.unwrap();
        crate::ui::settle(&mut panel);
        assert!(panel.query(Role::Label, "Proxy Terminal").is_some(), "{}", panel.tree().dump());
        // One only shown says what ran it
        let mut ran = run("theirs.ps1", true, 0, 1);
        ran["shell"] = json!("Windows PowerShell");
        {
            let mut t = terminals.borrow_mut();
            t.shown = only("All Running");
            t.receive(Incoming::Runs(vec![ran]));
        }
        crate::ui::settle(&mut panel);
        assert!(panel.query(Role::Label, "Windows PowerShell").is_some(), "{}", panel.tree().dump());
        assert!(panel.query(Role::Label, "This is Repo's script. Open that project to change it or run it.").is_some());
    }

    /// Kill All names the scripts it would end, and not another project's or one that ended (2026-12-28).
    #[test]
    fn kill_all_names_the_scripts_it_ends() {
        let (mut terminals, _dir) = terminals();
        let here = |id: &str, running| {
            let mut run = run(id, running, 0, 1);
            run["projectId"] = json!("");
            run
        };
        terminals.receive(Incoming::Runs(vec![here("build.ps1", true), here("old.ps1", false), run("theirs.ps1", true, 0, 1)]));
        assert_eq!(terminals.kill_question(), "End build.ps1, running in this project, now? Its output stays.");
        terminals.receive(Incoming::Runs(vec![here("a.ps1", true), here("b.ps1", true)]));
        let asked = terminals.kill_question();
        assert!(asked.starts_with("End the 2 scripts") && asked.contains("a.ps1") && asked.contains("b.ps1"), "{asked}");
    }

    /// A run with no script file, such as a commit's Before Commit, shows what it ran, rather than being read as a
    /// file that can't be found (2026-12-28), and has no command naming one.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_with_no_script_file_shows_what_it_ran() {
        let (terminals, mut panel, _dir) = panel(Vec::new(), 1200.0);
        let mut ran = run("Before Commit", false, 0, 1);
        // (The open project's: none is open here, whose id is empty)
        ran["projectId"] = json!("");
        ran["script"] = json!("& './tools/check.ps1' -Fast");
        ran["shell"] = json!("Proxy Terminal");
        terminals.borrow_mut().receive(Incoming::Runs(vec![ran]));
        terminals.borrow_mut().show_script(Some((String::new(), String::from("Before Commit"))));
        crate::ui::settle(&mut panel);
        {
            let t = terminals.borrow();
            assert_eq!((t.runner.unread.as_deref(), t.runner.text.as_str(), t.runner.read_only), (None, "& './tools/check.ps1' -Fast", true));
            assert!(t.derived.as_ref().unwrap().command.is_empty(), "no command for a file that isn't there");
        }
        assert!(panel.query(Role::Label, "This is what ran. It has no script file of its own, so it can't be changed or run from here.").is_some(), "{}", panel.tree().dump());
        assert!(panel.query(Role::Label, "Proxy Terminal").is_some());
        assert!(panel.query(Role::Button, "Run").is_none());
    }

    /// The runner's parameters are read from its script once, and again only once it's edited, and its command's
    /// lines are made once, not every frame (2026-12-09: both were made again every frame).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_runners_parameters_and_command_are_made_only_when_the_script_changes() {
        let (terminals, mut panel, _dir) = panel(Vec::new(), 1200.0);
        terminals.borrow_mut().runner = Runner { key: Some((String::new(), String::from("live"))), text: String::from("param([string]$Name)\nWrite-Host $Name"), ..Runner::default() };
        crate::ui::settle(&mut panel);
        let (read, made) = (RUNNER_PARAMS_READ.with(|n| n.get()), crate::code_block::LINES_MADE.with(|n| n.get()));
        panel.steps(5);
        assert_eq!(RUNNER_PARAMS_READ.with(|n| n.get()), read, "not read every frame");
        assert_eq!(crate::code_block::LINES_MADE.with(|n| n.get()), made, "the command's lines not made every frame");
        assert!(panel.query(Role::TextInput, "Name").is_some(), "{}", panel.tree().dump());
        terminals.borrow_mut().runner.text = String::from("param([string]$Name, [switch]$Fast)\nWrite-Host $Name");
        panel.steps(3);
        assert_eq!(RUNNER_PARAMS_READ.with(|n| n.get()), read + 1, "read again once edited");
        assert!(panel.query(Role::ToggleButton, "Fast").is_some(), "{}", panel.tree().dump());
    }

    /// A saved script whose file couldn't be read shows why and is read-only, never an empty script Save would write
    /// over the file; and a save that fails leaves the changes unsaved, so choosing another script still asks
    /// (2026-12-09: a failed read showed an empty script that saved over the file, and a failed save said saved).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_script_not_read_or_not_saved_keeps_its_file_and_changes() {
        let (terminals, mut panel, _dir) = panel(Vec::new(), 1200.0);
        {
            let mut t = terminals.borrow_mut();
            t.shown = only("Saved");
            t.scripts = vec![String::from("a.ps1")];
            t.show_script(Some((String::new(), String::from("a.ps1"))));
        }
        crate::ui::settle(&mut panel);
        {
            let t = terminals.borrow();
            assert!(t.runner.unread.as_deref().is_some_and(|why| why.starts_with("a.ps1 couldn't be read")), "{:?}", t.runner);
            assert!(t.runner.read_only && t.runner.saved.is_none());
        }
        assert!(panel.query(Role::Button, "Save").is_none());
        // A save that fails (no project is open here) leaves the changes as they were
        terminals.borrow_mut().runner = Runner { key: Some((String::new(), String::from("a.ps1"))), text: String::from("changed"), saved: Some(String::from("saved")), ..Runner::default() };
        terminals.borrow_mut().save_runner();
        crate::ui::settle(&mut panel);
        let t = terminals.borrow();
        assert!(t.runner.changed(), "still changed");
        assert!(matches!(t.runner.note, Some((_, fabric_ui::Variant::Error))), "{:?}", t.runner.note);
        // One that saves is saved
        drop(t);
        terminals.borrow_mut().receive(Incoming::RunnerSaved { key: (String::new(), String::from("a.ps1")), text: String::from("changed"), note: Some(String::from("File saved")), hash: String::new() });
        assert!(!terminals.borrow().runner.changed());
    }

    /// Showing another script while the one shown has changes not saved asks in a dialog, as the web runner does;
    /// Keep Editing keeps it.
    #[tokio::test(flavor = "multi_thread")]
    async fn showing_another_script_over_unsaved_changes_asks_in_a_dialog() {
        let (terminals, mut panel, _dir) = panel(Vec::new(), 1200.0);
        {
            let mut t = terminals.borrow_mut();
            t.shown = only("Saved");
            t.scripts = vec![String::from("a.ps1"), String::from("b.ps1")];
            t.runner = Runner { key: Some((String::new(), String::from("a.ps1"))), text: String::from("changed"), saved: Some(String::from("saved")), ..Runner::default() };
            t.show_script(Some((String::new(), String::from("b.ps1"))));
        }
        panel.steps(2);
        assert!(panel.query(Role::Dialog, "Discard Unsaved Changes?").is_some());
        panel.click(Role::Button, "Keep Editing").steps(2);
        assert!(panel.query(Role::Dialog, "Discard Unsaved Changes?").is_none());
        assert_eq!(terminals.borrow().runner.key, Some((String::new(), String::from("a.ps1"))));
        assert_eq!(terminals.borrow().runner.text, "changed");
    }

    /// A run refused until the project is trusted asks, as the web runner does; Cancel says why nothing ran.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_refused_until_the_project_is_trusted_asks_first() {
        let (terminals, mut panel, _dir) = panel(Vec::new(), 1200.0);
        let request = RunRequest { run: json!({ "terminalId": "live", "scriptContent": "Get-Date" }), save: None, on: None };
        terminals.borrow_mut().receive(Incoming::NeedsTrust(request));
        panel.steps(2);
        assert!(panel.query(Role::Dialog, "Run Script From This Project?").is_some());
        panel.click(Role::Button, "Cancel").steps(2);
        assert!(terminals.borrow().ask_trust.is_none());
        assert!(panel.query(Role::Label, "Cancelled: the project isn't trusted to run its scripts.").is_some());
    }

    /// A run refused in a protected environment asks, naming it; Yes sends it again confirmed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_refused_in_a_protected_environment_asks_and_sends_it_confirmed() {
        let (terminals, mut panel, _dir) = panel(Vec::new(), 1200.0);
        let request = RunRequest { run: json!({ "terminalId": "deploy.ps1", "args": [] }), save: None, on: None };
        terminals.borrow_mut().receive(Incoming::Protected(request, String::from("prod")));
        panel.steps(2);
        panel.get(Role::AlertDialog, "Use prod?");
        panel.click(Role::Button, "Yes, in prod").steps(2);
        assert!(terminals.borrow().confirm.pending.is_none());
        assert!(panel.query(Role::AlertDialog, "Use prod?").is_none());
    }

    /// A saved script run on another computer whose environment there is protected is asked about here, naming the
    /// environment and the computer, and sent there again confirmed after Yes (2026-12-10: that computer refused it,
    /// and it could never be confirmed from here).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_script_refused_in_a_protected_environment_on_another_computer_asks_here_then_runs_there() {
        let (terminals, _dir) = terminals();
        let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
        let kept = sent.clone();
        taskproxy::shell_view::testing::play_peer(&terminals.app, "d1", "Studio", "work", move |cmd, args| {
            if cmd != "run_script" {
                return Ok(Value::Null);
            }
            kept.lock().unwrap().push(args.clone());
            if args["confirmed"] == true { Ok(json!({ "id": "deploy.ps1", "projectId": "p" })) } else { Err(format!("{}staging. Running here asks first.", taskproxy::shell_view::PROTECTED)) }
        })
        .unwrap();
        taskproxy::commands::from_window(&terminals.app, WINDOW, "peer_connect", Args::new(json!({ "desktopId": "d1" })).unwrap()).await.unwrap();
        let terminals = std::rc::Rc::new(std::cell::RefCell::new(terminals));
        {
            let mut t = terminals.borrow_mut();
            t.run_on.set_matches(vec![crate::run_on::Match { peer: "d1".into(), name: "Studio".into(), project_name: "Repo".into(), project_path: "/work/repo".into(), open: true }]);
            t.run_on.chosen = 1;
            t.runner.key = Some(key("deploy.ps1"));
            t.runner.text = String::from("Write-Host deploy\n");
            t.runner.saved = Some(t.runner.text.clone());
        }
        let drawn = terminals.clone();
        let mut harness = Harness::new(move |ui| {
            let mut t = drawn.borrow_mut();
            t.take_incoming();
            t.confirm_ui(ui);
        });
        harness.set_size(fabric_ui::vec2(1000.0, 800.0));
        terminals.borrow_mut().run_runner();
        crate::ui::settle(&mut harness);
        harness.get(Role::AlertDialog, "Use staging on Studio?");
        harness.click(Role::Button, "Yes, in staging on Studio");
        crate::ui::settle(&mut harness);
        let confirmed: Vec<Value> = sent.lock().unwrap().iter().map(|a| a["confirmed"].clone()).collect();
        assert_eq!(confirmed, [json!(false), json!(true)], "refused, then sent confirmed");
        assert_eq!(terminals.borrow().runner.note.as_ref().map(|(n, _)| n.as_str()), Some("Script started on Studio."));
    }

    /// A run says what ran it, once it has started.
    #[test]
    fn a_runs_status_names_its_shell() {
        let mut run = Run::from_value(&json!({ "id": "a.ps1", "status": "Running", "startedAt": 1000 })).unwrap();
        assert_eq!(run.status(2234), "Running 00:00:01.234");
        run = Run::from_value(&json!({ "id": "a.ps1", "status": "Finished", "exitCode": 0, "startedAt": 1000, "endedAt": 2000, "shell": "Proxy Terminal" })).unwrap();
        assert_eq!(run.status(5000), "Finished 00:00:01.000 in Proxy Terminal");
    }

    /// The runner's Queue and Separate Window switches are shown and kept with the app, as the web runner's were
    /// (2026-12-07: the native one had none, so runs could never be queued).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_runners_queue_and_separate_window_switches_are_kept() {
        let (terminals, mut panel, _dir) = panel(Vec::new(), 1200.0);
        terminals.borrow_mut().runner = Runner { key: Some((String::new(), String::from("live"))), text: String::from("Get-Date"), ..Runner::default() };
        panel.steps(2);
        panel.click(Role::CheckBox, "Queue").step();
        let app = terminals.borrow().app.clone();
        let started = std::time::Instant::now();
        while !switch_on(&app, "app-script-queue") {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "kept with the app");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(terminals.borrow().run_request().run["queue"], json!(true));
        assert!(panel.query(Role::CheckBox, "Separate Window").is_some());
    }

    /// A run goes to the queue, or a separate window, as the app's settings say, as the web runner sends it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_follows_the_queue_and_separate_window_settings() {
        let (mut terminals, _dir) = terminals();
        terminals.runner = Runner { key: Some((String::new(), String::from("live"))), text: String::from("Get-Date"), ..Runner::default() };
        let request = terminals.run_request();
        assert_eq!((request.run["queue"].clone(), request.run["inSeparateWindow"].clone()), (json!(false), json!(false)));
        let on = Args::new(json!({ "patch": { "set": { "app-script-queue": true, "app-script-separate-window": "true" } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&terminals.app, WINDOW, "patch_app_data", on).await.unwrap();
        let request = terminals.run_request();
        assert_eq!((request.run["queue"].clone(), request.run["inSeparateWindow"].clone()), (json!(true), json!(true)));
        assert_eq!(request.save, None, "the live command has no file");
    }

    /// Select All copies only the lines with text, without the spaces the terminal pads rows with.
    #[test]
    fn select_all_copies_the_lines_with_text() {
        assert_eq!(copied("  a   \n\n b \n     \n"), "a\n b");
    }

    /// Each remote screen makes its own: dropping it removes its event listener, while the app lives on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_terminals_stops_listening() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> = {
            let woken = woken.clone();
            std::sync::Arc::new(move || {
                woken.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
        };
        let woken_now = || woken.load(std::sync::atomic::Ordering::SeqCst);
        let shown = crate::terminals::Terminals::new(app.clone(), wake);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "run-changed", serde_json::json!({ "projectId": "p", "terminalId": "t", "run": null }));
        assert!(woken_now() > before, "heard while shown");
        drop(shown);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "run-changed", serde_json::json!({ "projectId": "p", "terminalId": "t", "run": null }));
        assert_eq!(woken_now(), before, "not heard once dropped");
    }
}
