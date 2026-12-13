//! Files' line numbers coloured by the tests (the Tests page's, `tests_coverage_file`): in the gutter only, the code
//! keeping its own background (FabricUI's `ToneArea::Gutter`), in the theme's translucent tones (`LineTone`) so the
//! numbers read on them. Covered lines are green, partly covered (a branch never ran) orange, and where a test that
//! failed in its latest run failed red (its own line, and the places its failure names), red winning over the others
//! and going once the test passes. Lines no test ran, and lines with nothing to measure (comments, declarations, code
//! the run didn't build), keep the gutter as it is. On unless switched off in the bar (Show Coverage, whose tooltip
//! says what the colours mean) or on the Tests page's Coverage tab: the app's `app-coverage-lines`.
//!
//! A file's coverage colours lines only when its text on disk is the text the run covered, and as it was read (no
//! changes): edited since, the colours move with the lines put in or taken out, and a line whose own text changed
//! loses its colour (the editor does that). A file changed since the run shows none until the next run collects it.

use super::{Files, Incoming};
use fabric_ui::widgets::LineTone;
use serde_json::{Value, json};
use std::collections::HashMap;

/// The app's data key switching it: on unless it's false.
pub const COVERAGE_KEY: &str = "app-coverage-lines";

/// Whether Files colours lines by coverage, as the app's data says.
pub fn coverage_shown(app: &taskproxy::app::AppCtx) -> bool {
    taskproxy::shell_view::app_value(app, COVERAGE_KEY) != Value::Bool(false)
}

/// What's been asked for: each open file's ask, by path, numbered by the coverage it was asked of (raised whenever
/// the tests or their coverage change).
#[derive(Default)]
pub struct CoverageLines {
    pub(super) asked: HashMap<String, u64>,
    pub(super) generation: u64,
    /// The app's setting as just switched in the bar, until the app's data has it.
    pub(super) switched: Option<bool>,
}

/// What each colour means, as the Coverage tab's legend and Show Coverage's tooltip say it: the tone, and its words.
pub const LEGEND: [(Option<LineTone>, &str); 4] = [
    (Some(LineTone::Success), "Covered: the tests ran it."),
    (Some(LineTone::Warning), "Partly: some of its branches never ran."),
    (Some(LineTone::Danger), "Failed: a failing test failed here."),
    (None, "No color: no test ran it, or nothing to measure (comments, declarations), or code this run didn't build."),
];

/// The legend as one text, a line for each colour (Show Coverage's tooltip).
pub fn legend_text() -> String {
    let colour = |tone: Option<LineTone>| match tone {
        Some(LineTone::Success) => "Green",
        Some(LineTone::Warning) => "Orange",
        Some(LineTone::Danger) => "Red",
        _ => "",
    };
    let mut lines = vec![String::from("Colours the line numbers by the tests' latest runs.")];
    lines.extend(LEGEND.iter().map(|(tone, text)| if tone.is_some() { format!("{} · {text}", colour(*tone)) } else { text.to_string() }));
    lines.join("\n")
}

/// Draws the legend: a swatch of each tone as the gutter shows it (none for no colour), and its words.
pub fn legend_ui(ui: &mut fabric_ui::Ui) {
    let code = ui.theme().code.clone();
    let row = ui.theme().row_height;
    for (tone, text) in LEGEND {
        ui.horizontal(|ui| {
            let swatch = ui.allocate(fabric_ui::vec2(row * 0.9, row * 0.7));
            ui.paint_rect(swatch, code.gutter_bg, 2.0);
            if let Some(tone) = tone {
                ui.paint_rect(swatch, code.line_tone_color(tone), 2.0);
            }
            ui.wrapped_label(text);
        });
    }
}

/// The tones of `lines` (`[line, "c"|"p"|"u"|"f"]`, from 1), by the editor's lines (from 0): covered green, partly
/// orange, failed here red; uncovered none.
pub fn tones_of(lines: &Value) -> Vec<(usize, LineTone)> {
    lines
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let n = l[0].as_u64().filter(|n| *n > 0)? as usize - 1;
            let tone = match l[1].as_str()? {
                "c" => LineTone::Success,
                "p" => LineTone::Warning,
                "f" => LineTone::Danger,
                _ => return None,
            };
            Some((n, tone))
        })
        .collect()
}

impl Files {
    /// Whether lines are coloured by coverage now.
    pub fn coverage_on(&self) -> bool {
        self.coverage.switched.unwrap_or_else(|| coverage_shown(&self.app))
    }

    /// Switches colouring lines by coverage for every file (and the Tests page's switch with it).
    pub fn toggle_coverage(&mut self) {
        let on = !self.coverage_on();
        self.coverage.switched = Some(on);
        self.call("patch_app_data", json!({ "patch": { "set": { COVERAGE_KEY: on } }, "screen": "native-files" }), |result| match result {
            Ok(_) => Incoming::CoverageSaved,
            Err(err) => Incoming::Failed(err),
        });
    }

    /// Asks for the coverage of each open file not yet asked for since coverage last changed, or takes the colours
    /// away while it's off.
    pub(super) fn coverage_tick(&mut self) {
        if !self.coverage_on() {
            if !self.coverage.asked.is_empty() {
                self.coverage.asked.clear();
                for tab in &mut self.tabs {
                    if let Some(editor) = tab.editor.as_mut() {
                        editor.clear_line_tones();
                    }
                }
            }
            return;
        }
        let generation = self.coverage.generation;
        let wanted: Vec<String> = self.tabs.iter().filter(|t| t.editor.is_some() && self.coverage.asked.get(&t.path) != Some(&generation)).map(|t| t.path.clone()).collect();
        for path in wanted {
            self.coverage.asked.insert(path.clone(), generation);
            let asked = path.clone();
            self.call("tests_coverage_file", json!({ "path": path }), move |result| Incoming::CoverageLines { path: asked, generation, result });
        }
    }

    /// Coverage changed (a run, or another project's tests): every open file is asked for again.
    pub(super) fn coverage_changed(&mut self) {
        self.coverage.generation += 1;
    }

    /// A file's coverage came: its lines coloured when it's the text the run covered and shown as read, none when the
    /// file changed on disk since; left as they are (moved with the edits) while it has changes.
    pub(super) fn coverage_came(&mut self, path: &str, generation: u64, result: Result<Value, String>) {
        if generation != self.coverage.generation || !self.coverage_on() {
            return;
        }
        let Ok(answer) = result else { return };
        let Some(tab) = self.tabs.iter_mut().find(|t| t.path == path) else { return };
        if tab.dirty {
            return;
        }
        let Some(editor) = tab.editor.as_mut() else { return };
        if answer["hash"].as_str() == Some(tab.hash.as_str()) {
            editor.set_line_tones(tones_of(&answer["lines"]));
        } else {
            editor.clear_line_tones();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_lines_become_the_editors_tones() {
        // (Uncovered lines keep the gutter as it is: only covered, partly covered and failed lines have a tone)
        let lines = json!([[1, "c"], [3, "p"], [4, "u"], [6, "f"], [0, "c"], [5, "x"]]);
        assert_eq!(tones_of(&lines), vec![(0, LineTone::Success), (2, LineTone::Warning), (5, LineTone::Danger)]);
        assert!(legend_text().contains("Red · Failed: a failing test failed here.") && legend_text().contains("No color: no test ran it"));
    }
}
