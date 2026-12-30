//! The Tests page's Coverage tab: each framework's code coverage from its latest run that collected it
//! (`tests_coverage`), as a card per framework with its lines and branches covered in all and in each project of the
//! repository, whether its coverage tool is installed (an Install that runs in Terminals when it isn't), and Run with
//! Coverage; then every file covered in a table to sort and search, a click opening the file in Files at its first
//! line not covered. Showing coverage in Files (its line numbers coloured) is switched here and in Files' bar, with a
//! legend of what the colours mean (red is where a failing test failed, not code no test ran). Each card says what its
//! run measured (Cargo's crates and features, .NET's projects), and Cargo's can run with all features, kept per project.

use super::{Incoming, TestsPage};
use fabric_ui::widgets::{Column, ListOptions, Selection, TableSort};
use fabric_ui::{Role, SortDirection, Ui};
use serde_json::{Value, json};

pub const SHOW_IN_FILES: &str = "Show Coverage in Files";
pub const SEARCH_FILES: &str = "Search files";
pub const CHECK_AGAIN: &str = "Check Again";
pub const INSTALL: &str = "Install";
pub const ALL_FEATURES: &str = "Run with All Features";
use taskproxy::services::test_runner::coverage::ALL_FEATURES_KEY;

/// The files table's columns: id, title, width.
const COLUMNS: [(&str, &str, f32); 6] = [("file", "File", 280.0), ("framework", "Framework", 90.0), ("covered", "Covered", 80.0), ("partial", "Partial", 70.0), ("uncovered", "Uncovered", 90.0), ("pct", "Lines %", 80.0)];

/// The Coverage tab's own state.
#[derive(Default)]
pub struct Coverage {
    /// `tests_coverage`'s answer, for the project open.
    pub read: Option<Result<Value, String>>,
    /// `tests_coverage_tools`'s answer, and whether it was asked for in this project.
    pub tools: Option<Result<Value, String>>,
    pub asked_tools: bool,
    /// The number of the latest question of them, whose answer is taken, and of the latest `read` taken.
    pub tools_asked: u64,
    pub taken: u64,
    /// What an action here said (an install started, a run refused), by its buttons.
    pub note: Option<(String, &'static str)>,
    /// Showing coverage in Files as just switched, until the app's data has it.
    pub switched: Option<bool>,
    /// Run with All Features as just switched, until the project's data has it.
    pub all_features: Option<bool>,
    pub search: String,
    sort: Option<TableSort>,
    selection: Selection,
    /// Raised whenever `read` changes.
    pub rev: u64,
    /// The files table's rows, made again only when the coverage, the search or the sort changes (a big project's
    /// thousands of files were gathered, sorted and copied every frame).
    rows: Option<FilesShown>,
}

/// The files table's rows, and what they were made for: the coverage's `rev`, the search and the sort.
type FilesShown = (u64, String, Option<TableSort>, std::rc::Rc<Vec<FileRow>>);

impl Coverage {
    /// The files table's rows of `read` for the search and sort now, made again only when one of them changed.
    pub(super) fn rows_of(&mut self, read: &Value) -> std::rc::Rc<Vec<FileRow>> {
        let fresh = self.rows.as_ref().is_some_and(|(rev, search, sort, _)| *rev == self.rev && *search == self.search && *sort == self.sort);
        if !fresh {
            let rows = std::rc::Rc::new(file_rows(read, &self.search, self.sort.as_ref()));
            self.rows = Some((self.rev, self.search.clone(), self.sort.clone(), rows));
        }
        self.rows.as_ref().map(|r| r.3.clone()).unwrap_or_default()
    }
}

/// One row of the files table.
#[derive(Clone, Debug, PartialEq)]
pub struct FileRow {
    pub path: String,
    pub framework: String,
    pub covered: u64,
    pub partial: u64,
    pub uncovered: u64,
    pub pct: Option<f64>,
    /// The first line not covered (else partly), from 1.
    pub first_missed: Option<u64>,
}

/// `pct` as read: one decimal and a percent sign, or a dash for nothing measured.
pub fn percent(pct: Option<f64>) -> String {
    pct.map_or_else(|| String::from("–"), |p| format!("{p:.1}%"))
}

/// A summary's words: its lines' percent and counts, and its branches' where the tool gave branches.
pub fn summary_text(s: &Value) -> String {
    let n = |k: &str| s[k].as_u64().unwrap_or(0);
    let lines = format!("Lines {} ({} of {})", percent(s["linePct"].as_f64()), n("covered") + n("partial"), n("lines"));
    let partly = if n("partial") > 0 { format!(", {} partly", n("partial")) } else { String::new() };
    // (No branches in the report is none measured, not none missed: cargo-llvm-cov gives them only on nightly Rust)
    let branches = if n("branches") > 0 { format!(" · Branches {} ({} of {})", percent(s["branchPct"].as_f64()), n("branchesHit"), n("branches")) } else { String::from(" · Branches not measured") };
    format!("{lines}{partly}{branches}")
}

/// The files of `read` (`tests_coverage`'s answer) that `search` finds (in their path or framework), sorted by
/// `sort`, else least covered first.
pub fn file_rows(read: &Value, search: &str, sort: Option<&TableSort>) -> Vec<FileRow> {
    let search = search.trim().to_lowercase();
    let mut rows: Vec<FileRow> = read["frameworks"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|f| {
            let label = f["label"].as_str().unwrap_or_default().to_string();
            f["files"].as_array().cloned().unwrap_or_default().into_iter().map(move |file| FileRow {
                path: file["path"].as_str().unwrap_or_default().to_string(),
                framework: label.clone(),
                covered: file["covered"].as_u64().unwrap_or(0),
                partial: file["partial"].as_u64().unwrap_or(0),
                uncovered: file["uncovered"].as_u64().unwrap_or(0),
                pct: file["pct"].as_f64(),
                first_missed: file["firstMissed"].as_u64(),
            })
        })
        .filter(|r| search.is_empty() || r.path.to_lowercase().contains(&search) || r.framework.to_lowercase().contains(&search))
        .collect();
    let by = |a: &FileRow, b: &FileRow, column: &str| match column {
        "file" => a.path.cmp(&b.path),
        "framework" => a.framework.cmp(&b.framework),
        "covered" => a.covered.cmp(&b.covered),
        "partial" => a.partial.cmp(&b.partial),
        "uncovered" => a.uncovered.cmp(&b.uncovered),
        _ => a.pct.unwrap_or(-1.0).total_cmp(&b.pct.unwrap_or(-1.0)),
    };
    match sort {
        Some(sort) => rows.sort_by(|a, b| {
            let order = by(a, b, &sort.column).then_with(|| a.path.cmp(&b.path));
            if sort.direction == SortDirection::Descending { order.reverse() } else { order }
        }),
        None => rows.sort_by(|a, b| by(a, b, "pct").then_with(|| a.path.cmp(&b.path))),
    }
    rows
}

impl TestsPage {
    /// Whether Files colours lines by coverage now (as just switched here, else the app's data).
    fn coverage_in_files(&self) -> bool {
        self.coverage.switched.unwrap_or_else(|| crate::files::coverage_shown(&self.app))
    }

    /// Asks whether each framework's coverage tool is installed.
    pub(super) fn ask_tools(&mut self) {
        let Some(project) = self.project.clone() else { return };
        self.coverage.asked_tools = true;
        self.coverage.tools_asked += 1;
        let number = self.coverage.tools_asked;
        self.call("tests_coverage_tools", json!({}), move |r| Incoming::Tools(number, project, r));
    }

    /// Turns Run with All Features on or off for the open project's Cargo coverage runs.
    fn set_all_features(&mut self, on: bool) {
        let Some((project, _)) = taskproxy::shell_view::project_variables(&self.app) else { return };
        self.coverage.all_features = Some(on);
        self.call("patch_project_data", json!({ "id": project, "patch": { "set": { ALL_FEATURES_KEY: on } }, "screen": "native-tests" }), |r| Incoming::AllFeaturesSaved(r.map(|_| ())));
    }

    /// Runs a framework's install command in Terminals (in a terminal named for it).
    fn install(&mut self, label: &str, command: &str) {
        let terminal = format!("Install coverage: {label}");
        self.coverage.note = None;
        let named = terminal.clone();
        self.call("run_script", json!({ "terminalId": terminal, "scriptContent": command, "args": [], "inSeparateWindow": false, "queue": false, "isPageScript": false }), move |r| Incoming::Installing(r.map(|_| named)));
    }

    pub(super) fn coverage_ui(&mut self, ui: &mut Ui) {
        // The repositories and solutions whose coverage shows and runs, as on the Tests tab
        self.filters_ui(ui);
        // Showing coverage in Files, switched for every project, as Files' bar does
        let mut shown = self.coverage_in_files();
        if crate::widgets::row_checkbox(ui, &mut shown, SHOW_IN_FILES).changed() {
            self.coverage.switched = Some(shown);
            self.call("patch_app_data", json!({ "patch": { "set": { crate::files::COVERAGE_KEY: shown } }, "screen": "native-tests" }), |r| Incoming::CoverageSwitched(r.map(|_| ())));
        }
        // What the colours in Files mean
        crate::widgets::small(ui, crate::files::legend_ui);
        if let Some((text, variant)) = self.coverage.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.coverage.note = None;
        }
        // (Taken out while it's drawn and put back after: never the whole coverage, nor the whole listing, copied each
        // frame)
        let read = match self.coverage.read.take() {
            None => {
                ui.weak("Reading the coverage…");
                return;
            }
            Some(Err(err)) => {
                crate::widgets::alert(ui, &format!("The coverage can't be read: {err}"), "danger", false);
                self.coverage.read = Some(Err(err));
                return;
            }
            Some(Ok(read)) => read,
        };
        self.coverage_read_ui(ui, &read);
        self.coverage.read = Some(Ok(read));
    }

    fn coverage_read_ui(&mut self, ui: &mut Ui, read: &Value) {
        let listed = self.listed.as_ref().and_then(|l| l.as_ref().ok());
        let running_label = listed.and_then(|l| l["running"].as_str()).map(String::from);
        let frameworks: Vec<(String, String)> = listed.and_then(|l| l["frameworks"].as_array()).into_iter().flatten().filter_map(|f| Some((f["framework"].as_str()?.to_string(), f["label"].as_str()?.to_string()))).collect();
        let running = running_label.is_some();
        if let Some(label) = &running_label {
            crate::widgets::alert(ui, &format!("Running: {label}…"), "info", false);
        }
        if listed.is_some_and(|l| l["listing"] == true) {
            ui.weak("Finding the tests…");
        }
        if listed.and_then(|l| l["repos"].as_array()).is_some_and(|r| !r.is_empty() && r.iter().all(|r| r["chosen"] != true)) {
            ui.weak("No repository is ticked: tick one to see its coverage.");
            return;
        }
        if frameworks.is_empty() {
            crate::layout::empty_state(ui, "No tests found", "Coverage comes from running a project's tests: Cargo, .NET, Vitest, Playwright, Pester or pytest. This project has none of them.", None);
            return;
        }
        let tools: Vec<Value> = match &self.coverage.tools {
            Some(Ok(t)) => t["tools"].as_array().cloned().unwrap_or_default(),
            Some(Err(err)) => {
                crate::widgets::alert(ui, &format!("Whether each coverage tool is installed can't be told: {err}"), "warning", false);
                Vec::new()
            }
            None => Vec::new(),
        };
        let height = ui.available_height();
        ui.scroll_area("tests-coverage-cards", (height * 0.45).max(ui.theme().row_height * 6.0), |ui| {
            for (key, label) in &frameworks {
                ui.push_id(("coverage-card", key), |ui| self.framework_card(ui, key, label, read, &tools, running));
            }
        });
        self.files_table(ui, read);
    }

    /// One framework's card: its summary in all and per project, why its last coverage run gave none, its tool's
    /// state with Install, and Run with Coverage at the right.
    fn framework_card(&mut self, ui: &mut Ui, key: &str, label: &str, read: &Value, tools: &[Value], running: bool) {
        // (By reference: a framework's coverage holds every file's)
        let cov = read["frameworks"].as_array().into_iter().flatten().find(|f| f["framework"] == key);
        let error = read["errors"].as_array().into_iter().flatten().find(|e| e["framework"] == key).and_then(|e| e["error"].as_str().map(String::from));
        let tool = tools.iter().find(|t| t["framework"] == key).cloned();
        let state = tool.as_ref().and_then(|t| t["state"].as_str()).unwrap_or("unknown").to_string();
        let has_tests = self.items.iter().any(|i| i.framework == label);
        let accent = crate::widgets::color(ui, if cov.is_some() { "success" } else { "info" });
        crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, accent, |ui| {
            let run = format!("Run {label} with Coverage");
            let ready = matches!(state.as_str(), "ready" | "partly" | "unknown");
            let pressed = crate::widgets::action_row(ui, |ui| crate::widgets::strong(ui, label), &[crate::widgets::Action::icon(&run, "play", "primary").enabled(ready && has_tests && !running)]).1;
            if pressed[0].clicked() {
                self.run_with_coverage(key);
            }
            // Cargo's run with every crate's features, so code behind them is measured too (kept per project)
            if key == "cargo" {
                let mut all = self.coverage.all_features.unwrap_or_else(|| self.listed.as_ref().and_then(|l| l.as_ref().ok()).is_some_and(|l| l["allFeatures"] == true));
                let r = ui.checkbox(&mut all, ALL_FEATURES);
                ui.tooltip(&r, "Builds every crate with all its features (cargo llvm-cov --workspace --all-features), so code behind a feature (#[cfg(feature = ...)]) is measured too.");
                if r.changed() {
                    self.set_all_features(all);
                }
            }
            match &cov {
                Some(cov) => {
                    let at = cov["at"].as_i64().and_then(chrono::DateTime::from_timestamp_millis).map(|t| crate::clock::local(&t).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
                    crate::widgets::fitted_label(ui, &format!("Collected {at}"), true, false);
                    ui.wrapped_label(&summary_text(&cov["total"]));
                    for measured in cov["measured"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                        crate::widgets::fitted_label(ui, &format!("Measured: {measured}"), true, false);
                    }
                    let groups = cov["groups"].as_array().cloned().unwrap_or_default();
                    if groups.len() > 1 {
                        for group in &groups {
                            let name = group["name"].as_str().unwrap_or_default();
                            ui.wrapped_label(&format!("{name}: {}", summary_text(group)));
                        }
                    }
                }
                None => {
                    ui.weak(if state == "missing" { "No coverage yet: install what's missing first." } else if has_tests { "No coverage yet: Run with Coverage collects it." } else { "No coverage yet. Find the tests on the Tests tab first." });
                }
            }
            if let Some(err) = &error {
                crate::widgets::alert(ui, err, "danger", false);
            }
            let why = tool.as_ref().and_then(|t| t["why"].as_str()).unwrap_or_default().to_string();
            match state.as_str() {
                "missing" | "partly" => {
                    crate::widgets::alert(ui, &why, "warning", false);
                    let install = tool.as_ref().and_then(|t| t["install"].as_str()).unwrap_or_default().to_string();
                    // Check Again at the left, Install (the primary) at the right
                    let named = format!("{INSTALL} for {label}");
                    let pressed = crate::widgets::action_row(ui, |ui| crate::widgets::button(ui, CHECK_AGAIN, "secondary").clicked(), &[crate::widgets::Action::icon(&named, "download", "success")]);
                    if pressed.0 {
                        self.ask_tools();
                    }
                    if pressed.1[0].clicked() {
                        self.install(label, &install);
                    }
                }
                "unavailable" => {
                    crate::widgets::alert(ui, &why, "info", false);
                }
                _ => {}
            }
        });
        ui.add_space(crate::layout::ROW_GAP);
    }

    /// Every file covered, to sort and search; a click opens it in Files at its first line not covered.
    fn files_table(&mut self, ui: &mut Ui, read: &Value) {
        let field = ui.text_edit(&mut self.coverage.search, SEARCH_FILES);
        ui.access(&field, Role::TextInput, SEARCH_FILES);
        ui.add_space(crate::layout::ROW_GAP);
        let rows = self.coverage.rows_of(read);
        if rows.is_empty() {
            ui.weak(if self.coverage.search.trim().is_empty() { "No file is covered yet." } else { "No file matches the search." });
            return;
        }
        let columns: Vec<Column> = COLUMNS.iter().map(|(id, title, width)| Column::new(id, title, *width)).collect();
        let height = ui.available_height().max(ui.theme().row_height * 6.0);
        let (mut sort, mut selection) = (self.coverage.sort.take(), std::mem::take(&mut self.coverage.selection));
        let response = ui.table("tests-coverage-files", ListOptions::new("Files covered", rows.len()).height(height), &columns, &mut sort, &mut selection, |ui, cell| {
            let Some(row) = rows.get(cell.row) else { return };
            let text = match COLUMNS[cell.column].0 {
                "file" => row.path.clone(),
                "framework" => row.framework.clone(),
                "covered" => row.covered.to_string(),
                "partial" => row.partial.to_string(),
                "uncovered" => row.uncovered.to_string(),
                _ => percent(row.pct),
            };
            ui.label(&text);
        });
        (self.coverage.sort, self.coverage.selection) = (sort, selection);
        if let Some(row) = response.list.clicked.or(response.list.activated).and_then(|at| rows.get(at)) {
            self.open_place = Some((row.path.clone(), row.first_missed.unwrap_or(1).saturating_sub(1) as usize));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read() -> Value {
        json!({ "frameworks": [
            { "framework": "cargo", "label": "Cargo", "files": [
                { "path": "src/a.rs", "covered": 8, "partial": 1, "uncovered": 1, "pct": 90.0, "firstMissed": 7 },
                { "path": "src/b.rs", "covered": 1, "partial": 0, "uncovered": 3, "pct": 25.0, "firstMissed": 2 }
            ] },
            { "framework": "vitest", "label": "Vitest", "files": [{ "path": "web/c.ts", "covered": 5, "partial": 0, "uncovered": 0, "pct": 100.0 }] }
        ] })
    }

    /// The files table: least covered first, sorted by a column either way, found by path or framework; a summary
    /// says lines and, where there are branches, branches.
    #[test]
    fn coverage_files_sort_and_search_and_summaries_read() {
        let paths = |rows: Vec<FileRow>| rows.into_iter().map(|r| r.path).collect::<Vec<_>>();
        assert_eq!(paths(file_rows(&read(), "", None)), vec!["src/b.rs", "src/a.rs", "web/c.ts"]);
        let sort = TableSort { column: String::from("uncovered"), direction: SortDirection::Descending };
        assert_eq!(paths(file_rows(&read(), "", Some(&sort))), vec!["src/b.rs", "src/a.rs", "web/c.ts"]);
        let sort = TableSort { column: String::from("file"), direction: SortDirection::Descending };
        assert_eq!(paths(file_rows(&read(), "", Some(&sort))), vec!["web/c.ts", "src/b.rs", "src/a.rs"]);
        assert_eq!(paths(file_rows(&read(), "VITEST", None)), vec!["web/c.ts"]);
        assert_eq!(paths(file_rows(&read(), "a.rs", None)), vec!["src/a.rs"]);
        let summary = json!({ "lines": 10, "covered": 8, "partial": 1, "uncovered": 1, "linePct": 90.0, "branches": 4, "branchesHit": 3, "branchPct": 75.0 });
        assert_eq!(summary_text(&summary), "Lines 90.0% (9 of 10), 1 partly · Branches 75.0% (3 of 4)");
        assert_eq!(summary_text(&json!({ "lines": 0, "covered": 0, "partial": 0, "linePct": null, "branches": 0 })), "Lines – (0 of 0) · Branches not measured");
    }
}
