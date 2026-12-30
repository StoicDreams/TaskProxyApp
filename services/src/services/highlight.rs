//! Highlighting for the File Explorer's editor (`native/src/files.rs`) and page code blocks, with Fabric Highlighter and
//! the syntaxes Fabric Syntax bundles (bat's, and our PowerShell, Proxy Terminal and Razor syntaxes), compiled into the app.
//!
//! The window opens a document with its text, then sends each edit as the lines it replaced, so a keystroke never
//! sends the whole file. It asks for the tokens of the lines in view. Highlighting a line needs where it stood at the
//! end of the line before, so a highlighter is kept every `EVERY` lines or so (at a line no `fail` can rewind past),
//! and an edit drops only the ones after it. Tokens name one of a few classes (Fabric Highlighter's `CLASSES`), which
//! the window colors from the theme, never colors themselves.
use crate::prelude::*;
use fabric_highlight::classes::Classifier;
use fabric_highlight::{HighlightedLine, Highlighter, SyntaxInfo, SyntaxSet};

/// How many lines apart the kept highlighters are, at least.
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
/// The most lines a `fail` rewinds, as Sublime Text's (and Fabric Highlighter's).
const MOST_REWOUND_LINES: usize = 128;

/// Every bundled syntax.
fn syntaxes() -> &'static SyntaxSet {
    fabric_syntax::all()
}
/// The documents open in one app, by owner and id: one of the app's states, so two apps (or two tests' apps) never
/// share them, nor an owner's name.
#[derive(Clone, Default)]
pub(crate) struct HighlightDocs(Arc<Mutex<Docs>>);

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
    syntax: &'static SyntaxInfo,
    /// Highlighters at the start of lines, the first at line 0, then each at least `EVERY` lines after the one
    /// before, at a line no later `fail` can rewind past.
    states: Vec<(usize, Highlighter)>,
    /// Scopes already sorted into a class.
    classes: Classifier,
}

/// The lines Go to Symbol reads from the highlighting, and the most symbols it gives.
const SYMBOL_LINES: usize = 50_000;
const MOST_SYMBOLS: usize = 2_000;

impl Doc {
    fn new(syntax: &str, text: &str) -> Self {
        let syntax = syntaxes().find_by_name(syntax).unwrap_or_else(|| syntaxes().plain_text());
        let lines = split_lines(text);
        Doc {
            bytes: lines.iter().map(|line| line.len() + 1).sum(),
            lines,
            syntax,
            states: vec![(0, Highlighter::new(syntax))],
            classes: Classifier::default(),
        }
    }

    /// Replaces lines `from..to` with `lines`, and forgets the highlighters after the first changed line. Refuses an
    /// edit that would make the document larger than its limits, leaving it as it was. The first line whose
    /// highlighting the edit may change: `from`, or a line before it a `fail` on the lines edited can redo (a
    /// Markdown heading's text, when the `===` under it is typed).
    fn edit(&mut self, from: usize, to: usize, lines: Vec<String>) -> Result<usize, String> {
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
        self.states.retain(|(line, _)| *line <= from);
        // (Where highlighting stands at the edit: the lines its branch points hold are those a fail can redo)
        let (start, mut highlighter) = self.states.last().cloned().unwrap_or_else(|| (0, Highlighter::new(self.syntax)));
        for index in start..from.min(self.lines.len()) {
            self.highlight(&mut highlighter, index);
        }
        Ok(from.saturating_sub(highlighter.held_lines()))
    }

    /// Highlights line `index` with `highlighter` (a line too long to highlight as an empty one). The lines whose
    /// highlighting is new, by number: this one, and any before it a `fail` redid.
    fn highlight(&self, highlighter: &mut Highlighter, index: usize) -> Vec<(usize, HighlightedLine)> {
        let line = &self.lines[index];
        let text = if line.len() > LONG_LINE { "" } else { line.as_str() };
        let done = highlighter.line(&format!("{}\n", text), syntaxes());
        let first = index + 1 - done.len();
        (first..).zip(done).collect()
    }

    /// The tokens of lines `from..to`: each line's runs of `(length in UTF-16 code units, class)`.
    fn tokens(&mut self, from: usize, to: usize) -> Vec<Vec<(usize, &'static str)>> {
        let to = to.min(self.lines.len()).min(from.saturating_add(MOST_LINES));
        if from >= to {
            return Vec::new();
        }
        let kept = self.states.iter().rposition(|(line, _)| *line <= from).unwrap_or(0);
        let (start, mut highlighter) = self.states[kept].clone();
        let mut result: Vec<Vec<(usize, &'static str)>> = vec![Vec::new(); to - from];
        // (Past `to` while a branch point is held: a `fail` in the lines after can still redo those asked for, so
        // they're highlighted until none is, or the most lines a fail rewinds)
        let mut index = start;
        while index < to || (!highlighter.settled() && index < self.lines.len() && index < to + MOST_REWOUND_LINES) {
            let last = self.states.last().map_or(0, |(line, _)| *line);
            if index >= last + EVERY && highlighter.settled() {
                self.states.push((index, highlighter.clone()));
            }
            for (number, done) in self.highlight(&mut highlighter, index) {
                if (from..to).contains(&number) {
                    result[number - from] = self.runs(number, &done);
                }
            }
            index += 1;
        }
        result
    }

    /// Line `number`'s runs of `(length in UTF-16 code units, class)`, from its highlighting.
    fn runs(&mut self, number: usize, done: &HighlightedLine) -> Vec<(usize, &'static str)> {
        let line = &self.lines[number];
        if line.len() > LONG_LINE {
            return vec![(utf16_len(line), "")];
        }
        let mut at = 0;
        self.classes
            .runs(line, &done.stack, &done.ops, syntaxes().scopes())
            .into_iter()
            .map(|(length, class)| {
                let run = (utf16_len(&line[at..at + length]), class);
                at += length;
                run
            })
            .collect()
    }

    /// What the file defines, from its syntax's `entity.name.*` scopes, for Go to Symbol where no language server
    /// is: `{name, kind, line, ch, endLine, endCh, depth}` as services/lsp.rs gives them, at most 2,000.
    fn symbols(&self) -> Vec<Value> {
        let mut highlighter = Highlighter::new(self.syntax);
        let mut classes = Classifier::default();
        // Each line's symbols (a line a `fail` redoes has them found again)
        let mut found: Vec<Vec<Value>> = Vec::new();
        for index in 0..self.lines.len().min(SYMBOL_LINES) {
            for (number, done) in self.highlight(&mut highlighter, index) {
                found.truncate(number);
                let symbols = self.line_symbols(number, &done, &mut classes);
                found.push(symbols);
            }
        }
        found.into_iter().flatten().take(MOST_SYMBOLS).collect()
    }

    /// The symbols line `number` defines.
    fn line_symbols(&self, number: usize, done: &HighlightedLine, classes: &mut Classifier) -> Vec<Value> {
        let line = &self.lines[number];
        let mut found = Vec::new();
        if line.len() > LONG_LINE {
            return found;
        }
        let scopes = syntaxes().scopes();
        let mut stack = done.stack.clone();
        let mut at = 0;
        let mut name: Option<(usize, usize, &'static str)> = None;
        let close = |name: &mut Option<(usize, usize, &'static str)>, found: &mut Vec<Value>| {
            if let Some((start, end, kind)) = name.take() {
                let text = line[start..end].trim();
                if !text.is_empty() {
                    let ch = utf16_len(&line[..start]) + utf16_len(&line[start..end])
                        - utf16_len(line[start..end].trim_start());
                    found.push(serde_json::json!({
                        "name": text, "kind": kind, "detail": "", "depth": 0,
                        "line": number, "ch": ch, "endLine": number, "endCh": ch + utf16_len(text),
                    }));
                }
            }
        };
        for (position, op) in &done.ops {
            let position = (*position).min(line.len());
            if position > at {
                match classes.symbol(stack.as_slice(), scopes) {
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
            stack.apply(op);
        }
        close(&mut name, &mut found);
        found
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
    // (Node's module extensions, which the bundled syntaxes don't list, are their language's)
    let lower = extension.to_lowercase();
    let extension = match lower.as_str() {
        "mjs" | "cjs" => "js",
        "mts" | "cts" => "ts",
        _ => lower.as_str(),
    };
    let first_line = text.lines().next().unwrap_or("");
    [extension, name, &name.to_lowercase()]
        .iter()
        .filter(|candidate| !candidate.is_empty())
        .find_map(|candidate| syntaxes().find_by_extension(candidate))
        .or_else(|| syntaxes().find_by_first_line(first_line))
        .map(|syntax| syntax.name.clone())
        .unwrap_or_else(|| syntaxes().plain_text().name.clone())
}

/// The tokens of all of `text` (each line's runs: its length in UTF-16 units and class), highlighted as a file
/// named `path` (or of that language, `x.ps1`), at once and without keeping it: for short text shown whole, such as
/// a page's code block. Text too large to highlight is plain.
pub fn highlight_text(path: &str, text: &str) -> Vec<Vec<(usize, &'static str)>> {
    if check_size(text.len(), text.bytes().filter(|byte| *byte == b'\n').count() + 1).is_err() {
        return Vec::new();
    }
    let mut doc = Doc::new(&syntax_for(path, text), text);
    let count = doc.lines.len();
    doc.tokens(0, count)
}

fn with_docs<T>(docs: &HighlightDocs, work: impl FnOnce(&mut Docs) -> T) -> Result<T, String> {
    let mut docs = docs
        .0
        .lock()
        .map_err(|err| format!("Highlighting: {}", err))?;
    Ok(work(&mut docs))
}

const NOT_OPEN: &str = "Highlighting: The document isn't open.";

/// Runs `work` on `key`'s document under its own lock, off the async threads. The shared list is only held long
/// enough to find the document, mark it used, and note its size.
async fn with_doc<T: Send + 'static>(
    docs: HighlightDocs,
    key: DocKey,
    work: impl FnOnce(&mut Doc) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    task::spawn_blocking(move || {
        let doc = with_docs(&docs, |docs| {
            docs.touch(&key);
            docs.open.get(&key).map(|entry| entry.doc.clone())
        })?
        .ok_or_else(|| String::from(NOT_OPEN))?;
        let (result, bytes) = {
            let mut doc = doc.lock().map_err(|err| format!("Highlighting: {}", err))?;
            let result = work(&mut doc);
            (result, doc.bytes)
        };
        with_docs(&docs, |docs| match docs.open.get_mut(&key) {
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
    docs: HighlightDocs,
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
        with_docs(&docs, |docs| docs.insert((owner, doc_id), doc))?;
        Ok(syntax)
    })
    .await
    .map_err(|err| err.to_string())?
}

/// Replaces lines `from_line..to_line` of `owner`'s document with `lines`. An edit too large for it closes it, so
/// its text is drawn plain from then on rather than highlighted from text that no longer matches. The window sends
/// its edits one at a time, each once the last is done, so they arrive in the order they were made. The first line
/// whose highlighting the edit may change, which can be before `from_line`: the window asks for those lines again.
pub(crate) async fn edit(
    docs: HighlightDocs,
    owner: String,
    doc_id: String,
    from_line: usize,
    to_line: usize,
    lines: Vec<String>,
) -> Result<usize, String> {
    with_doc(docs, (owner, doc_id), move |doc| {
        doc.edit(from_line, to_line, lines)
    })
    .await
}

/// The tokens of lines `from..to` of `owner`'s document.
pub(crate) async fn lines(
    docs: HighlightDocs,
    owner: String,
    doc_id: String,
    from: usize,
    to: usize,
) -> Result<Vec<Vec<(usize, &'static str)>>, String> {
    with_doc(docs, (owner, doc_id), move |doc| Ok(doc.tokens(from, to))).await
}

/// What `owner`'s document defines, from its highlighting.
pub(crate) async fn symbols(docs: HighlightDocs, owner: String, doc_id: String) -> Result<Vec<Value>, String> {
    with_doc(docs, (owner, doc_id), move |doc| Ok(doc.symbols())).await
}

pub(crate) async fn close(docs: HighlightDocs, owner: String, doc_id: String) -> Result<(), String> {
    task::spawn_blocking(move || with_docs(&docs, |docs| docs.remove(&(owner, doc_id))))
        .await
        .map_err(|err| err.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_highlight::classes::{CLASSES, class_of};

    /// Lines asked for from past any document's end are none, whatever number is sent (the largest overflowed the
    /// sum that limits a request, which ended the request's thread with the document's lock held).
    #[test]
    fn lines_asked_for_from_the_largest_number_are_none() {
        let mut doc = Doc::new("Rust", "fn main() {}\nlet a = 1;");
        assert!(doc.tokens(usize::MAX, usize::MAX).is_empty());
        assert!(doc.tokens(usize::MAX - 5, usize::MAX).is_empty());
        assert_eq!(doc.tokens(0, usize::MAX).len(), 2);
    }

    fn tokens(path: &str, text: &str) -> Vec<Vec<(usize, &'static str)>> {
        highlight_text(path, text)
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
    fn javascript_and_typescript_modules_are_highlighted_as_their_language() {
        for (path, syntax) in [("vitest.config.mjs", "JavaScript"), ("a.cjs", "JavaScript"), ("A.MJS", "JavaScript"), ("a.mts", "TypeScript"), ("a.cts", "TypeScript")] {
            assert_eq!(syntax_for(path, ""), syntax, "{path}");
        }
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
    fn proxy_terminal_gets_its_classes() {
        let script = "# note\nlet script = \"PowerShell/$name.ps1\"\ncargo run --release -- translate $script | lines\nif $x eqi \"a\" { exit 1 }";
        let lines: Vec<&str> = script.split('\n').collect();
        let runs = tokens("block.proxsh", script);
        assert_eq!(classed(lines[0], &runs[0]), vec![("# note".to_string(), "comment")]);
        let set = classed(lines[1], &runs[1]);
        for expected in [("let", "keyword"), ("$name", "variable")] {
            assert!(set.contains(&(expected.0.into(), expected.1)), "{expected:?} in {set:?}");
        }
        let run = classed(lines[2], &runs[2]);
        for expected in [("cargo", "function"), ("--release", "variable"), ("$script", "variable"), ("lines", "function")] {
            assert!(run.contains(&(expected.0.into(), expected.1)), "{expected:?} in {run:?}");
        }
        let condition = classed(lines[3], &runs[3]);
        for expected in [("if", "keyword"), ("eqi", "operator"), ("1", "number")] {
            assert!(condition.contains(&(expected.0.into(), expected.1)), "{expected:?} in {condition:?}");
        }
        assert_eq!(syntax_for("Publish.proxsh", ""), "Proxy Terminal");
    }

    /// Blazor's components and ASP.NET's views: the markup, the C# in it, and the markup in that.
    #[test]
    fn razor_gets_its_classes() {
        assert_eq!(syntax_for("Pages/Index.cshtml", ""), "Razor");
        let text = "@if (Render is not null)\n{\n    <MudAlert Dense=\"true\" @onclick=\"() => Close(1)\">\n        @Render\n    </MudAlert>\n    return;\n}";
        let runs = tokens("Alert.razor", text);
        let lines: Vec<_> = text.split('\n').zip(&runs).map(|(line, runs)| classed(line, runs)).collect();
        let has = |line: usize, text: &str, class: &'static str| assert!(lines[line].contains(&(text.into(), class)), "{text} {class}: {:?}", lines[line]);
        has(0, "@if", "keyword");
        has(2, "MudAlert", "tag");
        has(2, "Dense", "attr");
        has(2, "\"true\"", "string");
        has(2, "@onclick", "attr");
        has(2, "Close", "function");
        has(2, "1", "number");
        has(3, "Render", "variable");
        has(4, "MudAlert", "tag");
        has(5, "return", "keyword");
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

    /// An edit a `fail` reaches back from says which lines before it changed, and they're highlighted as changed:
    /// typing `===` under a line makes that line a Markdown heading (2026-12-12: the editor kept the line plain).
    #[test]
    fn an_edit_says_which_lines_before_it_a_fail_redid() {
        let mut doc = Doc::new("Markdown", "Title\n\nmore");
        let before = doc.tokens(0, 3);
        assert_eq!(doc.edit(1, 2, vec!["===".into()]).unwrap(), 0, "the title's line can change");
        let after = doc.tokens(0, 3);
        assert_ne!(after[0], before[0]);
        assert_eq!(after[0], vec![(5, "heading")]);
        assert_eq!(doc.edit(2, 3, vec!["text".into()]).unwrap(), 2, "a line after the heading changes none before it");
    }

    /// Lines asked for are highlighted as the lines after them make them, though those aren't asked for: a line
    /// with `===` under it is a heading when only it is asked for (2026-12-12: highlighting stopped at the last line
    /// asked for, before the `fail` under it).
    #[test]
    fn lines_asked_for_are_highlighted_as_the_lines_after_them_make_them() {
        let mut doc = Doc::new("Markdown", "# Repo\n\nWords.\n===\n");
        assert_eq!(doc.tokens(2, 3), vec![vec![(6, "heading")]]);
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
        let docs = HighlightDocs::default();
        let (desk, phone) = (window_owner("test-own-a"), browser_owner("test-own-b"));
        open(docs.clone(), desk.clone(),
            "doc".into(),
            "a.rs".into(),
            "fn a() {}".into(),
        )
        .await
        .unwrap();
        // Another owner using the same id opens its own document, and can't change or close the first.
        open(docs.clone(), phone.clone(), "doc".into(), "b.txt".into(), "plain".into())
            .await
            .unwrap();
        edit(docs.clone(), phone.clone(), "doc".into(), 0, 1, vec!["changed".into()])
            .await
            .unwrap();
        close(docs.clone(), phone.clone(), "doc".into()).await.unwrap();
        assert!(lines(docs.clone(), phone.clone(), "doc".into(), 0, 1).await.is_err());
        let mine = lines(docs.clone(), desk.clone(), "doc".into(), 0, 1).await.unwrap();
        assert_eq!(
            mine[0].iter().map(|run| run.0).sum::<usize>(),
            "fn a() {}".len()
        );
        // Opening many documents only pushes out the opener's own.
        for at in 0..MOST_DOCS + 5 {
            open(docs.clone(), phone.clone(),
                format!("flood{at}"),
                "x.txt".into(),
                "x".into(),
            )
            .await
            .unwrap();
        }
        assert!(lines(docs.clone(), desk.clone(), "doc".into(), 0, 1).await.is_ok());
        assert!(lines(docs.clone(), phone.clone(), "flood0".into(), 0, 1).await.is_err());
        assert!(
            lines(docs.clone(), phone.clone(), format!("flood{}", MOST_DOCS + 4), 0, 1)
                .await
                .is_ok()
        );
        // Asking about a document that isn't open doesn't count it as open.
        let _ = lines(docs.clone(), phone.clone(), "never".into(), 0, 1).await;
        assert!(
            with_docs(&docs, |docs| docs.order.iter().all(|key| docs.open.contains_key(key))).unwrap()
        );
        for at in 0..MOST_DOCS + 5 {
            close(docs.clone(), phone.clone(), format!("flood{at}")).await.unwrap();
        }
        close(docs.clone(), desk, "doc".into()).await.unwrap();
    }

    /// Two apps' documents are their own, even under the same owner and id: one app opening, changing or closing its
    /// document never touches the other's (every app's were kept together, for the whole process).
    #[tokio::test]
    async fn two_apps_never_share_their_documents() {
        let (one, two) = (HighlightDocs::default(), HighlightDocs::default());
        let owner = window_owner("main");
        open(one.clone(), owner.clone(), "doc".into(), "a.rs".into(), "fn a() {}".into()).await.unwrap();
        assert!(lines(two.clone(), owner.clone(), "doc".into(), 0, 1).await.is_err(), "not open in the other app");
        open(two.clone(), owner.clone(), "doc".into(), "b.txt".into(), "plain text here".into()).await.unwrap();
        close(two.clone(), owner.clone(), "doc".into()).await.unwrap();
        let mine = lines(one.clone(), owner.clone(), "doc".into(), 0, 1).await.unwrap();
        assert_eq!(mine[0].iter().map(|run| run.0).sum::<usize>(), "fn a() {}".len(), "the first app's is its own and still open");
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
        let docs = HighlightDocs::default();
        let owner = window_owner("test-locks");
        open(docs.clone(), owner.clone(),
            "busy".into(),
            "a.rs".into(),
            "fn a() {}".into(),
        )
        .await
        .unwrap();
        open(docs.clone(), owner.clone(),
            "free".into(),
            "b.rs".into(),
            "fn b() {}".into(),
        )
        .await
        .unwrap();
        // Hold the first document's own lock, as a long parse would.
        let busy = with_docs(&docs, |docs| {
            docs.open
                .get(&(owner.clone(), "busy".to_string()))
                .unwrap()
                .doc
                .clone()
        })
        .unwrap();
        let held = busy.lock().unwrap();
        let free = tokio::time::timeout(
            Duration::from_secs(60),
            lines(docs.clone(), owner.clone(), "free".into(), 0, 1),
        )
        .await;
        drop(held);
        assert!(free.expect("the other document waited").is_ok());
        close(docs.clone(), owner.clone(), "busy".into()).await.unwrap();
        close(docs.clone(), owner, "free".into()).await.unwrap();
    }

    #[tokio::test]
    async fn documents_too_large_are_refused_on_open_and_edit() {
        let docs = HighlightDocs::default();
        let owner = window_owner("test-size");
        let big = "x".repeat(DOC_BYTES + 1);
        assert!(
            open(docs.clone(), owner.clone(), "big".into(), "a.txt".into(), big.clone())
                .await
                .is_err()
        );
        open(docs.clone(), owner.clone(), "small".into(), "a.txt".into(), "x".into())
            .await
            .unwrap();
        assert!(
            edit(docs.clone(), owner.clone(), "small".into(), 0, 1, vec![big])
                .await
                .is_err()
        );
        // Refused, it is closed, so it is drawn plain rather than from text that no longer matches.
        assert!(lines(docs.clone(), owner, "small".into(), 0, 1).await.is_err());
    }

    #[test]
    fn very_long_lines_are_left_plain() {
        let long = format!("let x = \"{}\";", "a".repeat(LONG_LINE + 1));
        let runs = tokens("x.rs", &long);
        assert_eq!(runs, vec![vec![(long.len(), "")]]);
    }
}
