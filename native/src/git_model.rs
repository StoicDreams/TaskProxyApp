//! What the native Git Controller works out without drawing anything, as the web one does (`wc/git-manager.js` and
//! `root_files/worker.js`): a change line read into what the list shows, a file's diff into its two sides, a
//! Run Before Commit script's parameters and the PowerShell that runs it with their values, and sizes as text.

use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// What happened to a changed file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Modify,
    Add,
    Delete,
    Conflict,
}

impl ChangeKind {
    pub fn label(self) -> &'static str {
        match self {
            ChangeKind::Modify => "Modify",
            ChangeKind::Add => "Add",
            ChangeKind::Delete => "Delete",
            ChangeKind::Conflict => "Conflict",
        }
    }
}

/// Whether a changed file goes in the next commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inclusion {
    Include,
    Exclude,
    /// Always left out of commits (`_gitIgnoreFiles`).
    Ignore,
}

/// A changed file, as the list shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub kind: ChangeKind,
    /// Its path in the repo (a rename's new path; a folder ends with `/`).
    pub path: String,
    pub name: String,
    pub folder: String,
    pub include: Inclusion,
}

/// One `git status` style line (`XY path`, a rename `XY old -> new`) read into a change, included.
pub fn parse_change(line: &str) -> Option<Change> {
    let status = line.get(..2)?;
    // (As written: a name may start or end with spaces, 2026-12-10: "  /tmp/x" was read as /tmp/x and refused)
    let mut path = line.get(3..)?.to_string();
    if status.contains('R')
        && let Some((_, to)) = path.split_once(" -> ")
    {
        path = to.to_string();
    }
    if path.is_empty() {
        return None;
    }
    let kind = if status.contains('C') {
        ChangeKind::Conflict
    } else if status == "??" || status.contains('A') {
        ChangeKind::Add
    } else if status.contains('D') {
        ChangeKind::Delete
    } else {
        ChangeKind::Modify
    };
    let folder_entry = path.ends_with('/');
    let trimmed = path.trim_end_matches('/');
    let (folder, name) = trimmed.rsplit_once('/').unwrap_or(("", trimmed));
    Some(Change {
        kind,
        name: format!("{name}{}", if folder_entry { "/" } else { "" }),
        folder: folder.to_string(),
        path,
        include: Inclusion::Include,
    })
}

/// A file's two sides, as the web Git Controller compares them: each side's lines with their numbers, and which
/// lines were added (new side) or removed (old side).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sides {
    pub old: Vec<(usize, String)>,
    pub new: Vec<(usize, String)>,
    pub added: Vec<usize>,
    pub removed: Vec<usize>,
}

/// One row of the two sides side by side: the old line and the new (each its number and text, None where the other
/// side has lines this one doesn't), and whether they differ.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub old: Option<(usize, String)>,
    pub new: Option<(usize, String)>,
    pub changed: bool,
}

/// The two sides lined up as the web one's compare lines them up: lines the same side by side, and each run of
/// removed lines beside the run of added lines at the same place, the shorter filled out with nothing.
pub fn aligned(sides: &Sides) -> Vec<Pair> {
    #[cfg(test)]
    ALIGNED.with(|n| n.set(n.get() + 1));
    let removed: BTreeSet<usize> = sides.removed.iter().copied().collect();
    let added: BTreeSet<usize> = sides.added.iter().copied().collect();
    let (old, new) = (&sides.old, &sides.new);
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < old.len() || j < new.len() {
        let dels = old[i..].iter().take_while(|(n, _)| removed.contains(n)).count();
        let ins = new[j..].iter().take_while(|(n, _)| added.contains(n)).count();
        if dels == 0 && ins == 0 {
            out.push(Pair { old: old.get(i).cloned(), new: new.get(j).cloned(), changed: i >= old.len() || j >= new.len() });
            i += 1;
            j += 1;
            continue;
        }
        for k in 0..dels.max(ins) {
            out.push(Pair {
                old: (k < dels).then(|| old[i + k].clone()),
                new: (k < ins).then(|| new[j + k].clone()),
                changed: true,
            });
        }
        i += dels;
        j += ins;
    }
    out
}

#[cfg(test)]
thread_local! {
    /// How many times `aligned` lined two sides up on this thread, for tests that check it's done once.
    pub static ALIGNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The rows shown: every one with `full`, else the changed ones and `context` either side, None where rows are
/// left out between them.
pub fn shown_rows(pairs: &[Pair], full: bool, context: usize) -> Vec<Option<usize>> {
    if full {
        return (0..pairs.len()).map(Some).collect();
    }
    let mut keep = vec![false; pairs.len()];
    for (at, pair) in pairs.iter().enumerate() {
        if pair.changed {
            let end = (at + context).min(pairs.len().saturating_sub(1));
            keep[at.saturating_sub(context)..=end].fill(true);
        }
    }
    let mut out = Vec::new();
    let mut last: Option<usize> = None;
    for (at, kept) in keep.iter().enumerate() {
        if !kept {
            continue;
        }
        if last.is_some_and(|l| at > l + 1) {
            out.push(None);
        }
        out.push(Some(at));
        last = Some(at);
    }
    out
}

/// The lines a unified diff adds (by their number in the new file) and removes (by their number in the old).
fn diff_lines(diff: &str) -> (BTreeMap<usize, String>, BTreeMap<usize, String>) {
    let (mut added, mut removed) = (BTreeMap::new(), BTreeMap::new());
    let (mut old_line, mut new_line) = (0usize, 0usize);
    let mut in_hunk = false;
    for line in diff.split('\n') {
        // (A file with Windows line ends has its diff's lines end with `\r`, which its text read as lines doesn't)
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(header) = line.strip_prefix("@@ -") {
            // @@ -1,5 +1,6 @@
            let mut parts = header.split(' ');
            let old = parts.next().and_then(|p| p.split(',').next()?.parse().ok());
            let new = parts
                .next()
                .and_then(|p| p.strip_prefix('+')?.split(',').next()?.parse().ok());
            if let (Some(old), Some(new)) = (old, new) {
                (old_line, new_line, in_hunk) = (old, new, true);
                continue;
            }
        }
        // (Before the first hunk are file headers; a changed line can also begin with --- or +++)
        if !in_hunk {
            continue;
        }
        if let Some(text) = line.strip_prefix('+') {
            added.insert(new_line, text.to_string());
            new_line += 1;
        } else if let Some(text) = line.strip_prefix('-') {
            removed.insert(old_line, text.to_string());
            old_line += 1;
        } else if line.starts_with(' ') {
            old_line += 1;
            new_line += 1;
        }
    }
    (added, removed)
}

/// A changed file's two sides from its diff and its text now (`processFileDiff` in `worker.js`): an added file is
/// all new, a deleted one all old (its text rebuilt from the diff when it's gone), and a modified one has the
/// old side rebuilt from the new text with the diff's removed lines put back and its added lines left out.
pub fn sides(kind: ChangeKind, diff: &str, text: Option<&str>) -> Sides {
    let (added, removed) = diff_lines(diff);
    let numbered = |lines: Vec<String>| -> Vec<(usize, String)> {
        lines
            .into_iter()
            .enumerate()
            .map(|(at, line)| (at + 1, line))
            .collect()
    };
    let file: Vec<String> = text
        .map(|text| {
            text.replace("\r\n", "\n")
                .split('\n')
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    match kind {
        ChangeKind::Add => Sides {
            added: (1..=file.len()).collect(),
            new: numbered(file),
            ..Sides::default()
        },
        ChangeKind::Delete => {
            // (The file is gone: its lines are the diff's removed and unchanged ones)
            let old: Vec<String> = if text.is_some() {
                file
            } else {
                diff.split('\n')
                    .map(|line| line.strip_suffix('\r').unwrap_or(line))
                    .skip_while(|line| !line.starts_with("@@"))
                    .filter(|line| !line.starts_with("@@") && !line.starts_with('\\'))
                    .filter_map(|line| line.strip_prefix('-').or_else(|| line.strip_prefix(' ')))
                    .map(String::from)
                    .collect()
            };
            Sides {
                removed: (1..=old.len()).collect(),
                old: numbered(old),
                ..Sides::default()
            }
        }
        _ => {
            let mut old = Vec::new();
            let (mut at, mut old_line) = (0usize, 1usize);
            while at < file.len() || removed.contains_key(&old_line) {
                if let Some(line) = removed.get(&old_line) {
                    old.push((old_line, line.clone()));
                    old_line += 1;
                    continue;
                }
                if !added.contains_key(&(at + 1)) {
                    old.push((old_line, file[at].clone()));
                    old_line += 1;
                }
                at += 1;
            }
            Sides {
                new: numbered(file),
                old,
                added: added.keys().copied().collect(),
                removed: removed.keys().copied().collect(),
            }
        }
    }
}

/// What a Run Before Commit parameter takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamKind {
    Switch,
    Bool,
    Choice,
    Number,
    List,
    Text,
}

/// A script parameter as Run Before Commit asks for it.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptParam {
    pub name: String,
    pub kind: ParamKind,
    pub choices: Vec<String>,
    /// Its default: true or false for a switch or bool, text otherwise.
    pub default: Option<Value>,
    pub mandatory: bool,
    pub help: String,
}

/// A literal default value (`'text'`, `5`, `$true`) as the web side reads it; anything else as written.
fn read_default(text: &str) -> Value {
    let value = text.trim();
    if value.eq_ignore_ascii_case("$true") {
        return Value::Bool(true);
    }
    if value.eq_ignore_ascii_case("$false") {
        return Value::Bool(false);
    }
    let singles = ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'];
    let doubles = ['"', '\u{201C}', '\u{201D}', '\u{201E}'];
    let mut chars = value.chars();
    if let (Some(first), Some(last)) = (chars.next(), value.chars().next_back())
        && value.chars().count() >= 2
    {
        let inside = &value[first.len_utf8()..value.len() - last.len_utf8()];
        if singles.contains(&first) && singles.contains(&last) {
            let mut out = String::new();
            let mut it = inside.chars().peekable();
            while let Some(c) = it.next() {
                out.push(c);
                // (A quote doubled is one)
                if singles.contains(&c) && it.peek() == Some(&c) {
                    it.next();
                }
            }
            return Value::String(out);
        }
        if doubles.contains(&first) && doubles.contains(&last) {
            return Value::String(inside.to_string());
        }
    }
    Value::String(value.to_string())
}

/// Splits on commas not inside brackets.
fn split_top_level(text: &str) -> Vec<&str> {
    let (mut pieces, mut depth, mut start) = (Vec::new(), 0i32, 0);
    for (at, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                pieces.push(text[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    pieces.push(text[start..].trim());
    pieces.into_iter().filter(|p| !p.is_empty()).collect()
}

/// Each parameter's description from the script's comment-based help (`.PARAMETER Name` and the lines after it),
/// by lower case name.
fn parameter_help(script: &str) -> BTreeMap<String, String> {
    let mut help = BTreeMap::new();
    let mut current: Option<(String, Vec<&str>)> = None;
    let finish = |current: &mut Option<(String, Vec<&str>)>,
                  help: &mut BTreeMap<String, String>| {
        if let Some((name, lines)) = current.take() {
            help.insert(
                name,
                lines
                    .join(" ")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
    };
    for line in script.lines() {
        let trimmed = line.trim();
        let directive =
            trimmed.starts_with('.') && trimmed[1..].starts_with(|c: char| c.is_ascii_uppercase());
        if directive || trimmed.starts_with("#>") {
            finish(&mut current, &mut help);
            // (By `get`: a directive's word can be followed by any character, one of several bytes too)
            if let Some(rest) = trimmed.strip_prefix('.')
                && rest.len() > 10
                && let Some(name) = rest.get(..9).filter(|word| word.eq_ignore_ascii_case("PARAMETER")).and_then(|_| rest.get(9..))
            {
                let name = name.split_whitespace().next().unwrap_or_default();
                current = Some((name.to_lowercase(), Vec::new()));
            }
            continue;
        }
        if let Some((_, lines)) = &mut current {
            lines.push(trimmed);
        }
    }
    finish(&mut current, &mut help);
    help
}

/// The parameters a script takes, with their kinds, choices, defaults and help, as `readScriptParameters` reads
/// them.
pub fn script_params(script: &str) -> Vec<ScriptParam> {
    let Some(block) = crate::script::param_block(script) else {
        return Vec::new();
    };
    let help = parameter_help(script);
    split_top_level(block)
        .into_iter()
        .filter_map(|piece| {
            // The attributes before the variable: [Parameter(Mandatory)], [ValidateSet(...)], [string]
            let mut rest = piece;
            let mut attributes = Vec::new();
            loop {
                let trimmed = rest.trim_start();
                // (A comment line before it)
                if let Some(after) = trimmed.strip_prefix('#') {
                    rest = after.split_once('\n').map_or("", |(_, rest)| rest);
                    continue;
                }
                if !trimmed.starts_with('[') {
                    break;
                }
                let mut depth = 0;
                let end = trimmed.char_indices().find_map(|(at, c)| {
                    match c {
                        '[' | '(' => depth += 1,
                        ']' | ')' => {
                            depth -= 1;
                            if depth == 0 {
                                return Some(at);
                            }
                        }
                        _ => {}
                    }
                    None
                })?;
                attributes.push(trimmed[1..end].trim());
                rest = &trimmed[end + 1..];
            }
            let rest = rest.trim().strip_prefix('$')?;
            let name_end = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let name = rest[..name_end].to_string();
            if name.is_empty() {
                return None;
            }
            let default = rest[name_end..]
                .trim_start()
                .strip_prefix('=')
                .map(read_default);
            let type_name = attributes
                .iter()
                .rfind(|a| !a.contains('('))
                .map(|a| a.to_lowercase())
                .unwrap_or_default();
            let type_name = type_name.trim_start_matches("system.");
            let parameter = attributes
                .iter()
                .find(|a| a.to_lowercase().starts_with("parameter"))
                .map(|a| a.to_lowercase())
                .unwrap_or_default();
            let mandatory = parameter.contains("mandatory")
                && !parameter.replace(' ', "").contains("mandatory=$false");
            let choices: Vec<String> = attributes
                .iter()
                .find(|a| a.to_lowercase().starts_with("validateset"))
                // (By `get`: a `)` before the `(` is no choices, never a panic)
                .and_then(|a| a.get(a.find('(')? + 1..a.rfind(')')?))
                .map(|inside| {
                    split_top_level(inside)
                        .into_iter()
                        .filter_map(|c| read_default(c).as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let kind = match type_name {
                "switch" | "switchparameter" | "management.automation.switchparameter" => {
                    ParamKind::Switch
                }
                "bool" | "boolean" => ParamKind::Bool,
                _ if !choices.is_empty() => ParamKind::Choice,
                t if t.ends_with("[]") => ParamKind::List,
                "int" | "int16" | "int32" | "int64" | "uint" | "uint16" | "uint32" | "uint64"
                | "long" | "byte" | "sbyte" | "short" | "double" | "single" | "float"
                | "decimal" => ParamKind::Number,
                _ => ParamKind::Text,
            };
            Some(ScriptParam {
                help: help.get(&name.to_lowercase()).cloned().unwrap_or_default(),
                name,
                kind,
                choices,
                default,
                mandatory,
            })
        })
        .collect()
}

/// The value a parameter starts with: what was chosen before, or else its default.
pub fn starting_value(param: &ScriptParam, saved: &Map<String, Value>) -> Value {
    if let Some(value) = saved.get(&param.name) {
        return value.clone();
    }
    match param.kind {
        ParamKind::Switch | ParamKind::Bool => {
            Value::Bool(param.default == Some(Value::Bool(true)))
        }
        ParamKind::Choice => match param.default.as_ref().and_then(Value::as_str) {
            Some(d) if param.choices.iter().any(|c| c == d) => Value::String(d.to_string()),
            _ => Value::String(param.choices.first().cloned().unwrap_or_default()),
        },
        _ => Value::String(String::new()),
    }
}


fn text_of(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// The PowerShell that runs `path` with `values` and fails on any error it hits, as `buildBeforeCommitScript` writes
/// it: what Rust runs before the commit.
pub fn before_commit_script(
    path: &str,
    params: &[ScriptParam],
    values: &Map<String, Value>,
) -> String {
    let mut args = Vec::new();
    for param in params {
        let value = values.get(&param.name);
        let name = &param.name;
        match param.kind {
            ParamKind::Switch => {
                if value == Some(&Value::Bool(true)) {
                    args.push(format!("-{name}"));
                } else if param.default == Some(Value::Bool(true)) {
                    args.push(format!("-{name}:$false"));
                }
            }
            ParamKind::Bool => args.push(format!(
                "-{name}:${}",
                if value == Some(&Value::Bool(true)) {
                    "true"
                } else {
                    "false"
                }
            )),
            ParamKind::List => {
                let items: Vec<String> = text_of(value)
                    .split(',')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(taskproxy::common::powershell_quoted)
                    .collect();
                if !items.is_empty() {
                    args.push(format!("-{name} @({})", items.join(", ")));
                }
            }
            ParamKind::Number => {
                let text = text_of(value);
                let text = text.trim();
                if text.is_empty() {
                    continue;
                }
                let numeric = text.strip_prefix('-').unwrap_or(text);
                let plain = !numeric.is_empty()
                    && numeric.split_once('.').map_or(
                        numeric.chars().all(|c| c.is_ascii_digit()),
                        |(a, b)| {
                            !a.is_empty()
                                && !b.is_empty()
                                && (a.chars().chain(b.chars())).all(|c| c.is_ascii_digit())
                        },
                    );
                args.push(format!(
                    "-{name} {}",
                    if plain { text.to_string() } else { taskproxy::common::powershell_quoted(text) }
                ));
            }
            _ => {
                let text = text_of(value);
                if !text.is_empty() {
                    args.push(format!("-{name} {}", taskproxy::common::powershell_quoted(&text)));
                }
            }
        }
    }
    let call = format!(
        "& {}{}",
        taskproxy::common::powershell_quoted(&format!("./{path}")),
        if args.is_empty() {
            String::new()
        } else {
            format!(" {}", args.join(" "))
        }
    );
    [
        "$ErrorActionPreference = 'Stop'",
        "$PSNativeCommandUseErrorActionPreference = $true",
        "$global:LASTEXITCODE = 0",
        &call,
        "if ($LASTEXITCODE) { exit $LASTEXITCODE }",
        "",
    ]
    .join("\n")
}

/// The names of required parameters with no value.
pub fn missing_values(params: &[ScriptParam], values: &Map<String, Value>) -> Vec<String> {
    params
        .iter()
        .filter(|p| p.mandatory && !matches!(p.kind, ParamKind::Switch | ParamKind::Bool))
        .filter(|p| text_of(values.get(&p.name)).trim().is_empty())
        .map(|p| p.name.clone())
        .collect()
}

/// A size in bytes as people read it (`webui.formatBytes`, one decimal).
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        let shown = format!("{size:.1}");
        format!("{} {}", shown.trim_end_matches(".0"), UNITS[unit])
    }
}

/// A file's size now and how much it grew or shrank since the last commit (`sizeHtml`): empty when neither is known.
pub fn size_text(size: Option<u64>, saved: Option<u64>) -> String {
    if size.is_none() && saved.is_none() {
        return String::new();
    }
    let change = size.unwrap_or(0) as i128 - saved.unwrap_or(0) as i128;
    let sign = match change.signum() {
        1 => "+",
        -1 => "-",
        _ => "\u{b1}",
    };
    let change = format!("{sign}{}", format_bytes(change.unsigned_abs() as u64));
    match size {
        Some(size) => format!("{} {change}", format_bytes(size)),
        None => change,
    }
}

/// Toggle All over the changes shown (`shown`, indexes into `changes`): leaving Ignored ones be, it leaves them all
/// out when more than half are in, and puts them all in otherwise.
pub fn toggle_all(changes: &mut [Change], shown: &[usize]) {
    let open: Vec<usize> = shown
        .iter()
        .copied()
        .filter(|&i| changes[i].include != Inclusion::Ignore)
        .collect();
    let included = open
        .iter()
        .filter(|&&i| changes[i].include == Inclusion::Include)
        .count();
    let to = if included * 2 > open.len() {
        Inclusion::Exclude
    } else {
        Inclusion::Include
    };
    for i in open {
        changes[i].include = to;
    }
}

/// A repo's commit message after another screen or a plugin changed it from `kept` (what this screen last kept or
/// read) to `theirs`: theirs, when nothing was typed here since; else what's typed here, with the lines theirs added
/// put at its end, so typing isn't lost and a plugin's line (`git.commitMessage`) still lands.
pub fn merge_message(mine: &str, kept: &str, theirs: &str) -> String {
    if mine == kept {
        return theirs.to_string();
    }
    let mut merged = mine.to_string();
    for line in theirs.lines().filter(|line| !line.trim().is_empty() && !kept.lines().any(|k| k == *line)) {
        if merged.lines().any(|m| m.trim() == line.trim()) {
            continue;
        }
        let start = merged.trim_end().to_string();
        merged = if start.is_empty() { line.to_string() } else { format!("{start}\n{line}") };
    }
    merged
}

/// Puts an AI draft in a repo's commit message when it's still what it was when AI was asked (`before`): true then.
pub fn place_draft(messages: &mut serde_json::Map<String, serde_json::Value>, repo: &str, before: &str, draft: &str) -> bool {
    if messages.get(repo).and_then(serde_json::Value::as_str).unwrap_or_default() != before {
        return false;
    }
    messages.insert(repo.to_string(), serde_json::Value::String(draft.to_string()));
    true
}

/// The navigation folder saved reviews go in, as the web Review tab's.
pub const REVIEWS_FOLDER: &str = "Reviews";

/// A review saved as a page, as the web Review tab's Save as Page writes it: titled by what it looked at (the project
/// or the changes) and when (`date`), its subtitle what it was asked to look for, or the repo, and the report as its
/// one segment.
pub fn review_page(report: &Value, repo: &str, date: &str) -> taskproxy::services::page_format::Page {
    let kind = if report["scope"] == "project" { "Project Review" } else { "Change Review" };
    let focus = report["focus"].as_str().map(str::trim).unwrap_or_default();
    let subtitle = if !focus.is_empty() {
        format!("Looking at: {focus}")
    } else if !repo.is_empty() {
        format!("Repo {repo}")
    } else {
        String::new()
    };
    taskproxy::services::page_format::Page {
        title: format!("{kind} {date}"),
        subtitle,
        fields: Vec::new(),
        segments: vec![report["markdown"].as_str().unwrap_or_default().trim().to_string()],
    }
}

/// `nav` with a link to the page `id` named `title` added at the end of its top-level Reviews folder (any case), the
/// folder added at the end when there is none.
pub fn with_review(nav: &[taskproxy::shell_view::NavLink], title: &str, id: &str) -> Vec<taskproxy::shell_view::NavLink> {
    use taskproxy::shell_view::NavLink;
    let mut nav = nav.to_vec();
    let at = match nav.iter().position(|l| l.url.is_none() && l.name.trim().eq_ignore_ascii_case(REVIEWS_FOLDER)) {
        Some(at) => at,
        None => {
            nav.push(NavLink { name: REVIEWS_FOLDER.into(), icon: "clipboard-check".into(), url: None, children: Vec::new() });
            nav.len() - 1
        }
    };
    nav[at].children.push(NavLink { name: title.into(), icon: "file".into(), url: Some(format!("/{id}")), children: Vec::new() });
    nav
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_message_changed_elsewhere_keeps_what_is_typed_here() {
        // Nothing typed since: theirs
        assert_eq!(super::merge_message("Fix", "Fix", "Fix\nFixes #12"), "Fix\nFixes #12");
        assert_eq!(super::merge_message("Fix", "Fix", ""), "");
        // Typed since: kept, with the line they added
        assert_eq!(super::merge_message("Fix the login", "Fix", "Fix\nFixes #12"), "Fix the login\nFixes #12");
        assert_eq!(super::merge_message("", "Fix", "Fix\nFixes #12"), "Fixes #12");
        // A line already typed isn't added twice
        assert_eq!(super::merge_message("Fix\nFixes #12 ", "Fix", "Fix\nFixes #12"), "Fix\nFixes #12 ");
    }

    use super::*;

    #[test]
    fn a_review_is_saved_as_a_page_under_reviews() {
        use taskproxy::shell_view::NavLink;
        let page = review_page(&serde_json::json!({ "scope": "changes", "markdown": "  ## Findings\n\nNone.  ", "focus": "" }), "libs/core", "12/4/2026");
        assert_eq!((page.title.as_str(), page.subtitle.as_str()), ("Change Review 12/4/2026", "Repo libs/core"));
        assert_eq!(page.segments, ["## Findings\n\nNone."]);
        let page = review_page(&serde_json::json!({ "scope": "project", "markdown": "x", "focus": "auth" }), "", "d");
        assert_eq!((page.title.as_str(), page.subtitle.as_str()), ("Project Review d", "Looking at: auth"));
        let home = NavLink { name: "Home".into(), icon: "home".into(), url: Some("/a".into()), children: Vec::new() };
        let nav = with_review(std::slice::from_ref(&home), "Change Review d", "123");
        assert_eq!(nav.len(), 2);
        assert_eq!((nav[1].name.as_str(), nav[1].url.as_ref()), ("Reviews", None));
        assert_eq!(nav[1].children[0].url.as_deref(), Some("/123"));
        // A folder there already, in any case, takes the next
        let nav = with_review(&with_review(&[home], "One", "1").iter().map(|l| NavLink { name: l.name.to_lowercase(), ..l.clone() }).collect::<Vec<_>>(), "Two", "2");
        assert_eq!(nav.len(), 2);
        assert_eq!(nav[1].children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["One", "Two"]);
    }

    /// AI drafts for a repo other than the one shown were dropped as "changed" (2026-12-04).
    #[test]
    fn a_draft_goes_to_its_own_repo_unless_its_message_changed() {
        let mut messages = serde_json::Map::new();
        messages.insert(String::from("/p/api"), serde_json::json!("wip"));
        assert!(place_draft(&mut messages, "/p/api", "wip", "Feature: Add login"));
        assert_eq!(messages["/p/api"], "Feature: Add login");
        assert!(place_draft(&mut messages, "/p/web", "", "Bug: Fix layout"), "a repo with no message yet");
        assert!(!place_draft(&mut messages, "/p/api", "wip", "other"), "changed since it was asked");
        assert_eq!(messages["/p/api"], "Feature: Add login");
    }

    fn lines(list: &[(usize, &str)]) -> Vec<(usize, String)> {
        list.iter().map(|(n, t)| (*n, t.to_string())).collect()
    }

    #[test]
    fn the_sides_line_up_removed_beside_added_and_the_rest_side_by_side() {
        let sides = Sides {
            old: lines(&[(1, "a"), (2, "b"), (3, "c"), (4, "d")]),
            new: lines(&[(1, "a"), (2, "B"), (3, "B2"), (4, "c"), (5, "d"), (6, "e")]),
            removed: vec![2],
            added: vec![2, 3, 6],
        };
        let pairs = aligned(&sides);
        let shown: Vec<(Option<usize>, Option<usize>, bool)> = pairs.iter().map(|p| (p.old.as_ref().map(|l| l.0), p.new.as_ref().map(|l| l.0), p.changed)).collect();
        assert_eq!(shown, vec![
            (Some(1), Some(1), false),
            (Some(2), Some(2), true),
            (None, Some(3), true),
            (Some(3), Some(4), false),
            (Some(4), Some(5), false),
            (None, Some(6), true),
        ]);
    }

    #[test]
    fn only_the_changes_and_three_lines_round_them_show_unless_the_whole_file_does() {
        let pair = |changed| Pair { old: None, new: None, changed };
        let mut pairs: Vec<Pair> = (0..20).map(|_| pair(false)).collect();
        pairs[1].changed = true;
        pairs[15].changed = true;
        let rows = shown_rows(&pairs, false, 3);
        assert_eq!(rows, vec![Some(0), Some(1), Some(2), Some(3), Some(4), None, Some(12), Some(13), Some(14), Some(15), Some(16), Some(17), Some(18)]);
        assert_eq!(shown_rows(&pairs, true, 3).len(), 20);
    }
    use serde_json::json;

    #[test]
    fn change_lines_are_read_as_the_list_shows_them() {
        let c = parse_change(" M src/main.rs").unwrap();
        assert_eq!(
            (c.kind, c.name.as_str(), c.folder.as_str()),
            (ChangeKind::Modify, "main.rs", "src")
        );
        assert_eq!(parse_change("?? notes/").unwrap().name, "notes/");
        assert_eq!(parse_change("?? new.txt").unwrap().kind, ChangeKind::Add);
        assert_eq!(parse_change("A  a/b/c.rs").unwrap().folder, "a/b");
        assert_eq!(parse_change(" D gone.rs").unwrap().kind, ChangeKind::Delete);
        assert_eq!(
            parse_change("C  both.rs").unwrap().kind,
            ChangeKind::Conflict
        );
        let r = parse_change("R  old.rs -> new/name.rs").unwrap();
        assert_eq!(
            (r.path.as_str(), r.name.as_str()),
            ("new/name.rs", "name.rs")
        );
        assert_eq!(parse_change(" M"), None);
        // (2026-12-10: the spaces a name starts with were trimmed, so "  /tmp/x" became /tmp/x)
        let spaced = parse_change("??   /tmp/x").unwrap();
        assert_eq!((spaced.path.as_str(), spaced.folder.as_str(), spaced.name.as_str()), ("  /tmp/x", "  /tmp", "x"));
        assert_eq!(parse_change(" M ends with a space ").unwrap().path, "ends with a space ");
    }

    #[test]
    fn a_modified_files_old_side_is_rebuilt_from_its_text_and_diff() {
        let diff = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n";
        let s = sides(ChangeKind::Modify, diff, Some("a\r\nB\nc"));
        assert_eq!(
            s.new.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>(),
            vec!["a", "B", "c"]
        );
        assert_eq!(
            s.old.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>(),
            vec!["a", "b", "c"]
        );
        assert_eq!((s.added.clone(), s.removed.clone()), (vec![2], vec![2]));
        let added = sides(ChangeKind::Add, "", Some("x\ny"));
        assert_eq!(
            (added.new.len(), added.added.clone(), added.old.len()),
            (2, vec![1, 2], 0)
        );
        let gone = sides(
            ChangeKind::Delete,
            "--- a/f\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-x\n-y\n",
            None,
        );
        assert_eq!(
            gone.old.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>(),
            vec!["x", "y"]
        );
    }

    #[test]
    fn a_scripts_parameters_are_read_with_their_kinds_and_run_with_their_values() {
        let script = "<#\n.PARAMETER Target\nWhere it goes.\n.PARAMETER Clean\nStarts afresh.\n#>\nparam(\n    [Parameter(Mandatory)][ValidateSet('dev', 'prod')][string]$Target = 'prod',\n    [switch]$Clean,\n    [bool]$Fast = $true,\n    [int]$Count,\n    [string[]]$Tags,\n    $Note = \"it's\"\n)\n";
        let params = script_params(script);
        let kinds: Vec<(&str, ParamKind)> =
            params.iter().map(|p| (p.name.as_str(), p.kind)).collect();
        assert_eq!(
            kinds,
            vec![
                ("Target", ParamKind::Choice),
                ("Clean", ParamKind::Switch),
                ("Fast", ParamKind::Bool),
                ("Count", ParamKind::Number),
                ("Tags", ParamKind::List),
                ("Note", ParamKind::Text)
            ]
        );
        assert!(params[0].mandatory && !params[1].mandatory);
        assert_eq!(params[0].choices, vec!["dev", "prod"]);
        assert_eq!(params[0].help, "Where it goes.");
        assert_eq!(starting_value(&params[0], &Map::new()), json!("prod"));
        assert_eq!(starting_value(&params[2], &Map::new()), json!(true));
        let values = json!({ "Target": "dev", "Clean": true, "Fast": false, "Count": "3", "Tags": "a, b's", "Note": "x" });
        let values = values.as_object().unwrap();
        assert_eq!(
            before_commit_script("tools/check.ps1", &params, values)
                .lines()
                .nth(3)
                .unwrap(),
            "& './tools/check.ps1' -Target 'dev' -Clean -Fast:$false -Count 3 -Tags @('a', 'b''s') -Note 'x'"
        );
        assert_eq!(missing_values(&params, &Map::new()), vec!["Target"]);
    }

    #[test]
    fn sizes_and_toggle_all_read_as_the_web_side_has_them() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(size_text(Some(2048), Some(1024)), "2 KB +1 KB");
        assert_eq!(size_text(None, Some(10)), "-10 B");
        assert_eq!(size_text(None, None), "");
        let mut changes: Vec<Change> = ["a", "b", "c"]
            .iter()
            .map(|p| parse_change(&format!(" M {p}")).unwrap())
            .collect();
        changes[2].include = Inclusion::Ignore;
        toggle_all(&mut changes, &[0, 1, 2]);
        assert_eq!(
            changes.iter().map(|c| c.include).collect::<Vec<_>>(),
            vec![Inclusion::Exclude, Inclusion::Exclude, Inclusion::Ignore]
        );
        toggle_all(&mut changes, &[0]);
        assert_eq!(changes[0].include, Inclusion::Include);
    }

    /// A file with Windows line ends: its removed lines are shown as its other lines are, without the `\r` its diff's
    /// lines end with (2026-12-10: the old side's removed lines ended with it, and those of a deleted file all did).
    #[test]
    fn a_windows_files_removed_lines_have_no_line_end_left_on_them() {
        let diff = "diff --git a/f b/f\r\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n a\r\n-b\r\n+B\r\n c\r\n";
        let s = sides(ChangeKind::Modify, diff, Some("a\r\nB\r\nc"));
        assert_eq!(s.old.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>(), vec!["a", "b", "c"]);
        let gone = sides(ChangeKind::Delete, "--- a/f\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-x\r\n-y\r\n", None);
        assert_eq!(gone.old.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>(), vec!["x", "y"]);
    }

    /// A help directive whose word runs into a character of several bytes (`.EXAMPLE—`) is read, not a panic.
    #[test]
    fn a_help_directive_followed_by_a_wide_character_is_read_without_a_panic() {
        let script = "<#\n.EXAMPLE\u{2014}run it\n.PARAMETER Name\nWho to greet.\n#>\nparam([string]$Name)\n";
        let params = script_params(script);
        assert_eq!(params.len(), 1);
        assert_eq!(params[0].help, "Who to greet.");
    }

    /// A ValidateSet whose `)` comes before its `(` (`[ValidateSet['x)(']]`) is read as having no choices, not a panic.
    #[test]
    fn a_validate_set_with_its_brackets_out_of_order_is_read_without_a_panic() {
        let params = script_params("param([ValidateSet['x)(']][string]$Name)\n");
        assert_eq!(params.len(), 1);
        assert_eq!(params[0].name, "Name");
        assert!(params[0].choices.is_empty());
    }
}
