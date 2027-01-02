//! A project's pages drawn natively (the Native UI Plan's Phase 3b), as the web page handler draws them: the page's
//! top bar (Add, Import, Export, Write with AI, then Revert while there are changes and Save at the right), a warning
//! while there are unsaved changes, then each segment (dragged by its Edit button: dimmed where it was, a dashed line
//! where it lands), then the bottom bar (Add, Revert, Save). Leaving with unsaved changes asks first (`ask_to_leave`,
//! from `Shell::go`). Each segment with its tools down its left (Edit, and Revert once it changed), shown
//! as markdown or edited in its editor's own markdown | preview split, and each script block (PowerShell or
//! ` ```proxsh `) with Copy, Run, Favorite and Trigger. Pages are read and written
//! in the page format (`page_format`: front matter, `<!-- segment -->`), and unsaved changes are kept with the project
//! as the web one keeps them (`_pageDrafts`), so either app picks up where the other left off.

use fabric_ui::{Color, Direction, Rect, Role, Sense, Ui, vec2};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::page_format::{self, Page};
use taskproxy::shell_view::ScriptLanguage;

#[path = "pages_ai.rs"]
mod ai_write;
#[path = "pages_bar.rs"]
pub(crate) mod bar;
#[path = "page_block_actions.rs"]
mod block_actions;
#[path = "page_convert.rs"]
mod convert;
#[path = "page_inputs.rs"]
mod inputs;
#[path = "page_links.rs"]
pub(crate) mod links;
#[path = "page_queries.rs"]
mod queries;
#[path = "page_requests.rs"]
mod requests;
#[path = "page_runbook.rs"]
mod runbook;

/// The page's file, as a conflict names it.
const PAGE_FILE: &str = "This page's file";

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
    /// A fenced block: its language, its code, its name (its title, else the last line of prose before it) and its
    /// title as written (```` ```pwsh:Title ````, empty when it has none).
    Code { language: String, code: String, before: String, title: String },
    Media(crate::page_media::Media),
    Gallery(Vec<crate::page_media::Media>),
    /// Tabs (`<!-- tabs -->`, `<!-- tab: Name -->`, `<!-- /tabs -->`): across the top, or down the side.
    Tabs { side: bool, tabs: Vec<PageTab> },
    /// A layout component (`page_layouts`: a split, columns, details or a card) and its panes.
    Layout { layout: crate::page_layouts::Layout, panes: Vec<PageTab> },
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
        if let Part::Tabs { tabs: panes, .. } | Part::Layout { panes, .. } = part {
            for tab in panes {
                out.extend(every_part(&tab.parts));
            }
        }
    }
    out
}

/// The markdown `parts` draws, in order: its prose, and what `web:` blocks say above their websites.
fn markdown_in(parts: &[Part]) -> Vec<&str> {
    every_part(parts)
        .into_iter()
        .filter_map(|part| match part {
            Part::Prose(prose) => Some(prose.as_str()),
            Part::Code { language, code, .. } if language == WEB_BLOCK => Some(code.trim()),
            _ => None,
        })
        .collect()
}

/// `segment` with its task number `task` (in the order its parts are written, those in tabs not shown counted) ticked
/// or unticked, its `{PLACEHOLDERS}` read as `values` fill them. None when the task isn't in the segment's own text (a
/// variable's value holds it).
fn toggle_task(segment: &str, task: usize, values: &taskproxy::services::variable_names::Scopes) -> Option<String> {
    let read = |segment: &str| markdown_in(&parts(segment)).into_iter().flat_map(|text| crate::webui_md::prose_tasks(&fill(text, values), crate::webui_md::Reading::WEB)).collect();
    fabric_ui::widgets::toggle_task_read(segment, task, read)
}

/// How many code blocks, and tab sets, `parts` holds, those in tabs and components included.
pub fn counts(parts: &[Part]) -> (usize, usize) {
    let all = every_part(parts);
    (all.iter().filter(|p| matches!(p, Part::Code { .. })).count(), all.iter().filter(|p| matches!(p, Part::Tabs { .. })).count())
}

/// Whether a line starts tabs or a layout component: what it starts.
enum Container {
    Tabs(bool),
    Layout(crate::page_layouts::Layout),
}

fn container_start(line: &str) -> Option<Container> {
    if let Some(side) = tabs_start(line) {
        return Some(Container::Tabs(side));
    }
    crate::page_layouts::Layout::start(comment_of(line)?).map(Container::Layout)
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
/// The heights websites in the project's pages were sized to, in points, by page and address.
const SITE_HEIGHTS: &str = "_siteHeights";

/// How far out of sight (points above and below) a page's segments are still drawn.
const SIGHT_MARGIN: f32 = 400.0;

/// How long the outline round a search result's segment takes to fade, in seconds.
const FOUND_OUTLINE_FADE: f64 = 2.0;

/// How many frames a search result's marks are scrolled toward before they're left where they are (the heights of
/// the segments above, estimated until drawn, move them as they're learnt).
const FOUND_TRIES: u32 = 120;

/// What a search result found on a page: marked in its segment, scrolled into sight once, the segment outlined
/// briefly.
#[derive(Clone, Debug)]
pub struct PageFound {
    /// The page's id, and the segment.
    pub id: String,
    pub segment: usize,
    pub found: fabric_ui::widgets::Found,
    /// When the segment was first drawn with it (the frames' clock), for the outline's fade.
    shown_at: Option<f64>,
    /// Scrolled to (or given up on), and how many frames it was scrolled toward.
    revealed: bool,
    tries: u32,
    /// Where the first place found was drawn last, for tests.
    pub drawn_at: Option<Rect>,
}

impl PageFound {
    /// How strong the segment's outline is at `now` (1 when first shown, fading to 0 over `FOUND_OUTLINE_FADE`; 1
    /// while it shows with motion reduced).
    fn outline(&self, now: f64, reduce_motion: bool) -> f32 {
        if reduce_motion {
            return 1.0;
        }
        let shown_at = self.shown_at.unwrap_or(now);
        (1.0 - ((now - shown_at) / FOUND_OUTLINE_FADE).clamp(0.0, 1.0)) as f32
    }
}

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
            let before = if title.is_empty() { last_text(&since_code.join("\n")) } else { title.clone() };
            let text = prose.join("\n");
            if !text.trim().is_empty() {
                out.push(Part::Prose(text.trim().to_string()));
            }
            prose.clear();
            since_code.clear();
            out.push(Part::Code { language, code: code.join("\n"), before, title });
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
        } else if let Some(container) = container_start(line) {
            // Tabs or a component: their lines to the end line that closes them (tabs and components in them, and
            // code, kept whole), split where a tab or pane starts
            let text = prose.join("\n");
            if !text.trim().is_empty() {
                out.push(Part::Prose(text.trim().to_string()));
            }
            prose.clear();
            let mut panes: Vec<(String, Option<String>, Vec<&str>)> = Vec::new();
            let (mut depth, mut fence): (usize, Option<String>) = (1, None);
            for inner in lines.by_ref() {
                let t = inner.trim_start();
                let mark: String = t.chars().take_while(|c| *c == '`' || *c == '~').collect();
                let said = comment_of(inner);
                match &fence {
                    Some(open) if t.starts_with(open.as_str()) && t.trim().chars().all(|c| open.starts_with(c)) => fence = None,
                    Some(_) => {}
                    None if mark.len() >= 3 => fence = Some(mark),
                    None if container_start(inner).is_some() => depth += 1,
                    None if said.is_some_and(crate::page_layouts::is_end) => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    None if depth == 1 => {
                        let started = match &container {
                            Container::Tabs(_) => tab_line(inner),
                            Container::Layout(layout) => said.and_then(|said| layout.pane(said)).map(|name| (name, None)),
                        };
                        if let Some((name, os)) = started {
                            panes.push((name, os, Vec::new()));
                            continue;
                        }
                    }
                    None => {}
                }
                match (panes.last_mut(), &container) {
                    (Some((_, _, lines)), _) => lines.push(inner),
                    // (A component's lines before its first pane are a pane of their own; a tab set's are dropped)
                    (None, Container::Layout(_)) => panes.push((String::new(), None, vec![inner])),
                    (None, Container::Tabs(_)) => {}
                }
            }
            let panes: Vec<PageTab> = panes.into_iter().map(|(name, os, lines)| PageTab { name, os, parts: parts(&lines.join("\n")) }).collect();
            out.push(match container {
                Container::Tabs(side) => Part::Tabs { side, tabs: panes },
                Container::Layout(layout) => Part::Layout { layout, panes },
            });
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

/// The language of a block showing a website: ```` ```web:<address>:<height> ````.
pub const WEB_BLOCK: &str = "web";

/// The language a code block that runs is written in, or None for one that doesn't.
pub fn script_language(language: &str) -> Option<ScriptLanguage> {
    ScriptLanguage::of_block(language)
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

/// The variables a script uses, in order, as the services fill them: each a page variable its block's values are sent
/// for. In PowerShell each `$name` (`$null`, `$true`, `$false` and `$_` aren't); in Proxy Terminal's language each
/// `$name` and `let name =` (its own `$os`, `$env`, `$it` and the like aren't).
pub fn script_vars(script: &str, language: ScriptLanguage) -> Vec<String> {
    taskproxy::shell_view::script_variables(script, language)
}

/// The page's values, the project's and the global ones, as a page's prose is filled from them.
type PageScopes = (Map<String, Value>, HashMap<String, Value>, HashMap<String, Value>);

/// A key as its `{PLACEHOLDER}`, as Web UI's `toSnake` then upper case make it (`gitPat` is `GIT_PAT`).
pub fn token_of(key: &str) -> String {
    taskproxy::services::variable_names::to_snake(key, "_").to_uppercase()
}

/// Prose with its `{PLACEHOLDERS}` filled in, each with the variable it names (`variable_names::find`: the page's,
/// then the project's, then the global one, the first with a value), as Web UI fills a page's: a few passes so values
/// can hold placeholders, one with no value left as written. The app's own (`{APP_*}`, `{SESSION_*}`, `{PAGE_PATH}`)
/// are left as written, as `withoutAppTokens` keeps them.
pub fn fill(text: &str, values: &taskproxy::services::variable_names::Scopes) -> String {
    if !text.contains('{') {
        return text.to_string();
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
                match taskproxy::services::variable_names::find(token, values).filter(|_| !app.is_match(token)) {
                    Some(found) => {
                        replaced = true;
                        found.text()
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
    /// Moved from the first place to the second (dragged there).
    Move(usize, usize),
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

/// A save of the page's file: its text, the page as shown when it was asked (`from`), and the file's name when it's an
/// import into the page.
#[derive(Clone, Debug, PartialEq)]
struct PageSave {
    text: String,
    from: Box<Page>,
    import: Option<String>,
}

/// The pages' unsaved changes last sent to each project (by its id) that haven't landed yet, and which sending each
/// was: pages in two panes each keep theirs in one value (`_pageDrafts`), so each builds on the other's.
static SENT_DRAFTS: std::sync::LazyLock<Mutex<HashMap<String, (u64, Value)>>> = std::sync::LazyLock::new(Mutex::default);
static SENT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// What Suggest an Edit asks AI for a page whose named files changed.
pub const STALE_ASK: &str = "The files this page names changed since it was last updated. Update what the page says where those changes make it wrong or out of date, and nothing else.";

/// The runs a screen has seen finish, so one is acted on once: `run-changed` says Finished again for a run that ended
/// (its output cleared, say). Kept by project and terminal, the last run number each, so it never grows past the
/// terminals there are.
#[derive(Default)]
pub(crate) struct FinishedRuns(Mutex<HashMap<(String, String), Option<u64>>>);

impl FinishedRuns {
    /// Whether a `run-changed` payload says a run finished that wasn't seen finished before.
    pub(crate) fn first_finish(&self, payload: &Value) -> bool {
        if payload["run"]["status"] != "Finished" {
            return false;
        }
        let key = (payload["projectId"].as_str().unwrap_or_default().to_string(), payload["terminalId"].as_str().unwrap_or_default().to_string());
        let run = payload["run"]["run"].as_u64();
        let Ok(mut seen) = self.0.lock() else { return false };
        seen.insert(key, run) != Some(run)
    }
}

/// What a page's block waits for the project to be trusted to do again: a query run, a connection's tables read, or
/// a request sent.
#[derive(Clone)]
pub(crate) enum PageRetry {
    Query { key: String, code: String, changes: bool },
    Tables(String),
    Request { code: String, key: String, confirmed: bool },
}

enum Incoming {
    /// A block's action refused as the project isn't trusted: what to do again once it is, and why.
    Refused(PageRetry, String),
    Read { id: String, file: String, text: Result<String, String> },
    /// Files of the project's `.taskproxy/` changed on disk (`project-files-changed`), as through git or an editor.
    FilesChanged(Vec<String>),
    /// The page shown, read again after its file changed on disk, asked after `sent` saves of it had gone.
    Reread { id: String, text: String, sent: u64 },
    /// The page (by id, in the project it was loaded from) saved as `text`, from the page as it was shown then
    /// (`from`: what's shown now is replaced only while it's still that), its file's hash now `hash`.
    Saved { id: String, project: Option<String>, text: String, from: Box<Page>, hash: String },
    /// What changed in a stale page's named files since it last did, for Suggest an Edit.
    StaleChanges { id: String, result: Result<String, String> },
    /// A `taskproxy-tell` block's message went (or why not): the block, who, how.
    Told { index: usize, who: String, how: String, result: Result<(), String> },
    /// A save of the page (by id, in the project it was loaded from) failed, or was refused as its file changed since
    /// it was read (`save_conflict`).
    SaveFailed { id: String, project: Option<String>, err: String },
    /// The project's or the global variables changed.
    ValuesChanged,
    /// A script's masked copy, by its language and code (`script_ui`'s key), for the values of `round`.
    Preview { round: u64, script: String, masked: String },
    Started { id: String, project: String },
    StartedThere(crate::run_on::RemoteRun),
    /// Refused on another computer until asked: what waits, the environment (and computer) named, and whether it
    /// looks like it deletes data.
    AskEnv(EnvAsk, String, bool),
    Note(String, &'static str),
    AiModels(Result<Vec<crate::ai::AiModel>, String>),
    Written { id: String, result: Result<String, String> },
    Trusted(usize),
    /// What was read to import, for the page (by id) it was chosen on.
    Imported { body: String, before: bool, name: String, page: String },
    /// A file imported into the page (by id, in its project) and saved as `text`, from the page as it was shown then.
    ImportSaved { id: String, project: Option<String>, text: String, name: String, from: Box<Page>, hash: String },
    PageWritten { id: String, result: Result<String, String> },
    /// Pictures or files put into the project for the segment at `at` (pasted or dropped): their markdown, typed at
    /// the caret of its editor (`field`) when it's still edited, or added at its end.
    Placed { at: usize, field: Option<fabric_ui::Id>, markdown: Vec<String> },
    /// The project's files a file input's filter found.
    InputFiles { filter: String, files: Vec<String> },
    /// The project's API descriptions, for Import.
    ApiFiles(Result<Vec<String>, String>),
    /// A request block's answer, by the page and the block's place on it.
    /// With the project it was sent in.
    Answered { key: String, project: Option<String>, result: Result<Value, String> },
    /// A request's answer that's a picture, decoded off the window's thread.
    AnswerPicture { key: String, result: Result<fabric_ui::images::DecodedImage, String> },
    /// A run ended: its terminal and exit code (a runbook's step says how).
    RunEnded(String, i64),
    /// The project's pages naming files changed since they were.
    Stale(String, Value),
    /// The tab chosen in a tab set (its key) couldn't be kept, and why.
    TabNotKept(String, String),
    /// A website's height couldn't be kept: the website, and why.
    HeightNotKept(String, String),
}

/// What waits for a protected environment's question: a page script (with the project path it trusts first, if
/// any, and the other computer it runs on, None for this one), or a request (its text and its answer's key).
#[derive(Clone, Debug, PartialEq)]
pub enum EnvAsk {
    Script { script: String, language: ScriptLanguage, before: String, index: usize, trust: Option<String>, on: Option<crate::run_on::Match> },
    Request { code: String, key: String },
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
    /// Tabs chosen here, by project folder and tab set, shown at once while their patch of `_pageTabs` is on its way
    /// (2026-12-09: a tab clicked showed only once that patch had landed, so a click seemed to do nothing).
    tabs_chosen: HashMap<(String, String), String>,
    /// The tab set whose tab chosen last couldn't be kept, and why.
    tab_not_kept: Option<(String, String)>,
    /// The heights websites were sized to here, by project folder and website (None: back to its block's), shown at
    /// once while their patch of `_siteHeights` is on its way.
    site_heights: HashMap<(String, String), Option<f32>>,
    /// The website whose height couldn't be kept, and why.
    height_not_kept: Option<(String, String)>,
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
    pub ask_trust: Option<(String, ScriptLanguage, String, usize)>,
    /// The question asked when the project isn't trusted to run its blocks' queries or send their requests.
    block_trust: crate::trust::TrustAsk<PageRetry>,
    /// A run or request waiting to be confirmed in a protected environment, and the environment's name.
    pub confirm_env: crate::protect::Confirm<EnvAsk>,
    draft_changed: Option<Instant>,
    /// Scripts filled with their values and masked, by the script.
    previews: HashMap<String, String>,
    /// Those asked for with the values as they are now: one changed asks again (`refill_previews`).
    asked_previews: BTreeSet<String>,
    /// How many times the values have changed: an answer to an ask before the last change is left.
    preview_round: u64,
    /// Request blocks' answers.
    requests: requests::Answers,
    /// The Favorite and Trigger buttons beside a script's Run, and their dialogs.
    block_actions: block_actions::BlockActions,
    /// This computer's favorites, read once a frame when a script block is drawn (its star filled).
    favorites_seen: Option<Vec<Value>>,
    /// Query blocks' results, and a change waiting to be asked about.
    queries: queries::Queries,
    /// A runbook's run going on.
    pub runbook: Option<runbook::Running>,
    /// `taskproxy-tell` blocks' messages as drafted or edited, by page and block.
    tells: HashMap<String, String>,
    /// The project's pages naming files changed since they were (`docs_stale`), for the project it was read for, and
    /// the pages whose note was closed.
    pub stale: Option<(String, Value)>,
    stale_closed: BTreeSet<String>,
    asking_stale: bool,
    /// Code blocks' tokens, by their language and text.
    highlights: crate::code_block::Highlights,
    /// What this frame fills `{PLACEHOLDERS}` with (read once a frame, not once a segment), and each segment's parts
    /// and each prose part filled as they were for it: worked out again only when the text or the values change.
    values_now: PageScopes,
    parts_of: HashMap<String, std::rc::Rc<Vec<Part>>>,
    /// Each segment's height as last drawn, by its text's hash: (the width it was drawn at, its height). A segment out
    /// of sight is skipped with it (or an estimate before it's first drawn), and up to `MEASURED_A_FRAME` not drawn yet
    /// are drawn each frame out of sight, so the page's height settles without one long frame.
    heights: HashMap<u64, (f32, f32)>,
    measured_now: usize,
    filled: HashMap<String, std::rc::Rc<str>>,
    /// How many code blocks come before each segment's (`count_code_starts`).
    code_starts: Vec<usize>,
    /// How many saves of the page (Save, Import) have been sent: a read of its file asked before the last is old.
    saves_sent: u64,
    /// The page's saves, one at a time against the file as it was read (`base`): one refused as the file changed
    /// meanwhile (a pull, another computer) is kept, with Reload and Save Anyway by the Save button.
    saves: crate::save_conflict::Saves<PageSave>,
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
    /// A page's segment to scroll to once it shows (Search's result): the page's id, and the segment.
    pub reveal: Option<(String, usize)>,
    /// The heading a link followed named, and its page's id: scrolled to once that page shows.
    heading: Option<(String, String)>,
    /// What a search result found on a page, marked in its segment until the page is edited, another result opens, or
    /// Escape (`Shell::clear_found`).
    pub found: Option<PageFound>,
    /// A segment just moved by the keys, whose Edit button keeps focus.
    focus_segment: Option<usize>,
    /// The segment a queued move by the keys puts the moved one at, whose Edit button takes focus once it's moved.
    focus_after: Option<usize>,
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
    /// The logins offered for the page's websites.
    logins: crate::site_logins::SiteLogins,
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
    /// The page's pane has focus, so the keymap's own keys (Ctrl+S) are its: another pane's page leaves them.
    pub keys: bool,
    /// A PowerShell block's translation to Proxy Terminal, shown beside it once its PWSH label is clicked.
    converting: Option<convert::Converting>,
    /// The segment whose parts are being drawn in the page's own view (None in a segment's editor's preview, where a
    /// block isn't converted).
    shown_segment: Option<usize>,
    /// The task whose box was clicked in the parts being drawn: the text it's in, by where that is, and its number
    /// there (`markdown_in`).
    ticked: Option<(usize, usize)>,
    /// The page as last ticked, while the save that sent it is on its way: ticked again meanwhile, it's saved again,
    /// and nothing says it has unsaved changes.
    ticking: Option<Page>,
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
            let finished = FinishedRuns::default();
            taskproxy::events::listen(&app, move |event, payload| {
                if event == "run-changed"
                    && let (Some(terminal), Some(exit)) = (payload["terminalId"].as_str(), payload["run"]["exitCode"].as_i64())
                    && finished.first_finish(payload)
                {
                    if let Ok(mut inbox) = inbox.lock() {
                        inbox.push(Incoming::RunEnded(terminal.to_string(), exit));
                    }
                    wake();
                    return;
                }
                // (The project's and the global variables fill its scripts and requests)
                if event == "data-changed" {
                    if let Ok(mut inbox) = inbox.lock() {
                        inbox.push(Incoming::ValuesChanged);
                    }
                    wake();
                    return;
                }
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
        let block_actions = block_actions::BlockActions::new(app.clone(), wake.clone());
        Pages {
            tabs_chosen: HashMap::new(),
            tab_not_kept: None,
            site_heights: HashMap::new(),
            height_not_kept: None,
            ask_trust: None,
            block_trust: crate::trust::TrustAsk::default(),
            confirm_env: crate::protect::Confirm::default(),
            logins: crate::site_logins::SiteLogins::new(app.clone(), wake.clone()),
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
            preview_round: 0,
            requests: requests::Answers::default(),
            block_actions,
            favorites_seen: None,
            queries: queries::Queries::default(),
            runbook: None,
            stale: None,
            stale_closed: BTreeSet::new(),
            tells: HashMap::new(),
            asking_stale: false,
            highlights: crate::code_block::Highlights::new(wake.clone()),
            values_now: PageScopes::default(),
            parts_of: HashMap::new(),
            heights: HashMap::new(),
            measured_now: 0,
            filled: HashMap::new(),
            code_starts: Vec::new(),
            saves_sent: 0,
            saves: crate::save_conflict::Saves::default(),
            started: None,
            started_remote: None,
            run_on: crate::run_on::RunOn::new(run_on_app, wake.clone()),
            editing_title: false,
            follow: None,
            reveal: None,
            heading: None,
            found: None,
            focus_segment: None,
            focus_after: None,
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
            keys: true,
            converting: None,
            shown_segment: None,
            ticked: None,
            ticking: None,
        }
    }

    /// Shows a page of `segments` whose file has `saved`, in the project open now, without reading a file.
    #[cfg(test)]
    pub fn show_for_test(&mut self, saved: Vec<String>, segments: Vec<String>) {
        let page = Page { segments: saved.clone(), ..Page::default() };
        let now = Page { segments, ..Page::default() };
        self.loaded = Some(Loaded { id: String::from("p"), file: String::from(".taskproxy/pages/p.md"), base: String::new(), saved: page, now, segment_saved: saved });
        // (Saved against its file as it is on disk, as a page read from it is)
        let on_disk = taskproxy::shell_view::open_project_path(&self.app).and_then(|root| std::fs::read(std::path::Path::new(&root).join(".taskproxy/pages/p.md")).ok());
        self.saves.reset();
        self.saves.read(&on_disk.map_or_else(|| String::from(taskproxy::services::whole_files::NO_FILE), |bytes| taskproxy::services::whole_files::hash_of(&bytes)));
        self.project = self.open_project_id();
    }

    /// Whether the page loaded is `id`, from `project`.
    fn is_loaded(&self, id: &str, project: &Option<String>) -> bool {
        self.loaded.as_ref().is_some_and(|l| l.id == id) && self.project == *project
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
        crate::ui::spawn_command(app.turns(), ordered, async move {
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
        self.logins.close();
        // (The page before's values, never shown in this one's)
        self.previews.clear();
        self.refill_previews();
        self.input_files = inputs::Files::default();
        self.asked = Some(id.to_string());
        self.heading.take_if(|(page, _)| page != id);
        self.editing.clear();
        self.field_ids.clear();
        self.deleted = None;
        self.media.clear();
        self.editing_title = false;
        self.note = None;
        self.converting = None;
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
                    if let Some(language) = script_language(language) {
                        scripts.extend(script_vars(code, language));
                    }
                    scripts.extend(inputs::variables_of(language, code));
                    // (What a request keeps from its answer is the page's too)
                    if language == "taskproxy-request"
                        && let Ok(request) = taskproxy::services::page_requests::read(code)
                    {
                        scripts.extend(request.saves.into_iter().map(|(name, _)| name));
                    }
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
        // (Each once, whatever its case: names ignore case, and the first spelling is listed)
        let mut seen = BTreeSet::new();
        names.retain(|n| seen.insert(n.to_ascii_lowercase()));
        names
            .into_iter()
            .map(|name| {
                let value = self.page_value(&name).unwrap_or_default();
                (name, value)
            })
            .collect()
    }

    /// A page variable's value: set on the page, else its front matter's; the closest spelling of `name`, as the
    /// services look variables up (`variable_names::closest`: a block converted to Proxy Terminal, its names in lower
    /// case, still binds the page's `ProjectName`).
    fn page_value(&self, name: &str) -> Option<String> {
        let map = self.page_map();
        taskproxy::services::variable_names::closest(map.iter().map(|(k, v)| (0, k.as_str(), v)), name).and_then(|v| v.as_str().map(String::from))
    }

    /// The values the page `id` has, for a favorite run beside it: those set on it, then its front matter's. Its
    /// other variables (`variables` lists them all, empty) aren't here: sent empty, they'd hide the project's values.
    pub fn set_values(&self, id: &str) -> Vec<(String, String)> {
        if !self.loaded.as_ref().is_some_and(|l| l.id == id) {
            return Vec::new();
        }
        self.page_map().into_iter().map(|(k, v)| (k, v.as_str().unwrap_or_default().to_string())).collect()
    }

    /// The page values a script is sent with: those of its variables the page has.
    fn page_values(&self, script: &str, language: ScriptLanguage) -> Value {
        let mut out = serde_json::Map::new();
        for name in script_vars(script, language) {
            if let Some(value) = self.page_value(&name) {
                out.insert(name, Value::String(value));
            }
        }
        Value::Object(out)
    }

    /// Sets one of the page's variables (from Variables' Page scope): its scripts' values are filled again.
    pub fn set_value(&mut self, key: &str, value: &str) {
        // (Under the spelling it has already, if any: names ignore case)
        let key = self.values.keys().find(|k| k.eq_ignore_ascii_case(key)).cloned().unwrap_or_else(|| key.to_string());
        self.values.insert(key, value.to_string());
        self.refill_previews();
    }

    /// Asks again for each script and request filled with its values, which changed. Each keeps showing as it was
    /// until its answer; an answer to an earlier ask is left (2026-12-13: typing "Shop" could end showing "Sho", when
    /// the answers came out of order, and a project's variable changed wasn't shown until the app was opened again).
    fn refill_previews(&mut self) {
        self.asked_previews.clear();
        self.preview_round += 1;
    }

    /// The script or request kept under `key`, filled and masked, once answered; asked for with `command` and `args`
    /// when it hasn't been with the values as they are now.
    fn preview_of(&mut self, key: String, command: &str, args: impl FnOnce(&Self) -> Value) -> Option<String> {
        let shown = self.previews.get(&key).cloned();
        if self.asked_previews.insert(key.clone()) {
            let round = self.preview_round;
            self.call(command, args(self), move |result| result.ok().and_then(|v| v.as_str().map(String::from)).map(|masked| Incoming::Preview { round, script: key, masked }));
        }
        shown
    }

    /// What `{PLACEHOLDERS}` in the page's prose are filled from: the page's values, the project's and the global ones.
    fn fill_values(&self) -> PageScopes {
        let (project, global) = taskproxy::shell_view::variable_values(&self.app);
        (self.page_map(), project, global)
    }

    /// The page's values, as its blocks are sent them and look variables up in: those set on it, then its front
    /// matter's (one set on it hides its front matter's of the same name in any case).
    pub fn page_map(&self) -> Map<String, Value> {
        let mut out: Map<String, Value> = self.values.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect();
        if let Some(loaded) = &self.loaded {
            for (key, value) in &loaded.now.fields {
                if !out.keys().any(|k| k.eq_ignore_ascii_case(key)) {
                    out.insert(key.clone(), Value::String(value.clone()));
                }
            }
        }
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

    /// A segment's parts, split once for its text (found without copying it).
    fn parts(&mut self, text: &str) -> std::rc::Rc<Vec<Part>> {
        if let Some(found) = self.parts_of.get(text) {
            return found.clone();
        }
        if self.parts_of.len() > MOST_KEPT {
            self.parts_of.clear();
        }
        let found = std::rc::Rc::new(parts(text));
        self.parts_of.insert(text.to_string(), found.clone());
        found
    }

    /// How many code blocks come before each segment's, for numbering them in the page's order as `segment_of_block`
    /// counts them; worked out each frame from the parts kept.
    fn count_code_starts(&mut self) {
        // (Each frame, so nothing is copied: the page is lent out while its parts are found; a heading's or a line's
        // text holds no code)
        let loaded = self.loaded.take();
        let segments = loaded.as_ref().map(|l| l.now.segments.as_slice()).unwrap_or_default();
        let mut starts = std::mem::take(&mut self.code_starts);
        starts.clear();
        let mut before = 0;
        for segment in segments {
            starts.push(before);
            before += counts(&self.parts(segment)).0;
        }
        self.code_starts = starts;
        self.loaded = loaded;
    }

    /// Prose with its `{PLACEHOLDERS}` filled from this frame's values, filled once for them.
    fn filled(&mut self, prose: &str) -> std::rc::Rc<str> {
        if self.filled.len() > MOST_KEPT {
            self.filled.clear();
        }
        let (page, project, global) = &self.values_now;
        let values = taskproxy::services::variable_names::Scopes { page, project, global };
        self.filled.entry(prose.to_string()).or_insert_with(|| fill(prose, &values).into()).clone()
    }

    /// The page shown's id, once read.
    pub fn loaded_id(&self) -> Option<String> {
        self.loaded.as_ref().map(|l| l.id.clone())
    }

    /// The page shown: its title and subtitle.
    pub fn title(&self) -> Option<(String, String)> {
        self.loaded.as_ref().map(|l| (l.now.title.clone(), l.now.subtitle.clone()))
    }

    /// Whether the page differs from its file.
    pub fn changed(&self) -> bool {
        self.loaded.as_ref().is_some_and(|l| l.now != l.saved)
    }

    /// Whether all that differs from the page's file is what was just ticked, its save on its way.
    fn saving_tick(&self) -> bool {
        self.ticking.is_some() && self.ticking.as_ref() == self.loaded.as_ref().map(|l| &l.now)
    }

    /// Every page's unsaved changes kept with the project: as last sent, while that's on its way (another page in
    /// another pane may have sent its own a moment ago, which this one's mustn't undo).
    fn drafts(&self) -> Value {
        let sent = self.open_project_id().and_then(|project| SENT_DRAFTS.lock().ok().and_then(|sent| sent.get(&project).map(|(_, d)| d.clone())));
        sent.unwrap_or_else(|| taskproxy::shell_view::project_value(&self.app, "_pageDrafts").map(|(_, v)| v).unwrap_or(Value::Null))
    }

    fn receive(&mut self, item: Incoming) {
        match item {
            Incoming::FilesChanged(files) => {
                // (Pages may have changed: which are stale is read again)
                self.stale = None;
                if files.iter().any(|f| f == taskproxy::services::triggers::TRIGGERS_FILE) {
                    self.block_actions.triggers_changed();
                }
                let Some(l) = &self.loaded else { return };
                if files.contains(&l.file) {
                    let (id, file, sent) = (l.id.clone(), l.file.clone(), self.saves_sent);
                    self.call("get_project_file", json!({ "filePath": file }), move |result| {
                        result.ok().map(|v| Incoming::Reread { id, text: v.as_str().unwrap_or_default().to_string(), sent })
                    });
                }
            }
            // (Read before a save went out: the file as it was then, which the save has replaced since; the save's own
            // change is read again. Taken, it put the page back to the file before the save, 2026-12-10)
            Incoming::Reread { sent, .. } if sent != self.saves_sent => {}
            Incoming::Reread { id, text, .. } => {
                let Some(l) = self.loaded.as_mut().filter(|l| l.id == id && l.base != text) else { return };
                self.saves.read(&taskproxy::services::whole_files::hash_of(text.as_bytes()));
                let read = page_format::parse(&text);
                // (Its front matter's values may have changed)
                self.asked_previews.clear();
                self.preview_round += 1;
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
                // (Its saves are sent against the file as read here: one sent without it wrote over a page a pull had
                // changed, 2026-12-10)
                self.saves.reset();
                let text = match text {
                    Ok(text) => {
                        self.saves.read(&taskproxy::services::whole_files::hash_of(text.as_bytes()));
                        text
                    }
                    // (A page added to the navigation has no file until it's saved: it opens empty, as the web one's,
                    // and its save makes the file, refused if one was made meanwhile)
                    Err(err) if err.contains("File not found") => String::new(),
                    // (Saved against no file: refused while it can't be read)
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
                self.refill_previews();
                self.project = self.open_project_id();
                // A page just made: its first segment, ready to type in
                if fresh {
                    self.add(false);
                }
            }
            // (Only onto the page saved, while it's the one loaded: another's saved state and draft were replaced)
            Incoming::Saved { id, project, .. } | Incoming::ImportSaved { id, project, .. } | Incoming::SaveFailed { id, project, .. } if !self.is_loaded(&id, &project) => {}
            Incoming::Saved { text, from, hash, .. } => {
                if let crate::save_conflict::Answered::Saved(Some((next, base, force))) = self.saves.answered(Ok(hash)) {
                    self.send_save(next, base, force);
                }
                let Some(l) = self.loaded.as_mut() else { return };
                l.saved = page_format::parse(&text);
                l.base = text;
                // (Saved by ticking a task: nothing said, and editors open with nothing changed in them stay open)
                let ticked = self.ticking.as_ref() == Some(&l.now);
                if ticked && l.now != *from {
                    // (Another ticked meanwhile: its save is on its way)
                    l.segment_saved = l.saved.segments.clone();
                    return;
                }
                self.ticking = None;
                if l.now != *from {
                    // Changed here while it was saving: those changes are kept, unsaved, on the file as it is now
                    // (2026-12-10: the page was put back to what was sent, so what was typed meanwhile was lost)
                    self.keep_draft();
                    self.note = Some((String::from("Page saved. Changes made while it was saving aren't saved yet."), "warning"));
                    self.leave = self.leave.take().filter(|l| !l.saving);
                    return;
                }
                l.now = l.saved.clone();
                l.segment_saved = l.now.segments.clone();
                self.forget_draft();
                if !ticked {
                    self.editing.clear();
                    self.note = Some((String::from("Page saved."), "success"));
                }
                // Save and Leave: saved, so on to where it was going
                if let Some(leave) = self.leave.take_if(|l| l.saving) {
                    self.follow = Some(leave.to);
                }
            }
            Incoming::SaveFailed { err, .. } => {
                // (Refused as the file changed since it was read: kept, its alert by the Save button)
                let err = match self.saves.answered(Err(err)) {
                    crate::save_conflict::Answered::Conflict => crate::save_conflict::conflict_text(PAGE_FILE),
                    crate::save_conflict::Answered::Failed(err) => err,
                    crate::save_conflict::Answered::Saved(_) => return,
                };
                // (What was ticked is a change not saved, kept as any other)
                if self.ticking.take().is_some() {
                    self.keep_draft();
                }
                match self.leave.as_mut().filter(|l| l.saving) {
                    Some(leave) => {
                        leave.saving = false;
                        leave.error = Some(err);
                    }
                    None if self.saves.conflict.is_some() => {}
                    None => self.note = Some((err, "danger")),
                }
            }
            Incoming::InputFiles { filter, files } => {
                self.input_files.0.insert(filter, Some(files));
            }
            Incoming::Answered { key, project, result } => self.answered(key, project, result),
            Incoming::Refused(retry, err) => self.refused(retry, err),
            Incoming::AnswerPicture { key, result } => self.answer_picture(key, result),
            Incoming::RunEnded(terminal, exit) => self.runbook_ended(&terminal, exit),
            Incoming::Stale(project, found) => {
                self.asking_stale = false;
                self.stale = Some((project, found));
            }
            Incoming::Preview { round, script, masked } => {
                if round == self.preview_round {
                    self.previews.insert(script, masked);
                }
            }
            Incoming::ValuesChanged => self.refill_previews(),
            Incoming::Started { id, project } => self.started = Some((id, project)),
            Incoming::StartedThere(run) => self.started_remote = Some(run),
            Incoming::AskEnv(ask, env, deletes) => self.confirm_env.ask(ask, env, deletes),
            Incoming::Note(note, variant) => self.note = Some((note, variant)),
            Incoming::TabNotKept(key, err) => self.tab_not_kept = Some((key, err)),
            Incoming::HeightNotKept(key, err) => self.height_not_kept = Some((key, err)),
            Incoming::Told { index, who, how, result } => self.told(index, &who, &how, result),
            Incoming::StaleChanges { id, result } => {
                if self.loaded.as_ref().is_some_and(|l| l.id == id) {
                    match result {
                        Ok(changes) if changes.trim().is_empty() => self.note = Some((String::from("The files it names show no change to read."), "info")),
                        Ok(changes) => self.write_page_with_ai_about(STALE_ASK, &format!("What changed in the files the page names, since the page last changed (a diff):\n\n{changes}")),
                        Err(err) => self.note = Some((err, "danger")),
                    }
                }
            }
            Incoming::AiModels(result) => self.ai_models_read(result),
            Incoming::Written { id, result } => self.written(id, result),
            Incoming::Trusted(at) => self.trusted_then_write(at),
            // (Into the page it was chosen on, only while that's the page shown)
            Incoming::Imported { body, before, name, page } => {
                if self.loaded.as_ref().is_some_and(|l| l.id == page) {
                    self.imported(&body, before, &name);
                }
            }
            Incoming::ApiFiles(result) => self.bar.api_files = Some(result),
            Incoming::ImportSaved { id, project, text, name, from, hash } => {
                let replaced = self.loaded.as_ref().is_some_and(|l| l.now == *from);
                self.receive(Incoming::Saved { id, project, text, from, hash });
                self.note = Some(if replaced {
                    (format!("Imported {name} into this page."), "success")
                } else {
                    (format!("Imported {name} into this page's file. Changes made meanwhile aren't saved yet: Revert shows the page with it."), "warning")
                });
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
        // (What's sent is what the next page's drafts build on, until it lands)
        let seq = SENT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut sent) = SENT_DRAFTS.lock() {
            sent.insert(project.clone(), (seq, fields["_pageDrafts"].clone()));
        }
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let patch = json!({ "id": project, "patch": { "set": fields }, "screen": "native-pages" });
            let kept = match Args::new(patch) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            if let Ok(mut sent) = SENT_DRAFTS.lock()
                && sent.get(&project).is_some_and(|(at, _)| *at == seq)
            {
                sent.remove(&project);
            }
            // (Said by the page's unsaved-changes note, 2026-12-09: the failure was dropped, so changes thought kept
            // for after a restart weren't)
            if let (Err(err), Ok(mut inbox)) = (kept, inbox.lock()) {
                inbox.push(Incoming::Note(format!("The page's changes couldn't be kept as a draft: {err}"), "warning"));
                wake();
            }
        });
    }

    fn changed_now(&mut self) {
        self.draft_changed = Some(Instant::now());
        // (Edited: what a search found was in the page as it was)
        self.found = None;
        let wake = self.wake.clone();
        taskproxy::app::spawn(async move {
            tokio::time::sleep(DRAFT_DELAY).await;
            wake();
        });
    }

    /// Saves the page to its file.
    pub fn save(&mut self) {
        let Some(save) = self.page_save() else { return };
        self.queue_save(save);
    }

    /// The page as shown now, as a save of its file.
    fn page_save(&self) -> Option<PageSave> {
        let l = self.loaded.as_ref()?;
        Some(PageSave { text: page_format::write(&l.now), from: Box::new(l.now.clone()), import: None })
    }

    /// Sends `save` now, or after the save on its way (`save_conflict::Saves`).
    fn queue_save(&mut self, save: PageSave) {
        if let Some((save, base, force)) = self.saves.save(save) {
            self.send_save(save, base, force);
        }
    }

    /// Sends a save of the page's file against the file as read (`base`), or over it (`force`).
    fn send_save(&mut self, save: PageSave, base: String, force: bool) {
        let Some(l) = &self.loaded else { return };
        self.saves_sent += 1;
        let (id, project) = (l.id.clone(), self.project.clone());
        let args = json!({ "filePath": l.file, "contents": save.text, "base": base, "force": force });
        self.call("save_page_file", args, move |result| {
            Some(match result {
                Ok(hash) => {
                    let hash = hash.as_str().unwrap_or_default().to_string();
                    let PageSave { text, from, import } = save;
                    match import {
                        Some(name) => Incoming::ImportSaved { id, project, text, name, from, hash },
                        None => Incoming::Saved { id, project, text, from, hash },
                    }
                }
                Err(err) => Incoming::SaveFailed { id, project, err },
            })
        });
    }

    /// The alert of a save refused as the page's file changed since it was read, by the Save button: Reload (asked
    /// first: the page's changes are lost) reads the file again; Save Anyway writes the page as it is now over it (an
    /// import refused: the page with the file imported).
    fn conflict_ui(&mut self, ui: &mut Ui) {
        match self.saves.ui(ui, PAGE_FILE) {
            Some(crate::save_conflict::Choice::Reload) => self.reload(),
            Some(crate::save_conflict::Choice::SaveAnyway) => {
                let anyway = match self.saves.conflict.as_ref().is_some_and(|c| c.import.is_some()) {
                    true => self.saves.save_anyway(),
                    false => self.page_save().and_then(|save| self.saves.save_anyway_with(save)),
                };
                if let Some((save, base, force)) = anyway {
                    self.send_save(save, base, force);
                }
            }
            None => {}
        }
    }

    /// Reads the page's file again, its changes here dropped (Reload, asked first).
    fn reload(&mut self) {
        let Some(id) = self.loaded_id() else { return };
        self.forget_draft();
        self.loaded = None;
        self.editing.clear();
        self.open(&id);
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
            SegmentOp::Move(from, to) => self.move_segment(from, to),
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


    /// Runs a page's script, with its values filled in by the services.
    fn run(&mut self, script: &str, language: ScriptLanguage, before: &str, index: usize) {
        // Page scripts come from the repository, so a project not trusted yet is asked about first (on another
        // computer, it trusts its own copy)
        let open = taskproxy::shell_view::open_project(&self.app).filter(|_| self.run_on.target().is_none());
        let trusted = taskproxy::shell_view::app_value(&self.app, "app-trusted-projects");
        if let Some(open) = &open
            && !trusted.as_array().is_some_and(|t| t.iter().any(|p| p.as_str() == Some(open.path.as_str())))
        {
            self.ask_trust = Some((script.to_string(), language, before.to_string(), index));
            return;
        }
        let on = self.run_on.target();
        self.start_run(script, language, before, index, None, false, on);
    }

    /// The open project's active environment when it's protected (running there asks first).
    pub fn protected_now(&self) -> Option<String> {
        taskproxy::shell_view::protected_environment(&self.app)
    }

    /// Runs a page script, here or on the other computer `on`; with `trust`, the project at that path trusted first
    /// (before the run, which Rust checks).
    #[allow(clippy::too_many_arguments)]
    fn start_run(&mut self, script: &str, language: ScriptLanguage, before: &str, index: usize, trust: Option<String>, confirmed: bool, on: Option<crate::run_on::Match>) {
        // In a protected environment, asked first (another computer's own is asked once it refuses)
        if !confirmed
            && on.is_none()
            && let Some(env) = self.protected_now()
        {
            let deletes = crate::protect::deletes_data(script);
            self.confirm_env.ask(EnvAsk::Script { script: script.to_string(), language, before: before.to_string(), index, trust, on }, env, deletes);
            return;
        }
        let project = taskproxy::shell_view::open_project(&self.app).map(|p| p.name).unwrap_or_else(|| String::from("Project"));
        let page = self.loaded.as_ref().map(|l| l.now.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| String::from("Page"));
        let last = if before.is_empty() { format!("#{index}") } else { before.to_string() };
        let name = run_name(&project, &page, &last);
        self.runbook_ran(index, &name);
        let args = json!({ "terminalId": name, "script": script, "pageValues": self.page_values(script, language), "language": language.arg(), "confirmed": confirmed });
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        // On another computer that has the project open too, the block saved on its page runs there. That computer
        // refuses one in a protected environment of its own until it's confirmed, so it's asked here, naming it and
        // the computer, and sent again confirmed after Yes (2026-12-10: refused there, it could never be confirmed)
        if let Some(target) = on {
            let ask = EnvAsk::Script { script: script.to_string(), language, before: before.to_string(), index, trust, on: Some(target.clone()) };
            let script = script.to_string();
            taskproxy::app::spawn(async move {
                let item = match crate::run_on::run_page_script(&app, &target, &name, &script, language, args["pageValues"].clone(), confirmed).await {
                    Ok(run) => Incoming::StartedThere(run),
                    Err(err) => match crate::run_on::refused_there(&err, &target).filter(|_| !confirmed) {
                        Some(env) => Incoming::AskEnv(ask, env, crate::protect::deletes_data(&script)),
                        None => Incoming::Note(err, "warning"),
                    },
                };
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(item);
                }
                wake();
            });
            return;
        }
        taskproxy::app::spawn_ordered(self.app.turns(), async move {
            let call = |name: &'static str, args: Value| {
                let app = app.clone();
                async move { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, Args::new(args)?).await }
            };
            // (Added to the list by the services, not sent whole as seen when asked: a trust from another screen not
            // landed yet was dropped, 2026-12-09)
            if let Some(path) = trust
                && let Err(err) = call("trust_project", json!({ "path": path, "screen": "native-pages" })).await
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

    /// A block's query or request refused as the project isn't trusted: asked to trust it, to do it again once it is;
    /// any other refusal is the block's answer.
    pub(crate) fn refused(&mut self, retry: PageRetry, err: String) {
        match &retry {
            PageRetry::Query { key, .. } => {
                let shown = self.queries.shown.entry(key.clone()).or_default();
                shown.busy = false;
            }
            PageRetry::Tables(connection) => {
                self.queries.tables.remove(connection);
            }
            PageRetry::Request { key, .. } => {
                self.requests.sent.remove(key);
            }
        }
        if !self.block_trust.ask_if_refused(&self.app, &err, retry) {
            self.note = Some((err, "danger"));
        }
    }

    /// The question asked when a block's query or request was refused, and what it does again once trusted.
    fn block_trust_ui(&mut self, ui: &mut Ui) {
        for (retry, err) in self.queries.take_refused() {
            self.refused(retry, err);
        }
        let wake = self.wake.clone();
        match self.block_trust.ui(ui, &self.app, &wake) {
            Some(PageRetry::Query { key, code, changes }) => self.run_query(&key, &code, changes, false),
            Some(PageRetry::Tables(connection)) => self.ask_tables(&connection),
            Some(PageRetry::Request { code, key, confirmed }) => self.send_request(&code, &key, confirmed),
            None => {}
        }
    }

    /// The question before running a script from a project not trusted yet, as the web page's.
    fn trust_ui(&mut self, ui: &mut Ui) {
        let Some((script, language, before, index)) = self.ask_trust.clone() else { return };
        let path = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        let mut open = true;
        let mut run = false;
        ui.dialog(&mut open, "Run Script From This Project?", |ui| {
            ui.wrapped_label(&format!("This script comes from the files in {path} and can do anything your user account can do. Only continue if you trust this project."));
            ui.text_view(&script, "The script", fabric_ui::widgets::TextBoxOptions { rows: 10, most: 480.0, ..Default::default() });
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
            let on = self.run_on.target();
            self.start_run(&script, language, &before, index, Some(path), false, on);
        }
    }

    /// A note over a page naming files changed since it was: which, and when, to check it's still right. The
    /// project's stale pages are read once it's open, and again when its files change.
    fn stale_ui(&mut self, ui: &mut Ui) {
        let Some(project) = taskproxy::shell_view::open_project_path(&self.app) else { return };
        if self.stale.as_ref().is_none_or(|(p, _)| *p != project) && !self.asking_stale {
            self.asking_stale = true;
            let asked = project.clone();
            self.call("docs_stale", json!({}), move |r| Some(Incoming::Stale(asked, r.unwrap_or(Value::Array(Vec::new())))));
        }
        let Some(id) = self.loaded.as_ref().map(|l| l.id.clone()) else { return };
        if self.stale_closed.contains(&id) {
            return;
        }
        let Some(page) = self.stale.as_ref().and_then(|(_, list)| list.as_array()?.iter().find(|p| p["id"] == id.as_str()).cloned()) else { return };
        let named: Vec<String> = page["changed"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                let at = c["at"].as_i64().and_then(|s| chrono::DateTime::from_timestamp(s, 0)).map(|t| crate::clock::local(&t).format("%Y-%m-%d").to_string()).unwrap_or_default();
                format!("{} ({at})", c["path"].as_str().unwrap_or_default())
            })
            .collect();
        let said = format!("This page names files changed since it last changed: {}. Check it's still right: edit and save what isn't, or say it's still right.", named.join(", "));
        if crate::widgets::alert(ui, &said, "warning", true) {
            self.stale_closed.insert(id.clone());
        }
        // (AI reads what changed in them and drafts the page's update, to review and save, or revert)
        if crate::widgets::button(ui, "Suggest an Edit", "secondary").clicked() {
            let page = id.clone();
            self.call("docs_stale_changes", json!({ "page": page.clone() }), move |result| Some(Incoming::StaleChanges { id: page, result: result.map(|v| v.as_str().unwrap_or_default().to_string()) }));
        }
        // (Nothing to change: the page notes the day it was checked, a change of its own, which git carries to the team.
        // Only without unsaved changes, which it would save with it)
        if !self.changed() && crate::widgets::button(ui, "It's Still Right", "secondary").clicked() {
            self.mark_checked(&crate::clock::now().format("%Y-%m-%d").to_string());
            self.stale_closed.insert(id);
        }
    }

    /// Notes in the page's front matter that it was checked on `day` (`checked`), and saves it: the page has changed
    /// since the files it names, so it isn't stale until they change again.
    pub fn mark_checked(&mut self, day: &str) {
        let Some(l) = self.loaded.as_mut() else { return };
        l.now.fields.retain(|(name, _)| name != "checked");
        l.now.fields.push((String::from("checked"), day.to_string()));
        self.save();
    }

    /// The question before running a script or sending a request in a protected environment, naming it.
    fn env_ui(&mut self, ui: &mut Ui) {
        let what = match self.confirm_env.pending.as_ref() {
            None => return,
            Some((EnvAsk::Script { .. }, _)) => "run this script",
            Some((EnvAsk::Request { .. }, _)) => "send this request",
        };
        match self.confirm_env.ui(ui, what) {
            Some(EnvAsk::Script { script, language, before, index, trust, on }) => self.start_run(&script, language, &before, index, trust, true, on),
            Some(EnvAsk::Request { code, key }) => self.send_request(&code, &key, true),
            None => {}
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
        self.favorites_seen = None;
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
        self.show_heading();
        // Ctrl+S (Cmd+S on macOS) saves, as Save does
        if self.keys && ui.action("save") {
            if self.changed() {
                self.save();
            } else {
                self.note = Some((String::from("This page has no changes to save."), "info"));
            }
        }
        // (What's seen of the page: in the shell's page scroll area its room goes on far past the pane)
        let page_rect = ui.max_rect().intersect(&ui.clip_rect());
        // The page's top bar: Add and the page's tools at the left, Revert and Save at the right, as the web page's
        self.page_bar_ui(ui, true);
        self.conflict_ui(ui);
        self.stale_ui(ui);
        self.bar_dialogs_ui(ui);
        self.trust_ui(ui);
        self.block_trust_ui(ui);
        self.env_ui(ui);
        self.block_actions.ui(ui);
        if let Some(note) = self.block_actions.note.take() {
            self.note = Some(note);
        }
        self.revert_ui(ui);
        self.leave_ui(ui);
        if crate::ai::is_on(&self.app, "pages") && self.ai.models.is_none() {
            self.load_ai_models();
        }
        if self.changed() && !self.saving_tick() {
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
            // (Ids of its own: the unsaved warning shown above once a key is typed took the focus, so only the first
            // letter of a title was kept, 2026-12-21)
            ui.push_id("page-title", |ui| self.title_ui(ui));
        }
        self.read_values();
        self.count_code_starts();
        self.measured_now = 0;
        let screen = std::cell::RefCell::new(&mut *self);
        crate::layout::page_scroll_area(ui, "page", |ui| {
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
        if let Some(at) = self.focus_after.take() {
            self.focus_segment = Some(at);
        }
    }

    /// One of the page's bars, as the web page's: Add (at the start of the page from the top bar, at its end from
    /// the bottom one), the top bar's tools, then at the right Revert (while there are changes) and Save.
    fn page_bar_ui(&mut self, ui: &mut Ui, top: bool) {
        let changed = self.changed() && !self.saving_tick();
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
                    self.runbook_bar_ui(ui);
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

    /// The page's title, for a question about it.
    fn called(&self) -> String {
        self.loaded.as_ref().map(|l| l.now.title.trim().to_string()).filter(|t| !t.is_empty()).unwrap_or_else(|| String::from("This page"))
    }

    /// Revert This Page?, asked before the page's unsaved changes are discarded, since they can't be brought back.
    fn revert_ui(&mut self, ui: &mut Ui) {
        if !self.ask_revert {
            return;
        }
        let page = self.called();
        let mut open = true;
        let mut revert = false;
        ui.dialog(&mut open, "Revert This Page?", |ui| {
            ui.wrapped_label(&format!("Discard every change to {page} that isn't saved? It shows as it is saved."));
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
        let page = self.called();
        let mut open = true;
        let (mut stay, mut without, mut save) = (false, false, false);
        ui.dialog(&mut open, "Unsaved Changes", |ui| {
            ui.wrapped_label(&format!("{page} has changes that aren't saved. Save them before leaving?"));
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

    /// Opens search's result on page `id`: its segment scrolled to, what it `found` marked there.
    pub fn show_found(&mut self, id: &str, segment: usize, found: fabric_ui::widgets::Found) {
        self.reveal = Some((id.to_string(), segment));
        self.found = Some(PageFound { id: id.to_string(), segment, found, shown_at: None, revealed: false, tries: 0, drawn_at: None });
    }

    /// What's found in segment `at` of the page shown, to mark there.
    fn found_in(&self, at: usize) -> Option<fabric_ui::widgets::Found> {
        let id = &self.loaded.as_ref()?.id;
        self.found.as_ref().filter(|f| f.id == *id && f.segment == at).map(|f| f.found.clone())
    }

    /// After segment `at` (drawn in `rect`) showed what was found (`first`, where the first place was): scrolled to
    /// until it's in sight, and the segment outlined in the accent colour, fading over `FOUND_OUTLINE_FADE` (shown
    /// as it is while motion is reduced).
    fn found_drawn(&mut self, ui: &mut Ui, rect: Rect, first: Option<Rect>) {
        let now = ui.ctx().input().time;
        let theme = ui.theme().clone();
        let seen = ui.clip_rect();
        let Some(f) = self.found.as_mut() else { return };
        f.drawn_at = first;
        if !f.revealed {
            match first {
                Some(place) if seen.contains(place.min) && seen.contains(place.max) => f.revealed = true,
                Some(place) if f.tries < FOUND_TRIES => {
                    f.tries += 1;
                    ui.scroll_to_rect(place.expand(theme.text_size * 2.0));
                    ui.ctx().request_repaint_after(0.0);
                }
                // (Not shown as text: the segment was scrolled to)
                _ => f.revealed = true,
            }
        }
        f.shown_at.get_or_insert(now);
        let left = f.outline(now, theme.reduce_motion);
        if left > 0.0 {
            ui.paint_stroke(rect.expand(3.0), theme.accent.alpha(left), theme.radius, 2.0);
            if !theme.reduce_motion {
                ui.ctx().request_repaint_after(1.0 / 60.0);
            }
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
        // (Search's result: scrolled to, drawn or not)
        if self.reveal.as_ref().is_some_and(|(id, segment)| *id == l.id && *segment == at) {
            ui.scroll_to_rect(Rect::from_min_size(start, vec2(width, height_now)));
            self.reveal = None;
        }
        let near = Rect::from_min_size(start, vec2(width, height_now)).intersect(&ui.clip_rect().expand(SIGHT_MARGIN)).is_positive();
        let measure = known.is_none_or(|(w, _)| w != width) && self.measured_now < MEASURED_A_FRAME;
        let found = self.found_in(at);
        let keep = editing || dragged == Some(at) || self.focus_segment == Some(at) || found.is_some();
        let skip = !near && !keep && !measure;
        if !near && !keep && measure {
            self.measured_now += 1;
        }
        let mut b = ui.child_ui(body, Direction::Vertical);
        let mut first_found = None;
        if skip {
            // (Its text still there for a screen reader, which can ask to see it)
            let rect = Rect::from_min_size(body.min, vec2(body.width(), height_now));
            let id = b.make_id(("segment-text", at));
            let r = b.interact(rect, id, Sense::HOVER);
            let (_, text) = kind_of(&segment);
            b.access(&r, Role::Group, &text);
            b.reserve(rect);
        } else if editing && !matches!(kind_of(&segment).0, 1..=7) {
            // A markdown segment's editor shows its own preview (its split, Both, Markdown or Preview): the editor
            // takes the width, with what Find marks drawn in that preview
            first_found = crate::webui_md::with_found(found.as_ref(), || self.editor_ui(&mut b, at)).1;
        } else if editing {
            // (A heading or a line has no preview in its editor: it shows itself beside it)
            let half = (body.width() - 8.0) / 2.0;
            let edit_rect = Rect::from_min_max(body.min, vec2(body.min.x + half, body.max.y));
            let mut e = b.child_ui(edit_rect, Direction::Vertical);
            self.editor_ui(&mut e, at);
            let used = e.used_rect();
            drop(e);
            let shown_rect = Rect::from_min_max(vec2(body.min.x + half + 8.0, body.min.y), body.max);
            let mut s = b.child_ui(shown_rect, Direction::Vertical);
            first_found = crate::webui_md::with_found(found.as_ref(), || self.shown_ui(&mut s, at)).1;
            let used2 = s.used_rect();
            drop(s);
            b.reserve(Rect::from_min_max(body.min, vec2(body.max.x, used.max.y.max(used2.max.y))));
        } else {
            first_found = crate::webui_md::with_found(found.as_ref(), || self.shown_ui(&mut b, at)).1;
            self.step_ui(&mut b, at);
        }
        let used = b.used_rect();
        drop(b);
        let height = (used.max.y - start.y).max(tools_w);
        if found.is_some() {
            self.found_drawn(ui, Rect::from_min_size(start, vec2(width, height)), first_found);
        }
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
            // (Queued, with its focus to follow it: the list can't change while it's drawn)
            if at > 0 && ui.action("list.moveUp") {
                self.op = Some(SegmentOp::MoveUp(at));
                self.focus_after = Some(at - 1);
            } else if at + 1 < self.loaded.as_ref().map_or(0, |l| l.now.segments.len()) && ui.action("list.moveDown") {
                self.op = Some(SegmentOp::MoveDown(at));
                self.focus_after = Some(at + 1);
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
                    self.op = Some(SegmentOp::Move(from, to));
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
                // The markdown beside its preview, drawn as the page draws the segment
                let rows = text.lines().count().clamp(6, 30);
                let page_key = format!("page:{}#{at}", self.loaded.as_ref().map(|l| l.id.clone()).unwrap_or_default());
                let app = self.app.clone();
                let mut ticked = None;
                let edit = crate::layout::markdown_editor_with(ui, &app, ("segment", at), &mut text, crate::layout::MarkdownEditor::new("Segment content", rows), |ui, shown| {
                    let found = self.parts(shown);
                    let (mut index, mut tab_sets) = (self.code_starts.get(at).copied().unwrap_or_default(), 0);
                    ui.segment(12.0, |ui| self.parts_ui(ui, &found, &page_key, &mut index, &mut tab_sets));
                    ticked = self.ticked_in(&found);
                });
                edited |= edit.changed;
                // (A task ticked in the preview is ticked in the markdown being edited)
                if let Some(toggled) = ticked.and_then(|task| self.toggled(&text, task)) {
                    text = toggled;
                    edited = true;
                }
                if let Some(r) = edit.field {
                    self.field_ids.insert(at, r.id);
                    ui.tooltip(&r, "Paste a picture, or drop pictures and videos here, to put them into the page");
                    if self.focus_editor == Some(at) {
                        self.focus_editor = None;
                        ui.ctx().request_focus(r.id);
                    }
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

    /// The segment shown: its markdown, a heading or a line, and its code blocks with Copy (and Run, for a script block).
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
            // (Its `{PLACEHOLDERS}` filled and its links followed, as the prose of any other segment)
            1..=6 => {
                let key = format!("page:{}#{at}", l.id);
                let filled = self.filled(&segment);
                self.prose_ui(ui, &key, &segment, &filled);
                return;
            }
            _ => {}
        }
        if text.is_empty() {
            ui.weak("Empty segment.");
            return;
        }
        // (Code blocks are numbered in the page's order, from the segments before it: numbered from 1 in each segment,
        // two segments' request blocks shared one answer and a runbook's run marked another step, 2026-12-10)
        let mut index = self.code_starts.get(at).copied().unwrap_or_default();
        let page_key = format!("page:{}#{at}", l.id);
        let found = self.parts(&text);
        // (In the theme's segment look, see-through, Web UI's 1.5 × padding inside, as the web page's segments)
        let mut tab_sets = 0;
        self.shown_segment = Some(at);
        ui.segment(12.0, |ui| self.parts_ui(ui, &found, &page_key, &mut index, &mut tab_sets));
        self.shown_segment = None;
        if let Some(task) = self.ticked_in(&found) {
            self.tick(at, task);
        }
    }

    /// Prose of the page drawn as `filled` has it: a link clicked in it followed, and a task's box clicked noted
    /// (`ticked`) by the text it's written in, `prose`.
    fn prose_ui(&mut self, ui: &mut Ui, key: &str, prose: &str, filled: &str) {
        let base = links::base_of(&format!(".taskproxy/pages/{}.md", self.loaded_id().unwrap_or_default()));
        let reading = crate::webui_md::Reading { base: Some(&base), ..crate::webui_md::Reading::WEB };
        let (link, ticked) = crate::webui_md::with_tasks(|| crate::webui_md::prose_ui(ui, key, filled, reading));
        if let Some(ticked) = ticked {
            self.ticked = Some((prose.as_ptr() as usize, ticked.task));
        }
        if let Some(url) = link {
            self.link(&url);
        }
    }

    /// The number, among the tasks of the segment `found` was read from, of the task clicked while it was drawn.
    fn ticked_in(&mut self, found: &[Part]) -> Option<usize> {
        let (at, task) = self.ticked.take()?;
        let mut before = 0;
        for text in markdown_in(found) {
            if text.as_ptr() as usize == at {
                return Some(before + task);
            }
            before += crate::webui_md::prose_tasks(&self.filled(text), crate::webui_md::Reading::WEB).len();
        }
        None
    }

    /// `segment` with its task number `task` ticked or unticked, or why it can't be, said.
    fn toggled(&mut self, segment: &str, task: usize) -> Option<String> {
        let (page, project, global) = &self.values_now;
        let toggled = toggle_task(segment, task, &taskproxy::services::variable_names::Scopes { page, project, global });
        if toggled.is_none() {
            self.note = Some((String::from("This box can't be changed here: a variable's value holds it, not the page."), "info"));
        }
        toggled
    }

    /// Ticks (or unticks) task number `task` of the segment `at`, and saves the page: with other changes not saved
    /// yet, it's one more of them, saved with Save.
    fn tick(&mut self, at: usize, task: usize) {
        let Some(segment) = self.loaded.as_ref().and_then(|l| l.now.segments.get(at).cloned()) else { return };
        let Some(toggled) = self.toggled(&segment, task) else { return };
        let Some(l) = self.loaded.as_mut() else { return };
        let saved = l.now == l.saved || self.ticking.as_ref() == Some(&l.now);
        l.now.segments[at] = toggled;
        if saved {
            self.ticking = Some(l.now.clone());
            self.save();
        } else {
            self.changed_now();
        }
    }

    /// A segment's parts drawn in order, `index` numbering its code blocks and `tab_sets` its tabs.
    fn parts_ui(&mut self, ui: &mut Ui, found: &[Part], page_key: &str, index: &mut usize, tab_sets: &mut usize) {
        for (nth, part) in found.iter().enumerate() {
            match part {
                // (With Web UI's elements it holds drawn, as Files' Preview draws a page file: one renderer)
                Part::Prose(prose) => {
                    let filled = self.filled(prose);
                    // (Ids of its own, the same whatever shows above it)
                    ui.push_id(("prose", nth), |ui| self.prose_ui(ui, page_key, prose, &filled));
                }
                Part::Code { language, code, before, title } => {
                    *index += 1;
                    let at = *index;
                    ui.push_id(("code", at), |ui| self.code_ui(ui, language, title, code, before, at));
                }
                Part::Media(media) => ui.push_id(("media", &media.path), |ui| self.media.ui(ui, media)),
                Part::Gallery(items) => ui.push_id(("gallery", &items[0].path), |ui| self.media.gallery_ui(ui, items)),
                Part::Tabs { side, tabs } => {
                    *tab_sets += 1;
                    let key = format!("{page_key}#tabs{tab_sets}");
                    ui.push_id(("tabs", *tab_sets), |ui| self.tabs_ui(ui, &key, *side, tabs, index, tab_sets));
                }
                Part::Layout { layout, panes } => {
                    // (Each pane numbers its code and tabs from where it is in the page, drawn or not)
                    let mut starts = Vec::with_capacity(panes.len());
                    let (mut at, mut sets) = (*index, *tab_sets);
                    for pane in panes {
                        starts.push((at, sets));
                        let (code, tabs) = counts(&pane.parts);
                        (at, sets) = (at + code, sets + tabs);
                    }
                    ui.push_id(("layout", *index, *tab_sets), |ui| {
                        crate::page_layouts::ui(ui, layout, panes, &mut |ui, k| {
                            let (mut at, mut sets) = starts[k];
                            ui.push_id(("pane", k), |ui| self.parts_ui(ui, &panes[k].parts, page_key, &mut at, &mut sets));
                        })
                    });
                    (*index, *tab_sets) = (at, sets);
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
        let here = (taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default(), key.to_string());
        let kept = self.tabs_chosen.get(&here).cloned().or_else(|| taskproxy::shell_view::project_value(&self.app, PAGE_TABS).and_then(|(_, v)| v[key].as_str().map(String::from)));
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
                ui.vertical_sized(w, |ui| {
                    self.tab_not_kept_ui(ui, key);
                    ui.push_id(("tab", shown), |ui| self.parts_ui(ui, &tabs[shown].parts, key, &mut at, &mut sets));
                });
            });
        } else {
            ui.tabs(&mut chosen, &names);
            self.tab_not_kept_ui(ui, key);
            ui.push_id(("tab", shown), |ui| self.parts_ui(ui, &tabs[shown].parts, key, &mut at, &mut sets));
        }
        *index += count(tabs, true);
        *tab_sets += count(tabs, false);
        if chosen != shown {
            self.keep_tab(key, names[chosen.min(names.len() - 1)]);
        }
    }

    /// Why the tab chosen in the tab set `key` couldn't be kept, under its tabs until dismissed or another is chosen.
    fn tab_not_kept_ui(&mut self, ui: &mut Ui, key: &str) {
        if let Some((_, err)) = self.tab_not_kept.clone().filter(|(at, _)| at == key)
            && crate::widgets::alert(ui, &format!("The tab shown couldn't be kept: {err}"), "warning", true)
        {
            self.tab_not_kept = None;
        }
    }

    /// Keeps the tab chosen in a page's tabs with the open project.
    fn keep_tab(&mut self, key: &str, name: &str) {
        let here = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        self.tabs_chosen.insert((here.clone(), key.to_string()), name.to_string());
        let Some((id, mut kept)) = taskproxy::shell_view::project_value(&self.app, PAGE_TABS) else { return };
        if !kept.is_object() {
            kept = json!({});
        }
        // (Every tab chosen here in this project, not only this one: a choice whose save hasn't landed yet would be
        // undone by this save, which is built on the project's value as it was before it)
        for ((project, set), chosen) in &self.tabs_chosen {
            if *project == here {
                kept[set.as_str()] = json!(chosen);
            }
        }
        // (One not kept says why under its tabs, 2026-12-09: the failure was dropped, and the page opened next time on
        // another tab)
        self.tab_not_kept = None;
        let key = key.to_string();
        self.call("patch_project_data", json!({ "id": id, "patch": { "set": { PAGE_TABS: kept } }, "screen": "native-pages" }), move |result| {
            result.err().map(|err| Incoming::TabNotKept(key, err))
        });
    }

    /// A website from a page's block, `height` tall (the window's share for `vh`; none: as Settings says) and as wide as its place, with `text`
    /// (the block's own, markdown) above it saying what it is. Until the project shows what's on the web, the text
    /// and the address show with Load Website in its place: loading it tells the site this computer's address, and
    /// its scripts could reach this computer's own servers and the network's.
    fn website_ui(&mut self, ui: &mut Ui, url: &str, height: Option<crate::site_view::Height>, text: &str, index: usize) {
        let page = self.loaded.as_ref().map(|l| l.id.clone()).unwrap_or_default();
        let text = text.trim();
        if !text.is_empty() {
            let filled = self.filled(text);
            self.prose_ui(ui, &format!("{page}#{index}#web"), text, &filled);
        }
        if !self.media.web_allowed() {
            ui.weak(url);
            let r = crate::widgets::button(ui, "Load Website", "secondary");
            ui.tooltip(&r, "Show this project's websites, pictures and videos from the web. Loading one tells its server this computer's address.");
            if r.clicked() {
                self.media.allow_web(true);
            }
            return;
        }
        let window = ui.ctx().window_rect().map_or(800.0, |r| r.height());
        let data = crate::site_view::data_name(&self.app);
        // (As tall as it was last sized here, by its page and address, so a block added above it doesn't change it)
        let sized = format!("{page}#{url}");
        let here = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        let chosen = match self.site_heights.get(&(here.clone(), sized.clone())) {
            Some(chosen) => *chosen,
            None => taskproxy::shell_view::project_value(&self.app, SITE_HEIGHTS).and_then(|(_, v)| v[sized.as_str()].as_f64()).map(|h| h as f32),
        };
        let points = crate::site_view::Height::Px(chosen.unwrap_or(0.0)).points(window);
        let usual = || crate::site_view::Height::Px(crate::site_view::default_height(&taskproxy::shell_view::app_value(&self.app, crate::site_view::DEFAULT_HEIGHT_KEY)));
        let shown = if chosen.is_some() { points } else { height.unwrap_or_else(usual).points(window) };
        use crate::site_view::Resize;
        if let Some(resize) = self.sites.ui(ui, &format!("{page}#{index}#{url}"), url, shown, &data, &mut self.logins) {
            let to = match resize {
                Resize::To(to) | Resize::Done(to) => Some(to),
                Resize::Reset => None,
            };
            self.site_heights.insert((here, sized.clone()), to);
            if !matches!(resize, Resize::To(_)) {
                self.keep_site_heights(&sized);
            }
            ui.request_repaint();
        }
        if let Some((_, err)) = self.height_not_kept.clone().filter(|(at, _)| *at == sized)
            && crate::widgets::alert(ui, &format!("The website's height couldn't be kept: {err}"), "warning", true)
        {
            self.height_not_kept = None;
        }
    }

    /// Keeps the heights websites were sized to with the open project, `sized` the one just changed.
    fn keep_site_heights(&mut self, sized: &str) {
        let here = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        let Some((id, mut kept)) = taskproxy::shell_view::project_value(&self.app, SITE_HEIGHTS) else { return };
        if !kept.is_object() {
            kept = json!({});
        }
        // (Every one sized here in this project: one whose save hasn't landed yet would be undone by this save)
        for ((project, site), height) in &self.site_heights {
            if let Some(heights) = kept.as_object_mut().filter(|_| *project == here) {
                match height {
                    Some(height) => heights.insert(site.clone(), json!(height.round())),
                    None => heights.remove(site),
                };
            }
        }
        self.height_not_kept = None;
        let key = sized.to_string();
        self.call("patch_project_data", json!({ "id": id, "patch": { "set": { SITE_HEIGHTS: kept } }, "screen": "native-pages" }), move |result| {
            result.err().map(|err| Incoming::HeightNotKept(key, err))
        });
    }

    /// A code block, as the web page draws one: a bar with Copy (and Run for PowerShell) and its language, over the
    /// code, highlighted. A PowerShell block shows its values filled in and masked, as they'll run.
    fn code_ui(&mut self, ui: &mut Ui, language: &str, title: &str, code: &str, before: &str, index: usize) {
        // An HTTP request, sent from this computer
        if language == "taskproxy-request" {
            self.request_ui(ui, code, title, before, index);
            return;
        }
        // A database query, run on one of the project's connections
        if language == "taskproxy-query" {
            self.query_ui(ui, code, title, before, index, false);
            return;
        }
        // A plain SQL block, run as a query once the project has a database connection
        if language.eq_ignore_ascii_case("sql") && self.sql_runs() {
            self.query_ui(ui, code, title, before, index, true);
            return;
        }
        // Who to tell, how, and the message drafted (a runbook's step, say)
        if language == "taskproxy-tell" {
            self.tell_ui(ui, code, index);
            return;
        }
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
        // A website, in the isolated web view: ```` ```web:https://example.com:80vh ````, its text saying what it is
        if language == WEB_BLOCK {
            match crate::site_view::web_block(title) {
                Some((url, height)) => self.website_ui(ui, &url, height, code, index),
                None => {
                    ui.weak("A web block needs a web address after web:, such as web:https://example.com:80vh.");
                }
            }
            return;
        }
        // The same, from its settings (`url:`, `height:`)
        if language == "taskproxy-website" {
            let settings = crate::site_view::block_settings(code);
            let url = settings.get("url").cloned().unwrap_or_default();
            let height = settings.get("height").and_then(|h| crate::site_view::Height::parse(h, true));
            if crate::site_view::allowed(&url) {
                self.website_ui(ui, &url, height, "", index);
            } else {
                ui.weak("This website block needs a url: setting with an http or https address.");
            }
            return;
        }
        // A PowerShell block converted to Proxy Terminal: its translation beside it (below it where there's no room)
        if self.converting_here(index, code) {
            crate::page_layouts::columns_ui(ui, 2, 2, &mut |ui, k| if k == 0 { self.script_ui(ui, language, code, before, index) } else { self.convert_ui(ui) });
            return;
        }
        self.script_ui(ui, language, code, before, index);
    }

    /// A script block, or another code block: its bar (Copy, and for a script Run, Favorite and Trigger, and for
    /// PowerShell its label converting it to Proxy Terminal), then its code.
    fn script_ui(&mut self, ui: &mut Ui, language: &str, code: &str, before: &str, index: usize) {
        let theme = ui.theme().clone();
        let script_lang = script_language(language);
        let runs_here = script_lang.is_some();
        let shown = if let Some(script_lang) = script_lang {
            // (Kept by language and code: the same text fills differently in PowerShell and Proxy Terminal)
            let key = format!("{}\n{code}", script_lang.arg());
            self.preview_of(key, "page_script_preview", |pages| json!({ "script": code, "pageValues": pages.page_values(code, script_lang), "language": script_lang.arg() })).unwrap_or_else(|| code.to_string())
        } else {
            code.to_string()
        };
        let mut run = false;
        // Beside Run: Favorite (filled when it's one of this computer's) and Trigger (filled when the project has one)
        let page_id = self.loaded.as_ref().map(|l| l.id.clone()).unwrap_or_default();
        let (favorite, triggered) = if runs_here {
            let favorites = self.favorites_seen.get_or_insert_with(|| block_actions::favorites_now(&self.app));
            (self.block_actions.is_favorite(favorites, &page_id, code), self.block_actions.has_trigger(&page_id, code))
        } else {
            (false, false)
        };
        let mut wanted = None;
        // (Its label converts a PowerShell block shown on the page, never one in an editor's preview)
        let convertible = script_lang == Some(ScriptLanguage::PowerShell) && self.shown_segment.is_some();
        let action = convertible.then_some(crate::code_block::TagAction { name: "Convert to Proxy Terminal", tip: "Convert to Proxy Terminal", enabled: true });
        let (copy, convert) = crate::code_block::bar_with(ui, "", language, Some("Copy code"), action, |row| {
            if runs_here {
                let named = if before.is_empty() { format!("#{index}") } else { before.to_string() };
                run = crate::icons::button_tip(row, "play", theme.row_height, &format!("Run script: {named}"), "Run Script").clicked();
                // (In use: filled, solid gold, so it stands apart from a script that isn't: green was lost on the bar's
                // blue; gold is kept readable against whatever blue the theme gives the bar)
                let bar = crate::widgets::color(row, "info").unwrap_or(theme.accent);
                let used = fabric_ui::readable(fabric_ui::hex(0xffd60a), &[bar], 3.5);
                let (icon, tip) = if favorite { ("star|fill", "Favorite Script") } else { ("star", "Add to Favorites") };
                if crate::icons::button_tip_solid(row, icon, theme.row_height, &format!("Favorite script: {named}"), tip, favorite.then_some(used)).clicked() {
                    wanted = Some(block_actions::Wanted::Favorite);
                }
                let (icon, tip) = if triggered { ("bolt|fill", "Edit Its Trigger") } else { ("bolt", "Add a Trigger") };
                if crate::icons::button_tip_solid(row, icon, theme.row_height, &format!("Trigger for script: {named}"), tip, triggered.then_some(used)).clicked() {
                    wanted = Some(block_actions::Wanted::Trigger);
                }
            }
        });
        if let Some(wanted) = wanted {
            let page_title = self.loaded.as_ref().map(|l| l.now.title.clone()).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| String::from("Page script"));
            let name = if before.trim().is_empty() { page_title } else { before.trim().trim_end_matches(':').to_string() };
            let project = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
            self.block_actions.ask(block_actions::Asked { wanted, page: page_id, code: code.to_string(), name, project });
        }
        if copy {
            let shown = shown.clone();
            self.call("copy_text", json!({ "text": shown }), |result| result.err().map(|err| Incoming::Note(err, "danger")));
        }
        if let (true, Some(script_lang)) = (run, script_lang) {
            self.run(code, script_lang, before, index);
        }
        if convert {
            self.convert(index, code);
        }
        // The code, highlighted as Files highlights it
        let tokens = self.highlights.tokens(&crate::code_block::block_path(language), &shown);
        crate::code_block::lines(ui, &shown, tokens);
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

    /// A search result on a long page scrolls its segment's words found into sight and marks them there, the segment
    /// outlined for a moment (fading on the frames' clock, or kept while motion is reduced); an edit takes the marks
    /// away.
    #[test]
    fn a_search_result_marks_what_it_found_in_sight_and_an_edit_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let pages = Rc::new(RefCell::new(Pages::new(app, Arc::new(|| {}))));
        let mut segments: Vec<String> = (0..80).map(|n| format!("Segment {n} of the long page.\n\nWith a second line of words.")).collect();
        segments[60] = String::from("Before the plan.\n\nThen the **rollout** starts here.");
        pages.borrow_mut().show_for_test(segments.clone(), segments);
        let drawn = pages.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(900.0, 800.0));
        harness.step();
        pages.borrow_mut().show_found("p", 60, fabric_ui::widgets::Found::new("ROLLOUT", false));
        for _ in 0..200 {
            if pages.borrow().found.as_ref().is_some_and(|f| f.revealed) {
                break;
            }
            harness.step();
        }
        let found = pages.borrow().found.clone().expect("still marked");
        assert!(found.revealed, "scrolled to");
        let at = found.drawn_at.expect("the words found are marked");
        assert!(at.min.y >= 0.0 && at.max.y <= 800.0, "in sight: {at:?}");
        let words = harness.get(Role::Paragraph, "Then the rollout starts here.").rect;
        assert!(words.contains(at.center()), "{at:?} on {words:?}");
        // Marked on, frame after frame, until an edit
        harness.step();
        assert!(pages.borrow().found.as_ref().is_some_and(|f| f.drawn_at.is_some()));
        // The outline fades over its time, or stays while motion is reduced
        let shown = found.shown_at.expect("shown");
        assert_eq!(found.outline(shown, false), 1.0);
        assert!((found.outline(shown + FOUND_OUTLINE_FADE / 2.0, false) - 0.5).abs() < 0.01);
        assert_eq!(found.outline(shown + FOUND_OUTLINE_FADE + 1.0, false), 0.0);
        assert_eq!(found.outline(shown + FOUND_OUTLINE_FADE + 1.0, true), 1.0);
        pages.borrow_mut().changed_now();
        assert!(pages.borrow().found.is_none(), "an edit takes the marks away");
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
        // (Until the highlighting asked for has ended and been drawn, however long that takes: not on real time)
        crate::ui::settle(&mut harness);
        assert!(pages.borrow_mut().highlights.ready(), "highlighted");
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
            while !done(pages) {
                assert!(started.elapsed() < Duration::from_secs(60), "it never happened: {:?}", pages.loaded.as_ref().map(|l| l.now.segments.join("\n")));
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
        tokio::time::timeout(Duration::from_secs(60), async {
            while !taskproxy::shell_view::app_value(&app, "app-trusted-projects").as_array().is_some_and(|t| t.iter().any(|p| p.as_str() == Some(path.as_str()))) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the project trusted");
        // And the block runs
        tokio::time::timeout(Duration::from_secs(60), async {
            while !runs.lock().unwrap().iter().any(|r| r.script.contains("Write-Host hi")) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the block ran");
    }

    /// Trusting the project to run a page's script keeps a project trusted elsewhere meanwhile (2026-12-09: the page
    /// sent the whole trusted list as it was when Trust was chosen, so a trust that landed before it was dropped).
    #[tokio::test(flavor = "multi_thread")]
    async fn trusting_a_project_keeps_one_trusted_meanwhile() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        std::fs::create_dir_all(&root).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let _runs = crate::testing::play_pwsh(&app, |_, _| 0);
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_project_data", Args::new(json!({ "project": { "name": "P", "path": path } })).unwrap()).await.unwrap();
        let mut pages = Pages::new(app.clone(), Arc::new(|| {}));
        // (The page's trust waits behind this until it's let go)
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        pages.ask_trust = Some((String::from("Write-Host hi"), ScriptLanguage::PowerShell, String::new(), 0));
        let mut harness = Harness::new(move |ui| pages.trust_ui(ui));
        harness.set_size(vec2(900.0, 700.0)).step();
        harness.click(Role::Button, "Trust Project & Run").step();
        let elsewhere = json!({ "patch": { "set": { "app-trusted-projects": ["/elsewhere"] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(elsewhere).unwrap()).await.unwrap();
        release.send(()).unwrap();
        let both = json!(["/elsewhere", path]);
        tokio::time::timeout(Duration::from_secs(60), async {
            while taskproxy::shell_view::app_value(&app, "app-trusted-projects") != both {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("both trusted: {}", taskproxy::shell_view::app_value(&app, "app-trusted-projects")));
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
        tokio::time::timeout(Duration::from_secs(60), async {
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

    /// A script run on another computer whose environment there is protected is asked about here, naming the
    /// environment and the computer, and sent there again confirmed after Yes (2026-12-10: that computer refused it,
    /// and it could never be confirmed from here).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_script_refused_in_a_protected_environment_on_another_computer_asks_here_then_runs_there() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let sent = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let kept = sent.clone();
        taskproxy::shell_view::testing::play_peer(&app, "d1", "Studio", "work", move |cmd, args| {
            if cmd != "run_page_script" {
                return Ok(Value::Null);
            }
            kept.lock().unwrap().push(args.clone());
            if args["confirmed"] == true { Ok(json!({ "id": args["terminalId"], "projectId": "p-there" })) } else { Err(format!("{}staging. Running here asks first.", taskproxy::shell_view::PROTECTED)) }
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
        harness.click(Role::Button, "Run script: Run it:");
        crate::ui::settle(&mut harness);
        harness.get(Role::AlertDialog, "Use staging on Studio?");
        assert!(pages.borrow().started_remote.is_none(), "nothing ran there yet");
        harness.click(Role::Button, "Yes, in staging on Studio");
        crate::ui::settle(&mut harness);
        assert_eq!(pages.borrow().started_remote.as_ref().map(|r| r.name.as_str()), Some("Studio"));
        let confirmed: Vec<Value> = sent.lock().unwrap().iter().map(|a| a["confirmed"].clone()).collect();
        assert_eq!(confirmed, [json!(false), json!(true)], "refused, then sent confirmed");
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
        assert_eq!(pages.page_values("Write-Host $Name $Port $Other", ScriptLanguage::PowerShell), json!({ "Name": "Ada", "Port": "8080" }));
        let listed = pages.variables();
        assert_eq!(listed, vec![(String::from("Port"), String::from("8080")), (String::from("Name"), String::from("Ada")), (String::from("Other"), String::new())]);
    }

    #[test]
    fn page_variables_are_found_and_placeholders_filled_as_the_web_page_does() {
        assert_eq!(script_vars("Write-Host $Name $null $_ $count $Name $True", ScriptLanguage::PowerShell), vec!["Name", "count"]);
        assert_eq!(token_of("gitPat"), "GIT_PAT");
        assert_eq!(token_of("my-var name"), "MY_VAR_NAME");
        // (The page's before the project's, one with no value passed over)
        let page: Map<String, Value> = [(String::from("greeting"), json!("Hi {NAME}")), (String::from("name"), json!(""))].into_iter().collect();
        let project: HashMap<String, Value> = [(String::from("name"), json!("Ada"))].into();
        let global: HashMap<String, Value> = [(String::from("name"), json!("later")), (String::from("app-trusted"), json!("secret")), (String::from("pagePath"), json!("/x"))].into();
        let values = taskproxy::services::variable_names::Scopes { page: &page, project: &project, global: &global };
        assert_eq!(fill("{GREETING}! {MISSING} {APP_TRUSTED}", &values), "Hi Ada! {MISSING} {APP_TRUSTED}");
        assert_eq!(fill("{APP_TRUSTED} {PAGE_PATH}", &values), "{APP_TRUSTED} {PAGE_PATH}");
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
            Part::Code { language: String::from("pwsh"), code: String::from("npm install"), before: String::from("Install the tools"), title: String::new() },
            Part::Prose(String::from("After.")),
        ]);
        let runs = |language: &str| script_language(language).is_some();
        assert!(runs("pwsh") && runs("powershell") && runs("proxsh") && !runs("proxy") && !runs("prox") && !runs("rust"));
        // Web UI's titled block: its language before the colon, its title its name (it had no Run button before)
        let titled = parts("Words\n\n```pwsh:Deploy the site\nnpm run deploy\n```");
        assert!(titled.iter().any(|p| matches!(p, Part::Code { language, before, title, .. } if language == "pwsh" && before == "Deploy the site" && title == "Deploy the site")), "{titled:?}");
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

    /// A segment being edited shows one preview, its editor's own (Both, Markdown or Preview), never a second beside
    /// it (2026-12-10: the page's older preview pane drew the segment again to the right of the editor's split); a
    /// heading, whose editor has no preview, still shows itself beside it.
    #[test]
    fn a_segment_edited_shows_one_preview_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let segments = ["A paragraph only the previews draw.", "## A heading edited"];
        let (pages, mut harness) = drawn_page(app, &segments, &segments);
        let shown = |harness: &Harness, role: Role, label: &str| harness.tree().all(role).iter().filter(|n| n.label == label).count();
        assert_eq!(shown(&harness, Role::Paragraph, segments[0]), 1, "shown once while read");
        pages.borrow_mut().editing.insert(0);
        pages.borrow_mut().editing.insert(1);
        harness.step();
        harness.step();
        assert!(harness.query(Role::MultilineTextInput, "Segment content").is_some(), "{}", harness.tree().dump());
        assert_eq!(shown(&harness, Role::Paragraph, segments[0]), 1, "one preview while edited: {}", harness.tree().dump());
        assert!(harness.query(Role::Heading, "A heading edited").is_some(), "a heading's only preview stays: {}", harness.tree().dump());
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

    /// A page's links to other pages, screens and headings are followed, in a heading too, and a heading's
    /// `{PLACEHOLDERS}` are filled (2027-01-02: only links to the web were links, the rest showing as plain text).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pages_links_inside_the_project_are_followed() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let segments = ["Open [Settings](/settings), [the guide](../../docs/guide.md) or [Install](#install-it).", "## See [Logs](/logs) for {VERSION}", "### Install it\nRun it."];
        let (pages, mut harness) = drawn_page(app, &segments, &segments);
        pages.borrow_mut().set_value("Version", "2.1.0");
        harness.steps(2);
        assert!(harness.tree().dump().contains("for 2.1.0"), "{}", harness.tree().dump());
        for (link, to) in [("Settings", "/settings"), ("Logs", "/logs"), ("the guide", "/files")] {
            harness.click(Role::Link, link).step();
            assert_eq!(pages.borrow_mut().follow.take().as_deref(), Some(to), "{link}");
        }
        harness.click(Role::Link, "Install");
        pages.borrow_mut().show_heading();
        assert_eq!(pages.borrow().follow, None, "a heading of this page stays on it");
        assert!(pages.borrow().heading.is_none(), "scrolled to");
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
        tokio::time::timeout(Duration::from_secs(60), async {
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
        tokio::time::timeout(Duration::from_secs(60), async {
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
        tokio::time::timeout(Duration::from_secs(60), async {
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
    /// beside a page's own h2, never in a segment (2026-12-05: a square showed before every segment's `##`). The page
    /// is drawn with the app's theme, which leaves the mark out.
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
        let drawn_with = Rc::new(std::cell::Cell::new(None));
        let seen = drawn_with.clone();
        let mut harness = Harness::new(move |ui| {
            crate::look::apply(ui, &app);
            seen.set(Some(ui.theme().mark.is_none()));
            drawn.borrow_mut().ui(ui);
        });
        harness.set_size(vec2(900.0, 800.0));
        tokio::time::timeout(Duration::from_secs(60), async {
            while pages.borrow().loaded.is_none() {
                harness.step();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        harness.step();
        for name in ["Run", "Check", "Then"] {
            harness.get(Role::Heading, name);
        }
        assert_eq!(drawn_with.get(), Some(true), "the page's headings drawn with no heading mark");
    }

    /// Two pages (in two panes) keeping their unsaved changes at once both keep them: each builds on what the other
    /// sent, not on the project's value before it landed.
    #[tokio::test(flavor = "multi_thread")]
    async fn two_pages_keeping_drafts_at_once_keep_both() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let (mut a, mut b) = (Pages::new(app.clone(), Arc::new(|| {})), Pages::new(app.clone(), Arc::new(|| {})));
        for (pages, id) in [(&mut a, "a"), (&mut b, "b")] {
            pages.show_for_test(vec![String::from("Saved.")], vec![String::from("Changed.")]);
            pages.loaded.as_mut().unwrap().id = id.to_string();
        }
        a.keep_draft();
        b.keep_draft();
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let kept = taskproxy::shell_view::project_value(&app, "_pageDrafts").map(|(_, v)| v).unwrap_or_default();
                if kept["a"].is_object() && kept["b"].is_object() && SENT_DRAFTS.lock().unwrap().get(&a.open_project_id().unwrap()).is_none() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("both kept");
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
        tokio::time::timeout(Duration::from_secs(60), async {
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
        tokio::time::timeout(Duration::from_secs(60), async {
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

    /// A page whose file changed on disk since it was read (a pull) isn't saved over: its save is refused, the page's
    /// changes kept with Reload and Save Anyway by Save; Save Anyway writes the page as it is now, and Reload (asked
    /// first) shows the file as it is (2026-12-10: the save was sent without the hash it was read with, so it wrote
    /// over the pulled page).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_changed_on_disk_since_it_was_read_is_not_saved_over() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        let file = root.join(".taskproxy/pages/p1.md");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::write(&file, "---\ntitle: Dev\n---\n\nOurs\n").unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let pages = Rc::new(RefCell::new(Pages::new(app.clone(), Arc::new(|| {}))));
        pages.borrow_mut().open("p1");
        let drawn = pages.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1200.0, 1200.0));
        crate::ui::settle(&mut harness);
        let edit = |text: &str| pages.borrow_mut().loaded.as_mut().unwrap().now.segments[0] = text.to_string();
        edit("Mine");
        // (A pull changes it, unheard)
        let theirs = "---\ntitle: Dev\n---\n\nTheirs\n";
        std::fs::write(&file, theirs).unwrap();
        crate::ui::settle(&mut harness);
        harness.click(Role::Button, "Save").step();
        crate::ui::settle(&mut harness);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs, "the pulled page is kept");
        assert!(pages.borrow().changed(), "the change is kept");
        assert!(harness.query(Role::Button, "Save Anyway").is_some(), "{}", harness.tree().dump());
        edit("Mine, then more");
        harness.click(Role::Button, "Save Anyway").step();
        crate::ui::settle(&mut harness);
        assert!(std::fs::read_to_string(&file).unwrap().contains("Mine, then more"), "the page as it is now written over it");
        assert!(!pages.borrow().changed());
        // Reload, asked first, shows the file as it is now
        edit("Mine again");
        std::fs::write(&file, theirs).unwrap();
        harness.click(Role::Button, "Save").step();
        crate::ui::settle(&mut harness);
        harness.click(Role::Button, "Reload").step();
        harness.click(Role::Button, "Discard My Change").step();
        crate::ui::settle(&mut harness);
        assert_eq!(segments(&pages), ["Theirs"]);
        assert!(!pages.borrow().changed());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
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
        tokio::time::timeout(Duration::from_secs(60), async {
            while !done() {
                harness.step();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("done in time");
        crate::ui::settled(harness).await;
    }

    /// A script block's Favorite button saves it as one of this computer's favorites from a dialog (named after the
    /// words above it), its star then filled and the dialog offering Remove (asked first); its Trigger button opens
    /// the Add Trigger dialog with the block as what it runs, saved to the project's triggers, and opens Edit Trigger
    /// on that trigger next time. A block not on the page as saved says to save first.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_scripts_favorite_and_trigger_buttons_save_it_as_a_favorite_and_a_trigger() {
        let segment = "Deploy the site:\n\n```pwsh\nWrite-Host deploying\n```";
        let (_dir, root, app, pages, mut harness) = page_in_project(&[segment], &[segment]).await;
        std::fs::write(root.join(".taskproxy/pages/p.md"), format!("---\ntitle: \"Dev\"\n---\n\nFirst:\n\n```pwsh\nWrite-Host first\n```\n\n<!-- segment -->\n\n{segment}\n")).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        harness.step();
        // Favorite: added from its dialog
        harness.click(Role::Button, "Favorite script: Deploy the site:").step();
        wait(&mut harness, "the favorite's dialog", || pages.borrow().block_actions.open()).await;
        harness.step();
        harness.get(Role::Dialog, "Add to Favorites");
        assert_eq!(harness.get(Role::TextInput, "Name").value.as_deref(), Some("Deploy the site"));
        harness.click(Role::Button, "Add to Favorites").step();
        wait(&mut harness, "the favorite saved", || !block_actions::favorites_now(&app).is_empty()).await;
        let favorites = block_actions::favorites_now(&app);
        let source = &favorites[0]["source"];
        assert_eq!((favorites[0]["name"].as_str(), source["kind"].as_str(), source["page"].as_str(), source["index"].as_u64(), source["count"].as_u64()), (Some("Deploy the site"), Some("page"), Some("p"), Some(1), Some(2)));
        assert_eq!(favorites[0]["projects"], json!([path]));
        // Again: it's one, so the dialog offers Remove, asked first
        harness.click(Role::Button, "Favorite script: Deploy the site:").step();
        wait(&mut harness, "its dialog again", || pages.borrow().block_actions.open()).await;
        harness.step();
        harness.get(Role::Dialog, "Favorite Script");
        harness.click(Role::Button, "Remove Favorite").step();
        harness.step();
        harness.click(Role::Button, "Remove").step();
        wait(&mut harness, "the favorite removed", || block_actions::favorites_now(&app).is_empty()).await;
        // Trigger: the Triggers page's dialog, what it runs the block
        harness.click(Role::Button, "Trigger for script: Deploy the site:").step();
        wait(&mut harness, "the trigger's dialog", || harness_has(&pages, "Add Trigger")).await;
        harness.step();
        harness.get(Role::Dialog, "Add Trigger");
        harness.click(Role::CheckBox, "When the project opens").step();
        harness.click(Role::Button, "Save Trigger").step();
        let file = root.join(taskproxy::services::triggers::TRIGGERS_FILE);
        wait(&mut harness, "the trigger saved", || file.is_file()).await;
        let saved: taskproxy::services::triggers::Triggers = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let block = saved.triggers[0].page.clone().expect("a page's script");
        assert_eq!((saved.triggers[0].name.as_str(), block.page.as_str(), block.index, block.text.as_str(), saved.triggers[0].open), ("Deploy the site", "p", 1, "Write-Host deploying\n", true));
        wait(&mut harness, "the dialog closed", || !pages.borrow().block_actions.open()).await;
        // Made here, it's on here, so it runs (2026-12-09: it was never turned on, and never ran)
        let id = saved.triggers[0].id.clone();
        wait(&mut harness, "on here", || taskproxy::shell_view::project_value(&app, taskproxy::services::triggers::ON_KEY).is_some_and(|(_, v)| v.as_array().is_some_and(|on| on.iter().any(|i| *i == json!(id))))).await;
        // Again: Edit Trigger on that one
        harness.click(Role::Button, "Trigger for script: Deploy the site:").step();
        wait(&mut harness, "Edit Trigger", || harness_has(&pages, "Edit Trigger")).await;
        harness.step();
        harness.get(Role::Dialog, "Edit Trigger");
        harness.click(Role::Button, "Cancel").step();
        wait(&mut harness, "closed", || !pages.borrow().block_actions.open()).await;
        // A block not saved yet says so
        {
            let mut p = pages.borrow_mut();
            let l = p.loaded.as_mut().unwrap();
            l.now.segments[0] = String::from("New:\n\n```pwsh\nWrite-Host new\n```");
        }
        harness.step();
        harness.click(Role::Button, "Favorite script: New:").step();
        wait(&mut harness, "said to save first", || pages.borrow().note.as_ref().is_some_and(|(n, _)| n.contains("save the page first"))).await;
    }

    /// Steps `harness` until `done`, at most 60 seconds, saying `what` and the tree otherwise.
    async fn wait(harness: &mut Harness<'_>, what: &str, done: impl Fn() -> bool) {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", harness.tree().dump());
            harness.step();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        crate::ui::settled(harness).await;
    }

    /// Whether the block's trigger dialog shows `title` (its triggers read and the dialog opened).
    fn harness_has(pages: &Rc<RefCell<Pages>>, title: &str) -> bool {
        pages.borrow().block_actions.trigger_title().as_deref() == Some(title)
    }

    /// A ` ```proxsh ` block gets Run, Favorite and Trigger as a PowerShell block does, and Run runs it with Proxy
    /// Terminal from a `.proxsh` file, filled with the page's values at its `let`s; a block under its old name
    /// (` ```proxy `) gets none of them. Its favorite and its trigger are made for its place among the page's scripts.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_proxsh_block_gets_run_favorite_and_trigger_and_runs_with_proxy_terminal() {
        let segment = "Greet them:\n\n```proxsh\nlet who = 'world'\necho \"hi $who\"\n```\n\nLike this:\n\n```proxy\nrm -r ~\n```";
        let (_dir, root, app, pages, mut harness) = page_in_project(&[segment], &[segment]).await;
        std::fs::write(root.join(".taskproxy/pages/p.md"), format!("---\ntitle: \"Dev\"\nwho: \"team\"\n---\n\nFirst:\n\n```pwsh\nWrite-Host first\n```\n\n<!-- segment -->\n\n{segment}\n")).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        let played = taskproxy::os::play(&app);
        played.pwsh(|_| 0);
        let ran = Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
        let kept = ran.clone();
        played.program(taskproxy::os::played::OWN_PROGRAM, move |call| {
            let file = call.arg_after("-File").map(String::from).unwrap_or_default();
            kept.lock().unwrap().push((file.clone(), std::fs::read_to_string(&file).unwrap_or_default()));
            0
        });
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "trust_project", Args::new(json!({ "path": path, "screen": "test" })).unwrap()).await.unwrap();
        pages.borrow_mut().set_value("who", "team");
        harness.step();
        for button in ["Run script: Greet them:", "Favorite script: Greet them:", "Trigger for script: Greet them:"] {
            assert!(harness.query(Role::Button, button).is_some(), "{button}: {}", harness.tree().dump());
        }
        for button in ["Run script: Like this:", "Favorite script: Like this:", "Trigger for script: Like this:"] {
            assert!(harness.query(Role::Button, button).is_none(), "an example has no {button}");
        }
        // Run: Proxy Terminal, from a .proxsh file, filled, never PowerShell
        crate::ui::settle(&mut harness);
        harness.click(Role::Button, "Run script: Greet them:").step();
        wait(&mut harness, "the block ran", || !ran.lock().unwrap().is_empty()).await;
        let (file, script) = ran.lock().unwrap()[0].clone();
        assert!(file.ends_with(".proxsh"), "{file}");
        assert_eq!(script, "let who = 'team'\necho \"hi $who\"");
        assert!(played.calls_of("pwsh").iter().all(|call| call.arg_after("-File").is_none()), "PowerShell never ran it");
        // Favorite: the page's second script
        harness.click(Role::Button, "Favorite script: Greet them:").step();
        wait(&mut harness, "the favorite's dialog", || pages.borrow().block_actions.open()).await;
        harness.step();
        harness.click(Role::Button, "Add to Favorites").step();
        wait(&mut harness, "the favorite saved", || !block_actions::favorites_now(&app).is_empty()).await;
        let source = block_actions::favorites_now(&app)[0]["source"].clone();
        assert_eq!((source["page"].as_str(), source["index"].as_u64(), source["count"].as_u64()), (Some("p"), Some(1), Some(2)));
        // Trigger: the same block
        harness.click(Role::Button, "Trigger for script: Greet them:").step();
        wait(&mut harness, "the trigger's dialog", || harness_has(&pages, "Add Trigger")).await;
        harness.step();
        harness.click(Role::CheckBox, "When the project opens").step();
        harness.click(Role::Button, "Save Trigger").step();
        let file = root.join(taskproxy::services::triggers::TRIGGERS_FILE);
        wait(&mut harness, "the trigger saved", || file.is_file()).await;
        let saved: taskproxy::services::triggers::Triggers = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let block = saved.triggers[0].page.clone().expect("a page's script");
        assert_eq!((block.page.as_str(), block.index, block.text.as_str()), ("p", 1, "let who = 'world'\necho \"hi $who\"\n"));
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
            Part::Code { language: String::from("pwsh"), code: String::from("npm test"), before: String::from("Look:"), title: String::new() },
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
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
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
        harness.get(Role::Label, "Episode number:");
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
        assert_eq!(pages.page_values("Write-Host $Episode $Stage", ScriptLanguage::PowerShell), json!({ "Episode": "12", "Stage": "prod" }));
        let listed: Vec<String> = pages.variables().into_iter().map(|(name, _)| name).collect();
        assert!(listed.contains(&String::from("Episode")) && listed.contains(&String::from("Stage")), "{listed:?}");
    }

    /// A website block in a project not showing what's on the web asks for no web view, only its address and Load
    /// Website; once that's clicked, the project's choice is on and the web view is asked for.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_website_block_loads_only_once_the_project_shows_the_web() {
        let segment = "```taskproxy-website\nurl: http://127.0.0.1:8080/admin\n```";
        let (_dir, _root, app, pages, mut harness) = page_in_project(&[segment], &[segment]).await;
        harness.step();
        harness.get(Role::Button, "Load Website");
        assert!(pages.borrow_mut().sites.take().0.is_empty(), "no web view before it's allowed");
        harness.click(Role::Button, "Load Website").step();
        until(&mut harness, || taskproxy::services::web_media::allowed(&app)).await;
        until(&mut harness, || !pages.borrow_mut().sites.take().0.is_empty()).await;
        assert!(harness.query(Role::Button, "Load Website").is_none());
    }

    /// A `web:` block shows its text, saying what the site is, with Load Website and no web view until the project
    /// shows the web; then the web view is asked for at the block's address, its height after the address's port.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_web_block_shows_its_text_and_loads_its_address_once_the_project_shows_the_web() {
        let segment = "```web:http://localhost:3000/admin:50vh\nThe team's admin dashboard.\n```";
        let (_dir, _root, app, pages, mut harness) = page_in_project(&[segment], &[segment]).await;
        harness.step();
        harness.get(Role::Button, "Load Website");
        assert!(harness.tree().dump().contains("The team's admin dashboard."), "{}", harness.tree().dump());
        assert!(pages.borrow_mut().sites.take().0.is_empty(), "no web view before it's allowed");
        harness.click(Role::Button, "Load Website").step();
        until(&mut harness, || taskproxy::services::web_media::allowed(&app)).await;
        until(&mut harness, || !pages.borrow().sites.requests.is_empty()).await;
        let asked = pages.borrow_mut().sites.take().0;
        assert_eq!(asked[0].content, crate::site_view::Content::Url(String::from("http://localhost:3000/admin")));
        assert!(harness.tree().dump().contains("The team's admin dashboard."), "its text stays with it");
        harness.get(Role::Button, "Reset");
    }

    /// A website sized by its edge is kept so with the project, shown as tall when the page opens again, until a
    /// double-click puts it back to its block's height.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_websites_height_is_kept_with_the_project() {
        let segment = "```web:http://localhost:3000/admin:200px\n```";
        let (_dir, _root, app, pages, mut harness) = page_in_project(&[segment], &[segment]).await;
        harness.step();
        harness.click(Role::Button, "Load Website").step();
        until(&mut harness, || !pages.borrow().sites.requests.is_empty()).await;
        let heights = || taskproxy::shell_view::project_value(&app, SITE_HEIGHTS).and_then(|(_, v)| v.as_object().map(|o| o.values().cloned().collect::<Vec<_>>())).unwrap_or_default();
        harness.drag(Role::Splitter, "Website height", vec2(0.0, 60.0)).step();
        until(&mut harness, || heights() == vec![json!(260.0)]).await;
        // Opened again
        let (again, mut second) = drawn_page(app.clone(), &[segment], &[segment]);
        until(&mut second, || !again.borrow().sites.requests.is_empty()).await;
        assert_eq!(again.borrow().sites.requests[0].rect.height(), 260.0);
        second.double_click(Role::Splitter, "Website height").step();
        until(&mut second, || heights().is_empty()).await;
        again.borrow_mut().sites.take();
        second.step();
        assert_eq!(again.borrow().sites.requests[0].rect.height(), 200.0);
    }

    /// A website whose block gives no height is as tall as Settings says, changed at once there; one whose block gives
    /// its own keeps it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_website_without_a_height_is_as_tall_as_settings_says() {
        let segments = ["```web:http://localhost:3000/a\n```\n\n```web:http://localhost:3000/b:200px\n```"];
        let (_dir, _root, app, pages, mut harness) = page_in_project(&segments, &segments).await;
        harness.set_size(vec2(900.0, 2400.0)).step();
        harness.click(Role::Button, "Load Website").step();
        let heights = || pages.borrow().sites.requests.iter().map(|r| r.rect.height()).collect::<Vec<_>>();
        until(&mut harness, || heights() == [900.0, 200.0]).await;
        let set = Args::new(json!({ "patch": { "set": { crate::site_view::DEFAULT_HEIGHT_KEY: 600 } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", set).await.unwrap();
        pages.borrow_mut().sites.take();
        harness.step();
        assert_eq!(heights(), [600.0, 200.0]);
    }

    /// A `web:` block with no address says what it needs, and asks for no web view.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_web_block_without_an_address_says_what_it_needs() {
        let segment = "```web\nNothing here.\n```";
        let (_dir, _root, _app, pages, mut harness) = page_in_project(&[segment], &[segment]).await;
        harness.step();
        harness.get(Role::Label, "A web block needs a web address after web:, such as web:https://example.com:80vh.");
        assert!(pages.borrow_mut().sites.take().0.is_empty());
    }

    /// A request block is sent from this computer, filled with the page's values, in a trusted project; its answer
    /// shows under it, and a value it keeps becomes the page's.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_request_block_is_sent_and_its_answer_shown_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        let played = taskproxy::os::play(&app);
        let reply = taskproxy::os::HttpReply { status: 200, headers: vec![(String::from("content-type"), String::from("application/json"))], body: br#"{"name":"Widget"}"#.to_vec() };
        played.reply("https://api.example.com/items/7", reply);
        let segment = "```taskproxy-input\nvariable: Item\n```\n```taskproxy-request:Get item\n@save ItemName = name\nGET https://api.example.com/items/{Item}\n```";
        let (pages, mut harness) = drawn_page(app.clone(), &[segment], &[segment]);
        harness.focus(Role::TextInput, "Item");
        harness.type_text("7");
        harness.steps(2);
        harness.click(Role::Button, "Send request: Get item").step();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !pages.borrow().values.contains_key("ItemName") {
                harness.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("answered: {}", harness.tree().dump()));
        harness.step();
        assert_eq!(pages.borrow().values.get("ItemName").map(String::as_str), Some("Widget"));
        assert!(harness.tree().dump().contains("200 OK · "), "{}", harness.tree().dump());
        assert_eq!(played.sent()[0].url, "https://api.example.com/items/7");
        let listed: Vec<String> = pages.borrow_mut().variables().into_iter().map(|(name, _)| name).collect();
        assert!(listed.contains(&String::from("ItemName")), "{listed:?}");
        // The JSON body as a tree, and Raw as it came
        harness.get_label("name: \"Widget\"");
        harness.click(Role::RadioButton, "Raw").steps(2);
        assert!(harness.query(Role::Label, "name: \"Widget\"").is_none());
        // Kept with the project: another page view (as after a restart) shows it without sending again
        let started = std::time::Instant::now();
        while taskproxy::shell_view::project_value(&app, requests::ANSWERS_KEY).is_none_or(|(_, v)| v.as_object().is_none_or(|m| m.is_empty())) {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "kept");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let (_, mut again) = drawn_page(app.clone(), &[segment], &[segment]);
        again.steps(2);
        assert!(again.tree().dump().contains("200 OK · "), "{}", again.tree().dump());
        assert_eq!(played.sent().len(), 1, "not sent again");
    }

    /// Import reads an API description in the project: each operation becomes a segment with a request block, saved.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_api_description_is_imported_as_request_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::write(root.join("api.yaml"), "openapi: 3.0.0\ninfo: { title: Shop, version: 2.0.0 }\nservers: [{ url: 'https://shop.example.com' }]\npaths:\n  /orders:\n    get: { summary: List orders }\n").unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let (pages, mut harness) = drawn_page(app, &["Intro."], &["Intro."]);
        harness.click(Role::Button, "Import").steps(2);
        harness.click(Role::RadioButton, "API Description").step();
        let started = std::time::Instant::now();
        while pages.borrow().bar.api_files.is_none() {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "listed");
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        harness.steps(2);
        let import = harness.all(Role::Button).into_iter().rfind(|b| b.label == "Import").unwrap();
        harness.click_at(import.rect.center()).step();
        while !segments(&pages).iter().any(|s| s.contains("```taskproxy-request:List orders\nGET https://shop.example.com/orders")) {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{:?}", segments(&pages));
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(segments(&pages)[0], "Intro.", "after what's there");
        assert!(std::fs::read_to_string(root.join(".taskproxy/pages/p.md")).unwrap().contains("taskproxy-request:List orders"), "saved");
    }

    /// A request answered with a picture shows it, decoded off the window's thread.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_request_answered_with_a_picture_shows_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        let played = taskproxy::os::play(&app);
        let reply = taskproxy::os::HttpReply { status: 200, headers: vec![(String::from("content-type"), String::from("image/png"))], body: crate::shell::LOGO.to_vec() };
        played.reply("https://api.example.com/logo", reply);
        let segment = "```taskproxy-request:Logo\nGET https://api.example.com/logo\n```";
        let (_pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        harness.click(Role::Button, "Send request: Logo").step();
        let started = std::time::Instant::now();
        while harness.query(Role::Image, "The answer's picture").is_none() {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{}", harness.tree().dump());
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    /// A runbook page runs step by step: Start Runbook, a step done by hand and one by its script finishing, with
    /// notes, and Finish Runbook keeps the run as a record with the project.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_runbook_is_run_step_by_step_and_kept_as_a_record() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let steps = ["## Check the gateway\n\nLook at its status page.", "## Restart it\n\n```pwsh\nRestart-Service gateway\n```"];
        let (pages, mut harness) = drawn_page(app, &steps, &steps);
        pages.borrow_mut().loaded.as_mut().unwrap().now.fields.push((String::from("runbook"), String::from("true")));
        pages.borrow_mut().loaded.as_mut().unwrap().now.title = String::from("Gateway down");
        harness.step();
        harness.click(Role::Button, "Start Runbook").step();
        harness.click(Role::CheckBox, "Step 1 done").step();
        harness.focus(Role::MultilineTextInput, "Notes for step 1");
        harness.type_text("Status page was red.");
        harness.step();
        // The second step's script (the page's first code block, numbered from 1 as drawn) ran and finished
        pages.borrow_mut().runbook_ran(1, "Repo: Gateway down: Restart");
        pages.borrow_mut().receive(Incoming::RunEnded(String::from("Repo: Gateway down: Restart"), 0));
        harness.step();
        harness.get_label("2 of 2 steps done");
        harness.click(Role::Button, "Finish Runbook").step();
        let started = std::time::Instant::now();
        let record = loop {
            if let Some(kept) = crate::ui::page_written(&root.join(".taskproxy/runbooks")) {
                break std::fs::read_to_string(kept).unwrap();
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "kept");
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        };
        assert!(record.contains("# Gateway down") && record.contains("2 of 2 steps done."), "{record}");
        assert!(record.contains("Status page was red.") && record.contains("- Ran Repo: Gateway down: Restart: finished."), "{record}");
        assert!(pages.borrow().runbook.is_none());
    }

    /// A runbook step's tell block drafts its message from the page's values, copies it as edited, and its step notes
    /// who was told.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tell_block_drafts_its_message_and_its_step_notes_who_was_told() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let played = taskproxy::os::play(&app);
        let steps = ["## Tell the team\n\n```taskproxy-tell\nwho: Support\nhow: copy\nmessage: Version {VERSION} is out.\n```"];
        let (pages, mut harness) = drawn_page(app, &steps, &steps);
        {
            let mut p = pages.borrow_mut();
            let l = p.loaded.as_mut().unwrap();
            l.now.fields.push((String::from("runbook"), String::from("true")));
            l.now.fields.push((String::from("version"), String::from("2.3.0")));
        }
        harness.step();
        harness.click(Role::Button, "Start Runbook").step();
        harness.get(Role::MultilineTextInput, "Message to Support");
        assert!(harness.tree().dump().contains("Version 2.3.0 is out."), "drafted: {}", harness.tree().dump());
        // (Focusing selects the whole message: typed over, as edited)
        harness.focus(Role::MultilineTextInput, "Message to Support");
        harness.type_text("Version 2.3.0 is out. Thanks!");
        harness.click(Role::Button, "Copy the Message").step();
        let started = std::time::Instant::now();
        while !pages.borrow().runbook.as_ref().is_some_and(|r| r.0.steps[0].notes.contains("Told Support (copy)")) {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "noted: {:?}", pages.borrow().note);
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(played.clipboard(), Some(taskproxy::os::Clip::Text(String::from("Version 2.3.0 is out. Thanks!"))));
    }

    /// A page naming a file changed in git since the page was says so over the page, until closed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_naming_a_file_changed_since_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        let repo = git2::Repository::init(&root).unwrap();
        let commit = |time: i64| {
            let sig = git2::Signature::new("Test", "test@example.com", &git2::Time::new(time, 0)).unwrap();
            let mut index = repo.index().unwrap();
            index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None).unwrap();
            index.write().unwrap();
            let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
            let parents: Vec<git2::Commit> = repo.head().ok().and_then(|h| h.peel_to_commit().ok()).into_iter().collect();
            let parents: Vec<&git2::Commit> = parents.iter().collect();
            repo.commit(Some("HEAD"), &sig, &sig, "x", &tree, &parents).unwrap();
        };
        std::fs::write(root.join("scripts/deploy.ps1"), "v1").unwrap();
        std::fs::write(root.join(".taskproxy/pages/p.md"), "---\ntitle: \"Deploying\"\n---\n\nRun `scripts/deploy.ps1`.\n").unwrap();
        commit(1_000);
        std::fs::write(root.join("scripts/deploy.ps1"), "v2").unwrap();
        commit(2_000);
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let (pages, mut harness) = drawn_page(app, &["Run `scripts/deploy.ps1`."], &["Run `scripts/deploy.ps1`."]);
        let started = std::time::Instant::now();
        while !harness.tree().dump().contains("This page names files changed since it last changed: scripts/deploy.ps1") {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{}", harness.tree().dump());
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert!(pages.borrow().stale_closed.is_empty());
        // Suggest an Edit: what changed in it read, and Write with AI asked (here with no AI set up, which it says)
        harness.click(Role::Button, "Suggest an Edit").step();
        while pages.borrow().note.as_ref().is_none_or(|n| !n.0.contains("Set up an AI provider")) {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{:?}", pages.borrow().note);
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(pages.borrow().bar.asking, None, "not kept: it would go without what changed");
        // Still right: the page notes the day it was checked, a change of its own, so it isn't stale any more
        harness.click(Role::Button, "It's Still Right").step();
        let page_file = root.join(".taskproxy/pages/p.md");
        while !std::fs::read_to_string(&page_file).unwrap_or_default().contains("checked:") {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "never saved");
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert!(std::fs::read_to_string(&page_file).unwrap().contains("Run `scripts/deploy.ps1`."), "the page kept");
        assert!(harness.query(Role::Button, "It's Still Right").is_none());
        let stale = taskproxy::services::doc_staleness::stale_pages(&root);
        assert!(stale.is_empty(), "{stale:?}");
    }

    /// In a protected environment, a request (as a script) asks first, naming it, and goes only once confirmed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_request_in_a_protected_environment_asks_first() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        let patch = json!({ "id": id, "patch": { "set": { "_environments": [{ "name": "prod", "protected": true }], "_activeEnvironment": "prod" } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", Args::new(patch).unwrap()).await.unwrap();
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        let played = taskproxy::os::play(&app);
        played.reply("https://api.example.com/health", taskproxy::os::HttpReply { status: 204, ..Default::default() });
        let segment = "```taskproxy-request:Health\nGET https://api.example.com/health\n```";
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        harness.click(Role::Button, "Send request: Health").steps(2);
        harness.get(Role::AlertDialog, "Use prod?");
        assert!(played.sent().is_empty(), "nothing sent before it's confirmed");
        harness.click(Role::Button, "Yes, in prod").step();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while pages.borrow().requests.sent.values().all(|s| s.busy || s.answer.is_none()) {
                harness.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("answered: {}", harness.tree().dump()));
        assert_eq!(played.sent().len(), 1);
        assert!(pages.borrow().requests.sent.values().any(|s| matches!(&s.answer, Some(Ok(a)) if a["status"] == 204)));
    }

    /// A project with a SQLite database and a connection to it, trusted, its environment `env` (protected or not).
    async fn query_project(dir: &std::path::Path, protected: bool) -> (AppCtx, std::path::PathBuf) {
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.join("data")), crate::host::TestHost::default());
        let root = dir.join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        rusqlite::Connection::open(root.join("shop.db")).unwrap().execute_batch("CREATE TABLE orders (id INTEGER, customer TEXT); INSERT INTO orders VALUES (1, 'sam'), (2, 'ana'), (3, 'sam');").unwrap();
        std::fs::write(root.join(".taskproxy/databases.json"), json!({ "connections": [{ "id": "shop", "name": "Shop", "kind": "sqlite", "environments": { "*": { "file": "shop.db" } } }] }).to_string()).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        let patch = json!({ "id": id, "patch": { "set": { "_environments": [{ "name": "prod", "protected": protected }], "_activeEnvironment": "prod" } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", Args::new(patch).unwrap()).await.unwrap();
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        (app, root)
    }

    /// Steps the page until `done`.
    async fn step_until(harness: &mut Harness<'static>, pages: &Rc<RefCell<Pages>>, what: &str, done: impl Fn(&Harness<'static>, &Pages) -> bool) {
        let ok = tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !done(harness, &pages.borrow()) {
                harness.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await;
        assert!(ok.is_ok(), "{what}: {}", harness.tree().dump());
    }

    /// In a project not trusted yet, a query block's Run and a request block's Send ask to trust it, in a dialog whose
    /// Trust Project trusts it and does what was asked (2026-12-12: the block only said it wasn't trusted).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_untrusted_projects_query_and_request_blocks_ask_to_trust_it() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _root) = query_project(dir.path(), false).await;
        let untrust = json!({ "patch": { "set": { "app-trusted-projects": [] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(untrust).unwrap()).await.unwrap();
        assert!(!taskproxy::shell_view::open_project_trusted(&app));
        let played = taskproxy::os::play(&app);
        played.reply("https://api.example.com/health", taskproxy::os::HttpReply { status: 200, headers: Vec::new(), body: b"ok".to_vec() });
        let segment = "```taskproxy-query:Orders\nSELECT id FROM orders\n```\n```taskproxy-request:Health\nGET https://api.example.com/health\n```";
        let (pages, mut harness) = drawn_page(app.clone(), &[segment], &[segment]);
        harness.click(Role::Button, "Run query: Orders").steps(2);
        step_until(&mut harness, &pages, "asked to trust", |h, _| h.query(Role::Button, "Trust Project").is_some()).await;
        harness.click(Role::Button, "Cancel").steps(2);
        step_until(&mut harness, &pages, "cancelled", |h, _| h.query(Role::Button, "Trust Project").is_none()).await;
        assert!(!taskproxy::shell_view::open_project_trusted(&app), "cancelled: not trusted");
        harness.click(Role::Button, "Send request: Health").steps(2);
        step_until(&mut harness, &pages, "asked again", |h, _| h.query(Role::Button, "Trust Project").is_some()).await;
        harness.click(Role::Button, "Trust Project").steps(2);
        step_until(&mut harness, &pages, "sent once trusted", |h, _| h.tree().dump().contains("200 OK")).await;
        assert!(taskproxy::shell_view::open_project_trusted(&app));
        harness.click(Role::Button, "Run query: Orders").steps(2);
        step_until(&mut harness, &pages, "ran", |h, _| h.query(Role::ColumnHeader, "id").is_some()).await;
    }

    /// A query block runs on its connection with the page's value as a parameter, its rows shown in a table that
    /// sorts by a column, and the connection's tables listed beside it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_query_block_runs_and_shows_its_rows_in_a_table() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _root) = query_project(dir.path(), false).await;
        let segment = "```taskproxy-query:Sam's orders\nSELECT id, customer FROM orders WHERE customer = {CUSTOMER}\n```";
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        pages.borrow_mut().values.insert(String::from("CUSTOMER"), String::from("sam"));
        harness.click(Role::Button, "Run query: Sam's orders").steps(2);
        step_until(&mut harness, &pages, "ran", |h, _| h.query(Role::ColumnHeader, "customer").is_some()).await;
        let tree = harness.tree().dump();
        assert!(tree.contains("2 rows") && !tree.contains("ana"), "{tree}");
        // Sorted down by id: 3 first
        harness.click(Role::ColumnHeader, "id").step();
        harness.click(Role::ColumnHeader, "id").steps(2);
        let cells: Vec<String> = harness.all(Role::Cell).into_iter().map(|c| c.label).collect();
        assert_eq!(cells.first().map(String::as_str), Some("3"), "{cells:?}");
        harness.click(Role::Button, "Tables for Sam's orders").steps(2);
        step_until(&mut harness, &pages, "tables", |h, _| h.tree().dump().contains("orders")  && h.query(Role::Button, "orders").is_some()).await;
    }

    /// A plain `sql` block runs as a query block does: on the project's only connection, or on the one chosen in a
    /// dialog when it has several, kept for the block across restarts; in a project with none it's only code (2026-12-18: `sql`
    /// blocks never ran).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sql_block_runs_on_the_only_database_or_asks_which() {
        let segment = "```sql:Sam's orders\nSELECT id, customer FROM orders WHERE customer = 'sam'\n```";
        // One connection: runs on it
        let dir = tempfile::tempdir().unwrap();
        let (app, _root) = query_project(dir.path(), false).await;
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        step_until(&mut harness, &pages, "runnable", |h, _| h.query(Role::Button, "Run query: Sam's orders").is_some()).await;
        harness.click(Role::Button, "Run query: Sam's orders").steps(2);
        step_until(&mut harness, &pages, "ran", |h, _| h.query(Role::ColumnHeader, "customer").is_some()).await;
        assert!(!harness.tree().dump().contains("Choose a Database"), "{}", harness.tree().dump());
        // Several: asks which, runs on the one chosen, and runs on it again without asking
        let dir = tempfile::tempdir().unwrap();
        let (app, root) = query_project(dir.path(), false).await;
        rusqlite::Connection::open(root.join("old.db")).unwrap().execute_batch("CREATE TABLE orders (id INTEGER, customer TEXT); INSERT INTO orders VALUES (9, 'sam');").unwrap();
        let both = json!({ "connections": [
            { "id": "shop", "name": "Shop", "kind": "sqlite", "environments": { "*": { "file": "shop.db" } } },
            { "id": "archive", "name": "Archive", "kind": "sqlite", "environments": { "*": { "file": "old.db" } } },
        ] });
        std::fs::write(root.join(".taskproxy/databases.json"), both.to_string()).unwrap();
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        step_until(&mut harness, &pages, "runnable", |h, _| h.query(Role::Button, "Run query: Sam's orders").is_some()).await;
        harness.click(Role::Button, "Run query: Sam's orders").steps(2);
        step_until(&mut harness, &pages, "asked which", |h, _| h.query(Role::Button, "Archive").is_some()).await;
        assert!(harness.query(Role::ColumnHeader, "customer").is_none(), "not run before one is chosen");
        harness.click(Role::Button, "Archive").steps(2);
        step_until(&mut harness, &pages, "ran on Archive", |h, _| h.query(Role::Cell, "9").is_some()).await;
        assert!(harness.query(Role::Button, "Database for Sam's orders: Archive").is_some(), "{}", harness.tree().dump());
        harness.click(Role::Button, "Run query: Sam's orders").steps(2);
        harness.pass_time(0.5).steps(2);
        assert!(harness.query(Role::Button, "Shop").is_none(), "not asked again");
        // Kept with the project: a page drawn again (as after a restart) runs on it without asking
        let kept = |app: &AppCtx| taskproxy::shell_view::project_value(app, super::queries::SQL_DATABASES).map(|(_, v)| v.to_string()).unwrap_or_default();
        step_until(&mut harness, &pages, "kept", |_, p| kept(&p.app).contains("Archive")).await;
        let app = pages.borrow().app.clone();
        drop((pages, harness));
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        step_until(&mut harness, &pages, "runnable again", |h, _| h.query(Role::Button, "Database for Sam's orders: Archive").is_some()).await;
        harness.click(Role::Button, "Run query: Sam's orders").steps(2);
        step_until(&mut harness, &pages, "ran on Archive again", |h, _| h.query(Role::Cell, "9").is_some()).await;
        assert!(harness.query(Role::Button, "Shop").is_none(), "not asked after the restart");
        // None: only code
        let dir = tempfile::tempdir().unwrap();
        let (app, root) = query_project(dir.path(), false).await;
        std::fs::write(root.join(".taskproxy/databases.json"), json!({ "connections": [] }).to_string()).unwrap();
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        step_until(&mut harness, &pages, "connections read", |_, p| p.queries.connections_read()).await;
        harness.steps(2);
        assert!(harness.query(Role::Button, "Copy").is_some() || harness.tree().dump().contains("SELECT"), "shown as code: {}", harness.tree().dump());
        assert!(harness.query(Role::Button, "Run query: Sam's orders").is_none(), "{}", harness.tree().dump());
    }

    /// A SQL block's variable has a field under the block, empty until something's typed: left empty, the variable takes
    /// the page's variable of its name (then the project's, then the global one), else its example, shown after the
    /// field; what's typed comes first, shows only in the field, and is kept for the block across restarts (2026-12-19:
    /// a field was set to Typed or linked to a variable chosen by hand).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sql_blocks_field_takes_whats_typed_else_the_variable_of_its_name() {
        let segment = "```sql:Find\nSELECT id FROM orders WHERE customer = {who = 'ana'} ORDER BY id\n```";
        let dir = tempfile::tempdir().unwrap();
        let (app, _root) = query_project(dir.path(), false).await;
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        step_until(&mut harness, &pages, "its field", |h, _| h.query(Role::MultilineTextInput, "Value of who").is_some()).await;
        assert_eq!(harness.get(Role::MultilineTextInput, "Value of who").value.as_deref(), Some(""));
        harness.get(Role::Label, "who:");
        // Nothing set anywhere: its example, ana's order, shown after the field
        harness.get(Role::Label, "ana");
        harness.click(Role::Button, "Run query: Find").steps(2);
        step_until(&mut harness, &pages, "ran with the example", |h, _| h.query(Role::Cell, "2").is_some()).await;
        assert!(harness.query(Role::Cell, "1").is_none(), "{}", harness.tree().dump());
        // The page's who, found by its name: sam's
        pages.borrow_mut().values.insert(String::from("who"), String::from("sam"));
        step_until(&mut harness, &pages, "from the page", |h, _| h.query(Role::Label, "sam").is_some()).await;
        harness.click(Role::Button, "Run query: Find").steps(2);
        step_until(&mut harness, &pages, "ran with the page's value", |h, _| h.query(Role::Cell, "3").is_some()).await;
        assert!(harness.query(Role::Cell, "2").is_none(), "{}", harness.tree().dump());
        // Typed: before the page's
        harness.focus(Role::MultilineTextInput, "Value of who");
        harness.type_text("ana");
        // (What's typed shows only in its field)
        step_until(&mut harness, &pages, "typed", |h, _| h.query(Role::Label, "sam").is_none()).await;
        assert!(harness.query(Role::Label, "ana").is_none(), "{}", harness.tree().dump());
        harness.click(Role::Button, "Run query: Find").steps(2);
        step_until(&mut harness, &pages, "ran with what's typed", |h, _| h.query(Role::Cell, "2").is_some()).await;
        // Kept with the project: a page drawn again (as after a restart) still has it typed
        let kept = |app: &AppCtx| taskproxy::shell_view::project_value(app, super::queries::SQL_FIELDS).map(|(_, v)| v.to_string()).unwrap_or_default();
        step_until(&mut harness, &pages, "kept", |_, p| kept(&p.app).contains("ana")).await;
        let app = pages.borrow().app.clone();
        drop((pages, harness));
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        step_until(&mut harness, &pages, "its field again", |h, _| h.query(Role::MultilineTextInput, "Value of who").is_some()).await;
        assert_eq!(harness.get(Role::MultilineTextInput, "Value of who").value.as_deref(), Some("ana"));
    }

    /// A field's row is on one line, `name: [field] value`; each part on its own line in a narrow container (2026-12-19: the field took the row and its value and source
    /// ran down beside it a letter a line).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sql_blocks_field_row_is_one_line_unless_narrow() {
        let segment = "```sql:Find\nSELECT id FROM orders WHERE customer = {who = 'ana'}\n```";
        let dir = tempfile::tempdir().unwrap();
        let (app, _root) = query_project(dir.path(), false).await;
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        step_until(&mut harness, &pages, "its field", |h, _| h.query(Role::MultilineTextInput, "Value of who").is_some()).await;
        let (name, field, value) = (harness.get(Role::Label, "who:").rect, harness.get(Role::MultilineTextInput, "Value of who").rect, harness.get(Role::Label, "ana").rect);
        assert!(name.max.x <= field.min.x && field.max.x <= value.min.x, "side by side: {name:?} {field:?} {value:?}");
        assert!(value.min.y < field.max.y && field.min.y < name.max.y, "on one line: {name:?} {field:?} {value:?}");
        // (Narrow: each part on its own line)
        harness.set_size(fabric_ui::vec2(300.0, 600.0));
        harness.steps(2);
        let (name, field) = (harness.get(Role::Label, "who:").rect, harness.get(Role::MultilineTextInput, "Value of who").rect);
        assert!(field.min.y >= name.max.y, "under its name: {name:?} {field:?}");
    }

    /// An input block is `label: field` on one line, the field moving under its label only once what's typed makes it
    /// wider than the room after the label (2026-12-19: the label was always above a field the row's width).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_input_blocks_field_is_on_its_labels_line_until_too_wide() {
        let segment = "```taskproxy-input\nvariable: days\nlabel: Days\n```";
        let dir = tempfile::tempdir().unwrap();
        let (app, _root) = query_project(dir.path(), false).await;
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        step_until(&mut harness, &pages, "its field", |h, _| h.query(Role::TextInput, "Days").is_some()).await;
        let (label, field) = (harness.get(Role::Label, "Days:").rect, harness.get(Role::TextInput, "Days").rect);
        assert!(label.max.x <= field.min.x && field.min.y < label.max.y, "on one line: {label:?} {field:?}");
        pages.borrow_mut().values.insert(String::from("days"), "9".repeat(400));
        harness.steps(2);
        let (label, field) = (harness.get(Role::Label, "Days:").rect, harness.get(Role::TextInput, "Days").rect);
        assert!(field.min.y >= label.max.y, "under its label once too wide: {label:?} {field:?}");
    }

    /// A long value shows as a secret is hinted, its first and last three characters (2026-12-19).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sql_blocks_long_value_shows_hinted() {
        let segment = "```sql:Find\nSELECT id FROM orders WHERE customer = {who}\n```";
        let dir = tempfile::tempdir().unwrap();
        let (app, _root) = query_project(dir.path(), false).await;
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        step_until(&mut harness, &pages, "no value yet", |h, _| h.query(Role::Label, "No value").is_some()).await;
        pages.borrow_mut().values.insert(String::from("who"), String::from("someone@example.com"));
        step_until(&mut harness, &pages, "hinted", |h, _| h.query(Role::Label, "som***com").is_some()).await;
        assert!(!harness.tree().dump().contains("someone@example.com"), "{}", harness.tree().dump());
    }

    /// A SQL or request block named by the line before it shows that line once, above it, not again in its bar; a
    /// title in its fence still shows in the bar (2026-12-19: the line showed twice).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_blocks_line_before_it_is_not_repeated_in_its_bar() {
        let segment = "## Shop\n\nFind every order\n\n```sql\nSELECT id FROM orders\n```\n\nAsk the shop\n\n```taskproxy-request\nGET https://example.com/\n```";
        let dir = tempfile::tempdir().unwrap();
        let (app, _root) = query_project(dir.path(), false).await;
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        step_until(&mut harness, &pages, "drawn", |h, _| h.query(Role::Button, "Run query: Find every order").is_some() && h.query(Role::Button, "Send request: Ask the shop").is_some()).await;
        let dump = harness.tree().dump();
        assert_eq!(dump.matches("\"Find every order\"").count(), 1, "{dump}");
        assert_eq!(dump.matches("\"Ask the shop\"").count(), 1, "{dump}");
        // (A fence's own title is the bar's)
        let titled = "## Shop\n\nFind every order\n\n```sql:Orders\nSELECT id FROM orders\n```";
        let (pages, mut harness) = drawn_page(pages.borrow().app.clone(), &[titled], &[titled]);
        step_until(&mut harness, &pages, "titled", |h, _| h.query(Role::Button, "Run query: Orders").is_some()).await;
        harness.get(Role::Label, "Orders");
    }

    /// A typed field holds several lines, for values such as an address, and the query gets them all (2026-12-18: a
    /// field was one line).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sql_blocks_typed_field_holds_several_lines() {
        let segment = "```sql:Measure\nSELECT length({address = ''}) AS n\n```";
        let dir = tempfile::tempdir().unwrap();
        let (app, _root) = query_project(dir.path(), false).await;
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        step_until(&mut harness, &pages, "its field", |h, _| h.query(Role::MultilineTextInput, "Value of address").is_some()).await;
        harness.focus(Role::MultilineTextInput, "Value of address");
        harness.type_text("123 Main Street\nSpringfield");
        harness.steps(2);
        assert_eq!(harness.get(Role::MultilineTextInput, "Value of address").value.as_deref(), Some("123 Main Street\nSpringfield"));
        harness.click(Role::Button, "Run query: Measure").steps(2);
        step_until(&mut harness, &pages, "ran with both lines", |h, _| h.query(Role::Cell, "27").is_some()).await;
    }

    /// A read that tried to change data (a function that deletes, called from a SELECT) offers Run as a Change, which
    /// asks first and runs it as a change (2026-12-19: it couldn't be run at all).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_read_that_tried_to_change_data_runs_again_as_a_change() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _root) = query_project(dir.path(), false).await;
        let segment = "```taskproxy-query:Count\nSELECT count(*) AS n FROM orders\n```";
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        harness.click(Role::Button, "Run query: Count").steps(2);
        step_until(&mut harness, &pages, "ran", |h, _| h.query(Role::ColumnHeader, "n").is_some()).await;
        assert!(harness.query(Role::Button, "Run as a Change").is_none(), "not for a read that ran");
        // (As PostgreSQL says it when the SELECT's function deletes)
        for shown in pages.borrow_mut().queries.shown.values_mut() {
            shown.answer = Some(Err(format!("{}cannot execute DELETE in a read-only transaction", taskproxy::services::databases::TRIED_CHANGE)));
        }
        harness.steps(2);
        harness.click(Role::Button, "Run as a Change").steps(2);
        step_until(&mut harness, &pages, "asked first", |h, _| h.query(Role::Button, "Run Change").is_some()).await;
        harness.click(Role::Button, "Run Change").steps(2);
        step_until(&mut harness, &pages, "ran as a change", |h, _| h.query(Role::ColumnHeader, "n").is_some()).await;
        let page = pages.borrow().loaded.as_ref().unwrap().id.clone();
        let app = pages.borrow().app.clone();
        let log = taskproxy::commands::from_window(&app, "taskproxy", "db_query_log", Args::new(json!({ "page": page })).unwrap()).await.unwrap();
        let newest = log.as_array().unwrap().iter().map(|e| e["changes"].clone()).collect::<Vec<_>>();
        assert!(newest.contains(&json!(true)), "run as a change: {log}");
    }

    /// A query that changes data asks first, and in a protected environment runs only once the environment's name is
    /// typed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_change_asks_first_and_a_protected_environments_name_is_typed() {
        let dir = tempfile::tempdir().unwrap();
        let (app, root) = query_project(dir.path(), true).await;
        let segment = "```taskproxy-query:Clear\nDELETE FROM orders WHERE customer = 'ana'\n```";
        let (pages, mut harness) = drawn_page(app, &[segment], &[segment]);
        harness.get_label("Changes data");
        harness.click(Role::Button, "Run query: Clear").steps(2);
        harness.pass_time(1.0).steps(2);
        assert!(harness.get(Role::Button, "Run Change").disabled, "not until prod is typed");
        harness.focus(Role::TextInput, "prod");
        harness.type_text("prod");
        harness.step();
        harness.click(Role::Button, "Run Change").steps(2);
        step_until(&mut harness, &pages, "changed", |h, _| h.tree().dump().contains("1 row changed")).await;
        let left: i64 = rusqlite::Connection::open(root.join("shop.db")).unwrap().query_row("SELECT count(*) FROM orders", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 2);
    }

    /// A file input's dialog lists the project's files its filter finds, and the one chosen is the page variable's value.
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
        step_until(&mut harness, &pages, "the files read", |h, _| h.query(Role::Button, "Choose Script").is_some()).await;
        harness.click(Role::Button, "Choose Script").step();
        step_until(&mut harness, &pages, "the files listed", |h, _| h.query(Role::TreeItem, "build.ps1").is_some()).await;
        assert!(harness.query(Role::TreeItem, "notes.md").is_none(), "only what the filter finds");
        harness.click(Role::TreeItem, "build.ps1").step();
        harness.click(Role::Button, "Choose").step();
        assert_eq!(pages.borrow().values.get("Script").map(String::as_str), Some("scripts/build.ps1"));
    }

    /// A tab chosen that can't be kept says why under its tabs, and changes that can't be kept as a draft say so by
    /// the page's note (2026-12-09: both failures were dropped). Here a remote screen of a browser no longer approved,
    /// whose every change is refused.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tab_or_draft_not_kept_says_why() {
        let segment = "<!-- tabs -->\n<!-- tab: First -->\nIn the first.\n<!-- tab: Second -->\nIn the second.\n<!-- /tabs -->";
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let (pages, mut harness) = drawn_page(app.for_browser("gone"), &[segment], &[segment]);
        harness.click(Role::Tab, "Second");
        crate::ui::settle(&mut harness);
        harness.get_label("In the second.");
        assert!(harness.tree().dump().contains("The tab shown couldn't be kept:"), "{}", harness.tree().dump());
        pages.borrow_mut().loaded.as_mut().unwrap().now.segments[0] = String::from("Typed.");
        pages.borrow_mut().keep_draft();
        crate::ui::settle(&mut harness);
        let note = pages.borrow().note.clone();
        assert!(note.as_ref().is_some_and(|(n, _)| n.starts_with("The page's changes couldn't be kept as a draft:")), "{note:?}");
    }

    /// A tab clicked shows at once, before its choice is saved with the project (2026-12-09: it showed only once that
    /// save had landed, so a click seemed to do nothing until then).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tab_clicked_shows_before_its_choice_is_saved() {
        let segment = "<!-- tabs -->\n<!-- tab: First -->\nIn the first.\n<!-- tab: Second -->\nIn the second.\n<!-- /tabs -->";
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let (_pages, mut harness) = drawn_page(app.clone(), &[segment], &[segment]);
        let shown = |h: &Harness<'static>, text: &str| h.tree().dump().contains(text);
        assert!(shown(&harness, "In the first.") && !shown(&harness, "In the second."));
        // (The saves wait behind this one until it's let go)
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        harness.click(Role::Tab, "Second").step();
        let at_once = shown(&harness, "In the second.") && !shown(&harness, "In the first.");
        assert!(taskproxy::shell_view::project_value(&app, PAGE_TABS).is_none_or(|(_, v)| v.as_object().is_none_or(|o| o.is_empty())), "not saved yet");
        release.send(()).unwrap();
        assert!(at_once, "{}", harness.tree().dump());
    }

    /// Two tab sets chosen one after the other, the first's save not landed yet, are both kept with the project: the
    /// second save was built on the project's value from before the first, and undid it.
    #[tokio::test(flavor = "multi_thread")]
    async fn two_tabs_chosen_before_either_save_lands_are_both_kept() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let mut pages = Pages::new(app.clone(), Arc::new(|| {}));
        // (The saves wait behind this one until it's let go)
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        pages.keep_tab("page:p#0#tabs1", "Linux");
        pages.keep_tab("page:p#1#tabs1", "Debug");
        release.send(()).unwrap();
        let both = json!({ "page:p#0#tabs1": "Linux", "page:p#1#tabs1": "Debug" });
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while taskproxy::shell_view::project_value(&app, PAGE_TABS).map(|(_, v)| v) != Some(both.clone()) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("both kept: {:?}", taskproxy::shell_view::project_value(&app, PAGE_TABS)));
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
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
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

    /// Typing a saved page's title keeps going into it once the unsaved-changes warning shows above it (2026-12-21: only
    /// the first letter was kept).
    #[tokio::test(flavor = "multi_thread")]
    async fn typing_a_saved_pages_title_keeps_focus_when_the_unsaved_warning_shows() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let (pages, mut harness) = drawn_page(app, &["Saved"], &["Saved"]);
        pages.borrow_mut().loaded.as_mut().unwrap().now.title.clear();
        pages.borrow_mut().loaded.as_mut().unwrap().saved.title.clear();
        pages.borrow_mut().editing_title = true;
        harness.steps(2);
        assert!(harness.query(Role::Label, UNSAVED_NOTE).is_none());
        harness.focus(Role::TextInput, "Page Title");
        for key in "Reset".chars() {
            harness.type_text(&key.to_string()).step();
        }
        harness.get(Role::Label, UNSAVED_NOTE);
        assert_eq!(pages.borrow().loaded.as_ref().unwrap().now.title, "Reset");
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

    /// A run that says Finished again (its output cleared, say) is acted on once; the terminal's next run is heard.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_finishing_again_is_heard_once_by_pages() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = Pages::new(app.clone(), Arc::new(|| {}));
        let ended = |run: u64| taskproxy::shell_view::testing::send_event(&app, "run-changed", json!({ "projectId": "p", "terminalId": "Repo: Gateway down: Restart", "run": { "run": run, "status": "Finished", "exitCode": 1 } }));
        let heard = || page.inbox.lock().unwrap().len();
        ended(1);
        ended(1);
        assert_eq!(heard(), 1, "once for the run");
        ended(2);
        assert_eq!(heard(), 2, "the next run heard");
    }

    /// An import's or a save's answer lands only on the page it was made on: one for a page left since replaced the
    /// page shown with the other's text (an import's answer landed on whatever page was shown).
    #[test]
    fn a_saves_answer_lands_only_on_its_own_page() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut pages = Pages::new(app, Arc::new(|| {}));
        pages.show_for_test(vec![String::from("Here")], vec![String::from("Here, edited")]);
        let elsewhere = String::from("Elsewhere\n");
        let from = Box::new(pages_now(&pages));
        pages.receive(Incoming::ImportSaved { id: String::from("other"), project: None, text: elsewhere.clone(), name: String::from("notes.md"), from: from.clone(), hash: String::new() });
        pages.receive(Incoming::Saved { id: String::from("other"), project: None, text: elsewhere, from: from.clone(), hash: String::new() });
        let l = pages.loaded.as_ref().unwrap();
        assert_eq!(l.now.segments, ["Here, edited"], "the page shown kept");
        assert!(pages.note.is_none());
        pages.receive(Incoming::ImportSaved { id: String::from("p"), project: None, text: String::from("Imported\n"), name: String::from("notes.md"), from, hash: String::new() });
        assert_eq!(pages.loaded.as_ref().unwrap().now.segments, ["Imported"], "its own lands");
    }

    fn pages_now(pages: &Pages) -> Page {
        pages.loaded.as_ref().map(|l| l.now.clone()).unwrap_or_default()
    }

    /// A task's box in a page is ticked by a click, in the page's markdown and its file at once: in tabs and around
    /// code that looks like one, two in a row, with an editor left open and nothing said. With other changes not
    /// saved yet, it's one more of them.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_task_clicked_in_a_page_is_ticked_in_its_file() {
        const LIST: &str = "- [ ] First {NAME}\n- [x] Second\n\n```sh\n- [ ] code\n```\n\n<!-- tabs -->\n<!-- tab: A -->\n- [ ] In A\n<!-- tab: B -->\n- [ ] In B\n<!-- /tabs -->\n\n- [ ] Last";
        let (_dir, root, _app, pages, mut harness) = page_in_project(&["Other", LIST], &["Other", LIST]).await;
        let file = root.join(".taskproxy/pages/p.md");
        pages.borrow_mut().editing.insert(0);
        harness.steps(2);
        harness.click(Role::CheckBox, "Last").step();
        harness.click(Role::CheckBox, "Second").step();
        assert!(harness.query(Role::Label, UNSAVED_NOTE).is_none(), "{}", harness.tree().dump());
        let ticked = LIST.replace("[ ] Last", "[x] Last").replace("[x] Second", "[ ] Second");
        assert_eq!(segments(&pages), vec!["Other", ticked.as_str()]);
        until(&mut harness, || !pages.borrow().changed()).await;
        assert_eq!(page_format::parse(&std::fs::read_to_string(&file).unwrap()).segments, ["Other", ticked.as_str()]);
        assert!(pages.borrow().note.is_none() && pages.borrow().editing.contains(&0));
        assert_eq!(pages.borrow().loaded.as_ref().unwrap().segment_saved[1], ticked, "its Revert goes back to it");
        // With a change not saved yet: another of them
        pages.borrow_mut().loaded.as_mut().unwrap().now.segments[0] = String::from("Other, edited");
        harness.step();
        harness.click(Role::CheckBox, "In A").steps(2);
        let more = ticked.replace("[ ] In A", "[x] In A");
        assert_eq!(segments(&pages), vec!["Other, edited", more.as_str()]);
        assert!(pages.borrow().changed() && !pages.borrow().saves.saving());
        harness.get(Role::Label, UNSAVED_NOTE);
    }

    /// A tick that can't be saved (the page's file changed since it was read) stays as a change not saved, said; and a
    /// task only a variable's value holds can't be ticked in the page.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tick_that_cant_be_saved_is_said_and_kept() {
        let (_dir, root, _app, pages, mut harness) = page_in_project(&["- [ ] One"], &["- [ ] One"]).await;
        let file = root.join(".taskproxy/pages/p.md");
        std::fs::write(&file, "Theirs\n").unwrap();
        pages.borrow_mut().tick(0, 0);
        until(&mut harness, || pages.borrow().saves.conflict.is_some()).await;
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "Theirs\n");
        assert_eq!(segments(&pages), vec!["- [x] One"]);
        assert!(pages.borrow().changed() && !pages.borrow().saving_tick());
        let values = HashMap::from([(String::from("LIST"), json!("- [ ] a"))]);
        let scopes = taskproxy::services::variable_names::Scopes { page: &Map::new(), project: &values, global: &HashMap::new() };
        assert_eq!(toggle_task("{LIST}\n\n- [ ] b", 0, &scopes), None);
        assert_eq!(toggle_task("{LIST}\n\n- [ ] b", 1, &scopes).as_deref(), Some("{LIST}\n\n- [x] b"));
    }

    /// What's typed while a save is on its way is kept, unsaved, once the save lands; with nothing typed meanwhile
    /// the page is the file saved (2026-12-10: the save's answer put the page back to what was sent, so text typed
    /// while it was saving was lost).
    #[test]
    fn changes_made_while_a_page_saves_are_kept_once_the_save_lands() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut pages = Pages::new(app, Arc::new(|| {}));
        pages.show_for_test(vec![String::from("Old")], vec![String::from("Sent")]);
        let sent = pages_now(&pages);
        let text = page_format::write(&sent);
        pages.loaded.as_mut().unwrap().now.segments[0] = String::from("Typed meanwhile");
        pages.receive(Incoming::Saved { id: String::from("p"), project: pages.project.clone(), text: text.clone(), from: Box::new(sent.clone()), hash: String::new() });
        let l = pages.loaded.as_ref().unwrap();
        assert_eq!(l.now.segments, ["Typed meanwhile"], "what was typed is kept");
        assert_eq!(l.saved.segments, ["Sent"], "the file as saved");
        assert!(pages.changed());
        // Nothing typed meanwhile: the page is as saved
        let sent = pages_now(&pages);
        let text = page_format::write(&sent);
        pages.receive(Incoming::Saved { id: String::from("p"), project: pages.project.clone(), text, from: Box::new(sent), hash: String::new() });
        assert!(!pages.changed());
        assert_eq!(pages.loaded.as_ref().unwrap().now.segments, ["Typed meanwhile"]);
    }

    /// A segment moved by Alt+Down on its pencil moves once the frame has drawn every segment, so that frame draws
    /// each segment once and the next has it moved, its pencil keeping focus (2026-12-10: it moved while the list was
    /// drawn, so the frame drew it twice and the segment after it not at all).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_segment_moved_by_its_keys_moves_once_the_list_is_drawn() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let (pages, mut harness) = drawn_page(app, &["First one.", "Second one.", "Third one."], &["First one.", "Second one.", "Third one."]);
        harness.focus(Role::Button, "Edit segment").step();
        let alt = fabric_ui::Modifiers { alt: true, ..Default::default() };
        harness.run(fabric_ui::UiInput { events: vec![fabric_ui::InputEvent::Key(fabric_ui::Key::Down)], modifiers: alt, ..Default::default() });
        for text in ["First one.", "Second one.", "Third one."] {
            let drawn = harness.all(Role::Paragraph).into_iter().filter(|p| p.label == text).count();
            assert_eq!(drawn, 1, "{text} drawn once in the frame it moved");
        }
        assert_eq!(segments(&pages), vec!["Second one.", "First one.", "Third one."]);
        harness.step();
        harness.step();
        let edits: Vec<_> = harness.all(Role::Button).into_iter().filter(|b| b.label == "Edit segment").collect();
        assert_eq!(harness.focused().map(|f| f.rect), Some(edits[1].rect), "its pencil keeps focus where it is now");
    }

    /// Code blocks are numbered in the page's order, so each segment's request block has an answer of its own and a
    /// runbook's run marks the step whose block ran (2026-12-10: numbered from 1 in each segment, the first request
    /// block of every segment shared one answer).
    #[tokio::test(flavor = "multi_thread")]
    async fn code_blocks_are_numbered_in_the_pages_order() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let first = "```taskproxy-request:First\nGET https://api.example.com/one\n```";
        let second = "## Then\n\n```taskproxy-request:Second\nGET https://api.example.com/two\n```";
        let (pages, _harness) = drawn_page(app, &[first, second], &[first, second]);
        let looked = pages.borrow().requests.looked.clone();
        assert!(looked.contains("p#1") && looked.contains("p#2"), "each block its own key: {looked:?}");
        assert_eq!(pages.borrow_mut().segment_of_block(2), Some(1), "the second block is the second segment's");
    }

    /// The file read again after a change on disk, but read before a save went out, is the file as it was before that
    /// save, and isn't taken (2026-12-10: it landed after the save and put the page back to the older file).
    #[test]
    fn a_read_of_the_file_from_before_a_save_is_not_taken() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut pages = Pages::new(app, Arc::new(|| {}));
        pages.show_for_test(vec![String::from("Saved")], vec![String::from("Saved")]);
        let asked_before = pages.saves_sent;
        pages.save();
        pages.receive(Incoming::Reread { id: String::from("p"), text: String::from("Older on disk\n"), sent: asked_before });
        assert_eq!(pages.loaded.as_ref().unwrap().now.segments, ["Saved"], "the older file isn't shown");
        let now = pages.saves_sent;
        pages.receive(Incoming::Reread { id: String::from("p"), text: String::from("Newer on disk\n"), sent: now });
        assert_eq!(pages.loaded.as_ref().unwrap().now.segments, ["Newer on disk"], "a read since is taken");
    }
}
