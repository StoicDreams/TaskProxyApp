//! The app's own markdown files with Web UI's elements in them (`d/`, its help), read into blocks and drawn
//! natively: markdown as rich text, `<webui-tabs>` as tabs (each `<webui-button slot="tabs">` the name of the
//! `<webui-content slot="content">` after it), `<webui-alert>` as an alert, and `<webui-page-segment>` as a
//! segment, `<webui-data>` as the page's title and subtitle, and `<webui-content src>` as Web UI's shared document at
//! that address (read from cdn.myfi.ws, kept by the services). Lines inside are taken out of the indent the HTML gave
//! them, so markdown reads them as it would at the file's top level. Anything else between tags is read as markdown.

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
    /// One of the app's own components (`app-add-project`), drawn by the screen showing the file.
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
    let out: Vec<&str> = lines.iter().map(|l| if l.len() >= indent { &l[indent..] } else { l.trim_start() }).collect();
    out.join("\n").trim_matches('\n').to_string()
}

/// Where the element `name` that opens at `from` (its `<`) closes: the end of its closing tag, counting the same
/// elements inside it.
fn closing(text: &str, name: &str, from: usize) -> Option<(usize, usize)> {
    let (open, close) = (format!("<{name}"), format!("</{name}>"));
    let mut depth = 0usize;
    let mut at = from;
    loop {
        let next_open = text[at..].find(&open).map(|i| i + at);
        let next_close = text[at..].find(&close).map(|i| i + at)?;
        match next_open {
            Some(o) if o < next_close => {
                depth += 1;
                at = o + open.len();
            }
            _ => {
                depth -= 1;
                if depth == 0 {
                    return Some((next_close, next_close + close.len()));
                }
                at = next_close + close.len();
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

/// Markdown drawn as the app's pages draw it, as Web UI's markdown is: each line a paragraph of its own, paragraphs
/// `PARAGRAPH_GAP` apart, headings by level with room above them, code blocks highlighted with Copy, lists with their
/// markers beside their items, quotes beside a bar of their theme's colour, tables with a header row in the info
/// colour, and inline code on Web UI's code colours. Text is the theme's text colour, headings and links too (links
/// underlined): Erik's rule (2026-12-06) is black or white text, never a decorative colour. HTML comments and tags
/// show only their text. Drawn by Fabric UI's `markdown_view`, the one markdown renderer. A link clicked in it.
pub fn markdown_ui(ui: &mut Ui, text: &str) -> Option<String> {
    markdown_read_ui(ui, text, Reading::WEB)
}

/// Markdown read as `reading` says, drawn as `markdown_ui` draws it. A link clicked in it.
pub fn markdown_read_ui(ui: &mut Ui, text: &str, reading: Reading) -> Option<String> {
    let blocks = parsed(text, reading);
    let style = web_style(ui, reading.front_matter);
    ui.markdown_view(&blocks, &style, &mut CodeBlocks)
}

/// How many texts' markdown is kept read, before all are let go.
const MOST_PARSED: usize = 2048;

/// Markdown read, kept by a hash of how it was read and its text, with the text to be sure.
type Parsed = HashMap<u64, (String, std::rc::Rc<Vec<fabric_ui::widgets::MarkdownBlock>>)>;

thread_local! {
    /// Markdown read, by its text: drawn every frame, it's read once (2026-12-06: a long page's segments were read
    /// again each frame).
    static PARSED: RefCell<Parsed> = RefCell::new(HashMap::new());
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
        if kept.len() >= MOST_PARSED {
            kept.clear();
        }
        let links = match reading.base {
            Some(base) => fabric_ui::widgets::MarkdownLinks { base: Some(base), schemes: &FILE_SCHEMES },
            None => fabric_ui::widgets::MarkdownLinks::default(),
        };
        let line_breaks = if reading.joined { fabric_ui::widgets::LineBreaks::Joined } else { fabric_ui::widgets::LineBreaks::Paragraphs };
        let options = fabric_ui::widgets::MarkdownOptions { links, line_breaks, front_matter: reading.front_matter };
        let blocks = std::rc::Rc::new(fabric_ui::widgets::markdown_blocks(&with_emoji(text), &options));
        #[cfg(test)]
        MARKDOWN_READ.with(|n| n.set(n.get() + 1));
        kept.insert(key, (text.to_string(), blocks.clone()));
        blocks
    })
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
    let language = language.to_lowercase();
    if crate::code_block::bar(ui, title, &language, "Copy code", |_| {}) {
        ui.copy_text(code);
    }
    let path = crate::code_block::block_path(&language);
    HIGHLIGHTS.with(|h| {
        let mut h = h.borrow_mut();
        let h = h.get_or_insert_with(|| crate::code_block::Highlights::new(Arc::new(wake_all)));
        crate::code_block::lines(ui, code, h.tokens(&path, code), false);
    });
}

thread_local! {
    /// Code blocks' highlighting in markdown, done off the window's thread.
    static HIGHLIGHTS: RefCell<Option<crate::code_block::Highlights>> = const { RefCell::new(None) };
}

/// Wakes every window that asked to be (`init`): something they draw is ready.
fn wake_all() {
    let wakes = LOADER.lock().map(|loader| loader.wakes.clone()).unwrap_or_default();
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

/// Reads a file into blocks.
pub fn parse(text: &str) -> Vec<Block> {
    // (Tags are found in `text` with its code's `<` hidden, so an element written as an example, in a code block or a
    // `code` span, is shown, never read: 2026-12-07, the page guide's `<webui-tabs>` in a code span broke its tabs)
    let masked = mask_code(text);
    let fenced: Vec<(usize, usize)> = Vec::new();
    let mut out = Vec::new();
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
        let next = ELEMENTS
            .iter()
            .filter_map(|name| find_outside(&masked, rest, &format!("<{name}"), &fenced).map(|i| (i, name.to_string())))
            .chain(find_outside(&masked, rest, "<app-", &fenced).map(|at| {
                let name: String = text[at + 1..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
                (at, name)
            }))
            .min_by_key(|(i, _)| *i);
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
        let inner = &text[tag_end + 1..inner_end];
        flush(&mut markdown, &mut out);
        let app_name = |t: String| t.replace("{APP_NAME}", "Task Proxy");
        out.push(match name {
            "webui-data" => Block::Data {
                title: app_name(attr(tag, "data-page-title").unwrap_or_default()),
                subtitle: app_name(attr(tag, "data-page-subtitle").unwrap_or_default()),
            },
            "webui-quote" => Block::Quote { variant: attr(tag, "theme").unwrap_or_else(|| String::from("info")), text: dedent(inner) },
            "webui-page-help" => Block::Help { heading: attr(tag, "heading").unwrap_or_default(), blocks: parse(inner) },
            app if app.starts_with("app-") => Block::Component(app.to_string()),
            "webui-content" => match attr(tag, "src") {
                Some(src) => Block::Remote(src),
                None => Block::Segment(parse(inner)),
            },
            // (`data-subscribe="app-os-tab:setTab"`: opened on the tab named for this computer's system)
            "webui-tabs" => Block::Tabs { theme: attr(tag, "theme").unwrap_or_default(), tabs: tabs(inner, &masked[tag_end + 1..inner_end]), by_os: attr(tag, "data-subscribe").is_some_and(|s| s.contains("app-os-tab")) },
            "webui-alert" => Block::Alert { variant: attr(tag, "variant").or_else(|| attr(tag, "theme")).unwrap_or_else(|| String::from("info")), text: dedent(inner) },
            _ => Block::Segment(parse(inner)),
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
fn mask_code(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    let fenced = fences(text);
    for (a, b) in &fenced {
        for byte in &mut bytes[*a..*b] {
            if *byte == b'<' {
                *byte = 1;
            }
        }
    }
    // `code` spans: a run of backticks to the next run as long, on lines outside fenced code
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        if fenced.iter().any(|(a, b)| (*a..*b).contains(&start)) {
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

/// Where `pat` is next in `text` from byte `from`, outside the `fenced` ranges.
fn find_outside(text: &str, from: usize, pat: &str, fenced: &[(usize, usize)]) -> Option<usize> {
    let mut at = from;
    loop {
        let found = text[at..].find(pat)? + at;
        match fenced.iter().find(|(a, b)| (*a..*b).contains(&found)) {
            Some((_, end)) => at = *end,
            None => return Some(found),
        }
    }
}

/// A `<webui-tabs>`'s tabs: each `<webui-button slot="tabs">`'s text, and the `<webui-content slot="content">` after it.
fn tabs(inner: &str, masked: &str) -> Vec<(String, Vec<Block>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(b) = masked[at..].find("<webui-button").map(|i| i + at) {
        let Some(tag_end) = masked[b..].find('>').map(|i| i + b) else { break };
        let Some((name_end, after)) = closing(masked, "webui-button", b) else { break };
        let name = inner[tag_end + 1..name_end].trim().to_string();
        let mut content = Vec::new();
        at = after;
        if let Some(c) = masked[at..].find("<webui-content").map(|i| i + at)
            && masked[at..c].find("<webui-button").is_none()
            && let Some(c_tag_end) = masked[c..].find('>').map(|i| i + c)
            && let Some((c_end, c_after)) = closing(masked, "webui-content", c)
        {
            content = parse(&inner[c_tag_end + 1..c_end]);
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
    wakes: Vec<Arc<dyn Fn() + Send + Sync>>,
    /// Documents by address: None while read, then what they hold or why they couldn't be.
    docs: HashMap<String, Option<Result<Vec<Block>, String>>>,
}

static LOADER: LazyLock<Mutex<Loader>> = LazyLock::new(Mutex::default);

/// Lets Web UI's shared documents be read for `app`; `wake` draws again once one has been.
pub fn init(app: &AppCtx, wake: Arc<dyn Fn() + Send + Sync>) {
    if let Ok(mut loader) = LOADER.lock() {
        // (The desktop's context, never a remote browser's screen's, which goes when its screen does)
        if loader.app.is_none() || app.browser_key().is_none() {
            loader.app = Some(app.clone());
        }
        loader.wakes.push(wake);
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
                loader.wakes.clone()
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
    /// Files read, by their path in the app's files.
    static READ: RefCell<HashMap<String, Vec<Block>>> = RefCell::new(HashMap::new());
    /// A link clicked while drawing.
    static CLICKED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Draws `blocks` as `ui` does, the app's components in them drawn by `component` (given each one's name).
pub fn ui_with(ui: &mut Ui, file: &str, blocks: &[Block], component: &mut dyn FnMut(&mut Ui, &str)) -> Option<String> {
    read_ui(ui, file, blocks, Reading::WEB, component)
}

/// Draws `blocks` as `ui_with` does, their markdown read as `reading` says (front matter only at their start).
pub fn read_ui(ui: &mut Ui, file: &str, blocks: &[Block], reading: Reading, component: &mut dyn FnMut(&mut Ui, &str)) -> Option<String> {
    let mut counter = 0;
    draw(ui, file, blocks, &mut counter, component, reading);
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
    read_ui(ui, file, &blocks, reading, &mut |_, _| {})
}

/// Draws `blocks`, `file` naming them for the tabs chosen. A link clicked in them, for the caller to follow.
pub fn ui(ui: &mut Ui, file: &str, blocks: &[Block]) -> Option<String> {
    ui_with(ui, file, blocks, &mut |_, _| {})
}

/// Draws `blocks`, `counter` numbering their tabs.
fn draw(ui: &mut Ui, file: &str, blocks: &[Block], counter: &mut usize, component: &mut dyn FnMut(&mut Ui, &str), reading: Reading) {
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
                ui.segment(12.0, |ui| draw(ui, file, inner, counter, component, inner_reading));
            }
            Block::Data { .. } | Block::Help { .. } => {}
            Block::Component(name) => component(ui, name),
            // (The app's own file, for an address in it)
            Block::Remote(url) if !url.starts_with("https://") => {
                let inner = app_file(url);
                draw(ui, url, &inner, &mut 0, component, Reading::WEB);
            }
            Block::Remote(url) => match remote(url) {
                Some(Ok(inner)) => draw(ui, url, &inner, &mut 0, component, Reading::WEB),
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
                    draw(ui, file, inner, counter, component, inner_reading);
                }
            }
        }
    }
}

/// One of the app's own files (`d/...`), read into blocks once.
pub fn app_file(path: &str) -> Vec<Block> {
    READ.with(|read| {
        read.borrow_mut()
            .entry(path.to_string())
            .or_insert_with(|| {
                crate::assets::page(path)
                    .map(|bytes| parse(&String::from_utf8_lossy(bytes)))
                    .unwrap_or_default()
            })
            .clone()
    })
}

/// A page of the app (`d/{route}.md`) drawn natively: one with only Web UI's elements in it, not the app's own
/// components (which pages with screens on them have). Its title and subtitle, when it is.
pub fn app_page(route: &str) -> Option<(String, String)> {
    let path = format!("d/{}.md", route.trim_start_matches('/'));
    let bytes = crate::assets::page(&path)?;
    if String::from_utf8_lossy(bytes).contains("<app-") {
        return None;
    }
    let blocks = app_file(&path);
    Some(
        blocks
            .iter()
            .find_map(|b| match b {
                Block::Data { title, subtitle } => Some((title.clone(), subtitle.clone())),
                _ => None,
            })
            .unwrap_or_default(),
    )
}

/// Draws one of the app's help files (`d/help/...`), read from the files built into the app.
pub fn help(ui: &mut Ui, path: &str) {
    // (`{key:files.find}` in help says that action's keys as they're bound now)
    let blocks = help_file(path, &ui.ctx().keymap);
    ui.push_id(path, |ui| self::ui(ui, path, &blocks));
}

thread_local! {
    /// Help files read, by path and the keymap they were filled from.
    static HELP_READ: RefCell<HashMap<(String, u64), Vec<Block>>> = RefCell::new(HashMap::new());
}

/// Help file `path` read, its `{key:...}` filled from `keymap` (`keys::fill_keys`), read again only when the keymap
/// changes.
fn help_file(path: &str, keymap: &fabric_ui::Keymap) -> Vec<Block> {
    HELP_READ.with(|read| {
        read.borrow_mut()
            .entry((path.to_string(), keymap.applied))
            .or_insert_with(|| crate::assets::page(path).map(|bytes| parse(&crate::keys::fill_keys(&String::from_utf8_lossy(bytes), keymap))).unwrap_or_default())
            .clone()
    })
}

/// Draws one of the app's pages (`app_page`), returning a link clicked in it.
pub fn page_ui(ui: &mut Ui, route: &str) -> Option<String> {
    let path = format!("d/{}.md", route.trim_start_matches('/'));
    let blocks = app_file(&path);
    ui.push_id(&path, |ui| self::ui(ui, &path, &blocks))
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
        // Pages with the app's screens in them stay the page's
        assert!(app_page("about").is_some_and(|(title, _)| title == "About Task Proxy"));
        assert!(app_page("first_run").is_none());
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
    /// gone; it showed beside the Variables help's "Variable Management"): each starts where its text does.
    #[test]
    fn no_heading_has_the_themes_heading_mark() {
        crate::look::use_mark(crate::look::mark_of("graphite"));
        let blocks = parse("## Own
Own text

### Third

<webui-page-segment>
## Inner
Inner text
</webui-page-segment>");
        let mut harness = fabric_ui::Harness::new(move |ui| {
            ui.ctx().theme = crate::look::theme_of("graphite", &serde_json::Value::Null);
            markdown_ui(ui, "## Elsewhere\nElsewhere text");
            self::ui(ui, "page.md", &blocks);
        });
        harness.step();
        for (heading, text) in [("Own", "Own text"), ("Third", "Own text"), ("Inner", "Inner text"), ("Elsewhere", "Elsewhere text")] {
            let (h, p) = (harness.get(fabric_ui::Role::Heading, heading).rect, harness.get(fabric_ui::Role::Paragraph, text).rect);
            assert!((h.min.x - p.min.x).abs() < 0.01, "{heading} has no mark: it starts where its text does");
        }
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
    fn the_app_s_help_files_are_read() {
        let blocks = parse(include_str!("../d/help/variable_management.md"));
        let names: Vec<&str> = blocks
            .iter()
            .find_map(|b| match b {
                Block::Tabs { tabs, .. } => Some(tabs.iter().map(|(name, _)| name.as_str()).collect()),
                _ => None,
            })
            .unwrap_or_default();
        assert_eq!(names, ["Variable Scopes", "Environments", "Sync", "Using Variables"], "{blocks:?}");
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

    /// The page guide's Markdown tab shows what it teaches as Task Proxy draws it: an emoji by name, a task's box, a
    /// titled code block's title (2026-12-07: shown as `MD:A`, the title cut to its first word), and no Web UI element
    /// Task Proxy doesn't draw.
    #[test]
    fn the_page_guide_shows_what_it_teaches() {
        let guide = include_str!("../d/help/page_guide.md");
        assert!(!guide.contains("webui-input-text") && !guide.contains("webui-components"), "elements Task Proxy doesn't draw");
        let mut h = fabric_ui::Harness::new(|ui| help(ui, "d/help/page_guide.md"));
        h.set_size(fabric_ui::vec2(900.0, 6000.0)).step();
        h.click(fabric_ui::Role::Tab, "Markdown").steps(3);
        let labels: Vec<String> = h.tree().dump().lines().map(String::from).collect();
        assert!(labels.iter().any(|l| l.contains('🚀')), "an emoji by name");
        assert!(labels.iter().any(|l| l.contains("CheckBox")), "a task's box: {}", h.tree().dump());
        let blocks = parse(guide);
        let titled = fabric_ui::widgets::fence_info("md:Quotes and lines");
        assert_eq!(titled.1, "Quotes and lines");
        assert!(!blocks.is_empty());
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
}
