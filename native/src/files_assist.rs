//! Files' language server help while typing, as the web editor asks for it (`afterTyping` in `wc/code-editor.js`):
//! completions on Ctrl+Space, on a server's trigger character, or a moment after a word character is typed; hover
//! when the pointer rests on the text; and signature help on a server's signature trigger (closed by `)`). Answers
//! come from `lsp_request` and are shown by Fabric UI's code editor (`show_completions`, `show_hover`,
//! `show_signature`), only while the file and the caret are still where they were asked about.

use super::{Files, Incoming};
use fabric_ui::widgets::code_editor::{CodeEditor, Completion, Pos};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// How long after a word character is typed completions are asked for.
pub const COMPLETE_DELAY: Duration = Duration::from_millis(150);

/// What a language server answered, for the file it was asked about.
#[derive(Debug)]
pub enum Help {
    /// The answer to the editor's completion request of this id.
    Completions(u64, Vec<Completion>),
    /// The answer to the editor's hover request of this id.
    Hover(u64, String),
    /// The signature, and the active parameter as UTF-16 offsets into it.
    Signature(String, Option<(usize, usize)>),
}

/// The completions in `lsp_request`'s answer.
pub fn completions_of(answer: &Value) -> Vec<Completion> {
    let text = |item: &Value, name: &str| item[name].as_str().unwrap_or_default().to_string();
    answer["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| Completion {
            label: text(item, "label"),
            kind: text(item, "kind"),
            detail: text(item, "detail"),
            documentation: text(item, "documentation"),
            insert: text(item, "insertText"),
            filter: text(item, "filterText"),
        })
        .collect()
}

/// Byte offsets into `label` for UTF-16 offsets into it.
pub fn utf16_range(label: &str, (from, to): (usize, usize)) -> Option<std::ops::Range<usize>> {
    let byte = |units: usize| {
        let mut counted = 0;
        for (at, c) in label.char_indices() {
            if counted >= units {
                return Some(at);
            }
            counted += c.len_utf16();
        }
        (counted >= units).then_some(label.len())
    };
    Some(byte(from)?..byte(to)?)
}

fn has(status: &Option<Value>, feature: &str) -> bool {
    status.as_ref().is_some_and(|status| {
        status["state"] == "running"
            && status["features"]
                .as_array()
                .is_some_and(|list| list.iter().any(|f| f.as_str() == Some(feature)))
    })
}

fn triggers(status: &Option<Value>, name: &str) -> Vec<String> {
    status.as_ref().map_or_else(Vec::new, |status| {
        status[name]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t.as_str().map(String::from))
            .collect()
    })
}

impl Files {
    /// Asks the language server of the tab at `at` for `kind` at the place `pos`. Completions answer the editor's
    /// request `request`, or a new one at the caret.
    pub(super) fn ask_help(&mut self, at: usize, kind: &str, pos: Pos, request: Option<u64>) {
        let tab = &mut self.tabs[at];
        let feature = if kind == "signature" {
            "signatureHelp"
        } else {
            kind
        };
        if !has(&tab.lsp, feature) {
            return;
        }
        let Some(editor) = tab.editor.as_mut() else {
            return;
        };
        let (pos, request) = match (kind, request) {
            ("completion", None) => {
                let asked = editor.request_completions();
                (asked.at, asked.id)
            }
            (_, request) => (pos, request.unwrap_or_default()),
        };
        let (path, kind) = (tab.path.clone(), kind.to_string());
        let args = json!({ "path": path, "kind": feature, "line": pos.line, "ch": editor.utf16_of(pos), "extra": null });
        self.call("lsp_request", args, move |result| match result {
            Ok(answer) => Incoming::Help {
                path,
                at: pos,
                help: match kind.as_str() {
                    "completion" => Help::Completions(request, completions_of(&answer)),
                    "hover" => Help::Hover(
                        request,
                        answer["text"].as_str().unwrap_or_default().to_string(),
                    ),
                    _ => Help::Signature(
                        answer["label"].as_str().unwrap_or_default().to_string(),
                        answer["parameters"]
                            .as_array()
                            .and_then(|list| {
                                list.get(answer["activeParameter"].as_u64().unwrap_or(0) as usize)
                            })
                            .and_then(|range| {
                                Some((range[0].as_u64()? as usize, range[1].as_u64()? as usize))
                            }),
                    ),
                },
            },
            // (Help that can't be had is nothing to tell)
            Err(_) => Incoming::Wake,
        });
    }

    /// Shows an answer, when its file is still open and the caret where it was asked (hover: anywhere).
    pub(super) fn show_help(&mut self, path: &str, at: Pos, help: Help) {
        let Some(editor) = self.tab_mut(path).and_then(|tab| tab.editor.as_mut()) else {
            return;
        };
        let head = editor.primary_selection().head;
        match help {
            // (The editor drops an answer to a request gone stale: the pointer moved on)
            Help::Hover(request, text) => {
                editor.show_hover(request, at, text);
            }
            // (The editor drops an answer to a request gone stale)
            Help::Completions(request, items) => {
                editor.show_completions(request, items);
            }
            Help::Signature(label, active) if head == at => {
                let active = active.and_then(|range| utf16_range(&label, range));
                editor.show_signature(label, active)
            }
            _ => {}
        }
    }

    /// After the tab at `at` was typed in: the character typed before the caret, when one was, asks for what it
    /// triggers.
    pub(super) fn after_typing(&mut self, at: usize, before: Pos) {
        let tab = &self.tabs[at];
        let Some(editor) = tab.editor.as_ref() else {
            return;
        };
        let Some(typed) = typed_char(editor, before) else {
            return;
        };
        let head = editor.primary_selection().head;
        let open = editor.completions().is_some();
        let typed = typed.to_string();
        if triggers(&tab.lsp, "completionTriggers").contains(&typed) {
            self.ask_help(at, "completion", head, None);
        } else if typed.chars().all(|c| c.is_alphanumeric() || c == '_') && !open {
            self.complete_after = Some((tab.path.clone(), Instant::now() + COMPLETE_DELAY));
            self.wake_after(COMPLETE_DELAY);
        }
        let tab = &mut self.tabs[at];
        if triggers(&tab.lsp, "signatureTriggers").contains(&typed) {
            self.ask_help(at, "signature", head, None);
        } else if typed == ")"
            && let Some(editor) = tab.editor.as_mut()
        {
            editor.close_signature();
        }
    }

    /// Asks for completions a moment after a word character was typed, when the file is still shown.
    pub(super) fn complete_when_due(&mut self) {
        let Some((path, due)) = self.complete_after.clone() else {
            return;
        };
        if Instant::now() < due {
            return;
        }
        self.complete_after = None;
        let Some(at) = self
            .active
            .filter(|at| self.tabs.get(*at).is_some_and(|tab| tab.path == path))
        else {
            return;
        };
        if let Some(head) = self.tabs[at]
            .editor
            .as_ref()
            .filter(|e| e.completions().is_none())
            .map(|e| e.primary_selection().head)
        {
            self.ask_help(at, "completion", head, None);
        }
    }
}

/// The one character typed just before the caret, when the caret moved on by one on its line since `before`.
pub fn typed_char(editor: &CodeEditor, before: Pos) -> Option<char> {
    let head = editor.primary_selection().head;
    if editor.selections().len() != 1 || head.line != before.line || head.ch <= before.ch {
        return None;
    }
    let line = editor.line(head.line)?;
    // (`before` is a place in the text before the edit, which may be inside a character of the text now)
    let typed = line.get(before.ch..head.ch)?;
    let mut chars = typed.chars();
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read_into_completions_and_a_parameters_utf16_place_into_bytes() {
        let answer = json!({ "items": [{ "label": "println", "kind": "macro", "detail": "", "documentation": "Prints.", "insertText": "println!", "filterText": "println" }], "incomplete": false });
        let list = completions_of(&answer);
        assert_eq!(list.len(), 1);
        assert_eq!(
            (
                list[0].label.as_str(),
                list[0].insert.as_str(),
                list[0].documentation.as_str()
            ),
            ("println", "println!", "Prints.")
        );
        assert_eq!(utf16_range("fn f(é: u8, 😀: u8)", (5, 10)), Some(5..11));
        assert_eq!(utf16_range("fn f(é: u8, 😀: u8)", (12, 18)), Some(13..21));
        assert_eq!(utf16_range("ab", (1, 9)), None);
    }

    #[test]
    fn the_character_typed_is_told_only_when_the_caret_moved_on_by_one() {
        let mut editor = CodeEditor::new("foo(");
        let at = |ch| fabric_ui::widgets::code_editor::Selection::caret(Pos::new(0, ch));
        editor.set_selections(vec![at(4)], None, false);
        assert_eq!(typed_char(&editor, Pos::new(0, 3)), Some('('));
        assert_eq!(
            typed_char(&editor, Pos::new(0, 2)),
            None,
            "two typed (a paste)"
        );
        assert_eq!(typed_char(&editor, Pos::new(0, 4)), None);
    }

    /// A place from before an edit that's inside a character now (an edit before it on the line) tells nothing, never
    /// cutting the character in two.
    #[test]
    fn a_place_inside_a_character_tells_no_character_typed() {
        let mut editor = CodeEditor::new("éaaa");
        editor.set_selections(vec![fabric_ui::widgets::code_editor::Selection::caret(Pos::new(0, 3))], None, false);
        assert_eq!(typed_char(&editor, Pos::new(0, 1)), None);
    }
}
