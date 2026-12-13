//! Files' editor tools, as the web Files had them (a child of `files.rs`, so it reaches `Files`' private parts):
//!
//! - **Find and replace** (Ctrl+F, Ctrl+H): a bar over the editor with Match Case, Whole Word and Pattern (a regular
//!   expression), the match chosen of how many, Previous and Next (Shift+Enter, Enter, F3), Replace and Replace All.
//! - **Go to line** (Ctrl+G): `line` or `line:column`.
//! - **Go to symbol** (Ctrl+Shift+O): what the file defines, from its language server, else read from its text
//!   (functions, types, headings), filtered as typed.
//! - **Rename Symbol** (F2) and **Format Document** (Shift+Alt+F) through the language server.
//! - **The editor's right-click menu**: Cut, Copy, Paste, Select All, and the above.

use super::{Files, Incoming};
use fabric_ui::widgets::code_editor::{Change, CodeEditor, Pos, Selection as Caret};
use fabric_ui::{Key, Modifiers, Ui};
use regex::Regex;
use serde_json::{Value, json};

/// The matches found (start and end), or why not.
type Found = Result<Vec<(Pos, Pos)>, String>;
/// A search's regular expression (or why it isn't one), and what it was made for: query, case, whole word, pattern.
type Compiled = (String, bool, bool, bool, Result<Regex, String>);

/// The most matches found.
const MOST_MATCHES: usize = 10_000;
/// The most symbols listed.
const MOST_SYMBOLS: usize = 2_000;

/// What the bar over the editor shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Bar {
    #[default]
    None,
    Find,
    Replace,
    Line,
    Symbols,
}

/// The editor tools' state.
#[derive(Default)]
pub struct Find {
    pub bar: Bar,
    pub query: String,
    pub replacement: String,
    pub case: bool,
    pub word: bool,
    pub pattern: bool,
    pub line: String,
    pub symbol_filter: String,
    /// The matches found, for what (query, options, the text's revision), and the one chosen.
    found: Option<(u64, Found)>,
    /// The search's regular expression, for what (query, case, whole word, pattern): made again only when one changes.
    compiled: Option<Compiled>,
    pub current: usize,
    /// The bar's field, to focus when it opens and to take Enter and Escape while focused.
    field: Option<fabric_ui::Id>,
    focus_field: bool,
    /// The editor's widget, to give focus back to.
    pub editor_id: Option<fabric_ui::Id>,
    /// The file's symbols (its path, then name, kind, line, column and depth, or why not).
    pub symbols: Option<(String, Result<Vec<Symbol>, String>)>,
}

/// A symbol the file defines.
#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub kind: String,
    pub line: usize,
    pub ch: usize,
    pub depth: usize,
}

/// What a right-click menu item asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuAsk {
    Cut,
    Copy,
    Paste,
    SelectAll,
    Find,
    Replace,
    Line,
    Symbols,
    Definition,
    References,
    Rename,
    Format,
}

/// The matches of `query` in `lines`: plain text (any case unless `case`), as whole words with `word`, or a regular
/// expression with `pattern`; at most `MOST_MATCHES`. A pattern that isn't one says why.
#[cfg(test)]
pub fn matches(lines: &[String], query: &str, case: bool, word: bool, pattern: bool) -> Result<Vec<(Pos, Pos)>, String> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    matches_of(&searcher(query, case, word, pattern)?, lines)
}

/// The matches of `re` in `lines`, as `matches`.
fn matches_of(re: &Regex, lines: &[String]) -> Result<Vec<(Pos, Pos)>, String> {
    #[cfg(test)]
    TEXT_READ.with(|n| n.set(n.get() + 1));
    let mut out = Vec::new();
    for (line, text) in lines.iter().enumerate() {
        for m in re.find_iter(text) {
            if m.start() == m.end() {
                continue;
            }
            out.push((Pos { line, ch: m.start() }, Pos { line, ch: m.end() }));
            if out.len() >= MOST_MATCHES {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

/// The regular expression a search is.
fn searcher(query: &str, case: bool, word: bool, pattern: bool) -> Result<Regex, String> {
    #[cfg(test)]
    SEARCHERS_MADE.with(|n| n.set(n.get() + 1));
    let body = if pattern { query.to_string() } else { regex::escape(query) };
    let body = if word { format!(r"\b(?:{body})\b") } else { body };
    let body = if case { body } else { format!("(?i){body}") };
    Regex::new(&body).map_err(|err| format!("Not a pattern: {}", err.to_string().lines().last().unwrap_or_default()))
}

/// A replacement for the match `found`: as typed, or with a pattern's `$1` and `${name}` filled from it.
#[cfg(test)]
pub fn replacement_for(found: &str, query: &str, replacement: &str, case: bool, word: bool, pattern: bool) -> String {
    if !pattern {
        return replacement.to_string();
    }
    replacement_with(searcher(query, case, word, pattern).as_ref(), found, replacement, pattern)
}

/// `replacement_for` with the search's regular expression made already.
fn replacement_with(re: Result<&Regex, &String>, found: &str, replacement: &str, pattern: bool) -> String {
    match re {
        Ok(re) if pattern => re.replace(found, replacement).into_owned(),
        _ => replacement.to_string(),
    }
}

#[cfg(test)]
thread_local! {
    /// Regular expressions made for searches, and times the whole text was read, on this thread (tests).
    static SEARCHERS_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static TEXT_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Find {
    /// The search's regular expression, made only when the query or an option changed since.
    fn searcher(&mut self) -> Result<Regex, String> {
        let wanted = (self.query.as_str(), self.case, self.word, self.pattern);
        match &self.compiled {
            Some((query, case, word, pattern, re)) if (query.as_str(), *case, *word, *pattern) == wanted => re.clone(),
            _ => {
                let re = searcher(&self.query, self.case, self.word, self.pattern);
                self.compiled = Some((self.query.clone(), self.case, self.word, self.pattern, re.clone()));
                re
            }
        }
    }
}

/// `line` or `line:column` (from 1) as a place in `editor`, kept inside its text.
pub fn line_place(editor: &CodeEditor, text: &str) -> Option<Pos> {
    let mut parts = text.trim().splitn(2, [':', ',']);
    let line: usize = parts.next()?.trim().parse().ok()?;
    let col: usize = parts.next().and_then(|c| c.trim().parse().ok()).unwrap_or(1);
    let line = line.clamp(1, editor.line_count().max(1)) - 1;
    let text = editor.line(line).unwrap_or_default();
    // (A column counts characters, as people do)
    let ch = text.char_indices().nth(col.saturating_sub(1)).map_or(text.len(), |(i, _)| i);
    Some(editor.clip(Pos { line, ch }))
}

/// What a file defines, read from its text when no language server says: functions, types and the like in most
/// languages, PowerShell's functions, and markdown's headings.
pub fn text_symbols(lines: &[String]) -> Vec<Symbol> {
    static CODE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"^(\s*)(?:(?:pub(?:\([^)]*\))?|export|public|private|protected|internal|static|async|abstract|sealed|partial|default|unsafe|const)\s+)*(fn|function|class|struct|enum|trait|impl|interface|def|module|namespace|type|record|mod)\s+([A-Za-z_$][\w$:<>-]*)").expect("a definition")
    });
    static HEADING: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"^(#{1,6})\s+(.+?)\s*#*\s*$").expect("a heading"));
    let mut out = Vec::new();
    let mut fenced = false;
    for (line, text) in lines.iter().enumerate() {
        if text.trim_start().starts_with("```") || text.trim_start().starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        if let Some(c) = HEADING.captures(text) {
            out.push(Symbol { name: c[2].to_string(), kind: format!("Heading {}", c[1].len()), line, ch: 0, depth: c[1].len() - 1 });
        } else if let Some(c) = CODE.captures(text) {
            let name = c.get(3).map_or("", |m| m.as_str());
            let ch = c.get(3).map_or(0, |m| m.start());
            out.push(Symbol { name: name.to_string(), kind: c[2].to_string(), line, ch, depth: c[1].len() / 4 });
        }
        if out.len() >= MOST_SYMBOLS {
            break;
        }
    }
    out
}

/// The word (letters, digits and `_`) around byte `ch` of `line`, never cutting a character in two.
fn word_at(line: &str, ch: usize) -> &str {
    let ch = (0..=ch.min(line.len())).rev().find(|&at| line.is_char_boundary(at)).unwrap_or(0);
    let in_word = |c: char| c.is_alphanumeric() || c == '_';
    let start = line[..ch].char_indices().rev().find(|(_, c)| !in_word(*c)).map_or(0, |(i, c)| i + c.len_utf8());
    let end = line[ch..].find(|c: char| !in_word(c)).map_or(line.len(), |i| ch + i);
    &line[start..end]
}

/// What the matches found are for: the search, and the text by its revision (never the text read again each frame
/// the bar is open).
fn text_key(editor: &CodeEditor, query: &str, opts: (bool, bool, bool)) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (query, opts, editor.revision()).hash(&mut h);
    h.finish()
}

impl Files {
    /// The editor tools' shortcuts, with a text file open, by the keymap (`keys.rs`): Find, Replace, Go to Line, Go to
    /// Symbol, Find Next and Previous, Rename Symbol, Format Document.
    pub(super) fn find_shortcuts(&mut self, ui: &mut Ui) {
        let Some(at) = self.active.filter(|at| self.tabs.get(*at).is_some_and(|tab| tab.editor.is_some())) else { return };
        if ui.action("files.find") {
            self.open_bar(Bar::Find, at);
        }
        if ui.action("files.replace") {
            self.open_bar(Bar::Replace, at);
        }
        if ui.action("files.goToLine") {
            self.open_bar(Bar::Line, at);
        }
        if ui.action("files.goToSymbol") {
            self.open_bar(Bar::Symbols, at);
        }
        if ui.action("files.findNext") {
            self.find_step(at, true);
        }
        if ui.action("files.findPrevious") {
            self.find_step(at, false);
        }
        // (F2 in the tree renames the file, so here only with the editor focused)
        if self.find.editor_id.is_some_and(|id| ui.ctx().has_focus(id)) && ui.action("files.renameSymbol") {
            self.start_rename(at);
        }
        if ui.action("files.format") {
            self.format(at);
        }
    }

    /// Opens the bar `bar`: Find and Replace start on the selection's text (one line of it).
    pub(super) fn open_bar(&mut self, bar: Bar, at: usize) {
        if matches!(bar, Bar::Find | Bar::Replace)
            && let Some(editor) = self.tabs.get(at).and_then(|t| t.editor.as_ref())
        {
            let chosen = editor.primary_selection();
            let text = editor.text_between(chosen.anchor, chosen.head);
            if !text.is_empty() && !text.contains('\n') {
                self.find.query = text;
            }
        }
        if bar == Bar::Symbols {
            self.find.symbol_filter.clear();
            self.ask_symbols(at);
        }
        if bar == Bar::Line {
            self.find.line.clear();
        }
        self.find.bar = bar;
        self.find.focus_field = true;
        self.find.found = None;
    }

    fn close_bar(&mut self, ui: &mut Ui) {
        self.find.bar = Bar::None;
        if let Some(id) = self.find.editor_id {
            ui.ctx().request_focus(id);
        }
    }

    /// The matches in tab `at`'s editor, found again when the text, search or options changed.
    fn found(&mut self, at: usize) -> Result<Vec<(Pos, Pos)>, String> {
        let Some(editor) = self.tabs.get(at).and_then(|t| t.editor.as_ref()) else { return Ok(Vec::new()) };
        let f = &self.find;
        let key = text_key(editor, &f.query, (f.case, f.word, f.pattern));
        if let Some((k, found)) = &self.find.found
            && *k == key
        {
            return found.clone();
        }
        let found = if f.query.is_empty() {
            Ok(Vec::new())
        } else {
            match self.find.searcher() {
                Ok(re) => matches_of(&re, editor.lines()),
                Err(err) => Err(err),
            }
        };
        // The one at or after the caret is chosen
        let caret = editor.primary_selection().head;
        self.find.current = found.as_ref().ok().and_then(|m| m.iter().position(|(from, _)| (from.line, from.ch) >= (caret.line, caret.ch))).unwrap_or(0);
        self.find.found = Some((key, found.clone()));
        found
    }

    /// Chooses the next match (or the one before), round from the end, and selects it in the editor.
    pub(super) fn find_step(&mut self, at: usize, forward: bool) {
        let Ok(found) = self.found(at) else { return };
        if found.is_empty() {
            return;
        }
        let Some(editor) = self.tabs.get(at).and_then(|t| t.editor.as_ref()) else { return };
        let chosen = editor.primary_selection();
        let on_current = found.get(self.find.current).is_some_and(|(a, b)| (chosen.anchor, chosen.head) == (*a, *b) || (chosen.anchor, chosen.head) == (*b, *a));
        let n = found.len();
        self.find.current = if !on_current {
            self.find.current.min(n - 1)
        } else if forward {
            (self.find.current + 1) % n
        } else {
            (self.find.current + n - 1) % n
        };
        self.select_match(at, &found);
    }

    fn select_match(&mut self, at: usize, found: &[(Pos, Pos)]) {
        let Some((from, to)) = found.get(self.find.current).copied() else { return };
        if let Some(editor) = self.tabs.get_mut(at).and_then(|t| t.editor.as_mut()) {
            editor.set_selections(vec![Caret::range(from, to)], None, true);
        }
    }

    /// Replaces the chosen match (choosing it first when it isn't), then chooses the next.
    fn replace_one(&mut self, at: usize) {
        let Ok(found) = self.found(at) else { return };
        let Some((from, to)) = found.get(self.find.current).copied() else { return };
        let Some(editor) = self.tabs.get_mut(at).and_then(|t| t.editor.as_mut()) else { return };
        let chosen = editor.primary_selection();
        if (chosen.anchor.min(chosen.head), chosen.anchor.max(chosen.head)) != (from, to) {
            self.select_match(at, &found);
            return;
        }
        let re = self.find.searcher();
        let text = replacement_with(re.as_ref(), &editor.text_between(from, to), &self.find.replacement, self.find.pattern);
        let end = editor.pos_of_offset(editor.offset_of(from) + text.len());
        editor.apply_edit(vec![Change::new(from, to, text)], vec![Caret::caret(end)], 0.0);
        self.after_edit(at);
        // (The next after where the replaced one was)
        self.find_step(at, true);
    }

    /// Replaces every match, as one step for undo. How many.
    fn replace_all(&mut self, at: usize) -> usize {
        let Ok(found) = self.found(at) else { return 0 };
        let re = self.find.searcher();
        let Some(editor) = self.tabs.get_mut(at).and_then(|t| t.editor.as_mut()) else { return 0 };
        let (replacement, pattern) = (&self.find.replacement, self.find.pattern);
        let mut changes: Vec<Change> = found.iter().map(|(from, to)| Change::new(*from, *to, replacement_with(re.as_ref(), &editor.text_between(*from, *to), replacement, pattern))).collect();
        changes.sort_by_key(|c| std::cmp::Reverse((c.from.line, c.from.ch)));
        let count = changes.len();
        editor.apply_edit(changes, Vec::new(), 0.0);
        self.after_edit(at);
        count
    }

    /// After an edit made here: the tab's changes marked, and the matches found again.
    fn after_edit(&mut self, at: usize) {
        if let Some(tab) = self.tabs.get_mut(at)
            && let Some(editor) = tab.editor.as_ref()
        {
            tab.dirty = editor.text() != tab.saved;
        }
        self.find.found = None;
    }

    /// Goes to the line (and column) typed.
    fn go_to_line(&mut self, at: usize) -> bool {
        let Some(editor) = self.tabs.get_mut(at).and_then(|t| t.editor.as_mut()) else { return false };
        let Some(place) = line_place(editor, &self.find.line) else { return false };
        editor.set_selections(vec![Caret::caret(place)], None, true);
        true
    }

    /// Asks the language server for the file's symbols, else reads them from its text.
    fn ask_symbols(&mut self, at: usize) {
        let Some(tab) = self.tabs.get(at) else { return };
        let path = tab.path.clone();
        let has = tab.lsp.as_ref().is_some_and(|s| s["state"] == "running" && s["features"].as_array().is_some_and(|f| f.iter().any(|f| f == "documentSymbol")));
        if has {
            self.find.symbols = Some((path.clone(), Ok(Vec::new())));
            self.call("lsp_request", json!({ "path": path.clone(), "kind": "documentSymbol", "line": 0, "ch": 0, "extra": null }), move |result| Incoming::Symbols { path, result });
        } else if let Some(editor) = tab.editor.as_ref() {
            self.find.symbols = Some((path, Ok(text_symbols(editor.lines()))));
        }
    }

    /// The language server's symbols answered, or why not (then read from the text).
    pub(super) fn take_symbols(&mut self, path: String, result: Result<Value, String>) {
        let symbols = match result {
            Ok(list) => list
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| Symbol {
                    name: s["name"].as_str().unwrap_or_default().to_string(),
                    kind: s["kind"].as_str().unwrap_or_default().to_string(),
                    line: s["line"].as_u64().unwrap_or(0) as usize,
                    ch: s["ch"].as_u64().unwrap_or(0) as usize,
                    depth: s["depth"].as_u64().unwrap_or(0) as usize,
                })
                .collect(),
            Err(_) => self.tabs.iter().find(|t| t.path == path).and_then(|t| t.editor.as_ref()).map(|e| text_symbols(e.lines())).unwrap_or_default(),
        };
        self.find.symbols = Some((path, Ok(symbols)));
    }

    /// F2: Rename Symbol, with the word at the caret to start from, when the language server renames.
    pub(super) fn start_rename(&mut self, at: usize) {
        let Some(tab) = self.tabs.get(at) else { return };
        let can = tab.lsp.as_ref().is_some_and(|s| s["state"] == "running" && s["features"].as_array().is_some_and(|f| f.iter().any(|f| f == "rename")));
        if !can {
            self.note = Some(String::from("Renaming a symbol needs the file's language server, with a language pack installed (Tools, Plugins, Languages)."));
            return;
        }
        let word = tab.editor.as_ref().map(|e| {
            let head = e.primary_selection().head;
            word_at(e.line(head.line).unwrap_or_default(), head.ch).to_string()
        });
        self.renaming = Some(word.unwrap_or_default());
    }

    /// Shift+Alt+F: the language server formats the file, as one step for undo.
    pub(super) fn format(&mut self, at: usize) {
        let Some(tab) = self.tabs.get(at) else { return };
        let can = tab.lsp.as_ref().is_some_and(|s| s["state"] == "running" && s["features"].as_array().is_some_and(|f| f.iter().any(|f| f == "formatting")));
        if !can {
            self.note = Some(String::from("Formatting needs the file's language server, with a language pack installed (Tools, Plugins, Languages)."));
            return;
        }
        let path = tab.path.clone();
        let Some(revision) = tab.editor.as_ref().map(CodeEditor::revision) else { return };
        let (tab_size, spaces) = tab.editor.as_ref().map_or((4, true), |e| {
            let unit = e.indent_unit();
            (if unit == "\t" { 4 } else { unit.len().max(1) }, unit != "\t")
        });
        self.call("lsp_request", json!({ "path": path.clone(), "kind": "formatting", "line": 0, "ch": 0, "extra": { "tabSize": tab_size, "insertSpaces": spaces } }), move |result| Incoming::Formatted { path, revision, result });
    }

    /// The formatting answered for the text at `revision`: its edits made, unless the text changed since (they'd land
    /// in the wrong places: 2026-12-10, they did).
    pub(super) fn take_formatted(&mut self, path: String, revision: u64, result: Result<Value, String>) {
        let now = self.tabs.iter().find(|t| t.path == path).and_then(|t| t.editor.as_ref()).map(CodeEditor::revision);
        if result.is_ok() && now != Some(revision) {
            let name = path.rsplit('/').next().unwrap_or(&path);
            self.note = Some(format!("{name} changed while it was being formatted, so it was left as it is. Format it again."));
            return;
        }
        match result {
            Ok(edits) if edits.as_array().is_some_and(|e| e.is_empty()) => self.note = Some(String::from("Already formatted.")),
            Ok(edits) => {
                self.apply_edits(&path, &edits);
            }
            Err(err) => self.note = Some(format!("The file couldn't be formatted: {err}")),
        }
    }

    /// The bar over the editor of tab `at`, when one is open.
    pub(super) fn find_bar_ui(&mut self, ui: &mut Ui, at: usize) {
        if self.find.bar == Bar::None || self.tabs.get(at).and_then(|t| t.editor.as_ref()).is_none() {
            return;
        }
        // Enter, Shift+Enter and Escape in the bar's field
        let in_field = self.find.field.is_some_and(|id| ui.ctx().has_focus(id));
        if in_field && ui.consume_plain_key(Key::Escape) {
            self.close_bar(ui);
            return;
        }
        let shift_enter = in_field && ui.ctx().consume_shortcut(Modifiers { shift: true, ..Modifiers::NONE }, Key::Enter);
        let enter = in_field && !shift_enter && ui.consume_plain_key(Key::Enter);
        match self.find.bar {
            Bar::Find | Bar::Replace => self.find_ui(ui, at, enter, shift_enter),
            Bar::Line => self.line_ui(ui, at, enter),
            Bar::Symbols => self.symbols_ui(ui, at, enter),
            Bar::None => {}
        }
    }

    fn field(&mut self, ui: &mut Ui, r: &fabric_ui::Response) {
        self.find.field = Some(r.id);
        if std::mem::take(&mut self.find.focus_field) {
            ui.ctx().request_focus(r.id);
        }
    }

    fn find_ui(&mut self, ui: &mut Ui, at: usize, enter: bool, shift_enter: bool) {
        if enter {
            self.find_step(at, true);
        }
        if shift_enter {
            self.find_step(at, false);
        }
        let found = self.found(at);
        let mut step = None;
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            let r = ui.text_edit(&mut self.find.query, "Find");
            self.field(ui, &r);
            ui.checkbox(&mut self.find.case, "Match Case");
            ui.checkbox(&mut self.find.word, "Whole Word");
            ui.checkbox(&mut self.find.pattern, "Pattern");
            match &found {
                Ok(m) if m.is_empty() && !self.find.query.is_empty() => ui.weak("No matches"),
                Ok(m) if !m.is_empty() => ui.weak(&format!("{} of {}", (self.find.current + 1).min(m.len()), m.len())),
                Ok(_) => ui.weak(""),
                Err(err) => ui.weak(err),
            };
            if ui.add_enabled(found.as_ref().is_ok_and(|m| !m.is_empty()), |ui| ui.button("Previous")).clicked() {
                step = Some(false);
            }
            if ui.add_enabled(found.as_ref().is_ok_and(|m| !m.is_empty()), |ui| ui.button("Next")).clicked() {
                step = Some(true);
            }
            if crate::icons::button_tip(ui, "xmark", 24.0, "Close find", "Close (Escape)").clicked() {
                close = true;
            }
        });
        if let Some(forward) = step {
            self.find_step(at, forward);
        }
        if self.find.bar == Bar::Replace {
            let mut one = false;
            let mut all = false;
            ui.horizontal_wrapped(|ui| {
                ui.text_edit(&mut self.find.replacement, "Replace with");
                let any = found.as_ref().is_ok_and(|m| !m.is_empty());
                one = ui.add_enabled(any, |ui| ui.button("Replace")).clicked();
                all = ui.add_enabled(any, |ui| ui.button("Replace All")).clicked();
            });
            if one {
                self.replace_one(at);
            }
            if all {
                let n = self.replace_all(at);
                self.note = Some(format!("Replaced {n} match{}.", if n == 1 { "" } else { "es" }));
            }
        }
        if close {
            self.close_bar(ui);
        }
    }

    fn line_ui(&mut self, ui: &mut Ui, at: usize, enter: bool) {
        let mut go = enter;
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            let r = ui.text_edit(&mut self.find.line, "Go to line, or line:column");
            self.field(ui, &r);
            go |= ui.button("Go").clicked();
            if crate::icons::button_tip(ui, "xmark", 24.0, "Close go to line", "Close (Escape)").clicked() {
                close = true;
            }
        });
        if go && self.go_to_line(at) {
            close = true;
        }
        if close {
            self.close_bar(ui);
        }
    }

    fn symbols_ui(&mut self, ui: &mut Ui, at: usize, enter: bool) {
        let path = self.tabs[at].path.clone();
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            let r = ui.text_edit(&mut self.find.symbol_filter, "Go to symbol");
            self.field(ui, &r);
            if crate::icons::button_tip(ui, "xmark", 24.0, "Close go to symbol", "Close (Escape)").clicked() {
                close = true;
            }
        });
        let filter = self.find.symbol_filter.trim().to_lowercase();
        let list: Vec<Symbol> = match &self.find.symbols {
            Some((p, Ok(list))) if *p == path => list.iter().filter(|s| filter.is_empty() || s.name.to_lowercase().contains(&filter)).cloned().collect(),
            _ => Vec::new(),
        };
        let mut chosen = None;
        if list.is_empty() {
            ui.weak("No symbols.");
        } else {
            ui.scroll_area(("symbols", &path), 260.0, |ui| {
                for (i, s) in list.iter().enumerate() {
                    let label = format!("{}{}  {}", "  ".repeat(s.depth), s.name, s.kind);
                    if ui.push_id(("symbol", i), |ui| ui.selectable(false, &label)).clicked() {
                        chosen = Some(s.clone());
                    }
                }
            });
        }
        if enter && chosen.is_none() {
            chosen = list.first().cloned();
        }
        if let Some(s) = chosen {
            if let Some(editor) = self.tabs.get_mut(at).and_then(|t| t.editor.as_mut()) {
                let place = editor.pos_from_utf16(s.line, s.ch);
                editor.set_selections(vec![Caret::caret(place)], None, true);
            }
            close = true;
        }
        if close {
            self.close_bar(ui);
        }
    }

    /// The editor's right-click menu: what it asks for, done after the editor's frame.
    pub(super) fn editor_menu(ui: &mut Ui, lsp: &[&str]) -> Option<MenuAsk> {
        let mut asked = None;
        let mut item = |ui: &mut Ui, label: &str, ask: MenuAsk| {
            // (Each with its keys as they're bound now)
            let id = match ask {
                MenuAsk::Find => Some("files.find"),
                MenuAsk::Replace => Some("files.replace"),
                MenuAsk::Line => Some("files.goToLine"),
                MenuAsk::Symbols => Some("files.goToSymbol"),
                MenuAsk::Definition => Some("files.definition"),
                MenuAsk::References => Some("files.references"),
                MenuAsk::Rename => Some("files.renameSymbol"),
                MenuAsk::Format => Some("files.format"),
                MenuAsk::SelectAll => Some("editor.selectAll"),
                _ => None,
            };
            let keys = id.and_then(|id| ui.ctx().keymap.label(id));
            let r = match keys {
                Some(keys) => ui.menu_item_shortcut(label, &keys),
                None => ui.menu_item(label),
            };
            if r.clicked() {
                asked = Some(ask);
            }
        };
        item(ui, "Cut", MenuAsk::Cut);
        item(ui, "Copy", MenuAsk::Copy);
        item(ui, "Paste", MenuAsk::Paste);
        item(ui, "Select All", MenuAsk::SelectAll);
        ui.separator();
        item(ui, "Find", MenuAsk::Find);
        item(ui, "Replace", MenuAsk::Replace);
        item(ui, "Go to Line", MenuAsk::Line);
        item(ui, "Go to Symbol", MenuAsk::Symbols);
        if lsp.iter().any(|f| matches!(*f, "definition" | "references" | "rename" | "formatting")) {
            ui.separator();
        }
        if lsp.contains(&"definition") {
            item(ui, "Go to Definition", MenuAsk::Definition);
        }
        if lsp.contains(&"references") {
            item(ui, "Find References", MenuAsk::References);
        }
        if lsp.contains(&"rename") {
            item(ui, "Rename Symbol", MenuAsk::Rename);
        }
        if lsp.contains(&"formatting") {
            item(ui, "Format Document", MenuAsk::Format);
        }
        asked
    }

    /// Does what the right-click menu asked, in tab `at`.
    pub(super) fn menu_asked(&mut self, ui: &mut Ui, at: usize, ask: MenuAsk) {
        match ask {
            MenuAsk::Cut | MenuAsk::Copy | MenuAsk::SelectAll => {
                let Some(editor) = self.tabs.get_mut(at).and_then(|t| t.editor.as_mut()) else { return };
                match ask {
                    MenuAsk::Cut => {
                        let text = editor.cut(0.0);
                        ui.copy_text(text);
                        self.after_edit(at);
                    }
                    MenuAsk::Copy => {
                        let text = editor.copy();
                        ui.copy_text(text);
                    }
                    _ => editor.select_all(),
                }
            }
            MenuAsk::Paste => {
                let path = self.tabs[at].path.clone();
                self.call("read_clipboard_text", json!({}), move |result| Incoming::Paste { path, result });
            }
            MenuAsk::Find => self.open_bar(Bar::Find, at),
            MenuAsk::Replace => self.open_bar(Bar::Replace, at),
            MenuAsk::Line => self.open_bar(Bar::Line, at),
            MenuAsk::Symbols => self.open_bar(Bar::Symbols, at),
            MenuAsk::Definition => self.ask_where("definition"),
            MenuAsk::References => self.ask_where("references"),
            MenuAsk::Rename => self.start_rename(at),
            MenuAsk::Format => self.format(at),
        }
        if let Some(id) = self.find.editor_id.filter(|_| matches!(ask, MenuAsk::Cut | MenuAsk::Copy | MenuAsk::SelectAll)) {
            ui.ctx().request_focus(id);
        }
    }

    /// The clipboard's text read for Paste: put in at the carets of the file it was asked in.
    pub(super) fn take_paste(&mut self, path: String, result: Result<Value, String>) {
        let Ok(Value::String(text)) = result else { return };
        let Some(at) = self.tabs.iter().position(|t| t.path == path) else { return };
        if let Some(editor) = self.tabs[at].editor.as_mut() {
            editor.paste(&text, 0.0);
        }
        self.after_edit(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(String::from).collect()
    }

    #[test]
    fn the_word_to_rename_is_read_around_the_caret_in_any_script() {
        assert_eq!(word_at("let total_sum = 1;", 7), "total_sum");
        assert_eq!(word_at("x→foo", "x→foo".len()), "foo", "after a character of more than one byte");
        assert_eq!(word_at("a→b", 2), "a", "a place inside a character goes back to its start");
        assert_eq!(word_at("größe + 1", 3), "größe");
        assert_eq!(word_at("", 0), "");
    }

    #[test]
    fn matches_are_found_by_case_whole_word_and_pattern() {
        let text = lines("let Foo = foo + food;\nfoo()");
        assert_eq!(matches(&text, "foo", false, false, false).unwrap().len(), 4, "any case, inside words too");
        assert_eq!(matches(&text, "foo", true, false, false).unwrap().len(), 3);
        assert_eq!(matches(&text, "foo", false, true, false).unwrap().len(), 3, "whole words");
        assert_eq!(matches(&text, r"fo+d", false, false, true).unwrap(), vec![(Pos { line: 0, ch: 16 }, Pos { line: 0, ch: 20 })]);
        assert!(matches(&text, "(", false, false, false).unwrap().len() == 1, "plain text is never a pattern");
        assert!(matches(&text, "(", false, false, true).is_err(), "a pattern that isn't one says so");
        assert!(matches(&text, "", false, false, false).unwrap().is_empty());
    }

    /// While the bar is open, each frame asks for the matches: the whole text was hashed every frame to know whether
    /// they were still its own, and Replace All made the pattern again for every match.
    #[test]
    fn the_find_bar_reads_the_text_and_makes_its_pattern_only_when_they_change() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut files = Files::new(app, std::sync::Arc::new(|| {}));
        files.open_tab_for_test("a.rs", "foo food\nfoo");
        files.find.query = String::from("f(o+)");
        files.find.pattern = true;
        files.find.replacement = String::from("b$1");
        let counts = || (TEXT_READ.with(|n| n.get()), SEARCHERS_MADE.with(|n| n.get()));
        let before = counts();
        for _ in 0..10 {
            assert_eq!(files.found(0).unwrap().len(), 3);
        }
        assert_eq!(counts(), (before.0 + 1, before.1 + 1), "read and made once for ten frames");
        assert_eq!(files.replace_all(0), 3);
        assert_eq!(files.tabs[0].editor.as_ref().unwrap().text(), "boo bood\nboo");
        assert_eq!(counts().1, before.1 + 1, "the pattern made once for every replacement");
        assert!(files.found(0).unwrap().is_empty(), "the text changed: read again");
        assert_eq!(counts().0, before.0 + 2);
        files.find.query = String::from("b(o+)");
        assert_eq!(files.found(0).unwrap().len(), 3, "the query changed: made again");
        assert_eq!(counts(), (before.0 + 3, before.1 + 2));
    }

    #[test]
    fn a_patterns_replacement_fills_its_groups() {
        assert_eq!(replacement_for("food", r"(f)(o+)d", "$2$1", false, false, true), "oof");
        assert_eq!(replacement_for("food", "food", "$1", false, false, false), "$1", "plain text is replaced as typed");
    }

    #[test]
    fn a_line_and_column_go_to_their_place_inside_the_text() {
        let editor = CodeEditor::new("one\ntwo é\nthree");
        assert_eq!(line_place(&editor, "2"), Some(Pos { line: 1, ch: 0 }));
        assert_eq!(line_place(&editor, "2:5"), Some(Pos { line: 1, ch: 4 }));
        assert_eq!(line_place(&editor, "99"), Some(Pos { line: 2, ch: 0 }), "past the end: the last line");
        assert_eq!(line_place(&editor, "x"), None);
    }

    #[test]
    fn symbols_are_read_from_the_text_without_a_language_server() {
        let found = text_symbols(&lines("pub fn main() {}\nstruct Point;\n    async fn run() {}\nfunction Deploy-Site {\n# Guide\n```\n# not a heading\n```\n## Steps"));
        let names: Vec<(&str, &str, usize)> = found.iter().map(|s| (s.name.as_str(), s.kind.as_str(), s.line)).collect();
        assert_eq!(names, [("main", "fn", 0), ("Point", "struct", 1), ("run", "fn", 2), ("Deploy-Site", "function", 3), ("Guide", "Heading 1", 4), ("Steps", "Heading 2", 8)]);
        assert_eq!(found[2].depth, 1);
    }
}
