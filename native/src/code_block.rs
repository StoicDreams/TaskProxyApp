//! Web UI's code block (`webui-code`), as pages' code blocks show code: a bar in the info
//! colour with the block's title and a Copy button at its left and the language at its right, then the code beneath
//! it in the theme's code box, highlighted as Files highlights it.

use fabric_ui::{Color, CursorIcon, Direction, Rect, Role, Sense, Ui, vec2};

/// Each line's highlighted runs: (length in UTF-16 units, Fabric UI's code class).
pub type LineTokens = Vec<Vec<(u32, u16)>>;

/// `code` highlighted as a file at `path` (its extension saying the language) is.
pub fn highlight(path: &str, code: &str) -> LineTokens {
    #[cfg(test)]
    HIGHLIGHTED_HERE.with(|n| n.set(n.get() + 1));
    taskproxy::services::highlight::highlight_text(path, code)
        .into_iter()
        .map(|line| line.into_iter().map(|(len, class)| (len as u32, fabric_ui::widgets::code_class(class))).collect())
        .collect()
}

#[cfg(test)]
thread_local! {
    /// How many blocks `highlight` highlighted on this thread, for tests that check a screen leaves it to another.
    pub static HIGHLIGHTED_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many blocks' highlighting was asked for from this thread.
    pub static ASKED_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Code blocks' tokens, highlighted off the window's thread: the first time a block is asked for its highlighting
/// is started on the runtime's blocking threads, and the block draws plain until it's done (2026-12-06: a page's
/// blocks highlighted as it first drew held the window for the syntaxes' loading and each block's parse).
pub struct Highlights {
    wake: std::sync::Arc<dyn Fn() + Send + Sync>,
    done: std::sync::Arc<std::sync::Mutex<Vec<Highlighted>>>,
    kept: Kept<(String, String), LineTokens>,
    asked: std::collections::HashSet<(String, String)>,
}

/// Values kept by key, let go only when they haven't been used since the last time more than the limit were kept, the
/// limit growing to twice what's still in use: everything was let go at once before, so with more on screen than the
/// limit every block was highlighted (and its lines made) again, waking the window again, for good (2026-12-09).
pub struct Kept<K, V> {
    values: std::collections::HashMap<K, (V, bool)>,
    limit: usize,
}

impl<K: std::hash::Hash + Eq + Clone, V> Default for Kept<K, V> {
    fn default() -> Self {
        Kept { values: std::collections::HashMap::new(), limit: MOST_KEPT }
    }
}

impl<K: std::hash::Hash + Eq + Clone, V> Kept<K, V> {
    /// The value for `key`, marked as used.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        self.values.get_mut(key).map(|(value, used)| {
            *used = true;
            &*value
        })
    }

    pub fn contains_key(&self, key: &K) -> bool {
        self.values.contains_key(key)
    }

    /// Keeps `value` (used), letting go of what wasn't used lately once more than the limit are kept: the keys let go.
    pub fn insert(&mut self, key: K, value: V) -> Vec<K> {
        self.values.insert(key, (value, true));
        if self.values.len() <= self.limit {
            return Vec::new();
        }
        let gone: Vec<K> = self.values.iter().filter(|(_, (_, used))| !used).map(|(k, _)| k.clone()).collect();
        for key in &gone {
            self.values.remove(key);
        }
        for (_, used) in self.values.values_mut() {
            *used = false;
        }
        self.limit = MOST_KEPT.max(self.values.len() * 2);
        gone
    }
}

/// A block highlighted: its path and code, and its tokens.
type Highlighted = ((String, String), LineTokens);

/// What a block not highlighted yet draws with: plain text.
static PLAIN: LineTokens = Vec::new();

/// How many blocks' tokens are kept before those not used lately are let go (a page's blocks, an icon's examples).
const MOST_KEPT: usize = 256;

impl Highlights {
    pub fn new(wake: std::sync::Arc<dyn Fn() + Send + Sync>) -> Highlights {
        Highlights { wake, done: Default::default(), kept: Default::default(), asked: Default::default() }
    }

    /// `code`'s tokens as a file at `path` highlights, once they're ready (plain until then, its highlighting asked
    /// for off the window's thread).
    pub fn tokens(&mut self, path: &str, code: &str) -> &LineTokens {
        self.take_done();
        let key = (path.to_string(), code.to_string());
        if !self.kept.contains_key(&key) && self.asked.insert(key.clone()) {
            #[cfg(test)]
            ASKED_HERE.with(|n| n.set(n.get() + 1));
            let (done, wake, key) = (self.done.clone(), self.wake.clone(), key.clone());
            taskproxy::app::spawn_blocking(move || {
                let tokens = highlight(&key.0, &key.1);
                if let Ok(mut done) = done.lock() {
                    done.push((key, tokens));
                }
                wake();
            });
        }
        self.kept.get(&key).unwrap_or(&PLAIN)
    }

    /// Keeps the blocks highlighted since, forgetting those let go as asked, so they're asked again when drawn.
    fn take_done(&mut self) {
        let finished = self.done.lock().map(|mut d| std::mem::take(&mut *d)).unwrap_or_default();
        for (key, tokens) in finished {
            for gone in self.kept.insert(key, tokens) {
                self.asked.remove(&gone);
            }
        }
    }

    /// Whether every block asked for is highlighted.
    #[cfg(test)]
    pub fn ready(&mut self) -> bool {
        self.take_done();
        self.asked.iter().all(|k| self.kept.contains_key(k))
    }
}

/// The bar over a code block: `title` (none for "") and Copy at its left, named `copy_label` for a screen reader,
/// then whatever `more` draws (a Run button), and `language` in capitals at its right, all in the info colour's text
/// colour. True when Copy was clicked.
pub fn bar(ui: &mut Ui, title: &str, language: &str, copy_label: &str, more: impl FnOnce(&mut Ui)) -> bool {
    let theme = ui.theme().clone();
    let info = crate::widgets::color(ui, "info").unwrap_or(theme.accent);
    let ink = crate::widgets::offset(ui, "info").unwrap_or(Color::WHITE);
    let bar = ui.allocate(vec2(ui.available_width(), theme.row_height + 8.0));
    ui.paint_rect(bar, info, theme.radius);
    let tag = ui.layout_text(&language.to_uppercase(), theme.small_text_size, None);
    let tag_w = if language.is_empty() { 0.0 } else { tag.size.x + 14.0 };
    let inner = Rect::from_min_max(bar.min + vec2(crate::widgets::PADDING, 4.0), vec2((bar.max.x - tag_w).max(bar.min.x + 8.0), bar.max.y - 4.0));
    let mut row = ui.child_ui(inner, Direction::Horizontal { wrap: false });
    let side = theme.row_height;
    if !title.is_empty() {
        let room = (inner.width() - side - 8.0).max(0.0);
        let (g, cut) = row.layout_text_fitted(title, theme.text_size, room);
        let at = row.allocate(vec2(g.size.x, side));
        row.paint_galley(vec2(at.min.x, at.center().y - g.size.y / 2.0), &g, ink);
        let id = row.next_id();
        let r = row.interact(at, id, Sense::HOVER);
        row.access(&r, Role::Label, title);
        if cut {
            row.tooltip(&r, title);
        }
    }
    // Copy: Web UI's circle_copy, filled in three shades, in the bar's text colour
    let at = row.allocate(vec2(side, side));
    let id = row.next_id();
    let r = row.interact(at, id, Sense::CLICK);
    if r.hovered {
        row.paint_rect(at, ink.alpha(0.15), theme.radius);
        row.set_cursor_icon(CursorIcon::PointingHand);
    }
    crate::icons::paint(&mut row, "circle_copy|shade:tri|fill", at.expand(-(side * 0.12).round()), ink);
    row.access(&r, Role::Button, copy_label);
    row.tooltip(&r, "Copy Code");
    more(&mut row);
    drop(row);
    if !language.is_empty() {
        ui.paint_galley(vec2(bar.max.x - tag.size.x - 10.0, bar.center().y - tag.size.y / 2.0), &tag, ink);
    }
    r.clicked()
}

/// `code` in the theme's code box under a `bar`, in the code font, coloured by `tokens` (from `highlight`): all its
/// lines one text (selected, copied and read by a screen reader as one block, 2026-12-07: each line was a text of its
/// own), each line wrapped where it's wider than the box when `wrap` (Web UI's `pre-wrap`), or else the box scrolled
/// sideways when the longest is wider.
pub fn lines(ui: &mut Ui, code: &str, tokens: &LineTokens, wrap: bool) {
    let code_theme = ui.theme().code.clone();
    let font = ui.theme().code_font;
    // (Its text is made once for the code, its tokens and the theme's colours, not every frame)
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (code, tokens, wrap, font).hash(&mut h);
        for c in std::iter::once(&code_theme.text).chain(&code_theme.palette) {
            c.0.map(f32::to_bits).hash(&mut h);
        }
        h.finish()
    };
    let made = MADE.with(|made| {
        let mut made = made.borrow_mut();
        if let Some(lines) = made.get(&key) {
            return lines.clone();
        }
        let lines = std::rc::Rc::new(rich_lines(code, tokens, wrap, &code_theme, font));
        made.insert(key, lines.clone());
        lines
    });
    // (As wide as its longest line in the monospaced font, not laid out again each frame to know)
    let advance = ui.layout_text_in("M", font, ui.theme().text_size, None).size.x;
    let longest = code.split('\n').map(|l| l.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>()).max().unwrap_or(0);
    let content_w = (longest + 1) as f32 * advance;
    // (What a search found, marked: a copy, only while something is)
    let marked = crate::webui_md::found_now().and_then(|found| made.marked(&found));
    let shown = marked.as_ref().unwrap_or(made.as_ref());
    let (found, _) = ui.frame(code_theme.bg, 10.0, |ui| {
        if wrap {
            ui.rich_label(shown).found
        } else {
            ui.side_scroll_area("code", content_w, |ui| ui.rich_label(shown).found)
        }
    });
    if let Some(rect) = found {
        crate::webui_md::saw_found(rect);
    }
}

#[cfg(test)]
thread_local! {
    /// How many code blocks' lines were made on this thread, for tests that check it's not every frame.
    pub static LINES_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

thread_local! {
    /// Code blocks' lines as drawn, by what they're made from.
    static MADE: std::cell::RefCell<Kept<u64, std::rc::Rc<fabric_ui::widgets::RichText>>> = std::cell::RefCell::new(Kept::default());
}

/// `code`'s lines as one text, each coloured by its `tokens` in `font`.
fn rich_lines(code: &str, tokens: &LineTokens, wrap: bool, code_theme: &fabric_ui::widgets::CodeTheme, font: fabric_ui::FontId) -> fabric_ui::widgets::RichText {
    #[cfg(test)]
    LINES_MADE.with(|n| n.set(n.get() + 1));
    let all: Vec<&str> = if code.is_empty() { vec![""] } else { code.lines().collect() };
    let mut rich = fabric_ui::widgets::RichText::new();
    if !wrap {
        rich = rich.no_wrap();
    }
    for (n, line) in all.into_iter().enumerate() {
        if n > 0 {
            rich = rich.newline().font(font);
        }
        let utf16: Vec<u16> = line.encode_utf16().collect();
        let mut at = 0usize;
        for (len, class) in tokens.get(n).into_iter().flatten() {
            let end = (at + *len as usize).min(utf16.len());
            let color = if *class == 0 { code_theme.text } else { code_theme.palette.get(*class as usize - 1).copied().unwrap_or(code_theme.text) };
            rich = rich.text(String::from_utf16_lossy(&utf16[at..end])).color(color).font(font);
            at = end;
        }
        if at < utf16.len() {
            rich = rich.text(String::from_utf16_lossy(&utf16[at..])).color(code_theme.text).font(font);
        }
    }
    rich
}

/// The name a code block of `language` is highlighted as (its extension saying the language): PowerShell's names as
/// `.ps1`, and a language's name as the extension its files have (`rust` as `.rs`), since the highlighter knows
/// languages by their files' extensions (2026-12-07: a ```` ```rust ```` block was plain).
pub fn block_path(language: &str) -> String {
    let language = language.trim().to_lowercase();
    let ext = match language.as_str() {
        "pwsh" | "powershell" | "ps" | "ps1" => "ps1",
        "rust" => "rs",
        "python" | "py" => "py",
        "javascript" | "js" | "node" => "js",
        "typescript" | "ts" => "ts",
        "bash" | "shell" | "sh" | "zsh" | "console" => "sh",
        "csharp" | "c#" | "cs" => "cs",
        "fsharp" | "f#" => "fs",
        "cpp" | "c++" => "cpp",
        "golang" | "go" => "go",
        "ruby" | "rb" => "rb",
        "kotlin" | "kt" => "kt",
        "markdown" | "md" => "md",
        "yaml" | "yml" => "yaml",
        "dockerfile" | "docker" => "Dockerfile",
        "" => "txt",
        other => return format!("block.{other}"),
    };
    format!("block.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::Harness;

    #[test]
    fn a_code_block_names_its_title_and_copy_and_says_when_copy_is_clicked() {
        let mut h = Harness::new_state(
            |ui, copied: &mut usize| {
                if bar(ui, "Icon Code", "html", "Copy Icon Code", |_| {}) {
                    *copied += 1;
                }
                lines(ui, "<webui-icon icon=\"bell\"></webui-icon>", &highlight("code.html", "<webui-icon icon=\"bell\"></webui-icon>"), true);
            },
            0,
        );
        h.step();
        let made = LINES_MADE.with(|n| n.get());
        h.step();
        h.step();
        assert_eq!(LINES_MADE.with(|n| n.get()), made, "its lines are made once, not every frame");
        assert!(h.query(Role::Label, "Icon Code").is_some());
        h.click(Role::Button, "Copy Icon Code").step();
        assert_eq!(*h.state(), 1);
    }

    /// With more blocks drawn than are kept, those drawn stay kept and are highlighted, and their lines made, once:
    /// all were let go at once, and every block was highlighted and made again, waking the window, for good
    /// (2026-12-09).
    #[test]
    fn more_blocks_drawn_than_are_kept_are_highlighted_once() {
        let blocks: Vec<String> = (0..MOST_KEPT + 50).map(|n| format!("Write-Host {n}")).collect();
        let mut highlights = Highlights::new(std::sync::Arc::new(|| {}));
        let asked = ASKED_HERE.with(|n| n.get());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            for code in &blocks {
                highlights.tokens("block.ps1", code);
            }
            if highlights.ready() {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "never highlighted");
            std::thread::yield_now();
        }
        let shown = blocks.clone();
        let mut h = Harness::new(move |ui| {
            for code in &shown {
                let tokens = highlights.tokens("block.ps1", code);
                lines(ui, code, tokens, true);
            }
        });
        h.step();
        let made = LINES_MADE.with(|n| n.get());
        h.steps(3);
        assert_eq!(ASKED_HERE.with(|n| n.get()) - asked, blocks.len(), "each asked for once");
        assert_eq!(LINES_MADE.with(|n| n.get()), made, "lines made once");
        // What's drawn no longer is let go once others take its place
        let mut kept = Kept::default();
        for n in 0..MOST_KEPT + 1 {
            kept.insert(n, ());
        }
        for n in 0..10 {
            kept.get(&n);
        }
        for n in 1000..1000 + 2 * MOST_KEPT {
            kept.insert(n, ());
        }
        assert!(!kept.contains_key(&(MOST_KEPT / 2)), "let go once not used");
    }
}
