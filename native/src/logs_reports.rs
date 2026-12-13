//! Logs' Search and Reports tab (a child of `logs.rs`): the project's indexed sources (`taskproxy::services::log_reports`)
//! searched by words and `field:value`, counted by a field and over time (a bar chart; a bar narrows the search to
//! it), the newest entries listed, every one exported as CSV, and a search saved as a report (a chip; named, renamed
//! and deleted in a dialog) in `.taskproxy/logs/reports.json`. An entry naming a file of the project (`file`) opens it in Files.

use super::{Incoming, Level, Logs, SINCE};
use fabric_ui::widgets::{ChartBar, ListOptions, Selection};
use fabric_ui::{Rect, Role, Sense, Ui, vec2};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use taskproxy::services::log_reports::{Query, Report, Reports};

/// How often the index is asked how it's going (and started, for sources newly marked).
const INDEX_EVERY: Duration = Duration::from_secs(2);
/// How often a search is asked again, for entries indexed since.
const REFRESH_EVERY: Duration = Duration::from_secs(4);
/// How long typing rests before the search is asked.
const TYPING: Duration = Duration::from_millis(300);
const BUCKETS: [(&str, &str); 5] = [("Not over time", ""), ("By hour", "hour"), ("By day", "day"), ("By week", "week"), ("By month", "month")];
/// The most counts listed under the chart.
const MOST_GROUPS: usize = 30;

/// The tab's state.
#[derive(Default)]
pub struct Search {
    /// The project it's for.
    project: Option<String>,
    pub query: Query,
    /// The query last asked, and whether its answer is awaited.
    pub(super) asked: Option<Query>,
    asking: bool,
    asked_at: Option<Instant>,
    /// How many entries the index had when it was asked.
    asked_entries: u64,
    changed_at: Option<Instant>,
    /// The search's answer, shared with each frame that draws it (it can hold 2,000 entries of 32 KB each).
    pub answer: Option<Result<std::rc::Rc<Value>, String>>,
    /// How each indexed source is going.
    pub status: Vec<Value>,
    indexing: bool,
    index_at: Option<Instant>,
    pub saved: Option<Result<Reports, String>>,
    /// The reports file's saves (each with what to say once saved), against the copy read (`save_conflict`).
    saves: crate::save_conflict::Saves<(Reports, String)>,
    /// A save failed: the reports are read again, in place of the change that wasn't saved.
    pub(super) read_again: bool,
    /// The report dialog, while open: the report edited (None: the search saved as a new one) and the name typed.
    pub report_form: Option<(Option<String>, String)>,
    /// The bar the search is narrowed to, by name.
    pub narrowed: Option<String>,
    selection: Selection,
    version: u64,
    confirm_remove: Option<String>,
}

/// How many entries the indexed sources have.
fn indexed_entries(status: &[Value]) -> u64 {
    status.iter().filter_map(|s| s["entries"].as_u64()).sum()
}

/// An entry's time as written: `2026-12-07 10:15:23`.
fn when(t: i64) -> String {
    chrono::DateTime::from_timestamp_millis(t).map(|t| t.naive_utc().format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default()
}

/// An entry's fields from an answer.
fn fields(entry: &Value) -> Vec<(String, String)> {
    entry["fields"].as_array().into_iter().flatten().filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_str()?.to_string()))).collect()
}

/// What an entry's row says: its time, its short fields (`app=shop to=pat@…`), then its message's first line.
pub fn summary(entry: &Value) -> String {
    let fields = fields(entry);
    let skip = ["message", "msg", "date", "time", "timestamp", "@timestamp", "ts", "thread", "more", "level"];
    let short: Vec<String> = fields.iter().filter(|(k, v)| !skip.contains(&k.as_str()) && !v.is_empty() && v.len() <= 60).map(|(k, v)| format!("{k}={v}")).collect();
    let message = fields.iter().find(|(k, _)| k == "message" || k == "msg").map(|(_, v)| v.as_str()).unwrap_or_else(|| entry["text"].as_str().unwrap_or_default());
    let first = message.lines().next().unwrap_or_default();
    let mut out = when(entry["t"].as_i64().unwrap_or(0));
    for part in short.iter().map(String::as_str).chain(std::iter::once(first)).filter(|p| !p.is_empty()) {
        out.push_str("   ");
        out.push_str(part);
    }
    out
}

/// A term finding entries whose `field` is `value` (Logs' counts and Parts' log values both drill in with it), quoted
/// when it has spaces or quotes, a quote in it written twice as the search reads it (2026-12-09: a quote was written as
/// is here and taken out in Parts, so a value with quotes found nothing).
pub fn term(field: &str, value: &str) -> String {
    if value == "(none)" {
        return format!("-{field}:*");
    }
    if value.contains(|c: char| c.is_whitespace() || c == '"') { format!("{field}=\"{}\"", value.replace('"', "\"\"")) } else { format!("{field}={value}") }
}

impl Search {
    /// The saved reports read, with their file's hash: shown, unless a save of the screen's is on its way or refused.
    pub(super) fn read(&mut self, result: Result<(Reports, String), String>) {
        if self.saves.saving() || self.saves.conflict.is_some() {
            return;
        }
        if let Ok((_, hash)) = &result {
            self.saves.read(hash);
        }
        self.saved = Some(result.map(|(reports, _)| reports));
    }

    /// A save's answer (the file's new hash): `said` once saved, why not in `note`, a refusal kept as the conflict.
    /// The save that waited for it, to send now.
    pub(super) fn answered(&mut self, result: Result<String, String>, said: String, note: &mut Option<(String, &'static str)>) -> Option<(Reports, String, bool, String)> {
        match self.saves.answered(result) {
            crate::save_conflict::Answered::Saved(Some(((reports, said), base, force))) => Some((reports, base, force, said)),
            crate::save_conflict::Answered::Saved(None) => {
                *note = Some((said, "success"));
                None
            }
            crate::save_conflict::Answered::Conflict => None,
            crate::save_conflict::Answered::Failed(err) => {
                *note = Some((format!("The reports couldn't be saved: {err}"), "danger"));
                self.read_again = true;
                None
            }
        }
    }
}

impl Logs {
    /// Starts again for the project open now.
    pub(super) fn search_for_project(&mut self) {
        if self.search.project == self.project {
            return;
        }
        self.search = Search { project: self.project.clone(), ..Default::default() };
        self.ask_reports();
    }

    /// Asks for the open project's saved reports.
    pub(super) fn ask_reports(&self) {
        if self.project.is_some() {
            let project = self.project.clone();
            self.call("logs_reports", json!({}), move |r| {
                Incoming::Reports(
                    project,
                    r.and_then(|v| {
                        let hash = v["hash"].as_str().unwrap_or(crate::save_conflict::NO_FILE).to_string();
                        serde_json::from_value(v).map(|reports| (reports, hash)).map_err(|e| e.to_string())
                    }),
                )
            });
        }
    }

    /// Asks the index how it's going, starting what's newly marked, every `INDEX_EVERY`.
    fn poll_index(&mut self) {
        if self.search.indexing || self.search.index_at.is_some_and(|at| at.elapsed() < INDEX_EVERY) {
            return;
        }
        self.search.indexing = true;
        self.search.index_at = Some(Instant::now());
        let offset = crate::clock::now().offset().local_minus_utc() as i64 / 60;
        let project = self.project.clone();
        self.call("logs_index", json!({ "offset": offset }), move |r| Incoming::Index(project, r));
    }

    /// Asks the search when it changed and typing has rested, or again every `REFRESH_EVERY`.
    fn poll_search(&mut self) {
        let s = &self.search;
        let changed = s.asked.as_ref() != Some(&s.query) && s.changed_at.is_none_or(|at| at.elapsed() >= TYPING);
        // (Again only once the index has more, so a search isn't read again for nothing)
        let stale = s.asked_at.is_some_and(|at| at.elapsed() >= REFRESH_EVERY) && s.asked_entries != indexed_entries(&s.status);
        if s.asking || !(changed || stale) {
            return;
        }
        let query = s.query.clone();
        self.search.asking = true;
        self.search.asked = Some(query.clone());
        self.search.asked_at = Some(Instant::now());
        self.search.asked_entries = indexed_entries(&self.search.status);
        let (sent, project) = (query.clone(), self.project.clone());
        self.call("logs_query", json!({ "query": query }), move |r| Incoming::Answer(project, sent, r));
    }

    pub(super) fn take_answer(&mut self, query: Query, result: Result<Value, String>) {
        self.search.asking = false;
        if Some(&query) != self.search.asked.as_ref() {
            return;
        }
        let new_entries = match (&self.search.answer, &result) {
            (Some(Ok(old)), Ok(new)) => old["total"] != new["total"] || old["entries"].get(0) != new["entries"].get(0),
            _ => true,
        };
        if new_entries {
            self.search.version += 1;
        }
        self.search.answer = Some(result.map(std::rc::Rc::new));
    }

    pub(super) fn take_index(&mut self, result: Result<Value, String>) {
        self.search.indexing = false;
        match result {
            Ok(Value::Array(status)) => self.search.status = status,
            Ok(_) => {}
            Err(err) => self.search.status = vec![json!({ "name": "Index", "status": err })],
        }
    }

    fn changed(&mut self) {
        self.search.changed_at = Some(Instant::now());
        self.search.selection = Selection::new();
    }

    /// Saves `reports`, shown at once, against the file as read: one at a time, a refusal kept as the conflict.
    pub(super) fn save_reports(&mut self, reports: Reports, said: String) {
        self.search.saved = Some(Ok(reports.clone()));
        if let Some(((reports, said), base, force)) = self.search.saves.save((reports, said)) {
            self.send_reports((reports, base, force, said));
        }
    }

    /// Sends a save of the reports: with the hash of the file they were made from, and whether to write over a newer.
    pub(super) fn send_reports(&self, (reports, base, force, said): (Reports, String, bool, String)) {
        let project = self.project.clone();
        self.call("logs_save_reports", json!({ "reports": reports, "base": base, "force": force }), move |r| Incoming::ReportsSaved(project, r.map(|v| v.as_str().unwrap_or_default().to_string()), said));
    }

    /// The reports file's conflict, by Save as Report: Reload reads it again, Save Anyway writes the change over it.
    fn reports_conflict_ui(&mut self, ui: &mut Ui) {
        match self.search.saves.ui(ui, taskproxy::services::log_reports::REPORTS_FILE) {
            Some(crate::save_conflict::Choice::Reload) => self.ask_reports(),
            Some(crate::save_conflict::Choice::SaveAnyway) => {
                if let Some(((reports, said), base, force)) = self.search.saves.save_anyway() {
                    self.send_reports((reports, base, force, said));
                }
            }
            None => {}
        }
    }

    /// Every entry the search finds, as a CSV file saved where the person chooses.
    fn export_csv(&mut self) {
        let query = self.search.query.clone();
        let columns: Vec<String> = Vec::new();
        let title = format!("Logs {}", crate::clock::now().format("%Y-%m-%d %H%M"));
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let run = |name: &'static str, args: Result<taskproxy::commands::Args, String>| {
                let app = app.clone();
                async move { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, args?).await }
            };
            let note = match run("logs_query_csv", taskproxy::commands::Args::new(json!({ "query": query, "columns": columns }))).await {
                Ok(Value::String(csv)) => {
                    let headers = HashMap::from([(String::from("x-export-title"), crate::pages::bar::encode_component(&title)), (String::from("x-export-kind"), String::from("csv"))]);
                    match run("export_save", Ok(taskproxy::commands::Args::raw(csv.into_bytes(), headers))).await {
                        Ok(Value::String(file)) => Some((format!("Saved the entries as {file}."), "success")),
                        Ok(_) => None,
                        Err(err) => Some((format!("The entries couldn't be saved: {err}"), "danger")),
                    }
                }
                Ok(_) => None,
                Err(err) => Some((format!("The entries couldn't be exported: {err}"), "danger")),
            };
            if let Some((text, variant)) = note
                && let Ok(mut inbox) = inbox.lock()
            {
                inbox.push(Incoming::Note(text, variant));
            }
            wake();
        });
    }

    /// Opens the project's file an entry names (its `file` field) in Files.
    fn open_named_file(&mut self, path: String) {
        let project = self.project.clone();
        self.call("logs_find_file", json!({ "path": path.clone() }), move |r| match r {
            Ok(Value::String(found)) => Incoming::OpenFile(project, found),
            Ok(_) => Incoming::Note(format!("{path} isn't in this project."), "warning"),
            Err(err) => Incoming::Note(err, "danger"),
        });
    }

    /// The tab.
    pub(super) fn search_ui(&mut self, ui: &mut Ui) {
        self.search_for_project();
        self.poll_index();
        self.poll_search();
        ui.ctx().request_repaint_after(TYPING.as_secs_f64());
        let indexed = self.settings.as_ref().and_then(|s| s.as_ref().ok()).is_some_and(|s| s.sources.iter().any(|s| s.index));
        if !indexed {
            let what = "Searches and reports read sources marked Index for searches and reports in their Edit Source dialog. Their entries are read from the start into an index on this computer, then as they're written while the project is open, so a search over months takes a moment and reads nothing from the server again.";
            let chosen = self.settings.as_ref().and_then(|s| s.as_ref().ok()).and_then(|s| self.chosen.as_ref().and_then(|c| s.sources.iter().position(|x| x.id == *c)).map(|at| (at, s.sources[at].clone())));
            let action = chosen.as_ref().map(|_| crate::widgets::Action::icon("Edit Source", "pencil", "success"));
            if crate::layout::empty_state(ui, "No sources indexed yet", what, action)
                && let Some((at, source)) = chosen
            {
                self.start_source(Some(at), source);
            }
            return;
        }
        for status in self.search.status.clone() {
            ui.weak(&format!("{}: {}", status["name"].as_str().unwrap_or_default(), status["status"].as_str().unwrap_or_default()));
        }
        self.reports_row(ui);
        self.query_row(ui);
        let answer = match &self.search.answer {
            None => {
                ui.weak("Searching…");
                return;
            }
            Some(Err(err)) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            Some(Ok(answer)) => answer.clone(),
        };
        if let Some(name) = self.search.narrowed.clone() {
            let only = format!("Only {name}");
            let (_, pressed) = crate::layout::toolbar(
                ui,
                |ui| {
                    crate::widgets::row_label(ui, &only);
                },
                &[crate::widgets::Action::new("Every Time", "secondary")],
            );
            if pressed[0].clicked() {
                self.search.query.from = None;
                self.search.query.to = None;
                self.search.narrowed = None;
                self.changed();
            }
        }
        self.chart_ui(ui, &answer);
        self.groups_ui(ui, &answer);
        self.entries_ui(ui, &answer);
    }

    /// The saved reports as toggle chips, then Edit Report (the one shown) and Save as Report; their dialog.
    fn reports_row(&mut self, ui: &mut Ui) {
        let saved = match &self.search.saved {
            Some(Ok(saved)) => saved.clone(),
            Some(Err(err)) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                Reports::default()
            }
            None => Reports::default(),
        };
        let current = saved.reports.iter().find(|r| r.query == self.search.query).map(|r| r.name.clone());
        let chips: Vec<crate::layout::Chip> = saved.reports.iter().map(|r| crate::layout::Chip::new(&r.name, current.as_deref() == Some(r.name.as_str()))).collect();
        let (clicked, (edit, save)) = crate::layout::chip_toggles(ui, Some("Reports"), &chips, |ui| {
            ui.push_id("report-actions", |ui| {
                let edit = current.is_some() && crate::widgets::button(ui, "Edit Report", "secondary").clicked();
                (edit, crate::widgets::button(ui, "Save as Report", "secondary").clicked())
            })
        });
        if let Some(at) = clicked {
            self.search.query = if chips[at].on { Query::default() } else { saved.reports[at].query.clone() };
            self.search.narrowed = None;
            self.changed();
        }
        if edit {
            self.search.report_form = current.clone().map(|name| (Some(name.clone()), name));
        }
        if save {
            self.search.report_form = Some((None, String::new()));
        }
        self.reports_conflict_ui(ui);
        self.report_form_ui(ui, &saved);
        if let Some(name) = self.search.confirm_remove.clone() {
            let mut open = true;
            if let Some(yes) = ui.confirm_dialog(&mut open, "Delete Report", &format!("Delete the report {name} from the project? The log entries it found are kept."), "Delete", "Cancel") {
                if yes {
                    let mut next = saved.clone();
                    next.reports.retain(|r| r.name != name);
                    self.save_reports(next, format!("Deleted the report {name}."));
                }
                self.search.confirm_remove = None;
            } else if !open {
                self.search.confirm_remove = None;
            }
        }
    }

    /// The report dialog: the search shown saved as a report by name, or a report renamed (Delete Report in it, asked
    /// first).
    fn report_form_ui(&mut self, ui: &mut Ui, saved: &Reports) {
        let Some((editing, mut name)) = self.search.report_form.take() else { return };
        let trimmed = name.trim().to_string();
        let taken = saved.reports.iter().any(|r| r.name == trimmed) && editing.as_deref() != Some(trimmed.as_str());
        let hint = if trimmed.is_empty() {
            Some(String::from("Give it a name to save it."))
        } else if taken {
            Some(format!("Replaces the report {trimmed}."))
        } else {
            None
        };
        let title = if editing.is_some() { "Edit Report" } else { "Save as Report" };
        let mut open = true;
        let answer = crate::layout::DialogForm::new(title, &[crate::widgets::Action::icon("Save Report", "check", "success").enabled(!trimmed.is_empty())])
            .width(480.0)
            .danger(editing.is_some().then(|| crate::widgets::Action::icon("Delete Report", "trash", "danger")))
            .hint(hint.as_deref())
            .show(ui, &mut open, |ui| {
                if editing.is_none() {
                    ui.small("The search shown (its words, time, count and bars) as a chip above it, saved in .taskproxy/logs/reports.json for everyone working on the project.");
                }
                crate::widgets::text_field(ui, "Report name", &mut name, "Failed mail", false);
            });
        if answer.danger {
            self.search.confirm_remove = editing;
            return;
        }
        if answer.pressed == Some(0) {
            let mut next = saved.clone();
            let query = match &editing {
                Some(was) => saved.reports.iter().find(|r| r.name == *was).map(|r| r.query.clone()).unwrap_or_default(),
                None => Query { from: None, to: None, ..self.search.query.clone() },
            };
            next.reports.retain(|r| r.name != trimmed && Some(&r.name) != editing.as_ref());
            next.reports.push(Report { name: trimmed.clone(), query: query.clone() });
            if editing.is_some() {
                self.search.query = query;
            }
            self.save_reports(next, format!("Saved the report {trimmed}."));
            return;
        }
        if answer.stays_open() && open {
            self.search.report_form = Some((editing, name));
        }
    }

    /// What's searched for, over how long, counted by what.
    fn query_row(&mut self, ui: &mut Ui) {
        let fields: Vec<String> = self.search.answer.as_ref().and_then(|a| a.as_ref().ok()).map(|a| a["fields"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect()).unwrap_or_default();
        crate::layout::toolbar(ui, |ui| {
            if ui.text_edit(&mut self.search.query.search, "Search: words, field:value, field=value, -word").changed() {
                self.changed();
            }
            let mut since = SINCE.iter().position(|(_, m)| *m == self.search.query.minutes).unwrap_or(0);
            let names: Vec<&str> = SINCE.iter().map(|(n, _)| *n).collect();
            if ui.combo("Since", &mut since, &names).changed() {
                self.search.query.minutes = SINCE[since].1;
                self.changed();
            }
            let mut by: Vec<String> = vec![String::from("Not counted")];
            by.extend(fields.iter().cloned());
            if !self.search.query.group.is_empty() && !by.contains(&self.search.query.group) {
                by.push(self.search.query.group.clone());
            }
            let mut at = by.iter().position(|f| *f == self.search.query.group).unwrap_or(0);
            let shown: Vec<String> = by.iter().enumerate().map(|(i, f)| if i == 0 { f.clone() } else { format!("Count by {f}") }).collect();
            let names: Vec<&str> = shown.iter().map(String::as_str).collect();
            if ui.combo("Count by", &mut at, &names).changed() {
                self.search.query.group = if at == 0 { String::new() } else { by[at].clone() };
                self.changed();
            }
            let mut bucket = BUCKETS.iter().position(|(_, b)| *b == self.search.query.bucket).unwrap_or(0);
            let names: Vec<&str> = BUCKETS.iter().map(|(n, _)| *n).collect();
            if ui.combo("Over time", &mut bucket, &names).changed() {
                self.search.query.bucket = BUCKETS[bucket].1.to_string();
                self.changed();
            }
        }, &[]);
    }

    /// Counts over time as bars; a bar clicked narrows the search to its time.
    fn chart_ui(&mut self, ui: &mut Ui, answer: &Value) {
        let Some(buckets) = answer["buckets"].as_array() else { return };
        if buckets.is_empty() {
            return;
        }
        let series: Vec<String> = answer["series"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect();
        let names: Vec<&str> = series.iter().map(String::as_str).collect();
        let bars: Vec<ChartBar> = buckets.iter().map(|b| ChartBar::new(b["name"].as_str().unwrap_or_default(), b["counts"].as_array().into_iter().flatten().map(|c| c.as_f64().unwrap_or(0.0)).collect())).collect();
        let label = if self.search.query.group.is_empty() { String::from("Entries over time") } else { format!("Entries over time by {}", self.search.query.group) };
        if let Some(i) = ui.bar_chart(&label, &names, &bars, 140.0) {
            self.search.query.from = buckets[i]["at"].as_i64();
            self.search.query.to = buckets.get(i + 1).and_then(|b| b["at"].as_i64()).map(|t| t - 1);
            self.search.narrowed = Some(bars[i].label.clone());
            self.changed();
        }
    }

    /// The counts by the field chosen: each a button narrowing the search to it, with its first and last time.
    fn groups_ui(&mut self, ui: &mut Ui, answer: &Value) {
        let Some(groups) = answer["groups"].as_array() else { return };
        if self.search.query.group.is_empty() || groups.is_empty() {
            return;
        }
        let field = self.search.query.group.clone();
        let mut add = None;
        for (i, g) in groups.iter().take(MOST_GROUPS).enumerate() {
            let key = g["key"].as_str().unwrap_or_default().to_string();
            ui.horizontal_wrapped(|ui| {
                if ui.push_id(("group", i), |ui| crate::widgets::button(ui, &key, "secondary")).clicked() {
                    add = Some(term(&field, &key));
                }
                ui.label(&fabric_ui::widgets::chart_number(g["count"].as_f64().unwrap_or(0.0)));
                ui.weak(&format!("{} to {}", when(g["first"].as_i64().unwrap_or(0)), when(g["last"].as_i64().unwrap_or(0))));
            });
        }
        if groups.len() > MOST_GROUPS {
            ui.weak(&format!("And {} more.", groups.len() - MOST_GROUPS));
        }
        if let Some(term) = add {
            let search = self.search.query.search.trim();
            self.search.query.search = if search.is_empty() { term } else { format!("{search} {term}") };
            self.changed();
        }
    }

    /// How many were found, the newest listed (chosen by click, Ctrl and Shift for more), copied, exported, and the
    /// file the chosen one names opened.
    fn entries_ui(&mut self, ui: &mut Ui, answer: &Value) {
        let no_entries = Vec::new();
        let entries: &Vec<Value> = answer["entries"].as_array().unwrap_or(&no_entries);
        let total = answer["total"].as_u64().unwrap_or(0);
        let chosen: Vec<usize> = self.search.selection.selected().filter(|i| *i < entries.len()).collect();
        let file = chosen.first().and_then(|i| fields(&entries[*i]).into_iter().find(|(k, _)| k == "file").map(|(_, v)| v));
        // The parts the entry chosen is of: a new ticket in each one's tracker, and the part opened in Parts
        let parts = chosen.first().and_then(|i| entries[*i]["parts"].as_array()).cloned().unwrap_or_default();
        let tickets: Vec<(String, String)> = parts
            .iter()
            .flat_map(|p| p["newTickets"].as_array().cloned().unwrap_or_default())
            .map(|t| (t["to"].as_str().unwrap_or_default().to_string(), format!("New Ticket in {}", t["name"].as_str().unwrap_or_default())))
            .collect();
        let opens: Vec<(String, String)> = parts.iter().map(|p| (p["id"].as_str().unwrap_or_default().to_string(), format!("Open {}", p["name"].as_str().unwrap_or_default()))).collect();
        let mut actions = vec![crate::widgets::Action::new("Export CSV", "secondary").enabled(total > 0), crate::widgets::Action::new("Copy Selected", "secondary").enabled(!chosen.is_empty())];
        if file.is_some() {
            actions.push(crate::widgets::Action::new("Open File", "info"));
        }
        actions.extend(tickets.iter().map(|(_, label)| crate::widgets::Action::new(label, "info")));
        actions.extend(opens.iter().map(|(_, label)| crate::widgets::Action::new(label, "info")));
        let found = fabric_ui::widgets::chart_number(total as f64);
        let count = if total as usize > entries.len() { format!("{found} entries, the newest {} listed", entries.len()) } else { format!("{found} entries") };
        let (_, pressed) = crate::layout::toolbar(
            ui,
            |ui| {
                crate::widgets::row_label(ui, &count);
            },
            &actions,
        );
        if pressed[0].clicked() {
            self.export_csv();
        }
        if pressed[1].clicked() && !chosen.is_empty() {
            let text = chosen.iter().map(|i| entries[*i]["text"].as_str().unwrap_or_default()).collect::<Vec<_>>().join("\n");
            ui.copy_text(text);
            self.row_note = Some((super::copied(chosen.len(), "entry").replace("entrys", "entries"), "success"));
        }
        let mut at = 2;
        if let Some(file) = &file {
            if pressed[at].clicked() {
                self.open_named_file(file.clone());
            }
            at += 1;
        }
        for (to, _) in &tickets {
            ui.tooltip(&pressed[at], "A new ticket for its part, filled with the entries chosen");
            if pressed[at].clicked() {
                let texts: Vec<&str> = chosen.iter().map(|i| entries[*i]["text"].as_str().unwrap_or_default()).collect();
                self.follow = Some(super::new_ticket(to, &texts));
            }
            at += 1;
        }
        for (id, _) in &opens {
            ui.tooltip(&pressed[at], "Its part: its code, docs, tickets, scripts and recent commits");
            if pressed[at].clicked() {
                self.open_part = Some(id.clone());
            }
            at += 1;
        }
        self.row_note_ui(ui);
        // (The rest of the page, or the least a list needs in a short window, where the page scrolls to it)
        let height = crate::layout::rest_of_page(ui, crate::layout::PAGE_FILL_LEAST);
        let options = ListOptions::new("Log entries", entries.len()).multi_select().version(self.search.version).height(height);
        ui.virtual_list("log-entries", options, &mut self.search.selection, |ui, row| {
            let entry = &entries[row.index];
            let rect = row.rect;
            let theme = ui.theme().clone();
            let level = fields(entry).into_iter().find(|(k, _)| k == "level").and_then(|(_, v)| Level::named(&v));
            if let Some(color) = level.and_then(Level::theme).and_then(|t| theme.named_color(t)) {
                ui.paint_rect(Rect::from_min_size(rect.min, vec2(4.0, rect.height())), color, 0.0);
            }
            let text = summary(entry);
            let ink = if level == Some(Level::Debug) { theme.weak_text } else { theme.text };
            let (galley, cut) = ui.layout_text_fitted(&text, theme.text_size * 0.9, (rect.width() - 12.0).max(1.0));
            ui.paint_galley(vec2(rect.min.x + 10.0, rect.center().y - galley.size.y / 2.0), &galley, ink);
            let r = ui.interact(rect, ui.make_id(("log-entry", row.index, self.search.version)), Sense::HOVER);
            ui.access(&r, Role::Label, &text);
            if cut {
                ui.tooltip(&r, entry["text"].as_str().unwrap_or_default());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::Role;
    use taskproxy::app::AppCtx;
    use taskproxy::commands::Args;

    /// Searches and reports: an indexed ColdFusion folder searched, counted by recipient and by day, a count clicked
    /// narrowing the search, a bar narrowing it to its day, the search saved as a report, and an entry's file and part
    /// opened.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_indexed_source_is_searched_counted_and_saved_as_a_report() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::create_dir_all(root.join("site/forms")).unwrap();
        std::fs::write(root.join("site/forms/contact.cfm"), "").unwrap();
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(".taskproxy/parts.json"), r#"{ "parts": [{ "id": "contact", "name": "Contact form", "logs": "level:error", "tickets": [{ "name": "Jira", "to": "/plugin/jira/create?project=WEB" }] }] }"#).unwrap();
        let mail = |day: u32, to: &str| format!("\"Information\",\"s\",\"12/{day:02}/26\",\"09:00:00\",,\"Mail: 'Hi' From:'site@example.com' To:'{to}' was successfully sent\"\n");
        let failed = "\"Error\",\"t\",\"12/02/26\",\"10:00:00\",\"shop\",\"The error occurred in /var/www/site/forms/contact.cfm: line 3\"\n";
        std::fs::write(root.join("logs/cf.log"), format!("{}{}{}{failed}", mail(1, "pat@example.com"), mail(2, "pat@example.com"), mail(2, "sam@example.com"))).unwrap();
        std::fs::create_dir_all(root.join(".taskproxy/logs")).unwrap();
        let sources = json!({ "sources": [{ "id": "cf", "name": "ColdFusion", "kind": "folder", "path": "logs", "format": "coldfusion", "index": true }] });
        std::fs::write(root.join(".taskproxy/logs/sources.json"), sources.to_string()).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let logs = std::rc::Rc::new(std::cell::RefCell::new(Logs::new(app, std::sync::Arc::new(|| {}))));
        let drawn = logs.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 1200.0)).step();
        let until = |h: &mut fabric_ui::Harness<'_>, what: &str, done: &dyn Fn(&Logs, &fabric_ui::Harness<'_>) -> bool| {
            let started = Instant::now();
            loop {
                h.step();
                if done(&logs.borrow(), h) {
                    break;
                }
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                std::thread::sleep(Duration::from_millis(5));
            }
            // (What's asked for since has landed too: a report's change shows before its file has it)
            crate::ui::settle(h);
        };
        let total = |l: &Logs| l.search.answer.as_ref().and_then(|a| a.as_ref().ok()).and_then(|a| a["total"].as_u64());
        until(&mut h, "settings read", &|l, _| l.settings.is_some());
        h.click(Role::Tab, "Search and Reports").step();
        until(&mut h, "every entry found", &|l, _| total(l) == Some(4));
        // Counted by recipient, by day
        h.click(Role::ComboBox, "Count by").step();
        h.step();
        h.click(Role::ListBoxOption, "Count by to").step();
        h.click(Role::ComboBox, "Over time").step();
        h.step();
        h.click(Role::ListBoxOption, "By day").step();
        until(&mut h, "a bar a day", &|_, h| h.query(Role::Button, "Dec 2: 3 (pat@example.com 1, (none) 1, sam@example.com 1)").is_some());
        assert!(h.query(Role::Button, "Dec 1: 1 (pat@example.com 1)").is_some(), "{}", h.tree().dump());
        // A count clicked: only Pat's
        h.click(Role::Button, "pat@example.com").step();
        until(&mut h, "Pat's", &|l, _| total(l) == Some(2));
        assert_eq!(logs.borrow().search.query.search, "to=pat@example.com");
        // A bar clicked: only that day's
        // (One series now: a bar says its count alone)
        h.click(Role::Button, "Dec 1: 1").step();
        until(&mut h, "Dec 1's", &|l, _| total(l) == Some(1));
        h.click(Role::Button, "Every Time").step();
        until(&mut h, "Pat's every time", &|l, _| total(l) == Some(2));
        // Saved as a report by name in a dialog, in the project, shown as a chip that's on
        h.click(Role::Button, "Save as Report").step();
        h.pass_time(1.0).steps(2);
        h.focus(Role::TextInput, "Report name");
        h.type_text("Pat's mail");
        h.step();
        h.click(Role::Button, "Save Report").step();
        until(&mut h, "report saved", &|_, h| h.query(Role::ToggleButton, "Pat's mail").is_some_and(|c| c.selected == Some(true)));
        let saved = std::fs::read_to_string(root.join(".taskproxy/logs/reports.json")).unwrap();
        assert!(saved.contains("to=pat@example.com") && saved.contains("\"bucket\": \"day\""), "{saved}");
        // Renamed in its Edit dialog
        h.click(Role::Button, "Edit Report").step();
        h.pass_time(1.0).steps(2);
        h.focus(Role::TextInput, "Report name");
        h.press(fabric_ui::Key::End);
        h.type_text(" sent");
        h.step();
        h.click(Role::Button, "Save Report").step();
        until(&mut h, "renamed", &|_, h| h.query(Role::ToggleButton, "Pat's mail sent").is_some() && h.query(Role::ToggleButton, "Pat's mail").is_none());
        // Deleted from the same dialog, only once asked
        h.click(Role::Button, "Edit Report").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Delete Report").step();
        h.pass_time(1.0).steps(2);
        assert!(std::fs::read_to_string(root.join(".taskproxy/logs/reports.json")).unwrap().contains("Pat's mail sent"), "not before it's asked");
        h.click(Role::Button, "Delete").step();
        until(&mut h, "deleted", &|_, h| h.query(Role::ToggleButton, "Pat's mail sent").is_none());
        assert!(!std::fs::read_to_string(root.join(".taskproxy/logs/reports.json")).unwrap().contains("Pat's mail"));
        // The failure's file opens in Files
        logs.borrow_mut().search.query = Query { search: String::from("level:error"), ..Default::default() };
        until(&mut h, "the failure", &|l, _| total(l) == Some(1) && l.search.answer.as_ref().is_some_and(|a| a.as_ref().is_ok_and(|a| a["entries"][0]["text"].as_str().is_some_and(|t| t.contains("error occurred")))));
        let row = summary(&logs.borrow().search.answer.clone().unwrap().unwrap()["entries"][0]);
        h.click(Role::Label, &row).step();
        h.click(Role::Button, "Open File").step();
        until(&mut h, "file opened", &|l, _| l.open_file.is_some());
        assert_eq!(logs.borrow().open_file.as_deref(), Some("site/forms/contact.cfm"));
        // And its part, whose logs search finds it, opens in Parts
        h.click(Role::Button, "Open Contact form").step();
        assert_eq!(logs.borrow().open_part.as_deref(), Some("contact"));
        // And a new ticket in its tracker, filled with it
        h.click(Role::Button, "New Ticket in Jira").step();
        let follow = logs.borrow().follow.clone().unwrap();
        assert!(follow.starts_with("/plugin/jira/create?project=WEB&summary="), "{follow}");
        assert!(crate::plugin_page::parse_url(&follow).unwrap().2["description"].as_str().unwrap().contains("error occurred"), "{follow}");
    }

    /// Each frame draws the answer kept, never a copy of it (an answer can hold 2,000 entries of 32 KB each).
    #[test]
    fn the_tab_draws_the_answer_kept_without_copying_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut logs = Logs::new(app, std::sync::Arc::new(|| {}));
        logs.settings = Some(Ok(taskproxy::services::logs::LogSettings { sources: vec![taskproxy::services::logs::LogSource { id: String::from("app"), name: String::from("App"), index: true, ..Default::default() }], ..Default::default() }));
        // (Asked already, so no search replaces it)
        logs.search.asked = Some(Query::default());
        logs.search.asked_at = Some(Instant::now());
        logs.take_answer(Query::default(), Ok(json!({ "total": 1, "entries": [{ "t": 0, "text": "ERROR boom", "fields": [["message", "ERROR boom"]] }] })));
        let Some(Ok(held)) = logs.search.answer.clone() else { panic!("an answer") };
        let logs = std::rc::Rc::new(std::cell::RefCell::new(logs));
        let drawn = logs.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().search_ui(ui));
        h.set_size(vec2(1000.0, 800.0)).steps(3);
        h.get(Role::ListBox, "Log entries");
        let kept = logs.borrow();
        let Some(Ok(answer)) = kept.search.answer.as_ref() else { panic!("still the answer") };
        assert!(std::rc::Rc::ptr_eq(answer, &held) && std::rc::Rc::strong_count(&held) == 2, "drawn from the answer kept, none kept besides");
    }

    /// A value with quotes in it, drilled into, finds the entry that has it (2026-12-09: the quotes were written as
    /// they were, every one flipped the search's quoting, and the search found nothing, or the entry without them).
    #[tokio::test(flavor = "multi_thread")]
    async fn drilling_into_a_value_with_quotes_finds_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::create_dir_all(root.join(".taskproxy/logs")).unwrap();
        let line = |msg: &str| format!("{}\n", json!({ "time": "2026-12-07T10:00:00Z", "level": "info", "msg": msg }));
        std::fs::write(root.join("logs/app.log"), format!("{}{}{}", line(r#"said "hi" there"#), line("said hi there"), line(r#"x"y"#))).unwrap();
        let sources = json!({ "sources": [{ "id": "app", "name": "App", "kind": "file", "path": "logs/app.log", "format": "json", "index": true }] });
        std::fs::write(root.join(".taskproxy/logs/sources.json"), sources.to_string()).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        let call = |name: &'static str, args: Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, "taskproxy", name, Args::new(args).unwrap()).await.unwrap() }
        };
        call("get_project_data", json!({ "project": { "name": "Repo", "path": path } })).await;
        let found = |search: String| call("logs_query", json!({ "query": { "search": search } }));
        // (The index reads the file on a thread of its own: waited for by its count)
        let started = Instant::now();
        loop {
            call("logs_index", json!({ "offset": 0 })).await;
            if found(String::new()).await["total"] == 3 {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "never indexed");
            tokio::task::yield_now().await;
        }
        for value in [r#"said "hi" there"#, r#"x"y"#] {
            let answer = found(term("msg", value)).await;
            assert_eq!(answer["total"], 1, "{value}: {answer}");
            let msg = answer["entries"][0]["fields"].as_array().into_iter().flatten().find(|f| f[0] == "msg").map(|f| f[1].clone());
            assert_eq!(msg, Some(json!(value)), "{answer}");
        }
    }

    #[test]
    fn an_entrys_row_has_its_time_short_fields_and_first_line() {
        let entry = json!({ "t": 1_796_637_323_000i64, "text": "x", "fields": [["level", "error"], ["app", "shop"], ["message", "Boom\n\tat Shop.run"], ["date", "12/07/26"]] });
        let shown = summary(&entry);
        assert!(shown.ends_with("   app=shop   Boom"), "{shown}");
        assert_eq!(term("to", "pat@example.com"), "to=pat@example.com");
        assert_eq!(term("subject", "Hello there"), "subject=\"Hello there\"");
        assert_eq!(term("app", "(none)"), "-app:*");
        assert_eq!(term("msg", r#"said "hi" there"#), r#"msg="said ""hi"" there""#);
    }
}
