//! Processes, in Tools (once the Task Manager; the Hybrid Native UI Plan's Phase 3): every process the user runs, read
//! only while the panel is open, at the pace chosen, filtered by the same presets as the web app's Task Manager, sorted
//! by any column, and stopped, with or without what it started, or forced to close.

use crate::process_filters::{self as filters, FIELDS, FieldKind, KINDS, PRESETS, Rule, Settings};
use fabric_ui::widgets::{Column, ListOptions, Selection, TableSort};
use fabric_ui::{SortDirection, Ui};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

const MB: f64 = 1024.0 * 1024.0;

/// How often the list is read, as the web Task Manager offers.
pub const PACES: &[(u64, &str)] = &[
    (1000, "Every second"),
    (2000, "Every 2 seconds"),
    (5000, "Every 5 seconds"),
    (10000, "Every 10 seconds"),
    (0, "Paused"),
];

/// The line over the table, as the web one says it: how many processes match, and the computer's CPU and memory.
pub fn summary(shown: usize, total: usize, cpu: f64, used: u64, memory: u64, paused: bool) -> String {
    let count = if shown == total { format!("{total} processes.") } else { format!("{shown} of {total} processes match.") };
    let cpu = if cpu >= 10.0 { format!("{cpu:.0}%") } else { format!("{cpu:.1}%") };
    format!("{count} CPU {cpu}, memory {} of {}.{}", bytes(used), bytes(memory), if paused { " Paused." } else { "" })
}

/// A process, as `list_processes` describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub parent: Option<u32>,
    pub name: String,
    pub command: String,
    /// The program's file.
    pub exe: String,
    pub folder: String,
    pub status: String,
    pub started: u64,
    pub cpu: f64,
    pub memory: u64,
    pub ports: Vec<u16>,
    pub terminal: bool,
    pub orphan: bool,
    pub task_proxy: bool,
    pub project: Option<String>,
}

impl Process {
    fn from_value(value: &Value) -> Option<Process> {
        let text = |name: &str| value[name].as_str().unwrap_or_default().to_string();
        Some(Process {
            pid: value["pid"].as_u64()? as u32,
            parent: value["parent"].as_u64().map(|pid| pid as u32),
            name: text("name"),
            command: text("command"),
            exe: text("exe"),
            folder: text("folder"),
            status: text("status"),
            started: value["started"].as_u64().unwrap_or(0),
            cpu: value["cpu"].as_f64().unwrap_or(0.0),
            memory: value["memory"].as_u64().unwrap_or(0),
            ports: value["ports"]
                .as_array()
                .map(|ports| {
                    ports
                        .iter()
                        .filter_map(|port| port.as_u64().map(|port| port as u16))
                        .collect()
                })
                .unwrap_or_default(),
            terminal: value["terminal"].as_bool().unwrap_or(false),
            orphan: value["orphan"].as_bool().unwrap_or(false),
            task_proxy: value["taskProxy"].as_bool().unwrap_or(false),
            project: value["project"].as_str().map(String::from),
        })
    }
}

const COLUMNS: &[(&str, &str, f32)] = &[
    ("name", "Name", 170.0),
    ("pid", "PID", 70.0),
    ("cpu", "CPU", 60.0),
    ("memory", "Memory", 80.0),
    ("age", "Running", 80.0),
    ("ports", "Ports", 80.0),
    ("project", "Project or folder", 180.0),
];

/// The app data key Processes keeps its choices in.
const SETTINGS_KEY: &str = "app-processes";
/// Where its choices were kept while it was the Task Manager (the web app's too), read when `SETTINGS_KEY` isn't set
/// and removed once they're saved under it.
const OLD_SETTINGS_KEY: &str = "app-task-manager";

/// The choices kept in app data `data`: under `SETTINGS_KEY`, else where the Task Manager kept them.
fn kept_settings(data: &Value) -> Value {
    match &data[SETTINGS_KEY] {
        Value::Null => data[OLD_SETTINGS_KEY].clone(),
        kept => kept.clone(),
    }
}

/// The whole machine, as the last read said.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Machine {
    pub cpu: f64,
    pub cpu_count: u64,
    pub memory_total: u64,
    pub memory_used: u64,
}

#[derive(Debug)]
enum Incoming {
    List(Value),
    Settings(Value),
    Done(String),
    Failed(String),
    /// The list couldn't be read: only this ends a read (any other command's failure ended it, and a second read
    /// started while the first was still going, 2026-12-09).
    ListFailed(String),
    /// Time for the next read.
    Due,
}

/// A process as the table shows it: how deep in the tree it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub process: Process,
    pub depth: usize,
}

pub struct Processes {
    /// A stop asked for, waiting for the user to say so (the process, with its children, forced), as the web one asks.
    pub confirm_stop: Option<(Process, bool, bool)>,
    /// Delete Filter asking first.
    pub confirm_delete_filter: bool,
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub processes: Vec<Process>,
    pub machine: Machine,
    pub settings: Settings,
    pub search: String,
    /// The name a filter is saved as.
    pub save_name: String,
    /// The process chosen, by its pid and start, which name it and no later one given the same pid.
    pub chosen: Option<(u32, u64)>,
    selection: Selection,
    table_sort: Option<TableSort>,
    /// What the last action did, or why it couldn't.
    pub note: Option<String>,
    reading: bool,
    due: bool,
    open: bool,
    settings_read: bool,
    /// A choice was made here, so the choices kept are no longer read over it.
    settings_chosen: bool,
    last_read: Option<Instant>,
    /// How many lists have been read, and the rows last worked out from one (with the settings, search and second
    /// they were for): worked out again only when one of those changes, not every frame.
    listed: u64,
    shown: Option<(RowsFor, std::rc::Rc<Vec<Row>>)>,
}

/// What the rows shown were worked out from.
#[derive(PartialEq)]
struct RowsFor {
    listed: u64,
    settings: Settings,
    search: String,
    now: u64,
}

/// Seconds since 1970, as processes' start times are.
fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|time| time.as_secs())
        .unwrap_or_default()
}

/// How long something has run, shortly.
pub fn age(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h {}m", seconds / 3600, (seconds % 3600) / 60),
        _ => format!("{}d {}h", seconds / 86400, (seconds % 86400) / 3600),
    }
}

/// A size in bytes, as the web Task Manager says it.
pub fn bytes(bytes: u64) -> String {
    let bytes = bytes as f64;
    if bytes >= 1024.0 * MB {
        format!("{:.1} GB", bytes / (1024.0 * MB))
    } else if bytes >= 100.0 * MB {
        format!("{:.0} MB", bytes / MB)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes / MB)
    } else {
        format!("{} KB", (bytes / 1024.0).round().max(0.0))
    }
}

#[cfg(test)]
thread_local! {
    /// How many times the rows were worked out on this thread, for tests that check it's not every frame.
    pub static ROWS_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `processes` the filter and search keep, sorted, and each under the nearest one above it also kept when `tree`.
pub fn rows(processes: &[Process], settings: &Settings, search: &str, now: u64) -> Vec<Row> {
    #[cfg(test)]
    ROWS_MADE.with(|n| n.set(n.get() + 1));
    let filter = settings.current();
    let matcher = filters::Matcher::new(&filter);
    let mut kept: Vec<&Process> = processes
        .iter()
        .filter(|p| matcher.matches(p, now) && filters::search_matches(search, p))
        .collect();
    let (key, desc) = settings.sort();
    kept.sort_by(|a, b| {
        let order = match key.as_str() {
            "pid" => a.pid.cmp(&b.pid),
            "cpu" => a.cpu.total_cmp(&b.cpu),
            "memory" => a.memory.cmp(&b.memory),
            // Running longest first is the earliest start.
            "age" => b.started.cmp(&a.started),
            "ports" => a
                .ports
                .first()
                .unwrap_or(&u16::MAX)
                .cmp(b.ports.first().unwrap_or(&u16::MAX)),
            "project" => a
                .project
                .as_deref()
                .unwrap_or(&a.folder)
                .to_lowercase()
                .cmp(&b.project.as_deref().unwrap_or(&b.folder).to_lowercase()),
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        }
        .then(a.pid.cmp(&b.pid));
        if desc { order.reverse() } else { order }
    });
    if !settings.tree {
        return kept
            .into_iter()
            .map(|p| Row {
                process: p.clone(),
                depth: 0,
            })
            .collect();
    }
    let by_pid: std::collections::HashMap<u32, &Process> =
        processes.iter().map(|p| (p.pid, p)).collect();
    let kept_pids: std::collections::HashSet<u32> = kept.iter().map(|p| p.pid).collect();
    // The nearest process above that is kept too, through ones that aren't.
    let shown_parent = |p: &Process| {
        let mut seen = std::collections::HashSet::new();
        let mut at = p.parent.and_then(|pid| by_pid.get(&pid));
        while let Some(parent) = at {
            if !seen.insert(parent.pid) {
                break;
            }
            if kept_pids.contains(&parent.pid) {
                return Some(parent.pid);
            }
            at = parent.parent.and_then(|pid| by_pid.get(&pid));
        }
        None
    };
    let mut children: std::collections::HashMap<u32, Vec<&Process>> =
        std::collections::HashMap::new();
    let mut roots = Vec::new();
    for p in &kept {
        match shown_parent(p) {
            Some(parent) => children.entry(parent).or_default().push(p),
            None => roots.push(*p),
        }
    }
    let mut out = Vec::new();
    fn walk<'a>(
        p: &'a Process,
        depth: usize,
        children: &std::collections::HashMap<u32, Vec<&'a Process>>,
        out: &mut Vec<Row>,
    ) {
        out.push(Row {
            process: p.clone(),
            depth,
        });
        for child in children.get(&p.pid).into_iter().flatten() {
            walk(child, depth + 1, children, out);
        }
    }
    for root in roots {
        walk(root, 0, &children, &mut out);
    }
    out
}

/// Every process under `pid`, however deep.
pub fn descendants(processes: &[Process], pid: u32) -> Vec<u32> {
    let mut found = Vec::new();
    let mut look = vec![pid];
    while let Some(parent) = look.pop() {
        for p in processes
            .iter()
            .filter(|p| p.parent == Some(parent) && p.pid != pid)
        {
            if !found.contains(&p.pid) {
                found.push(p.pid);
                look.push(p.pid);
            }
        }
    }
    found
}

impl Processes {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Processes {
        Processes {
            app,
            inbox: Arc::default(),
            wake,
            processes: Vec::new(),
            machine: Machine::default(),
            settings: Settings::default(),
            search: String::new(),
            save_name: String::new(),
            chosen: None,
            selection: Selection::new(),
            table_sort: None,
            note: None,
            reading: false,
            due: true,
            open: false,
            settings_read: false,
            settings_chosen: false,
            confirm_stop: None,
            confirm_delete_filter: false,
            last_read: None,
            listed: 0,
            shown: None,
        }
    }

    fn call(
        &self,
        name: &str,
        args: Value,
        then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static,
    ) {
        let (app, inbox, wake, name) = (
            self.app.clone(),
            self.inbox.clone(),
            self.wake.clone(),
            name.to_string(),
        );
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => {
                    taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await
                }
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    /// Keeps the choices in app data, letting go of where the Task Manager kept them.
    fn save_settings(&mut self) {
        // (The choices kept, read after this, would put back what was just chosen)
        self.settings_chosen = true;
        let patch = json!({ "set": { SETTINGS_KEY: self.settings.write() }, "remove": [OLD_SETTINGS_KEY] });
        self.call(
            "patch_app_data",
            json!({ "patch": patch, "screen": "native-processes" }),
            |result| match result {
                Ok(_) => Incoming::Due,
                Err(err) => Incoming::Failed(err),
            },
        );
    }

    fn pace_ms(&self) -> u64 {
        self.settings.pace
    }

    /// Reads the processes when it's time, while the panel is open, and the choices kept the first time.
    fn tick(&mut self) {
        self.open = true;
        if !self.settings_read {
            self.settings_read = true;
            self.call("get_app_data", json!({}), |result| match result {
                Ok(data) => Incoming::Settings(kept_settings(&data["data"])),
                Err(err) => Incoming::Failed(err),
            });
        }
        let pace = self.pace_ms();
        let waited = self
            .last_read
            .is_none_or(|last| pace > 0 && last.elapsed() >= Duration::from_millis(pace));
        if self.reading || !(self.due || waited) {
            return;
        }
        self.reading = true;
        self.due = false;
        self.call(
            "list_processes",
            json!({ "ports": true }),
            |result| match result {
                Ok(list) => Incoming::List(list),
                Err(err) => Incoming::ListFailed(err),
            },
        );
    }

    /// The rows shown, worked out again only when the list, the settings, the search or the second changed.
    fn rows(&mut self, now: u64) -> std::rc::Rc<Vec<Row>> {
        let wanted = RowsFor { listed: self.listed, settings: self.settings.clone(), search: self.search.clone(), now };
        match &self.shown {
            Some((made_for, rows)) if *made_for == wanted => rows.clone(),
            _ => {
                let made = std::rc::Rc::new(rows(&self.processes, &self.settings, &self.search, now));
                self.shown = Some((wanted, made.clone()));
                made
            }
        }
    }

    fn receive(&mut self, item: Incoming) {
        match item {
            Incoming::List(list) => {
                self.reading = false;
                self.last_read = Some(Instant::now());
                self.listed += 1;
                self.processes = list["processes"]
                    .as_array()
                    .map(|list| list.iter().filter_map(Process::from_value).collect())
                    .unwrap_or_default();
                self.machine = Machine {
                    cpu: list["cpu"].as_f64().unwrap_or(0.0),
                    cpu_count: list["cpuCount"].as_u64().unwrap_or(0),
                    memory_total: list["memoryTotal"].as_u64().unwrap_or(0),
                    memory_used: list["memoryUsed"].as_u64().unwrap_or(0),
                };
            }
            // (Not over a choice made here meanwhile: 2026-12-10, a pace or Tree chosen before the kept ones were read
            // was put back as they were)
            Incoming::Settings(value) => {
                if !value.is_null() && !self.settings_chosen {
                    self.settings = Settings::read(&value);
                }
            }
            Incoming::ListFailed(err) => {
                self.reading = false;
                self.last_read = Some(Instant::now());
                self.note = Some(err);
            }
            Incoming::Failed(err) => self.note = Some(err),
            Incoming::Done(text) => {
                self.note = Some(text);
                // What was stopped shows as gone at once.
                self.due = true;
            }
            Incoming::Due => self.due = true,
        }
    }

    /// Asks for a frame when the next read is due, while the panel is drawn (2026-12-10: a timer spawned after each
    /// read asked for one more read, and each read asked for by a change made, a stop or Refresh started another
    /// chain of them, so the list came to be read many times a pace, and timers ran on after the panel closed).
    fn schedule(&self, ui: &mut Ui) {
        let pace = self.pace_ms();
        if pace == 0 || self.reading {
            return;
        }
        if let Some(last) = self.last_read {
            let left = Duration::from_millis(pace).saturating_sub(last.elapsed());
            ui.ctx().request_repaint_after(left.as_secs_f64().max(0.02));
        }
    }

    /// The panel closed: the backend lets go of what it read.
    pub fn close(&mut self) {
        if self.open {
            self.open = false;
            self.call("close_processes", json!({}), |result| match result {
                Ok(_) => Incoming::Due,
                Err(err) => Incoming::Failed(err),
            });
        }
    }

    /// Copies the process's command.
    fn copy_command(&self, process: &Process) {
        let text = if process.command.is_empty() { process.name.clone() } else { process.command.clone() };
        self.call("copy_text", json!({ "text": text }), |result| match result {
            Ok(_) => Incoming::Done(String::from("Copied the command.")),
            Err(err) => Incoming::Failed(err),
        });
    }

    fn stop(&self, process: &Process, children: bool, force: bool) {
        let name = process.name.clone();
        let args = json!({ "pid": process.pid, "started": process.started, "children": children, "force": force });
        self.call("stop_process", args, move |result| match result {
            Ok(Value::String(text)) => Incoming::Done(text),
            Ok(_) => Incoming::Done(format!("Stopped {name}.")),
            Err(err) => Incoming::Failed(err),
        });
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let incoming = self
            .inbox
            .lock()
            .map(|mut inbox| std::mem::take(&mut *inbox))
            .unwrap_or_default();
        for item in incoming {
            self.receive(item);
        }
        self.tick();
        self.schedule(ui);
        let now = now_secs();
        // The header: Refresh at the right
        let pressed = crate::layout::screen_header(ui, "Processes", None, &[crate::widgets::Action::icon("Refresh", "refresh", "")]);
        ui.tooltip(&pressed[0], "Refresh now");
        if pressed[0].clicked() {
            self.due = true;
        }
        let mut changed = false;
        self.preset_ui(ui, &mut changed);
        // The search beside how often the list is read, as the web one's row
        let row_h = ui.theme().row_height;
        let row = ui.allocate(fabric_ui::vec2(ui.available_width(), row_h));
        let split = row.min.x + row.width() * 0.55;
        let search = fabric_ui::Rect::from_min_max(row.min, fabric_ui::vec2(split - 4.0, row.max.y));
        ui.child_ui(search, fabric_ui::Direction::Vertical).text_edit(&mut self.search, "Search name, command, folder, PID, or port");
        let pace_rect = fabric_ui::Rect::from_min_max(fabric_ui::vec2(split, row.min.y), row.max);
        {
            let mut pace_ui = ui.child_ui(pace_rect, fabric_ui::Direction::Vertical);
            let mut pace = PACES.iter().position(|(ms, _)| *ms == self.settings.pace).unwrap_or(1);
            let paces: Vec<&str> = PACES.iter().map(|pace| pace.1).collect();
            let r = pace_ui.combo("", &mut pace, &paces);
            pace_ui.access(&r, fabric_ui::Role::ComboBox, "Refresh");
            if r.changed() {
                self.settings.pace = PACES[pace].0;
                self.due = true;
                changed = true;
            }
        }
        ui.horizontal_wrapped(|ui| {
            let r = ui.selectable(self.settings.tree, "Tree");
            ui.tooltip(&r, "Show each process under the one that started it");
            if r.clicked() {
                self.settings.tree = !self.settings.tree;
                changed = true;
            }
        });
        ui.collapsing("Filter rules", false, |ui| self.rules_ui(ui, &mut changed));
        let rows = self.rows(now);
        if let Some(note) = self.note.clone()
            && crate::widgets::alert(ui, &note, "info", true)
        {
            self.note = None;
        }
        ui.wrapped_label(&summary(rows.len(), self.processes.len(), self.machine.cpu, self.machine.memory_used, self.machine.memory_total, self.settings.pace == 0));
        let chosen = self.chosen.and_then(|key| {
            rows.iter()
                .find(|row| (row.process.pid, row.process.started) == key)
                .map(|row| row.process.clone())
        });
        // The table's selection follows the process chosen, wherever it is now.
        match chosen
            .as_ref()
            .and_then(|process| rows.iter().position(|row| row.process == *process))
        {
            Some(index) if !self.selection.is_selected(index) || self.selection.len() != 1 => {
                self.selection.select_only(index)
            }
            None if !self.selection.is_empty() => self.selection.clear(),
            _ => {}
        }
        let (key, desc) = self.settings.sort();
        self.table_sort = Some(TableSort {
            column: key,
            direction: if desc {
                SortDirection::Descending
            } else {
                SortDirection::Ascending
            },
        });
        let columns: Vec<Column> = COLUMNS
            .iter()
            .map(|(id, title, width)| Column::new(id, title, *width))
            .collect();
        // The table fills what's left above How stopping works; the process chosen opens under its row
        let below = if self.settings.guide { 260.0 } else { 34.0 };
        let table_h = (ui.available_height() - below).max(ui.theme().row_height * 6.0);
        let (mut table_sort, mut selection) = (self.table_sort.take(), std::mem::take(&mut self.selection));
        let chosen_at = chosen.as_ref().and_then(|process| rows.iter().position(|row| row.process == *process));
        let mut details = |ui: &mut Ui| {
            if let Some(process) = &chosen {
                self.details_ui(ui, process, now);
            }
        };
        let response = ui.table_with_detail(
            "processes",
            ListOptions::new("Processes", rows.len()).height(table_h),
            &columns,
            &mut table_sort,
            &mut selection,
            |ui, cell| {
                let Some(row) = rows.get(cell.row) else {
                    return;
                };
                let p = &row.process;
                let text = match COLUMNS[cell.column].0 {
                    "name" if row.depth > 0 => {
                        format!("{}└ {}", "  ".repeat(row.depth - 1), p.name)
                    }
                    "name" => p.name.clone(),
                    "pid" => p.pid.to_string(),
                    "cpu" if p.cpu >= 10.0 => format!("{:.0}%", p.cpu),
                    "cpu" => format!("{:.1}%", p.cpu),
                    "memory" => bytes(p.memory),
                    "age" => age(now.saturating_sub(p.started)),
                    "ports" => p
                        .ports
                        .iter()
                        .map(u16::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                    _ => p.project.clone().unwrap_or_else(|| p.folder.clone()),
                };
                ui.label(&text);
            },
            chosen_at.map(|at| (at, &mut details as &mut dyn FnMut(&mut Ui))),
        );
        (self.table_sort, self.selection) = (table_sort, selection);
        if response.sort_changed {
            self.settings.sort = self.table_sort.as_ref().map(|sort| {
                (
                    sort.column.clone(),
                    sort.direction == SortDirection::Descending,
                )
            });
            changed = true;
        }
        self.chosen = self
            .selection
            .first()
            .and_then(|index| rows.get(index))
            .map(|row| (row.process.pid, row.process.started));
        let guide = ui.collapsing("How stopping works", self.settings.guide, |ui| {
            for (term, about) in [
                ("Stop", "Asks only this process to stop, as Ctrl+C would, so it can clean up. What it started may keep running."),
                ("Stop with children", "Asks it and everything under it to stop, the deepest first. The number counts all of them."),
                ("Force close", "Ends only this process at once, with no clean up. What it started keeps running."),
                ("Force close with children", "Ends it and everything under it at once, the deepest first, with no clean up."),
            ] {
                ui.label(term);
                ui.indent(|ui| ui.wrapped_label(about));
            }
            ui.wrapped_label("Try Stop first. A process left running after what started it ended shows as Orphaned. Rest the pointer on a button for more.");
        });
        if guide.open != self.settings.guide {
            self.settings.guide = guide.open;
            changed = true;
        }
        if changed {
            self.save_settings();
        }
        self.confirm_stop_ui(ui);
    }

    /// The question before a stop, as the web one asks it: who's stopped (and how many under it), and its command.
    fn confirm_stop_ui(&mut self, ui: &mut Ui) {
        let Some((process, children, force)) = self.confirm_stop.clone() else { return };
        let others = if children { descendants(&self.processes, process.pid).len() } else { 0 };
        let what = if others > 0 {
            format!("{} ({}) and the {others} process{} it started", process.name, process.pid, if others == 1 { "" } else { "es" })
        } else {
            format!("{} ({})", process.name, process.pid)
        };
        let question = if force { format!("Force close {what}? It ends at once, without saving or cleaning up.") } else { format!("Ask {what} to stop?") };
        let (title, confirm) = if force { ("Force Close", "Force Close") } else { ("Stop Process", "Stop") };
        let mut open = true;
        let mut go = false;
        ui.dialog(&mut open, title, |ui| {
            ui.wrapped_label(&question);
            ui.wrapped_label(if process.command.is_empty() { &process.name } else { &process.command });
            let (cancel, stop) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[crate::widgets::Action::new(confirm, if force { "danger" } else { "primary" })]);
            if cancel {
                self.confirm_stop = None;
            }
            if stop[0].clicked() {
                go = true;
            }
        });
        if !open {
            self.confirm_stop = None;
        }
        if go {
            self.confirm_stop = None;
            self.stop(&process, children, force);
        }
    }

    /// The process chosen, as the web one shows it under its row: what it runs, where, since when, what started it
    /// and what it started, and how to stop it.
    fn details_ui(&mut self, ui: &mut Ui, process: &Process, now: u64) {
        let below = descendants(&self.processes, process.pid);
        let parent = process.parent.and_then(|pid| self.processes.iter().find(|p| p.pid == pid)).cloned();
        let children: Vec<Process> = self.processes.iter().filter(|p| p.parent == Some(process.pid)).cloned().collect();
        let bg = ui.theme().group_bg;
        let mut select = None;
        ui.frame(bg, 8.0, |ui| {
            let line = |ui: &mut Ui, term: &str, value: &str| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(term);
                    ui.wrapped_label(value);
                });
            };
            line(ui, "Command", if process.command.is_empty() { &process.name } else { &process.command });
            if !process.exe.is_empty() {
                line(ui, "Program", &process.exe);
            }
            let folder = match &process.project {
                Some(project) => format!("{} ({project})", if process.folder.is_empty() { "Unknown" } else { &process.folder }),
                None => if process.folder.is_empty() { String::from("Unknown") } else { process.folder.clone() },
            };
            line(ui, "Folder", &folder);
            line(ui, "Started", &format!("{} ago", age(now.saturating_sub(process.started))));
            let mut status = process.status.clone();
            for (on, label) in [(process.terminal, "Terminal"), (process.orphan, "Orphaned")] {
                if on {
                    status.push_str(&format!(", {label}"));
                }
            }
            line(ui, "Status", &status);
            if !process.ports.is_empty() {
                line(ui, "Ports", &process.ports.iter().map(u16::to_string).collect::<Vec<_>>().join(", "));
            }
            ui.horizontal_wrapped(|ui| {
                ui.label("Started by");
                match (&parent, process.parent) {
                    (Some(p), _) => {
                        if crate::widgets::link(ui, &format!("{} ({})", p.name, p.pid)).clicked() {
                            select = Some((p.pid, p.started));
                        }
                    }
                    (None, Some(pid)) => {
                        ui.label(&format!("Process {pid}, which is not yours"));
                    }
                    (None, None) => {
                        ui.label("A process that has ended");
                    }
                }
            });
            if !children.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label("It started");
                    for child in &children {
                        if crate::widgets::link(ui, &format!("{} ({})", child.name, child.pid)).clicked() {
                            select = Some((child.pid, child.started));
                        }
                    }
                    if below.len() > children.len() {
                        ui.label(&format!("and {} below them", below.len() - children.len()));
                    }
                });
            }
            // Its actions at the right: Copy command, the force closes, then the stops (Stop, the gentlest, last);
            // none of them red, and each asking first
            let stop_all = format!("Stop with children ({})", below.len() + 1);
            let force_all = format!("Force close with children ({})", below.len() + 1);
            let mut actions = vec![crate::widgets::Action::icon("Copy command", "copy", "")];
            if !below.is_empty() {
                actions.push(crate::widgets::Action::new(&force_all, ""));
            }
            actions.push(crate::widgets::Action::new("Force close", ""));
            if !below.is_empty() {
                actions.push(crate::widgets::Action::new(&stop_all, ""));
            }
            actions.push(crate::widgets::Action::icon("Stop", "stop", ""));
            let pressed = crate::widgets::action_row(ui, |_| {}, &actions).1;
            for (action, r) in actions.iter().zip(&pressed) {
                if !r.clicked() {
                    continue;
                }
                match action.text {
                    "Copy command" => self.copy_command(process),
                    "Force close" => self.confirm_stop = Some((process.clone(), false, true)),
                    "Stop" => self.confirm_stop = Some((process.clone(), false, false)),
                    text if text == force_all => self.confirm_stop = Some((process.clone(), true, true)),
                    _ => self.confirm_stop = Some((process.clone(), true, false)),
                }
            }
            ui.tooltip(&pressed[0], "Copy the command");
        });
        if let Some(key) = select {
            self.chosen = Some(key);
        }
    }

    /// The filter chosen, across the tool as the web one's list is.
    fn preset_ui(&mut self, ui: &mut Ui, changed: &mut bool) {
        let mut ids: Vec<String> = PRESETS.iter().map(|preset| preset.id.to_string()).collect();
        let mut names: Vec<String> = PRESETS
            .iter()
            .map(|preset| preset.name.to_string())
            .collect();
        for saved in &self.settings.saved {
            ids.push(format!("saved:{}", saved.name));
            names.push(format!("Saved: {}", saved.name));
        }
        ids.push(String::from("custom"));
        names.push(String::from("Custom"));
        let mut at = ids
            .iter()
            .position(|id| *id == self.settings.filter)
            .unwrap_or(ids.len() - 1);
        let labels: Vec<&str> = names.iter().map(String::as_str).collect();
        {
            let r = ui.combo("", &mut at, &labels);
            ui.access(&r, fabric_ui::Role::ComboBox, "Filter");
            if r.changed() {
                self.settings.filter = ids[at].clone();
                self.settings.sort = None;
                self.save_name = self
                    .settings
                    .filter
                    .strip_prefix("saved:")
                    .unwrap_or_default()
                    .to_string();
                *changed = true;
            }
        }
    }
    /// The filter's rules, under Filter rules: a preset's described, with Copy to Custom, and a custom or saved
    /// filter's to change.
    fn rules_ui(&mut self, ui: &mut Ui, changed: &mut bool) {
        if let Some(preset) = self.settings.preset() {
            ui.weak(preset.title);
            if ui.button("Copy to Custom").clicked() {
                self.settings.copy_to_custom();
                *changed = true;
            }
            return;
        }
        let Some(filter) = self.settings.edited() else {
            return;
        };
        let mut any = filter.any as usize;
        ui.horizontal(|ui| {
            ui.label("Show processes matching");
            if ui.segmented(&mut any, &["all", "any"]).changed() {
                filter.any = any == 1;
                *changed = true;
            }
            ui.label("of these rules");
        });
        let field_names: Vec<&str> = FIELDS.iter().map(|(_, label, _)| *label).collect();
        let mut remove = None;
        // Each rule a row of its own, as the web one's: the field, its test, and its value, then Remove; each choice
        // given its share of the row (a combo left to itself takes the whole row)
        let row_h = ui.theme().row_height;
        for (index, rule) in filter.rules.iter_mut().enumerate() {
            let row = ui.allocate(fabric_ui::vec2(ui.available_width(), row_h));
            let cell = |from: f32, to: f32| fabric_ui::Rect::from_min_max(fabric_ui::vec2(row.min.x + from, row.min.y), fabric_ui::vec2(row.min.x + to - 4.0, row.max.y));
            let room = (row.width() - row_h).max(0.0);
            let (field_cell, test_cell, value_cell) = (cell(0.0, room * 0.34), cell(room * 0.34, room * 0.6), cell(room * 0.6, room));
            let remove_cell = fabric_ui::Rect::from_min_max(fabric_ui::vec2(row.max.x - row_h, row.min.y), row.max);
            let mut field = FIELDS.iter().position(|(id, _, _)| *id == rule.field).unwrap_or(0);
            {
                let mut cell_ui = ui.child_ui(field_cell, fabric_ui::Direction::Vertical);
                let r = cell_ui.combo("", &mut field, &field_names);
                cell_ui.access(&r, fabric_ui::Role::ComboBox, &format!("Field {}", index + 1));
                if r.changed() {
                    let kind = FIELDS[field].2;
                    *rule = Rule::new(FIELDS[field].0, filters::operators(kind)[0].0, if kind == FieldKind::Kind { "terminal" } else { "" });
                    *changed = true;
                }
            }
            let kind = filters::field_kind(&rule.field).unwrap_or(FieldKind::Text);
            let ops = filters::operators(kind);
            let op_names: Vec<&str> = ops.iter().map(|(_, label)| *label).collect();
            let mut op = ops.iter().position(|(id, _)| *id == rule.op).unwrap_or(0);
            {
                let mut cell_ui = ui.child_ui(test_cell, fabric_ui::Direction::Vertical);
                let r = cell_ui.combo("", &mut op, &op_names);
                cell_ui.access(&r, fabric_ui::Role::ComboBox, &format!("Test {}", index + 1));
                if r.changed() {
                    rule.op = ops[op].0.to_string();
                    *changed = true;
                }
            }
            {
                let mut cell_ui = ui.child_ui(value_cell, fabric_ui::Direction::Vertical);
                if kind == FieldKind::Kind {
                    let kind_names: Vec<&str> = KINDS.iter().map(|(_, label)| *label).collect();
                    let mut which = KINDS.iter().position(|(id, _)| *id == rule.value).unwrap_or(0);
                    let r = cell_ui.combo("", &mut which, &kind_names);
                    cell_ui.access(&r, fabric_ui::Role::ComboBox, &format!("Kind {}", index + 1));
                    if r.changed() {
                        rule.value = KINDS[which].0.to_string();
                        *changed = true;
                    }
                } else if !matches!(rule.op.as_str(), "set" | "unset") && cell_ui.text_edit(&mut rule.value, "Value").changed() {
                    *changed = true;
                }
            }
            if crate::icons::button(&mut ui.child_ui(remove_cell, fabric_ui::Direction::Vertical), "xmark", row_h - 6.0, &format!("Remove rule {}", index + 1)).clicked() {
                remove = Some(index);
            }
            ui.add_space(4.0);
        }
        if let Some(index) = remove {
            filter.rules.remove(index);
            *changed = true;
        }
        let mut save = false;
        let mut delete = false;
        let saved_chosen = self.settings.filter.starts_with("saved:");
        let add = ui.button("Add Rule").clicked();
        // The name beside Save Filter (and Delete Filter), the name taking what's left of the row
        let row = ui.allocate(fabric_ui::vec2(ui.available_width(), row_h));
        let buttons = if saved_chosen { 230.0 } else { 110.0 };
        let name_rect = fabric_ui::Rect::from_min_max(row.min, fabric_ui::vec2((row.max.x - buttons).max(row.min.x), row.max.y));
        ui.child_ui(name_rect, fabric_ui::Direction::Vertical).text_edit(&mut self.save_name, "Name to save it as");
        let buttons_rect = fabric_ui::Rect::from_min_max(fabric_ui::vec2(name_rect.max.x + 6.0, row.min.y), row.max);
        ui.child_ui(buttons_rect, fabric_ui::Direction::Vertical).horizontal(|ui| {
            // (Save Filter last, at the right)
            delete = saved_chosen && ui.button("Delete Filter").clicked();
            save = ui.button("Save Filter").clicked();
        });
        if add && let Some(filter) = self.settings.edited() {
            filter.rules.push(Rule::new("name", "contains", ""));
            *changed = true;
        }
        if save {
            match self.settings.save_as(&self.save_name) {
                Ok(()) => {
                    self.note = Some(format!("Saved the filter {}.", self.save_name.trim()));
                    *changed = true;
                }
                Err(err) => self.note = Some(err),
            }
        }
        if delete {
            self.confirm_delete_filter = true;
        }
        if self.confirm_delete_filter {
            let mut open = true;
            let name = self.settings.filter.strip_prefix("saved:").unwrap_or_default().to_string();
            let answer = ui.confirm_dialog(&mut open, "Delete Filter", &format!("Delete the saved filter {name}? The processes it shows aren't touched."), "Delete Filter", "Cancel");
            if answer == Some(true) {
                self.settings.delete_saved();
                *changed = true;
            }
            if answer.is_some() || !open {
                self.confirm_delete_filter = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recording's made-up processes are what Processes lists, and what Stop stops (never the computer's);
    /// another app's list is the computer's still.
    #[tokio::test(flavor = "multi_thread")]
    async fn made_up_processes_are_listed_and_stopped_in_place_of_the_computers() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::shell_view::testing::show_processes(&app, crate::demo::processes(100_000, "/p")).unwrap();
        let call = |name: &'static str, args: serde_json::Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, taskproxy::commands::Args::new(args).unwrap()).await.unwrap() }
        };
        let pids = |list: &serde_json::Value| list["processes"].as_array().unwrap().iter().map(|p| p["pid"].as_u64().unwrap()).collect::<Vec<_>>();
        let listed = call("list_processes", serde_json::json!({ "ports": true })).await;
        assert_eq!(pids(&listed), [1000, 1100, 1150, 1200, 1210, 1220, 1230, 1300, 1310, 1400, 1410]);
        call("stop_process", serde_json::json!({ "pid": 1300, "started": 74_000, "children": true, "force": false })).await;
        let listed = call("list_processes", serde_json::json!({ "ports": true })).await;
        assert!(!pids(&listed).iter().any(|p| *p == 1300 || *p == 1310));
    }
    use fabric_ui::{Harness, Role};

    fn manager() -> (Processes, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(
            Ok(dir.path().to_path_buf()),
            crate::host::TestHost::default(),
        );
        (Processes::new(app, Arc::new(|| {})), dir)
    }

    fn process(pid: u32, name: &str, more: Value) -> Value {
        let mut value = json!({ "pid": pid, "parent": 1, "name": name, "command": name, "folder": "/home/me", "status": "Run", "started": 1000, "cpu": 1.0, "memory": 100 * 1024 * 1024, "ports": [], "terminal": false, "orphan": false, "taskProxy": false, "project": null });
        if let (Some(value), Value::Object(more)) = (value.as_object_mut(), more) {
            value.extend(more);
        }
        value
    }

    fn list() -> Value {
        json!({
            "processes": [
                process(10, "vite", json!({ "terminal": true, "ports": [5173], "cpu": 12.5, "project": "Web" })),
                process(11, "cargo", json!({ "terminal": true, "cpu": 40.0, "started": 4000 })),
                process(12, "node", json!({ "orphan": true, "ports": [3000], "memory": 900 * 1024 * 1024 })),
                process(13, "taskproxy", json!({ "taskProxy": true })),
                process(14, "esbuild", json!({ "parent": 10, "terminal": true })),
            ],
            "cpu": 23.0, "cpuCount": 16, "memoryTotal": 32u64 * 1024 * 1024 * 1024, "memoryUsed": 8u64 * 1024 * 1024 * 1024,
        })
    }

    fn names(manager: &Processes, now: u64) -> Vec<String> {
        rows(&manager.processes, &manager.settings, &manager.search, now)
            .into_iter()
            .map(|row| format!("{}{}", "-".repeat(row.depth), row.process.name))
            .collect()
    }

    #[test]
    fn each_preset_shows_its_processes_sorted_as_the_web_task_manager_does() {
        let (mut manager, _dir) = manager();
        manager.receive(Incoming::List(list()));
        manager.settings.tree = false;
        let show = |manager: &mut Processes, id: &str| {
            manager.settings.filter = id.into();
            names(manager, 5000)
        };
        assert_eq!(
            show(&mut manager, "terminal"),
            vec!["cargo", "esbuild", "vite"]
        );
        assert_eq!(show(&mut manager, "orphan"), vec!["node"]);
        assert_eq!(show(&mut manager, "listening"), vec!["node", "vite"]);
        assert_eq!(show(&mut manager, "cpu"), vec!["cargo", "vite"]);
        assert_eq!(show(&mut manager, "memory"), vec!["node"]);
        assert_eq!(show(&mut manager, "taskproxy"), vec!["taskproxy"]);
        // Started in the last hour: cargo started 1000 seconds before now, the others 4000.
        assert_eq!(show(&mut manager, "recent"), vec!["cargo"]);
        manager.settings.sort = Some((String::from("pid"), true));
        assert_eq!(
            show(&mut manager, "all"),
            vec!["esbuild", "taskproxy", "node", "cargo", "vite"]
        );
        assert_eq!(manager.machine.cpu_count, 16);
    }

    #[test]
    fn the_tree_puts_each_process_under_the_nearest_one_above_it_shown_and_the_search_narrows() {
        let (mut manager, _dir) = manager();
        manager.receive(Incoming::List(list()));
        assert!(manager.settings.tree);
        assert_eq!(names(&manager, 5000), vec!["cargo", "vite", "-esbuild"]);
        manager.search = String::from("5173");
        assert_eq!(names(&manager, 5000), vec!["vite"]);
        assert_eq!(descendants(&manager.processes, 10), vec![14]);
        assert_eq!(descendants(&manager.processes, 1).len(), 5);
    }

    /// Another command's failure, such as a stop refused, doesn't end the list's read: only the list's own answer
    /// does, so a second read never starts while one is going (2026-12-09).
    #[test]
    fn another_commands_failure_leaves_the_lists_read_going() {
        let (mut manager, _dir) = manager();
        manager.reading = true;
        manager.receive(Incoming::Failed(String::from("Couldn't stop it")));
        assert!(manager.reading, "the read is still going");
        assert_eq!(manager.note.as_deref(), Some("Couldn't stop it"));
        manager.receive(Incoming::ListFailed(String::from("Couldn't read")));
        assert!(!manager.reading && manager.last_read.is_some());
    }

    /// The rows are worked out from the list once, not every frame (at most again as the clock passes a second, which
    /// ages count), and again when the search changes (2026-12-06: every frame filtered, sorted and copied the list).
    #[test]
    fn the_rows_are_worked_out_when_something_changes_not_every_frame() {
        let (mut manager, _dir) = manager();
        manager.settings_read = true;
        manager.receive(Incoming::List(list()));
        manager.reading = true;
        let manager = std::rc::Rc::new(std::cell::RefCell::new(manager));
        let drawn = manager.clone();
        let mut panel = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        panel.set_size(fabric_ui::vec2(900.0, 1200.0)).step();
        let made = ROWS_MADE.with(|n| n.get());
        for _ in 0..5 {
            panel.step();
        }
        assert!(ROWS_MADE.with(|n| n.get()) - made <= 1, "worked out every frame");
        manager.borrow_mut().search = String::from("esbuild");
        panel.step();
        let shown = |name: &str| panel.all(Role::Label).iter().any(|n| n.label.ends_with(name));
        assert!(shown("esbuild"));
        assert!(!shown("cargo"), "the search narrows what's shown");
    }

    /// Every rule's choices show, each where it can be used, and Save Filter shows beside the name: a combo left to
    /// itself took the whole row, which left each rule's Test with no room and pushed Save Filter out of the panel.
    #[test]
    fn each_rules_choices_and_save_filter_show_in_a_narrow_panel() {
        let (mut manager, _dir) = manager();
        manager.settings_read = true;
        manager.reading = true;
        manager.receive(Incoming::List(list()));
        manager.reading = true;
        manager.settings.filter = String::from("listening");
        let manager = std::rc::Rc::new(std::cell::RefCell::new(manager));
        let drawn = manager.clone();
        let mut panel = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        panel.set_size(fabric_ui::vec2(360.0, 1200.0)).step();
        panel.click(Role::Button, "Filter rules").step();
        panel.click(Role::Button, "Copy to Custom").step();
        panel.click(Role::Button, "Add Rule").step();
        panel.step();
        let shown = |role: Role, label: &str| {
            let rect = panel.get(role, label).rect;
            assert!(rect.max.x > rect.min.x && rect.min.x >= 0.0 && rect.max.x <= 360.0, "{label} isn't shown where it can be used: {rect:?}");
            rect
        };
        for n in 1..=2 {
            let (field, test) = (shown(Role::ComboBox, &format!("Field {n}")), shown(Role::ComboBox, &format!("Test {n}")));
            let remove = shown(Role::Button, &format!("Remove rule {n}"));
            assert!(field.max.x <= test.min.x && test.max.x <= remove.min.x, "rule {n}'s choices overlap");
        }
        shown(Role::ComboBox, "Kind 1");
        shown(Role::TextInput, "Value");
        let name = shown(Role::TextInput, "Name to save it as");
        let save = shown(Role::Button, "Save Filter");
        assert!(name.max.x <= save.min.x);
    }

    #[test]
    fn sizes_and_ages_are_said_as_the_web_one_says_them() {
        assert_eq!(bytes(512 * 1024), "512 KB");
        assert_eq!(bytes(5 * 1024 * 1024 + 512 * 1024), "5.5 MB");
        assert_eq!(bytes(300 * 1024 * 1024), "300 MB");
        assert_eq!(bytes(3 * 1024 * 1024 * 1024), "3.0 GB");
        assert_eq!(age(42), "42s");
        assert_eq!(age(125), "2m");
        assert_eq!(age(3 * 3600 + 120), "3h 2m");
        assert_eq!(age(2 * 86400 + 3600), "2d 1h");
    }

    /// The next read is a frame asked for when it's due, not a timer spawned after each read: each read asked for by a
    /// change, a stop or Refresh started another chain of timers, so the list was read again and again.
    #[test]
    fn the_next_read_is_a_frame_asked_for_not_a_timer_after_each_read() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let mut manager = Processes::new(app, wake.clone());
        (manager.open, manager.settings_read, manager.settings.pace) = (true, true, 1000);
        for _ in 0..3 {
            manager.reading = true;
            manager.receive(Incoming::List(list()));
        }
        assert_eq!(Arc::strong_count(&wake), 2, "no timer holds a waker: only the manager's and this one");
        // (Read just now, so not due yet)
        manager.due = false;
        let mut panel = Harness::new(move |ui| manager.ui(ui));
        panel.set_size(fabric_ui::vec2(900.0, 1200.0));
        let asked = panel.step().repaint_after;
        assert!(asked.is_some_and(|after| after <= 1.0), "a frame asked for when the next read is due: {asked:?}");
    }

    /// A choice made before the kept ones are read isn't put back by them.
    #[test]
    fn the_choices_kept_dont_land_over_one_made_meanwhile() {
        let (mut manager, _dir) = manager();
        manager.settings.tree = false;
        manager.save_settings();
        manager.receive(Incoming::Settings(json!({ "filter": "orphan", "tree": true })));
        assert!(!manager.settings.tree && manager.settings.filter == "terminal", "{:?}", manager.settings);
    }

    #[test]
    fn choices_kept_in_app_data_are_used() {
        let (mut manager, _dir) = manager();
        manager.receive(Incoming::Settings(
            json!({ "filter": "orphan", "pace": 5000, "tree": false }),
        ));
        manager.receive(Incoming::List(list()));
        assert_eq!(names(&manager, 5000), vec!["node"]);
        assert_eq!(manager.settings.pace, 5000);
    }

    /// Processes was the Task Manager: choices it kept under `app-task-manager` (saved filters too) are read when
    /// `app-processes` isn't set, and saved under `app-processes` with the old key removed.
    #[tokio::test(flavor = "multi_thread")]
    async fn choices_the_task_manager_kept_carry_over_to_processes() {
        taskproxy::shell_view::testing::use_throwaway_key();
        let (mut manager, _dir) = manager();
        let app = manager.app.clone();
        let call = |name: &'static str, args: Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, Args::new(args).unwrap()).await.unwrap() }
        };
        call("get_app_data", json!({})).await;
        let old = json!({ "filter": "saved:Mine", "pace": 5000, "saved": [{ "name": "Mine", "match": "all", "rules": [{ "field": "name", "op": "contains", "value": "node" }] }] });
        call("patch_app_data", json!({ "patch": { "set": { OLD_SETTINGS_KEY: old } }, "screen": "test" })).await;
        let changes: Arc<Mutex<Vec<Value>>> = Arc::default();
        {
            let changes = changes.clone();
            taskproxy::events::listen(&app, move |event, payload| {
                if event == "data-changed" {
                    changes.lock().unwrap().push(payload.clone());
                }
            });
        }
        // Read as the panel reads them when it first shows
        manager.tick();
        let read = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let incoming = std::mem::take(&mut *manager.inbox.lock().unwrap());
                let settings = incoming.into_iter().find_map(|item| match item {
                    Incoming::Settings(value) => Some(value),
                    _ => None,
                });
                if let Some(value) = settings {
                    break value;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the kept choices are read");
        manager.receive(Incoming::Settings(read));
        assert_eq!((manager.settings.filter.as_str(), manager.settings.pace), ("saved:Mine", 5000));
        assert_eq!(manager.settings.saved.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Mine"]);
        // Saved under the new key, the old one let go
        manager.save_settings();
        let saved = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let found = changes.lock().unwrap().iter().any(|patch: &Value| {
                    patch["set"][SETTINGS_KEY]["saved"][0]["name"] == json!("Mine") && patch["remove"].as_array().is_some_and(|r| r.contains(&json!(OLD_SETTINGS_KEY)))
                });
                if found {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await;
        assert!(saved.is_ok(), "saved as app-processes, app-task-manager removed");
        // Once `app-processes` is set, it's what's read, whatever the old key holds
        let both = json!({ SETTINGS_KEY: { "filter": "all" }, OLD_SETTINGS_KEY: { "filter": "orphan" } });
        assert_eq!(kept_settings(&both)["filter"], "all");
        assert!(kept_settings(&json!({})).is_null());
    }

    #[test]
    fn the_summary_says_how_many_match_as_the_web_one_does() {
        assert_eq!(summary(5, 5, 4.5, 2048, 4096, false), "5 processes. CPU 4.5%, memory 2 KB of 4 KB.");
        assert!(summary(2, 5, 50.0, 0, 0, true).ends_with(". Paused."));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_panel_lists_processes_keeps_its_choices_and_says_what_stopping_one_did() {
        let (manager, _dir) = manager();
        let app = manager.app.clone();
        let changes: Arc<Mutex<Vec<Value>>> = Arc::default();
        {
            let changes = changes.clone();
            taskproxy::events::listen(&app, move |event, payload| {
                if event == "data-changed" {
                    // The patch's fields are the event's own (`DataChanged` flattens it).
                    changes.lock().unwrap().push(payload.clone());
                }
            });
        }
        let manager = std::rc::Rc::new(std::cell::RefCell::new(manager));
        // The list as the services read it, without reading the machine's own.
        manager.borrow_mut().settings_read = true;
        manager.borrow_mut().reading = true;
        manager.borrow_mut().receive(Incoming::List(list()));
        manager.borrow_mut().reading = true;
        let drawn = manager.clone();
        let mut panel = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        panel.set_size(fabric_ui::vec2(640.0, 900.0)).step();
        assert!(panel.query(Role::Label, "3 of 5 processes match. CPU 23%, memory 8.0 GB of 32.0 GB.").is_some());
        assert!(panel.query(Role::Button, "Stop").is_none());
        panel.click_label("vite").step();
        assert_eq!(manager.borrow().chosen, Some((10, 1000)));
        assert!(
            panel
                .query(Role::Button, "Stop with children (2)")
                .is_some()
        );
        // The Tree choice is kept in app data, as the web one keeps it.
        panel.click(Role::ToggleButton, "Tree").step();
        // A process the services can't find to stop: they say why, and the panel says it.
        // (It asks first, as the web one does: Cancel leaves it, Stop in the question goes on)
        panel.click(Role::Button, "Stop").step();
        panel.step();
        panel.get(Role::Dialog, "Stop Process");
        panel.click(Role::Button, "Cancel").step();
        assert!(manager.borrow().confirm_stop.is_none() && manager.borrow().note.is_none());
        panel.click(Role::Button, "Stop").step();
        panel.step();
        let confirm = panel.all(Role::Button).into_iter().rfind(|b| b.label == "Stop").expect("the question's Stop");
        panel.click_at(confirm.rect.center()).step();
        tokio::time::timeout(Duration::from_secs(60), async {
            while manager.borrow().note.is_none() {
                panel.step();
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the services' answer to Stop arrives");
        panel.step();
        let note = manager.borrow().note.clone().unwrap();
        assert!(panel.query(Role::Label, &note).is_some(), "{note}");
        // Kept in app data, as the change the save sends every screen says. (Read back, app data would come from
        // the saved file, which needs the system's keychain: a test never reads it.)
        let kept = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let found = changes
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|patch: &Value| patch["set"][SETTINGS_KEY]["tree"] == json!(false));
                if found {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await;
        assert!(kept.is_ok(), "the Tree choice is kept in app data");
    }
}
