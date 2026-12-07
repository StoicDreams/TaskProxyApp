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
    Tabs { theme: String, tabs: Vec<(String, Vec<Block>)> },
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

/// Markdown drawn as the app's pages draw it, as Web UI's markdown is: each line a paragraph of its own, paragraphs
/// `PARAGRAPH_GAP` apart, quotes beside a bar of their theme's colour, tables with a header row in the info colour,
/// and inline code on Web UI's code colours. Text is the theme's text colour, headings and links too (links
/// underlined): Erik's rule (2026-12-06) is black or white text, never a decorative colour. A link clicked in it.
pub fn markdown_ui(ui: &mut Ui, text: &str) -> Option<String> {
    let mut clicked = None;
    let blocks = parsed(text);
    markdown_blocks_ui(ui, &blocks, None, &mut clicked);
    clicked
}

/// How many texts' markdown is kept read, before all are let go.
const MOST_PARSED: usize = 2048;

thread_local! {
    /// Markdown read, by its text: drawn every frame, it's read once (2026-12-06: a long page's segments were read
    /// again each frame).
    static PARSED: RefCell<HashMap<String, std::rc::Rc<Vec<fabric_ui::widgets::MarkdownBlock>>>> = RefCell::new(HashMap::new());
}

/// `text`'s markdown blocks, read once for it.
fn parsed(text: &str) -> std::rc::Rc<Vec<fabric_ui::widgets::MarkdownBlock>> {
    PARSED.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some(blocks) = kept.get(text) {
            return blocks.clone();
        }
        if kept.len() >= MOST_PARSED {
            kept.clear();
        }
        let blocks = std::rc::Rc::new(fabric_ui::widgets::markdown_blocks(text, &options()));
        #[cfg(test)]
        MARKDOWN_READ.with(|n| n.set(n.get() + 1));
        kept.insert(text.to_string(), blocks.clone());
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

/// How Web UI's markdown is read: each line is a paragraph (it makes a `<p>` of each line).
fn options() -> fabric_ui::widgets::MarkdownOptions<'static> {
    fabric_ui::widgets::MarkdownOptions { line_breaks: fabric_ui::widgets::LineBreaks::Paragraphs, ..Default::default() }
}

/// Draws `blocks`, `quote` the theme of the quote they're in.
fn markdown_blocks_ui(ui: &mut Ui, blocks: &[fabric_ui::widgets::MarkdownBlock], quote: Option<&str>, clicked: &mut Option<String>) {
    use fabric_ui::widgets::MarkdownBlock;
    let gap = (ui.theme().text_size * PARAGRAPH_GAP - ui.theme().item_spacing.y).max(0.0);
    for (k, block) in blocks.iter().enumerate() {
        if k > 0 {
            ui.add_space(gap);
        }
        let rich = match block {
            MarkdownBlock::Heading { level, text } => segment_heading(ui, text, *level),
            // (Code in a quote is on the quote's colour, as Web UI's `[theme] code` is, and elsewhere on the subtle code
            // background)
            MarkdownBlock::Text(text) => web_text(ui, text, quote),
            MarkdownBlock::Quote(inner) => {
                quote_ui(ui, QUOTE_THEME, |ui| markdown_blocks_ui(ui, inner, Some(QUOTE_THEME), clicked));
                continue;
            }
            MarkdownBlock::Table { header, align, rows } => {
                // (A table is `theme="info"`, so its code is on that colour, or on its quote's)
                table_ui(ui, header, align, rows, quote.unwrap_or("info"), clicked);
                continue;
            }
        };
        if let Some(url) = ui.rich_label(&rich).clicked_link {
            *clicked = Some(url);
        }
    }
}

/// A heading as Web UI draws one in a segment: bold, its level's size, in the theme's heading font (and capitals) to
/// h4 as `--font-family-display` is, and in the text's colour (`color: inherit`).
fn segment_heading(ui: &Ui, text: &fabric_ui::RichText, level: u32) -> fabric_ui::RichText {
    let theme = ui.theme();
    let size = theme.text_size * HEADING_EMS[(level.clamp(1, 6) - 1) as usize];
    let display = level <= 4;
    let mut rich = text.clone();
    for span in &mut rich.spans {
        span.size = Some(span.size.unwrap_or(size));
        span.weight = Some(span.weight.unwrap_or(700));
        if display && !span.code {
            span.font = span.font.or(theme.heading_font);
            if theme.heading_caps {
                span.text = span.text.to_uppercase();
            }
        }
        span.color = Some(span.color.unwrap_or(theme.text));
        span.underline |= span.link.is_some();
    }
    rich
}

/// `text` with its links in the text's colour, underlined, and its code as Web UI's `code`: inside an element with a
/// `theme`, on that colour in the colour drawn on it (`[theme] code`); otherwise on the theme's subtle code background
/// in the text's colour (2026-12-06: it was always on the info colour, which reads as selected text).
fn web_text(ui: &Ui, text: &fabric_ui::RichText, theme: Option<&str>) -> fabric_ui::RichText {
    let (bg, ink) = theme.map(|t| (crate::widgets::color(ui, t), crate::widgets::offset(ui, t))).unwrap_or((None, None));
    let color = ui.theme().text;
    let mut rich = text.clone();
    for span in rich.spans.iter_mut() {
        if span.code {
            span.background = span.background.or(bg);
            span.color = span.color.or(ink);
        } else if span.link.is_some() {
            span.color = span.color.or(Some(color));
            span.underline = true;
        }
    }
    rich
}

/// A table as Web UI draws markdown's (`<table theme="info">`): its header row in the info colour, its text the colour
/// drawn on that and bold, every row `var(--padding) calc(1.5 * var(--padding))` inside its cells with a line under
/// it, every other row faintly shaded, and each column as wide as its widest cell (narrowed in proportion, its text
/// wrapping, when the table is wider than the space), its cells aligned as the line under the header says.
fn table_ui(ui: &mut Ui, header: &[fabric_ui::RichText], align: &[fabric_ui::widgets::ColumnAlign], rows: &[Vec<fabric_ui::RichText>], code: &str, clicked: &mut Option<String>) {
    use fabric_ui::widgets::ColumnAlign;
    let theme = ui.theme().clone();
    let (pad_x, pad_y) = (theme.text_size * 0.75, theme.text_size * 0.5);
    let cols = header.len().max(1);
    let spacing = theme.item_spacing.x;
    let natural: Vec<f32> = (0..cols)
        .map(|c| {
            std::iter::once(header).chain(rows.iter().map(Vec::as_slice)).filter_map(|row| row.get(c)).map(|cell| cell_width(ui, cell)).fold(0.0, f32::max)
        })
        .collect();
    let room = (ui.available_width() - spacing * (cols - 1) as f32 - pad_x * 2.0 * cols as f32).max(cols as f32 * 24.0);
    let total: f32 = natural.iter().sum();
    let scale = if total > room { room / total } else { 1.0 };
    let widths: Vec<f32> = natural.iter().map(|w| (w * scale).max(24.0) + pad_x * 2.0).collect();
    let table_w: f32 = widths.iter().sum::<f32>() + spacing * (cols - 1) as f32;
    let (head_bg, head_ink) = (crate::widgets::color(ui, "info").unwrap_or(theme.accent), crate::widgets::offset(ui, "info").unwrap_or(theme.strong_text));
    let line = theme.separator;
    let item_y = theme.item_spacing.y;
    for (r, row) in std::iter::once(header).chain(rows.iter().map(Vec::as_slice)).enumerate() {
        let bg = match r {
            0 => head_bg,
            r if r % 2 == 0 => theme.text.alpha(0.04),
            _ => fabric_ui::Color::TRANSPARENT,
        };
        let (_, rect) = ui.push_id(("row", r), |ui| {
            ui.vertical_sized(table_w, |ui| {
                ui.frame(bg, 0.0, |ui| {
                    ui.horizontal(|ui| {
                        for (c, width) in widths.iter().enumerate() {
                            ui.vertical_sized(*width, |ui| {
                                // (The column's whole width, whatever its cell holds)
                                ui.allocate(fabric_ui::vec2(*width, 0.0));
                                ui.add_space(pad_y - item_y);
                                let Some(cell) = row.get(c) else { return };
                                let mut rich = web_text(ui, cell, Some(code));
                                if r == 0 {
                                    for span in rich.spans.iter_mut().filter(|s| !s.code) {
                                        span.color = Some(head_ink);
                                        span.weight = Some(span.weight.unwrap_or(700));
                                    }
                                }
                                let inner = width - pad_x * 2.0;
                                let shown = cell_width(ui, cell);
                                let lead = match align.get(c).copied().unwrap_or_default() {
                                    ColumnAlign::Center => ((inner - shown) / 2.0).max(0.0),
                                    ColumnAlign::Right => (inner - shown).max(0.0),
                                    _ => 0.0,
                                };
                                ui.horizontal(|ui| {
                                    ui.add_space(pad_x + lead);
                                    ui.vertical_sized(inner - lead, |ui| {
                                        if let Some(url) = ui.rich_label(&rich).clicked_link {
                                            *clicked = Some(url);
                                        }
                                    });
                                });
                                ui.add_space(pad_y - item_y);
                            });
                        }
                    });
                })
            })
        });
        // (A line under each row)
        ui.paint_rect(fabric_ui::Rect::from_min_size(fabric_ui::vec2(rect.min.x, rect.max.y - 1.0), fabric_ui::vec2(rect.width(), 1.0)), line, 0.0);
        ui.add_space(-item_y);
    }
    ui.add_space(item_y);
}

/// About how wide `cell` is on one line: each span in its font (code in the code font), a little more for bold text
/// and code's boxes.
fn cell_width(ui: &mut Ui, cell: &fabric_ui::RichText) -> f32 {
    let (size, code) = (ui.theme().text_size, ui.theme().code_font);
    cell.spans.iter().map(|s| ui.layout_text_in(&s.text, if s.code { code } else { s.font.unwrap_or(fabric_ui::FontId::DEFAULT) }, s.size.unwrap_or(size), None).size.x + if s.code { size * 0.5 } else { 0.0 }).sum::<f32>() * 1.08
}

/// A quote as Web UI's `webui-quote` draws one: a bar of its `theme`'s colour (`calc(2 * var(--padding))` wide) down
/// its left, and what `f` draws beside it, `var(--padding)` inside.
fn quote_ui(ui: &mut Ui, theme: &str, f: impl FnOnce(&mut Ui)) {
    let bar = crate::widgets::color(ui, theme).unwrap_or(ui.theme().accent);
    let (bg, pad) = (ui.theme().text.alpha(0.06), ui.theme().text_size * 0.5);
    let bar_w = pad * 2.0;
    let (_, frame) = ui.frame(bg, pad, |ui| {
        ui.horizontal(|ui| {
            ui.add_space(bar_w);
            ui.vertical(f);
        });
    });
    ui.paint_rect(fabric_ui::Rect::from_min_size(frame.min, fabric_ui::vec2(bar_w, frame.height())), bar, 0.0);
}

/// The elements read as blocks of their own.
const ELEMENTS: [&str; 7] = ["webui-tabs", "webui-alert", "webui-page-segment", "webui-data", "webui-content", "webui-quote", "webui-page-help"];

/// Reads a file into blocks.
pub fn parse(text: &str) -> Vec<Block> {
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
        // The next of the elements read on their own
        let next = ELEMENTS
            .iter()
            .filter_map(|name| text[rest..].find(&format!("<{name}")).map(|i| (i + rest, name.to_string())))
            .chain(text[rest..].find("<app-").map(|i| {
                let at = i + rest;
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
        let Some(tag_end) = text[start..].find('>').map(|i| i + start) else {
            markdown.push_str(&text[start..]);
            break;
        };
        let tag = &text[start..=tag_end];
        let Some((inner_end, end)) = closing(text, name, start) else {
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
            "webui-tabs" => Block::Tabs { theme: attr(tag, "theme").unwrap_or_default(), tabs: tabs(inner) },
            "webui-alert" => Block::Alert { variant: attr(tag, "variant").or_else(|| attr(tag, "theme")).unwrap_or_else(|| String::from("info")), text: dedent(inner) },
            _ => Block::Segment(parse(inner)),
        });
        rest = end;
    }
    flush(&mut markdown, &mut out);
    out
}

/// A `<webui-tabs>`'s tabs: each `<webui-button slot="tabs">`'s text, and the `<webui-content slot="content">` after it.
fn tabs(inner: &str) -> Vec<(String, Vec<Block>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(b) = inner[at..].find("<webui-button").map(|i| i + at) {
        let Some(tag_end) = inner[b..].find('>').map(|i| i + b) else { break };
        let Some((name_end, after)) = closing(inner, "webui-button", b) else { break };
        let name = inner[tag_end + 1..name_end].trim().to_string();
        let mut content = Vec::new();
        at = after;
        if let Some(c) = inner[at..].find("<webui-content").map(|i| i + at)
            && inner[at..c].find("<webui-button").is_none()
            && let Some(c_tag_end) = inner[c..].find('>').map(|i| i + c)
            && let Some((c_end, c_after)) = closing(inner, "webui-content", c)
        {
            content = parse(&inner[c_tag_end + 1..c_end]);
            at = c_after;
        }
        out.push((name, content));
    }
    out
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
    let mut counter = 0;
    draw(ui, file, blocks, &mut counter, component);
    CLICKED.with(|c| c.borrow_mut().take())
}

/// Draws `blocks`, `file` naming them for the tabs chosen. A link clicked in them, for the caller to follow.
pub fn ui(ui: &mut Ui, file: &str, blocks: &[Block]) -> Option<String> {
    ui_with(ui, file, blocks, &mut |_, _| {})
}

/// Draws `blocks`, `counter` numbering their tabs.
fn draw(ui: &mut Ui, file: &str, blocks: &[Block], counter: &mut usize, component: &mut dyn FnMut(&mut Ui, &str)) {
    for block in blocks {
        match block {
            Block::Markdown(text) => {
                if let Some(url) = markdown_ui(ui, text) {
                    CLICKED.with(|c| *c.borrow_mut() = Some(url));
                }
            }
            Block::Alert { variant, text } => {
                crate::widgets::alert(ui, text, variant, false);
            }
            Block::Quote { variant, text } => crate::widgets::quote(ui, text, variant),
            Block::Segment(inner) => {
                // (A webui-page-segment: the theme's segment look, see-through)
                ui.segment(12.0, |ui| draw(ui, file, inner, counter, component));
            }
            Block::Data { .. } | Block::Help { .. } => {}
            Block::Component(name) => component(ui, name),
            // (The app's own file, for an address in it)
            Block::Remote(url) if !url.starts_with("https://") => {
                let inner = app_file(url);
                draw(ui, url, &inner, &mut 0, component);
            }
            Block::Remote(url) => match remote(url) {
                Some(Ok(inner)) => draw(ui, url, &inner, &mut 0, component),
                Some(Err(err)) => {
                    crate::widgets::alert(ui, &err, "warning", false);
                }
                None => {
                    ui.weak("Reading…");
                }
            },
            Block::Tabs { theme, tabs } => {
                let which = *counter;
                *counter += 1;
                let key = (file.to_string(), which);
                let mut chosen = CHOSEN.with(|c| c.borrow().get(&key).copied().unwrap_or(0));
                let names: Vec<&str> = tabs.iter().map(|(name, _)| name.as_str()).collect();
                let _ = theme;
                if ui.push_id(("tabs", which), |ui| ui.tabs(&mut chosen, &names)).changed() {
                    CHOSEN.with(|c| c.borrow_mut().insert(key, chosen));
                }
                if let Some((_, inner)) = tabs.get(chosen) {
                    draw(ui, file, inner, counter, component);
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
    let blocks = app_file(path);
    ui.push_id(path, |ui| self::ui(ui, path, &blocks));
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
        let Block::Tabs { theme, tabs } = &blocks[1] else { panic!("{:?}", blocks[1]) };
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
        use fabric_ui::widgets::MarkdownBlock;
        let mut harness = fabric_ui::Harness::new_state(
            |ui, seen: &mut Vec<(bool, bool)>| {
                seen.clear();
                for block in parsed("Run `cargo test` now.

```
let a = 1;
```").iter() {
                    if let MarkdownBlock::Text(text) = block {
                        for theme in [None, Some("info")] {
                            let code: Vec<_> = web_text(ui, text, theme).spans.into_iter().filter(|s| s.code).collect();
                            assert!(!code.is_empty());
                            seen.push((theme.is_some(), code.iter().all(|s| s.background.is_none() && s.color.is_none())));
                        }
                    }
                }
            },
            Vec::new(),
        );
        harness.step();
        // (Left to the theme's code background and the text's colour, only where nothing gives it a theme)
        assert_eq!(harness.state(), &vec![(false, true), (true, false), (false, true), (true, false)]);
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
}
