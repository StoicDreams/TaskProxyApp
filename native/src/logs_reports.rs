//! Logs' Search and Reports tab (a child of `logs.rs`): the project's indexed sources (`taskproxy::services::log_reports`)
//! searched by words and `field:value`, counted by a field and over time (a bar chart; a bar narrows the search to
//! it), the newest entries listed, every one exported as CSV, and a search saved as a report in
//! `.taskproxy/logs/reports.json`. An entry naming a file of the project (`file`) opens it in Files.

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
    asked: Option<Query>,
    asking: bool,
    asked_at: Option<Instant>,
    /// How many entries the index had when it was asked.
    asked_entries: u64,
    changed_at: Option<Instant>,
    pub answer: Option<Result<Value, String>>,
    /// How each indexed source is going.
    pub status: Vec<Value>,
    indexing: bool,
    index_at: Option<Instant>,
    pub saved: Option<Result<Reports, String>>,
    pub report_name: String,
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

/// A term finding entries whose `field` is `value`, quoted when it has spaces.
pub fn term(field: &str, value: &str) -> String {
    if value == "(none)" {
        return format!("-{field}:*");
    }
    if value.contains(char::is_whitespace) { format!("{field}=\"{value}\"") } else { format!("{field}={value}") }
}

impl Logs {
    /// Starts again for the project open now.
    fn search_for_project(&mut self) {
        if self.search.project == self.project {
            return;
        }
        self.search = Search { project: self.project.clone(), ..Default::default() };
        if self.project.is_some() {
            self.call("logs_reports", json!({}), |r| Incoming::Reports(r.and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))));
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
        self.call("logs_index", json!({ "offset": offset }), Incoming::Index);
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
        let sent = query.clone();
        self.call("logs_query", json!({ "query": query }), move |r| Incoming::Answer(sent, r));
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
        self.search.answer = Some(result);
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

    fn save_reports(&mut self, reports: Reports, said: String) {
        let sent = reports.clone();
        self.call("logs_save_reports", json!({ "reports": reports }), move |r| match r {
            Ok(_) => Incoming::ReportsSaved(Ok(sent), said),
            Err(err) => Incoming::ReportsSaved(Err(format!("The reports couldn't be saved: {err}")), said),
        });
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
        self.call("logs_find_file", json!({ "path": path.clone() }), move |r| match r {
            Ok(Value::String(found)) => Incoming::OpenFile(found),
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
            ui.wrapped_label("Searches and reports read sources marked Index for searches and reports (Edit Source). Their entries are read from the start into an index on this computer, then as they're written while the project is open, so a search over months takes a moment and reads nothing from the server again.");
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
            ui.horizontal_wrapped(|ui| {
                ui.label(&format!("Only {name}"));
                if crate::widgets::button(ui, "Every Time", "secondary").clicked() {
                    self.search.query.from = None;
                    self.search.query.to = None;
                    self.search.narrowed = None;
                    self.changed();
                }
            });
        }
        self.chart_ui(ui, &answer);
        self.groups_ui(ui, &answer);
        self.entries_ui(ui, &answer);
    }

    /// The saved reports as buttons, and saving this search as one.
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
        ui.horizontal_wrapped(|ui| {
            for report in &saved.reports {
                let on = current.as_deref() == Some(report.name.as_str());
                if crate::widgets::button(ui, &report.name, if on { "primary" } else { "info" }).clicked() {
                    self.search.query = report.query.clone();
                    self.search.narrowed = None;
                    self.changed();
                }
            }
            ui.text_edit(&mut self.search.report_name, "Name this report");
            let name = self.search.report_name.trim().to_string();
            if ui.add_enabled(!name.is_empty(), |ui| crate::widgets::button(ui, "Save Report", "success")).clicked() {
                let mut next = saved.clone();
                let query = Query { from: None, to: None, ..self.search.query.clone() };
                next.reports.retain(|r| r.name != name);
                next.reports.push(Report { name: name.clone(), query });
                self.search.report_name.clear();
                self.save_reports(next, format!("Saved the report {name}."));
            }
            if let Some(name) = &current
                && crate::widgets::button(ui, "Remove Report", "secondary").clicked()
            {
                self.search.confirm_remove = Some(name.clone());
            }
        });
        if let Some(name) = self.search.confirm_remove.clone() {
            let mut open = true;
            if let Some(yes) = ui.confirm_dialog(&mut open, "Remove Report", &format!("Remove the report {name} from the project? Its entries are kept."), "Remove", "Cancel") {
                if yes {
                    let mut next = saved.clone();
                    next.reports.retain(|r| r.name != name);
                    self.save_reports(next, format!("Removed the report {name}."));
                }
                self.search.confirm_remove = None;
            } else if !open {
                self.search.confirm_remove = None;
            }
        }
    }

    /// What's searched for, over how long, counted by what.
    fn query_row(&mut self, ui: &mut Ui) {
        let fields: Vec<String> = self.search.answer.as_ref().and_then(|a| a.as_ref().ok()).map(|a| a["fields"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect()).unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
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
        });
    }

    /// Counts over time as bars; a bar clicked narrows the search to its time.
    fn chart_ui(&mut self, ui: &mut Ui, answer: &Value) {
        let buckets: Vec<Value> = answer["buckets"].as_array().cloned().unwrap_or_default();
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
        let groups: Vec<Value> = answer["groups"].as_array().cloned().unwrap_or_default();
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
        let entries: Vec<Value> = answer["entries"].as_array().cloned().unwrap_or_default();
        let total = answer["total"].as_u64().unwrap_or(0);
        let chosen: Vec<usize> = self.search.selection.selected().filter(|i| *i < entries.len()).collect();
        let file = chosen.first().and_then(|i| fields(&entries[*i]).into_iter().find(|(k, _)| k == "file").map(|(_, v)| v));
        ui.horizontal_wrapped(|ui| {
            let found = fabric_ui::widgets::chart_number(total as f64);
            ui.weak(&if total as usize > entries.len() { format!("{found} entries, the newest {} listed", entries.len()) } else { format!("{found} entries") });
            if ui.add_enabled(!chosen.is_empty(), |ui| crate::widgets::button(ui, "Copy Selected", "secondary")).clicked() {
                let text = chosen.iter().map(|i| entries[*i]["text"].as_str().unwrap_or_default()).collect::<Vec<_>>().join("\n");
                ui.copy_text(text);
                self.note = Some((super::copied(chosen.len(), "entry").replace("entrys", "entries"), "success"));
            }
            if ui.add_enabled(total > 0, |ui| crate::widgets::button(ui, "Export CSV", "secondary")).clicked() {
                self.export_csv();
            }
            if let Some(file) = &file
                && crate::widgets::button(ui, "Open File", "info").clicked()
            {
                self.open_named_file(file.clone());
            }
        });
        let options = ListOptions::new("Log entries", entries.len()).multi_select().version(self.search.version);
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
    /// narrowing the search, a bar narrowing it to its day, the search saved as a report, and an entry's file opened.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_indexed_source_is_searched_counted_and_saved_as_a_report() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::create_dir_all(root.join("site/forms")).unwrap();
        std::fs::write(root.join("site/forms/contact.cfm"), "").unwrap();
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
                assert!(started.elapsed() < Duration::from_secs(10), "{what}: {}", h.tree().dump());
                std::thread::sleep(Duration::from_millis(5));
            }
            h.step();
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
        // Saved as a report, in the project
        h.focus(Role::TextInput, "Name this report");
        h.type_text("Pat's mail");
        h.click(Role::Button, "Save Report").step();
        until(&mut h, "report saved", &|_, h| h.query(Role::Button, "Pat's mail").is_some());
        let saved = std::fs::read_to_string(root.join(".taskproxy/logs/reports.json")).unwrap();
        assert!(saved.contains("to=pat@example.com") && saved.contains("\"bucket\": \"day\""), "{saved}");
        // The failure's file opens in Files
        logs.borrow_mut().search.query = Query { search: String::from("level:error"), ..Default::default() };
        until(&mut h, "the failure", &|l, _| total(l) == Some(1) && l.search.answer.as_ref().is_some_and(|a| a.as_ref().is_ok_and(|a| a["entries"][0]["text"].as_str().is_some_and(|t| t.contains("error occurred")))));
        let row = summary(&logs.borrow().search.answer.clone().unwrap().unwrap()["entries"][0]);
        h.click(Role::Label, &row).step();
        h.click(Role::Button, "Open File").step();
        until(&mut h, "file opened", &|l, _| l.open_file.is_some());
        assert_eq!(logs.borrow().open_file.as_deref(), Some("site/forms/contact.cfm"));
    }

    #[test]
    fn an_entrys_row_has_its_time_short_fields_and_first_line() {
        let entry = json!({ "t": 1_796_637_323_000i64, "text": "x", "fields": [["level", "error"], ["app", "shop"], ["message", "Boom\n\tat Shop.run"], ["date", "12/07/26"]] });
        let shown = summary(&entry);
        assert!(shown.ends_with("   app=shop   Boom"), "{shown}");
        assert_eq!(term("to", "pat@example.com"), "to=pat@example.com");
        assert_eq!(term("subject", "Hello there"), "subject=\"Hello there\"");
        assert_eq!(term("app", "(none)"), "-app:*");
    }
}
