//! Settings' Import with AI, as the web Import has it (`suggest` in `wc/page-import.js`): with the `markdown`
//! integration on, Suggest with AI asks for each page's title, description and navigation folders from what an import
//! would make (`plan_page_folder`), and shows them in a table to change before importing. Suggestions are kept for the
//! project and folder they were made for, with any changes, until they're cleared or used to import.

use super::{Home, Incoming};
use crate::ai::AiModel;
use fabric_ui::Ui;
use serde_json::{Value, json};
use std::collections::HashMap;

/// How many lists an answer is tried for, so a long answer full of other brackets can't hold up the window.
const MAX_ATTEMPTS: usize = 50;

/// A page suggested: its file, title, description, and navigation folders (as typed, separated by /).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub file: String,
    pub title: String,
    pub subtitle: String,
    pub nav: String,
}

#[derive(Default)]
pub struct ImportAi {
    /// Suggestions by `path|folder`.
    pub suggestions: HashMap<String, Vec<Row>>,
    pub models: Option<Vec<AiModel>>,
    loading: bool,
    pub chosen: Option<(String, String)>,
    /// The request being written: its id and what it's for.
    pub job: Option<(String, String)>,
    /// Instructions for AI, for the markdown import's.
    pub instructions: crate::ai_instructions::Instructions,
}

/// Where the list starting at `from` ends: its matching `]`, skipping brackets in JSON strings, or None.
fn list_end(answer: &[char], from: usize) -> Option<usize> {
    let (mut depth, mut in_string, mut at) = (0i32, false, from);
    while at < answer.len() {
        let c = answer[at];
        if in_string {
            if c == '\\' {
                at += 1;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
        } else if c == '[' || c == '{' {
            depth += 1;
        } else if c == ']' || c == '}' {
            depth -= 1;
            if depth == 0 {
                return (c == ']').then_some(at);
            }
            if depth < 0 {
                return None;
            }
        }
        at += 1;
    }
    None
}

/// The list of pages in an AI answer: JSON, maybe with text round it, or in a fenced block.
pub fn parse_suggestions(answer: &str) -> Option<Vec<Value>> {
    let list = |part: &str| serde_json::from_str::<Value>(part).ok().and_then(|v| v.as_array().cloned());
    static FENCED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)```(?:json)?\s*\n([\s\S]*?)```").expect("pattern"));
    static STARTS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\[\s*\{").expect("pattern"));
    if let Some(fenced) = FENCED.captures(answer)
        && let Some(found) = list(fenced[1].trim())
    {
        return Some(found);
    }
    let chars: Vec<char> = answer.chars().collect();
    let starts = &*STARTS;
    for found in starts.find_iter(answer).take(MAX_ATTEMPTS) {
        let from = answer[..found.start()].chars().count();
        if let Some(end) = list_end(&chars, from)
            && let Some(found) = list(&chars[from..=end].iter().collect::<String>())
        {
            return Some(found);
        }
    }
    None
}

/// Each planned page with what was suggested for it (what the plan has where nothing usable was).
pub fn merge(plan: &[Value], suggested: &[Value]) -> Vec<Row> {
    plan.iter()
        .map(|page| {
            let file = page["file"].as_str().unwrap_or_default().to_string();
            let found = suggested.iter().find(|s| s["file"] == file.as_str()).cloned().unwrap_or(Value::Null);
            let text = |key: &str| found[key].as_str().map(str::trim).filter(|t| !t.is_empty()).map(String::from).unwrap_or_else(|| page[key].as_str().unwrap_or_default().to_string());
            let nav: Vec<String> = match found["navPath"].as_array() {
                Some(list) => list.iter().filter_map(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(String::from).collect(),
                None => page["navPath"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect(),
            };
            Row { title: text("title"), subtitle: text("subtitle"), nav: nav.join(" / "), file }
        })
        .collect()
}

/// The suggestions as the import's overrides.
pub fn overrides(rows: &[Row]) -> Value {
    let mut out = serde_json::Map::new();
    for row in rows {
        let title = row.title.trim();
        out.insert(
            row.file.clone(),
            json!({
                "title": if title.is_empty() { Value::Null } else { json!(title) },
                "subtitle": row.subtitle.trim(),
                "navPath": row.nav.split('/').map(str::trim).filter(|n| !n.is_empty()).collect::<Vec<_>>(),
            }),
        );
    }
    Value::Object(out)
}

impl Home {
    /// What suggestions are for: the open project and the folder chosen.
    pub(super) fn suggestion_key(&self, folder: &str) -> Option<String> {
        taskproxy::shell_view::open_project(&self.app).map(|p| format!("{}|{folder}", p.path))
    }

    /// Suggest with AI (and the table of suggestions), while the integration is on. True while it's suggesting.
    pub(super) fn import_ai_ui(&mut self, ui: &mut Ui, folder: &str) -> bool {
        let Some(key) = self.suggestion_key(folder) else { return false };
        let on = crate::ai::is_on(&self.app, "markdown");
        if on && self.import_ai.models.is_none() && !self.import_ai.loading {
            self.import_ai.loading = true;
            self.call("ai_settings", json!({}), |r| Some(Incoming::ImportModels(r.map(|v| crate::ai::models_of(&v)).unwrap_or_default())));
        }
        let busy = self.import_ai.job.as_ref().is_some_and(|(_, k)| *k == key);
        if on && let Some(models) = self.import_ai.models.clone().filter(|m| !m.is_empty()) {
            let current = crate::ai::pick(&self.app, &models, self.import_ai.chosen.as_ref(), "markdown");
            let mut at = current.as_ref().and_then(|c| models.iter().position(|m| m == c)).unwrap_or(0);
            let labels: Vec<&str> = models.iter().map(|m| m.label.as_str()).collect();
            ui.horizontal_wrapped(|ui| {
                if ui.combo("Model", &mut at, &labels).changed()
                    && let Some(m) = models.get(at)
                {
                    self.import_ai.chosen = Some((m.provider.clone(), m.model.clone()));
                }
                let look = crate::ai_instructions::Look { label: "Suggest with AI", icon: "sparkles", busy: "Suggesting" };
                let other = !busy && self.import_ai.job.is_some();
                match crate::ai_instructions::action_ui(ui, &look, crate::ai_instructions::State::of(busy, other), &mut self.import_ai.instructions, &self.app, &self.wake, "markdown") {
                    Some(crate::ai_instructions::Pressed::Write) => self.suggest(folder, key.clone(), models.get(at).cloned()),
                    Some(crate::ai_instructions::Pressed::Cancel) => {
                        if let Some((id, _)) = self.import_ai.job.take() {
                            self.call("ai_cancel", json!({ "requestId": id }), |_| None);
                        }
                    }
                    None => {}
                }
            });
        }
        let mut clear = false;
        if let Some(rows) = self.import_ai.suggestions.get_mut(&key) {
            // The suggestions as a section, Clear Suggestions at the right of its title
            clear = crate::layout::section_header(ui, "Suggestions", &[crate::widgets::Action::icon("Clear Suggestions", "xmark", "")])[0].clicked();
            ui.wrapped_label("Suggested by AI. Change anything before importing. Separate navigation folders with /, and leave them empty for the top of the import.");
            for (i, row) in rows.iter_mut().enumerate() {
                ui.push_id(("import-row", i), |ui| {
                    ui.label(&row.file);
                    ui.horizontal_wrapped(|ui| {
                        ui.text_edit(&mut row.title, "Title");
                        ui.text_edit(&mut row.subtitle, "Description");
                        ui.text_edit(&mut row.nav, "Navigation folders");
                    });
                });
            }
        }
        if clear {
            self.import_ai.suggestions.remove(&key);
        }
        busy
    }

    fn suggest(&mut self, folder: &str, key: String, model: Option<AiModel>) {
        let Some(model) = model else { return };
        let id = format!("ai-native-import-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default());
        self.import_ai.job = Some((id.clone(), key.clone()));
        let instructions = crate::ai::instructions_for(&self.app, "markdown");
        let (app, inbox, wake, folder) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), folder.to_string());
        taskproxy::app::spawn(async move {
            let result = async {
                let run = |name: &'static str, args: Value| {
                    let app = app.clone();
                    async move { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, taskproxy::commands::Args::new(args)?).await }
                };
                let plan = run("plan_page_folder", json!({ "folder": folder })).await?;
                let plan = plan.as_array().cloned().unwrap_or_default();
                if plan.is_empty() {
                    return Err(String::from("This folder has no markdown files that could be read as text."));
                }
                let shown: Vec<Value> = plan.iter().map(|p| json!({ "file": p["file"], "title": p["title"], "subtitle": p["subtitle"], "navPath": p["navPath"], "start": p["excerpt"] })).collect();
                let context = format!("The markdown files, with what an import would use now and how each one starts:\n\n{}", serde_json::to_string_pretty(&shown).unwrap_or_default());
                let request = json!({
                    "requestId": id,
                    "integration": "markdown",
                    "model": { "provider": model.provider, "model": model.model },
                    "instructions": instructions,
                    "request": "Suggest each page's title, description, and navigation folders.",
                    "context": context,
                });
                let draft = run("ai_write", json!({ "request": request })).await?;
                let suggested = parse_suggestions(draft.as_str().unwrap_or_default()).ok_or_else(|| String::from("The AI answer wasn't the list of pages asked for. Try again, or with another model."))?;
                Ok(merge(&plan, &suggested))
            }
            .await;
            if let Ok(mut i) = inbox.lock() {
                i.push(Incoming::Suggested { id, key, result });
            }
            wake();
        });
    }

    pub(super) fn suggested(&mut self, id: String, key: String, result: Result<Vec<Row>, String>) {
        if self.import_ai.job.as_ref().is_none_or(|(job, _)| *job != id) {
            return;
        }
        self.import_ai.job = None;
        match result {
            Ok(rows) => {
                self.import_ai.suggestions.insert(key, rows);
            }
            Err(err) => {
                self.notes.insert("import", (err, "danger"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_are_read_from_an_answer_and_merged_with_the_plan() {
        let answer = "Here you go [see below]:\n[{\"file\": \"a.md\", \"title\": \"Alpha [1]\", \"navPath\": [\"Docs\", \" \"]}, {\"file\": \"b.md\", \"subtitle\": \"About B\"}] Thanks";
        let found = parse_suggestions(answer).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(parse_suggestions("```json\n[{\"file\":\"x\"}]\n```").unwrap()[0]["file"], "x");
        assert!(parse_suggestions("no list here [1, 2]").is_none());
        let plan = vec![json!({ "file": "a.md", "title": "A", "subtitle": "", "navPath": [] }), json!({ "file": "b.md", "title": "B", "subtitle": "", "navPath": ["Guides"] })];
        let rows = merge(&plan, &found);
        assert_eq!(rows[0], Row { file: String::from("a.md"), title: String::from("Alpha [1]"), subtitle: String::new(), nav: String::from("Docs") });
        assert_eq!(rows[1], Row { file: String::from("b.md"), title: String::from("B"), subtitle: String::from("About B"), nav: String::from("Guides") });
        let o = overrides(&rows);
        assert_eq!(o["a.md"], json!({ "title": "Alpha [1]", "subtitle": "", "navPath": ["Docs"] }));
    }
}
