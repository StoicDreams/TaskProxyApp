//! Web UI's icon search (`webui-icon-search`), as the favorites' and Nav Manager's icon
//! picker show it: the icon chosen drawn large, its look (theme colour, shape, stroke, shade, rotation, and the
//! Emojis, Backing, Sharp, Fill, Bordered, Ban and Inverted switches), the code for it to copy, and every icon (or
//! emoji) the search finds, a page at a time.

use fabric_ui::{Color, Rect, Response, Role, Sense, Ui, vec2};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;

/// The theme colours offered, as the web search names them (value, label).
pub const THEMES: [(&str, &str); 14] = [
    ("", "None"), ("black", "Black"), ("white", "White"), ("title", "Title"), ("primary", "Primary"), ("secondary", "Secondary"),
    ("tertiary", "Tertiary"), ("info", "info"), ("success", "success"), ("warning", "warning"), ("danger", "danger"),
    ("active", "Active"), ("button", "Button"), ("action", "Action"),
];
pub const SHAPES: [(&str, &str); 17] = [
    ("", "Square"), ("circle", "Circle"), ("badge", "Badge"), ("octo", "Octogon"), ("triangle", "Triangle"), ("shield", "Shield"),
    ("heart", "Heart"), ("gear", "Gear"), ("cloud", "Cloud"), ("file", "File"), ("book", "Book"), ("calendar", "Calendar"),
    ("chart", "Chart"), ("note", "Note"), ("scroll", "Scroll"), ("window", "Window"), ("tv", "TV"),
];
pub const STROKES: [(&str, &str); 3] = [("thin", "Thin"), ("", "Regular"), ("thick", "Thick")];
pub const SHADES: [(&str, &str); 3] = [("", "Regular"), ("duo", "Duo"), ("tri", "Trio")];
/// The switches, in the order the web search shows them (Emojis first, which switches what's searched).
pub const SWITCHES: [&str; 6] = ["backing", "sharp", "fill", "bordered", "ban", "inverted"];
const PER_PAGE: usize = 20;

/// Small words a search passes over, as the web one does.
const STOP_WORDS: [&str; 13] = ["a", "an", "the", "and", "or", "of", "to", "for", "my", "your", "our", "us", "with"];

/// A word as its singular, so "reports" finds "report", as the web search reads it.
pub fn singular(word: &str) -> String {
    if word.len() < 4 || word.ends_with("ss") {
        return word.to_string();
    }
    if let Some(stem) = word.strip_suffix("ies") {
        return format!("{stem}y");
    }
    for ending in ["xes", "ches", "shes", "sses"] {
        if word.ends_with(ending) {
            return word[..word.len() - 2].to_string();
        }
    }
    word.strip_suffix('s').unwrap_or(word).to_string()
}

/// The icons a search finds: every word (and its singular) in the icon's name or words, small words passed over
/// unless they're all there is.
pub fn search<'a>(list: &'a [(String, String)], filter: &str) -> Vec<&'a (String, String)> {
    let filter = filter.trim().to_lowercase();
    let words: Vec<&str> = filter.split(|c: char| c.is_whitespace() || c == '-' || c == '_').filter(|w| !w.is_empty()).collect();
    let kept: Vec<&str> = words.iter().copied().filter(|w| !STOP_WORDS.contains(w)).collect();
    let words: Vec<(String, String)> = (if kept.is_empty() { words } else { kept }).iter().map(|w| (w.to_string(), singular(w))).collect();
    list.iter()
        .filter(|(name, tags)| {
            let text = format!("{} {}", name.replace(['-', '_'], " "), tags).to_lowercase();
            words.iter().all(|(word, single)| text.contains(word.as_str()) || text.contains(single.as_str()))
        })
        .collect()
}

/// The icon's look chosen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub theme: usize,
    pub shape: usize,
    pub stroke: usize,
    pub shade: usize,
    pub rotate: i32,
    pub switches: [bool; 6],
}

impl Default for IconSearch {
    fn default() -> Self {
        IconSearch::empty()
    }
}

impl Look {
    fn new() -> Look {
        Look { stroke: 1, ..Look::default() }
    }

    /// The attributes it sets, in order, as `name` or `name:value`.
    fn attributes(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (value, name) in [(THEMES[self.theme].0, "theme"), (STROKES[self.stroke].0, "stroke"), (SHADES[self.shade].0, "shade")] {
            if !value.is_empty() {
                out.push(format!("{name}:{value}"));
            }
        }
        if self.rotate > 0 {
            out.push(format!("rotate:{}", self.rotate));
        }
        for (on, name) in self.switches.iter().zip(SWITCHES) {
            if *on {
                out.push(name.to_string());
            }
        }
        out
    }

    /// `name` with this look, piped: `circle_bell|theme:info|fill`.
    pub fn piped(&self, name: &str) -> String {
        let shape = SHAPES[self.shape].0;
        let mut parts = vec![if shape.is_empty() || name.starts_with("emoji-") { name.to_string() } else { format!("{shape}_{name}") }];
        parts.extend(self.attributes());
        parts.join("|")
    }

    /// `name` with this look as a `webui-icon` element.
    pub fn html(&self, name: &str) -> String {
        let shape = SHAPES[self.shape].0;
        let shaped = if shape.is_empty() { name.to_string() } else { format!("{shape}_{name}") };
        let attrs: String = self
            .attributes()
            .iter()
            .map(|a| match a.split_once(':') {
                Some((k, v)) => format!(r#" {k}="{v}""#),
                None => format!(" {a}"),
            })
            .collect();
        format!(r#"<webui-icon icon="{shaped}"{attrs}></webui-icon>"#)
    }
}

/// Names and what they show: icons, or emojis and their characters.
type Listing = Vec<(String, String)>;

/// What a search found, shared with each frame that draws it.
type Found = std::rc::Rc<Listing>;

/// A row of the look: its label, its options (value, name), and which part of the look it is.
type LookRow = (&'static str, &'static [(&'static str, &'static str)], usize);

/// The flags, as the web search shows them: Emojis (which switches what's searched), then the switches.
const FLAGS: [&str; 7] = ["Emojis", "Backing", "Sharp", "Fill", "Bordered", "Ban", "Inverted"];
/// A label's least width before a switch, so the switches line up (Web UI's 4.5rem).
const LABEL_W: f32 = 72.0;
/// The icon tiles' least size (Web UI's grid's `width` and `height`), the gap between them, and their icon's width.
const TILE: f32 = 100.0;
const TILE_GAP: f32 = 1.0;
const TILE_ICON: f32 = 32.0;

pub struct IconSearch {
    app: Option<AppCtx>,
    inbox: Arc<Mutex<Vec<Result<Listing, String>>>>,
    /// The emojis found, each with the search it was asked for.
    emoji_inbox: Arc<Mutex<Vec<(String, Listing)>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    list: Option<Result<Vec<(String, String)>, String>>,
    asked: bool,
    pub query: String,
    pub emojis: bool,
    /// The emojis the last search asked for found (none kept for an older one).
    emoji_found: Option<(String, Found)>,
    emoji_asked: String,
    /// The pages of what's found, as Web UI's pagination with three page numbers, looping.
    pub pages: fabric_ui::Pagination,
    pub current: Option<String>,
    pub look: Look,
    /// The code blocks' highlighting, by their code.
    highlights: crate::code_block::Highlights,
    /// How tall the preview and look's grid was last drawn, to draw its back before what's on it.
    top_h: f32,
    /// The text last copied (what `copy_text` was sent).
    pub copied: Option<String>,
    /// The icons the search found, by the search they were found for, until it or the list changes.
    icons_found: Option<(String, Found)>,
}

#[cfg(test)]
thread_local! {
    /// How many times the icons were searched on this thread, for tests that check a search is kept.
    pub static SEARCHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl IconSearch {
    fn empty() -> IconSearch {
        IconSearch {
            app: None,
            inbox: Arc::default(),
            emoji_inbox: Arc::default(),
            wake: Arc::new(|| {}),
            list: None,
            asked: false,
            query: String::new(),
            emojis: false,
            emoji_found: None,
            emoji_asked: String::new(),
            pages: fabric_ui::Pagination { per_page: PER_PAGE, max_pages: 3, looped: true, ..fabric_ui::Pagination::default() },
            current: None,
            look: Look::new(),
            highlights: crate::code_block::Highlights::new(Arc::new(|| {})),
            top_h: 0.0,
            copied: None,
            icons_found: None,
        }
    }

    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> IconSearch {
        IconSearch { app: Some(app), highlights: crate::code_block::Highlights::new(wake.clone()), wake, ..IconSearch::empty() }
    }

    /// The icon chosen with its look, piped, as the search's `icon-update` gives it.
    pub fn piped(&self) -> Option<String> {
        self.current.as_ref().map(|name| self.look.piped(name))
    }

    /// Shows `piped` (an icon's piped form) as the one chosen, its look read from it.
    pub fn set(&mut self, piped: &str) {
        let spec = fabric_ui::IconSpec::parse(piped);
        let s = &spec.style;
        let find = |list: &[(&str, &str)], value: &str| list.iter().position(|(v, _)| *v == value).unwrap_or(0);
        self.look = Look::new();
        self.look.theme = find(&THEMES, s.theme.as_deref().unwrap_or_default());
        let shape_name = piped.split('|').next().unwrap_or_default();
        let shape = SHAPES.iter().position(|(v, _)| !v.is_empty() && (shape_name.starts_with(&format!("{v}_")) || shape_name.ends_with(&format!("_{v}")))).unwrap_or(0);
        self.look.shape = shape;
        self.look.stroke = match s.stroke {
            Some(w) if w <= 5.0 => 0,
            Some(w) if w >= 15.0 => 2,
            _ => 1,
        };
        self.look.shade = match s.shade {
            fabric_ui::ShadeMix::Duo => 1,
            fabric_ui::ShadeMix::Tri => 2,
            _ => 0,
        };
        self.look.rotate = s.rotate as i32;
        self.look.switches = [s.backing, piped.contains("|sharp"), s.fill, s.bordered, s.ban, s.inverted];
        self.current = Some(spec.name);
    }

    fn take_incoming(&mut self) {
        if let Some(list) = self.inbox.lock().ok().and_then(|mut i| i.pop()) {
            self.list = Some(list);
            self.icons_found = None;
        }
        // (Only the answer for the search asked last: an older one landing after it was shown in its place, found
        // nothing for the search typed, and that search was never asked again)
        for (query, list) in self.emoji_inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default() {
            if query == self.emoji_asked {
                self.emoji_found = Some((query, std::rc::Rc::new(list)));
            }
        }
        if !self.asked
            && let Some(app) = self.app.clone()
        {
            self.asked = true;
            let (inbox, wake) = (self.inbox.clone(), self.wake.clone());
            taskproxy::app::spawn(async move {
                let list = taskproxy::services::web_icons::icon_list(&app).await;
                if let Ok(mut i) = inbox.lock() {
                    i.push(list);
                }
                wake();
            });
        }
    }

    /// Asks for the emojis the search finds (by the services' emoji search, as the web one asks).
    fn ask_emojis(&mut self) {
        if self.emoji_asked == self.query {
            return;
        }
        self.emoji_asked = self.query.clone();
        let Some(app) = self.app.clone() else { return };
        let (inbox, wake, query) = (self.emoji_inbox.clone(), self.wake.clone(), self.query.clone());
        taskproxy::app::spawn(async move {
            let found = match taskproxy::commands::Args::new(json!({ "query": query })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "search_emojis", args).await.unwrap_or(Value::Null),
                Err(_) => Value::Null,
            };
            let list = found
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter_map(|item| {
                    let key = item["emoji"].as_str()?;
                    Some((format!("emoji-{}", key.replace([' ', '-'], "_").to_lowercase()), item["name"].as_str().unwrap_or(key).to_string()))
                })
                .collect();
            if let Ok(mut i) = inbox.lock() {
                i.push((query, list));
            }
            wake();
        });
    }

    /// What the search finds now: each icon's name and what's shown under it (an icon's name with spaces for its
    /// dashes, as the web search shows it).
    fn found(&mut self) -> Found {
        if self.emojis {
            if self.query.trim().is_empty() {
                return std::rc::Rc::default();
            }
            self.ask_emojis();
            return self.emoji_found.as_ref().filter(|(q, _)| *q == self.query).map(|(_, l)| l.clone()).unwrap_or_default();
        }
        // (Searched again only when the search changes: the list has thousands of icons, and this runs every frame)
        if let Some((query, found)) = &self.icons_found
            && *query == self.query
        {
            return found.clone();
        }
        let Some(Ok(list)) = &self.list else { return std::rc::Rc::default() };
        #[cfg(test)]
        SEARCHED.with(|n| n.set(n.get() + 1));
        let found: Found = std::rc::Rc::new(search(list, &self.query).into_iter().map(|(n, _)| (n.clone(), n.split(['-', '_']).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "))).collect());
        self.icons_found = Some((self.query.clone(), found.clone()));
        found
    }

    /// Copies `text`, as the code blocks' Copy does.
    fn copy(&mut self, text: String) {
        self.copied = Some(text.clone());
        if let Some(app) = self.app.clone() {
            taskproxy::app::spawn(async move {
                if let Ok(args) = taskproxy::commands::Args::new(json!({ "text": text })) {
                    let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "copy_text", args).await;
                }
            });
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.take_incoming();
        let theme = ui.theme().clone();
        let found = self.found();
        if self.pages.total != found.len() {
            self.pages.total = found.len();
            self.pages.page = self.pages.page.clamp(1, self.pages.page_count().max(1));
        }
        if self.current.is_none()
            && let Some((first, _)) = found.get(self.pages.range().start)
        {
            self.current = Some(first.clone());
        }
        let pad = crate::widgets::PADDING;
        // The icon chosen, large, beside its look, as Web UI's grid of two columns on the background colour
        let width = ui.available_width();
        let col = ((width - pad) / 2.0).max(0.0);
        let top = ui.cursor();
        let back = crate::widgets::color(ui, "background").unwrap_or(theme.panel_bg).lerp(Color::WHITE, 0.1);
        if self.top_h > 0.0 {
            ui.paint_rect(Rect::from_min_size(top, vec2(width, self.top_h)), back, 0.0);
        }
        let right = Rect::from_min_size(vec2(top.x + col + pad, top.y), vec2(col, 1e5));
        let used = {
            let mut column = ui.child_ui(right, fabric_ui::Direction::Vertical);
            self.look_ui(&mut column);
            column.used_rect()
        };
        let h = (used.max.y - top.y).max(0.0);
        self.top_h = h;
        let side = (col * 0.5).min(300.0);
        let preview = Rect::from_min_size(vec2(top.x + (col - side) / 2.0, top.y + ((h - side) / 2.0).max(0.0)), vec2(side, side));
        if let Some(spec) = self.piped() {
            crate::icons::paint(ui, &spec, preview, crate::widgets::text_on(back));
        }
        ui.allocate(vec2(width, h.max(side)));
        // What to search for, its pages, and what it finds
        ui.horizontal(|ui| {
            let g = ui.layout_text("Search / Filter Icons", theme.text_size * 0.9, None);
            let at = ui.allocate(vec2(g.size.x + pad, theme.row_height));
            ui.paint_galley(vec2(at.min.x + pad, at.center().y - g.size.y / 2.0), &g, theme.text);
            let r = ui.vertical(|ui| ui.text_edit(&mut self.query, "menu"));
            if let Some(node) = ui.access_get(r.id) {
                node.label = "Search / Filter Icons".into();
            }
            if r.changed() {
                self.pages.page = 1;
                self.current = None;
            }
        });
        if ui.pagination(&mut self.pages).changed() {
            // (Each page shows its first icon, as the web search does)
            self.current = found.get(self.pages.range().start).map(|(n, _)| n.clone());
        }
        match &self.list {
            None if !self.emojis => {
                ui.weak("Reading the icons…");
            }
            Some(Err(err)) if !self.emojis => {
                crate::widgets::alert(ui, err, "warning", false);
            }
            _ => {}
        }
        let shown: Vec<(String, String)> = found[self.pages.range()].to_vec();
        self.tiles_ui(ui, &shown);
    }

    /// The look: "Icon Search", the flags, the theme, shape, stroke and shade switches (each option the icon drawn
    /// with it), rotation, and the code for the icon.
    fn look_ui(&mut self, ui: &mut Ui) {
        let theme = ui.theme().clone();
        strong(ui, "Icon Search", 0.0);
        // The flags, wrapping, a little apart
        let saved = ui.theme().item_spacing;
        ui.ctx().theme.item_spacing = vec2(5.0, 5.0);
        ui.horizontal_wrapped(|ui| {
            strong(ui, "Flags:", 0.0);
            for (at, name) in FLAGS.iter().enumerate() {
                if at == 0 {
                    let mut emojis = self.emojis;
                    if flag(ui, name, &mut emojis).changed() {
                        self.emojis = emojis;
                        self.pages.page = 1;
                        self.current = None;
                    }
                } else {
                    flag(ui, name, &mut self.look.switches[at - 1]);
                }
            }
        });
        ui.ctx().theme.item_spacing = saved;
        let icon = self.current.clone().unwrap_or_else(|| "star".to_string());
        let size = vec2((theme.text_size * 2.2).round(), (theme.text_size * 2.0).round());
        let rows: [LookRow; 4] = [("Icon Theme", &THEMES, 0), ("Shape", &SHAPES, 1), ("Stroke", &STROKES, 2), ("Shade", &SHADES, 3)];
        for (label, options, kind) in rows {
            let specs: Vec<String> = options
                .iter()
                .map(|(value, _)| match kind {
                    0 => format!("{icon}|fill{}", if value.is_empty() { String::new() } else { format!("|theme:{value}") }),
                    1 => format!("{}_{icon}|bordered", if value.is_empty() { "square" } else { value }),
                    2 => format!("{icon}{}", if value.is_empty() { String::new() } else { format!("|stroke:{value}") }),
                    _ => format!("{icon}|fill{}", if value.is_empty() { String::new() } else { format!("|shade:{value}") }),
                })
                .collect();
            let names: Vec<&str> = options.iter().map(|(_, n)| *n).collect();
            let selected = match kind {
                0 => &mut self.look.theme,
                1 => &mut self.look.shape,
                2 => &mut self.look.stroke,
                _ => &mut self.look.shade,
            };
            ui.horizontal(|ui| {
                strong(ui, &format!("{label}:"), LABEL_W);
                ui.vertical(|ui| {
                    ui.segmented_pictures(label, selected, &names, size, |ui, i, rect, ink| crate::icons::paint(ui, &specs[i], rect, ink));
                });
            });
        }
        // Rotation, a step of 15 degrees either way, looping, round a slider filling the row
        ui.horizontal(|ui| {
            if crate::widgets::icon_only_button(ui, "undo", "Rotate left 15 degrees", "").clicked() {
                let r = self.look.rotate;
                let next = if r % 15 == 0 { r - 15 } else { (r / 15) * 15 };
                self.look.rotate = next.rem_euclid(360);
            }
            ui.label("Rotation");
            let button_w = theme.row_height.max(theme.text_size + theme.button_padding.y * 2.0);
            let value_w = ui.layout_text("355", theme.text_size, None).size.x;
            let w = ui.available_width() - value_w - button_w - theme.item_spacing.x * 2.0 - 1.0;
            let mut r = self.look.rotate as f32;
            if ui.range_slider(&mut r, 0.0..=355.0, 5.0, w, "Rotation").changed() {
                self.look.rotate = r as i32;
            }
            let g = ui.layout_text(&self.look.rotate.to_string(), theme.text_size, None);
            let at = ui.allocate(vec2(value_w, theme.row_height));
            ui.paint_galley(vec2(at.max.x - g.size.x, at.center().y - g.size.y / 2.0), &g, theme.text);
            if crate::widgets::icon_only_button(ui, "undo|flip", "Rotate right 15 degrees", "").clicked() {
                self.look.rotate = ((self.look.rotate / 15) * 15 + 15).rem_euclid(360);
            }
        });
        // The code, as Web UI's code blocks
        let Some(name) = self.current.clone() else { return };
        let piped = self.look.piped(&name);
        let blocks = [
            ("Icon Code", "Copy Icon Code", self.look.html(&name)),
            ("", "", String::new()),
            ("Icon Code Piped", "Copy Icon Code Piped", format!(r#"<webui-icon icon="{piped}"></webui-icon>"#)),
            ("Icon Code Piped", "Copy piped value", piped),
        ];
        for (title, copy_label, code) in blocks {
            if title.is_empty() {
                ui.wrapped_label("Icon components also accept pipe delimited configurations, useful when passing icon data to parent components that pass icon values to child webui-icon components.");
                continue;
            }
            if crate::code_block::bar(ui, title, "html", copy_label, |_| {}) {
                self.copy(code.clone());
            }
            let tokens = self.highlights.tokens("code.html", &code);
            crate::code_block::lines(ui, &code, tokens);
        }
    }

    /// What's found on this page, as Web UI's grid of tiles on white: each the icon above its name, choosing it when
    /// clicked.
    fn tiles_ui(&mut self, ui: &mut Ui, shown: &[(String, String)]) {
        if shown.is_empty() {
            return;
        }
        let theme = ui.theme().clone();
        let width = ui.available_width();
        let columns = (((width + TILE_GAP) / (TILE + TILE_GAP)).floor() as usize).max(1);
        let tile_w = ((width - TILE_GAP * (columns - 1) as f32) / columns as f32).max(TILE.min(width));
        let ink = crate::widgets::text_on(Color::WHITE);
        let top = ui.cursor();
        // Each row as tall as its tallest name needs, at least a tile's height
        let galleys: Vec<_> = shown.iter().map(|(_, label)| ui.layout_text(label, theme.text_size, Some(tile_w - 4.0))).collect();
        let heights: Vec<f32> = galleys.chunks(columns).map(|row| row.iter().map(|g| TILE_ICON + 4.0 + g.size.y).fold(TILE, f32::max)).collect();
        let total_h = heights.iter().sum::<f32>() + TILE_GAP * (heights.len().saturating_sub(1)) as f32;
        ui.paint_rect(Rect::from_min_size(top, vec2(width, total_h)), Color::WHITE, 0.0);
        let mut y = top.y;
        for (row, (items, h)) in shown.chunks(columns).zip(&heights).enumerate() {
            for (col, (name, label)) in items.iter().enumerate() {
                let rect = Rect::from_min_size(vec2(top.x + col as f32 * (tile_w + TILE_GAP), y), vec2(tile_w, *h));
                let id = ui.make_id(("icon", name));
                let r = ui.interact(rect, id, Sense::CLICK);
                if r.hovered {
                    ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
                }
                if r.has_focus {
                    ui.paint_stroke(rect.expand(-2.0), ink, theme.radius, 2.0);
                }
                let icon = Rect::from_min_size(vec2(rect.center().x - TILE_ICON / 2.0, rect.min.y), vec2(TILE_ICON, TILE_ICON));
                crate::icons::paint(ui, &self.look.piped(name), icon, ink);
                let g = &galleys[row * columns + col];
                ui.paint_galley(vec2(rect.center().x - g.size.x / 2.0, icon.max.y + 4.0), g, ink);
                let chosen = self.current.as_deref() == Some(name.as_str());
                ui.access(&r, Role::Button, label).selected = Some(chosen);
                if r.clicked() {
                    self.current = Some(name.clone());
                }
            }
            y += h + TILE_GAP;
        }
        ui.allocate(vec2(width, total_h));
    }
}

/// `text` in bold (Web UI's `h6`), at least `min_w` wide.
fn strong(ui: &mut Ui, text: &str, min_w: f32) -> Response {
    let t = ui.theme().clone();
    let galley = ui.layout_text(text, t.text_size, None);
    let rect = ui.allocate(vec2((galley.size.x + 1.0).max(min_w), t.row_height.max(galley.size.y)));
    let at = vec2(rect.min.x, rect.center().y - galley.size.y / 2.0);
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::HOVER);
    let selected = ui.select_painted(&r, at, &galley, text);
    // (Drawn twice, a little apart, as the default font has no bold face)
    ui.paint_galley(at, &galley, t.strong_text);
    ui.paint_galley(at + vec2(0.6, 0.0), &galley, t.strong_text);
    let node = ui.access(&r, Role::Heading, text);
    node.level = Some(6);
    node.text_selection = selected;
    r
}

/// A flag as Web UI's `webui-toggle-icon` draws one: a rounded button, its name then a toggle icon (on, filled, in
/// the success colour; off in the shade colour), titled "Enable …" or "Disable …". Flips `on` when clicked.
fn flag(ui: &mut Ui, name: &str, on: &mut bool) -> Response {
    let t = ui.theme().clone();
    let bg = if *on {
        crate::widgets::filled(ui, "success").map_or(t.accent, |f| f.0)
    } else {
        // Web UI's shade: the page's colour, a fifth of the way to the title colour
        let page = crate::widgets::color(ui, "background").unwrap_or(t.panel_bg);
        page.lerp(crate::widgets::color(ui, "title").unwrap_or(t.header_bg), 0.2)
    };
    let ink = if *on { crate::widgets::offset(ui, "success").unwrap_or(Color::WHITE) } else { crate::widgets::text_on(bg) };
    let galley = ui.layout_text(name, t.text_size, None);
    let icon = (t.text_size * 1.25).round();
    let pad = crate::widgets::PADDING;
    let h = (t.text_size * 1.5).round();
    let rect = ui.allocate(vec2(pad + galley.size.x + pad + icon + pad, h));
    let id = ui.next_id();
    let mut r = ui.interact(rect, id, Sense::CLICK);
    if r.clicked() {
        *on = !*on;
        r.changed = true;
    }
    ui.paint_rect(rect, if r.hovered { bg.lerp(Color::WHITE, 0.08) } else { bg }, h / 2.0);
    if r.has_focus {
        ui.paint_stroke(rect.expand(2.0), t.text, h / 2.0 + 2.0, 2.0);
    }
    ui.paint_galley(vec2(rect.min.x + pad, rect.center().y - galley.size.y / 2.0), &galley, ink);
    let spec = if *on { "toggle-on|fill" } else { "toggle-off" };
    crate::icons::paint(ui, spec, Rect::from_min_size(vec2(rect.max.x - pad - icon, rect.center().y - icon / 2.0), vec2(icon, icon)), ink);
    if r.hovered {
        ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
    }
    ui.access(&r, Role::Switch, name).toggled = Some((*on).into());
    ui.tooltip(&r, &format!("{} {name}", if *on { "Disable" } else { "Enable" }));
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<(String, String)> {
        [("bell", "alert notification"), ("chart-bar", "report graph"), ("user-gear", "settings person"), ("align-left", "text paragraph")]
            .iter()
            .map(|(n, t)| (n.to_string(), t.to_string()))
            .collect()
    }

    #[test]
    fn a_search_finds_every_word_and_its_singular_passing_small_words_over() {
        let list = list();
        let names = |filter: &str| search(&list, filter).into_iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>();
        assert_eq!(names("reports"), vec!["chart-bar"]);
        assert_eq!(names("the user settings"), vec!["user-gear"]);
        assert_eq!(names("chart bar"), vec!["chart-bar"]);
        assert_eq!(names(""), vec!["bell", "chart-bar", "user-gear", "align-left"]);
        assert_eq!(singular("categories"), "category");
        assert_eq!(singular("boxes"), "box");
        assert_eq!(singular("class"), "class");
    }

    #[test]
    fn the_look_gives_the_code_as_the_web_search_writes_it() {
        let mut look = Look::new();
        look.shape = 1;
        look.theme = 7;
        look.switches[2] = true;
        assert_eq!(look.piped("bell"), "circle_bell|theme:info|fill");
        assert_eq!(look.html("bell"), r#"<webui-icon icon="circle_bell" theme="info" fill></webui-icon>"#);
        // Read back from its piped form
        let mut search = IconSearch::default();
        search.set("circle_bell|theme:info|fill|stroke:thick|rotate:90");
        assert_eq!(search.current.as_deref(), Some("bell"));
        assert_eq!((search.look.shape, search.look.theme, search.look.stroke, search.look.rotate), (1, 7, 2, 90));
        assert!(search.look.switches[2]);
    }

    /// A search of `n` icons named icon-0, icon-1, ….
    fn many(n: usize) -> fabric_ui::Harness<'static, IconSearch> {
        let search = IconSearch { list: Some(Ok((0..n).map(|i| (format!("icon-{i}"), String::new())).collect())), ..IconSearch::default() };
        let mut h = fabric_ui::Harness::new_state(|ui, s: &mut IconSearch| s.ui(ui), search);
        h.set_size(vec2(900.0, 3000.0));
        h.step();
        h
    }

    #[test]
    fn the_flags_are_switches_and_the_look_is_chosen_from_switches_of_the_icon_drawn() {
        let mut h = many(3);
        assert_eq!(h.state().current.as_deref(), Some("icon-0"));
        assert_eq!(h.get(Role::Switch, "Fill").toggled, Some(false.into()));
        h.click(Role::Switch, "Fill").step();
        assert!(h.state().look.switches[2]);
        assert_eq!(h.get(Role::Switch, "Fill").toggled, Some(true.into()));
        h.click(Role::Switch, "Emojis").step();
        assert!(h.state().emojis);
        h.click(Role::Switch, "Emojis").step();
        // Theme, shape, stroke and shade are switches (no dropdowns), an option each
        assert!(h.query(Role::ComboBox, "Shape").is_none());
        assert_eq!(h.get(Role::RadioGroup, "Icon Theme").children.len(), THEMES.len());
        h.click(Role::RadioButton, "Circle").step();
        h.click(Role::RadioButton, "Thick").step();
        h.click(Role::RadioButton, "Duo").step();
        h.click(Role::RadioButton, "Primary").step();
        assert_eq!(h.state().piped().as_deref(), Some("circle_icon-0|theme:primary|stroke:thick|shade:duo|fill"));
        assert_eq!(h.get(Role::RadioButton, "Circle").selected, Some(true));
        // Rotation steps by 15 degrees, looping
        h.click(Role::Button, "Rotate left 15 degrees").step();
        assert_eq!(h.state().look.rotate, 345);
        h.click(Role::Button, "Rotate right 15 degrees").step();
        assert_eq!(h.state().look.rotate, 0);
    }

    #[test]
    fn the_code_blocks_copy_the_icon_code_and_its_piped_forms() {
        let mut h = many(3);
        h.click(Role::Switch, "Fill").step();
        h.click(Role::Button, "Copy Icon Code").step();
        assert_eq!(h.state().copied.as_deref(), Some(r#"<webui-icon icon="icon-0" fill></webui-icon>"#));
        h.click(Role::Button, "Copy Icon Code Piped").step();
        assert_eq!(h.state().copied.as_deref(), Some(r#"<webui-icon icon="icon-0|fill"></webui-icon>"#));
        h.click(Role::Button, "Copy piped value").step();
        assert_eq!(h.state().copied.as_deref(), Some("icon-0|fill"));
    }

    /// An older search's emojis landing after the newest's are let go: they were shown in its place, found nothing for
    /// what was typed, and it was never asked again.
    #[test]
    fn an_older_searchs_emojis_landing_late_are_let_go() {
        let search = IconSearch { emojis: true, query: String::from("cat"), emoji_asked: String::from("cat"), ..IconSearch::default() };
        let inbox = search.emoji_inbox.clone();
        let mut h = fabric_ui::Harness::new_state(|ui, s: &mut IconSearch| s.ui(ui), search);
        h.set_size(vec2(900.0, 3000.0)).step();
        inbox.lock().unwrap().push((String::from("cat"), vec![(String::from("emoji-cat"), String::from("cat face"))]));
        h.steps(2);
        h.get(Role::Button, "cat face");
        inbox.lock().unwrap().push((String::from("ca"), vec![(String::from("emoji-cake"), String::from("cake"))]));
        h.steps(2);
        assert!(h.query(Role::Button, "cat face").is_some(), "the newest search's still shown");
        assert!(h.query(Role::Button, "cake").is_none());
    }

    /// The icons are searched once for each search typed, not again every frame the page draws.
    #[test]
    fn the_icons_are_searched_once_a_search_not_every_frame() {
        let before = SEARCHED.with(|n| n.get());
        let mut h = many(45);
        h.steps(5);
        assert_eq!(SEARCHED.with(|n| n.get()) - before, 1, "kept between frames");
        h.focus(Role::TextInput, "Search / Filter Icons").type_text("4").step();
        h.steps(3);
        assert!(h.query(Role::Label, "Total: 9").is_some());
        assert_eq!(SEARCHED.with(|n| n.get()) - before, 2, "searched again for what was typed");
    }

    #[test]
    fn what_is_found_shows_a_page_at_a_time_with_web_ui_pagination() {
        let mut h = many(45);
        assert!(h.query(Role::Label, "Total: 45").is_some());
        assert!(h.query(Role::Button, "icon 19").is_some());
        assert!(h.query(Role::Button, "icon 20").is_none());
        h.click(Role::Button, "Next page").step();
        assert_eq!(h.state().pages.page, 2);
        // Each page shows its first icon
        assert_eq!(h.state().current.as_deref(), Some("icon-20"));
        assert!(h.query(Role::Button, "icon 20").is_some());
        h.click(Role::Button, "Page 3").step();
        assert_eq!(h.state().pages.page, 3);
        // Looping, as the web search's pagination does
        h.click(Role::Button, "Next page").step();
        assert_eq!(h.state().pages.page, 1);
        // A tile chosen is the icon shown
        h.click(Role::Button, "icon 7").step();
        assert_eq!(h.state().current.as_deref(), Some("icon-7"));
        // A search starts again at its first page
        h.click(Role::Button, "Page 2").step();
        h.focus(Role::TextInput, "Search / Filter Icons").type_text("4").step();
        assert_eq!(h.state().pages.page, 1);
        // (icon-4, 14, 24 and 34, and 40 to 44)
        assert!(h.query(Role::Label, "Total: 9").is_some());
    }
}
