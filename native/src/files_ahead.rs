//! Highlighting ahead: the editor asks only for the lines in view, so the rest of each open file is highlighted behind
//! it, a piece at a time, the file shown first. The minimap has its colors for the whole file, and a file switched to
//! shows colored at once.

use super::{Files, Highlight, Tab};
use fabric_ui::widgets::CodeEditor;
use std::ops::Range;

/// The most lines highlighted ahead at once: lines in view asked for meanwhile wait for no more than these.
const PIECE: usize = 400;
/// The most lines of a file highlighted ahead; those after are when they come into view.
const MOST: usize = 50_000;

/// How far ahead a tab's text is highlighted.
#[derive(Clone, Debug, Default)]
pub(super) struct Ahead {
    /// The editor's revision the highlighter has the text of: not asked ahead while it has another.
    sent: Option<u64>,
    /// The first line that may have no highlighting.
    next: usize,
    /// Lines highlighted from the text before an edit, which are asked for again.
    stale: Vec<Range<usize>>,
}

impl Ahead {
    /// The highlighter was given the text at `revision`, whose highlighting may be new from line `first` on.
    pub(super) fn sent(&mut self, revision: u64, first: usize) {
        self.sent = Some(revision);
        self.next = self.next.min(first);
    }

    /// The highlighter was given the whole text afresh.
    pub(super) fn opened(&mut self, revision: u64) {
        *self = Ahead { sent: Some(revision), ..Ahead::default() };
    }

    /// Lines from `first` on may have lost their highlighting.
    pub(super) fn from(&mut self, first: usize) {
        self.next = self.next.min(first);
    }

    /// Lines highlighted from an older text than the highlighter has now: shown until they're asked for again.
    pub(super) fn older(&mut self, lines: Range<usize>) {
        self.stale.push(lines);
    }

    /// The next lines to ask for, if any.
    fn take(&mut self, editor: &CodeEditor) -> Option<Range<usize>> {
        if self.sent != Some(editor.revision()) {
            return None;
        }
        let count = editor.line_count().min(MOST);
        while let Some(lines) = self.stale.pop() {
            let lines = lines.start..lines.end.min(count);
            if !lines.is_empty() {
                // (A view is far fewer lines than a piece)
                return Some(lines.start..lines.end.min(lines.start + PIECE));
            }
        }
        while self.next < count && editor.tokens(self.next).is_some() {
            self.next += 1;
        }
        let from = self.next;
        let to = (from..count.min(from + PIECE)).find(|line| editor.tokens(*line).is_some()).unwrap_or(count.min(from + PIECE));
        (from < to).then_some(from..to)
    }

    /// The highlighter couldn't answer: nothing more is asked ahead until it's given the text again.
    fn give_up(&mut self) {
        self.sent = None;
    }
}

impl Files {
    /// Asks for the next piece of an open file without its highlighting, one at a time, the file shown first.
    pub(super) fn highlight_ahead(&mut self) {
        if self.ahead_asked {
            return;
        }
        let shown = self.active.filter(|at| *at < self.tabs.len());
        for at in shown.into_iter().chain((0..self.tabs.len()).filter(|at| Some(*at) != shown)) {
            let Tab { path, editor: Some(editor), ahead, .. } = &mut self.tabs[at] else { continue };
            let Some(lines) = ahead.take(editor) else { continue };
            self.ahead_asked = true;
            self.highlight.send(Highlight::Lines { path: path.clone(), from: lines.start, to: lines.end, revision: editor.revision(), ahead: true });
            return;
        }
    }

    /// Lines' highlighting came (None: the highlighter couldn't answer), asked for with the text at `revision`.
    pub(super) fn tokens_came(&mut self, path: &str, from: usize, revision: u64, ahead: bool, lines: Option<Vec<super::LineTokens>>) {
        if ahead {
            self.ahead_asked = false;
        }
        let Some(Tab { editor: Some(editor), ahead: state, .. }) = self.tab_mut(path) else { return };
        let current = editor.revision() == revision;
        let Some(lines) = lines.filter(|lines| !lines.is_empty()) else {
            if ahead && current {
                state.give_up();
            }
            return;
        };
        if !current {
            // (Lines ahead are asked for again; those in view show as they were meanwhile, rather than flash plain)
            if ahead {
                state.from(from);
                return;
            }
            state.older(from..from + lines.len());
        }
        for (offset, tokens) in lines.into_iter().enumerate() {
            editor.set_tokens(from + offset, tokens);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colored(editor: &mut CodeEditor, lines: Range<usize>) {
        for line in lines {
            editor.set_tokens(line, vec![(1, 1)]);
        }
    }

    /// The whole text is asked for in pieces, past the lines already highlighted.
    #[test]
    fn the_rest_of_a_text_is_asked_for_in_pieces() {
        let mut editor = CodeEditor::new(&vec!["a"; 1000].join("\n"));
        let mut ahead = Ahead::default();
        assert_eq!(ahead.take(&editor), None, "not before the highlighter has the text");
        ahead.opened(editor.revision());
        colored(&mut editor, 0..50);
        colored(&mut editor, 300..350);
        assert_eq!(ahead.take(&editor), Some(50..300));
        colored(&mut editor, 50..300);
        assert_eq!(ahead.take(&editor), Some(350..750));
        colored(&mut editor, 350..750);
        assert_eq!(ahead.take(&editor), Some(750..1000));
        colored(&mut editor, 750..1000);
        assert_eq!(ahead.take(&editor), None, "done");
    }

    /// After an edit nothing is asked until the highlighter has it, then from its first line; lines answered from the
    /// text before it are asked for again though they have highlighting.
    #[test]
    fn an_edit_is_highlighted_again_once_the_highlighter_has_it() {
        let mut editor = CodeEditor::new(&vec!["a"; 20].join("\n"));
        let mut ahead = Ahead::default();
        ahead.opened(editor.revision());
        colored(&mut editor, 0..20);
        assert_eq!(ahead.take(&editor), None);
        editor.set_text(&vec!["b"; 20].join("\n"));
        colored(&mut editor, 0..20);
        assert_eq!(ahead.take(&editor), None, "the highlighter has the text before");
        ahead.sent(editor.revision(), 0);
        ahead.older(3..6);
        assert_eq!(ahead.take(&editor), Some(3..6));
        assert_eq!(ahead.take(&editor), None);
        ahead.give_up();
        editor.clear_tokens();
        ahead.from(0);
        assert_eq!(ahead.take(&editor), None, "not asked again of a highlighter that can't answer");
    }
}
