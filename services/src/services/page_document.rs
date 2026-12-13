//! A page exported as a document, as the native page bar (`native/src/pages_bar.rs`) exports one: Markdown any editor reads, a web
//! page on its own, plain text, or a PDF, each from the page's markdown with its `{VARIABLE}` placeholders left as
//! written (no value, secret or not, leaves in a file). The PDF is written here, in place of pdfmake: A4, the PDF
//! standard fonts (Helvetica and Courier, so nothing is embedded), headings, paragraphs with bold, italics, code and
//! links that open, lists, code blocks, quotes, tables and rules, broken across pages.
//!
//! The markdown read is CommonMark's common blocks and inlines, enough for what a page holds.

use std::fmt::Write as _;

/// Text with its style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: Option<String>,
}

/// A block of the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(u8, Vec<Run>),
    Paragraph(Vec<Run>),
    /// Items, each its blocks, numbered or not.
    List { ordered: bool, items: Vec<Vec<Block>> },
    Code(String),
    Quote(Vec<Block>),
    /// Rows of cells, the first the header when `header`.
    Table { header: bool, rows: Vec<Vec<Vec<Run>>> },
    Rule,
}

/// Web UI and app components' tags, which Markdown any editor reads leaves out (keeping what's inside them).
fn strip_components(line: &str) -> String {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)</?(?:webui|app)-[a-z0-9-]*\b[^>]*>").expect("pattern"));
    RE.replace_all(line, "").into_owned()
}

/// The page's segments as Markdown any editor reads: a line break as a rule, components' tags left out, fenced code
/// as it is.
pub fn plain_markdown(segments: &[String]) -> String {
    static LINE_BREAK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)^<webui-line\b[^>]*>\s*</webui-line>$").expect("pattern"));
    let line_break = &*LINE_BREAK;
    let mut out: Vec<String> = Vec::new();
    for segment in segments {
        let mut fence: Option<String> = None;
        for line in segment.replace("\r\n", "\n").lines() {
            let trimmed = line.trim_start();
            let marks: String = trimmed.chars().take_while(|c| *c == '`' || *c == '~').collect();
            if let Some(open) = &fence {
                out.push(line.to_string());
                if marks.len() >= open.len() && marks.starts_with(&open[..1]) && trimmed[marks.len()..].trim().is_empty() {
                    fence = None;
                }
                continue;
            }
            if marks.len() >= 3 {
                fence = Some(marks);
                out.push(line.to_string());
                continue;
            }
            if line_break.is_match(line.trim()) {
                out.extend([String::new(), String::from("---"), String::new()]);
                continue;
            }
            let stripped = strip_components(line);
            out.push(if stripped != line && stripped.trim().is_empty() { String::new() } else { stripped });
        }
        out.push(String::new());
    }
    let joined = out.join("\n");
    static BLANKS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\n{3,}").expect("pattern"));
    let collapsed = BLANKS.replace_all(&joined, "\n\n");
    collapsed.trim().to_string()
}

/// The page's Markdown with its title above it.
pub fn markdown_document(title: &str, subtitle: &str, segments: &[String]) -> String {
    let head = if title.is_empty() { String::new() } else { format!("# {title}\n\n{}", if subtitle.is_empty() { String::new() } else { format!("{subtitle}\n\n") }) };
    format!("{head}{}\n", plain_markdown(segments))
}

// ---- Reading markdown ----

// How many places this thread has looked at for a mark's other end, for the test that a paragraph is read in time
// in proportion to its length.
#[cfg(test)]
thread_local! {
    static PLACES_LOOKED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The inline runs of a paragraph's text: `**bold**`, `*italic*` or `_italic_`, `` `code` ``, `[text](url)`,
/// `![alt](src)` (its description, in brackets, as the web export shows an image), and backslash escapes.
pub fn inline(text: &str) -> Vec<Run> {
    fn walk(text: &str, style: &Run, out: &mut Vec<Run>) {
        let chars: Vec<char> = text.chars().collect();
        let mut plain = String::new();
        let flush = |plain: &mut String, out: &mut Vec<Run>| {
            if !plain.is_empty() {
                out.push(Run { text: std::mem::take(plain), ..style.clone() });
            }
        };
        let mut i = 0;
        // Where each mark looked for was last looked for from, and found: marks are looked for from further and
        // further on, so one not found from a place isn't there from any place after it, and one found ahead is
        // still the next. Without it a paragraph of `[`s with no `](` was read to its end again from every one of
        // them, taking time by the square of its length.
        let mut looked: Vec<(Vec<char>, usize, Option<usize>)> = Vec::new();
        let mut find = |from: usize, pat: &[char]| -> Option<usize> {
            if let Some((_, was_from, found)) = looked.iter().find(|(mark, _, _)| mark.as_slice() == pat)
                && from >= *was_from
                && found.is_none_or(|at| at >= from)
            {
                return *found;
            }
            let found = (from..chars.len().saturating_sub(pat.len() - 1)).find(|&j| {
                #[cfg(test)]
                PLACES_LOOKED_AT.with(|looked| looked.set(looked.get() + 1));
                chars[j..j + pat.len()] == *pat
            });
            match looked.iter_mut().find(|(mark, _, _)| mark.as_slice() == pat) {
                Some(kept) => (kept.1, kept.2) = (from, found),
                None => looked.push((pat.to_vec(), from, found)),
            }
            found
        };
        while i < chars.len() {
            let c = chars[i];
            if c == '\\' && i + 1 < chars.len() && chars[i + 1].is_ascii_punctuation() {
                plain.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == '`' {
                let ticks = chars[i..].iter().take_while(|c| **c == '`').count();
                let fence: Vec<char> = vec!['`'; ticks];
                if let Some(end) = find(i + ticks, &fence) {
                    flush(&mut plain, out);
                    let code: String = chars[i + ticks..end].iter().collect();
                    out.push(Run { text: code.trim().to_string(), code: true, ..style.clone() });
                    i = end + ticks;
                    continue;
                }
            }
            if (c == '!' && chars.get(i + 1) == Some(&'[')) || c == '[' {
                let image = c == '!';
                let open = if image { i + 1 } else { i };
                if let Some(close) = find(open + 1, &[']', '('])
                    && let Some(end) = find(close + 2, &[')'])
                {
                    flush(&mut plain, out);
                    let label: String = chars[open + 1..close].iter().collect();
                    let target: String = chars[close + 2..end].iter().collect::<String>().split_whitespace().next().unwrap_or_default().to_string();
                    if image {
                        if !label.is_empty() {
                            out.push(Run { text: format!("[{label}]"), italic: true, ..style.clone() });
                        }
                    } else {
                        let link = (target.starts_with("http://") || target.starts_with("https://")).then_some(target);
                        walk(&label, &Run { link: link.or(style.link.clone()), ..style.clone() }, out);
                    }
                    i = end + 1;
                    continue;
                }
            }
            if c == '*' || c == '_' {
                let double = chars.get(i + 1) == Some(&c);
                let marker: Vec<char> = if double { vec![c, c] } else { vec![c] };
                let starts_word = c == '*' || i == 0 || !chars[i - 1].is_alphanumeric();
                if starts_word
                    && chars.get(i + marker.len()).is_some_and(|n| !n.is_whitespace())
                    && let Some(end) = find(i + marker.len() + 1, &marker).filter(|&e| !chars[e - 1].is_whitespace())
                {
                    flush(&mut plain, out);
                    let inner: String = chars[i + marker.len()..end].iter().collect();
                    let next = if double { Run { bold: true, ..style.clone() } } else { Run { italic: true, ..style.clone() } };
                    walk(&inner, &next, out);
                    i = end + marker.len();
                    continue;
                }
            }
            plain.push(c);
            i += 1;
        }
        flush(&mut plain, out);
    }
    let mut out = Vec::new();
    static LINE_END: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\s*\n\s*").expect("pattern"));
    let collapsed = LINE_END.replace_all(text.trim(), " ");
    walk(&collapsed, &Run::default(), &mut out);
    out
}

/// A list item's marker: whether it's numbered, and how wide it is with the space after it.
fn list_marker(line: &str) -> Option<(bool, usize)> {
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    if let Some(rest) = trimmed.strip_prefix(['-', '*', '+'])
        && (rest.starts_with(' ') || rest.is_empty())
    {
        return Some((false, indent + 2));
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits) && trimmed[digits..].starts_with(['.', ')']) && (trimmed[digits + 1..].starts_with(' ') || trimmed.len() == digits + 1) {
        return Some((true, indent + digits + 2));
    }
    None
}

fn is_rule(line: &str) -> bool {
    let t: String = line.trim().chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3 && (t.chars().all(|c| c == '-') || t.chars().all(|c| c == '*') || t.chars().all(|c| c == '_'))
}

fn cells(line: &str) -> Vec<String> {
    let t = line.trim().trim_start_matches('|').trim_end_matches('|');
    t.split('|').map(|c| c.trim().to_string()).collect()
}

/// How deep quotes and lists are read inside each other; deeper is their text. A line of thousands of `>` or `- `
/// would otherwise read itself thousands of levels down and run out of stack.
const MOST_DEPTH: usize = 32;

/// The blocks of markdown.
pub fn blocks(markdown: &str) -> Vec<Block> {
    blocks_in(markdown, 0)
}

/// The blocks of markdown `depth` quotes and lists in.
fn blocks_in(markdown: &str, depth: usize) -> Vec<Block> {
    if depth > MOST_DEPTH {
        let text = markdown.trim();
        return if text.is_empty() { Vec::new() } else { vec![Block::Paragraph(vec![Run { text: text.to_string(), ..Default::default() }])] };
    }
    static DIVIDER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$").expect("pattern"));
    let divider = &*DIVIDER;
    let lines: Vec<&str> = markdown.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut para: Vec<&str> = Vec::new();
    let flush = |para: &mut Vec<&str>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            out.push(Block::Paragraph(inline(&para.join("\n"))));
            para.clear();
        }
    };
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            flush(&mut para, &mut out);
            i += 1;
            continue;
        }
        let marks: String = trimmed.chars().take_while(|c| *c == '`' || *c == '~').collect();
        if marks.len() >= 3 && marks.chars().all(|c| c == marks.chars().next().unwrap_or('`')) {
            flush(&mut para, &mut out);
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() {
                let t = lines[i].trim_start();
                let m: String = t.chars().take_while(|c| *c == marks.chars().next().unwrap_or('`')).collect();
                if m.len() >= marks.len() && t[m.len()..].trim().is_empty() {
                    break;
                }
                code.push(lines[i]);
                i += 1;
            }
            out.push(Block::Code(code.join("\n")));
            i += 1;
            continue;
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && (trimmed.len() == hashes || trimmed[hashes..].starts_with(' ')) {
            flush(&mut para, &mut out);
            out.push(Block::Heading(hashes as u8, inline(trimmed[hashes..].trim().trim_end_matches('#').trim())));
            i += 1;
            continue;
        }
        if is_rule(line) && para.is_empty() {
            out.push(Block::Rule);
            i += 1;
            continue;
        }
        if trimmed.starts_with('>') {
            flush(&mut para, &mut out);
            let mut inner = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let t = lines[i].trim_start();
                inner.push(t[1..].strip_prefix(' ').unwrap_or(&t[1..]).to_string());
                i += 1;
            }
            out.push(Block::Quote(blocks_in(&inner.join("\n"), depth + 1)));
            continue;
        }
        if trimmed.starts_with('|') && i + 1 < lines.len() && divider.is_match(lines[i + 1]) {
            flush(&mut para, &mut out);
            let mut rows = vec![cells(line).iter().map(|c| inline(c)).collect::<Vec<_>>()];
            i += 2;
            while i < lines.len() && lines[i].trim_start().starts_with('|') {
                rows.push(cells(lines[i]).iter().map(|c| inline(c)).collect());
                i += 1;
            }
            out.push(Block::Table { header: true, rows });
            continue;
        }
        if let Some((ordered, width)) = list_marker(line) {
            flush(&mut para, &mut out);
            let base = line.len() - trimmed.len();
            let mut items: Vec<Vec<String>> = Vec::new();
            while i < lines.len() {
                let l = lines[i];
                let t = l.trim_start();
                let indent = l.len() - t.len();
                match list_marker(l) {
                    Some((o, w)) if indent == base && o == ordered => {
                        items.push(vec![l[w.min(l.len())..].to_string()]);
                        i += 1;
                    }
                    _ if t.is_empty() => {
                        // A blank line ends the list unless an indented line follows
                        if i + 1 < lines.len() && lines[i + 1].len() - lines[i + 1].trim_start().len() > base && !lines[i + 1].trim().is_empty() {
                            if let Some(item) = items.last_mut() {
                                item.push(String::new());
                            }
                            i += 1;
                        } else {
                            break;
                        }
                    }
                    _ if indent > base => {
                        if let Some(item) = items.last_mut() {
                            // (Its indent may be whitespace of more than a byte, such as an ideographic space)
                            item.push(l.get(width.min(indent)..).unwrap_or(t).to_string());
                        }
                        i += 1;
                    }
                    _ => break,
                }
            }
            let _ = width;
            out.push(Block::List { ordered, items: items.into_iter().map(|item| blocks_in(&item.join("\n"), depth + 1)).collect() });
            continue;
        }
        para.push(line);
        i += 1;
    }
    flush(&mut para, &mut out);
    out
}

// ---- HTML ----

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn runs_html(runs: &[Run]) -> String {
    let mut out = String::new();
    for run in runs {
        let mut text = escape(&run.text);
        if run.code {
            text = format!("<code>{text}</code>");
        }
        if run.italic {
            text = format!("<em>{text}</em>");
        }
        if run.bold {
            text = format!("<strong>{text}</strong>");
        }
        if let Some(link) = &run.link {
            text = format!("<a href=\"{}\">{text}</a>", escape(link));
        }
        out.push_str(&text);
    }
    out
}

fn blocks_html(blocks: &[Block], out: &mut String) {
    for block in blocks {
        match block {
            Block::Heading(level, runs) => {
                let _ = writeln!(out, "<h{level}>{}</h{level}>", runs_html(runs));
            }
            Block::Paragraph(runs) => {
                let _ = writeln!(out, "<p>{}</p>", runs_html(runs));
            }
            Block::List { ordered, items } => {
                let tag = if *ordered { "ol" } else { "ul" };
                let _ = writeln!(out, "<{tag}>");
                for item in items {
                    // (An item of one paragraph is its text, as markdown draws a tight list)
                    match item.as_slice() {
                        [Block::Paragraph(runs)] => {
                            let _ = writeln!(out, "<li>{}</li>", runs_html(runs));
                        }
                        _ => {
                            out.push_str("<li>\n");
                            blocks_html(item, out);
                            out.push_str("</li>\n");
                        }
                    }
                }
                let _ = writeln!(out, "</{tag}>");
            }
            Block::Code(code) => {
                let _ = writeln!(out, "<pre><code>{}</code></pre>", escape(code));
            }
            Block::Quote(inner) => {
                out.push_str("<blockquote>\n");
                blocks_html(inner, out);
                out.push_str("</blockquote>\n");
            }
            Block::Table { header, rows } => {
                out.push_str("<table>\n");
                for (r, row) in rows.iter().enumerate() {
                    let cell = if *header && r == 0 { "th" } else { "td" };
                    out.push_str("<tr>");
                    for c in row {
                        let _ = write!(out, "<{cell}>{}</{cell}>", runs_html(c));
                    }
                    out.push_str("</tr>\n");
                }
                out.push_str("</table>\n");
            }
            Block::Rule => out.push_str("<hr>\n"),
        }
    }
}

const STYLE: &str = "body{font-family:system-ui,-apple-system,\"Segoe UI\",Roboto,sans-serif;line-height:1.5;color:#1d1d1f;max-width:50rem;margin:2rem auto;padding:0 1rem}
pre{background:#f4f4f5;padding:.75rem 1rem;overflow:auto;border-radius:4px}code{font-family:ui-monospace,Consolas,monospace}
table{border-collapse:collapse}th,td{border:1px solid #ccc;padding:.25rem .5rem}blockquote{border-left:4px solid #ccc;margin-left:0;padding-left:1rem;color:#555}
img{max-width:100%}.subtitle{color:#555;margin-top:-.5rem}";

/// The page's content as HTML, without the document round it (what copying it formatted puts on the clipboard too).
pub fn html_body(segments: &[String]) -> String {
    let mut out = String::new();
    blocks_html(&blocks(&plain_markdown(segments)), &mut out);
    out.trim().to_string()
}

/// The page as a web page on its own.
pub fn html_document(title: &str, subtitle: &str, segments: &[String]) -> String {
    let header = if title.is_empty() {
        String::new()
    } else {
        format!("<header>\n<h1>{}</h1>\n{}</header>\n", escape(title), if subtitle.is_empty() { String::new() } else { format!("<p class=\"subtitle\">{}</p>\n", escape(subtitle)) })
    };
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<style>\n{STYLE}\n</style>\n</head>\n<body>\n<main>\n{header}{}\n</main>\n</body>\n</html>\n",
        escape(if title.is_empty() { "Page" } else { title }),
        html_body(segments)
    )
}

// ---- Plain text ----

fn runs_text(runs: &[Run]) -> String {
    runs.iter()
        .map(|r| match &r.link {
            Some(link) if *link != r.text => format!("{} ({link})", r.text),
            _ => r.text.clone(),
        })
        .collect()
}

fn blocks_text(blocks: &[Block], indent: &str) -> Vec<String> {
    let mut out = Vec::new();
    for block in blocks {
        match block {
            Block::Heading(_, runs) | Block::Paragraph(runs) => out.push(format!("{indent}{}", runs_text(runs).trim())),
            Block::List { ordered, items } => {
                let lines: Vec<String> = items
                    .iter()
                    .enumerate()
                    .map(|(n, item)| {
                        let marker = if *ordered { format!("{}. ", n + 1) } else { String::from("- ") };
                        let inner = blocks_text(item, &format!("{indent}{}", " ".repeat(marker.len()))).join("\n");
                        format!("{indent}{marker}{}", inner.trim_start())
                    })
                    .collect();
                out.push(lines.join("\n"));
            }
            Block::Code(code) => out.push(code.lines().map(|l| format!("{indent}{l}")).collect::<Vec<_>>().join("\n")),
            Block::Quote(inner) => out.push(blocks_text(inner, "").join("\n\n").lines().map(|l| format!("{indent}> {l}").trim_end().to_string()).collect::<Vec<_>>().join("\n")),
            Block::Table { rows, .. } => out.push(rows.iter().map(|row| format!("{indent}{}", row.iter().map(|c| runs_text(c).trim().to_string()).collect::<Vec<_>>().join("\t"))).collect::<Vec<_>>().join("\n")),
            Block::Rule => out.push(format!("{indent}----------")),
        }
    }
    out
}

/// The page as plain text, with its title above it.
pub fn text_document(title: &str, subtitle: &str, segments: &[String]) -> String {
    let head: Vec<&str> = [title, subtitle].into_iter().filter(|s| !s.is_empty()).collect();
    let mut parts = Vec::new();
    if !head.is_empty() {
        parts.push(head.join("\n"));
    }
    parts.extend(blocks_text(&blocks(&plain_markdown(segments)), ""));
    format!("{}\n", parts.join("\n\n"))
}

// ---- PDF ----

const PAGE_W: f32 = 595.28;
const PAGE_H: f32 = 841.89;
const MARGIN_X: f32 = 40.0;
const MARGIN_Y: f32 = 48.0;

/// Helvetica's widths (thousandths of the size) for ' ' to '~', from Adobe's metrics.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778,
    722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];
/// Helvetica-Bold's widths for ' ' to '~'.
const HELVETICA_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778,
    722, 667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];

/// The PDF fonts: Helvetica, its bold, oblique and bold oblique, and Courier.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Font {
    Regular,
    Bold,
    Italic,
    BoldItalic,
    Mono,
}

impl Font {
    fn of(run: &Run, bold: bool, italic: bool) -> Font {
        if run.code {
            return Font::Mono;
        }
        match (run.bold || bold, run.italic || italic) {
            (false, false) => Font::Regular,
            (true, false) => Font::Bold,
            (false, true) => Font::Italic,
            (true, true) => Font::BoldItalic,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Font::Regular => "F1",
            Font::Bold => "F2",
            Font::Italic => "F3",
            Font::BoldItalic => "F4",
            Font::Mono => "F5",
        }
    }
    /// A character's width at `size`.
    fn width(self, c: char, size: f32) -> f32 {
        let units = match self {
            Font::Mono => 600,
            Font::Bold | Font::BoldItalic => (c as u32).checked_sub(32).and_then(|i| HELVETICA_BOLD.get(i as usize)).copied().unwrap_or(611),
            _ => (c as u32).checked_sub(32).and_then(|i| HELVETICA.get(i as usize)).copied().unwrap_or(556),
        };
        units as f32 * size / 1000.0
    }
}

/// A character as WinAnsi (the standard fonts' encoding) byte; those it lacks are '?'.
fn win_ansi(c: char) -> u8 {
    match c {
        ' '..='~' => c as u8,
        '\u{a0}'..='\u{ff}' => c as u32 as u8,
        '€' => 0x80,
        '‚' => 0x82,
        'ƒ' => 0x83,
        '„' => 0x84,
        '…' => 0x85,
        '†' => 0x86,
        '‡' => 0x87,
        'ˆ' => 0x88,
        '‰' => 0x89,
        'Š' => 0x8a,
        '‹' => 0x8b,
        'Œ' => 0x8c,
        'Ž' => 0x8e,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        '˜' => 0x98,
        '™' => 0x99,
        'š' => 0x9a,
        '›' => 0x9b,
        'œ' => 0x9c,
        'ž' => 0x9e,
        'Ÿ' => 0x9f,
        '\t' => b' ',
        _ => b'?',
    }
}

/// A PDF string of text, in WinAnsi.
fn pdf_string(text: &str) -> Vec<u8> {
    let mut out = vec![b'('];
    for c in text.chars() {
        let b = win_ansi(c);
        if matches!(b, b'(' | b')' | b'\\') {
            out.push(b'\\');
        }
        out.push(b);
    }
    out.push(b')');
    out
}

/// A word (or space) laid out on a line, with its font and link.
#[derive(Clone, Debug)]
struct Piece {
    text: String,
    font: Font,
    size: f32,
    color: (f32, f32, f32),
    link: Option<String>,
    shade: bool,
}

/// A page written: its content stream, and its links (their rects and addresses).
type PageOut = (Vec<u8>, Vec<(f32, f32, f32, f32, String)>);

/// The pages being written: each page's content stream and its links' rects.
struct Writer {
    pages: Vec<PageOut>,
    y: f32,
}

impl Writer {
    fn new() -> Writer {
        Writer { pages: vec![(Vec::new(), Vec::new())], y: PAGE_H - MARGIN_Y }
    }
    fn out(&mut self) -> &mut Vec<u8> {
        &mut self.pages.last_mut().expect("a page").0
    }
    /// Room for `h` more points down the page, or a new page.
    fn room(&mut self, h: f32) {
        if self.y - h < MARGIN_Y && self.y < PAGE_H - MARGIN_Y - 1.0 {
            self.pages.push((Vec::new(), Vec::new()));
            self.y = PAGE_H - MARGIN_Y;
        }
    }
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, gray: f32) {
        let s = format!("q {gray:.3} g {x:.2} {y:.2} {w:.2} {h:.2} re f Q\n");
        self.out().extend_from_slice(s.as_bytes());
    }
    fn line(&mut self, x1: f32, x2: f32, y: f32, gray: f32, width: f32) {
        let s = format!("q {gray:.3} G {width:.2} w {x1:.2} {y:.2} m {x2:.2} {y:.2} l S Q\n");
        self.out().extend_from_slice(s.as_bytes());
    }
    /// Text runs wrapped to `width` from `x`, each line `leading` apart; returns nothing, moving down.
    fn text(&mut self, runs: &[Piece], x: f32, width: f32, leading: f32, keep_spaces: bool) {
        // Words, and the spaces between them, in their styles
        let mut words: Vec<Piece> = Vec::new();
        for run in runs {
            let mut current = String::new();
            for c in run.text.chars() {
                if c == '\n' {
                    if !current.is_empty() {
                        words.push(Piece { text: std::mem::take(&mut current), ..run.clone() });
                    }
                    words.push(Piece { text: String::from("\n"), ..run.clone() });
                } else if c == ' ' && !keep_spaces {
                    if !current.is_empty() {
                        words.push(Piece { text: std::mem::take(&mut current), ..run.clone() });
                    }
                    words.push(Piece { text: String::from(" "), ..run.clone() });
                } else {
                    current.push(c);
                }
            }
            if !current.is_empty() {
                words.push(Piece { text: current, ..run.clone() });
            }
        }
        let measure = |p: &Piece| p.text.chars().map(|c| p.font.width(c, p.size)).sum::<f32>();
        let mut lines: Vec<Vec<Piece>> = vec![Vec::new()];
        let mut used = 0.0;
        for word in words {
            if word.text == "\n" {
                lines.push(Vec::new());
                used = 0.0;
                continue;
            }
            let w = measure(&word);
            if word.text == " " && lines.last().is_some_and(Vec::is_empty) {
                continue;
            }
            if used + w > width && !lines.last().is_some_and(Vec::is_empty) && word.text != " " {
                // (A trailing space stays off the end of the line)
                if let Some(last) = lines.last_mut()
                    && last.last().is_some_and(|p| p.text == " ")
                {
                    last.pop();
                }
                lines.push(Vec::new());
                used = 0.0;
            }
            if w > width {
                // A word wider than the line is cut where it fills it
                let mut part = Piece { text: String::new(), ..word.clone() };
                for c in word.text.chars() {
                    let cw = word.font.width(c, word.size);
                    if used + measure(&part) + cw > width && !part.text.is_empty() {
                        lines.last_mut().expect("a line").push(std::mem::replace(&mut part, Piece { text: String::new(), ..word.clone() }));
                        lines.push(Vec::new());
                        used = 0.0;
                    }
                    part.text.push(c);
                }
                used += measure(&part);
                lines.last_mut().expect("a line").push(part);
                continue;
            }
            used += w;
            lines.last_mut().expect("a line").push(word);
        }
        for words in lines {
            // Neighbours in the same style are written as one
            let mut line: Vec<Piece> = Vec::new();
            for piece in words {
                match line.last_mut() {
                    Some(last) if last.font == piece.font && last.size == piece.size && last.color == piece.color && last.link == piece.link && last.shade == piece.shade => last.text.push_str(&piece.text),
                    _ => line.push(piece),
                }
            }
            self.room(leading);
            let size = line.iter().map(|p| p.size).fold(0.0, f32::max).max(1.0);
            let base = self.y - size;
            let mut at = x;
            for piece in &line {
                let w = measure(piece);
                if piece.shade {
                    self.rect(at - 0.5, base - size * 0.2, w + 1.0, size * 1.15, 0.93);
                }
                let mut s = format!("BT /{} {:.2} Tf {:.3} {:.3} {:.3} rg {at:.2} {base:.2} Td ", piece.font.name(), piece.size, piece.color.0, piece.color.1, piece.color.2).into_bytes();
                s.extend(pdf_string(&piece.text));
                s.extend_from_slice(b" Tj ET\n");
                self.out().extend(s);
                if let Some(link) = &piece.link {
                    self.line(at, at + w, base - 1.2, 0.4, 0.5);
                    self.pages.last_mut().expect("a page").1.push((at, base - 2.0, at + w, base + size, link.clone()));
                }
                at += w;
            }
            self.y -= leading;
        }
    }
}

fn pieces(runs: &[Run], size: f32, bold: bool, italic: bool, color: (f32, f32, f32)) -> Vec<Piece> {
    runs.iter()
        .map(|r| {
            let link = r.link.clone();
            Piece { text: r.text.clone(), font: Font::of(r, bold, italic), size: if r.code { size * 0.92 } else { size }, color: if link.is_some() { (0.102, 0.373, 0.706) } else { color }, link, shade: r.code }
        })
        .collect()
}

const BLACK: (f32, f32, f32) = (0.114, 0.114, 0.122);
const GRAY: (f32, f32, f32) = (0.333, 0.333, 0.333);
const BODY: f32 = 10.5;

fn write_blocks(w: &mut Writer, blocks: &[Block], x: f32, width: f32, quote: bool) {
    let color = if quote { GRAY } else { BLACK };
    for block in blocks {
        match block {
            Block::Heading(level, runs) => {
                let (size, above) = match level {
                    1 => (18.0, 14.0),
                    2 => (15.0, 12.0),
                    3 => (13.0, 10.0),
                    4 => (11.5, 8.0),
                    _ => (10.5, 8.0),
                };
                w.y -= above;
                w.room(size * 2.4);
                w.text(&pieces(runs, size, true, *level == 6, color), x, width, size * 1.25, false);
                w.y -= 5.0;
            }
            Block::Paragraph(runs) => {
                w.text(&pieces(runs, BODY, false, quote, color), x, width, BODY * 1.35, false);
                w.y -= 8.0;
            }
            Block::List { ordered, items } => {
                for (n, item) in items.iter().enumerate() {
                    let marker = if *ordered { format!("{}.", n + 1) } else { String::from("•") };
                    w.room(BODY * 1.35);
                    let top = w.y;
                    let mut s = format!("BT /F1 {BODY:.2} Tf {:.3} {:.3} {:.3} rg {:.2} {:.2} Td ", color.0, color.1, color.2, x, top - BODY).into_bytes();
                    s.extend(pdf_string(&marker));
                    s.extend_from_slice(b" Tj ET\n");
                    w.out().extend(s);
                    write_blocks(w, item, x + 16.0, width - 16.0, quote);
                    w.y += 6.0;
                }
                w.y -= 8.0;
            }
            Block::Code(code) => {
                let size = 9.0;
                let leading = size * 1.3;
                for line in code.split('\n') {
                    w.room(leading);
                    w.rect(x, w.y - leading, width, leading, 0.957);
                    let piece = Piece { text: line.replace('\t', "    "), font: Font::Mono, size, color, link: None, shade: false };
                    w.text(&[piece], x + 6.0, width - 12.0, leading, true);
                }
                w.y -= 8.0;
            }
            Block::Quote(inner) => {
                let top = w.y;
                let page = w.pages.len();
                write_blocks(w, inner, x + 14.0, width - 14.0, true);
                if w.pages.len() == page {
                    w.rect(x, w.y + 8.0, 3.0, top - w.y - 8.0, 0.8);
                }
            }
            Block::Table { header, rows } => {
                let columns = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
                let cw = width / columns as f32;
                for (r, row) in rows.iter().enumerate() {
                    let bold = *header && r == 0;
                    let top = w.y;
                    let page = w.pages.len();
                    let mut lowest = top;
                    for (c, cell) in row.iter().enumerate() {
                        w.y = top - 3.0;
                        if w.pages.len() != page {
                            break;
                        }
                        w.text(&pieces(cell, BODY, bold, false, color), x + c as f32 * cw + 3.0, cw - 6.0, BODY * 1.35, false);
                        lowest = lowest.min(w.y);
                    }
                    w.y = lowest - 3.0;
                    w.line(x, x + width, w.y, if bold { 0.4 } else { 0.8 }, 0.5);
                }
                w.y -= 10.0;
            }
            Block::Rule => {
                w.room(16.0);
                w.y -= 6.0;
                w.line(x, x + width, w.y, 0.6, 0.5);
                w.y -= 10.0;
            }
        }
    }
}

/// The page as a PDF's bytes.
pub fn pdf_document(title: &str, subtitle: &str, segments: &[String]) -> Vec<u8> {
    let mut w = Writer::new();
    let width = PAGE_W - 2.0 * MARGIN_X;
    if !title.is_empty() {
        w.text(&[Piece { text: title.to_string(), font: Font::Bold, size: 22.0, color: BLACK, link: None, shade: false }], MARGIN_X, width, 27.0, false);
        w.y -= 4.0;
        if !subtitle.is_empty() {
            w.text(&[Piece { text: subtitle.to_string(), font: Font::Regular, size: 12.0, color: GRAY, link: None, shade: false }], MARGIN_X, width, 15.0, false);
        }
        w.y -= 14.0;
    }
    write_blocks(&mut w, &blocks(&plain_markdown(segments)), MARGIN_X, width, false);
    assemble(&w.pages, if title.is_empty() { "Page" } else { title })
}

/// The PDF file: catalog, pages, the five standard fonts, each page's content and links, and the document's title.
fn assemble(pages: &[PageOut], title: &str) -> Vec<u8> {
    let mut objects: Vec<Vec<u8>> = Vec::new();
    // 1 catalog, 2 pages, 3-7 fonts, 8 info, then each page: page, content, and its links
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.push(Vec::new());
    for base in ["Helvetica", "Helvetica-Bold", "Helvetica-Oblique", "Helvetica-BoldOblique", "Courier"] {
        objects.push(format!("<< /Type /Font /Subtype /Type1 /BaseFont /{base} /Encoding /WinAnsiEncoding >>").into_bytes());
    }
    let mut info = b"<< /Title ".to_vec();
    info.extend(pdf_string(title));
    info.extend_from_slice(b" /Creator (Task Proxy) >>");
    objects.push(info);
    let mut kids = Vec::new();
    for (content, links) in pages {
        let page_no = objects.len() + 1;
        kids.push(page_no);
        let content_no = page_no + 1;
        let link_nos: Vec<usize> = (0..links.len()).map(|i| content_no + 1 + i).collect();
        let annots = if link_nos.is_empty() { String::new() } else { format!(" /Annots [{}]", link_nos.iter().map(|n| format!("{n} 0 R")).collect::<Vec<_>>().join(" ")) };
        objects.push(
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W} {PAGE_H}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R /F4 6 0 R /F5 7 0 R >> >> /Contents {content_no} 0 R{annots} >>").into_bytes(),
        );
        let mut stream = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        stream.extend_from_slice(content);
        stream.extend_from_slice(b"\nendstream");
        objects.push(stream);
        for (x1, y1, x2, y2, url) in links {
            let mut link = format!("<< /Type /Annot /Subtype /Link /Rect [{x1:.2} {y1:.2} {x2:.2} {y2:.2}] /Border [0 0 0] /A << /S /URI /URI ").into_bytes();
            link.extend(pdf_string(url));
            link.extend_from_slice(b" >> >>");
            objects.push(link);
        }
    }
    objects[1] = format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.iter().map(|n| format!("{n} 0 R")).collect::<Vec<_>>().join(" "), kids.len()).into_bytes();
    let mut out = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).into_bytes());
        out.extend_from_slice(object);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).into_bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").into_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R /Info 8 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).into_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A paragraph of marks that never close is read once through, not again from each of them (a paragraph of `[`s
    /// took time by the square of its length), and reads as it did.
    #[test]
    fn a_paragraph_of_marks_that_never_close_is_read_once_through() {
        for mark in ["[", "![", "[a]("] {
            let many = 2_000;
            let text = format!("{}end", format!("{mark}x ").repeat(many));
            let length = text.chars().count();
            PLACES_LOOKED_AT.with(|looked| looked.set(0));
            let runs = inline(&text);
            let looked = PLACES_LOOKED_AT.with(|looked| looked.get());
            assert!(looked <= length * 4, "{mark}: {looked} places looked at for {length} characters");
            assert_eq!(runs.iter().map(|r| r.text.as_str()).collect::<String>(), text, "{mark}: all of it is text");
        }
        // Marks that do close are found as before, each from where it starts
        let runs = inline("[one](https://a.example) and `code` then [two](https://b.example) `more` [not a link] *it*");
        let links: Vec<_> = runs.iter().filter_map(|r| r.link.as_deref()).collect();
        assert_eq!(links, ["https://a.example", "https://b.example"]);
        assert_eq!(runs.iter().filter(|r| r.code).map(|r| r.text.as_str()).collect::<Vec<_>>(), ["code", "more"]);
        assert!(runs.iter().any(|r| r.italic && r.text == "it"));
    }

    fn page() -> Vec<String> {
        vec![
            String::from("## Setup"),
            String::from("Install **the tools** with `npm`, from [the site](https://example.com) and {API_KEY}.\nThen run it.\n\n- one\n- two *items*\n\n1. first\n2. second"),
            String::from("---"),
            String::from("> A quote\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n```pwsh\nWrite-Host (1)\n```"),
            String::from("<webui-alert>Legacy</webui-alert>"),
        ]
    }

    /// A line of thousands of quote or list marks is read only so deep, never running out of stack.
    #[test]
    fn quotes_and_lists_thousands_deep_are_read_only_so_deep() {
        for markdown in [format!("{} x", ">".repeat(100_000)), format!("{}x", "- ".repeat(100_000))] {
            let mut depth = 0;
            let mut read = blocks(&markdown);
            loop {
                let inner: Vec<Block> = match read.first() {
                    Some(Block::Quote(inner)) => inner.clone(),
                    Some(Block::List { items, .. }) => items.iter().flatten().cloned().collect(),
                    _ => break,
                };
                depth += 1;
                read = inner;
            }
            assert_eq!(depth, MOST_DEPTH + 1);
            assert!(matches!(read.first(), Some(Block::Paragraph(_))), "{:?}", read.first());
        }
    }

    #[test]
    fn a_list_items_line_indented_with_wide_whitespace_is_read_without_panicking() {
        let read = blocks("- a\n\u{3000}\u{3000}b");
        assert_eq!(read.len(), 1, "{read:?}");
        assert!(matches!(&read[0], Block::List { items, .. } if items.len() == 1), "{read:?}");
    }

    #[test]
    fn markdown_reads_into_blocks_and_inlines() {
        let b = blocks(&plain_markdown(&page()));
        assert_eq!(b[0], Block::Heading(2, vec![Run { text: String::from("Setup"), ..Run::default() }]));
        let Block::Paragraph(runs) = &b[1] else { panic!("{:?}", b[1]) };
        assert!(runs.iter().any(|r| r.bold && r.text == "the tools"));
        assert!(runs.iter().any(|r| r.code && r.text == "npm"));
        assert!(runs.iter().any(|r| r.link.as_deref() == Some("https://example.com") && r.text == "the site"));
        assert!(runs_text(runs).contains("{API_KEY}"), "placeholders stay as written");
        assert!(matches!(&b[2], Block::List { ordered: false, items } if items.len() == 2));
        assert!(matches!(&b[3], Block::List { ordered: true, items } if items.len() == 2));
        assert_eq!(b[4], Block::Rule);
        assert!(matches!(&b[5], Block::Quote(_)));
        assert!(matches!(&b[6], Block::Table { header: true, rows } if rows.len() == 2));
        assert_eq!(b[7], Block::Code(String::from("Write-Host (1)")));
        assert!(matches!(&b[8], Block::Paragraph(r) if runs_text(r) == "Legacy"), "components' tags left out");
    }

    #[test]
    fn each_format_holds_the_page() {
        let md = markdown_document("Dev", "Notes", &page());
        assert!(md.starts_with("# Dev\n\nNotes\n\n## Setup"));
        assert!(!md.contains("webui-alert"));
        let html = html_document("Dev <1>", "", &page());
        assert!(html.contains("<title>Dev &lt;1&gt;</title>") && html.contains("<strong>the tools</strong>") && html.contains("<a href=\"https://example.com\">the site</a>"));
        assert!(html.contains("<li>two <em>items</em></li>") && html.contains("<th>A</th>") && html.contains("<pre><code>Write-Host (1)</code></pre>"));
        let text = text_document("Dev", "Notes", &page());
        assert!(text.starts_with("Dev\nNotes\n\nSetup\n\nInstall the tools with npm, from the site (https://example.com)"));
        assert!(text.contains("- one\n- two items") && text.contains("1. first") && text.contains("> A quote") && text.contains("A\tB"));
    }

    #[test]
    fn the_pdf_is_a_whole_file_with_its_text_links_and_pages() {
        let pdf = pdf_document("Dev", "Notes", &page());
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.4") && text.trim_end().ends_with("%%EOF"));
        assert!(text.contains("(Setup) Tj") && text.contains("/URI (https://example.com)") && text.contains("(Write-Host \\(1\\)) Tj"));
        // The cross-reference table points at each object, by its byte offset
        let xref: usize = text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        assert!(pdf[xref..].starts_with(b"xref"));
        let table = String::from_utf8_lossy(&pdf[xref..]).into_owned();
        for (n, line) in table.lines().skip(3).take_while(|l| l.ends_with(" n ")).enumerate() {
            let at: usize = line[..10].parse().unwrap();
            assert!(pdf[at..].starts_with(format!("{} 0 obj", n + 1).as_bytes()), "{line}");
        }
        // A long page goes on to more pages
        let long: Vec<String> = (0..200).map(|i| format!("Paragraph {i} of a long page.")).collect();
        let pdf = String::from_utf8_lossy(&pdf_document("Long", "", &long)).into_owned();
        let count: usize = pdf.split("/Count ").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
        assert!(count >= 4 && count == pdf.matches("/Type /Page ").count(), "{count} pages");
        assert!(pdf.contains("(Paragraph 199 of a long page.) Tj"));
    }
}
