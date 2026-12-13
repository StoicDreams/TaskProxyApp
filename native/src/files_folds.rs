//! Files' folding from the file's language server: the blocks the server knows (regions, comment blocks, imports,
//! multi-line strings, languages without brackets) fold as the language means them. Asked for when a running server
//! with `foldingRange` among its features says so for the file (as it's opened), and again once edits pause; without
//! one, or when it can't answer, the editor finds blocks from brackets and indentation (`CodeEditor::set_fold_ranges`
//! with None). The ask goes in the language server's turn after the edits sent before it, and an answer for text since
//! edited is dropped: the ask after the edits pause brings the one for the text shown.

use super::{Files, Highlight, Tab};
use fabric_ui::widgets::code_editor::{CodeEditor, FoldRange};
use serde_json::Value;
use std::time::{Duration, Instant};

/// How long edits pause before the server is asked for the folds again.
pub const FOLDS_DELAY: Duration = Duration::from_millis(500);

/// Whether the tab's language server is running and folds.
pub fn server_folds(lsp: &Option<Value>) -> bool {
    lsp.as_ref().is_some_and(|s| s["state"] == "running" && s["features"].as_array().is_some_and(|f| f.iter().any(|f| f == "foldingRange")))
}

/// The ranges in `lsp_request`'s `foldingRange` answer (`[{ start, end }]`, lines from 0).
pub fn ranges(answer: &Value) -> Vec<FoldRange> {
    answer
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| Some(FoldRange { start: r["start"].as_u64()? as usize, end: r["end"].as_u64()? as usize }))
        .collect()
}

/// Gives the editor the server's folds answered for its text at `revision`: none (brackets and indentation) when the
/// server couldn't answer; nothing changes when the text was edited since it was asked.
pub fn take(editor: &mut CodeEditor, revision: u64, answer: Result<Value, String>) {
    if editor.revision() != revision {
        return;
    }
    editor.set_fold_ranges(answer.ok().map(|a| ranges(&a)));
}

impl Files {
    /// The tab's language server said what it is: asked for its folds when it folds, else the editor finds them.
    pub(super) fn folds_for_server(&mut self, path: &str) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.path == path) else { return };
        if server_folds(&tab.lsp) {
            self.ask_folds(path);
        } else if let Some(editor) = tab.editor.as_mut() {
            editor.set_fold_ranges(None);
        }
    }

    /// The tab at `path` was edited: its folds are asked for again once edits pause, when its server folds.
    pub(super) fn folds_after_edit(&mut self, path: &str) {
        if self.tabs.iter().any(|t| t.path == path && server_folds(&t.lsp)) {
            self.folds_after = Some((path.to_string(), Instant::now() + FOLDS_DELAY));
            self.wake_after(FOLDS_DELAY);
        }
    }

    /// Asks for the folds once edits have paused, for the file still open.
    pub(super) fn folds_when_due(&mut self) {
        let Some((path, due)) = self.folds_after.clone() else { return };
        if Instant::now() < due {
            return;
        }
        self.folds_after = None;
        self.ask_folds(&path);
    }

    /// Asks the file's language server for its folds, for its text now.
    fn ask_folds(&mut self, path: &str) {
        let Some(revision) = self.tabs.iter().find(|t| t.path == path && server_folds(&t.lsp)).and_then(|t: &Tab| t.editor.as_ref()).map(CodeEditor::revision) else { return };
        #[cfg(test)]
        self.folds_asked.push((path.to_string(), revision));
        self.highlight.send(Highlight::LspFolds { path: path.to_string(), revision });
    }

    /// The server's folds answered for the file at `path`, at `revision`.
    pub(super) fn take_folds(&mut self, path: &str, revision: u64, answer: Result<Value, String>) {
        if let Some(editor) = self.tabs.iter_mut().find(|t| t.path == path).and_then(|t| t.editor.as_mut()) {
            take(editor, revision, answer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn editor(text: &str) -> CodeEditor {
        CodeEditor::new(text)
    }

    /// A running server whose features include `foldingRange` folds; one starting, stopped or without it doesn't.
    #[test]
    fn only_a_running_server_with_folding_ranges_folds() {
        assert!(server_folds(&Some(json!({ "state": "running", "features": ["definition", "foldingRange"] }))));
        assert!(!server_folds(&Some(json!({ "state": "running", "features": ["definition"] }))));
        assert!(!server_folds(&Some(json!({ "state": "starting", "features": ["foldingRange"] }))));
        assert!(!server_folds(&None));
    }

    /// The server's folds replace those found from brackets and indentation, for the text they were asked for: an
    /// answer for text since edited changes nothing, and a server that couldn't answer leaves brackets and
    /// indentation to find them.
    #[test]
    fn the_servers_folds_are_used_for_the_text_asked_about() {
        // (A region comment block brackets don't show, and a block brackets do)
        let text = "// region\nuse a;\nuse b;\n// endregion\nfn main() {\n    x();\n}\n";
        let mut e = editor(text);
        assert_eq!(e.fold_end(0), None, "brackets and indentation see no block at the region");
        assert_eq!(e.fold_end(4), Some(5), "to the line before its closing bracket");
        let asked = e.revision();
        take(&mut e, asked, Ok(json!([{ "start": 0, "end": 3 }, { "start": 4, "end": 6 }])));
        assert_eq!(e.fold_end(0), Some(3), "the server's region");
        assert_eq!(e.fold_end(4), Some(6));
        // Edited since it was asked: the answer is for other text
        let old = e.revision();
        e.set_text("fn main() {\n    x();\n}\n// region\nuse a;\n// endregion\n");
        take(&mut e, old, Ok(json!([{ "start": 0, "end": 4 }])));
        assert_eq!(e.fold_end(0), Some(1), "brackets still");
        // A server that couldn't answer: brackets and indentation
        let now = e.revision();
        take(&mut e, now, Ok(json!([{ "start": 3, "end": 5 }])));
        assert_eq!(e.fold_end(3), Some(5));
        take(&mut e, now, Err(String::from("The server stopped.")));
        assert_eq!(e.fold_end(3), None);
        assert_eq!(e.fold_end(0), Some(1));
    }

    /// Ranges are read as the services give them; anything else in the answer is left out.
    #[test]
    fn ranges_are_read_from_the_answer() {
        assert_eq!(ranges(&json!([{ "start": 1, "end": 4 }, { "start": "x" }, 3])), vec![FoldRange { start: 1, end: 4 }]);
        assert!(ranges(&json!(null)).is_empty());
    }
}
