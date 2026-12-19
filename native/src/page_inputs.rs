//! Inputs for a page's variables, beside the scripts that use them: a `taskproxy-input` block
//!
//! ```text
//! variable: Episode
//! label: Episode
//! kind: text | message | choice | file
//! options: a, b, c        (a choice's)
//! filter: *.ps1           (a file's: the project's files it lists)
//! ```
//!
//! draws a field whose value is the page variable `variable`, the one Variables' Page scope shows, so the two stay
//! in step and the page's scripts get it as `$Episode`.

use super::{Incoming, Pages};
use fabric_ui::Ui;
use serde_json::json;
use std::collections::HashMap;

/// What an input block says.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub variable: String,
    pub label: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Text,
    /// Several lines, such as a commit message.
    Message,
    Choice(Vec<String>),
    /// A file of the project, among those `filter` finds (`*` for any).
    File(String),
}

/// An input block's settings read; None without a variable (a name of letters, digits and `_`).
pub fn read(code: &str) -> Option<Input> {
    let settings = crate::site_view::block_settings(code);
    let variable = settings.get("variable")?.trim().to_string();
    if variable.is_empty() || !variable.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let label = settings.get("label").cloned().filter(|l| !l.is_empty()).unwrap_or_else(|| variable.clone());
    let kind = match settings.get("kind").map(|k| k.to_lowercase()).as_deref() {
        Some("message") => Kind::Message,
        Some("choice") => Kind::Choice(settings.get("options").map(|o| o.split(',').map(|o| o.trim().to_string()).filter(|o| !o.is_empty()).collect()).unwrap_or_default()),
        Some("file") => Kind::File(settings.get("filter").cloned().filter(|f| !f.is_empty()).unwrap_or_else(|| String::from("*"))),
        _ => Kind::Text,
    };
    Some(Input { variable, label, kind })
}

/// The variables a page's input blocks set, for Variables' Page scope.
pub fn variables_of(language: &str, code: &str) -> Option<String> {
    (language == "taskproxy-input").then(|| read(code).map(|i| i.variable)).flatten()
}

/// The project's files each file input lists, by its filter (None while they're read), and the words typed to find
/// one, by its label.
#[derive(Default)]
pub struct Files(pub HashMap<String, Option<Vec<String>>>, pub HashMap<String, String>);

impl Pages {
    /// An input block: its label and field, set to the page variable it names.
    pub(super) fn input_ui(&mut self, ui: &mut Ui, code: &str) {
        let Some(input) = read(code) else {
            crate::widgets::alert(ui, "This input block needs a variable: setting, a name of letters, digits and _.", "warning", false);
            return;
        };
        let now = self.page_value(&input.variable).unwrap_or_default();
        let mut value = now.clone();
        // (`label: field` on one line, the field growing with what's typed and on the next line only once it's too
        // wide for the room after its label, or narrower than `widgets::NARROW_FIELDS`)
        let narrow = ui.available_width() < crate::widgets::NARROW_FIELDS;
        let label = format!("{}:", input.label);
        match &input.kind {
            Kind::Text => {
                ui.push_id(("input", &input.variable), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(&label);
                        crate::widgets::growing_field(ui, &mut value, &input.label, narrow, false);
                    })
                });
            }
            // (Several lines, as a commit message: the field under its label, the row's width)
            Kind::Message => {
                ui.label(&label);
                ui.text_edit_multiline(&mut value, &input.label, 4);
            }
            Kind::Choice(options) => {
                let labels: Vec<&str> = options.iter().map(String::as_str).collect();
                let mut at = options.iter().position(|o| *o == value).unwrap_or(usize::MAX);
                ui.push_id(("input", &input.variable), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(&label);
                        if ui.combo(&input.label, &mut at, &labels).changed()
                            && let Some(chosen) = options.get(at)
                        {
                            value = chosen.clone();
                        }
                    })
                });
            }
            Kind::File(filter) => {
                ui.label(&label);
                self.file_input_ui(ui, &input.label, filter, &mut value);
            }
        }
        if value != now {
            self.set_value(&input.variable, &value);
        }
    }

    /// A file input: the project's files `filter` finds, read once, to choose from.
    fn file_input_ui(&mut self, ui: &mut Ui, label: &str, filter: &str, value: &mut String) {
        let Some(found) = self.input_files.0.get(filter) else {
            self.input_files.0.insert(filter.to_string(), None);
            let filter = filter.to_string();
            self.call("search_project_files", json!({ "filter": filter, "display": "" }), move |result| {
                let files = result
                    .ok()
                    .and_then(|found| found.as_array().cloned())
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|item| item["value"].as_str().or(item["id"].as_str()).or(item.as_str()).map(|p| p.replace('\\', "/")))
                    .collect();
                Some(Incoming::InputFiles { filter, files })
            });
            ui.weak("Reading the project's files…");
            return;
        };
        // (Drawn from the list kept, never a copy of it each frame: `*` lists every file of the project)
        let Some(files) = found else {
            ui.weak("Reading the project's files…");
            return;
        };
        if files.is_empty() {
            ui.weak(&format!("No files of the project match {filter}."));
            return;
        }
        let search = self.input_files.1.entry(label.to_string()).or_default();
        if let Some(chosen) = choose_file(ui, label, files, search, value) {
            *value = chosen;
        }
    }
}

/// A file input's choices: the file chosen as a removable chip, a field narrowing the files, and the files it finds
/// (each a button); the file chosen this frame ("" when the chip's removed).
pub fn choose_file(ui: &mut Ui, label: &str, files: &[String], search: &mut String, value: &str) -> Option<String> {
    let mut chosen = None;
    if !value.is_empty() && crate::pickers::chip(ui, "file", value) {
        chosen = Some(String::new());
    }
    if files.len() > crate::pickers::SHOWN {
        crate::widgets::text_field(ui, &format!("Find {label}"), search, "Part of its path", false);
    }
    let shown: Vec<&String> = files.iter().filter(|f| f.as_str() != value && crate::pickers::matches(f, search)).collect();
    if shown.is_empty() {
        ui.small("No other files match.");
    }
    for file in shown.iter().take(crate::pickers::SHOWN) {
        if ui.push_id(("input-file", file.as_str()), |ui| crate::widgets::icon_button(ui, "file", file, "secondary")).clicked() {
            chosen = Some(file.to_string());
        }
    }
    if shown.len() > crate::pickers::SHOWN {
        ui.small(&format!("{} more: type to narrow them.", shown.len() - crate::pickers::SHOWN));
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_input_block_is_read_with_its_kind() {
        assert_eq!(read("variable: Episode\nlabel: Episode number"), Some(Input { variable: "Episode".into(), label: "Episode number".into(), kind: Kind::Text }));
        assert_eq!(read("variable: CommitMessage\nkind: message").map(|i| (i.label, i.kind)), Some(("CommitMessage".into(), Kind::Message)));
        assert_eq!(read("variable: Env\nkind: choice\noptions: dev, test , prod").map(|i| i.kind), Some(Kind::Choice(vec!["dev".into(), "test".into(), "prod".into()])));
        assert_eq!(read("variable: Script\nkind: file\nfilter: *.ps1").map(|i| i.kind), Some(Kind::File("*.ps1".into())));
        assert_eq!(read("label: No variable"), None);
        assert_eq!(read("variable: $(rm)"), None);
    }

    #[test]
    fn a_file_is_chosen_from_those_found_and_narrowed_by_words() {
        let files: Vec<String> = (0..20).map(|i| format!("scripts/Task{i}.ps1")).collect();
        let value = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let kept = value.clone();
        let mut search = String::new();
        let mut h = fabric_ui::Harness::new(move |ui| {
            let now = kept.borrow().clone();
            if let Some(chosen) = choose_file(ui, "Script", &files, &mut search, &now) {
                *kept.borrow_mut() = chosen;
            }
        });
        h.set_size(fabric_ui::vec2(800.0, 1200.0)).step();
        assert!(h.query(fabric_ui::Role::Button, "scripts/Task19.ps1").is_none(), "more than a screen's worth wait for words");
        h.focus(fabric_ui::Role::TextInput, "Find Script");
        h.type_text("task19");
        h.step();
        h.click(fabric_ui::Role::Button, "scripts/Task19.ps1").step();
        assert_eq!(*value.borrow(), "scripts/Task19.ps1");
        h.step();
        h.click(fabric_ui::Role::Button, "Remove scripts/Task19.ps1").step();
        assert_eq!(*value.borrow(), "");
    }
}
