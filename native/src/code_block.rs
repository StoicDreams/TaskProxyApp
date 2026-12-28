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
    /// By `block_key`: a block's path and code hashed, so finding one a frame copies nothing.
    kept: Kept<u64, LineTokens>,
    asked: std::collections::HashSet<u64>,
}

/// A block's path and code, hashed, which its tokens are kept by.
fn block_key(path: &str, code: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (path, code).hash(&mut h);
    h.finish()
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

/// A block highlighted: its key (`block_key`), and its tokens.
type Highlighted = (u64, LineTokens);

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
        // (Drawn every frame: the text is copied only to be highlighted, once)
        let key = block_key(path, code);
        if !self.kept.contains_key(&key) && self.asked.insert(key) {
            #[cfg(test)]
            ASKED_HERE.with(|n| n.set(n.get() + 1));
            let (done, wake, path, code) = (self.done.clone(), self.wake.clone(), path.to_string(), code.to_string());
            taskproxy::app::spawn_blocking(move || {
                let tokens = highlight(&path, &code);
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
    bar_with(ui, title, language, Some(copy_label), None, more).0
}

/// What the label at a bar's right does when it's clicked (a PowerShell block's PWSH converts it to Proxy Terminal):
/// its name for a screen reader, its tooltip, and whether it can be clicked now.
pub struct TagAction<'a> {
    pub name: &'a str,
    pub tip: &'a str,
    pub enabled: bool,
}

/// `bar`, with Copy only when `copy_label` names it, and its label (`language`, in capitals) clicked as `action` says,
/// with a pointing hand over it, when there's one: (Copy clicked, the label clicked).
pub fn bar_with(ui: &mut Ui, title: &str, language: &str, copy_label: Option<&str>, action: Option<TagAction>, more: impl FnOnce(&mut Ui)) -> (bool, bool) {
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
    let mut copied = false;
    if let Some(copy_label) = copy_label {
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
        copied = r.clicked();
    }
    more(&mut row);
    drop(row);
    let mut tag_ink = ink;
    let plain = action.is_none();
    let mut tagged = false;
    if let (Some(action), false) = (action, language.is_empty()) {
        let at = Rect::from_min_max(vec2(bar.max.x - tag.size.x - 14.0, bar.min.y + 2.0), vec2(bar.max.x - 6.0, bar.max.y - 2.0));
        let r = ui.add_enabled(action.enabled, |ui| {
            let id = ui.next_id();
            ui.interact(at, id, Sense::CLICK)
        });
        if r.hovered && action.enabled {
            ui.paint_rect(at, ink.alpha(0.15), theme.radius);
            ui.set_cursor_icon(CursorIcon::PointingHand);
        }
        if !action.enabled {
            tag_ink = ink.alpha(0.55);
        }
        ui.access(&r, Role::Button, action.name);
        ui.tooltip(&r, action.tip);
        tagged = r.clicked();
    }
    // (Read by a screen reader too, where it isn't a button named for what it does)
    if plain && !language.is_empty() {
        let at = Rect::from_min_max(vec2(bar.max.x - tag.size.x - 10.0, bar.min.y), bar.max);
        let id = ui.next_id();
        let r = ui.interact(at, id, Sense::HOVER);
        ui.access(&r, Role::Label, language);
    }
    if !language.is_empty() {
        ui.paint_galley(vec2(bar.max.x - tag.size.x - 10.0, bar.center().y - tag.size.y / 2.0), &tag, tag_ink);
    }
    (copied, tagged)
}

/// A word on a bar (`bar_with`'s `more`), in capitals as the bar's label is and in its colour, clicked as a button
/// named `name` with a pointing hand over it (a conversion's CANCEL).
pub fn bar_button(row: &mut Ui, text: &str, name: &str, tip: &str) -> bool {
    let theme = row.theme().clone();
    let ink = crate::widgets::offset(row, "info").unwrap_or(Color::WHITE);
    let g = row.layout_text(&text.to_uppercase(), theme.small_text_size, None);
    let at = row.allocate(vec2(g.size.x + 8.0, theme.row_height));
    let id = row.next_id();
    let r = row.interact(at, id, Sense::CLICK);
    if r.hovered {
        row.paint_rect(at, ink.alpha(0.15), theme.radius);
        row.set_cursor_icon(CursorIcon::PointingHand);
    }
    row.paint_galley(vec2(at.min.x + 4.0, at.center().y - g.size.y / 2.0), &g, ink);
    row.access(&r, Role::Button, name);
    row.tooltip(&r, tip);
    r.clicked()
}

/// `code` in the theme's code box under a `bar`, in the code font, coloured by `tokens` (from `highlight`): all its
/// lines one text (selected, copied and read by a screen reader as one block, 2026-12-07: each line was a text of its
/// own), each line wrapped where it's wider than the box (Web UI's `pre-wrap`), never scrolled sideways (2026-12-10:
/// pages' blocks scrolled sideways).
pub fn lines(ui: &mut Ui, code: &str, tokens: &LineTokens) {
    let code_theme = ui.theme().code.clone();
    let font = ui.theme().code_font;
    // (Its text is made once for the code, its tokens and the theme's colours, not every frame)
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (code, tokens, font).hash(&mut h);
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
        let lines = std::rc::Rc::new(rich_lines(code, tokens, &code_theme, font));
        made.insert(key, lines.clone());
        lines
    });
    // (What a search found, marked: a copy, only while something is)
    let marked = crate::webui_md::found_now().and_then(|found| made.marked(&found));
    let shown = marked.as_ref().unwrap_or(made.as_ref());
    let (found, _) = ui.frame(code_theme.bg, 10.0, |ui| ui.rich_label(shown).found);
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
fn rich_lines(code: &str, tokens: &LineTokens, code_theme: &fabric_ui::widgets::CodeTheme, font: fabric_ui::FontId) -> fabric_ui::widgets::RichText {
    #[cfg(test)]
    LINES_MADE.with(|n| n.set(n.get() + 1));
    let all: Vec<&str> = if code.is_empty() { vec![""] } else { code.lines().collect() };
    let mut rich = fabric_ui::widgets::RichText::new();
    for (n, line) in all.into_iter().enumerate() {
        if n > 0 {
            rich = rich.newline().font(font);
        }
        let utf16: Vec<u16> = line.encode_utf16().collect();
        let mut at = 0usize;
        for (len, class) in tokens.get(n).into_iter().flatten() {
            let end = (at + *len as usize).min(utf16.len());
            let color = code_theme.class_color(*class);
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
    /// Each run of a code block is drawn in its own class's colour, as the editor draws it: the palette's first colour
    /// is plain text's, so reading one before gave comments the text colour and strings the comments', 2026-12-11.
    #[test]
    fn a_blocks_runs_are_drawn_in_their_own_classes_colours() {
        use fabric_ui::widgets::{CodeTheme, code_class};
        let theme = CodeTheme::dark();
        let tokens = vec![vec![(5, code_class("comment")), (1, 0), (3, code_class("string"))]];
        let lines = super::rich_lines("// hi \"x\"", &tokens, &theme, fabric_ui::FontId::default());
        let colors: Vec<_> = lines.spans.iter().map(|s| s.color).collect();
        assert_eq!(colors, vec![Some(theme.class_color(code_class("comment"))), Some(theme.text), Some(theme.class_color(code_class("string")))]);
    }

    #[test]
    fn a_proxsh_block_is_highlighted_as_proxy_terminals_language() {
        // (Before, a proxy block was named block.proxy, which no syntax has, and showed plain)
        assert_eq!(super::block_path("proxsh"), "block.proxsh");
        assert_eq!(super::block_path("PROXSH"), "block.proxsh");
        assert_eq!(super::block_path("pwsh"), "block.ps1");
    }

    use super::*;
    use fabric_ui::Harness;

    #[test]
    fn a_code_block_names_its_title_and_copy_and_says_when_copy_is_clicked() {
        let mut h = Harness::new_state(
            |ui, copied: &mut usize| {
                if bar(ui, "Icon Code", "html", "Copy Icon Code", |_| {}) {
                    *copied += 1;
                }
                lines(ui, "<webui-icon icon=\"bell\"></webui-icon>", &highlight("code.html", "<webui-icon icon=\"bell\"></webui-icon>"));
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

    /// A line longer than the block is wide wraps inside it, every block's, and nothing scrolls sideways (pages'
    /// blocks scrolled sideways, hiding their lines' ends, 2026-12-10).
    #[test]
    fn a_line_wider_than_the_block_wraps_inside_it() {
        let code = format!("if ($LASTEXITCODE -ne 0) {{ throw \"{} failed\" }}", "cargo test --workspace ".repeat(20));
        let room = std::rc::Rc::new(std::cell::Cell::new(0.0f32));
        let seen = room.clone();
        let shown = code.clone();
        let mut h = Harness::new(move |ui| {
            seen.set(ui.max_rect().max.x);
            lines(ui, &shown, &highlight("block.ps1", &shown));
        });
        h.step();
        let node = h.get(Role::Paragraph, &code);
        assert!(node.rect.max.x <= room.get() + 0.5, "inside the block: {:?}, room to {}", node.rect, room.get());
    }

    /// A bar's label clicked when it has an action, never while that's off; without Copy named there's no Copy.
    #[test]
    fn a_bars_label_is_clicked_when_it_has_an_action_and_never_while_off() {
        let mut h = Harness::new_state(
            |ui, clicked: &mut Vec<&str>| {
                let (_, on) = bar_with(ui, "", "pwsh", Some("Copy code"), Some(TagAction { name: "Convert to Proxy Terminal", tip: "Convert to Proxy Terminal", enabled: true }), |_| {});
                let (_, off) = bar_with(ui, "", "convert to proxy", None, Some(TagAction { name: "Convert to Proxy", tip: "Convert the block to Proxy Terminal", enabled: false }), |_| {});
                clicked.extend(on.then_some("convert").into_iter().chain(off.then_some("save")));
            },
            Vec::new(),
        );
        h.step();
        assert_eq!(h.all(Role::Button).iter().filter(|b| b.label == "Copy code").count(), 1, "one Copy: {}", h.tree().dump());
        assert!(h.query(Role::Button, "Convert to Proxy").is_some_and(|b| b.disabled));
        h.click(Role::Button, "Convert to Proxy Terminal").step();
        h.click(Role::Button, "Convert to Proxy").step();
        assert_eq!(*h.state(), ["convert"]);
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
                lines(ui, code, tokens);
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
