//! Highlighting for the File Explorer's editor (`wc/code-editor.js`), with syntect and bat's syntaxes (two-face).
//!
//! The window opens a document with its text, then sends each edit as the lines it replaced, so a keystroke never
//! sends the whole file. It asks for the tokens of the lines in view. Parsing a line needs the state at the end of
//! the line before, so the state at every `EVERY`th line is kept, and an edit drops only the ones after it.
//! Tokens name one of a few classes (`CLASSES`), which the window colors from the theme, never colors themselves.
use crate::prelude::*;
use std::sync::LazyLock;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxDefinition, SyntaxSet};

/// How many lines apart the kept parse states are.
const EVERY: usize = 200;
/// Lines longer than this, such as minified code, are left plain: parsing them is slow, and nobody reads them.
const LONG_LINE: usize = 10_000;
/// The most lines one request returns.
const MOST_LINES: usize = 2_000;
/// The most documents each window or browser keeps, so one that never closes them can't fill memory.
const MOST_DOCS: usize = 32;
/// The most text one window or browser keeps here, over all its documents.
const MOST_BYTES: usize = 64 * 1024 * 1024;
/// The largest document: the largest file the explorer reads as text.
const DOC_BYTES: usize = TEXT_MAX_BYTES as usize;
/// The most lines in a document.
const DOC_LINES: usize = 1_000_000;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(syntaxes);

/// bat's syntaxes, plus our own PowerShell, which bat's set leaves out with the pure-Rust regex.
fn syntaxes() -> SyntaxSet {
    let mut builder = two_face::syntax::extra_newlines().into_builder();
    let powershell = include_str!("../../resources/syntaxes/PowerShell.sublime-syntax");
    match SyntaxDefinition::load_from_str(powershell, true, Some("PowerShell")) {
        Ok(syntax) => builder.add(syntax),
        Err(err) => eprintln!("PowerShell highlighting couldn't load: {err}"),
    }
    builder.build()
}
static DOCS: LazyLock<Mutex<Docs>> = LazyLock::new(|| Mutex::new(Docs::default()));

/// Who a document belongs to: one desktop window, or one browser using this computer through Remote Connections.
/// Each sees, replaces, closes and pushes out only its own documents.
pub(crate) fn window_owner(label: &str) -> String {
    format!("window:{label}")
}
pub(crate) fn browser_owner(key: &str) -> String {
    format!("browser:{key}")
}

type DocKey = (String, String);

/// A document behind its own lock, so parsing one never holds up another, and its size as last counted, for the
/// owner's limit.
struct Entry {
    doc: Arc<Mutex<Doc>>,
    bytes: usize,
}

#[derive(Default)]
struct Docs {
    open: HashMap<DocKey, Entry>,
    /// Documents, oldest use first.
    order: Vec<DocKey>,
}

impl Docs {
    /// Marks a document used now, when it is open.
    fn touch(&mut self, key: &DocKey) {
        if !self.open.contains_key(key) {
            return;
        }
        self.order.retain(|other| other != key);
        self.order.push(key.clone());
    }

    fn remove(&mut self, key: &DocKey) {
        self.open.remove(key);
        self.order.retain(|other| other != key);
    }

    /// Opens a document, then closes its owner's oldest ones until the owner is within its limits.
    fn insert(&mut self, key: DocKey, doc: Doc) {
        self.remove(&key);
        let bytes = doc.bytes;
        self.open.insert(
            key.clone(),
            Entry {
                doc: Arc::new(Mutex::new(doc)),
                bytes,
            },
        );
        self.order.push(key.clone());
        let owner = key.0.clone();
        loop {
            let mine: Vec<&DocKey> = self.order.iter().filter(|other| other.0 == owner).collect();
            let bytes: usize = mine
                .iter()
                .filter_map(|other| self.open.get(*other))
                .map(|entry| entry.bytes)
                .sum();
            if mine.len() <= MOST_DOCS && bytes <= MOST_BYTES {
                break;
            }
            let Some(oldest) = mine.into_iter().find(|other| **other != key).cloned() else {
                break;
            };
            self.remove(&oldest);
        }
    }
}

/// Refuses text larger than one document may be.
fn check_size(bytes: usize, lines: usize) -> Result<(), String> {
    if bytes > DOC_BYTES || lines > DOC_LINES {
        return Err(String::from(
            "Highlighting: The text is too large to highlight.",
        ));
    }
    Ok(())
}

struct Doc {
    lines: Vec<String>,
    /// The size of the text, kept as edits come, for the limits.
    bytes: usize,
    /// The parse state at the start of line `i * EVERY`.
    states: Vec<(ParseState, ScopeStack)>,
    /// Scopes already sorted into a class.
    classes: HashMap<Scope, &'static str>,
}

/// The classes a token can have, which `css/app.css` colors. Anything else is drawn as plain text.
#[cfg(test)]
const CLASSES: &[&str] = &[
    "comment", "string", "keyword", "number", "function", "type", "constant", "variable",
    "operator", "tag", "attr", "punct", "heading",
];

/// The class for one scope, from the start of its name. Particular names come before the general ones they start
/// with.
fn class_of(scope: &str) -> &'static str {
    const RULES: &[(&str, &str)] = &[
        ("comment", "comment"),
        ("string", "string"),
        ("constant.numeric", "number"),
        ("constant.character.escape", "string"),
        ("constant", "constant"),
        ("keyword.operator", "operator"),
        ("keyword", "keyword"),
        ("storage.type", "type"),
        ("storage", "keyword"),
        ("entity.name.function", "function"),
        ("support.function", "function"),
        ("variable.function", "function"),
        ("entity.name.tag", "tag"),
        ("entity.other.attribute-name", "attr"),
        ("entity.name", "type"),
        ("entity.other.inherited-class", "type"),
        ("support.type", "type"),
        ("support.class", "type"),
        ("variable.language", "constant"),
        ("variable", "variable"),
        ("markup.heading", "heading"),
        ("punctuation", "punct"),
    ];
    RULES
        .iter()
        .find(|(prefix, _)| scope == *prefix || scope.starts_with(&format!("{}.", prefix)))
        .map(|(_, class)| *class)
        .unwrap_or("")
}

/// The lines Go to Symbol reads from the highlighting, and the most symbols it gives.
const SYMBOL_LINES: usize = 50_000;
const MOST_SYMBOLS: usize = 2_000;

/// The kind of symbol a scope names, for scopes that name what is defined.
fn symbol_kind(scope: &str) -> Option<&'static str> {
    let rest = scope.strip_prefix("entity.name.")?;
    const KINDS: [(&str, &str); 12] = [
        ("function", "function"),
        ("method", "method"),
        ("class", "class"),
        ("struct", "struct"),
        ("enum", "enum"),
        ("trait", "interface"),
        ("interface", "interface"),
        ("type", "class"),
        ("impl", "class"),
        ("namespace", "namespace"),
        ("module", "module"),
        ("section", "string"),
    ];
    KINDS
        .iter()
        .find(|(prefix, _)| rest == *prefix || rest.starts_with(&format!("{}.", prefix)))
        .map(|(_, kind)| *kind)
}

impl Doc {
    fn new(syntax: &str, text: &str) -> Self {
        let syntax = SYNTAXES
            .find_syntax_by_name(syntax)
            .unwrap_or_else(|| SYNTAXES.find_syntax_plain_text());
        let lines = split_lines(text);
        Doc {
            bytes: lines.iter().map(|line| line.len() + 1).sum(),
            lines,
            states: vec![(ParseState::new(syntax), ScopeStack::new())],
            classes: HashMap::new(),
        }
    }

    fn class(&mut self, stack: &ScopeStack) -> &'static str {
        let mut top = "";
        for scope in stack.as_slice().iter().rev() {
            let class = *self
                .classes
                .entry(*scope)
                .or_insert_with(|| class_of(&scope.build_string()));
            // Everything in a comment is the comment. A string's punctuation is the string, while what it
            // interpolates, such as a variable, keeps its own class.
            if class == "comment" {
                return class;
            }
            if class == "string" {
                return if top.is_empty() || top == "punct" {
                    class
                } else {
                    top
                };
            }
            if top.is_empty() {
                top = class;
            }
        }
        top
    }

    /// Replaces lines `from..to` with `lines`, and forgets the parse states after the first changed line. Refuses an
    /// edit that would make the document larger than its limits, leaving it as it was.
    fn edit(&mut self, from: usize, to: usize, lines: Vec<String>) -> Result<(), String> {
        let from = from.min(self.lines.len());
        let to = to.clamp(from, self.lines.len());
        let lines: Vec<String> = lines
            .into_iter()
            .map(|line| line.trim_end_matches('\r').to_string())
            .collect();
        let removed: usize = self.lines[from..to].iter().map(|line| line.len() + 1).sum();
        let added: usize = lines.iter().map(|line| line.len() + 1).sum();
        let mut bytes = self.bytes.saturating_sub(removed) + added;
        check_size(bytes, self.lines.len() - (to - from) + lines.len())?;
        self.lines.splice(from..to, lines);
        if self.lines.is_empty() {
            // A document always has a line, which counts as one byte like any other line's end.
            self.lines.push(String::new());
            bytes = 1;
        }
        self.bytes = bytes;
        self.states.truncate(from / EVERY + 1);
        Ok(())
    }

    /// The tokens of lines `from..to`: each line's runs of `(length in UTF-16 code units, class)`.
    fn tokens(&mut self, from: usize, to: usize) -> Vec<Vec<(usize, &'static str)>> {
        let to = to.min(self.lines.len()).min(from + MOST_LINES);
        if from >= to {
            return Vec::new();
        }
        let start = (from / EVERY).min(self.states.len() - 1);
        let (mut state, mut stack) = self.states[start].clone();
        let mut result = Vec::with_capacity(to - from);
        for index in start * EVERY..to {
            if index % EVERY == 0 && index / EVERY == self.states.len() {
                self.states.push((state.clone(), stack.clone()));
            }
            let line = self.lines[index].clone();
            let runs = if line.len() > LONG_LINE {
                vec![(utf16_len(&line), "")]
            } else {
                self.parse(&line, &mut state, &mut stack)
            };
            if index >= from {
                result.push(runs);
            }
        }
        result
    }

    /// What the file defines, from its syntax's `entity.name.*` scopes, for Go to Symbol where no language server
    /// is: `{name, kind, line, ch, endLine, endCh, depth}` as services/lsp.rs gives them, at most 2,000.
    fn symbols(&self) -> Vec<Value> {
        let Some((first, _)) = self.states.first().cloned() else {
            return Vec::new();
        };
        let mut state = first;
        let mut stack = ScopeStack::new();
        let mut found = Vec::new();
        let mut kinds: HashMap<Scope, Option<&'static str>> = HashMap::new();
        let mut kind_of = |stack: &ScopeStack| {
            stack.as_slice().iter().rev().find_map(|scope| {
                *kinds
                    .entry(*scope)
                    .or_insert_with(|| symbol_kind(&scope.build_string()))
            })
        };
        for (index, line) in self.lines.iter().enumerate().take(SYMBOL_LINES) {
            if line.len() > LONG_LINE {
                continue;
            }
            let Ok(ops) = state.parse_line(&format!("{}\n", line), &SYNTAXES) else {
                continue;
            };
            let mut at = 0;
            let mut name: Option<(usize, usize, &'static str)> = None;
            let close = |name: &mut Option<(usize, usize, &'static str)>,
                         found: &mut Vec<Value>| {
                if let Some((start, end, kind)) = name.take() {
                    let text = line[start..end].trim();
                    if !text.is_empty() && found.len() < MOST_SYMBOLS {
                        let ch = utf16_len(&line[..start]) + utf16_len(&line[start..end])
                            - utf16_len(line[start..end].trim_start());
                        found.push(serde_json::json!({
                            "name": text, "kind": kind, "detail": "", "depth": 0,
                            "line": index, "ch": ch, "endLine": index, "endCh": ch + utf16_len(text),
                        }));
                    }
                }
            };
            for (position, op) in ops {
                let position = position.min(line.len());
                if position > at {
                    match kind_of(&stack) {
                        Some(kind) => match &mut name {
                            Some((_, end, _)) if *end == at => *end = position,
                            _ => {
                                close(&mut name, &mut found);
                                name = Some((at, position, kind));
                            }
                        },
                        None => close(&mut name, &mut found),
                    }
                    at = position;
                }
                let _ = stack.apply(&op);
            }
            close(&mut name, &mut found);
        }
        found
    }

    fn parse(
        &mut self,
        line: &str,
        state: &mut ParseState,
        stack: &mut ScopeStack,
    ) -> Vec<(usize, &'static str)> {
        let with_newline = format!("{}\n", line);
        let Ok(ops) = state.parse_line(&with_newline, &SYNTAXES) else {
            return vec![(utf16_len(line), "")];
        };
        let mut runs: Vec<(usize, &'static str)> = Vec::new();
        let push = |runs: &mut Vec<(usize, &'static str)>, text: &str, class: &'static str| {
            let length = utf16_len(text);
            if length == 0 {
                return;
            }
            match runs.last_mut() {
                Some(last) if last.1 == class => last.0 += length,
                _ => runs.push((length, class)),
            }
        };
        let mut at = 0;
        for (position, op) in ops {
            let position = position.min(line.len());
            if position > at {
                let class = self.class(stack);
                push(&mut runs, &line[at..position], class);
                at = position;
            }
            let _ = stack.apply(&op);
        }
        if at < line.len() {
            let class = self.class(stack);
            push(&mut runs, &line[at..], class);
        }
        runs
    }
}

fn split_lines(text: &str) -> Vec<String> {
    text.split('\n')
        .map(|line| line.trim_end_matches('\r').to_string())
        .collect()
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The syntax for a file, by its extension, then its whole name (Dockerfile, Makefile), then its first line
/// (`#!/usr/bin/env node`). The name of the syntax, or "Plain Text".
pub(crate) fn syntax_for(path: &str, text: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .unwrap_or("");
    let first_line = text.lines().next().unwrap_or("");
    [extension, name, &name.to_lowercase()]
        .iter()
        .filter(|candidate| !candidate.is_empty())
        .find_map(|candidate| SYNTAXES.find_syntax_by_extension(candidate))
        .or_else(|| SYNTAXES.find_syntax_by_first_line(first_line))
        .map(|syntax| syntax.name.clone())
        .unwrap_or_else(|| SYNTAXES.find_syntax_plain_text().name.clone())
}

fn with_docs<T>(work: impl FnOnce(&mut Docs) -> T) -> Result<T, String> {
    let mut docs = DOCS
        .lock()
        .map_err(|err| format!("Highlighting: {}", err))?;
    Ok(work(&mut docs))
}

const NOT_OPEN: &str = "Highlighting: The document isn't open.";

/// Runs `work` on `key`'s document under its own lock, off the async threads. The shared list is only held long
/// enough to find the document, mark it used, and note its size.
async fn with_doc<T: Send + 'static>(
    key: DocKey,
    work: impl FnOnce(&mut Doc) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    task::spawn_blocking(move || {
        let doc = with_docs(|docs| {
            docs.touch(&key);
            docs.open.get(&key).map(|entry| entry.doc.clone())
        })?
        .ok_or_else(|| String::from(NOT_OPEN))?;
        let (result, bytes) = {
            let mut doc = doc.lock().map_err(|err| format!("Highlighting: {}", err))?;
            let result = work(&mut doc);
            (result, doc.bytes)
        };
        with_docs(|docs| match docs.open.get_mut(&key) {
            // Still the same document, not one opened again under its id meanwhile.
            Some(entry) if Arc::ptr_eq(&entry.doc, &doc) => {
                if result.is_err() {
                    docs.remove(&key);
                } else {
                    entry.bytes = bytes;
                }
            }
            _ => {}
        })?;
        result
    })
    .await
    .map_err(|err| err.to_string())?
}

/// Opens `owner`'s document `doc_id`, replacing one of theirs with that id. Returns the name of the syntax chosen.
pub(crate) async fn open(
    owner: String,
    doc_id: String,
    path: String,
    text: String,
) -> Result<String, String> {
    check_size(
        text.len(),
        text.bytes().filter(|byte| *byte == b'\n').count() + 1,
    )?;
    task::spawn_blocking(move || {
        let syntax = syntax_for(&path, &text);
        let doc = Doc::new(&syntax, &text);
        with_docs(|docs| docs.insert((owner, doc_id), doc))?;
        Ok(syntax)
    })
    .await
    .map_err(|err| err.to_string())?
}

/// Replaces lines `from_line..to_line` of `owner`'s document with `lines`. An edit too large for it closes it, so
/// its text is drawn plain from then on rather than highlighted from text that no longer matches. The window sends
/// its edits one at a time, each once the last is done, so they arrive in the order they were made.
pub(crate) async fn edit(
    owner: String,
    doc_id: String,
    from_line: usize,
    to_line: usize,
    lines: Vec<String>,
) -> Result<(), String> {
    with_doc((owner, doc_id), move |doc| {
        doc.edit(from_line, to_line, lines)
    })
    .await
}

/// The tokens of lines `from..to` of `owner`'s document.
pub(crate) async fn lines(
    owner: String,
    doc_id: String,
    from: usize,
    to: usize,
) -> Result<Vec<Vec<(usize, &'static str)>>, String> {
    with_doc((owner, doc_id), move |doc| Ok(doc.tokens(from, to))).await
}

/// What `owner`'s document defines, from its highlighting.
pub(crate) async fn symbols(owner: String, doc_id: String) -> Result<Vec<Value>, String> {
    with_doc((owner, doc_id), move |doc| Ok(doc.symbols())).await
}

pub(crate) async fn close(owner: String, doc_id: String) -> Result<(), String> {
    task::spawn_blocking(move || with_docs(|docs| docs.remove(&(owner, doc_id))))
        .await
        .map_err(|err| err.to_string())?
}

/// Opens a document of this window's. Returns the name of the syntax chosen.
#[tauri::command]
pub(crate) async fn highlight_open(
    window: tauri::WebviewWindow,
    doc_id: String,
    path: String,
    text: String,
) -> Result<String, String> {
    open(window_owner(window.label()), doc_id, path, text).await
}

/// Replaces lines `fromLine..toLine` of one of this window's documents with `lines`.
#[tauri::command]
pub(crate) async fn highlight_edit(
    window: tauri::WebviewWindow,
    doc_id: String,
    from_line: usize,
    to_line: usize,
    lines: Vec<String>,
) -> Result<(), String> {
    edit(
        window_owner(window.label()),
        doc_id,
        from_line,
        to_line,
        lines,
    )
    .await
}

/// The tokens of lines `from..to` of one of this window's documents.
#[tauri::command]
pub(crate) async fn highlight_lines(
    window: tauri::WebviewWindow,
    doc_id: String,
    from: usize,
    to: usize,
) -> Result<Vec<Vec<(usize, &'static str)>>, String> {
    self::lines(window_owner(window.label()), doc_id, from, to).await
}

/// What one of this window's documents defines, for Go to Symbol where no language server is.
#[tauri::command]
pub(crate) async fn highlight_symbols(
    window: tauri::WebviewWindow,
    doc_id: String,
) -> Result<Vec<Value>, String> {
    symbols(window_owner(window.label()), doc_id).await
}

#[tauri::command]
pub(crate) async fn highlight_close(
    window: tauri::WebviewWindow,
    doc_id: String,
) -> Result<(), String> {
    close(window_owner(window.label()), doc_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(path: &str, text: &str) -> Vec<Vec<(usize, &'static str)>> {
        let mut doc = Doc::new(&syntax_for(path, text), text);
        let count = doc.lines.len();
        doc.tokens(0, count)
    }

    /// The text and class of each token of a line, without plain runs.
    fn classed(line: &str, runs: &[(usize, &'static str)]) -> Vec<(String, &'static str)> {
        let units: Vec<u16> = line.encode_utf16().collect();
        let mut at = 0;
        let mut result = Vec::new();
        for (length, class) in runs {
            let text = String::from_utf16(&units[at..at + length]).unwrap();
            at += length;
            if !class.is_empty() && !text.trim().is_empty() {
                result.push((text, *class));
            }
        }
        assert_eq!(at, units.len(), "the runs cover the line");
        result
    }

    #[test]
    fn syntaxes_are_found_by_extension_name_and_first_line() {
        assert_eq!(syntax_for("src/main.rs", ""), "Rust");
        assert_eq!(syntax_for("Build.ps1", ""), "PowerShell");
        assert_eq!(syntax_for("app.ts", ""), "TypeScript");
        assert_eq!(syntax_for("Cargo.toml", ""), "TOML");
        assert_eq!(syntax_for("Dockerfile", ""), "Dockerfile");
        assert_eq!(syntax_for("run", "#!/usr/bin/env python3\n"), "Python");
        assert_eq!(syntax_for("notes.unknown", "hello"), "Plain Text");
    }

    #[test]
    fn rust_and_javascript_get_their_classes() {
        let rust = "// note\nfn main() { let x = \"hi\"; 42 }";
        let lines: Vec<&str> = rust.split('\n').collect();
        let runs = tokens("main.rs", rust);
        assert_eq!(
            classed(lines[0], &runs[0]),
            vec![("// note".to_string(), "comment")]
        );
        let second = classed(lines[1], &runs[1]);
        assert!(
            second.contains(&("fn".into(), "keyword")) || second.contains(&("fn".into(), "type")),
            "{second:?}"
        );
        assert!(second.contains(&("main".into(), "function")), "{second:?}");
        assert!(second.contains(&("\"hi\"".into(), "string")), "{second:?}");
        assert!(second.contains(&("42".into(), "number")), "{second:?}");

        let js = "const n = 'a'; // c";
        let line = classed(js, &tokens("x.js", js)[0]);
        assert!(
            line.contains(&("const".into(), "keyword")) || line.contains(&("const".into(), "type")),
            "{line:?}"
        );
        assert!(line.contains(&("'a'".into(), "string")), "{line:?}");
        assert!(line.contains(&("// c".into(), "comment")), "{line:?}");
    }

    #[test]
    fn lengths_count_utf16_units_as_the_window_does() {
        let text = "let s = \"héllo 😀\";";
        let runs = &tokens("x.rs", text)[0];
        assert_eq!(
            runs.iter().map(|run| run.0).sum::<usize>(),
            text.encode_utf16().count()
        );
    }

    #[test]
    fn powershell_gets_its_classes() {
        let script = "# note\nparam([string]$Name = 'x')\nWrite-Host \"Hi $Name `n$($env:HOME)\" -ForegroundColor Green\nif ($Name -eq 42) { exit 1 }";
        let lines: Vec<&str> = script.split('\n').collect();
        let runs = tokens("Build.ps1", script);
        assert_eq!(
            classed(lines[0], &runs[0]),
            vec![("# note".to_string(), "comment")]
        );
        let param = classed(lines[1], &runs[1]);
        for expected in [
            ("param", "keyword"),
            ("string", "type"),
            ("$Name", "variable"),
            ("'x'", "string"),
        ] {
            assert!(
                param.contains(&(expected.0.into(), expected.1)),
                "{expected:?} in {param:?}"
            );
        }
        let write = classed(lines[2], &runs[2]);
        for expected in [("Write-Host", "function"), ("-ForegroundColor", "variable")] {
            assert!(
                write.contains(&(expected.0.into(), expected.1)),
                "{expected:?} in {write:?}"
            );
        }
        // Variables inside a double-quoted string are drawn as variables.
        assert!(write.contains(&("$Name".into(), "variable")), "{write:?}");
        let condition = classed(lines[3], &runs[3]);
        for expected in [
            ("if", "keyword"),
            ("-eq", "operator"),
            ("42", "number"),
            ("exit", "keyword"),
        ] {
            assert!(
                condition.contains(&(expected.0.into(), expected.1)),
                "{expected:?} in {condition:?}"
            );
        }
    }

    #[test]
    fn every_class_is_one_the_window_colors() {
        for scope in [
            "comment.line",
            "string.quoted",
            "constant.numeric.integer",
            "keyword.control",
            "storage.type",
            "entity.name.function",
            "entity.name.tag",
            "entity.other.attribute-name",
            "variable.parameter",
            "markup.heading.1",
            "punctuation.separator",
            "constant.language",
            "keyword.operator",
            "support.type",
        ] {
            assert!(CLASSES.contains(&class_of(scope)), "{scope}");
        }
    }

    #[test]
    fn symbols_are_what_the_file_defines() {
        let doc = Doc::new(
            &syntax_for("main.rs", ""),
            "struct Cart {}\nimpl Cart {\n    fn total(&self) {}\n}\nfn main() { total(); }",
        );
        let found: Vec<(String, String, u64, u64)> = doc
            .symbols()
            .iter()
            .map(|item| {
                (
                    item["name"].as_str().unwrap().into(),
                    item["kind"].as_str().unwrap().into(),
                    item["line"].as_u64().unwrap(),
                    item["ch"].as_u64().unwrap(),
                )
            })
            .collect();
        assert!(
            found.contains(&("Cart".into(), "struct".into(), 0, 7)),
            "{:?}",
            found
        );
        assert!(
            found.contains(&("total".into(), "function".into(), 2, 7)),
            "{:?}",
            found
        );
        assert!(
            found.contains(&("main".into(), "function".into(), 4, 3)),
            "{:?}",
            found
        );
        // A call isn't a definition.
        assert_eq!(found.iter().filter(|item| item.0 == "total").count(), 1);
    }

    #[test]
    fn unknown_files_are_plain() {
        let runs = tokens("notes.unknown", "just words");
        assert_eq!(runs, vec![vec![(10, "")]]);
    }

    #[test]
    fn edits_give_the_same_tokens_as_the_text_read_fresh() {
        // Long enough to pass several kept states, with a comment opened before them that an edit closes.
        let mut text: Vec<String> = (0..700)
            .map(|i| format!("let v{i} = {i}; // line"))
            .collect();
        text[0] = "/* open".into();
        let mut doc = Doc::new("Rust", &text.join("\n"));
        let _ = doc.tokens(0, 700);
        assert!(doc.states.len() > 3);
        // Close the comment on the first line, then change lines near the end.
        doc.edit(0, 1, vec!["/* closed */".into()]).unwrap();
        text[0] = "/* closed */".into();
        doc.edit(
            650,
            652,
            vec!["fn added() {}".into(), "".into(), "let s = \"x\";".into()],
        )
        .unwrap();
        text.splice(
            650..652,
            [
                "fn added() {}".to_string(),
                "".into(),
                "let s = \"x\";".into(),
            ],
        );
        let fresh = tokens("x.rs", &text.join("\n"));
        assert_eq!(doc.tokens(0, text.len()), fresh);
        // A range in the middle matches too.
        assert_eq!(doc.tokens(300, 310), fresh[300..310].to_vec());
    }

    #[tokio::test]
    async fn each_window_and_browser_sees_only_its_own_documents() {
        let (desk, phone) = (window_owner("test-own-a"), browser_owner("test-own-b"));
        open(
            desk.clone(),
            "doc".into(),
            "a.rs".into(),
            "fn a() {}".into(),
        )
        .await
        .unwrap();
        // Another owner using the same id opens its own document, and can't change or close the first.
        open(phone.clone(), "doc".into(), "b.txt".into(), "plain".into())
            .await
            .unwrap();
        edit(phone.clone(), "doc".into(), 0, 1, vec!["changed".into()])
            .await
            .unwrap();
        close(phone.clone(), "doc".into()).await.unwrap();
        assert!(lines(phone.clone(), "doc".into(), 0, 1).await.is_err());
        let mine = lines(desk.clone(), "doc".into(), 0, 1).await.unwrap();
        assert_eq!(
            mine[0].iter().map(|run| run.0).sum::<usize>(),
            "fn a() {}".len()
        );
        // Opening many documents only pushes out the opener's own.
        for at in 0..MOST_DOCS + 5 {
            open(
                phone.clone(),
                format!("flood{at}"),
                "x.txt".into(),
                "x".into(),
            )
            .await
            .unwrap();
        }
        assert!(lines(desk.clone(), "doc".into(), 0, 1).await.is_ok());
        assert!(lines(phone.clone(), "flood0".into(), 0, 1).await.is_err());
        assert!(
            lines(phone.clone(), format!("flood{}", MOST_DOCS + 4), 0, 1)
                .await
                .is_ok()
        );
        // Asking about a document that isn't open doesn't count it as open.
        let _ = lines(phone.clone(), "never".into(), 0, 1).await;
        assert!(
            with_docs(|docs| docs.order.iter().all(|key| docs.open.contains_key(key))).unwrap()
        );
        for at in 0..MOST_DOCS + 5 {
            close(phone.clone(), format!("flood{at}")).await.unwrap();
        }
        close(desk, "doc".into()).await.unwrap();
    }

    #[test]
    fn emptying_a_document_and_writing_again_counts_its_size() {
        let mut doc = Doc::new("Plain Text", "a");
        doc.edit(0, 1, vec![]).unwrap();
        assert_eq!((doc.lines.clone(), doc.bytes), (vec![String::new()], 1));
        doc.edit(0, 1, vec!["x".into()]).unwrap();
        assert_eq!(doc.bytes, 2);
    }

    // The lock is held across the wait on purpose: it stands for a long parse, which must not hold up the other
    // document.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn one_document_parsing_never_holds_up_another() {
        let owner = window_owner("test-locks");
        open(
            owner.clone(),
            "busy".into(),
            "a.rs".into(),
            "fn a() {}".into(),
        )
        .await
        .unwrap();
        open(
            owner.clone(),
            "free".into(),
            "b.rs".into(),
            "fn b() {}".into(),
        )
        .await
        .unwrap();
        // Hold the first document's own lock, as a long parse would.
        let busy = with_docs(|docs| {
            docs.open
                .get(&(owner.clone(), "busy".to_string()))
                .unwrap()
                .doc
                .clone()
        })
        .unwrap();
        let held = busy.lock().unwrap();
        let free = tokio::time::timeout(
            Duration::from_secs(10),
            lines(owner.clone(), "free".into(), 0, 1),
        )
        .await;
        drop(held);
        assert!(free.expect("the other document waited").is_ok());
        close(owner.clone(), "busy".into()).await.unwrap();
        close(owner, "free".into()).await.unwrap();
    }

    #[tokio::test]
    async fn documents_too_large_are_refused_on_open_and_edit() {
        let owner = window_owner("test-size");
        let big = "x".repeat(DOC_BYTES + 1);
        assert!(
            open(owner.clone(), "big".into(), "a.txt".into(), big.clone())
                .await
                .is_err()
        );
        open(owner.clone(), "small".into(), "a.txt".into(), "x".into())
            .await
            .unwrap();
        assert!(
            edit(owner.clone(), "small".into(), 0, 1, vec![big])
                .await
                .is_err()
        );
        // Refused, it is closed, so it is drawn plain rather than from text that no longer matches.
        assert!(lines(owner, "small".into(), 0, 1).await.is_err());
    }

    #[test]
    fn very_long_lines_are_left_plain() {
        let long = format!("let x = \"{}\";", "a".repeat(LONG_LINE + 1));
        let runs = tokens("x.rs", &long);
        assert_eq!(runs, vec![vec![(long.len(), "")]]);
    }
}
