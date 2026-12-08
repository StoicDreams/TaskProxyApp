//! A project's pages drawn natively (the Native UI Plan's Phase 3b), as the web page handler draws them: the page's
//! top bar (Add, Import, Export, Write with AI, then Revert while there are changes and Save at the right), a warning
//! while there are unsaved changes, then each segment (dragged by its Edit button: dimmed where it was, a dashed line
//! where it lands), then the bottom bar (Add, Revert, Save). Leaving with unsaved changes asks first (`ask_to_leave`,
//! from `Shell::go`). Each segment with its tools down its left (Edit, and Revert once it changed), shown
//! as markdown or edited beside its preview, and each PowerShell block with Copy and Run. Pages are read and written
//! in the page format (`page_format`: front matter, `<!-- segment -->`), and unsaved changes are kept with the project
//! as the web one keeps them (`_pageDrafts`), so either app picks up where the other left off.

use fabric_ui::{Color, Direction, Rect, Role, Sense, Ui, vec2};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::page_format::{self, Page};

#[path = "pages_ai.rs"]
mod ai_write;
#[path = "pages_bar.rs"]
pub(crate) mod bar;
#[path = "page_inputs.rs"]
mod inputs;

/// How long typing pauses before the draft is kept.
const DRAFT_DELAY: Duration = Duration::from_millis(400);
/// What a segment can be, as the web segment's switch names them.
pub const TYPES: [&str; 8] = ["Segment", "H1", "H2", "H3", "H4", "H5", "H6", "Line Break"];

/// A segment's type: 0 a segment, 1 to 6 a heading of that level, 7 a line break; and its text without its marks,
/// as it was typed (a space or line at its end kept while it's edited: the page format trims segments when it's
/// written).
pub fn kind_of(segment: &str) -> (usize, String) {
    let trimmed = segment.trim();
    if trimmed == "---" {
        return (7, String::new());
    }
    if !trimmed.contains('\n') {
        let start = segment.trim_start();
        let hashes = start.chars().take_while(|c| *c == '#').count();
        // (A heading with no text yet is its marks alone: a segment just made one)
        let rest = &start[hashes..];
        if (1..=6).contains(&hashes) && (rest.trim().is_empty() || rest.starts_with([' ', '\t'])) {
            return (hashes, rest.trim_start().to_string());
        }
    }
    (0, segment.to_string())
}

/// A segment's markdown from its type and text (a heading's first line).
pub fn segment_of(kind: usize, text: &str) -> String {
    match kind {
        1..=6 => format!("{} {}", "#".repeat(kind), text.lines().next().unwrap_or_default().trim_start()),
        7 => String::from("---"),
        _ => text.to_string(),
    }
}

/// A segment as the web page handler keeps one in a draft: a heading as it is, a line break as `<webui-line>`, and
/// anything else in `<webui-page-segment>` tags.
pub fn web_segment(segment: &str) -> String {
    match kind_of(segment).0 {
        1..=6 => segment.trim().to_string(),
        7 => String::from("<webui-line></webui-line>"),
        _ => format!("<webui-page-segment>\n\n{}\n\n</webui-page-segment>", segment.trim()),
    }
}

/// A draft's segment, in the web page handler's form, as a segment of the page format.
pub fn from_web_segment(md: &str) -> String {
    let trimmed = md.trim();
    if trimmed.eq_ignore_ascii_case("<webui-line></webui-line>") {
        return String::from("---");
    }
    if let Some(inner) = trimmed.strip_prefix("<webui-page-segment>").and_then(|rest| rest.strip_suffix("</webui-page-segment>")) {
        return inner.trim().to_string();
    }
    trimmed.to_string()
}

/// A part of a segment: prose, a fenced code block with its language, a picture or video (of the project or the web)
/// on a line of its own (`page_media::media_line`), or a gallery of them, on lines next to each other.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Prose(String),
    Code { language: String, code: String, before: String },
    Media(crate::page_media::Media),
    Gallery(Vec<crate::page_media::Media>),
    /// Tabs (`<!-- tabs -->`, `<!-- tab: Name -->`, `<!-- /tabs -->`): across the top, or down the side.
    Tabs { side: bool, tabs: Vec<PageTab> },
}

/// A tab of a page's tabs: its name, the system it opens on (`windows`, `macos` or `linux`), and its parts.
#[derive(Clone, Debug, PartialEq)]
pub struct PageTab {
    pub name: String,
    pub os: Option<String>,
    pub parts: Vec<Part>,
}

/// `parts` and every part in their tabs, in order.
pub fn every_part(parts: &[Part]) -> Vec<&Part> {
    let mut out = Vec::new();
    for part in parts {
        out.push(part);
        if let Part::Tabs { tabs, .. } = part {
            for tab in tabs {
                out.extend(every_part(&tab.parts));
            }
        }
    }
    out
}

/// What an HTML comment on a line of its own says, trimmed (`<!-- tabs: side -->` is `tabs: side`).
fn comment_of(line: &str) -> Option<&str> {
    line.trim().strip_prefix("<!--")?.strip_suffix("-->").map(str::trim)
}

/// Whether a line starts tabs, and whether they're down the side: `<!-- tabs -->`, `<!-- tabs: side -->`.
fn tabs_start(line: &str) -> Option<bool> {
    let said = comment_of(line)?;
    let rest = said.strip_prefix("tabs")?;
    match rest.trim() {
        "" => Some(false),
        rest => rest.strip_prefix(':').map(|how| how.trim() == "side"),
    }
}

/// A tab's line: `<!-- tab: Windows (os: windows) -->` is its name and the system it opens on.
fn tab_line(line: &str) -> Option<(String, Option<String>)> {
    let said = comment_of(line)?.strip_prefix("tab:")?.trim();
    if let Some((name, rest)) = said.rsplit_once('(')
        && let Some(os) = rest.trim().strip_suffix(')').and_then(|r| r.trim().strip_prefix("os:"))
    {
        return Some((name.trim().to_string(), Some(os.trim().to_lowercase())));
    }
    Some((said.to_string(), None))
}

/// This computer's system as tabs name it.
pub fn this_os() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        _ => "linux",
    }
}

/// The last line of `prose` as the web page handler names a block's run by it (`lastText`): tags taken out, then
/// `#`, `*`, `` ` ``, `_` and `>`, the last line with text left (2026-12-04: a heading's `###` was left in, so the run
/// had another name than the web app gives it).
pub fn last_text(prose: &str) -> String {
    static TAGS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"<[^>]+>").expect("pattern"));
    let clean: String = TAGS.replace_all(prose, "").chars().filter(|c| !"#*`_>".contains(*c)).collect();
    clean.trim().lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or_default().to_string()
}

#[cfg(test)]
thread_local! {
    /// How many segments were drawn on this thread, for tests that check those out of sight aren't.
    pub static SEGMENTS_DRAWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Where the tabs chosen in pages are kept, in the project's data: by page, segment and tabs, the tab's name.
const PAGE_TABS: &str = "_pageTabs";

/// How far out of sight (points above and below) a page's segments are still drawn.
const SIGHT_MARGIN: f32 = 400.0;

/// How many segments not drawn yet are drawn out of sight each frame, to learn their heights.
const MEASURED_A_FRAME: usize = 2;

/// A segment's text, hashed, which its height is kept by.
fn hash_of(segment: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    segment.hash(&mut h);
    h.finish()
}

/// A segment's height before it's drawn: a line of text for each of its lines, and its padding.
fn estimate(segment: &str, text_size: f32) -> f32 {
    segment.lines().count().max(1) as f32 * text_size * 1.6 + 32.0
}

/// How many segments' parts, or prose parts filled, a page keeps before it lets them all go.
const MOST_KEPT: usize = 1024;

/// A segment's prose, fenced code blocks and pictures or videos, in order; each block with the last line of prose
/// before it, which the web one names its run by.
pub fn parts(segment: &str) -> Vec<Part> {
    let mut out = Vec::new();
    let mut prose: Vec<&str> = Vec::new();
    // (The prose since the last code block, pictures between them included, for the block's name)
    let mut since_code: Vec<&str> = Vec::new();
    let mut lines = segment.lines().peekable();
    // (Whether the line before was a picture or video)
    let mut since_media = false;
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        let fence: String = trimmed.chars().take_while(|c| *c == '`' || *c == '~').collect();
        if fence.len() >= 3 && fence.chars().all(|c| c == fence.chars().next().unwrap_or('`')) {
            // (Web UI's ```` ```pwsh:Deploy the site ````: the language, then the block's title, its name)
            let (language, title) = fabric_ui::widgets::fence_info(&trimmed[fence.len()..]);
            let language = language.to_lowercase();
            let mut code = Vec::new();
            for inner in lines.by_ref() {
                if inner.trim_start().starts_with(&fence) && inner.trim().chars().all(|c| fence.starts_with(c)) {
                    break;
                }
                code.push(inner);
            }
            let before = if title.is_empty() { last_text(&since_code.join("\n")) } else { title };
            let text = prose.join("\n");
            if !text.trim().is_empty() {
                out.push(Part::Prose(text.trim().to_string()));
            }
            prose.clear();
            since_code.clear();
            out.push(Part::Code { language, code: code.join("\n"), before });
            since_media = false;
        } else if let Some(media) = crate::page_media::media_line(line) {
            let text = prose.join("\n");
            let after_media = prose.is_empty() && matches!(out.last(), Some(Part::Media(_) | Part::Gallery(_))) && since_media;
            if !text.trim().is_empty() {
                out.push(Part::Prose(text.trim().to_string()));
            }
            prose.clear();
            // (Lines of pictures with nothing between them are a gallery)
            match out.last_mut() {
                Some(Part::Gallery(items)) if after_media => items.push(media),
                Some(last @ Part::Media(_)) if after_media => {
                    let Part::Media(first) = std::mem::replace(last, Part::Gallery(Vec::new())) else { unreachable!() };
                    *last = Part::Gallery(vec![first, media]);
                }
                _ => out.push(Part::Media(media)),
            }
            since_media = true;
            continue;
        } else if let Some(side) = tabs_start(line) {
            // Tabs: their lines to the `<!-- /tabs -->` that ends them (tabs in them, and code, kept whole)
            let text = prose.join("\n");
            if !text.trim().is_empty() {
                out.push(Part::Prose(text.trim().to_string()));
            }
            prose.clear();
            let mut tabs: Vec<(String, Option<String>, Vec<&str>)> = Vec::new();
            let (mut depth, mut fence): (usize, Option<String>) = (1, None);
            for inner in lines.by_ref() {
                let t = inner.trim_start();
                let mark: String = t.chars().take_while(|c| *c == '`' || *c == '~').collect();
                match &fence {
                    Some(open) if t.starts_with(open.as_str()) && t.trim().chars().all(|c| open.starts_with(c)) => fence = None,
                    Some(_) => {}
                    None if mark.len() >= 3 => fence = Some(mark),
                    None if tabs_start(inner).is_some() => depth += 1,
                    None if comment_of(inner) == Some("/tabs") => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    None if depth == 1 && let Some((name, os)) = tab_line(inner) => {
                        tabs.push((name, os, Vec::new()));
                        continue;
                    }
                    None => {}
                }
                if let Some((_, _, lines)) = tabs.last_mut() {
                    lines.push(inner);
                }
            }
            out.push(Part::Tabs { side, tabs: tabs.into_iter().map(|(name, os, lines)| PageTab { name, os, parts: parts(&lines.join("\n")) }).collect() });
            since_code.clear();
            since_media = false;
        } else {
            prose.push(line);
            since_code.push(line);
            since_media = false;
        }
    }
    let text = prose.join("\n");
    if !text.trim().is_empty() {
        out.push(Part::Prose(text.trim().to_string()));
    }
    out
}

/// Whether a code block's language is PowerShell, which pages run.
pub fn runs(language: &str) -> bool {
    matches!(language, "pwsh" | "powershell" | "ps1" | "ps")
}

/// The terminal a page's script runs in, as the web page handler names it: project, page and the line before the
/// block, kept to 50 characters.
pub fn run_name(project: &str, page: &str, before: &str) -> String {
    let (mut project, mut page) = (project.to_string(), page.to_string());
    let join = |a: &str, b: &str| format!("{a}_{b}_{before}");
    if join(&project, &page).chars().count() > 50 && project.chars().count() > 18 {
        project = project.chars().take(18).collect();
    }
    if join(&project, &page).chars().count() > 50 && page.chars().count() > 18 {
        page = page.chars().take(18).collect();
    }
    join(&project, &page).chars().take(50).collect()
}

/// The PowerShell variables a script uses (`$name`), in order, as the web page handler finds them: each a page
/// variable its block's values are sent for. `$null`, `$true`, `$false` and `$_` aren't.
pub fn script_vars(script: &str) -> Vec<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\$([a-zA-Z_][a-zA-Z0-9_]*)").expect("pattern"));
    let re = &*RE;
    let mut out: Vec<String> = Vec::new();
    for found in re.captures_iter(script) {
        let name = found[1].to_string();
        if ["null", "true", "false", "_"].contains(&name.to_lowercase().as_str()) || out.contains(&name) {
            continue;
        }
        out.push(name);
    }
    out
}

/// A key as its `{PLACEHOLDER}`, as Web UI's `toSnake` then upper case make it (`gitPat` is `GIT_PAT`).
pub fn token_of(key: &str) -> String {
    let mut snake = String::new();
    for c in key.trim().chars() {
        if c.is_ascii_uppercase() {
            snake.push('_');
            snake.push(c.to_ascii_lowercase());
        } else {
            snake.push(c);
        }
    }
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"[-_ ]+").expect("pattern"));
    let collapsed = RE.replace_all(&snake, "_");
    collapsed.to_uppercase()
}

/// Prose with its `{PLACEHOLDERS}` filled in from `values` (key, value; earlier ones first), as Web UI fills a
/// page's: by each key's token, a few passes so values can hold placeholders, a missing value as nothing. The app's
/// own (`{APP_*}`, `{SESSION_*}`, `{PAGE_PATH}`) are left as written, as `withoutAppTokens` keeps them.
pub fn fill(text: &str, values: &[(String, Value)]) -> String {
    if !text.contains('{') {
        return text.to_string();
    }
    let mut tokens: HashMap<String, &Value> = HashMap::new();
    for (key, value) in values {
        tokens.entry(token_of(key)).or_insert(value);
    }
    static APP: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^(?:(?:APP|SESSION)_[A-Z0-9_]*|PAGE_PATH)$").expect("pattern"));
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\{([^{}\s]+)\}").expect("pattern"));
    let (app, re) = (&*APP, &*RE);
    let mut text = text.to_string();
    for _ in 0..5 {
        let mut replaced = false;
        let next = re
            .replace_all(&text, |c: &regex::Captures| {
                let token = &c[1];
                match tokens.get(token).filter(|_| !app.is_match(token)) {
                    Some(value) => {
                        replaced = true;
                        match value {
                            Value::Null => String::new(),
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        }
                    }
                    None => c[0].to_string(),
                }
            })
            .into_owned();
        text = next;
        if !replaced {
            break;
        }
    }
    text
}

/// A segment dragged to another place: its place now.
struct MovingSegment(usize);

/// A change to the page's segments, by the segment's place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SegmentOp {
    Delete(usize),
    MoveUp(usize),
    MoveDown(usize),
    AddAbove(usize),
    AddBelow(usize),
    Duplicate(usize),
    /// Split in two at this byte of its text.
    Split(usize, usize),
    /// Joined with the segment after it.
    MergeDown(usize),
}

/// A segment split at byte `at` of its text: what stays, and what goes into a segment after it, each without the
/// blank lines at the split. None when either would be empty, or `at` isn't in the text.
pub fn split_text(text: &str, at: usize) -> Option<(String, String)> {
    let (first, second) = (text.get(..at)?.trim_end(), text.get(at..)?.trim_start());
    (!first.is_empty() && !second.is_empty()).then(|| (first.to_string(), second.to_string()))
}

/// Two segments joined into one, a blank line between them.
pub fn merged(first: &str, second: &str) -> String {
    match (first.trim().is_empty(), second.trim().is_empty()) {
        (true, _) => second.to_string(),
        (_, true) => first.to_string(),
        _ => format!("{}\n\n{}", first.trim_end(), second.trim_start()),
    }
}

/// `text` with `markdown` (a picture's or file's, on lines of their own) added at its end.
pub fn with_appended(text: &str, markdown: &str) -> String {
    if text.trim().is_empty() { markdown.to_string() } else { format!("{}\n\n{markdown}", text.trim_end()) }
}

/// The warning shown while the page has changes that aren't saved, as the web page's by its Save.
#[cfg(not(target_os = "macos"))]
pub const UNSAVED_NOTE: &str = "This page has changes that aren't saved. They are kept, even when you leave the page, until you save (Ctrl+S) or revert them.";
#[cfg(target_os = "macos")]
pub const UNSAVED_NOTE: &str = "This page has changes that aren't saved. They are kept, even when you leave the page, until you save (Cmd+S) or revert them.";

/// Where a segment dragged onto the segment at `over` lands, from where it was (`from`): before it (`before`, the
/// pointer over its top half) or after it. None when it stays where it is.
pub fn drop_place(from: usize, over: usize, before: bool) -> Option<usize> {
    let to = match (before, from < over) {
        (true, true) => over - 1,
        (true, false) => over,
        (false, true) => over,
        (false, false) => over + 1,
    };
    (to != from).then_some(to)
}

/// The markdown of each file the services put into the project (`page_media_import`, `page_media_paste`).
fn markdown_of(placed: &Value) -> Vec<String> {
    placed.as_array().into_iter().flatten().filter_map(|p| p["markdown"].as_str().map(String::from)).collect()
}

/// Leaving the page while it has unsaved changes: where to, and whether its changes are being saved first (Save and
/// Leave), or why they couldn't be.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Leave {
    pub to: String,
    pub saving: bool,
    pub error: Option<String>,
}

/// The page as read: its file, what it holds, and what's shown now.
struct Loaded {
    id: String,
    file: String,
    /// The file's text as read, for the draft's `base`.
    base: String,
    saved: Page,
    now: Page,
    /// What each segment shown goes back to with its own Revert ("" for one added).
    segment_saved: Vec<String>,
}

enum Incoming {
    Read { id: String, file: String, text: Result<String, String> },
    /// Files of the project's `.taskproxy/` changed on disk (`project-files-changed`), as through git or an editor.
    FilesChanged(Vec<String>),
    /// The page shown, read again after its file changed on disk.
    Reread { id: String, text: String },
    Saved { text: String },
    SaveFailed(String),
    Preview { script: String, masked: String },
    Started { id: String, project: String },
    StartedThere(crate::run_on::RemoteRun),
    Note(String, &'static str),
    AiModels(Result<Vec<crate::ai::AiModel>, String>),
    Written { id: String, result: Result<String, String> },
    Trusted(usize),
    Imported { body: String, before: bool, name: String },
    ImportSaved { text: String, name: String },
    PageWritten { id: String, result: Result<String, String> },
    /// Pictures or files put into the project for the segment at `at` (pasted or dropped): their markdown, typed at
    /// the caret of its editor (`field`) when it's still edited, or added at its end.
    Placed { at: usize, field: Option<fabric_ui::Id>, markdown: Vec<String> },
    /// The project's files a file input's filter found.
    InputFiles { filter: String, files: Vec<String> },
}

/// What the page bar's Page menu asks the shell for: the page's own place in the project.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PageAction {
    New,
    Rename,
    Delete,
    ManageNavigation,
}

pub struct Pages {
    app: AppCtx,
    /// What hears its project's files change on disk.
    listener: u64,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    loaded: Option<Loaded>,
    /// The page asked for, while it's read.
    asked: Option<String>,
    /// Segments being edited.
    pub editing: BTreeSet<usize>,
    /// What the bar's last action did.
    pub note: Option<(String, &'static str)>,
    /// A script waiting for the project to be trusted, which the user is asked first (its text, the line before it,
    /// and its place), as the web page asks before running a script from a project not trusted yet.
    pub ask_trust: Option<(String, String, usize)>,
    draft_changed: Option<Instant>,
    /// Scripts filled with their values and masked, by the script.
    previews: HashMap<String, String>,
    asked_previews: BTreeSet<String>,
    /// Code blocks' tokens, by their language and text.
    highlights: crate::code_block::Highlights,
    /// What this frame fills `{PLACEHOLDERS}` with (read once a frame, not once a segment), and each segment's parts
    /// and each prose part filled as they were for it: worked out again only when the text or the values change.
    values_now: Vec<(String, Value)>,
    parts_of: HashMap<String, std::rc::Rc<Vec<Part>>>,
    /// Each segment's height as last drawn, by its text's hash: (the width it was drawn at, its height). A segment out
    /// of sight is skipped with it (or an estimate before it's first drawn), and up to `MEASURED_A_FRAME` not drawn yet
    /// are drawn each frame out of sight, so the page's height settles without one long frame.
    heights: HashMap<u64, (f32, f32)>,
    measured_now: usize,
    filled: HashMap<String, std::rc::Rc<str>>,
    /// A script just started: its run's terminal and project, for Terminals to show.
    pub started: Option<(String, String)>,
    /// A script started on another computer, for Terminals to follow.
    pub started_remote: Option<crate::run_on::RemoteRun>,
    /// Where the page's scripts run: this computer, or another with the project too.
    pub run_on: crate::run_on::RunOn,
    /// The title and subtitle are being edited.
    pub editing_title: bool,
    /// A page of the app a link in the page went to, for the shell to show.
    pub follow: Option<String>,
    /// A segment just moved by the keys, whose Edit button keeps focus.
    focus_segment: Option<usize>,
    /// The page's own variables' values, set in Variables' Page scope (or by the page's front matter), for its
    /// scripts and placeholders; gone when another page opens, as the web page's are.
    pub values: BTreeMap<String, String>,
    /// The project's files the page's file inputs list.
    input_files: inputs::Files,
    /// Write with AI for the segment edited.
    pub ai: ai_write::AiState,
    /// The page bar's Import, Export and Write with AI.
    pub bar: bar::BarState,
    /// Websites in the page, in isolated web views.
    pub sites: crate::site_view::Sites,
    /// The project the page shown is in (its id), which keeps its unsaved changes.
    project: Option<String>,
    /// A change to the page's segments chosen (Delete, Move Up, Add Below, ...), made once every segment is drawn (the
    /// list can't change while it's drawn).
    op: Option<SegmentOp>,
    /// Text to type at a segment editor's caret (pictures pasted or dropped), once it's drawn.
    inserts: Vec<(fabric_ui::Id, String)>,
    /// The page bar's Revert pressed: whether to discard the changes is asked first.
    ask_revert: bool,
    /// Leaving the page while it has unsaved changes, asked about first (Unsaved Changes).
    pub leave: Option<Leave>,
    /// A page to go to that was chosen in Unsaved Changes, which goes without asking again.
    leave_approved: Option<String>,
    /// The page's pictures and videos.
    pub media: crate::page_media::PageMedia,
    /// Each segment edited's text field, for typing at its caret.
    field_ids: HashMap<usize, fabric_ui::Id>,
    /// The segment last deleted (its place, its text and what it goes back to), which Undo Delete puts back.
    pub deleted: Option<(usize, String, String)>,
    /// A segment to put in edit with its text field focused, once it's drawn.
    focus_editor: Option<usize>,
    /// What the Page menu asked for, for the shell.
    pub page_action: Option<PageAction>,
    /// A page just made, opening next: it starts with a segment to type in.
    pub start_writing: Option<String>,
}

impl Drop for Pages {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl Pages {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Pages {
        let run_on_app = app.clone();
        let media_app = app.clone();
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        // The page shown follows its file changed on disk, as the web page did
        let listener = {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                if event != "project-files-changed" {
                    return;
                }
                let files: Vec<String> = payload["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect();
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Incoming::FilesChanged(files));
                }
                wake();
            })
        };
        Pages {
            ask_trust: None,
            app,
            listener,
            inbox,
            wake: wake.clone(),
            loaded: None,
            asked: None,
            editing: BTreeSet::new(),
            note: None,
            draft_changed: None,
            previews: HashMap::new(),
            asked_previews: BTreeSet::new(),
            highlights: crate::code_block::Highlights::new(wake.clone()),
            values_now: Vec::new(),
            parts_of: HashMap::new(),
            heights: HashMap::new(),
            measured_now: 0,
            filled: HashMap::new(),
            started: None,
            started_remote: None,
            run_on: crate::run_on::RunOn::new(run_on_app, wake.clone()),
            editing_title: false,
            follow: None,
            focus_segment: None,
            values: BTreeMap::new(),
            input_files: inputs::Files::default(),
            ai: ai_write::AiState::default(),
            bar: bar::BarState::default(),
            sites: crate::site_view::Sites::default(),
            project: None,
            op: None,
            inserts: Vec::new(),
            ask_revert: false,
            leave: None,
            leave_approved: None,
            media: crate::page_media::PageMedia::new(media_app, wake.clone()),
            field_ids: HashMap::new(),
            deleted: None,
            focus_editor: None,
            page_action: None,
            start_writing: None,
        }
    }

    /// Shows a page of `segments` whose file has `saved`, in the project open now, without reading a file.
    #[cfg(test)]
    pub fn show_for_test(&mut self, saved: Vec<String>, segments: Vec<String>) {
        let page = Page { segments: saved.clone(), ..Page::default() };
        let now = Page { segments, ..Page::default() };
        self.loaded = Some(Loaded { id: String::from("p"), file: String::from(".taskproxy/pages/p.md"), base: String::new(), saved: page, now, segment_saved: saved });
        self.project = self.open_project_id();
    }

    /// The open project's id.
    fn open_project_id(&self) -> Option<String> {
        taskproxy::shell_view::open_project(&self.app).map(|p| p.id)
    }

    /// Whether going to `path` waits for the Unsaved Changes question: the page has changes that aren't saved, in the
    /// project still open (a project closed or another opened leaves its page as it is), and `path` wasn't chosen in
    /// that question already. Asks it when so.
    pub fn ask_to_leave(&mut self, path: &str) -> bool {
        if self.leave_approved.as_deref() == Some(path) {
            self.leave_approved = None;
            return false;
        }
        if !self.changed() || self.open_project_id() != self.project {
            return false;
        }
        self.leave = Some(Leave { to: path.to_string(), ..Leave::default() });
        true
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Option<Incoming> + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Some(item) = then(result)
                && let Ok(mut inbox) = inbox.lock()
            {
                inbox.push(item);
            }
            wake();
        });
    }

    /// Shows the page `id` (a project page's route without its `/`), read from its file.
    pub fn open(&mut self, id: &str) {
        if self.loaded.as_ref().is_some_and(|l| l.id == id) || self.asked.as_deref() == Some(id) {
            return;
        }
        self.keep_draft();
        self.values.clear();
        self.input_files = inputs::Files::default();
        self.asked = Some(id.to_string());
        self.editing.clear();
        self.field_ids.clear();
        self.deleted = None;
        self.media.clear();
        self.editing_title = false;
        self.note = None;
        let (id, file) = (id.to_string(), format!(".taskproxy/pages/{id}.md"));
        self.call("get_project_file", json!({ "filePath": file }), move |result| {
            Some(Incoming::Read { id, file, text: result.map(|v| v.as_str().unwrap_or_default().to_string()) })
        });
    }

    /// The page's variables and their values, as the web page lists them for Variables: its front matter's own
    /// fields, its scripts' `$variables`, and the project's and global variables its text names as `{PLACEHOLDERS}`.
    pub fn variables(&mut self) -> Vec<(String, String)> {
        let Some(segments) = self.loaded.as_ref().map(|l| l.now.segments.clone()) else { return Vec::new() };
        let mut scripts = Vec::new();
        for segment in &segments {
            for part in every_part(&self.parts(segment)) {
                if let Part::Code { language, code, .. } = part {
                    if runs(language) {
                        scripts.extend(script_vars(code));
                    }
                    scripts.extend(inputs::variables_of(language, code));
                }
            }
        }
        let Some(loaded) = &self.loaded else { return Vec::new() };
        let mut names: Vec<String> = loaded.now.fields.iter().map(|(k, _)| k.clone()).collect();
        names.extend(scripts);
        let text = segments.join("\n\n");
        let (project, global) = taskproxy::shell_view::variable_values(&self.app);
        let mut scoped: Vec<&String> = project.keys().chain(global.keys()).collect();
        scoped.sort();
        for key in scoped {
            if text.contains(&format!("{{{}}}", token_of(key))) {
                names.push(key.clone());
            }
        }
        let mut seen = BTreeSet::new();
        names.retain(|n| seen.insert(n.clone()));
        names
            .into_iter()
            .map(|name| {
                let value = self.values.get(&name).cloned().or_else(|| loaded.now.fields.iter().find(|(k, _)| *k == name).map(|(_, v)| v.clone())).unwrap_or_default();
                (name, value)
            })
            .collect()
    }

    /// A page variable's value: set on the page, else its front matter's.
    fn page_value(&self, name: &str) -> Option<String> {
        self.values.get(name).cloned().or_else(|| self.loaded.as_ref().and_then(|l| l.now.fields.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())))
    }

    /// The page values a script is sent with: those of its `$variables` the page has.
    fn page_values(&self, script: &str) -> Value {
        let mut out = serde_json::Map::new();
        for name in script_vars(script) {
            if let Some(value) = self.page_value(&name) {
                out.insert(name, Value::String(value));
            }
        }
        Value::Object(out)
    }

    /// Sets one of the page's variables (from Variables' Page scope): its scripts' values are filled again.
    pub fn set_value(&mut self, key: &str, value: &str) {
        self.values.insert(key.to_string(), value.to_string());
        self.previews.clear();
        self.asked_previews.clear();
    }

    /// What `{PLACEHOLDERS}` in the page's prose are filled with: the page's values, then the project's, then the
    /// global ones.
    fn fill_values(&self) -> Vec<(String, Value)> {
        let (project, global) = taskproxy::shell_view::variable_values(&self.app);
        let page_on = taskproxy::shell_view::app_value(&self.app, "app-env-page-enabled") != Value::Bool(false);
        let mut out: Vec<(String, Value)> = Vec::new();
        if page_on {
            if let Some(l) = &self.loaded {
                out.extend(l.now.fields.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))));
            }
            out.splice(0..0, self.values.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))));
        }
        let mut project: Vec<(String, Value)> = project.into_iter().collect();
        project.sort_by(|a, b| a.0.cmp(&b.0));
        let mut global: Vec<(String, Value)> = global.into_iter().filter(|(k, _)| !k.starts_with("app-") && !k.starts_with("session-")).collect();
        global.sort_by(|a, b| a.0.cmp(&b.0));
        out.extend(project);
        out.extend(global);
        out
    }

    /// Reads what `{PLACEHOLDERS}` are filled with, once a frame; prose filled with other values is filled again.
    fn read_values(&mut self) {
        let values = self.fill_values();
        if values != self.values_now {
            self.values_now = values;
            self.filled.clear();
        }
    }

    /// A segment's parts, split once for its text.
    fn parts(&mut self, text: &str) -> std::rc::Rc<Vec<Part>> {
        if self.parts_of.len() > MOST_KEPT {
            self.parts_of.clear();
        }
        self.parts_of.entry(text.to_string()).or_insert_with(|| std::rc::Rc::new(parts(text))).clone()
    }

    /// Prose with its `{PLACEHOLDERS}` filled from this frame's values, filled once for them.
    fn filled(&mut self, prose: &str) -> std::rc::Rc<str> {
        if self.filled.len() > MOST_KEPT {
            self.filled.clear();
        }
        let values = &self.values_now;
        self.filled.entry(prose.to_string()).or_insert_with(|| fill(prose, values).into()).clone()
    }

    /// The page shown: its title and subtitle.
    pub fn title(&self) -> Option<(String, String)> {
        self.loaded.as_ref().map(|l| (l.now.title.clone(), l.now.subtitle.clone()))
    }

    /// Whether the page differs from its file.
    pub fn changed(&self) -> bool {
        self.loaded.as_ref().is_some_and(|l| l.now != l.saved)
    }

    fn drafts(&self) -> Value {
        taskproxy::shell_view::project_value(&self.app, "_pageDrafts").map(|(_, v)| v).unwrap_or(Value::Null)
    }

    fn receive(&mut self, item: Incoming) {
        match item {
            Incoming::FilesChanged(files) => {
                let Some(l) = &self.loaded else { return };
                if files.contains(&l.file) {
                    let (id, file) = (l.id.clone(), l.file.clone());
                    self.call("get_project_file", json!({ "filePath": file }), move |result| {
                        result.ok().map(|v| Incoming::Reread { id, text: v.as_str().unwrap_or_default().to_string() })
                    });
                }
            }
            Incoming::Reread { id, text } => {
                let Some(l) = self.loaded.as_mut().filter(|l| l.id == id && l.base != text) else { return };
                let read = page_format::parse(&text);
                if l.now == l.saved {
                    // Nothing changed here: the page is the file as it is now, scripts included
                    l.saved = read;
                    l.now = l.saved.clone();
                    l.segment_saved = l.now.segments.clone();
                    l.base = text;
                    self.editing.clear();
                } else {
                    // Changes made here are kept; Revert shows the file as it is now, and Save replaces it
                    l.saved = read;
                    l.base = text;
                    self.note = Some((String::from("This page's file changed on disk while it has unsaved changes here. Saving them replaces the file as it is now, and Revert shows the file as it is now."), "warning"));
                }
            }
            Incoming::Read { id, file, text } => {
                if self.asked.as_deref() != Some(id.as_str()) {
                    return;
                }
                self.asked = None;
                let text = match text {
                    Ok(text) => text,
                    // (A page added to the navigation has no file until it's saved: it opens empty, as the web one's)
                    Err(err) if err.contains("File not found") => String::new(),
                    Err(err) => {
                        self.note = Some((err, "danger"));
                        String::new()
                    }
                };
                let saved = page_format::parse(&text);
                let mut now = saved.clone();
                let mut segment_saved = saved.segments.clone();
                // Changes kept from before: shown, with what each goes back to
                let draft = self.drafts()[&id].clone();
                if let Some(list) = draft["segments"].as_array() {
                    now.segments = list.iter().map(|s| from_web_segment(s["md"].as_str().unwrap_or_default())).collect();
                    segment_saved = list.iter().map(|s| from_web_segment(s["saved"].as_str().unwrap_or_default())).collect();
                    if draft["base"].as_str().is_some_and(|base| base != text) {
                        self.note = Some((String::from("This page has unsaved changes from before its file changed. Saving them replaces the file as it is now, and Revert shows the file as it is now."), "warning"));
                    }
                }
                let fresh = self.start_writing.take_if(|made| *made == id).is_some() && now.segments.is_empty();
                self.loaded = Some(Loaded { id, file, base: text, saved, now, segment_saved });
                self.project = self.open_project_id();
                // A page just made: its first segment, ready to type in
                if fresh {
                    self.add(false);
                }
            }
            Incoming::Saved { text } => {
                if let Some(l) = self.loaded.as_mut() {
                    l.saved = page_format::parse(&text);
                    l.now = l.saved.clone();
                    l.segment_saved = l.now.segments.clone();
                    l.base = text;
                }
                self.forget_draft();
                self.editing.clear();
                self.note = Some((String::from("Page saved."), "success"));
                // Save and Leave: saved, so on to where it was going
                if let Some(leave) = self.leave.take_if(|l| l.saving) {
                    self.follow = Some(leave.to);
                }
            }
            Incoming::SaveFailed(err) => match self.leave.as_mut().filter(|l| l.saving) {
                Some(leave) => {
                    leave.saving = false;
                    leave.error = Some(err);
                }
                None => self.note = Some((err, "danger")),
            },
            Incoming::InputFiles { filter, files } => {
                self.input_files.0.insert(filter, Some(files));
            }
            Incoming::Preview { script, masked } => {
                self.previews.insert(script, masked);
            }
            Incoming::Started { id, project } => self.started = Some((id, project)),
            Incoming::StartedThere(run) => self.started_remote = Some(run),
            Incoming::Note(note, variant) => self.note = Some((note, variant)),
            Incoming::AiModels(result) => self.ai_models_read(result),
            Incoming::Written { id, result } => self.written(id, result),
            Incoming::Trusted(at) => self.trusted_then_write(at),
            Incoming::Imported { body, before, name } => self.imported(&body, before, &name),
            Incoming::ImportSaved { text, name } => {
                self.receive(Incoming::Saved { text });
                self.note = Some((format!("Imported {name} into this page."), "success"));
            }
            Incoming::PageWritten { id, result } => self.page_written(id, result),
            Incoming::Placed { at, field, markdown } => self.placed(at, field, markdown),
        }
    }

    /// Keeps the page's changes with the project, as the web page handler keeps them, or forgets them once there are
    /// none.
    pub fn keep_draft(&mut self) {
        self.ai.instructions.flush();
        self.draft_changed = None;
        let Some(l) = &self.loaded else { return };
        if l.now == l.saved {
            self.forget_draft();
            return;
        }
        let segments: Vec<Value> = l
            .now
            .segments
            .iter()
            .enumerate()
            .map(|(at, s)| json!({ "md": web_segment(s), "saved": l.segment_saved.get(at).map(|s| web_segment(s)).unwrap_or_default() }))
            .collect();
        let mut drafts = self.drafts();
        if !drafts.is_object() {
            drafts = json!({});
        }
        drafts[&l.id] = json!({ "segments": segments, "base": l.base });
        self.patch(json!({ "_pageDrafts": drafts }));
    }

    fn forget_draft(&mut self) {
        let Some(l) = &self.loaded else { return };
        let mut drafts = self.drafts();
        if let Some(o) = drafts.as_object_mut()
            && o.remove(&l.id).is_some()
        {
            self.patch(json!({ "_pageDrafts": drafts }));
        }
    }

    /// The project the page's changes are kept in: its own, while it's the one open (one opened since has drafts of
    /// its own).
    fn drafts_project(&self) -> Option<String> {
        self.open_project_id().filter(|open| self.project.as_ref() == Some(open))
    }

    fn patch(&self, fields: Value) {
        let Some(project) = self.drafts_project() else { return };
        let app = self.app.clone();
        taskproxy::app::spawn_ordered(async move {
            let patch = json!({ "id": project, "patch": { "set": fields }, "screen": "native-pages" });
            if let Ok(args) = Args::new(patch) {
                let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await;
            }
        });
    }

    fn changed_now(&mut self) {
        self.draft_changed = Some(Instant::now());
        let wake = self.wake.clone();
        taskproxy::app::spawn(async move {
            tokio::time::sleep(DRAFT_DELAY).await;
            wake();
        });
    }

    /// Saves the page to its file.
    pub fn save(&mut self) {
        let Some(l) = &self.loaded else { return };
        let text = page_format::write(&l.now);
        let saved = text.clone();
        self.call("save_page_file", json!({ "filePath": l.file, "contents": text }), move |result| {
            Some(match result {
                Ok(_) => Incoming::Saved { text: saved },
                Err(err) => Incoming::SaveFailed(err),
            })
        });
    }

    /// Puts the whole page back as its file has it.
    pub fn revert(&mut self) {
        if let Some(l) = self.loaded.as_mut() {
            l.now = l.saved.clone();
            l.segment_saved = l.now.segments.clone();
        }
        self.editing.clear();
        self.forget_draft();
        self.note = None;
    }

    /// Moves the segment at `from` to `to`, with what it goes back to and whether it's edited.
    pub fn move_segment(&mut self, from: usize, to: usize) {
        let Some(l) = self.loaded.as_mut() else { return };
        let count = l.now.segments.len();
        if from >= count || to >= count || from == to {
            return;
        }
        let segment = l.now.segments.remove(from);
        l.now.segments.insert(to, segment);
        if from < l.segment_saved.len() && to < l.segment_saved.len() {
            let saved = l.segment_saved.remove(from);
            l.segment_saved.insert(to, saved);
        }
        // Each segment edited stays edited where it is now
        let mut order: Vec<usize> = (0..count).collect();
        let moved = order.remove(from);
        order.insert(to, moved);
        self.editing = order.iter().enumerate().filter(|(_, old)| self.editing.contains(old)).map(|(new, _)| new).collect();
        self.changed_now();
    }

    /// Adds a segment being edited, its text field focused: at the start of the page (the top bar's Add), or at its
    /// end (the bottom bar's).
    pub fn add(&mut self, at_start: bool) {
        let end = self.loaded.as_ref().map_or(0, |l| l.now.segments.len());
        self.insert_segment(if at_start { 0 } else { end }, String::new(), String::new(), true);
    }

    /// Takes the segment at `at` out of the page, kept for Undo Delete.
    fn delete_segment(&mut self, at: usize) {
        let Some(l) = self.loaded.as_mut() else { return };
        if at >= l.now.segments.len() {
            return;
        }
        let text = l.now.segments.remove(at);
        let saved = if at < l.segment_saved.len() { l.segment_saved.remove(at) } else { String::new() };
        self.deleted = Some((at, text, saved));
        self.editing = self.editing.iter().filter(|e| **e != at).map(|e| if *e > at { e - 1 } else { *e }).collect();
        self.field_ids.clear();
        self.changed_now();
    }

    /// Puts the segment last deleted back where it was.
    pub fn undo_delete(&mut self) {
        if let Some((at, text, saved)) = self.deleted.take() {
            self.insert_segment(at, text, saved, false);
        }
    }

    /// Puts `text` in the page as a segment at `at` (`saved`: what its Revert goes back to), edited (its text field
    /// focused) when `edit`.
    fn insert_segment(&mut self, at: usize, text: String, saved: String, edit: bool) {
        let Some(l) = self.loaded.as_mut() else { return };
        let at = at.min(l.now.segments.len());
        l.now.segments.insert(at, text);
        l.segment_saved.insert(at.min(l.segment_saved.len()), saved);
        self.editing = self.editing.iter().map(|e| if *e >= at { e + 1 } else { *e }).collect();
        self.field_ids.clear();
        if edit {
            self.editing.insert(at);
            self.focus_editor = Some(at);
        }
        self.changed_now();
    }

    /// Makes a change to the segments (from a segment's editor or its menu).
    pub fn apply(&mut self, op: SegmentOp) {
        let count = self.loaded.as_ref().map_or(0, |l| l.now.segments.len());
        let text = |p: &Pages, at: usize| p.loaded.as_ref().and_then(|l| l.now.segments.get(at).cloned()).unwrap_or_default();
        match op {
            SegmentOp::Delete(at) => self.delete_segment(at),
            SegmentOp::MoveUp(at) if at > 0 && at < count => self.move_segment(at, at - 1),
            SegmentOp::MoveDown(at) if at + 1 < count => self.move_segment(at, at + 1),
            SegmentOp::AddAbove(at) => self.insert_segment(at, String::new(), String::new(), true),
            SegmentOp::AddBelow(at) => self.insert_segment(at + 1, String::new(), String::new(), true),
            SegmentOp::Duplicate(at) if at < count => {
                let copy = text(self, at);
                self.insert_segment(at + 1, copy, String::new(), false);
            }
            SegmentOp::Split(at, byte) if at < count => match split_text(&text(self, at), byte) {
                Some((first, second)) => {
                    if let Some(l) = self.loaded.as_mut() {
                        l.now.segments[at] = first;
                    }
                    self.insert_segment(at + 1, second, String::new(), true);
                }
                None => self.note = Some((String::from("Put the caret where the segment should split, between its text."), "info")),
            },
            SegmentOp::MergeDown(at) if at + 1 < count => {
                let joined = merged(&text(self, at), &text(self, at + 1));
                let Some(l) = self.loaded.as_mut() else { return };
                l.now.segments[at] = joined;
                l.now.segments.remove(at + 1);
                if at + 1 < l.segment_saved.len() {
                    l.segment_saved.remove(at + 1);
                }
                self.editing = self.editing.iter().filter(|e| **e != at + 1).map(|e| if *e > at + 1 { e - 1 } else { *e }).collect();
                self.field_ids.clear();
                self.changed_now();
            }
            _ => {}
        }
    }

    /// Puts what the clipboard holds (a picture, or files copied) into the project, for the segment at `at` whose
    /// editor's text field is `field`.
    fn paste_media(&mut self, at: usize, field: Option<fabric_ui::Id>) {
        self.call("page_media_paste", json!({}), move |result| match result {
            Ok(placed) => {
                let markdown = markdown_of(&placed);
                (!markdown.is_empty()).then_some(Incoming::Placed { at, field, markdown })
            }
            Err(err) => Some(Incoming::Note(err, "warning")),
        });
    }

    /// Copies files dropped on the page into the project, for the segment at `at` (past the end: a new one): at its
    /// editor's caret when its text field has focus (`focused`), else at its end.
    fn drop_media(&mut self, at: usize, files: Vec<std::path::PathBuf>, focused: Option<fabric_ui::Id>) {
        let field = self.field_ids.get(&at).copied().filter(|id| self.editing.contains(&at) && focused == Some(*id));
        let files: Vec<String> = files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
        self.call("page_media_import", json!({ "files": files }), move |result| match result {
            Ok(placed) => Some(Incoming::Placed { at, field, markdown: markdown_of(&placed) }),
            Err(err) => Some(Incoming::Note(err, "warning")),
        });
    }

    /// Pictures or files put into the project, into the segment at `at`: at its editor's caret while it's edited,
    /// else at its end (a heading's or line's: a segment after it; past the page's end: a new one).
    fn placed(&mut self, at: usize, field: Option<fabric_ui::Id>, markdown: Vec<String>) {
        if markdown.is_empty() {
            return;
        }
        let joined = markdown.join("\n\n");
        let names = if markdown.len() == 1 { String::from("1 file") } else { format!("{} files", markdown.len()) };
        self.note = Some((format!("Put {names} into the project's .taskproxy/media folder and this page."), "success"));
        let Some(l) = self.loaded.as_mut() else { return };
        if let Some(field) = field.filter(|id| self.editing.contains(&at) && self.field_ids.get(&at) == Some(id)) {
            self.inserts.push((field, format!("\n\n{joined}\n\n")));
            return;
        }
        match l.now.segments.get(at).map(|s| kind_of(s).0) {
            Some(0) => {
                l.now.segments[at] = with_appended(&l.now.segments[at], &joined);
                self.changed_now();
            }
            Some(_) => self.insert_segment(at + 1, joined, String::new(), false),
            None => {
                let end = l.now.segments.len();
                self.insert_segment(end, joined, String::new(), false);
            }
        }
    }

    /// The page's title changed in its file (Rename Page): taken, with any other unsaved change kept.
    pub fn renamed(&mut self, id: &str, title: &str, text: &str) {
        if let Some(l) = self.loaded.as_mut().filter(|l| l.id == id) {
            l.saved = page_format::parse(text);
            l.now.title = title.to_string();
            l.base = text.to_string();
        }
    }

    /// The page shown was deleted: it's let go without asking about changes, which went with it.
    pub fn discard(&mut self, id: &str) {
        if self.loaded.as_ref().is_some_and(|l| l.id == id) {
            self.loaded = None;
            self.editing.clear();
            self.media.clear();
            self.deleted = None;
        }
    }


    /// Follows a link in the page: one of the app's pages (`/...`) in the app, a website in the browser.
    fn link(&mut self, url: &str) {
        if url.starts_with('/') {
            self.follow = Some(url.to_string());
        } else if url.starts_with("https://") || url.starts_with("http://") || url.starts_with("mailto:") {
            self.call("open_url", json!({ "url": url }), |result| result.err().map(|err| Incoming::Note(err, "danger")));
        }
    }

    /// Runs a page's script, with its values filled in by the services.
    fn run(&mut self, script: &str, before: &str, index: usize) {
        // Page scripts come from the repository, so a project not trusted yet is asked about first (on another
        // computer, it trusts its own copy)
        let open = taskproxy::shell_view::open_project(&self.app).filter(|_| self.run_on.target().is_none());
        let trusted = taskproxy::shell_view::app_value(&self.app, "app-trusted-projects");
        if let Some(open) = &open
            && !trusted.as_array().is_some_and(|t| t.iter().any(|p| p.as_str() == Some(open.path.as_str())))
        {
            self.ask_trust = Some((script.to_string(), before.to_string(), index));
            return;
        }
        self.start_run(script, before, index, None);
    }

    /// Runs a page script; with `trust`, the project trusted first (that patch sent before the run, which Rust checks).
    fn start_run(&mut self, script: &str, before: &str, index: usize, trust: Option<Value>) {
        let project = taskproxy::shell_view::open_project(&self.app).map(|p| p.name).unwrap_or_else(|| String::from("Project"));
        let page = self.loaded.as_ref().map(|l| l.now.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| String::from("Page"));
        let last = if before.is_empty() { format!("#{index}") } else { before.to_string() };
        let name = run_name(&project, &page, &last);
        let args = json!({ "terminalId": name, "script": script, "pageValues": self.page_values(script) });
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        // On another computer that has the project open too, the block saved on its page runs there
        if let Some(target) = self.run_on.target() {
            let script = script.to_string();
            taskproxy::app::spawn(async move {
                let item = match crate::run_on::run_page_script(&app, &target, &name, &script, args["pageValues"].clone()).await {
                    Ok(run) => Incoming::StartedThere(run),
                    Err(err) => Incoming::Note(err, "warning"),
                };
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(item);
                }
                wake();
            });
            return;
        }
        taskproxy::app::spawn_ordered(async move {
            let call = |name: &'static str, args: Value| {
                let app = app.clone();
                async move { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, Args::new(args)?).await }
            };
            if let Some(trusted) = trust
                && let Err(err) = call("patch_app_data", json!({ "patch": { "set": { "app-trusted-projects": trusted } }, "screen": "native-pages" })).await
            {
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Incoming::Note(err, "danger"));
                }
                wake();
                return;
            }
            let result = call("run_page_script", args).await;
            let item = match result {
                Ok(run) => Incoming::Started {
                    id: run["id"].as_str().unwrap_or_default().to_string(),
                    project: run["projectId"].as_str().unwrap_or_default().to_string(),
                },
                Err(err) => Incoming::Note(err, "warning"),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(item);
            }
            wake();
        });
    }

    /// The question before running a script from a project not trusted yet, as the web page's.
    fn trust_ui(&mut self, ui: &mut Ui) {
        let Some((script, before, index)) = self.ask_trust.clone() else { return };
        let path = taskproxy::shell_view::open_project(&self.app).map(|p| p.path).unwrap_or_default();
        let mut open = true;
        let mut run = false;
        ui.dialog(&mut open, "Run Script From This Project?", |ui| {
            ui.wrapped_label(&format!("This script comes from the files in {path} and can do anything your user account can do. Only continue if you trust this project."));
            let mut shown = script.clone();
            ui.scroll_area("trust-script", 240.0, |ui| {
                ui.add_enabled(false, |ui| ui.text_edit_multiline(&mut shown, "The script", 6));
            });
            let (cancel, trust) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[crate::widgets::Action::new("Trust Project & Run", "primary")]);
            if cancel {
                self.ask_trust = None;
            }
            if trust[0].clicked() {
                run = true;
            }
        });
        if !open {
            self.ask_trust = None;
        }
        if run {
            self.ask_trust = None;
            let mut trusted = taskproxy::shell_view::app_value(&self.app, "app-trusted-projects").as_array().cloned().unwrap_or_default();
            trusted.push(Value::String(path));
            self.start_run(&script, &before, index, Some(Value::Array(trusted)));
        }
    }

    /// What arrived since the last frame.
    fn take_incoming(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            self.receive(item);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        // (The keymap's actions, as bound now, for drawing on its own too)
        crate::keys::apply(ui, &self.app);
        self.take_incoming();
        if self.draft_changed.is_some_and(|at| at.elapsed() >= DRAFT_DELAY) {
            self.keep_draft();
        }
        self.media.tick(ui);
        self.media.large_ui(ui);
        if let Some(note) = self.media.note.take() {
            self.note = Some((note, "warning"));
        }
        if let Some(url) = self.media.open_url.take() {
            self.link(&url);
        }
        if let Some(path) = self.media.open_in_files.take() {
            crate::files::open_in_files(&self.app, &path);
            self.follow = Some(String::from("/files"));
        }
        for (field, text) in std::mem::take(&mut self.inserts) {
            ui.insert_in_text_field(field, &text);
        }
        if self.loaded.is_none() {
            ui.weak(if self.asked.is_some() { "Reading the page…" } else { "Choose a page." });
            return;
        }
        // Ctrl+S (Cmd+S on macOS) saves, as Save does
        if ui.action("save") {
            if self.changed() {
                self.save();
            } else {
                self.note = Some((String::from("This page has no changes to save."), "info"));
            }
        }
        let page_rect = ui.max_rect();
        // The page's top bar: Add and the page's tools at the left, Revert and Save at the right, as the web page's
        self.page_bar_ui(ui, true);
        self.bar_dialogs_ui(ui);
        self.trust_ui(ui);
        self.revert_ui(ui);
        self.leave_ui(ui);
        if crate::ai::is_on(&self.app, "pages") && self.ai.models.is_none() {
            self.load_ai_models();
        }
        if self.changed() {
            crate::widgets::alert(ui, UNSAVED_NOTE, "warning", false);
        }
        if let Some((note, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &note, variant, true)
        {
            self.note = None;
        }
        // The segment last deleted, which Undo Delete puts back, by its button
        if let Some((_, text, _)) = &self.deleted {
            let first = kind_of(text).1.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("an empty segment").to_string();
            let dismiss = crate::widgets::alert(ui, &format!("Deleted a segment: {first}"), "info", true);
            let (_, undo) = crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::new("Undo Delete", "primary")]);
            if undo[0].clicked() {
                self.undo_delete();
            } else if dismiss {
                self.deleted = None;
            }
        }
        if self.editing_title {
            self.title_ui(ui);
        }
        self.read_values();
        self.measured_now = 0;
        let screen = std::cell::RefCell::new(&mut *self);
        ui.scroll_area("page", f32::INFINITY, |ui| {
            let count = screen.borrow().loaded.as_ref().map_or(0, |l| l.now.segments.len());
            for at in 0..count {
                ui.push_id(("segment", at), |ui| screen.borrow_mut().segment_ui(ui, at));
                ui.add_space(6.0);
            }
            // The bottom bar: Add at the left, Revert and Save at the right
            if count == 0 {
                ui.weak("This page has no segments yet. Click Add to write its first one, or drop pictures and videos here.");
            }
            ui.push_id("bottom-bar", |ui| screen.borrow_mut().page_bar_ui(ui, false));
        });
        // Segments not measured yet out of sight: drawn a few a frame, the next frame at once
        if self.measured_now >= MEASURED_A_FRAME {
            ui.request_repaint();
        }
        // Files dropped on the page but on no segment: into the one segment edited, or a new one at the end
        let files = ui.take_dropped_files(page_rect);
        if !files.is_empty() {
            let at = match (self.editing.len(), self.editing.first()) {
                (1, Some(at)) => *at,
                _ => usize::MAX,
            };
            let focused = ui.ctx().focused();
            self.drop_media(at, files, focused);
        }
        // (Taken out once every segment is drawn: the list can't change while it's drawn)
        if let Some(op) = self.op.take() {
            self.apply(op);
        }
    }

    /// One of the page's bars, as the web page's: Add (at the start of the page from the top bar, at its end from
    /// the bottom one), the top bar's tools, then at the right Revert (while there are changes) and Save.
    fn page_bar_ui(&mut self, ui: &mut Ui, top: bool) {
        let changed = self.changed();
        let save = crate::widgets::Action::new("Save", "primary").enabled(changed);
        let actions = if changed { vec![crate::widgets::Action::new("Revert", "warning"), save] } else { vec![save] };
        let (_, pressed) = crate::widgets::action_row(
            ui,
            |ui| {
                let r = crate::widgets::button(ui, "Add", "secondary");
                ui.tooltip(&r, if top { "Add a segment at the start of the page" } else { "Add a segment at the end of the page" });
                if r.clicked() {
                    self.add(top);
                }
                if top {
                    self.bar_tools_ui(ui);
                    self.run_on.ui(ui, "Run scripts on");
                }
            },
            &actions,
        );
        if changed {
            ui.tooltip(&pressed[0], "Discard every unsaved change to this page");
        }
        ui.tooltip(pressed.last().expect("Save"), if changed { "Save Page" } else { "This page has no changes to save" });
        if changed && pressed[0].clicked() {
            self.ask_revert = true;
        }
        if pressed.last().is_some_and(|r| r.clicked()) {
            self.save();
        }
    }

    /// Revert This Page?, asked before the page's unsaved changes are discarded, since they can't be brought back.
    fn revert_ui(&mut self, ui: &mut Ui) {
        if !self.ask_revert {
            return;
        }
        let mut open = true;
        let mut revert = false;
        ui.dialog(&mut open, "Revert This Page?", |ui| {
            ui.wrapped_label("Every change to this page that isn't saved is discarded, and the page shows as it is saved.");
            let (keep, go) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Keep Changes"), &[crate::widgets::Action::new("Revert", "warning")]);
            if keep {
                self.ask_revert = false;
            }
            revert = go[0].clicked();
        });
        if !open {
            self.ask_revert = false;
        }
        if revert {
            self.ask_revert = false;
            self.revert();
            self.note = Some((String::from("Reverted this page to how it is saved."), "success"));
        }
    }

    /// Unsaved Changes, asked before leaving the page while it has changes that aren't saved: stay, leave them kept
    /// for later, or save them and go.
    fn leave_ui(&mut self, ui: &mut Ui) {
        let Some(leave) = self.leave.clone() else { return };
        let mut open = true;
        let (mut stay, mut without, mut save) = (false, false, false);
        ui.dialog(&mut open, "Unsaved Changes", |ui| {
            ui.wrapped_label("This page has changes that aren't saved. Save them before leaving?");
            ui.wrapped_label("Leaving without saving keeps them here, unsaved, for when you come back.");
            if let Some(err) = &leave.error {
                crate::widgets::alert(ui, err, "danger", false);
            }
            let (s, pressed) = crate::widgets::action_row(
                ui,
                |ui| crate::widgets::dialog_cancel(ui, "Stay on Page"),
                &[crate::widgets::Action::new("Leave Without Saving", "secondary").enabled(!leave.saving), crate::widgets::Action::new("Save and Leave", "primary").enabled(!leave.saving)],
            );
            stay = s;
            without = pressed[0].clicked();
            save = pressed[1].clicked();
        });
        if stay || !open {
            self.leave = None;
        } else if without {
            // Kept with the project, for when the page is shown again
            self.keep_draft();
            self.leave = None;
            self.leave_approved = Some(leave.to.clone());
            self.follow = Some(leave.to);
        } else if save {
            self.leave = Some(Leave { saving: true, error: None, ..leave });
            self.save();
        }
    }

    /// The title and subtitle, edited above the page.
    fn title_ui(&mut self, ui: &mut Ui) {
        let Some(l) = self.loaded.as_mut() else { return };
        let mut edited = false;
        edited |= ui.text_edit(&mut l.now.title, "Page Title").changed();
        edited |= ui.text_edit(&mut l.now.subtitle, "Page Subtitle").changed();
        if crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::plain("Done")]).1[0].clicked() {
            self.editing_title = false;
        }
        if edited {
            self.changed_now();
        }
    }

    /// A segment: its tools down its left, and its markdown shown, or edited beside what it shows.
    fn segment_ui(&mut self, ui: &mut Ui, at: usize) {
        let Some(l) = self.loaded.as_ref() else { return };
        let segment = l.now.segments[at].clone();
        let saved = l.segment_saved.get(at).cloned().unwrap_or_default();
        let editing = self.editing.contains(&at);
        let changed = segment != saved;
        let theme = ui.theme().clone();
        let tools_w = 36.0;
        let start = ui.cursor();
        let width = ui.available_width();
        let body = Rect::from_min_max(vec2(start.x + tools_w + 8.0, start.y), vec2(start.x + width, ui.max_rect().max.y));
        let dragged = ui.drag_payload::<MovingSegment>().map(|m| m.0);
        // Out of sight (with a margin), and not being edited, moved or focused: skipped at its height as last drawn,
        // or estimated before it's drawn (one not drawn yet is, a few a frame, so the page's height settles)
        let key = hash_of(&segment);
        let known = self.heights.get(&key).copied();
        let height_now = known.map(|(_, h)| h).unwrap_or_else(|| estimate(&segment, ui.theme().text_size));
        let near = Rect::from_min_size(start, vec2(width, height_now)).intersect(&ui.clip_rect().expand(SIGHT_MARGIN)).is_positive();
        let measure = known.is_none_or(|(w, _)| w != width) && self.measured_now < MEASURED_A_FRAME;
        let keep = editing || dragged == Some(at) || self.focus_segment == Some(at);
        let skip = !near && !keep && !measure;
        if !near && !keep && measure {
            self.measured_now += 1;
        }
        let mut b = ui.child_ui(body, Direction::Vertical);
        if skip {
            // (Its text still there for a screen reader, which can ask to see it)
            let rect = Rect::from_min_size(body.min, vec2(body.width(), height_now));
            let id = b.make_id(("segment-text", at));
            let r = b.interact(rect, id, Sense::HOVER);
            let (_, text) = kind_of(&segment);
            b.access(&r, Role::Group, &text);
            b.reserve(rect);
        } else if editing {
            let half = (body.width() - 8.0) / 2.0;
            let edit_rect = Rect::from_min_max(body.min, vec2(body.min.x + half, body.max.y));
            let mut e = b.child_ui(edit_rect, Direction::Vertical);
            self.editor_ui(&mut e, at);
            let used = e.used_rect();
            drop(e);
            let shown_rect = Rect::from_min_max(vec2(body.min.x + half + 8.0, body.min.y), body.max);
            let mut s = b.child_ui(shown_rect, Direction::Vertical);
            self.shown_ui(&mut s, at);
            let used2 = s.used_rect();
            drop(s);
            b.reserve(Rect::from_min_max(body.min, vec2(body.max.x, used.max.y.max(used2.max.y))));
        } else {
            self.shown_ui(&mut b, at);
        }
        let used = b.used_rect();
        drop(b);
        let height = (used.max.y - start.y).max(tools_w);
        if !skip {
            self.heights.insert(key, (width, height));
            if self.heights.len() > MOST_KEPT {
                self.heights.clear();
            }
        }
        // The tools: Edit, and Revert while it's edited
        let info = crate::widgets::color(ui, "info").unwrap_or(theme.accent);
        let edit = Rect::from_min_size(start, vec2(tools_w, if editing { (height - 4.0) / 2.0 } else { height }));
        let id = ui.make_id(("edit", at));
        let r = ui.interact(edit, id, Sense::CLICK);
        ui.paint_rect(edit, if r.hovered { fabric_ui::widgets::mix(info, Color::WHITE, 0.85) } else { info }, theme.radius);
        if changed {
            let warn = crate::widgets::color(ui, "warning").unwrap_or(theme.accent);
            ui.paint_rect(Rect::from_min_size(edit.min, vec2(3.0, edit.height())), warn, 0.0);
        }
        let side = 20.0;
        crate::icons::paint(ui, "pencil", Rect::from_min_size(vec2(edit.center().x - side / 2.0, edit.min.y + 8.0), vec2(side, side)), Color::WHITE);
        ui.access(&r, Role::Button, "Edit segment").context_menu = true;
        ui.tooltip(&r, "Edit segment. Drag, or press Alt+Up or Alt+Down, to move it. Right-click for more");
        // Its menu: what its editor's bar does, for a segment not being edited too
        let count = self.loaded.as_ref().map_or(0, |l| l.now.segments.len());
        let menu = ui.context_menu(&r, |ui| {
            let mut chosen = None;
            for (label, op, on) in [
                ("Add Above", SegmentOp::AddAbove(at), true),
                ("Add Below", SegmentOp::AddBelow(at), true),
                ("Duplicate", SegmentOp::Duplicate(at), true),
                ("Move Up", SegmentOp::MoveUp(at), at > 0),
                ("Move Down", SegmentOp::MoveDown(at), at + 1 < count),
                ("Merge Down", SegmentOp::MergeDown(at), at + 1 < count),
                ("Delete", SegmentOp::Delete(at), true),
            ] {
                if ui.add_enabled(on, |ui| ui.menu_item(label)).clicked() {
                    chosen = Some(op);
                }
            }
            chosen
        });
        if let Some(Some(op)) = menu {
            self.op = Some(op);
        }
        if self.focus_segment == Some(at) {
            self.focus_segment = None;
            ui.ctx().request_focus(id);
        }
        // Moved by dragging its Edit button onto another segment, or by Alt+Up and Alt+Down on it: while it's dragged
        // it stays where it was, dimmed, its first line following the pointer
        if ui.drag_source(&r, MovingSegment(at)) {
            ghost_ui(ui, &segment);
        }
        if r.has_focus {
            if at > 0 && ui.action("list.moveUp") {
                self.move_segment(at, at - 1);
                self.focus_segment = Some(at - 1);
            } else if at + 1 < self.loaded.as_ref().map_or(0, |l| l.now.segments.len()) && ui.action("list.moveDown") {
                self.move_segment(at, at + 1);
                self.focus_segment = Some(at + 1);
            }
        }
        // Over another segment: a dashed line across the page where the one dragged would land, before it (its top
        // half) or after it
        let whole = Rect::from_min_size(start, vec2(width, height));
        if dragged.is_some_and(|from| from != at)
            && ui.drag_hovering::<MovingSegment>(whole)
            && let (Some(from), Some(p)) = (dragged, ui.pointer())
        {
            let before = p.y < whole.center().y;
            if let Some(to) = drop_place(from, at, before) {
                let color = crate::widgets::color(ui, "primary").unwrap_or(theme.accent);
                // (In the gap between segments, as the web page's)
                let y = if before { whole.min.y - 3.0 } else { whole.max.y + 3.0 };
                ui.paint_dashed_stroke(Rect::from_min_max(vec2(whole.min.x, y - 1.0), vec2(whole.max.x, y + 1.0)), color, 0.0, 1.0);
                if ui.drop_target_unmarked::<MovingSegment>(whole).is_some() {
                    self.move_segment(from, to);
                }
            }
        }
        if r.clicked() {
            if editing {
                self.editing.remove(&at);
            } else {
                self.editing.insert(at);
            }
        }
        if editing {
            let undo = Rect::from_min_size(vec2(start.x, edit.max.y + 4.0), vec2(tools_w, (height - 4.0) / 2.0));
            let id = ui.make_id(("undo", at));
            let ur = ui.interact(undo, id, if changed { Sense::CLICK } else { Sense::HOVER });
            let warn = crate::widgets::color(ui, "warning").unwrap_or(theme.accent);
            ui.paint_rect(undo, if changed { warn } else { warn.alpha(0.4) }, theme.radius);
            crate::icons::paint(ui, "circle_arrow|rotate:180|bordered|inverted|theme:warning", Rect::from_min_size(vec2(undo.center().x - side / 2.0, undo.min.y + 8.0), vec2(side, side)), Color::WHITE);
            ui.access(&ur, Role::Button, "Revert segment");
            ui.tooltip(&ur, if changed { "Put this segment back as it is saved" } else { "This segment has no changes to revert" });
            if changed && ur.clicked() {
                if let Some(l) = self.loaded.as_mut() {
                    l.now.segments[at] = saved;
                }
                self.changed_now();
            }
        }
        if dragged == Some(at) {
            let dim = ui.theme().panel_bg.alpha(0.6);
            ui.paint_rect(whole, dim, 0.0);
        }
        // Files dropped on it from a file manager: put into the project, and into it
        let files = ui.take_dropped_files(whole);
        if !files.is_empty() {
            let focused = ui.ctx().focused();
            self.drop_media(at, files, focused);
        }
        ui.reserve(Rect::from_min_max(start, vec2(start.x + width, start.y + height)));
    }

    /// The segment edited: its type and its bar (Move Up and Down, Add Below, Duplicate, Split at the caret, Merge
    /// Down, Delete), then its text. Ctrl+V with a picture or files copied puts them into the project and their
    /// markdown at the caret.
    fn editor_ui(&mut self, ui: &mut Ui, at: usize) {
        let count = self.loaded.as_ref().map_or(0, |l| l.now.segments.len());
        let Some((mut kind, mut text)) = self.loaded.as_ref().map(|l| kind_of(&l.now.segments[at])) else { return };
        let field = self.field_ids.get(&at).copied();
        let mut edited = false;
        let mut op = None;
        ui.horizontal_wrapped(|ui| {
            let r = ui.segmented(&mut kind, &TYPES);
            ui.tooltip(&r, "Segment type");
            edited |= r.changed();
        });
        ui.horizontal_wrapped(|ui| {
            let caret = field.and_then(|id| ui.text_field_caret(id)).map(|(caret, _)| caret);
            for (label, theme, tip, chosen, on) in [
                ("Move Up", "secondary", "Move this segment up (Alt+Up on its pencil)", SegmentOp::MoveUp(at), at > 0),
                ("Move Down", "secondary", "Move this segment down (Alt+Down on its pencil)", SegmentOp::MoveDown(at), at + 1 < count),
                ("Add Below", "secondary", "Add a segment after this one", SegmentOp::AddBelow(at), true),
                ("Duplicate", "secondary", "Add a copy of this segment after it", SegmentOp::Duplicate(at), true),
                ("Split", "secondary", "Split this segment in two at the caret", SegmentOp::Split(at, caret.unwrap_or(0)), kind == 0 && caret.is_some()),
                ("Merge Down", "secondary", "Join the segment after this one into it", SegmentOp::MergeDown(at), at + 1 < count),
                ("Delete", "danger", "Delete this segment (Undo Delete brings it back)", SegmentOp::Delete(at), true),
            ] {
                let r = ui.add_enabled(on, |ui| crate::widgets::button(ui, label, theme));
                ui.tooltip(&r, tip);
                if r.clicked() {
                    op = Some(chosen);
                }
            }
        });
        // (The paste shortcut, before the field takes it: a picture or files copied go into the project)
        let pasting = field.is_some_and(|id| ui.ctx().focused() == Some(id)) && ui.modifiers().command && !ui.modifiers().alt && ui.key_pressed(fabric_ui::Key::V);
        match kind {
            1..=6 => edited |= ui.text_edit(&mut text, "Heading text").changed(),
            7 => {}
            _ => {
                let rows = text.lines().count().clamp(6, 30);
                let r = crate::widgets::message_field(ui, &mut text, None, "Segment content", rows, "");
                edited |= r.changed();
                self.field_ids.insert(at, r.id);
                ui.tooltip(&r, "Paste a picture, or drop pictures and videos here, to put them into the page");
                if self.focus_editor == Some(at) {
                    self.focus_editor = None;
                    ui.ctx().request_focus(r.id);
                }
            }
        }
        if pasting {
            self.paste_media(at, field);
        }
        if op.is_some() {
            self.op = op;
        }
        if edited
            && let Some(l) = self.loaded.as_mut()
        {
            l.now.segments[at] = segment_of(kind, &text);
            self.changed_now();
        }
        self.ai_ui(ui, at);
    }

    /// The segment shown: its markdown, a heading or a line, and its code blocks with Copy (and Run, for PowerShell).
    fn shown_ui(&mut self, ui: &mut Ui, at: usize) {
        #[cfg(test)]
        SEGMENTS_DRAWN.with(|n| n.set(n.get() + 1));
        let Some(l) = self.loaded.as_ref() else { return };
        let segment = l.now.segments[at].clone();
        let (kind, text) = kind_of(&segment);
        match kind {
            7 => {
                ui.separator();
                return;
            }
            // Headings bold in the theme's heading font and the text's colour, never with the theme's heading mark
            // (Erik, 2026-12-06: text is black or white, never a decorative colour such as a pink heading)
            1..=6 => {
                crate::webui_md::markdown_ui(ui, &segment);
                return;
            }
            _ => {}
        }
        if text.is_empty() {
            ui.weak("Empty segment.");
            return;
        }
        let mut index = 0;
        let page_key = format!("page:{}#{at}", l.id);
        let found = self.parts(&text);
        // (In the theme's segment look, see-through, Web UI's 1.5 × padding inside, as the web page's segments)
        let mut tab_sets = 0;
        ui.segment(12.0, |ui| self.parts_ui(ui, &found, &page_key, &mut index, &mut tab_sets));
    }

    /// A segment's parts drawn in order, `index` numbering its code blocks and `tab_sets` its tabs.
    fn parts_ui(&mut self, ui: &mut Ui, found: &[Part], page_key: &str, index: &mut usize, tab_sets: &mut usize) {
        for part in found.iter() {
            match part {
                // (With Web UI's elements it holds drawn, as Files' Preview draws a page file: one renderer)
                Part::Prose(prose) => {
                    let filled = self.filled(prose);
                    if let Some(url) = crate::webui_md::prose_ui(ui, page_key, &filled, crate::webui_md::Reading::WEB) {
                        self.link(&url);
                    }
                }
                Part::Code { language, code, before } => {
                    *index += 1;
                    let at = *index;
                    ui.push_id(("code", at), |ui| self.code_ui(ui, language, code, before, at));
                }
                Part::Media(media) => ui.push_id(("media", &media.path), |ui| self.media.ui(ui, media)),
                Part::Gallery(items) => ui.push_id(("gallery", &items[0].path), |ui| self.media.gallery_ui(ui, items)),
                Part::Tabs { side, tabs } => {
                    *tab_sets += 1;
                    let key = format!("{page_key}#tabs{tab_sets}");
                    ui.push_id(("tabs", *tab_sets), |ui| self.tabs_ui(ui, &key, *side, tabs, index, tab_sets));
                }
            }
        }
    }

    /// Tabs: the one last chosen on this page (kept with the project), else the one for this computer's system,
    /// else the first; across the top, or down the side.
    fn tabs_ui(&mut self, ui: &mut Ui, key: &str, side: bool, tabs: &[PageTab], index: &mut usize, tab_sets: &mut usize) {
        if tabs.is_empty() {
            return;
        }
        let names: Vec<&str> = tabs.iter().map(|t| t.name.as_str()).collect();
        let kept = taskproxy::shell_view::project_value(&self.app, PAGE_TABS).and_then(|(_, v)| v[key].as_str().map(String::from));
        let mut chosen = kept
            .and_then(|name| names.iter().position(|n| *n == name))
            .or_else(|| tabs.iter().position(|t| t.os.as_deref() == Some(this_os())))
            .unwrap_or_else(|| crate::webui_md::os_tab(names.iter().copied()));
        let shown = chosen.min(tabs.len() - 1);
        // (Code blocks and tabs are numbered in the page's order, those in tabs not shown included, so a block keeps
        // its number, and its run's name, whichever tab shows)
        let count = |tabs: &[PageTab], code: bool| tabs.iter().flat_map(|t| every_part(&t.parts)).filter(|p| if code { matches!(p, Part::Code { .. }) } else { matches!(p, Part::Tabs { .. }) }).count();
        let (mut at, mut sets) = (*index + count(&tabs[..shown], true), *tab_sets + count(&tabs[..shown], false));
        if side {
            ui.horizontal(|ui| {
                let w = names.iter().map(|n| ui.layout_text(n, ui.theme().text_size, None).size.x).fold(0.0, f32::max) + 32.0;
                ui.vertical_sized(w.min(ui.available_width() * 0.4), |ui| {
                    for (k, name) in names.iter().enumerate() {
                        if ui.selectable(k == shown, name).clicked() {
                            chosen = k;
                        }
                    }
                });
                let w = ui.available_width();
                ui.vertical_sized(w, |ui| self.parts_ui(ui, &tabs[shown].parts, key, &mut at, &mut sets));
            });
        } else {
            ui.tabs(&mut chosen, &names);
            self.parts_ui(ui, &tabs[shown].parts, key, &mut at, &mut sets);
        }
        *index += count(tabs, true);
        *tab_sets += count(tabs, false);
        if chosen != shown {
            self.keep_tab(key, names[chosen.min(names.len() - 1)]);
        }
    }

    /// Keeps the tab chosen in a page's tabs with the open project.
    fn keep_tab(&self, key: &str, name: &str) {
        let Some((id, mut kept)) = taskproxy::shell_view::project_value(&self.app, PAGE_TABS) else { return };
        if !kept.is_object() {
            kept = json!({});
        }
        kept[key] = json!(name);
        self.call("patch_project_data", json!({ "id": id, "patch": { "set": { PAGE_TABS: kept } }, "screen": "native-pages" }), |_| None);
    }

    /// A code block, as the web page draws one: a bar with Copy (and Run for PowerShell) and its language, over the
    /// code, highlighted. A PowerShell block shows its values filled in and masked, as they'll run.
    fn code_ui(&mut self, ui: &mut Ui, language: &str, code: &str, before: &str, index: usize) {
        // A field for a page variable
        if language == "taskproxy-input" {
            self.input_ui(ui, code);
            return;
        }
        // Another markdown file, drawn in its place
        if language == "taskproxy-include" {
            let page = self.loaded.as_ref().map(|l| l.id.clone()).unwrap_or_default();
            if let Some(url) = self.media.include_ui(ui, code, &format!("{page}#{index}")) {
                self.link(&url);
            }
            return;
        }
        // A website, in the isolated web view
        if language == "taskproxy-website" {
            let settings = crate::site_view::block_settings(code);
            let url = settings.get("url").cloned().unwrap_or_default();
            let height = settings.get("height").and_then(|h| h.trim_end_matches("px").parse::<f32>().ok()).unwrap_or(480.0).clamp(160.0, 2000.0);
            let page = self.loaded.as_ref().map(|l| l.id.clone()).unwrap_or_default();
            if crate::site_view::allowed(&url) {
                let data = crate::site_view::data_name(&self.app);
                self.sites.ui(ui, &format!("{page}#{index}#{url}"), &url, height, &data);
            } else {
                ui.weak("This website block needs a url: setting with an http or https address.");
            }
            return;
        }
        let theme = ui.theme().clone();
        let runs_here = runs(language);
        let shown = if runs_here {
            match self.previews.get(code) {
                Some(masked) => masked.clone(),
                None => {
                    if self.asked_previews.insert(code.to_string()) {
                        let script = code.to_string();
                        self.call("page_script_preview", json!({ "script": script, "pageValues": self.page_values(&script) }), move |result| {
                            result.ok().and_then(|v| v.as_str().map(String::from)).map(|masked| Incoming::Preview { script, masked })
                        });
                    }
                    code.to_string()
                }
            }
        } else {
            code.to_string()
        };
        let mut run = false;
        let copy = crate::code_block::bar(ui, "", language, "Copy code", |row| {
            if runs_here {
                let label = format!("Run script: {}", if before.is_empty() { format!("#{index}") } else { before.to_string() });
                run = crate::icons::button_tip(row, "play", theme.row_height, &label, "Run Script").clicked();
            }
        });
        if copy {
            let shown = shown.clone();
            self.call("copy_text", json!({ "text": shown }), |result| result.err().map(|err| Incoming::Note(err, "danger")));
        }
        if run {
            self.run(code, before, index);
        }
        // The code, highlighted as Files highlights it
        let tokens = self.highlights.tokens(&crate::code_block::block_path(language), &shown);
        crate::code_block::lines(ui, &shown, tokens, false);
    }
}

/// What follows the pointer while a segment is dragged: the pencil and its first line (ended with "…" past 240
/// points), as the Nav Manager's ghost.
fn ghost_ui(ui: &mut Ui, segment: &str) {
    let (_, text) = kind_of(segment);
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Empty segment").to_string();
    ui.drag_ghost(move |ui| {
        let theme = ui.theme().clone();
        let (galley, _) = ui.layout_text_fitted(&line, theme.text_size, 240.0);
        let side = 20.0;
        let h = galley.size.y.max(side);
        let rect = ui.allocate(vec2(side + 6.0 + galley.size.x, h));
        crate::icons::paint(ui, "pencil", Rect::from_min_size(vec2(rect.min.x, rect.center().y - side / 2.0), vec2(side, side)), theme.text);
        ui.paint_galley(vec2(rect.min.x + side + 6.0, rect.center().y - galley.size.y / 2.0), &galley, theme.text);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::Harness;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A long page draws only the segments in sight (and a margin), the rest skipped at their heights, a few measured
    /// each frame out of sight until all are; scrolling still reaches the last segment, drawn once it's in sight
    /// (2026-12-06: a 47-segment page drew every segment every frame, and its first frame took 50 ms).
    #[test]
    fn a_long_page_draws_only_what_is_in_sight_and_still_scrolls_to_its_end() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let pages = Rc::new(RefCell::new(Pages::new(app, Arc::new(|| {}))));
        let segments: Vec<String> = (0..80).map(|n| format!("Segment {n} of the long page.\n\nWith a second line of words.")).collect();
        pages.borrow_mut().show_for_test(segments.clone(), segments.clone());
        let drawn = pages.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(900.0, 800.0));
        let count = || SEGMENTS_DRAWN.with(|n| n.get());
        let before = count();
        harness.step();
        assert!(count() - before < 30, "the first frame drew {} of 80 segments", count() - before);
        assert!(harness.query(Role::Paragraph, "Segment 0 of the long page.").is_some());
        // (Every segment measured, a few a frame)
        let unmeasured = |p: &Pages| segments.iter().any(|s| !p.heights.contains_key(&hash_of(s)));
        for _ in 0..100 {
            if !unmeasured(&pages.borrow()) {
                break;
            }
            harness.step();
        }
        assert!(!unmeasured(&pages.borrow()), "every segment measured");
        let before = count();
        harness.step();
        assert!(count() - before < 30, "a frame drew {} of 80 segments", count() - before);
        assert!(harness.query(Role::Paragraph, "Segment 79 of the long page.").is_none(), "the last isn't drawn out of sight");
        assert!(harness.query(Role::Group, "Segment 79 of the long page.\n\nWith a second line of words.").is_some(), "its text is there for a screen reader");
        for _ in 0..300 {
            if harness.query(Role::Paragraph, "Segment 79 of the long page.").is_some_and(|n| n.rect.max.y <= 800.0) {
                break;
            }
            harness.scroll_at(vec2(450.0, 400.0), vec2(0.0, -200.0));
        }
        let last = harness.get(Role::Paragraph, "Segment 79 of the long page.");
        assert!(last.rect.min.y >= 0.0 && last.rect.max.y <= 800.0, "scrolled to the last segment: {:?}", last.rect);
    }

    /// A page draws its text and code at once, reading each segment's markdown once however often it's drawn, and
    /// highlighting its code off the window's thread, the code plain until then (2026-12-06: every frame read each
    /// segment's markdown again, and the first highlighted every block on the window's thread).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_reads_its_markdown_once_and_highlights_its_code_off_the_windows_thread() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let pages = Rc::new(RefCell::new(Pages::new(app, Arc::new(|| {}))));
        let segments = vec![String::from("Read **once** here.\n\n```rust\nfn drawn_plain_first() {}\n```"), String::from("More words, read once.")];
        pages.borrow_mut().show_for_test(segments.clone(), segments);
        let drawn = pages.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(900.0, 800.0));
        let (read, highlighted) = (crate::webui_md::MARKDOWN_READ.with(|n| n.get()), crate::code_block::HIGHLIGHTED_HERE.with(|n| n.get()));
        harness.step();
        assert!(harness.query(Role::Paragraph, "More words, read once.").is_some());
        assert!(harness.tree().dump().contains("fn drawn_plain_first"), "the code shows before it's highlighted");
        let first = crate::webui_md::MARKDOWN_READ.with(|n| n.get()) - read;
        for _ in 0..5 {
            harness.step();
        }
        assert_eq!(crate::webui_md::MARKDOWN_READ.with(|n| n.get()) - read, first, "read once, not every frame");
        tokio::time::timeout(Duration::from_secs(10), async {
            while !pages.borrow_mut().highlights.ready() {
                harness.step();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("highlighted");
        harness.step();
        assert_eq!(crate::code_block::HIGHLIGHTED_HERE.with(|n| n.get()), highlighted, "nothing highlighted on the window's thread");
    }

    /// The page shown follows its file changed on disk (through git, an editor or Claude), so a script run from it is
    /// the file's as it is now; with changes made here, they're kept and it says the file changed (2026-12-07: a page
    /// kept the text it was opened with, and its Publish script ran an old list of crates).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_page_shown_follows_its_file_changed_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        let file = ".taskproxy/pages/p.md";
        std::fs::write(root.join(file), "# Old\n\nThe old list.\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let mut pages = Pages::new(app.clone(), Arc::new(|| {}));
        pages.open("p");
        let text = |pages: &Pages| pages.loaded.as_ref().map(|l| l.now.segments.join("\n")).unwrap_or_default();
        let settle = |pages: &mut Pages, done: &dyn Fn(&Pages) -> bool| {
            let started = std::time::Instant::now();
            while !done(pages) && started.elapsed() < Duration::from_secs(10) {
                pages.take_incoming();
                std::thread::yield_now();
            }
        };
        settle(&mut pages, &|p| text(p).contains("The old list."));
        std::fs::write(root.join(file), "# New\n\nThe new list.\n").unwrap();
        taskproxy::shell_view::testing::send_event(&app, "project-files-changed", json!({ "root": path, "files": [file] }));
        settle(&mut pages, &|p| text(p).contains("The new list."));
        assert!(text(&pages).contains("The new list."), "{}", text(&pages));
        assert!(!pages.changed());
        // Changes made here stay, and it says the file changed
        if let Some(l) = pages.loaded.as_mut() {
            l.now.segments[0] = String::from("Typed here.");
        }
        std::fs::write(root.join(file), "# Newer\n\nThe newest list.\n").unwrap();
        taskproxy::shell_view::testing::send_event(&app, "project-files-changed", json!({ "root": path, "files": [file] }));
        settle(&mut pages, &|p| p.loaded.as_ref().is_some_and(|l| l.base.contains("newest")));
        assert_eq!(pages.loaded.as_ref().map(|l| l.now.segments[0].clone()).as_deref(), Some("Typed here."));
        assert!(pages.note.as_ref().is_some_and(|(n, _)| n.contains("changed on disk")));
    }

    /// Page scripts come from the repository: one from a project not trusted yet is asked about first, as the web
    /// page does, and runs only once the project is trusted (2026-12-04: the native page only said it wasn't).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_script_from_a_project_not_trusted_asks_first_and_trusting_it_runs_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        std::fs::create_dir_all(&root).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        // (PowerShell played)
        let runs = crate::testing::play_pwsh(&app, |_, _| 0);
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_project_data", Args::new(json!({ "project": { "name": "P", "path": path } })).unwrap()).await.unwrap();
        let pages = Rc::new(RefCell::new(Pages::new(app.clone(), Arc::new(|| {}))));
        let page = Page { title: String::from("Dev"), segments: vec![String::from("Run it:\n\n```pwsh\nWrite-Host hi\n```")], ..Page::default() };
        pages.borrow_mut().loaded = Some(Loaded { id: String::from("p"), file: String::from("f"), base: String::new(), saved: page.clone(), now: page, segment_saved: vec![String::new()] });
        let drawn = pages.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(900.0, 700.0)).step();
        harness.click(Role::Button, "Run script: Run it:").step();
        harness.step();
        harness.get(Role::Dialog, "Run Script From This Project?");
        harness.click(Role::Button, "Cancel").step();
        assert!(pages.borrow().ask_trust.is_none());
        assert!(taskproxy::shell_view::app_value(&app, "app-trusted-projects").is_null());
        harness.click(Role::Button, "Run script: Run it:").step();
        harness.step();
        harness.click(Role::Button, "Trust Project & Run").step();
        tokio::time::timeout(Duration::from_secs(10), async {
            while !taskproxy::shell_view::app_value(&app, "app-trusted-projects").as_array().is_some_and(|t| t.iter().any(|p| p.as_str() == Some(path.as_str()))) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the project trusted");
        // And the block runs
        tokio::time::timeout(Duration::from_secs(10), async {
            while !runs.lock().unwrap().iter().any(|r| r.script.contains("Write-Host hi")) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the block ran");
    }

    /// Run on another computer sends the page's block to that computer, which runs its own saved copy, and the run
    /// is followed in Terminals.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_script_run_on_another_computer_is_sent_there() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let sent = Arc::new(std::sync::Mutex::new(Vec::<(String, Value)>::new()));
        let kept = sent.clone();
        taskproxy::shell_view::testing::play_peer(&app, "d1", "Studio", "work", move |cmd, args| {
            kept.lock().unwrap().push((cmd.to_string(), args.clone()));
            Ok(json!({ "id": args["terminalId"], "projectId": "p-there" }))
        })
        .unwrap();
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "peer_connect", Args::new(json!({ "desktopId": "d1" })).unwrap()).await.unwrap();
        let pages = Rc::new(RefCell::new(Pages::new(app.clone(), Arc::new(|| {}))));
        let page = Page { title: String::from("Dev"), segments: vec![String::from("Run it:\n\n```pwsh\nWrite-Host hi\n```")], ..Page::default() };
        pages.borrow_mut().loaded = Some(Loaded { id: String::from("p"), file: String::from("f"), base: String::new(), saved: page.clone(), now: page, segment_saved: vec![String::new()] });
        let studio = crate::run_on::Match { peer: "d1".into(), name: "Studio".into(), project_name: "App".into(), project_path: "/work/app".into(), open: true };
        pages.borrow_mut().run_on.set_matches(vec![studio]);
        pages.borrow_mut().run_on.chosen = 1;
        let drawn = pages.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(900.0, 700.0)).step();
        assert!(harness.query(Role::ComboBox, "Run scripts on").is_some());
        harness.click(Role::Button, "Run script: Run it:").step();
        tokio::time::timeout(Duration::from_secs(10), async {
            while pages.borrow().started_remote.is_none() {
                harness.step();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("started there");
        let (cmd, args) = sent.lock().unwrap().iter().find(|(cmd, _)| cmd == "run_page_script").cloned().expect("sent");
        assert_eq!(cmd, "run_page_script");
        assert_eq!(args["script"], "Write-Host hi");
        let started = pages.borrow_mut().started_remote.take().unwrap();
        assert_eq!((started.peer.as_str(), started.project_id.as_str()), ("d1", "p-there"));
    }

    /// The page bar's Write with AI and a segment's each have Instructions for AI, opening the pages' own, as the web
    /// rows do (2026-12-05: the native rows had no Instructions button, and the bar no model picker).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_page_bar_and_a_segment_open_the_pages_instructions_for_ai() {
        use crate::ai_instructions::LABEL;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        std::fs::create_dir_all(&root).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_project_data", Args::new(json!({ "project": { "name": "P", "path": path } })).unwrap()).await.unwrap();
        let on = Args::new(json!({ "patch": { "set": { "app-ai-integrations": { "pages": true } } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", on).await.unwrap();
        let pages = Rc::new(RefCell::new(Pages::new(app.clone(), Arc::new(|| {}))));
        let page = Page { title: String::from("Dev"), segments: vec![String::from("Some words.")], ..Page::default() };
        pages.borrow_mut().loaded = Some(Loaded { id: String::from("p"), file: String::from("f"), base: String::new(), saved: page.clone(), now: page, segment_saved: vec![String::new()] });
        // (A provider's model, without reading the providers, which needs the keychain)
        pages.borrow_mut().ai.models = Some(vec![crate::ai::AiModel { provider: String::from("p1"), model: String::from("m"), label: String::from("P1: m"), command: false }]);
        let drawn = pages.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 800.0)).step();
        // The bar's: its model, Write with AI, then Instructions
        assert_eq!(harness.all(Role::Button).iter().filter(|b| b.label == LABEL).count(), 1);
        assert!(harness.query(Role::ComboBox, "Model").is_some(), "the bar's model picker");
        harness.click(Role::Button, "Edit segment").step();
        harness.step();
        let books: Vec<_> = harness.all(Role::Button).into_iter().filter(|b| b.label == LABEL).collect();
        assert_eq!(books.len(), 2, "the bar's and the segment's");
        harness.click_at(books[1].rect.center()).step();
        harness.step();
        harness.get(Role::Dialog, LABEL);
        assert!(harness.query(Role::Tab, "Pages").is_some(), "the pages' own instructions");
        assert!(harness.query(Role::Tab, "Commit Messages").is_none());
    }

    /// A page's scripts ran with no page values (2026-12-04): what Variables' Page scope set never reached them.
    #[tokio::test]
    async fn a_scripts_page_values_are_those_set_for_the_page() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut pages = Pages::new(app, Arc::new(|| {}));
        let page = Page { title: String::from("Dev"), subtitle: String::new(), fields: vec![(String::from("Port"), String::from("8080"))], segments: vec![String::from("Run it:\n\n```pwsh\nWrite-Host $Name $Port $Other\n```")] };
        pages.loaded = Some(Loaded { id: String::from("p"), file: String::from("f"), base: String::new(), saved: page.clone(), now: page, segment_saved: vec![String::new()] });
        pages.set_value("Name", "Ada");
        assert_eq!(pages.page_values("Write-Host $Name $Port $Other"), json!({ "Name": "Ada", "Port": "8080" }));
        let listed = pages.variables();
        assert_eq!(listed, vec![(String::from("Port"), String::from("8080")), (String::from("Name"), String::from("Ada")), (String::from("Other"), String::new())]);
    }

    #[test]
    fn page_variables_are_found_and_placeholders_filled_as_the_web_page_does() {
        assert_eq!(script_vars("Write-Host $Name $null $_ $count $Name $True"), vec!["Name", "count"]);
        assert_eq!(token_of("gitPat"), "GIT_PAT");
        assert_eq!(token_of("my-var name"), "MY_VAR_NAME");
        let values = vec![(String::from("name"), json!("Ada")), (String::from("greeting"), json!("Hi {NAME}")), (String::from("name"), json!("later"))];
        assert_eq!(fill("{GREETING}! {MISSING} {APP_TRUSTED}", &values), "Hi Ada! {MISSING} {APP_TRUSTED}");
        let with_app = vec![(String::from("app-trusted"), json!("secret")), (String::from("pagePath"), json!("/x"))];
        assert_eq!(fill("{APP_TRUSTED} {PAGE_PATH}", &with_app), "{APP_TRUSTED} {PAGE_PATH}");
    }

    #[test]
    fn a_segment_reads_as_its_type_and_text_and_back() {
        assert_eq!(kind_of("## Install"), (2, String::from("Install")));
        assert_eq!(kind_of("---"), (7, String::new()));
        assert_eq!(kind_of("Some text\n## not a heading"), (0, String::from("Some text\n## not a heading")));
        assert_eq!(segment_of(3, "Title\nmore"), "### Title");
        assert_eq!(segment_of(7, "x"), "---");
        assert_eq!(kind_of("##   Install"), (2, String::from("Install")));
        // A heading chosen for a segment with no text yet stays a heading
        assert_eq!(kind_of(&segment_of(3, "")), (3, String::new()));
        assert_eq!(kind_of("#hashtag"), (0, String::from("#hashtag")));
    }

    #[test]
    fn text_typed_into_a_segment_keeps_each_space_and_line_as_it_is_typed() {
        // (2026-12-04: each key wrote the segment back trimmed, so a space or line typed at its end went)
        for (kind, typed) in [(3, "Reset your local database"), (0, "Drops the database.\n\n```pwsh\nnpm run db:reset\n```")] {
            let mut segment = segment_of(kind, "");
            for c in typed.chars() {
                let (k, mut text) = kind_of(&segment);
                assert_eq!(k, kind);
                text.push(c);
                segment = segment_of(kind, &text);
            }
            assert_eq!(kind_of(&segment), (kind, typed.to_string()));
        }
    }

    #[test]
    fn drafts_keep_segments_in_the_web_page_handlers_form() {
        for segment in ["## Head", "---", "Text and\n\nmore"] {
            assert_eq!(from_web_segment(&web_segment(segment)), segment);
        }
        assert_eq!(web_segment("---"), "<webui-line></webui-line>");
        assert!(web_segment("Text").starts_with("<webui-page-segment>"));
    }

    #[test]
    fn code_blocks_are_found_with_the_line_before_them() {
        let found = parts("Install the tools\n\n```pwsh\nnpm install\n```\nAfter.");
        assert_eq!(found, vec![
            Part::Prose(String::from("Install the tools")),
            Part::Code { language: String::from("pwsh"), code: String::from("npm install"), before: String::from("Install the tools") },
            Part::Prose(String::from("After.")),
        ]);
        assert!(runs("pwsh") && runs("powershell") && !runs("rust"));
        // Web UI's titled block: its language before the colon, its title its name (it had no Run button before)
        let titled = parts("Words\n\n```pwsh:Deploy the site\nnpm run deploy\n```");
        assert!(titled.iter().any(|p| matches!(p, Part::Code { language, before, .. } if language == "pwsh" && before == "Deploy the site")), "{titled:?}");
        // Named as the web app names it: markdown and tags taken out
        let found = parts("### Start the **storefront**\n<b>now</b>\n\n```pwsh\nnpm run dev\n```");
        assert!(matches!(&found[1], Part::Code { before, .. } if before == "now"));
        let found = parts("### Start the `dev_server`\n```pwsh\nnpm run dev\n```");
        assert!(matches!(&found[1], Part::Code { before, .. } if before == "Start the devserver"));
    }

    #[test]
    fn a_moved_segment_takes_what_it_goes_back_to_and_its_editing_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut pages = Pages::new(app, Arc::new(|| {}));
        let page = Page { segments: vec![String::from("a"), String::from("b"), String::from("c")], ..Page::default() };
        pages.loaded = Some(Loaded { id: String::from("p"), file: String::new(), base: String::new(), saved: page.clone(), now: page, segment_saved: vec![String::from("a"), String::from("b"), String::from("c")] });
        pages.editing.insert(0);
        pages.move_segment(0, 2);
        let l = pages.loaded.as_ref().unwrap();
        assert_eq!(l.now.segments, vec!["b", "c", "a"]);
        assert_eq!(l.segment_saved, vec!["b", "c", "a"]);
        assert_eq!(pages.editing.iter().copied().collect::<Vec<_>>(), vec![2]);
        assert!(pages.changed());
    }

    /// The page drawn in a harness, from its file's segments `saved` and the segments shown now.
    fn drawn_page(app: AppCtx, saved: &[&str], now: &[&str]) -> (Rc<RefCell<Pages>>, Harness<'static>) {
        let pages = Rc::new(RefCell::new(Pages::new(app, Arc::new(|| {}))));
        pages.borrow_mut().show_for_test(saved.iter().map(|s| s.to_string()).collect(), now.iter().map(|s| s.to_string()).collect());
        let drawn = pages.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 1200.0)).step();
        harness.step();
        (pages, harness)
    }

    fn segments(pages: &Rc<RefCell<Pages>>) -> Vec<String> {
        pages.borrow().loaded.as_ref().unwrap().now.segments.clone()
    }

    /// A segment's Delete takes it out of the page (2026-12-06: clicking it did nothing, since the segment was taken
    /// out while the page's segments were being drawn, and the frame drawing them failed).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_segments_delete_takes_it_out_of_the_page() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let (pages, mut harness) = drawn_page(app, &["One.", "Two.", "Three."], &["One.", "Two.", "Three."]);
        for (at, left) in [(1, vec!["One.", "Three."]), (1, vec!["One."])] {
            let edits = harness.all(Role::Button).into_iter().filter(|b| b.label == "Edit segment").collect::<Vec<_>>();
            harness.click_at(edits[at].rect.center()).step();
            harness.step();
            harness.click(Role::Button, "Delete").step();
            harness.step();
            assert_eq!(segments(&pages), left);
            assert!(pages.borrow().editing.is_empty());
        }
        assert!(pages.borrow().changed());
    }

    /// Revert is in both bars, by Save, only while the page has unsaved changes; it asks first, then puts the page back
    /// as it's saved and says so, as the web page's (2026-12-06: the bars had no Revert by Save).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_page_bars_revert_shows_with_changes_and_puts_the_page_back_once_asked() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let (pages, mut harness) = drawn_page(app, &["Saved."], &["Saved."]);
        let reverts = |h: &Harness| h.all(Role::Button).into_iter().filter(|b| b.label == "Revert").count();
        assert_eq!(reverts(&harness), 0, "no Revert without changes");
        // Added from the bottom bar: at the end, and now both bars have Revert
        let adds: Vec<_> = harness.all(Role::Button).into_iter().filter(|b| b.label == "Add").collect();
        assert_eq!(adds.len(), 2, "the top bar's and the bottom one's");
        harness.click_at(adds[1].rect.center()).step();
        harness.step();
        assert_eq!(segments(&pages), vec!["Saved.", ""]);
        assert_eq!(reverts(&harness), 2);
        // Kept, when asked not to
        harness.click(Role::Button, "Revert").step();
        harness.step();
        harness.get(Role::Dialog, "Revert This Page?");
        harness.click(Role::Button, "Keep Changes").step();
        harness.step();
        assert!(harness.query(Role::Dialog, "Revert This Page?").is_none());
        assert!(pages.borrow().changed());
        harness.click(Role::Button, "Revert").step();
        harness.step();
        let dialog = harness.get(Role::Dialog, "Revert This Page?");
        let confirm = harness.all(Role::Button).into_iter().filter(|b| b.label == "Revert" && dialog.rect.contains(b.rect.center())).collect::<Vec<_>>();
        harness.click_at(confirm[0].rect.center()).step();
        harness.step();
        assert_eq!(segments(&pages), vec!["Saved."]);
        assert!(!pages.borrow().changed());
        assert_eq!(pages.borrow().note, Some((String::from("Reverted this page to how it is saved."), "success")));
        assert_eq!(reverts(&harness), 0);
    }

    /// Leaving a page with unsaved changes asks first, as the web page did: Stay on Page stays, Leave Without Saving
    /// goes and keeps them with the project, and Save and Leave saves them, then goes (2026-12-06: the native page
    /// went without asking).
    #[tokio::test(flavor = "multi_thread")]
    async fn leaving_a_page_with_unsaved_changes_asks_to_stay_leave_or_save_and_leave() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let (pages, mut harness) = drawn_page(app.clone(), &["Saved."], &["Saved.", "New."]);
        // The warning while there are changes
        harness.get(Role::Label, UNSAVED_NOTE);
        // Stay on Page
        assert!(pages.borrow_mut().ask_to_leave("/files"));
        harness.step();
        harness.step();
        harness.get(Role::Dialog, "Unsaved Changes");
        harness.click(Role::Button, "Stay on Page").step();
        harness.step();
        assert!(pages.borrow().leave.is_none() && pages.borrow().follow.is_none());
        // Leave Without Saving: goes, the changes kept with the project, and going there doesn't ask again
        assert!(pages.borrow_mut().ask_to_leave("/files"));
        harness.step();
        harness.step();
        harness.click(Role::Button, "Leave Without Saving").step();
        assert_eq!(pages.borrow_mut().follow.take().as_deref(), Some("/files"));
        assert!(!pages.borrow_mut().ask_to_leave("/files"), "the page chosen goes on");
        tokio::time::timeout(Duration::from_secs(10), async {
            while pages.borrow().drafts()["p"]["segments"].as_array().map(Vec::len) != Some(2) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the changes kept with the project");
        // Save and Leave: saved, then on
        assert!(pages.borrow_mut().ask_to_leave("/"));
        harness.step();
        harness.step();
        harness.click(Role::Button, "Save and Leave").step();
        tokio::time::timeout(Duration::from_secs(10), async {
            while pages.borrow().follow.is_none() {
                harness.step();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("saved, then on");
        assert_eq!(pages.borrow().follow.as_deref(), Some("/"));
        assert!(!pages.borrow().changed());
        let written = std::fs::read_to_string(root.join(".taskproxy/pages/p.md")).unwrap();
        assert!(written.trim_end().ends_with("New."), "{written}");
        assert!(!pages.borrow_mut().ask_to_leave("/files"), "nothing to ask once saved");
    }

    /// A page's unsaved changes stay with its own project: once another is open, its page isn't asked about, and its
    /// changes aren't kept in the other's data (2026-12-06: opening a page after switching projects kept the last
    /// page's changes in the project just opened).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pages_changes_are_never_kept_in_another_project_opened_since() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let open = |name: &str| {
            let root = dir.path().join(name);
            std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
            json!({ "project": { "name": name, "path": root.to_string_lossy().replace('\\', "/") } })
        };
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(open("a")).unwrap()).await.unwrap();
        let mut pages = Pages::new(app.clone(), Arc::new(|| {}));
        pages.show_for_test(vec![String::from("Saved.")], vec![String::from("Changed.")]);
        let first = taskproxy::shell_view::open_project(&app).map(|p| p.id);
        assert!(first.is_some());
        assert_eq!(pages.drafts_project(), first, "its own project");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(open("b")).unwrap()).await.unwrap();
        assert!(!pages.ask_to_leave("/"), "another project open");
        assert_eq!(pages.drafts_project(), None, "nowhere to keep them");
    }

    /// While a segment is dragged by its Edit button it lands where the pointer is let go: before the segment under it
    /// (its top half) or after it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dragged_segment_lands_before_or_after_the_segment_its_let_go_over() {
        assert_eq!(drop_place(0, 1, true), None);
        assert_eq!(drop_place(0, 1, false), Some(1));
        assert_eq!(drop_place(2, 0, true), Some(0));
        assert_eq!(drop_place(2, 0, false), Some(1));
        assert_eq!(drop_place(2, 1, false), None);
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let (pages, mut harness) = drawn_page(app, &["a", "b", "c"], &["a", "b", "c"]);
        let edits = |h: &Harness| h.all(Role::Button).into_iter().filter(|b| b.label == "Edit segment").map(|b| b.rect).collect::<Vec<_>>();
        // a onto the bottom half of b
        let at = edits(&harness);
        harness.drag_hold(at[0].center(), at[0].center() + vec2(0.0, 10.0));
        harness.release_at(vec2(at[1].center().x + 200.0, at[1].max.y - 2.0));
        assert_eq!(segments(&pages), vec!["b", "a", "c"]);
        // c onto the top half of b
        let at = edits(&harness);
        harness.drag_hold(at[2].center(), at[2].center() - vec2(0.0, 10.0));
        harness.release_at(vec2(at[0].center().x + 200.0, at[0].min.y + 2.0));
        assert_eq!(segments(&pages), vec!["c", "b", "a"]);
    }

    #[test]
    fn a_runs_name_is_kept_to_50_characters_as_the_web_one_is() {
        assert_eq!(run_name("Repo", "Dev", "Run Native"), "Repo_Dev_Run Native");
        let long = run_name(&"P".repeat(30), &"Q".repeat(30), "Step");
        assert!(long.chars().count() <= 50);
        assert!(long.starts_with(&"P".repeat(18)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_added_to_the_navigation_opens_empty_before_its_file_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let pages = std::rc::Rc::new(std::cell::RefCell::new(Pages::new(app.clone(), Arc::new(|| {}))));
        pages.borrow_mut().open("new-page");
        let drawn = pages.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        tokio::time::timeout(Duration::from_secs(10), async {
            while pages.borrow().loaded.is_none() {
                harness.step();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(pages.borrow().note, None, "no alert");
        assert_eq!(pages.borrow().loaded.as_ref().map(|l| l.now.segments.len()), Some(0));
    }

    /// A segment's headings show only their text, in a theme with a heading mark too: Web UI drew a theme's mark only
    /// beside a page's own h2, never in a segment (2026-12-05: a square showed before every segment's `##`).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_segments_headings_have_no_mark_before_their_text_in_a_theme_with_one() {
        assert!(crate::look::mark_of("graphite").is_some(), "a theme with a heading mark");
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(json!({ "patch": { "set": { "session-theme": "graphite" } }, "screen": "test" })).unwrap()).await.unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::write(root.join(".taskproxy/pages/p1.md"), "---\ntitle: Dev\nsubtitle: \"\"\n---\n\n## Run\n\n<!-- segment -->\n\n## Check\n\nSome words.\n\n### Then\n\nMore.\n").unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let pages = Rc::new(RefCell::new(Pages::new(app.clone(), Arc::new(|| {}))));
        pages.borrow_mut().open("p1");
        let drawn = pages.clone();
        let mut harness = Harness::new(move |ui| {
            crate::look::apply(ui, &app);
            drawn.borrow_mut().ui(ui);
        });
        harness.set_size(vec2(900.0, 800.0));
        tokio::time::timeout(Duration::from_secs(10), async {
            while pages.borrow().loaded.is_none() {
                harness.step();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        harness.step();
        // (Each heading starts where the text beside it does: no mark before it)
        let text = harness.get(Role::Paragraph, "Some words.").rect.min.x;
        for name in ["Check", "Then"] {
            assert!((harness.get(Role::Heading, name).rect.min.x - text).abs() < 0.01, "{name} is its text alone");
        }
        assert!(harness.get(Role::Heading, "Run").rect.min.x <= text, "Run is its text alone");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_is_read_edited_kept_as_a_draft_and_saved_in_the_page_format() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::write(root.join(".taskproxy/pages/p1.md"), "---\ntitle: Dev\nsubtitle: \"\"\n---\n\n## Run\n\n<!-- segment -->\n\nRun it\n\n```pwsh\nWrite-Host hi\n```\n").unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let pages = std::rc::Rc::new(std::cell::RefCell::new(Pages::new(app.clone(), Arc::new(|| {}))));
        pages.borrow_mut().open("p1");
        let drawn = pages.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(900.0, 800.0));
        tokio::time::timeout(Duration::from_secs(10), async {
            while pages.borrow().loaded.is_none() {
                harness.step();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(pages.borrow().title(), Some((String::from("Dev"), String::new())));
        harness.step();
        assert!(harness.query(Role::Button, "Run script: Run it").is_some());
        // Edited, it's changed; saved, the file is the page format
        harness.click(Role::Button, "Add").step();
        {
            let mut p = pages.borrow_mut();
            let l = p.loaded.as_mut().unwrap();
            let last = l.now.segments.len() - 1;
            l.now.segments[last] = String::from("New words.");
        }
        assert!(pages.borrow().changed());
        harness.step();
        harness.click(Role::Button, "Save").step();
        tokio::time::timeout(Duration::from_secs(10), async {
            while pages.borrow().changed() {
                harness.step();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let written = std::fs::read_to_string(root.join(".taskproxy/pages/p1.md")).unwrap();
        assert!(written.starts_with("---\ntitle: \"Dev\""), "{written}");
        assert!(written.trim_end().ends_with("New words."), "{written}");
    }

    /// The page drawn for a real project (`root`), its page `p1` with `saved` and `now`.
    async fn page_in_project(saved: &[&str], now: &[&str]) -> (tempfile::TempDir, std::path::PathBuf, AppCtx, Rc<RefCell<Pages>>, Harness<'static>) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let (pages, harness) = drawn_page(app.clone(), saved, now);
        (dir, root, app, pages, harness)
    }

    async fn until(harness: &mut Harness<'_>, done: impl Fn() -> bool) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !done() {
                harness.step();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("done in time");
    }

    /// Ctrl+S (Cmd+S on macOS) saves a page with changes, as Save does, and says so when there's nothing to save.
    #[tokio::test(flavor = "multi_thread")]
    async fn ctrl_s_saves_the_page() {
        let (_dir, root, _app, pages, mut harness) = page_in_project(&["Saved."], &["Saved.", "Typed."]).await;
        harness.shortcut(fabric_ui::Modifiers::COMMAND, fabric_ui::Key::S);
        until(&mut harness, || !pages.borrow().changed()).await;
        let written = std::fs::read_to_string(root.join(".taskproxy/pages/p.md")).unwrap();
        assert!(written.trim_end().ends_with("Typed."), "{written}");
        harness.shortcut(fabric_ui::Modifiers::COMMAND, fabric_ui::Key::S);
        assert_eq!(pages.borrow().note, Some((String::from("This page has no changes to save."), "info")));
    }

    #[test]
    fn segments_split_and_merge_at_their_text() {
        assert_eq!(split_text("One.\n\nTwo.", 6), Some((String::from("One."), String::from("Two."))));
        assert_eq!(split_text("One.", 4), None, "nothing after the caret");
        assert_eq!(split_text("One.", 0), None);
        assert_eq!(split_text("é", 1), None, "not in a character");
        assert_eq!(merged("## Head", "Text."), "## Head\n\nText.");
        assert_eq!(merged("", "Text."), "Text.");
        assert_eq!(with_appended("Text.\n", "![a](a.png)"), "Text.\n\n![a](a.png)");
        assert_eq!(with_appended("", "![a](a.png)"), "![a](a.png)");
        // A picture on its own line is a part of its own, and a block after it still takes the line before it
        let found = parts("Look:\n![Shot](../media/shot.png)\n```pwsh\nnpm test\n```");
        assert_eq!(found, vec![
            Part::Prose(String::from("Look:")),
            Part::Media(crate::page_media::Media { alt: String::from("Shot"), path: String::from(".taskproxy/media/shot.png"), ..Default::default() }),
            Part::Code { language: String::from("pwsh"), code: String::from("npm test"), before: String::from("Look:") },
        ]);
    }

    /// A segment's editor has Move Up and Down, Add Below (focused to type in), Duplicate, Split at the caret, Merge
    /// Down and Delete, which Undo Delete takes back.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_segments_bar_adds_moves_duplicates_splits_merges_and_deletes_with_undo() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let (pages, mut harness) = drawn_page(app, &["A", "B"], &["A", "B"]);
        let edit = |h: &mut Harness, at: usize| {
            let edits = h.all(Role::Button).into_iter().filter(|b| b.label == "Edit segment").collect::<Vec<_>>();
            h.click_at(edits[at].rect.center()).step();
            h.step();
        };
        edit(&mut harness, 1);
        harness.click(Role::Button, "Move Up").step();
        harness.step();
        assert_eq!(segments(&pages), vec!["B", "A"]);
        assert!(pages.borrow().editing.contains(&0), "still edited where it is now");
        harness.click(Role::Button, "Duplicate").step();
        harness.step();
        assert_eq!(segments(&pages), vec!["B", "B", "A"]);
        harness.click(Role::Button, "Add Below").step();
        harness.step();
        harness.step();
        assert_eq!(segments(&pages), vec!["B", "", "B", "A"]);
        // The new segment's text field has focus: typing goes into it
        harness.type_text("One.\n\nTwo.");
        assert_eq!(segments(&pages)[1], "One.\n\nTwo.");
        // Split at the caret: at the start of its last line
        harness.press(fabric_ui::Key::Home);
        let splits = harness.all(Role::Button).into_iter().filter(|b| b.label == "Split" && !b.disabled).collect::<Vec<_>>();
        harness.click_at(splits[splits.len() - 1].rect.center()).step();
        harness.step();
        assert_eq!(segments(&pages), vec!["B", "One.", "Two.", "B", "A"]);
        // Merge Down puts them back together
        pages.borrow_mut().apply(SegmentOp::MergeDown(1));
        assert_eq!(segments(&pages), vec!["B", "One.\n\nTwo.", "B", "A"]);
        // Delete, then Undo Delete by its button
        pages.borrow_mut().editing.clear();
        harness.step();
        edit(&mut harness, 3);
        harness.click(Role::Button, "Delete").step();
        harness.step();
        assert_eq!(segments(&pages), vec!["B", "One.\n\nTwo.", "B"]);
        harness.click(Role::Button, "Undo Delete").step();
        harness.step();
        assert_eq!(segments(&pages), vec!["B", "One.\n\nTwo.", "B", "A"]);
        assert!(harness.query(Role::Button, "Undo Delete").is_none(), "once undone, gone");
    }

    /// A segment's pencil has a menu with what its bar does, for a segment not being edited.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_segments_menu_adds_and_deletes_without_opening_its_editor() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let (pages, mut harness) = drawn_page(app, &["A", "B"], &["A", "B"]);
        let pencil = |h: &Harness, at: usize| h.all(Role::Button).into_iter().filter(|b| b.label == "Edit segment").nth(at).unwrap().rect.center();
        let p = pencil(&harness, 0);
        harness.right_click_at(p).step();
        harness.click(Role::MenuItem, "Add Above").step();
        harness.step();
        assert_eq!(segments(&pages), vec!["", "A", "B"]);
        let p = pencil(&harness, 2);
        harness.right_click_at(p).step();
        harness.click(Role::MenuItem, "Delete").step();
        harness.step();
        assert_eq!(segments(&pages), vec!["", "A"]);
        assert!(pages.borrow().deleted.is_some());
    }

    /// Files dropped on a segment are copied into the project's media and their markdown added to it; the picture
    /// shows in the page; one dropped below every segment makes a segment of its own.
    #[tokio::test(flavor = "multi_thread")]
    async fn files_dropped_on_a_segment_go_into_the_project_and_show_in_it() {
        let (dir, root, _app, pages, mut harness) = page_in_project(&["Words."], &["Words."]).await;
        let png: &[u8] = &[
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0, 244, 34, 127, 138, 0, 0, 0, 16, 73, 68, 65, 84, 120, 156, 99, 96, 96, 248, 255, 255, 63, 144, 0, 0, 15, 249, 3,
            253, 29, 51, 51, 112, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ];
        let shot = dir.path().join("Screen Shot.png");
        std::fs::write(&shot, png).unwrap();
        let words = harness.get(Role::Paragraph, "Words.").rect.center();
        harness.drop_files(std::slice::from_ref(&shot), Some(words));
        until(&mut harness, || segments(&pages)[0].contains("![Screen-Shot]")).await;
        assert_eq!(segments(&pages), vec!["Words.\n\n![Screen-Shot](../media/Screen-Shot.png)"]);
        assert_eq!(std::fs::read(root.join(".taskproxy/media/Screen-Shot.png")).unwrap(), png);
        until(&mut harness, || harness_has_image(&pages)).await;
        harness.step();
        assert!(harness.query(Role::Image, "Screen-Shot").is_some(), "shown in the page");
        // Below every segment: a segment of its own
        harness.drop_files(&[shot], Some(vec2(600.0, 1150.0)));
        until(&mut harness, || segments(&pages).len() == 2).await;
        assert_eq!(segments(&pages)[1], "![Screen-Shot-2](../media/Screen-Shot-2.png)");
    }

    fn harness_has_image(pages: &Rc<RefCell<Pages>>) -> bool {
        pages.borrow().media.shown(".taskproxy/media/Screen-Shot.png")
    }

    /// A picture pasted while a segment is edited goes in at its editor's caret, as one edit.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_picture_placed_while_a_segment_is_edited_goes_in_at_the_caret() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let (pages, mut harness) = drawn_page(app, &["One.\nTwo."], &["One.\nTwo."]);
        harness.click(Role::Button, "Edit segment").step();
        harness.step();
        harness.focus(Role::MultilineTextInput, "Segment content");
        harness.press(fabric_ui::Key::Home);
        let field = pages.borrow().field_ids.get(&0).copied();
        assert!(field.is_some());
        pages.borrow_mut().receive(Incoming::Placed { at: 0, field, markdown: vec![String::from("![a](../media/a.png)")] });
        harness.step();
        harness.step();
        assert_eq!(segments(&pages), vec!["One.\n\n\n![a](../media/a.png)\n\nTwo."]);
        // Not edited any more: added at its end
        pages.borrow_mut().editing.clear();
        pages.borrow_mut().receive(Incoming::Placed { at: 0, field, markdown: vec![String::from("![b](b.png)")] });
        assert!(segments(&pages)[0].ends_with("Two.\n\n![b](b.png)"));
    }

    /// The page bar's Page menu asks the shell for New Page, Rename, Delete and the Navigation Manager.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_page_menu_asks_for_new_rename_and_delete_and_switches_web_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let (pages, mut harness) = drawn_page(app, &["A"], &["A"]);
        harness.click(Role::ComboBox, "Page").step();
        harness.step();
        harness.click(Role::ListBoxOption, "Rename Page").step();
        harness.step();
        assert_eq!(pages.borrow_mut().page_action.take(), Some(PageAction::Rename));
        // Pictures from the web: off for a project not trusted, switched on (and off) from the menu, per project
        let app = pages.borrow().app.clone();
        assert!(!taskproxy::services::web_media::allowed(&app));
        harness.click(Role::ComboBox, "Page").step();
        harness.step();
        harness.click(Role::ListBoxOption, "Show Web Pictures").step();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !taskproxy::services::web_media::allowed(&app) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("switched on");
        harness.steps(2);
        harness.click(Role::ComboBox, "Page").step();
        harness.step();
        assert!(harness.query(Role::ListBoxOption, "Hide Web Pictures").is_some());
    }

    /// An input block is a field for the page variable it names: what's typed or chosen is that variable's value,
    /// which Variables' Page scope lists and the page's scripts are sent.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_input_block_sets_the_page_variable_it_names() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let segment = "```taskproxy-input\nvariable: Episode\nlabel: Episode number\n```\n```taskproxy-input\nvariable: Stage\nkind: choice\noptions: dev, prod\n```\n```pwsh\nWrite-Host $Episode $Stage\n```";
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        harness.get(Role::Label, "Episode number");
        harness.focus(Role::TextInput, "Episode number");
        harness.type_text("12");
        harness.step();
        harness.click(Role::ComboBox, "Stage").step();
        harness.step();
        harness.click(Role::ListBoxOption, "prod").step();
        harness.step();
        let mut pages = pages.borrow_mut();
        assert_eq!(pages.values.get("Episode").map(String::as_str), Some("12"));
        assert_eq!(pages.values.get("Stage").map(String::as_str), Some("prod"));
        assert_eq!(pages.page_values("Write-Host $Episode $Stage"), json!({ "Episode": "12", "Stage": "prod" }));
        let listed: Vec<String> = pages.variables().into_iter().map(|(name, _)| name).collect();
        assert!(listed.contains(&String::from("Episode")) && listed.contains(&String::from("Stage")), "{listed:?}");
    }

    /// A file input lists the project's files its filter finds, and the one chosen is the page variable's value.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_input_offers_the_projects_files_its_filter_finds() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/build.ps1"), "").unwrap();
        std::fs::write(root.join("notes.md"), "").unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let segment = "```taskproxy-input\nvariable: Script\nkind: file\nfilter: *.ps1\n```";
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while harness.query(Role::ComboBox, "Script").is_none() {
                harness.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the files listed: {}", harness.tree().dump()));
        harness.click(Role::ComboBox, "Script").step();
        harness.step();
        assert!(harness.query(Role::ListBoxOption, "notes.md").is_none());
        harness.click(Role::ListBoxOption, "scripts/build.ps1").step();
        assert_eq!(pages.borrow().values.get("Script").map(String::as_str), Some("scripts/build.ps1"));
    }

    /// Tabs in a page (`<!-- tabs -->` … `<!-- /tabs -->`): one shown at a time, opened on this computer's system,
    /// their code blocks still run, and the tab chosen kept with the project.
    #[tokio::test(flavor = "multi_thread")]
    async fn tabs_show_one_at_a_time_open_on_this_system_and_keep_the_one_chosen() {
        let segment = "Set up:\n<!-- tabs -->\n<!-- tab: Windows (os: windows) -->\nOn Windows.\n```pwsh\nwinget install x\n```\n<!-- tab: macOS (os: macos) -->\nOn a Mac.\n<!-- tab: Linux (os: linux) -->\nOn Linux.\n<!-- /tabs -->\nAfter.";
        let found = parts(segment);
        let [Part::Prose(before), Part::Tabs { side: false, tabs }, Part::Prose(after)] = &found[..] else { panic!("{found:?}") };
        assert_eq!((before.as_str(), after.as_str()), ("Set up:", "After."));
        assert_eq!(tabs.iter().map(|t| (t.name.as_str(), t.os.as_deref())).collect::<Vec<_>>(), vec![("Windows", Some("windows")), ("macOS", Some("macos")), ("Linux", Some("linux"))]);
        assert!(matches!(&tabs[0].parts[..], [Part::Prose(_), Part::Code { language, .. }] if language == "pwsh"), "{:?}", tabs[0].parts);
        assert!(matches!(&parts("<!-- tabs: side -->\n<!-- tab: A -->\na\n<!-- /tabs -->")[..], [Part::Tabs { side: true, .. }]));
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let (pages, mut harness) = drawn_page(app.clone(), &[segment], &[segment]);
        let shown = |h: &Harness<'static>, text: &str| h.tree().dump().contains(text);
        let mine = match this_os() { "windows" => "On Windows.", "macos" => "On a Mac.", _ => "On Linux." };
        assert!(shown(&harness, mine), "{}", harness.tree().dump());
        let other = if mine == "On Linux." { ("macOS", "On a Mac.") } else { ("Linux", "On Linux.") };
        assert!(!shown(&harness, other.1));
        harness.click(Role::Tab, other.0).step();
        harness.step();
        assert!(shown(&harness, other.1) && !shown(&harness, mine));
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !taskproxy::shell_view::project_value(&app, PAGE_TABS).is_some_and(|(_, v)| v.as_object().is_some_and(|o| o.values().any(|v| v == other.0))) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the tab chosen kept with the project");
        // Shown again (another page, then this), the tab chosen is the one shown
        drop(pages);
        let (_, harness) = drawn_page(app, &[segment], &[segment]);
        assert!(shown(&harness, other.1) && !shown(&harness, mine));
    }

    /// Typing into a saved page's segment keeps going into it once the page shows its unsaved-changes warning above
    /// it (2026-12-06: the warning moved the ids of everything in the page's scroll area, so the field lost focus,
    /// and its caret, after the first key).
    #[tokio::test(flavor = "multi_thread")]
    async fn typing_into_a_saved_page_keeps_focus_when_the_unsaved_warning_shows() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let (pages, mut harness) = drawn_page(app, &["Saved"], &["Saved"]);
        harness.click(Role::Button, "Edit segment").step();
        harness.step();
        harness.focus(Role::MultilineTextInput, "Segment content");
        harness.press(fabric_ui::Key::End);
        harness.type_text(" words");
        harness.get(Role::Label, UNSAVED_NOTE);
        assert_eq!(segments(&pages), vec!["Saved words"]);
    }

    /// A page just made (New Page) opens with a segment ready to type in; another empty page says how to start.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_just_made_opens_with_a_segment_to_type_in() {
        let (_dir, root, _app, pages, mut harness) = page_in_project(&[], &[]).await;
        std::fs::write(root.join(".taskproxy/pages/made.md"), "---\ntitle: Made\nsubtitle: \"\"\n---\n").unwrap();
        harness.step();
        assert!(harness.tree().dump().contains("This page has no segments yet"));
        pages.borrow_mut().start_writing = Some(String::from("made"));
        pages.borrow_mut().open("made");
        until(&mut harness, || pages.borrow().loaded.as_ref().is_some_and(|l| l.id == "made")).await;
        assert_eq!(segments(&pages), vec![""]);
        assert!(pages.borrow().editing.contains(&0));
        harness.step();
        harness.step();
        harness.type_text("First words");
        assert_eq!(segments(&pages), vec!["First words"]);
    }
}
