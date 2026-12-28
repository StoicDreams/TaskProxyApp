//! Markdown with Web UI's elements in it, read into blocks and drawn natively, for what still holds them: a project's
//! pages written in the older style (their prose, `prose_ui`), Files' preview of a markdown file, and Web UI's shared
//! documents (`<webui-content src>`, read from cdn.myfi.ws and kept by the services). Markdown is drawn as rich text,
//! `<webui-tabs>` as tabs (each `<webui-button slot="tabs">` the name of the `<webui-content slot="content">` after
//! it), `<webui-alert>` as an alert, `<webui-page-segment>` as a segment, `<webui-data>` and the app's own components
//! (`<app-...>`) as nothing. Lines inside are taken out of the indent the HTML gave them, so markdown reads them as it
//! would at the file's top level. Anything else between tags is read as markdown. Also the one way the app draws
//! markdown (`markdown_ui`, `markdown_read_ui`), which the app's own pages (`app_pages`) draw their prose with.

use fabric_ui::Ui;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use taskproxy::app::AppCtx;

/// A part of a file, as it's drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Markdown(String),
    /// Tabs: their theme colour, and each one's name and what it shows.
    Tabs { theme: String, tabs: Vec<(String, Vec<Block>)>, by_os: bool },
    Alert { variant: String, text: String },
    /// A `webui-quote`: a bar of its theme's colour beside the text, not an alert.
    Quote { variant: String, text: String },
    Segment(Vec<Block>),
    /// The page's title and subtitle (`{APP_NAME}` is Task Proxy).
    Data { title: String, subtitle: String },
    /// Web UI's shared document at this address, drawn in its place.
    Remote(String),
    /// One of the app's own components (`app-files`), which shows nothing here.
    Component(String),
    /// The page's help: its heading and what it holds (not drawn in the page).
    Help { heading: String, blocks: Vec<Block> },
}

/// The value of attribute `name` in an opening tag's text.
fn attr(tag: &str, name: &str) -> Option<String> {
    let at = tag.find(&format!("{name}=\""))? + name.len() + 2;
    let end = tag[at..].find('"')? + at;
    Some(tag[at..end].to_string())
}

/// `text` with the indent its lines have in common taken off, and blank lines at either end dropped.
pub fn dedent(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    // (Taken off only where it's whitespace that ends on a character's edge: a line indented with a wider space, such
    // as U+3000, panicked when cut inside it)
    let out: Vec<&str> = lines.iter().map(|l| l.get(..indent).filter(|lead| lead.trim().is_empty()).map_or_else(|| l.trim_start(), |_| &l[indent..])).collect();
    out.join("\n").trim_matches('\n').to_string()
}

/// Where the element `name` that opens at `from` (its `<`) closes: the end of its closing tag, counting the same
/// elements inside it.
fn closing(text: &str, name: &str, from: usize) -> Option<(usize, usize)> {
    let (open, close) = (format!("<{name}"), format!("</{name}>"));
    let mut depth = 0usize;
    let mut at = from;
    // (Each closing tag looked for once, and opening ones only before it: looked for again from each opening tag,
    // elements nested thousands deep took minutes)
    let mut next_close = text[at..].find(&close).map(|i| i + at)?;
    loop {
        match text[at..next_close].find(&open).map(|i| i + at) {
            Some(o) => {
                depth += 1;
                at = o + open.len();
            }
            None => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some((next_close, next_close + close.len()));
                }
                at = next_close + close.len();
                next_close = text[at..].find(&close).map(|i| i + at)?;
            }
        }
    }
}

/// How markdown is read: Web UI's way (each line a paragraph of its own, as it makes a `<p>` of each, web and mail
/// links only) for the app's pages and help, or a file's (CommonMark's paragraphs, front matter at its start, links
/// relative to `base` too).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Reading<'a> {
    /// A paragraph's lines joined, as CommonMark reads them (rather than each a paragraph, as Web UI does).
    pub joined: bool,
    /// Front matter at the very start read as such (shown as a small table of its fields with values).
    pub front_matter: bool,
    /// Where a file's relative links are from (`taskproxy-file:///path`): links to the project's files.
    pub base: Option<&'a str>,
}

impl Reading<'_> {
    /// Web UI's markdown: the app's pages, its help, and a page's segments.
    pub const WEB: Reading<'static> = Reading { joined: false, front_matter: false, base: None };
}

/// The schemes a markdown file's links may have: the web's, mail, and the project's files.
const FILE_SCHEMES: [&str; 4] = ["https", "http", "mailto", "taskproxy-file"];

/// The base the app's own pages read their links from (`app_pages`), so `[Contact](/contact)` is a link to that
/// route: `taskproxy-app:///contact`.
pub const APP_BASE: &str = "taskproxy-app:///";

/// The schemes the app's own pages' links may have: the web's, mail, and the app's routes.
const APP_SCHEMES: [&str; 4] = ["https", "http", "mailto", "taskproxy-app"];

/// Markdown drawn as the app's pages draw it, as Web UI's markdown is: each line a paragraph of its own, paragraphs
/// `PARAGRAPH_GAP` apart, headings by level with room above them, code blocks highlighted with Copy, lists with their
/// markers beside their items, quotes beside a bar of their theme's colour, tables with a header row in the info
/// colour, and inline code on Web UI's code colours. Text is the theme's text colour, headings and links too (links
/// underlined): Erik's rule (2026-12-06) is black or white text, never a decorative colour. HTML comments and tags
/// show only their text. Drawn by Fabric UI's `markdown_view`, the one markdown renderer. A link clicked in it.
pub fn markdown_ui(ui: &mut Ui, text: &str) -> Option<String> {
    markdown_read_ui(ui, text, Reading::WEB)
}

/// Markdown read as `reading` says, drawn as `markdown_ui` draws it, what a search found marked (`with_found`). A
/// link clicked in it.
pub fn markdown_read_ui(ui: &mut Ui, text: &str, reading: Reading) -> Option<String> {
    let blocks = parsed(text, reading);
    blocks_ui(ui, text, &blocks, reading)
}

/// Markdown still being written (an AI's reply, its text so far), drawn as `markdown_read_ui` draws it; `of` names
/// what it's the text of. A long one is read again ten times a second at most, and none of its versions is kept.
pub fn markdown_growing_ui(ui: &mut Ui, of: &str, text: &str, reading: Reading) -> Option<String> {
    let (blocks, again) = growing(of, text, reading);
    if let Some(seconds) = again {
        ui.request_repaint_after(seconds);
    }
    blocks_ui(ui, text, &blocks, reading)
}

/// Draws `blocks`, read from `text`.
fn blocks_ui(ui: &mut Ui, text: &str, blocks: &[fabric_ui::widgets::MarkdownBlock], reading: Reading) -> Option<String> {
    let mut style = web_style(ui, reading.front_matter);
    style.found = found_now();
    style.clickable_tasks = TASKS.get();
    let r = ui.markdown_view_response(blocks, &style, &mut CodeBlocks);
    if let Some(task) = r.toggled {
        TICKED.set(Some(Ticked { text: text.as_ptr() as usize, task }));
    }
    if let Some(rect) = r.found {
        saw_found(rect);
    }
    r.clicked
}

/// A task's box clicked in markdown drawn inside `with_tasks`: the text it's in (by where that is in memory, which
/// tells apart two texts that say the same) and its number among that text's tasks, from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticked {
    text: usize,
    pub task: usize,
}

impl Ticked {
    /// Its number in a text made of `parts` in order, each drawn from the very text given here, each part's tasks
    /// counted by `tasks`. None when it's in none of them.
    pub fn number_in<'a>(self, parts: impl IntoIterator<Item = &'a str>, mut tasks: impl FnMut(&'a str) -> usize) -> Option<usize> {
        let mut before = 0;
        for part in parts {
            if part.as_ptr() as usize == self.text {
                return Some(before + self.task);
            }
            before += tasks(part);
        }
        None
    }
}

thread_local! {
    /// Whether tasks' boxes in the markdown drawn now can be clicked (inside `with_tasks`), and the one that was.
    static TASKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static TICKED: std::cell::Cell<Option<Ticked>> = const { std::cell::Cell::new(None) };
}

/// Runs `draw` with the boxes of tasks (`- [ ]`) clickable in the markdown it draws: what it gives, and the task
/// clicked, for the caller to write into the markdown (`toggle_task` and the like) and save. Only for markdown the
/// person can change where it's shown: elsewhere (help, an AI's reply, release notes) the boxes only show their state.
pub fn with_tasks<R>(draw: impl FnOnce() -> R) -> (R, Option<Ticked>) {
    tasks_clickable(true, draw)
}

fn tasks_clickable<R>(clickable: bool, draw: impl FnOnce() -> R) -> (R, Option<Ticked>) {
    let (was, before) = (TASKS.replace(clickable), TICKED.take());
    let r = draw();
    TASKS.set(was);
    (r, TICKED.replace(before))
}

/// Draws `text` by its `parts` (as `Ticked::number_in` takes them), a task clicked in one said as the whole text's.
pub fn with_tasks_of<'a, R>(text: &str, parts: impl IntoIterator<Item = &'a str>, tasks: impl FnMut(&'a str) -> usize, draw: impl FnOnce() -> R) -> R {
    let (r, ticked) = tasks_clickable(TASKS.get(), draw);
    if let Some(task) = ticked.and_then(|t| t.number_in(parts, tasks)) {
        TICKED.set(Some(Ticked { text: text.as_ptr() as usize, task }));
    }
    r
}

/// Whether each task in `text` is done, in order, as `markdown_read_ui` numbers them.
pub fn markdown_tasks(text: &str, reading: Reading) -> Vec<bool> {
    fabric_ui::widgets::task_states(&read(text, reading))
}

/// Whether each task in `text` is done, in order, as `prose_ui` numbers them: those in Web UI's tabs and segments too,
/// shown or not.
pub fn prose_tasks(text: &str, reading: Reading) -> Vec<bool> {
    let blocks = parse(text);
    let mut out = Vec::new();
    for (text, reading) in markdown_of(&blocks, reading) {
        out.extend(markdown_tasks(text, reading));
    }
    out
}

/// `text`, markdown `markdown_ui` draws, with its task number `task` ticked or unticked.
pub fn toggle_markdown_task(text: &str, task: usize) -> Option<String> {
    fabric_ui::widgets::toggle_task_read(text, task, |text| markdown_tasks(text, Reading::WEB))
}

/// `text` with its task number `task`, as `prose_ui` numbers them, ticked or unticked. None when the text has no such
/// task.
pub fn toggle_prose_task(text: &str, task: usize, reading: Reading) -> Option<String> {
    fabric_ui::widgets::toggle_task_read(text, task, |text| prose_tasks(text, reading))
}

/// The markdown in `blocks` in order, each with how `draw` reads it.
fn markdown_of<'a, 'r>(blocks: &'a [Block], reading: Reading<'r>) -> Vec<(&'a str, Reading<'r>)> {
    let inner = Reading { front_matter: false, ..reading };
    let mut out = Vec::new();
    for (k, block) in blocks.iter().enumerate() {
        match block {
            Block::Markdown(text) => out.push((text.as_str(), if k == 0 { reading } else { inner })),
            Block::Segment(blocks) => out.extend(markdown_of(blocks, inner)),
            Block::Tabs { tabs, .. } => tabs.iter().for_each(|(_, blocks)| out.extend(markdown_of(blocks, inner))),
            _ => {}
        }
    }
    out
}

thread_local! {
    /// What a search found, marked in the markdown and code drawn inside `with_found`, and where the first place was
    /// drawn.
    static FOUND: RefCell<Option<(fabric_ui::widgets::Found, Option<fabric_ui::Rect>)>> = const { RefCell::new(None) };
}

/// Runs `draw` with `found` marked in the markdown and code blocks it draws (`markdown_read_ui`, `code_ui`,
/// `code_block::lines`): what it gives, and where the first place found was drawn.
pub fn with_found<R>(found: Option<&fabric_ui::widgets::Found>, draw: impl FnOnce() -> R) -> (R, Option<fabric_ui::Rect>) {
    let before = FOUND.with(|f| f.replace(found.map(|found| (found.clone(), None))));
    let r = draw();
    let at = FOUND.with(|f| std::mem::replace(&mut *f.borrow_mut(), before)).and_then(|(_, at)| at);
    (r, at)
}

/// What's to be marked as found in what's drawn now (inside `with_found`).
pub fn found_now() -> Option<fabric_ui::widgets::Found> {
    FOUND.with(|f| f.borrow().as_ref().map(|(found, _)| found.clone()))
}

/// Notes where a place found was drawn: the first is kept.
pub fn saw_found(rect: fabric_ui::Rect) {
    FOUND.with(|f| {
        if let Some((_, at)) = f.borrow_mut().as_mut() {
            at.get_or_insert(rect);
        }
    });
}

/// How many texts' markdown is kept read, and how many bytes of text, before all are let go.
const MOST_PARSED: usize = 2048;
const MOST_PARSED_BYTES: usize = 16 * 1024 * 1024;

/// Markdown read, kept by a hash of how it was read and its text, with the text to be sure.
type Parsed = HashMap<u64, (String, std::rc::Rc<Vec<fabric_ui::widgets::MarkdownBlock>>)>;

thread_local! {
    /// Markdown read, by its text: drawn every frame, it's read once (2026-12-06: a long page's segments were read
    /// again each frame).
    static PARSED: RefCell<Parsed> = RefCell::new(HashMap::new());
    /// The bytes of text in `PARSED`.
    static PARSED_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Texts still being written, by what they're of (`markdown_growing_ui`): each as last read, and when.
    static GROWING: RefCell<HashMap<String, Growing>> = RefCell::new(HashMap::new());
}

/// A text still being written, as last read.
struct Growing {
    text: String,
    blocks: std::rc::Rc<Vec<fabric_ui::widgets::MarkdownBlock>>,
    at: std::time::Instant,
}

/// How long a text being written is shown as last read before it's read again, once it's longer than
/// `READ_AT_ONCE`: read whole for every piece that came, a long reply took more of the processor the longer it got.
const READ_AGAIN: std::time::Duration = std::time::Duration::from_millis(100);
const READ_AT_ONCE: usize = 4096;

/// How many texts being written are kept as last read.
const MOST_GROWING: usize = 16;

/// The blocks of the text being written as `of`, read again at most ten times a second once it's long, and the
/// seconds until it is read again when there's more of it than is shown.
fn growing(of: &str, text: &str, reading: Reading) -> (std::rc::Rc<Vec<fabric_ui::widgets::MarkdownBlock>>, Option<f64>) {
    GROWING.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some(last) = kept.get(of) {
            if last.text == text {
                return (last.blocks.clone(), None);
            }
            let since = last.at.elapsed();
            if text.len() > READ_AT_ONCE && since < READ_AGAIN && text.starts_with(&last.text) {
                return (last.blocks.clone(), Some((READ_AGAIN - since).as_secs_f64()));
            }
        }
        if kept.len() >= MOST_GROWING && !kept.contains_key(of) {
            kept.clear();
        }
        let blocks = read(text, reading);
        kept.insert(of.to_string(), Growing { text: text.to_string(), blocks: blocks.clone(), at: std::time::Instant::now() });
        (blocks, None)
    })
}

/// `text` with each emoji shortcode (`:rocket:`) as its emoji, as Web UI's markdown and GitHub show them, except in
/// code (fenced blocks and `code` spans). A name that isn't an emoji's stays as written.
pub fn with_emoji(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains(':') {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<String> = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let mark: String = trimmed.chars().take_while(|c| *c == '`' || *c == '~').collect();
        if mark.len() >= 3 && mark.chars().all(|c| c == mark.chars().next().unwrap_or('`')) {
            match &fence {
                Some(open) if mark.starts_with(open.as_str()) && trimmed.trim_end().chars().all(|c| c == mark.chars().next().unwrap_or('`')) => fence = None,
                Some(_) => {}
                None => fence = Some(mark),
            }
            out.push_str(line);
            continue;
        }
        if fence.is_some() {
            out.push_str(line);
            continue;
        }
        // Outside code spans, `:name:` becomes its emoji
        let mut in_code = false;
        let mut rest = line;
        while !rest.is_empty() {
            if let Some(after) = rest.strip_prefix('`') {
                in_code = !in_code;
                out.push('`');
                rest = after;
                continue;
            }
            if !in_code
                && let Some(after) = rest.strip_prefix(':')
                && let Some(end) = after.find(':')
                && end > 0
                && after[..end].chars().all(|c| c.is_ascii_alphanumeric() || "_+-".contains(c))
                && let Some(emoji) = taskproxy::shell_view::emoji(&after[..end])
            {
                out.push_str(emoji);
                rest = &after[end + 1..];
                continue;
            }
            let c = rest.chars().next().unwrap_or_default();
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    std::borrow::Cow::Owned(out)
}

/// `text`'s markdown blocks, read once for it as `reading` says.
fn parsed(text: &str, reading: Reading) -> std::rc::Rc<Vec<fabric_ui::widgets::MarkdownBlock>> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (reading, text).hash(&mut h);
    let key = h.finish();
    PARSED.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some((kept_text, blocks)) = kept.get(&key)
            && kept_text == text
        {
            return blocks.clone();
        }
        let bytes = PARSED_BYTES.get() + text.len();
        if kept.len() >= MOST_PARSED || bytes > MOST_PARSED_BYTES {
            kept.clear();
            PARSED_BYTES.set(text.len());
        } else {
            PARSED_BYTES.set(bytes);
        }
        let blocks = read(text, reading);
        kept.insert(key, (text.to_string(), blocks.clone()));
        blocks
    })
}

/// Reads `text`'s markdown blocks as `reading` says.
fn read(text: &str, reading: Reading) -> std::rc::Rc<Vec<fabric_ui::widgets::MarkdownBlock>> {
    let links = match reading.base {
        Some(base) => fabric_ui::widgets::MarkdownLinks { base: Some(base), schemes: if base.starts_with(APP_BASE) { &APP_SCHEMES } else { &FILE_SCHEMES } },
        None => fabric_ui::widgets::MarkdownLinks::default(),
    };
    let line_breaks = if reading.joined { fabric_ui::widgets::LineBreaks::Joined } else { fabric_ui::widgets::LineBreaks::Paragraphs };
    let options = fabric_ui::widgets::MarkdownOptions { links, line_breaks, front_matter: reading.front_matter };
    let blocks = std::rc::Rc::new(fabric_ui::widgets::markdown_blocks(&with_emoji(text), &options));
    #[cfg(test)]
    MARKDOWN_READ.with(|n| n.set(n.get() + 1));
    blocks
}

#[cfg(test)]
thread_local! {
    /// How many texts' markdown was read on this thread, for tests that check it's read once.
    pub static MARKDOWN_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Web UI's space between a segment's paragraphs (`calc(1.5 * var(--padding))`, 12 px at its 16 px text), in ems.
const PARAGRAPH_GAP: f32 = 0.75;

/// Web UI's heading sizes, h1 to h6, in ems (`h1 { font-size: 2em }` ...).
const HEADING_EMS: [f32; 6] = [2.0, 1.6, 1.3, 1.15, 1.05, 1.0];

/// The theme of a quote with none of its own (`> [success] ...` names one), as Web UI's markdown has it.
const QUOTE_THEME: &str = "info";

/// Web UI's look for markdown: headings bold at its sizes, in the theme's heading font (and capitals) to h4 as
/// `--font-family-display` is, in the text's colour (`color: inherit`); links in the text's colour, underlined; a
/// quote's bar in the info colour on a faint shade; tables `theme="info"`, so their header row is the info colour;
/// and code inside something with a theme on that colour in the colour drawn on it (`[theme] code`), elsewhere on the
/// theme's subtle code background (2026-12-06: it was always on the info colour, which reads as selected text).
fn web_style(ui: &Ui, front_matter: bool) -> fabric_ui::widgets::MarkdownStyle {
    let info = crate::widgets::color(ui, QUOTE_THEME).unwrap_or(ui.theme().accent);
    let ink = crate::widgets::offset(ui, QUOTE_THEME).unwrap_or(ui.theme().strong_text);
    fabric_ui::widgets::MarkdownStyle {
        heading_ems: HEADING_EMS,
        display_headings: 4,
        headings_in_text_color: true,
        heading_rules: 0,
        block_gap: PARAGRAPH_GAP,
        heading_gap: 0.5,
        item_gap: 0.25,
        links_in_text_color: true,
        quote_bar: Some(info),
        quote_bg: Some(ui.theme().text.alpha(0.06)),
        quote_weak: false,
        quote_code: Some((info, ink)),
        table_code: Some((info, ink)),
        table_head: Some((info, ink)),
        front_matter,
        selectable: false,
        found: None,
        clickable_tasks: false,
    }
}

/// Code blocks in markdown drawn as pages draw theirs (Web UI's `webui-code`): a bar in the info colour with Copy
/// and the language, over the code in the theme's code box, highlighted by its language off the window's thread.
struct CodeBlocks;

impl fabric_ui::widgets::MarkdownHooks for CodeBlocks {
    fn code_block(&mut self, ui: &mut Ui, language: &str, title: &str, code: &str) -> bool {
        code_ui(ui, language, title, code);
        true
    }
}

/// A code block of `language` as pages draw one, with Copy and no Run: a bar in the info colour with its title (Web
/// UI's ```` ```pwsh:Title ````), Copy and the language, over the code, highlighted off the window's thread (plain
/// until it is).
pub fn code_ui(ui: &mut Ui, language: &str, title: &str, code: &str) {
    script_ui(ui, language, title, code, None);
}

/// `code_ui`, with a play button beside Copy when `run` gives its name and tooltip: true when it was clicked.
pub fn script_ui(ui: &mut Ui, language: &str, title: &str, code: &str, run: Option<(&str, &str)>) -> bool {
    let language = language.to_lowercase();
    let mut ran = false;
    let copy = crate::code_block::bar(ui, title, &language, "Copy code", |row| {
        if let Some((name, tip)) = run {
            let size = row.theme().row_height;
            ran = crate::icons::button_tip(row, "play", size, name, tip).clicked();
        }
    });
    if copy {
        ui.copy_text(code);
    }
    let path = crate::code_block::block_path(&language);
    HIGHLIGHTS.with(|h| {
        let mut h = h.borrow_mut();
        let h = h.get_or_insert_with(|| crate::code_block::Highlights::new(Arc::new(wake_all)));
        crate::code_block::lines(ui, code, h.tokens(&path, code));
    });
    ran
}

thread_local! {
    /// Code blocks' highlighting in markdown, done off the window's thread.
    static HIGHLIGHTS: RefCell<Option<crate::code_block::Highlights>> = const { RefCell::new(None) };
}

/// Wakes every window that asked to be (`init`): something they draw is ready.
fn wake_all() {
    let wakes = LOADER.lock().map(|mut loader| loader.live_wakes()).unwrap_or_default();
    for wake in wakes {
        wake();
    }
}

/// Whether every code block drawn in markdown on this thread is highlighted, for tests.
#[cfg(test)]
pub fn highlighted() -> bool {
    HIGHLIGHTS.with(|h| h.borrow_mut().as_mut().is_none_or(crate::code_block::Highlights::ready))
}

/// The elements read as blocks of their own.
const ELEMENTS: [&str; 7] = ["webui-tabs", "webui-alert", "webui-page-segment", "webui-data", "webui-content", "webui-quote", "webui-page-help"];

/// How deep elements are read inside each other: deeper, what's inside is read as markdown (its tags showing only
/// their text). A project's page nesting thousands read each inside the last until the window's thread ran out of
/// stack, and ended the app.
const MOST_DEPTH: usize = 24;

/// Reads a file into blocks.
pub fn parse(text: &str) -> Vec<Block> {
    parse_in(text, 0)
}

/// Reads `text` into blocks, `depth` elements inside others.
fn parse_in(text: &str, depth: usize) -> Vec<Block> {
    if depth >= MOST_DEPTH {
        let text = dedent(text);
        return if text.trim().is_empty() { Vec::new() } else { vec![Block::Markdown(text)] };
    }
    // (Tags are found in `text` with its code's `<` hidden, so an element written as an example, in a code block or a
    // `code` span, is shown, never read: 2026-12-07, the page guide's `<webui-tabs>` in a code span broke its tabs)
    let masked = mask_code(text);
    let mut out = Vec::new();
    // (Where each element's tag, and `<app-`, is next, kept while it's ahead: looking for each again from every
    // element read scanned the rest of the text each time, minutes for a page of thousands of elements, 2026-12-10)
    let mut ahead: Vec<Option<Option<usize>>> = vec![None; ELEMENTS.len() + 1];
    let mut rest = 0;
    let mut markdown = String::new();
    let flush = |markdown: &mut String, out: &mut Vec<Block>| {
        let text = dedent(markdown);
        if !text.trim().is_empty() {
            out.push(Block::Markdown(text));
        }
        markdown.clear();
    };
    while rest < text.len() {
        // The next of the elements read on their own, not in fenced code (an example of one is code, 2026-12-07)
        for (k, next) in ahead.iter_mut().enumerate() {
            if next.is_none_or(|at| at.is_some_and(|at| at < rest)) {
                let pattern = ELEMENTS.get(k).map_or_else(|| String::from("<app-"), |name| format!("<{name}"));
                *next = Some(find_from(&masked, rest, &pattern));
            }
        }
        let next = ahead
            .iter()
            .enumerate()
            .filter_map(|(k, at)| at.flatten().map(|at| (at, k)))
            .min()
            .map(|(at, k)| match ELEMENTS.get(k) {
                Some(name) => (at, name.to_string()),
                None => (at, text[at + 1..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect()),
            });
        let Some((start, name)) = next else {
            markdown.push_str(&text[rest..]);
            break;
        };
        let name = name.as_str();
        markdown.push_str(&text[rest..start]);
        let Some(tag_end) = masked[start..].find('>').map(|i| i + start) else {
            markdown.push_str(&text[start..]);
            break;
        };
        let tag = &text[start..=tag_end];
        let Some((inner_end, end)) = closing(&masked, name, start) else {
            markdown.push_str(&text[start..]);
            break;
        };
        // (An opening tag left without its `>` takes the closing tag's as its own, ending after its element does: read
        // as text, since its inside would run backwards, which panicked and ended the app on any page or preview
        // holding one, 2026-12-09)
        if inner_end <= tag_end {
            markdown.push_str(&text[start..end]);
            rest = end;
            continue;
        }
        let inner = &text[tag_end + 1..inner_end];
        flush(&mut markdown, &mut out);
        let app_name = |t: String| t.replace("{APP_NAME}", "Task Proxy");
        out.push(match name {
            "webui-data" => Block::Data {
                title: app_name(attr(tag, "data-page-title").unwrap_or_default()),
                subtitle: app_name(attr(tag, "data-page-subtitle").unwrap_or_default()),
            },
            "webui-quote" => Block::Quote { variant: attr(tag, "theme").unwrap_or_else(|| String::from("info")), text: dedent(inner) },
            "webui-page-help" => Block::Help { heading: attr(tag, "heading").unwrap_or_default(), blocks: parse_in(inner, depth + 1) },
            app if app.starts_with("app-") => Block::Component(app.to_string()),
            "webui-content" => match attr(tag, "src") {
                Some(src) => Block::Remote(src),
                None => Block::Segment(parse_in(inner, depth + 1)),
            },
            // (`data-subscribe="app-os-tab:setTab"`: opened on the tab named for this computer's system)
            "webui-tabs" => Block::Tabs { theme: attr(tag, "theme").unwrap_or_default(), tabs: tabs(inner, &masked[tag_end + 1..inner_end], depth + 1), by_os: attr(tag, "data-subscribe").is_some_and(|s| s.contains("app-os-tab")) },
            "webui-alert" => Block::Alert { variant: attr(tag, "variant").or_else(|| attr(tag, "theme")).unwrap_or_else(|| String::from("info")), text: dedent(inner) },
            _ => Block::Segment(parse_in(inner, depth + 1)),
        });
        rest = end;
    }
    flush(&mut markdown, &mut out);
    out
}

/// The byte ranges of `text`'s fenced code blocks (from the fence's line to the end of its closing one, or the
/// text's end).
fn fences(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut open: Option<(usize, char, usize)> = None;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        let run = |mark: char| t.chars().take_while(|c| *c == mark).count();
        match open {
            Some((start, mark, len)) => {
                if run(mark) >= len && t[run(mark)..].trim().is_empty() {
                    out.push((start, at + line.len()));
                    open = None;
                }
            }
            None => {
                for mark in ['`', '~'] {
                    if run(mark) >= 3 && line.len() - t.len() < 4 {
                        open = Some((at, mark, run(mark)));
                    }
                }
            }
        }
        at += line.len();
    }
    if let Some((start, _, _)) = open {
        out.push((start, text.len()));
    }
    out
}

/// `text` with every `<` in its code (fenced blocks and `code` spans) a control character instead, the same length, so
/// tags are found only outside code, at the same places.
pub(crate) fn mask_code(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    let fenced = fences(text);
    for (a, b) in &fenced {
        for byte in &mut bytes[*a..*b] {
            if *byte == b'<' {
                *byte = 1;
            }
        }
    }
    // `code` spans: a run of backticks to the next run as long, on lines outside fenced code (the fences in order, as
    // the lines are: each line was checked against every fence, 2026-12-10)
    let mut at = 0;
    let mut fence = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        while fenced.get(fence).is_some_and(|(_, b)| *b <= start) {
            fence += 1;
        }
        if fenced.get(fence).is_some_and(|(a, b)| (*a..*b).contains(&start)) {
            continue;
        }
        let b = line.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] != b'`' {
                i += 1;
                continue;
            }
            let run = b[i..].iter().take_while(|c| **c == b'`').count();
            let mut j = i + run;
            let mut closed = None;
            while j < b.len() {
                if b[j] == b'`' {
                    let r = b[j..].iter().take_while(|c| **c == b'`').count();
                    if r == run {
                        closed = Some(j);
                        break;
                    }
                    j += r;
                } else {
                    j += 1;
                }
            }
            match closed {
                Some(end) => {
                    for k in i + run..end {
                        if bytes[start + k] == b'<' {
                            bytes[start + k] = 1;
                        }
                    }
                    i = end + run;
                }
                None => i += run,
            }
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.to_string())
}

/// Where `pat` is next in `text` from byte `from`.
fn find_from(text: &str, from: usize, pat: &str) -> Option<usize> {
    let found = text.get(from..)?.find(pat).map(|i| i + from);
    #[cfg(test)]
    SCANNED.with(|n| n.set(n.get() + found.map_or(text.len(), |at| at + pat.len()) - from));
    found
}

#[cfg(test)]
thread_local! {
    /// How many bytes `find_from` was given to look through on this thread, for tests that check reading is linear.
    static SCANNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A `<webui-tabs>`'s tabs: each `<webui-button slot="tabs">`'s text, and the `<webui-content slot="content">` after it.
fn tabs(inner: &str, masked: &str, depth: usize) -> Vec<(String, Vec<Block>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(b) = masked[at..].find("<webui-button").map(|i| i + at) {
        let Some(tag_end) = masked[b..].find('>').map(|i| i + b) else { break };
        let Some((name_end, after)) = closing(masked, "webui-button", b) else { break };
        at = after;
        // (A button whose opening tag has no `>` of its own isn't a tab: its name would run backwards, 2026-12-09)
        if name_end <= tag_end {
            continue;
        }
        let name = inner[tag_end + 1..name_end].trim().to_string();
        let mut content = Vec::new();
        // (Its content is looked for only up to the next tab's button: looked for to the end from each button, tabs
        // with no content scanned the rest of the text for each)
        let until = find_from(masked, at, "<webui-button").unwrap_or(masked.len());
        if let Some(c) = find_from(&masked[..until], at, "<webui-content")
            && let Some(c_tag_end) = masked[c..].find('>').map(|i| i + c)
            && let Some((c_end, c_after)) = closing(masked, "webui-content", c)
            && c_end > c_tag_end
        {
            content = parse_in(&inner[c_tag_end + 1..c_end], depth);
            at = c_after;
        }
        out.push((name, content));
    }
    out
}

/// Which of tabs named for systems (Windows, macOS, Linux, any case) is this computer's: its place, else the first.
pub fn os_tab<'a>(names: impl Iterator<Item = &'a str>) -> usize {
    let os = crate::pages::this_os();
    names
        .map(|name| name.trim().to_lowercase())
        .position(|name| match os {
            "macos" => name == "macos" || name == "mac" || name == "osx",
            other => name == other,
        })
        .unwrap_or(0)
}

/// Where Web UI's shared documents are read from, and what to wake when one has been.
#[derive(Default)]
struct Loader {
    app: Option<AppCtx>,
    /// Each screen's wake, held no longer than its screen (a remote browser's goes when its screen closes).
    wakes: Vec<std::sync::Weak<dyn Fn() + Send + Sync>>,
    /// Documents by address: None while read, then what they hold or why they couldn't be.
    docs: HashMap<String, Option<Result<Vec<Block>, String>>>,
}

static LOADER: LazyLock<Mutex<Loader>> = LazyLock::new(Mutex::default);

impl Loader {
    /// The wakes of screens still shown, letting go of the rest.
    fn live_wakes(&mut self) -> Vec<Arc<dyn Fn() + Send + Sync>> {
        self.wakes.retain(|w| w.strong_count() > 0);
        self.wakes.iter().filter_map(std::sync::Weak::upgrade).collect()
    }
}

/// Lets Web UI's shared documents be read for `app`; `wake` draws again once one has been.
pub fn init(app: &AppCtx, wake: Arc<dyn Fn() + Send + Sync>) {
    if let Ok(mut loader) = LOADER.lock() {
        // (The desktop's context, never a remote browser's screen's, which goes when its screen does)
        if loader.app.is_none() || app.browser_key().is_none() {
            loader.app = Some(app.clone());
        }
        loader.wakes.retain(|w| w.strong_count() > 0);
        loader.wakes.push(Arc::downgrade(&wake));
    }
}

/// The document at `url`: None while it's read (asked for the first time it's wanted).
fn remote(url: &str) -> Option<Result<Vec<Block>, String>> {
    let app = {
        let mut loader = LOADER.lock().ok()?;
        if let Some(state) = loader.docs.get(url) {
            return state.clone();
        }
        loader.docs.insert(url.to_string(), None);
        loader.app.clone()?
    };
    let url = url.to_string();
    taskproxy::app::spawn(async move {
        let read = taskproxy::services::cdn_docs::cdn_doc(&app, &url).await.map(|text| parse(&text));
        let wakes = match LOADER.lock() {
            Ok(mut loader) => {
                loader.docs.insert(url, Some(read));
                loader.live_wakes()
            }
            Err(_) => return,
        };
        for wake in wakes {
            wake();
        }
    });
    None
}

thread_local! {
    /// Each file's tabs chosen, by the file and which tabs they are.
    static CHOSEN: RefCell<HashMap<(String, usize), usize>> = RefCell::new(HashMap::new());
    /// A link clicked while drawing.
    static CLICKED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Draws `blocks` as `ui` does, their markdown read as `reading` says (front matter only at their start).
pub fn read_ui(ui: &mut Ui, file: &str, blocks: &[Block], reading: Reading) -> Option<String> {
    let mut counter = 0;
    draw(ui, file, blocks, &mut counter, reading);
    CLICKED.with(|c| c.borrow_mut().take())
}

thread_local! {
    /// Texts read into blocks (`parse`), by their text, for what's drawn every frame from a text that changes (a
    /// file's preview, a page's segments).
    static BLOCKS: RefCell<HashMap<String, std::rc::Rc<Vec<Block>>>> = RefCell::new(HashMap::new());
}

/// `text` read into blocks once (`parse`), kept by its text.
pub fn parsed_blocks(text: &str) -> std::rc::Rc<Vec<Block>> {
    BLOCKS.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some(blocks) = kept.get(text) {
            return blocks.clone();
        }
        if kept.len() >= MOST_PARSED {
            kept.clear();
        }
        let blocks = std::rc::Rc::new(parse(text));
        kept.insert(text.to_string(), blocks.clone());
        blocks
    })
}

/// Markdown with Web UI's elements in it (`parse`), as a page's prose or a file holds it, drawn as `read_ui` draws
/// it, read once for its text: the app's own components (`<app-files>`), which only the app's screens draw, show
/// nothing. `file` names its tabs chosen. A link clicked in it.
pub fn prose_ui(ui: &mut Ui, file: &str, text: &str, reading: Reading) -> Option<String> {
    let blocks = parsed_blocks(text);
    let (link, ticked) = tasks_clickable(TASKS.get(), || read_ui(ui, file, &blocks, reading));
    if let Some(ticked) = ticked {
        let texts = markdown_of(&blocks, reading);
        if let Some(task) = ticked.number_in(texts.iter().map(|(text, _)| *text), |text| markdown_tasks(text, reading).len()) {
            TICKED.set(Some(Ticked { text: text.as_ptr() as usize, task }));
        }
    }
    link
}

/// Draws `blocks`, `file` naming them for the tabs chosen. A link clicked in them, for the caller to follow.
pub fn ui(ui: &mut Ui, file: &str, blocks: &[Block]) -> Option<String> {
    read_ui(ui, file, blocks, Reading::WEB)
}

/// Draws `blocks`, `counter` numbering their tabs.
fn draw(ui: &mut Ui, file: &str, blocks: &[Block], counter: &mut usize, reading: Reading) {
    let inner_reading = Reading { front_matter: false, ..reading };
    for (k, block) in blocks.iter().enumerate() {
        // (Front matter only at the very start)
        let reading = if k == 0 { reading } else { inner_reading };
        match block {
            Block::Markdown(text) => {
                if let Some(url) = ui.push_id(("markdown", k), |ui| markdown_read_ui(ui, text, reading)) {
                    CLICKED.with(|c| *c.borrow_mut() = Some(url));
                }
            }
            Block::Alert { variant, text } => {
                crate::widgets::alert(ui, text, variant, false);
            }
            Block::Quote { variant, text } => crate::widgets::quote(ui, text, variant),
            Block::Segment(inner) => {
                // (A webui-page-segment: the theme's segment look, see-through)
                ui.segment(12.0, |ui| draw(ui, file, inner, counter, inner_reading));
            }
            // (The app's own components are drawn only by the app's screens)
            Block::Data { .. } | Block::Help { .. } | Block::Component(_) => {}
            Block::Remote(url) => match remote(url) {
                // (Another's document: its boxes only show their state)
                Some(Ok(inner)) => tasks_clickable(false, || draw(ui, url, &inner, &mut 0, Reading::WEB)).0,
                Some(Err(err)) => {
                    crate::widgets::alert(ui, &err, "warning", false);
                }
                None => {
                    ui.weak("Reading…");
                }
            },
            Block::Tabs { theme, tabs, by_os } => {
                let which = *counter;
                *counter += 1;
                let key = (file.to_string(), which);
                let mut chosen = CHOSEN.with(|c| c.borrow().get(&key).copied()).unwrap_or_else(|| if *by_os { os_tab(tabs.iter().map(|(name, _)| name.as_str())) } else { 0 });
                let names: Vec<&str> = tabs.iter().map(|(name, _)| name.as_str()).collect();
                let _ = theme;
                if ui.push_id(("tabs", which), |ui| ui.tabs(&mut chosen, &names)).changed() {
                    CHOSEN.with(|c| c.borrow_mut().insert(key, chosen));
                }
                if let Some((_, inner)) = tabs.get(chosen) {
                    ui.push_id(("tab", which, chosen), |ui| draw(ui, file, inner, counter, inner_reading));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELP: &str = "## Help\n\n<webui-tabs theme=\"info\">\n    <webui-button slot=\"tabs\">First</webui-button>\n    <webui-content slot=\"content\" nodetach>\n        <webui-page-segment>\n        Some text.\n        1. **One**: a step.\n        </webui-page-segment>\n    </webui-content>\n    <webui-button slot=\"tabs\">Second</webui-button>\n    <webui-content slot=\"content\">\n        - A point.\n    </webui-content>\n</webui-tabs>\n\n<webui-alert variant=\"warning\">Careful.</webui-alert>\nAfter.";

    #[test]
    fn web_ui_elements_are_read_into_blocks_and_their_lines_out_of_their_indent() {
        let blocks = parse(HELP);
        assert_eq!(blocks[0], Block::Markdown(String::from("## Help")));
        let Block::Tabs { theme, tabs, .. } = &blocks[1] else { panic!("{:?}", blocks[1]) };
        assert_eq!(theme, "info");
        assert_eq!(tabs.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), vec!["First", "Second"]);
        assert_eq!(tabs[0].1, vec![Block::Segment(vec![Block::Markdown(String::from("Some text.\n1. **One**: a step."))])]);
        assert_eq!(tabs[1].1, vec![Block::Markdown(String::from("- A point."))]);
        assert_eq!(blocks[2], Block::Alert { variant: String::from("warning"), text: String::from("Careful.") });
        assert_eq!(blocks[3], Block::Markdown(String::from("After.")));
    }

    #[test]
    fn a_pages_title_and_web_uis_documents_are_read_too() {
        let blocks = parse("<webui-data data-page-title=\"About {APP_NAME}\" data-page-subtitle=\"\"></webui-data>\n\nText\n<webui-content src=\"https://cdn.myfi.ws/d/contact.md\"></webui-content>");
        assert_eq!(blocks[0], Block::Data { title: String::from("About Task Proxy"), subtitle: String::new() });
        assert_eq!(blocks[1], Block::Markdown(String::from("Text")));
        assert_eq!(blocks[2], Block::Remote(String::from("https://cdn.myfi.ws/d/contact.md")));
    }

    /// Lines indented with spaces of different widths in bytes (an ideographic space, U+3000, is three) are taken out
    /// of their indent without cutting inside a character: a page holding one panicked.
    #[test]
    fn a_wide_space_in_an_indent_is_never_cut_inside() {
        assert_eq!(dedent("  one\n\u{3000}two\n   three"), "one\ntwo\n three");
        assert_eq!(parse("<webui-alert>\n  Hi\n\u{3000}there\n</webui-alert>"), vec![Block::Alert { variant: String::from("info"), text: String::from("Hi\nthere") }]);
    }

    /// A task's box is clicked only inside `with_tasks`, said by its number in the whole text, those in Web UI's
    /// elements and in tabs not shown counted; and that task is ticked where it's written, nothing else changed.
    #[test]
    fn a_task_clicked_is_ticked_where_it_is_written_in_the_text() {
        const TEXT: &str = "- [ ] First\n\n<webui-tabs>\n<webui-button slot=\"tabs\">A</webui-button>\n<webui-content slot=\"content\">\n  - [ ] Shown\n</webui-content>\n<webui-button slot=\"tabs\">B</webui-button>\n<webui-content slot=\"content\">\n  - [x] Hidden\n</webui-content>\n</webui-tabs>\n\n`- [ ] code` :rocket:\n\n- [x] Last\n";
        for clickable in [true, false] {
            let mut harness = fabric_ui::Harness::new_state(
                move |ui, seen: &mut Vec<Ticked>| {
                    let mut draw = || prose_ui(ui, "tasks", TEXT, Reading::WEB);
                    if clickable {
                        seen.extend(with_tasks(draw).1);
                    } else {
                        draw();
                    }
                },
                Vec::new(),
            );
            harness.step();
            for name in ["First", "Shown", "Last"] {
                harness.click(fabric_ui::Role::CheckBox, name).step();
            }
            let tasks: Vec<usize> = harness.state().iter().map(|t| t.task).collect();
            assert_eq!(tasks, if clickable { vec![0, 1, 3] } else { vec![] });
        }
        assert_eq!(prose_tasks(TEXT, Reading::WEB), vec![false, false, true, true]);
        assert_eq!(toggle_prose_task(TEXT, 1, Reading::WEB), Some(TEXT.replace("[ ] Shown", "[x] Shown")));
        assert_eq!(toggle_prose_task(TEXT, 3, Reading::WEB), Some(TEXT.replace("[x] Last", "[ ] Last")));
        assert_eq!(toggle_prose_task(TEXT, 4, Reading::WEB), None);
    }

    #[test]
    fn headings_are_the_themes_and_ones_in_code_stay_code() {
        let mut harness = fabric_ui::Harness::new(|ui| {
            markdown_ui(ui, "## Title\nSome text.\n```\n## not a heading\n```");
        });
        harness.step();
        assert!(harness.query(fabric_ui::Role::Heading, "Title").is_some());
        assert!(harness.query(fabric_ui::Role::Heading, "not a heading").is_none());
    }

    /// Code is drawn as Web UI's `code`: on the theme's own code background unless it's inside something with a
    /// theme (a quote, a table), whose colour it takes. It was always on the info colour, which reads as selected text.
    #[test]
    fn code_takes_a_colour_only_inside_something_with_a_theme() {
        let mut harness = fabric_ui::Harness::new_state(
            |ui, seen: &mut Option<(bool, bool)>| {
                let style = web_style(ui, false);
                let info = crate::widgets::color(ui, "info");
                *seen = Some((style.quote_code.map(|c| c.0) == info, style.table_code.map(|c| c.0) == info));
            },
            None,
        );
        harness.step();
        assert_eq!(harness.state(), &Some((true, true)));
    }

    /// A page's text is selected with the mouse as a web page's is, from its heading across its paragraphs and list
    /// items, and copied with Ctrl+C, while its links still open with a click (Erik, 2026-12-05: all text outside of
    /// inputs can be selected).
    #[test]
    fn a_pages_text_is_selected_across_its_parts_and_copied_while_links_still_click() {
        use fabric_ui::{Key, Modifiers, Role, vec2};
        let text = "## Title\nFirst paragraph, see [the guide](https://example.com/guide).\n\n- One\n- Two";
        let mut harness = fabric_ui::Harness::new_state(
            move |ui, opened: &mut Option<String>| {
                if let Some(url) = markdown_ui(ui, text) {
                    *opened = Some(url);
                }
            },
            None,
        );
        harness.step();
        let title = harness.get(Role::Heading, "Title").rect;
        let all = harness.tree().iter().filter(|n| n.role == Role::Paragraph).map(|n| n.rect).fold(title, |a, r| a.union(&r));
        harness.drag_at(vec2(title.min.x + 0.5, title.center().y), vec2(all.max.x - 0.5, all.max.y - 2.0), 6);
        harness.shortcut(Modifiers::COMMAND, Key::C);
        let copied = harness.take_copied().expect("copied");
        assert!(copied.starts_with("Title\nFirst paragraph, see the guide."), "{copied:?}");
        assert!(copied.contains("One") && copied.ends_with("Two"), "{copied:?}");
        harness.click(Role::Link, "the guide");
        assert_eq!(harness.state().as_deref(), Some("https://example.com/guide"));
    }

    /// No heading has the theme's heading mark beside it, a page's own `##` included (2026-12-05: Erik asked for it
    /// gone; it showed beside the Variables help's "Variable Management"): the theme every area draws with, made from
    /// one that has a mark, has none, so no heading draws one.
    #[test]
    fn no_heading_has_the_themes_heading_mark() {
        assert!(crate::look::mark_of("graphite").is_some(), "a theme with a heading mark");
        let blocks = parse("## Own
Own text

### Third

<webui-page-segment>
## Inner
Inner text
</webui-page-segment>");
        let drawn_with = std::rc::Rc::new(std::cell::Cell::new(None));
        let seen = drawn_with.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            ui.ctx().theme = crate::look::theme_of("graphite", &serde_json::Value::Null);
            seen.set(Some(ui.theme().mark.is_none()));
            markdown_ui(ui, "## Elsewhere\nElsewhere text");
            self::ui(ui, "page.md", &blocks);
        });
        harness.step();
        for heading in ["Own", "Third", "Inner", "Elsewhere"] {
            harness.get(fabric_ui::Role::Heading, heading);
        }
        assert_eq!(drawn_with.get(), Some(true), "drawn with no heading mark");
    }

    /// Web UI's markdown in a page: each line a paragraph of its own (it makes a `<p>` of each), a quote's lines in a
    /// quote of their own beside its text, and a heading in a segment one of its level (Erik, 2026-12-06: lines ran
    /// together, quotes were slanted text, and headings were small and in the title's colour).
    #[test]
    fn lines_are_paragraphs_quotes_are_blocks_and_headings_keep_their_level() {
        use fabric_ui::Role;
        let text = "### Check Results\n\n**Linux**: fine\n**Windows**: failed\n> **Update**: `csharp-ls` failed\n> Rust: not found\n**MacOS**: TODO";
        let mut harness = fabric_ui::Harness::new(move |ui| {
            markdown_ui(ui, text);
        });
        harness.step();
        assert_eq!(harness.get(Role::Heading, "Check Results").level, Some(3));
        for line in ["Linux: fine", "Windows: failed", "Update: csharp-ls failed", "Rust: not found", "MacOS: TODO"] {
            harness.get(Role::Paragraph, line);
        }
        // (The innermost group each line is in: the quote's, for its lines)
        let group = |line: &str| {
            let node = harness.get(Role::Paragraph, line);
            std::iter::successors(node.parent, |id| harness.tree().get(*id).and_then(|n| n.parent)).find(|id| harness.tree().get(*id).is_some_and(|n| n.role == Role::Group))
        };
        let quote = group("Update: csharp-ls failed");
        assert!(quote.is_some() && group("Rust: not found") == quote, "the quote's lines are in it");
        assert!(group("Windows: failed") != quote && group("MacOS: TODO") != quote, "the lines round it aren't");
        let (quoted, after) = (harness.get(Role::Paragraph, "Rust: not found").rect, harness.get(Role::Paragraph, "MacOS: TODO").rect);
        assert!(quoted.min.x > after.min.x, "a quote's text is beside its bar");
    }

    /// GitHub's alerts are callouts in a page: `> [!WARNING]` is a warning with its title, never its marker
    /// (2026-12-07: the marker showed as text).
    #[test]
    fn a_quote_marked_as_an_alert_is_a_callout() {
        let mut harness = fabric_ui::Harness::new(move |ui| {
            prose_ui(ui, "callout", "> [!WARNING]\n> Pushing to main releases.", Reading::WEB);
        });
        harness.step();
        let tree = harness.tree().dump();
        assert!(tree.contains("Warning") && tree.contains("Pushing to main releases.") && !tree.contains("[!WARNING]"), "{tree}");
    }

    /// A markdown table is drawn as a table: its header's and rows' cells each text of their own, side by side in their
    /// columns, a row's cells on one line, rows one under another (Erik, 2026-12-06: tables showed as lines of pipes).
    #[test]
    fn a_table_is_drawn_in_rows_and_columns() {
        use fabric_ui::Role;
        let text = "| Part | Is |\n|---|---|\n| `{key}` | The issue's key |\n| `{summary}` | Its summary, [linked](https://example.com) |";
        let mut harness = fabric_ui::Harness::new_state(
            move |ui, opened: &mut Option<String>| {
                if let Some(url) = markdown_ui(ui, text) {
                    *opened = Some(url);
                }
            },
            None,
        );
        harness.step();
        let cell = |t: &str| harness.get(Role::Paragraph, t).rect;
        let (part, is, key, summary) = (cell("Part"), cell("Is"), cell("{key}"), cell("{summary}"));
        assert!((part.min.y - is.min.y).abs() < 0.01 && is.min.x > part.max.x, "a row's cells side by side");
        assert!(key.min.y > part.max.y && summary.min.y > key.max.y, "rows one under another");
        assert!((key.min.x - part.min.x).abs() < 0.01 && (cell("The issue's key").min.x - is.min.x).abs() < 0.01, "cells in their columns");
        assert!(harness.query(Role::Paragraph, "Part | Is").is_none(), "no row is a line of pipes");
        harness.click(Role::Link, "linked");
        assert_eq!(harness.state().as_deref(), Some("https://example.com"));
    }

    #[test]
    fn the_apps_components_quotes_and_help_are_read() {
        let blocks = parse("Before\n<app-add-project></app-add-project>\n<webui-quote theme=\"danger\">\nCareful\n</webui-quote>\n<webui-page-help heading=\"Help\">\nWords\n</webui-page-help>");
        assert_eq!(blocks[0], Block::Markdown(String::from("Before")));
        assert_eq!(blocks[1], Block::Component(String::from("app-add-project")));
        assert_eq!(blocks[2], Block::Quote { variant: String::from("danger"), text: String::from("Careful") });
        assert!(matches!(&blocks[3], Block::Help { heading, .. } if heading == "Help"));
    }

    #[test]
    fn tabs_show_what_their_chosen_one_has() {
        let blocks = parse(HELP);
        let mut harness = fabric_ui::Harness::new(move |ui| {
            self::ui(ui, "help.md", &blocks);
        });
        harness.step();
        assert_eq!(harness.get(fabric_ui::Role::Tab, "First").selected, Some(true));
        harness.click(fabric_ui::Role::Tab, "Second").step();
        assert_eq!(harness.get(fabric_ui::Role::Tab, "Second").selected, Some(true));
        assert_eq!(CHOSEN.with(|c| c.borrow().get(&(String::from("help.md"), 0)).copied()), Some(1));
    }

    /// Emoji shortcodes show as their emoji, as Web UI's markdown showed them, but never in code, and a name that
    /// isn't an emoji's stays as written.
    #[test]
    fn emoji_shortcodes_show_as_their_emoji_outside_code() {
        assert_eq!(with_emoji("Ship it :rocket: now"), "Ship it 🚀 now");
        assert_eq!(with_emoji("`:rocket:` and :rocket:"), "`:rocket:` and 🚀");
        assert_eq!(with_emoji("```md\n:rocket:\n```\n:rocket:"), "```md\n:rocket:\n```\n🚀");
        assert_eq!(with_emoji("at 10:30:45 and :not_an_emoji_name:"), "at 10:30:45 and :not_an_emoji_name:");
    }

    /// An opening tag missing its `>` is read as text, never as an element whose inside runs backwards: a page or
    /// preview holding one panicked and ended the app (2026-12-09).
    #[test]
    fn an_opening_tag_without_its_end_is_read_as_text() {
        let blocks = parse("Before\n<webui-alert\nHi\n</webui-alert>\nAfter\n<webui-quote>\nKept\n</webui-quote>");
        assert!(matches!(&blocks[0], Block::Markdown(m) if m.contains("Hi") && m.contains("After")), "{blocks:?}");
        assert_eq!(blocks[1], Block::Quote { variant: String::from("info"), text: String::from("Kept") });
    }

    /// The same in tabs: a tab's button or content missing its `>` is skipped, never read backwards (2026-12-09).
    #[test]
    fn a_tab_whose_tag_has_no_end_is_skipped() {
        let blocks = parse("<webui-tabs>\n<webui-button slot=\"tabs\"\nOne</webui-button>\n<webui-button slot=\"tabs\">Two</webui-button>\n<webui-content slot=\"content\"\nSecond</webui-content>\n</webui-tabs>");
        let Block::Tabs { tabs, .. } = &blocks[0] else { panic!("{blocks:?}") };
        assert_eq!(tabs.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["Two"]);
        assert!(tabs[0].1.is_empty(), "{:?}", tabs[0].1);
    }

    /// An element written as an example, in a `code` span or a code block, is shown, not read: the page guide's
    /// `<webui-tabs>` in a code span made its whole tab set one block (2026-12-07).
    #[test]
    fn elements_in_code_spans_and_blocks_are_examples_not_elements() {
        let text = "<webui-tabs>\n<webui-button slot=\"tabs\">One</webui-button>\n<webui-content slot=\"content\">\nUse `<webui-tabs>` and `<webui-alert>`.\n\n```html\n</webui-content>\n```\n</webui-content>\n<webui-button slot=\"tabs\">Two</webui-button>\n<webui-content slot=\"content\">\nSecond.\n</webui-content>\n</webui-tabs>";
        let blocks = parse(text);
        let Block::Tabs { tabs, .. } = &blocks[0] else { panic!("{blocks:?}") };
        assert_eq!(tabs.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["One", "Two"]);
        assert!(matches!(&tabs[0].1[..], [Block::Markdown(m)] if m.contains("`<webui-tabs>`") && m.contains("</webui-content>")), "{:?}", tabs[0].1);
    }

    /// Elements nested thousands deep in a project's page are read only so deep, the rest as markdown: each was read
    /// inside the last until the thread ran out of stack, which ended the app.
    #[test]
    fn elements_nested_without_end_are_read_only_so_deep() {
        let depth = 20_000;
        let text = format!("{}deepest{}", "<webui-page-segment>\n".repeat(depth), "\n</webui-page-segment>".repeat(depth));
        let mut blocks = parse(&text);
        let mut levels = 0;
        while let [Block::Segment(inner)] = &blocks[..] {
            levels += 1;
            blocks = inner.clone();
        }
        assert_eq!(levels, MOST_DEPTH);
        assert!(matches!(&blocks[..], [Block::Markdown(rest)] if rest.contains("deepest")), "{blocks:?}");
    }

    /// A screen's wake is held no longer than its screen: a remote browser's screen goes, and its wake with it.
    #[test]
    fn the_loader_holds_no_screens_wake_after_its_screen() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        init(&app, wake.clone());
        assert_eq!(Arc::strong_count(&wake), 1, "only the screen's own");
        let held = LOADER.lock().unwrap().wakes.iter().filter(|w| w.upgrade().is_some_and(|w| Arc::ptr_eq(&w, &wake))).count();
        assert_eq!(held, 1, "still woken while its screen lives");
    }

    /// A page of thousands of elements is read looking through its text a few times, not once for each element: each
    /// element read looked for every other kind from there to the end, and a long page held the window for minutes
    /// (2026-12-10).
    #[test]
    fn a_page_of_many_elements_is_read_in_a_few_passes() {
        let count = 2000;
        let text = format!("{}<webui-tabs>{}</webui-tabs>", "<webui-alert>Careful.</webui-alert>\n".repeat(count), "<webui-button slot=\"tabs\">Tab</webui-button>\n".repeat(count));
        let before = SCANNED.with(|n| n.get());
        let blocks = parse(&text);
        let scanned = SCANNED.with(|n| n.get()) - before;
        assert_eq!(blocks.len(), count + 1);
        assert!(matches!(&blocks[count], Block::Tabs { tabs, .. } if tabs.len() == count));
        assert!(scanned <= text.len() * (ELEMENTS.len() + 2), "looked through {scanned} bytes of {}", text.len());
    }

    /// A long text being written isn't read again for every piece that comes, none of its versions is kept, and all of
    /// it shows once no more comes.
    #[test]
    fn a_long_text_being_written_is_read_a_few_times_not_for_each_piece() {
        let text = std::rc::Rc::new(RefCell::new("Words of a reply.\n\n".repeat(400)));
        let drawn = text.clone();
        let mut h = fabric_ui::Harness::new(move |ui| {
            markdown_growing_ui(ui, "reply", &drawn.borrow(), Reading::WEB);
        });
        h.step();
        let (read, kept, started) = (MARKDOWN_READ.with(|n| n.get()), PARSED.with(|p| p.borrow().len()), std::time::Instant::now());
        for n in 0..100 {
            text.borrow_mut().push_str(&format!("Piece {n}.\n\n"));
            h.step();
        }
        // (However long the frames took)
        let most = started.elapsed().as_millis() as usize / 100 + 1;
        let again = MARKDOWN_READ.with(|n| n.get()) - read;
        assert!(again <= most && again < 100, "{again} of at most {most}");
        assert_eq!(PARSED.with(|p| p.borrow().len()), kept);
        std::thread::sleep(READ_AGAIN);
        h.step();
        assert!(h.tree().dump().contains("Piece 99."));
    }
}
