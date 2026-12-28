//! How the native screens look, and the Theme and Accessibility tools that choose it (the Hybrid Native UI Plan's
//! Phase 3). Both are the web app's own choices, shared with it through the app's data: the theme chosen
//! (`session-theme`, one of Fabric UI's `themes`, which are Task Proxy's 48) and the accessibility settings
//! (`app-accessibility`: text size, reduce motion, underlined links, a stronger focus outline, tooltips). Every
//! native area draws with them (`apply`), and the page follows them as the web tools set them.

use fabric_ui::themes::{Category, ThemeEntry};
use fabric_ui::{Accessibility, Color, Glows, HeadingStyle, Look, Mark, Palette, Rect, Role, SegmentLook, Sense, Texture, Theme, Ui, vec2};
use std::rc::Rc;
use taskproxy::services::theme_packages::{self, PackageTheme, ThemePackage};
use serde_json::{Value, json};
use taskproxy::app::AppCtx;

/// The accessibility settings as `app-accessibility` keeps them (`accessibility.js`), Fabric UI's defaults for
/// what's not saved, text size clamped to what's offered.
pub fn accessibility(saved: &Value) -> Accessibility {
    let defaults = Accessibility::default();
    let flag = |key: &str, default: bool| saved[key].as_bool().unwrap_or(default);
    let size = saved["textSize"]
        .as_f64()
        .unwrap_or(100.0)
        .clamp(80.0, 160.0)
        .round();
    Accessibility {
        text_scale: size as f32 / 100.0,
        reduce_motion: flag("reduceMotion", defaults.reduce_motion),
        underline_links: flag("underlineLinks", defaults.underline_links),
        strong_focus: flag("strongFocus", defaults.strong_focus),
        tooltips: flag("tooltips", defaults.tooltips),
    }
}

/// How multi-line text boxes start, chosen in Settings: `FIT`, as tall as their text, or at a fixed height.
pub const TEXT_BOXES: &str = "app-text-boxes";
pub const FIT: &str = "fit";

/// Where the colours adjusted in each theme are kept (`webui-theme-selector`'s): by the theme's saved name, each
/// colour as `--color-{name}` (and its `-offset`).
const COLORS_KEY: &str = "session-theme-colors";
/// The colours that can be adjusted, as the web Theme tool names them.
pub const EDITABLE: [(&str, &str); 7] = [
    ("background", "Background"),
    ("title", "Title"),
    ("primary", "Primary"),
    ("secondary", "Secondary"),
    ("tertiary", "Tertiary"),
    ("active", "Active"),
    ("button", "Button"),
];

/// A colour written `#rrggbb`.
pub fn parse_hex(text: &str) -> Option<Color> {
    let hex = text.trim().strip_prefix('#')?;
    (hex.len() == 6).then(|| u32::from_str_radix(hex, 16).ok().map(fabric_ui::hex)).flatten()
}

/// `c` written `#rrggbb`.
pub fn to_hex(c: Color) -> String {
    let [r, g, b, _] = c.0.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// The palette's colour named as the web Theme tool names it.
fn palette_color<'a>(p: &'a mut Palette, name: &str) -> Option<&'a mut Color> {
    Some(match name {
        "background" => &mut p.background,
        "title" => &mut p.title,
        "primary" => &mut p.primary,
        "secondary" => &mut p.secondary,
        "tertiary" => &mut p.tertiary,
        "active" => &mut p.active,
        "button" => &mut p.button,
        _ => return None,
    })
}

/// The theme saved as `saved` (its name; the default for none, or one no longer offered), with the colours adjusted
/// in it (`colors`, the theme's part of `session-theme-colors`).
pub fn theme_of(saved: &str, colors: &Value) -> Theme {
    #[cfg(test)]
    THEMES_MADE.with(|n| n.set(n.get() + 1));
    let offered = offered();
    let Some(entry) = offered.chosen(saved) else { return Theme::default() };
    let mut palette = Palette::from_hex(entry.dark, entry.colors);
    for (name, _) in EDITABLE {
        if let Some(c) = colors[format!("--color-{name}")].as_str().and_then(parse_hex)
            && let Some(at) = palette_color(&mut palette, name)
        {
            *at = c;
        }
    }
    let mut theme = Theme::from_palette(&palette, &entry.look);
    // Web UI draws a theme's heading mark only beside a page's own h2 (`--heading-mark`), never beside the headings
    // in its components and segments, as Fabric UI's `heading` would draw it, and Erik asked for it gone everywhere
    theme.mark = None;
    // Web UI's text is 16 px (`--typography-size`), and Fabric UI's themes are made at 14: the native screens are
    // drawn at the web app's size, which the accessibility text size then scales
    let base = WEB_TEXT_SIZE / theme.text_size;
    theme.scaled(base)
}

#[cfg(test)]
thread_local! {
    /// How many themes `theme_of` made on this thread, for tests that check it's not every frame.
    pub static THEMES_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The heading mark the theme saved as `saved` comes with (the default's for none, or one no longer offered), which
/// `theme_of` leaves out: for tests that need a theme with one.
#[cfg(test)]
pub fn mark_of(saved: &str) -> Option<fabric_ui::Mark> {
    offered().chosen(saved).and_then(|entry| entry.look.mark)
}

/// A theme the Theme tool offers: one of Task Proxy's own, or one from a theme package installed here.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    /// What it's saved as when chosen: Task Proxy's own by their ids (`nocturne`; the default as `task-proxy`, saved
    /// as no theme), a package's as `package.theme`.
    pub id: String,
    pub name: String,
    /// Its category's id: one of Task Proxy's (`space`) or one a package adds (`arcade`).
    pub category: String,
    pub dark: bool,
    /// Background, title, primary, secondary, tertiary, active and button, as `0xrrggbb`.
    pub colors: [u32; 7],
    pub look: Look,
    /// The name of the package it came from.
    pub package: Option<String>,
}

impl Choice {
    fn built_in(entry: &ThemeEntry) -> Choice {
        Choice { id: entry.id.to_string(), name: entry.name.to_string(), category: entry.category.id().to_string(), dark: entry.dark, colors: entry.colors, look: entry.look, package: None }
    }

    /// A package's theme, or why it isn't offered: a look Fabric UI doesn't have, or colours that don't read well.
    pub fn from_package(package: &ThemePackage, theme: &PackageTheme) -> Result<Choice, String> {
        let colors = theme.colors.as_hex().ok_or_else(|| String::from("a colour isn't #rrggbb"))?;
        let l = &theme.look;
        let unknown = |what: &str, name: &str| format!("Task Proxy has no {what} called {name}");
        fn named<T>(name: &Option<String>, find: fn(&str) -> Option<T>, what: &str, unknown: &dyn Fn(&str, &str) -> String) -> Result<Option<T>, String> {
            name.as_deref().map(|n| find(n).ok_or_else(|| unknown(what, n))).transpose()
        }
        let look = Look {
            heading_family: named(&l.heading_font, fabric_ui::themes::heading_font, "heading font", &unknown)?.unwrap_or(&[]),
            heading_caps: l.heading_caps,
            heading_style: named(&l.heading_style, HeadingStyle::named, "heading style", &unknown)?.unwrap_or_default(),
            mark: named(&l.mark, Mark::named, "mark", &unknown)?,
            texture: named(&l.texture, Texture::named, "texture", &unknown)?,
            segment: named(&l.segment, SegmentLook::named, "segment look", &unknown)?.unwrap_or_default(),
            glows: named(&l.glows, Glows::named, "glows", &unknown)?.unwrap_or_default(),
        };
        let unreadable = Theme::from_palette(&Palette::from_hex(theme.dark, colors), &look).unreadable();
        if !unreadable.is_empty() {
            return Err(format!("its colours don't read well ({})", unreadable.join(", ")));
        }
        Ok(Choice { id: theme_packages::saved_id(&package.id, &theme.id), name: theme.name.clone(), category: theme.category.clone(), dark: theme.dark, colors, look, package: Some(package.name.clone()) })
    }

    /// What it's saved as: the default as no theme, as the web Theme tool kept it.
    pub fn saved_as(&self) -> &str {
        if self.id == "task-proxy" { "" } else { &self.id }
    }
}

/// Every theme offered, Task Proxy's own then the installed packages', and their categories in the order shown.
#[derive(Debug, Default)]
pub struct Offered {
    pub themes: Vec<Choice>,
    /// Each category's id and name: Task Proxy's own, then those packages add, by name.
    pub categories: Vec<(String, String)>,
    /// Themes left out: their package, their name and why.
    pub left_out: Vec<(String, String, String)>,
}

impl Offered {
    /// What's offered with these packages installed.
    pub fn with(packages: &[ThemePackage]) -> Offered {
        let mut offered = Offered {
            themes: fabric_ui::themes::ALL.iter().map(Choice::built_in).collect(),
            categories: Category::ALL.iter().map(|c| (c.id().to_string(), c.name().to_string())).collect(),
            left_out: Vec::new(),
        };
        let mut added: Vec<(String, String)> = Vec::new();
        for package in packages {
            for theme in &package.themes {
                match Choice::from_package(package, theme) {
                    Ok(choice) => offered.themes.push(choice),
                    Err(why) => offered.left_out.push((package.name.clone(), theme.name.clone(), why)),
                }
            }
            // (Two packages adding one category share its tab, named as the first names it)
            for category in &package.categories {
                if !added.iter().any(|(id, _)| *id == category.id) {
                    added.push((category.id.clone(), category.name.clone()));
                }
            }
        }
        added.sort_by_cached_key(|a| a.1.to_lowercase());
        // (A category with no theme that reads well isn't shown)
        added.retain(|(id, _)| offered.themes.iter().any(|t| t.category == *id));
        offered.categories.extend(added);
        offered
    }

    /// The theme saved as `saved`, or the default for none.
    pub fn find(&self, saved: &str) -> Option<&Choice> {
        let saved = if saved.is_empty() { "task-proxy" } else { saved };
        self.themes.iter().find(|t| t.id == saved).or_else(|| fabric_ui::themes::entry(saved).and_then(|e| self.themes.iter().find(|t| t.id == e.id)))
    }

    /// The theme saved as `saved`, or the default for none, or one no longer offered.
    pub fn chosen(&self, saved: &str) -> Option<&Choice> {
        self.find(saved).or_else(|| self.find(""))
    }
}

thread_local! {
    /// What's offered, made again when the installed packages change (`theme_packages::changes`).
    static OFFERED: std::cell::RefCell<Option<(u64, Rc<Offered>)>> = const { std::cell::RefCell::new(None) };
}

/// Every theme offered now, with the packages installed.
pub fn offered() -> Rc<Offered> {
    let changes = theme_packages::changes();
    OFFERED.with(|cell| {
        let mut cell = cell.borrow_mut();
        if let Some((made, offered)) = cell.as_ref()
            && *made == changes
        {
            return offered.clone();
        }
        let offered = Rc::new(Offered::with(&theme_packages::installed()));
        *cell = Some((changes, offered.clone()));
        offered
    })
}

/// Web UI's base text size, which the native screens match.
pub const WEB_TEXT_SIZE: f32 = 16.0;

/// The theme the app's data chooses, with its adjusted colours and the accessibility settings applied (as last chosen
/// here while that's still being saved).
pub fn theme(app: &AppCtx) -> Theme {
    let name = current(app, "session-theme");
    let name = name.as_str().unwrap_or_default().to_string();
    let colors = current(app, COLORS_KEY)[&name].clone();
    let saved = current(app, "app-accessibility");
    let fit_text_boxes = current(app, TEXT_BOXES) == FIT;
    // (Made again only when what it's made from changes: every area made it every frame, several times a frame)
    let from = (name, colors, saved, fit_text_boxes, theme_packages::changes());
    BUILT.with(|built| {
        let mut built = built.borrow_mut();
        if let Some((made_from, theme)) = built.as_ref()
            && *made_from == from
        {
            return theme.clone();
        }
        let mut theme = theme_of(&from.0, &from.1).with_accessibility(&accessibility(&from.2));
        theme.fit_text_boxes = fit_text_boxes;
        *built = Some((from, theme.clone()));
        theme
    })
}

/// What a theme is made from: its name, its adjusted colours, the accessibility settings, whether text boxes start as
/// tall as their text, and which installed theme
/// packages (`theme_packages::changes`).
type MadeFrom = (String, Value, Value, bool, u64);

thread_local! {
    /// The theme last made on this thread, with the theme's name, its adjusted colours and the accessibility settings
    /// it was made from.
    static BUILT: std::cell::RefCell<Option<(MadeFrom, Theme)>> = const { std::cell::RefCell::new(None) };
}

/// Draws `ui`'s context with the app's theme from now on, when it changed.
pub fn apply(ui: &mut Ui, app: &AppCtx) {
    // (The app's key bindings, as they're kept: every area's keymap, a remote screen's too)
    crate::keys::apply(ui, app);
    let mut wanted = theme(app);
    // Code in the system's monospaced font, as the web app's code is (found once, then the same id)
    if let Some(mono) = ui.ctx().fonts.load_family(&["monospace"]) {
        wanted.code_font = mono;
    }
    if ui.ctx().theme != wanted {
        ui.ctx().theme = wanted;
    }
}

/// The values these tools sent to app data that haven't landed yet, by app (`AppCtx::turns`) and key, with which
/// sending each was: a second change builds on the first (two settings changed before the first's save landed kept
/// only the second, built on app data from before the first), and the look shows it at once.
type Sent = std::collections::HashMap<(usize, String), (u64, Value)>;
static SENT: std::sync::LazyLock<std::sync::Mutex<Sent>> = std::sync::LazyLock::new(Default::default);
static SENT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn sent_key(app: &AppCtx, key: &str) -> (usize, String) {
    (std::sync::Arc::as_ptr(&app.turns()) as usize, key.to_string())
}

/// App value `key` as last chosen here: what was sent, until it lands, else what app data has.
fn current(app: &AppCtx, key: &str) -> Value {
    let sent = SENT.lock().ok().and_then(|sent| if sent.is_empty() { None } else { sent.get(&sent_key(app, key)).map(|(_, v)| v.clone()) });
    sent.unwrap_or_else(|| taskproxy::shell_view::app_value(app, key))
}

/// Why a choice made in these tools couldn't be kept, per app, until a tool takes it to say.
static FAILED: crate::layout::AppFailures = crate::layout::AppFailures::new();

thread_local! {
    /// Why the last choice here couldn't be kept, said in the Theme and Accessibility tools until closed.
    static NOT_KEPT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Says why a choice couldn't be kept, until closed.
fn not_kept_ui(ui: &mut Ui, app: &AppCtx) {
    if let Some(err) = FAILED.take(app).pop() {
        NOT_KEPT.with(|n| *n.borrow_mut() = Some(err));
    }
    if let Some(err) = NOT_KEPT.with(|n| n.borrow().clone())
        && crate::widgets::alert(ui, &format!("Your choice couldn't be kept: {err}"), "warning", true)
    {
        NOT_KEPT.with(|n| *n.borrow_mut() = None);
    }
}

/// Saves an app value, as the web tools do.
fn save(app: &AppCtx, key: &str, value: Value) {
    let app = app.clone();
    let key = key.to_string();
    let seq = SENT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let at = sent_key(&app, &key);
    if let Ok(mut sent) = SENT.lock() {
        sent.insert(at.clone(), (seq, value.clone()));
    }
    taskproxy::app::spawn_ordered(app.turns(), async move {
        let patch = json!({ "patch": { "set": { key: value } }, "screen": "native-look" });
        let kept = match taskproxy::commands::Args::new(patch) {
            Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await.map(|_| ()),
            Err(err) => Err(err),
        };
        if let Ok(mut sent) = SENT.lock()
            && sent.get(&at).is_some_and(|(s, _)| *s == seq)
        {
            sent.remove(&at);
        }
        if let Err(err) = kept {
            FAILED.push(&app, err);
        }
    });
}

/// Saves one accessibility setting, keeping the others.
pub fn save_accessibility(app: &AppCtx, key: &str, value: Value) {
    let mut saved = current(app, "app-accessibility");
    if !saved.is_object() {
        saved = json!({});
    }
    saved[key] = value;
    save(app, "app-accessibility", saved);
}

/// The Accessibility tool.
pub fn accessibility_ui(ui: &mut Ui, app: &AppCtx) {
    let saved = current(app, "app-accessibility");
    let now = accessibility(&saved);
    crate::layout::screen_header(ui, "Accessibility", Some("Kept for you on this computer, for every project."), &[]);
    not_kept_ui(ui, app);
    // Text size, Reset at the right of its title while it's changed
    let changed = (now.text_scale - 1.0).abs() > 0.001;
    let reset: Vec<crate::widgets::Action> = if changed { vec![crate::widgets::Action::new("Reset", "")] } else { Vec::new() };
    if crate::layout::section_header(ui, "Text Size", &reset).first().is_some_and(|r| r.clicked()) {
        save_accessibility(app, "textSize", json!(100));
    }
    ui.horizontal(|ui| {
        let mut size = now.text_scale * 100.0;
        // (The slider fills the row, as large a target as there's room for, leaving the value its own)
        let theme = ui.theme().clone();
        let value_w = ui.layout_text("160%", theme.text_size, None).size.x;
        let width = ui.available_width() - value_w - theme.item_spacing.x - 2.0;
        if ui.range_slider(&mut size, 80.0..=160.0, 5.0, width, "Text size").changed() {
            save_accessibility(app, "textSize", json!(size.round()));
        }
        ui.label(&format!("{}%", (now.text_scale * 100.0).round()));
    });
    ui.label("The quick brown fox jumps over the lazy dog.");
    crate::layout::section(ui, "More", None, |_| {});
    for (key, label, about, on) in [
        (
            "reduceMotion",
            "Reduce motion",
            "Menus, dialogs, drawers, tooltips, messages and tabs come and go at once, without growing, sliding or fading.",
            now.reduce_motion,
        ),
        (
            "underlineLinks",
            "Underline links",
            "Links stand out from the text around them by more than their color.",
            now.underline_links,
        ),
        (
            "strongFocus",
            "Stronger focus outline",
            "What the keyboard is on gets a thicker outline that is easier to follow.",
            now.strong_focus,
        ),
        (
            "tooltips",
            "Show tooltips",
            "Buttons say what they do when the pointer rests on them.",
            now.tooltips,
        ),
    ] {
        let mut on = on;
        let r = ui.checkbox(&mut on, label);
        if r.changed() {
            save_accessibility(app, key, Value::Bool(on));
        }
        ui.weak(about);
    }
}

/// The least a theme's tile is across, in ems: about 88 points, as the web one showed them (several to a row in a
/// wide Tools drawer).
const TILE_MIN: f32 = 5.5;
/// How tall a tile's picture is, in ems.
const PICTURE_EMS: f32 = 3.5;
/// Between tiles (`gap="8"`).
const TILE_GAP: f32 = 8.0;

/// How many tiles go in a row `width` across, as `webui-tiles`' grid places them (`repeat(auto-fill,
/// minmax(min(--tile-min, 100%), 1fr))`): as many as fit at their least, never none.
fn tiles_per_row(width: f32, least: f32, gap: f32) -> usize {
    (((width + gap) / (least + gap)).floor() as usize).max(1)
}

/// How tall a theme's tile is at the theme's text size: its padding and border, the picture, and the name.
fn tile_height(ui: &mut Ui) -> f32 {
    let em = ui.theme().text_size;
    let name = ui.layout_text("Ag", em, None).size.y;
    2.0 * 2.0 + em * 0.35 * 2.0 + em * PICTURE_EMS + em * 0.35 + name
}

/// A theme's tile in `rect`, as the web Theme tool draws one (`themeTile`): a small picture of the theme (its page,
/// title bar with "Aa", two lines of text and its colours) over its name, outlined in the active colour when it's
/// the one chosen.
pub fn tile(ui: &mut Ui, rect: Rect, entry: &Choice, chosen: bool) -> bool {
    let theme = ui.theme().clone();
    let em = theme.text_size;
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    let edge = if chosen {
        crate::widgets::color(ui, "active").unwrap_or(theme.accent)
    } else if r.hovered {
        theme.text
    } else {
        Color::rgba(0.5, 0.5, 0.5, 0.35)
    };
    ui.paint_stroke(rect, edge, theme.radius, 2.0);
    let c = entry.colors.map(fabric_ui::hex);
    let (bg, title, pills) = (c[0], c[1], [c[2], c[3], c[4], c[6]]);
    // (Inside the 2-point border and 0.35em of padding)
    let inset = 2.0 + em * 0.35;
    let inner_w = (rect.width() - inset * 2.0).max(0.0);
    let preview = Rect::from_min_size(rect.min + vec2(inset, inset), vec2(inner_w, em * PICTURE_EMS));
    let corner = theme.radius * 0.75;
    ui.paint_rect(preview, bg, corner);
    ui.paint_stroke(preview, Color::rgba(0.5, 0.5, 0.5, 0.4), corner, 1.0);
    // The title bar: 0.75em text, 0.1em above and below, 0.4em at the sides
    let bar_text = em * 0.75;
    let aa = ui.layout_text_fitted("Aa", bar_text, (inner_w - em * 0.8).max(0.0)).0;
    let bar = Rect::from_min_size(preview.min, vec2(preview.width(), aa.size.y + em * 0.2));
    ui.paint_rect(bar, title, corner);
    // (What's in the picture stays in it)
    {
        let mut inside = ui.child_ui_clipped(preview, fabric_ui::Direction::Vertical);
        let ui = &mut inside;
        ui.paint_galley(vec2(bar.min.x + em * 0.4, bar.center().y - aa.size.y / 2.0), &aa, crate::widgets::text_on(title));
        // Two lines of text, 80% and 50% across, 0.3em tall with 0.25em between, 0.3em under the bar
        let ink = crate::widgets::text_on(bg).alpha(0.55);
        let line_h = em * 0.3;
        let lines_w = (inner_w - em * 0.8).max(0.0);
        let mut y = bar.max.y + em * 0.3;
        for share in [0.8, 0.5] {
            ui.paint_rect(Rect::from_min_size(vec2(preview.min.x + em * 0.4, y), vec2(lines_w * share, line_h)), ink, em * 0.2);
            y += line_h + em * 0.25;
        }
        // The theme's colours as pills along the bottom, 0.7em tall, 0.25em apart
        let pill_h = em * 0.7;
        let gap = em * 0.25;
        let pill_w = ((lines_w - gap * 3.0) / 4.0).max(0.0);
        for (k, color) in pills.iter().enumerate() {
            let at = vec2(preview.min.x + em * 0.4 + k as f32 * (pill_w + gap), preview.max.y - pill_h - em * 0.35);
            ui.paint_rect(Rect::from_min_size(at, vec2(pill_w, pill_h)), *color, pill_h / 2.0);
        }
    }
    // Its name at the text size (never smaller, for those who need it larger), centred, ended with "…" when it
    // doesn't fit
    let (name, cut) = ui.layout_text_fitted(&entry.name, em, inner_w);
    ui.paint_galley(vec2(rect.center().x - name.size.x / 2.0, preview.max.y + em * 0.35), &name, theme.text);
    if r.hovered {
        ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
    }
    // (Its whole name when cut short, and the package it came from)
    let tip = match (&entry.package, cut) {
        (Some(package), _) => Some(format!("{}, from the {package} theme package", entry.name)),
        (None, true) => Some(entry.name.clone()),
        (None, false) => None,
    };
    if let Some(tip) = tip {
        ui.tooltip(&r, &tip);
    }
    ui.access(&r, Role::ToggleButton, &entry.name).selected = Some(chosen);
    r.clicked()
}

/// A bold heading as Web UI's `.heading` is in the Theme tool ("Light", "Dark", "Adjust colors").
fn bold(ui: &mut Ui, text: &str) {
    ui.rich_label(&fabric_ui::RichText::new().bold(text));
}

/// One scheme's pane (`.scheme`: 0.5em of padding and between): its heading, then its themes as tiles, as many to
/// a row as fit. Which one was clicked, if one was.
pub fn scheme_ui<'e>(ui: &mut Ui, label: &str, entries: &[&'e Choice], is_chosen: &dyn Fn(&Choice) -> bool) -> Option<&'e Choice> {
    let em = ui.theme().text_size;
    let pad = em * 0.5;
    let mut pick = None;
    ui.horizontal(|ui| {
        ui.add_space(pad - ui.theme().item_spacing.x);
        let w = (ui.available_width() - pad).max(0.0);
        ui.vertical_sized(w, |ui| {
            ui.add_space(pad - ui.theme().item_spacing.y);
            bold(ui, label);
            ui.add_space(pad - ui.theme().item_spacing.y);
            if entries.is_empty() {
                ui.weak(&format!("No {} themes here.", label.to_lowercase()));
                return;
            }
            let w = ui.available_width();
            let per_row = tiles_per_row(w, em * TILE_MIN, TILE_GAP);
            let tile_w = ((w - TILE_GAP * (per_row - 1) as f32) / per_row as f32).max(0.0);
            let tile_h = tile_height(ui);
            let rows = entries.len().div_ceil(per_row);
            let all = ui.allocate(vec2(w, rows as f32 * tile_h + rows.saturating_sub(1) as f32 * TILE_GAP));
            for (k, entry) in entries.iter().enumerate() {
                let (row, col) = (k / per_row, k % per_row);
                let at = all.min + vec2(col as f32 * (tile_w + TILE_GAP), row as f32 * (tile_h + TILE_GAP));
                if ui.push_id(&entry.id, |ui| tile(ui, Rect::from_min_size(at, vec2(tile_w, tile_h)), entry, is_chosen(entry))) {
                    pick = Some(*entry);
                }
            }
            ui.add_space(pad - ui.theme().item_spacing.y);
        });
    });
    pick
}

/// The Theme tool, as the web one is: a tab for each category (Task Proxy's own, then those theme packages add), its
/// light themes beside its dark ones as tiles, and Adjust colors for the theme chosen. True when Get More Themes was
/// clicked, to open the Plugins tool's Themes tab.
pub fn theme_ui(ui: &mut Ui, app: &AppCtx, category: &mut usize, kept: &mut crate::kept_tab::KeptTab) -> bool {
    let chosen = current(app, "session-theme").as_str().unwrap_or_default().to_string();
    let offered = offered();
    let names: Vec<&str> = offered.categories.iter().map(|(_, name)| name.as_str()).collect();
    let more = crate::widgets::Action::icon("Get More Themes", "palette", "");
    let clicked_more = crate::layout::screen_header(ui, "Theme", Some("The app's colours, for every project. Choose one, then adjust its colours if you like."), &[more]).first().is_some_and(|r| r.clicked());
    not_kept_ui(ui, app);
    // A theme from a package that's been removed: said, with the default shown in its place
    if !chosen.is_empty() && offered.find(&chosen).is_none() {
        crate::widgets::alert(ui, "The theme you chose came from a theme package that isn't installed now, so Task Proxy's own theme is shown. Choose another, or install the package again from Get More Themes.", "warning", false);
    }
    kept.tabs(ui, app, category, &names);
    let Some((shown, _)) = offered.categories.get(*category) else {
        return clicked_more;
    };
    let entries: Vec<&Choice> = offered.themes.iter().filter(|e| e.category == *shown).collect();
    let is_chosen = |entry: &Choice| chosen == entry.saved_as();
    let mut pick = None;
    ui.columns(2, |column, ui| {
        let dark = column == 1;
        let shown: Vec<&Choice> = entries.iter().copied().filter(|e| e.dark == dark).collect();
        if let Some(entry) = scheme_ui(ui, if dark { "Dark" } else { "Light" }, &shown, &is_chosen) {
            pick = Some(entry.saved_as().to_string());
        }
    });
    if let Some(id) = pick {
        choose(app, &id);
    }
    colors_ui(ui, app, &chosen);
    clicked_more
}

/// Chooses the theme saved as `id` (as `Choice::saved_as` gives it), for every project.
pub fn choose(app: &AppCtx, id: &str) {
    save(app, "session-theme", Value::String(id.to_string()));
}

/// The theme chosen now, as saved (empty for the default).
pub fn chosen(app: &AppCtx) -> String {
    current(app, "session-theme").as_str().unwrap_or_default().to_string()
}

/// Adjust colors (`.editor`: 1.5em above, 0.75em between): each of the theme's colours to change, its name at the
/// row's left and a small swatch at its right that opens the colour picker, kept for that theme, and Reset while any
/// are.
fn colors_ui(ui: &mut Ui, app: &AppCtx, chosen: &str) {
    let offered = offered();
    let name = offered.chosen(chosen).map_or("current", |e| e.name.as_str());
    let theme_now = ui.theme().clone();
    let em = theme_now.text_size;
    let between = (em * 0.75 - theme_now.item_spacing.y).max(0.0);
    // Adjust Colors, with Reset at the right of its title while any are changed
    let adjusted_now = current(app, COLORS_KEY)[chosen].as_object().is_some_and(|o| !o.is_empty());
    let reset_text = format!("Reset {name} colors");
    let reset: Vec<crate::widgets::Action> = if adjusted_now { vec![crate::widgets::Action::icon(&reset_text, "refresh", "")] } else { Vec::new() };
    let reset_clicked = crate::layout::section_header(ui, "Adjust Colors", &reset).first().is_some_and(|r| r.clicked());
    ui.wrapped_label(&format!("Changes apply to the {name} theme. Text on each color switches between white and black to stay readable."));
    let mut all = current(app, COLORS_KEY);
    if !all.is_object() {
        all = json!({});
    }
    // (The app's theme as kept, not one made again every frame the tool shows: it's the theme chosen, with these
    // colours, and the accessibility settings never change its palette)
    let palette = theme(app).palette.unwrap_or_else(|| Palette::from_hex(true, [0; 7]));
    let mut changed = false;
    // The swatch: Web UI's colour input as it shows at the row's end
    let swatch = vec2((em * 1.75).round(), (em * 1.125).round());
    for (key, label) in EDITABLE {
        let mut palette = palette;
        let Some(c) = palette_color(&mut palette, key) else { continue };
        let mut rgba = c.0;
        ui.add_space(between);
        let row = ui.allocate(vec2(ui.available_width(), theme_now.row_height.max(swatch.y)));
        let (text, _) = ui.layout_text_fitted(label, em, (row.width() - swatch.x - em).max(0.0));
        ui.paint_galley(vec2(row.min.x, row.center().y - text.size.y / 2.0), &text, theme_now.text);
        let at = Rect::from_min_size(vec2(row.max.x - swatch.x, row.center().y - swatch.y / 2.0), swatch);
        let edited = ui.push_id(key, |ui| ui.child_ui(at, fabric_ui::Direction::Vertical).color_swatch(&mut rgba, label, swatch).changed());
        if edited {
            let color = to_hex(Color(rgba));
            let offset = if crate::widgets::text_on(Color(rgba)) == Color::WHITE { "var(--color-white)" } else { "var(--color-black)" };
            if !all[chosen].is_object() {
                all[chosen] = json!({});
            }
            all[chosen][format!("--color-{key}")] = Value::String(color);
            all[chosen][format!("--color-{key}-offset")] = Value::String(offset.to_string());
            changed = true;
        }
    }
    if reset_clicked {
        if let Some(o) = all.as_object_mut() {
            o.remove(chosen);
        }
        changed = true;
    }
    if changed {
        save(app, COLORS_KEY, all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arcade(primary: &str, mark: Option<&str>) -> ThemePackage {
        let mut look = json!({ "headingFont": "tech", "segment": "neon" });
        if let Some(mark) = mark {
            look["mark"] = json!(mark);
        }
        ThemePackage::parse(&json!({
            "id": "arcade", "name": "Arcade", "version": "1.0.0",
            "categories": [{ "id": "arcade", "name": "Arcade" }, { "id": "empty", "name": "Empty" }],
            "themes": [
                { "id": "vector", "name": "Vector", "category": "arcade", "dark": true, "look": look,
                  "colors": { "background": "#05070d", "title": "#0b1a2a", "primary": primary, "secondary": "#1c2c3c", "tertiary": "#ff3df2", "active": "#39d0ff", "button": "#1f8f5a" } },
                { "id": "starfighter", "name": "Starfighter", "category": "space", "dark": true,
                  "colors": { "background": "#0a0c14", "title": "#141a2c", "primary": "#ff8a3d", "secondary": "#22283a", "tertiary": "#5ad1ff", "active": "#ffd23d", "button": "#3b5bd6" } },
                { "id": "pale", "name": "Pale", "category": "empty", "dark": true,
                  "colors": { "background": "#ffffff", "title": "#ffffff", "primary": "#ffffff", "secondary": "#ffffff", "tertiary": "#ffffff", "active": "#ffffff", "button": "#ffffff" } },
            ],
        }).to_string()).unwrap()
    }

    /// A package's themes are offered beside Task Proxy's own, its categories after Task Proxy's; a theme that
    /// doesn't read well, or names a look Fabric UI doesn't have, is left out with why, and a category left with no
    /// theme isn't shown.
    #[test]
    fn a_packages_themes_are_offered_beside_task_proxys_own() {
        let offered = Offered::with(&[arcade("#39ff88", Some("star"))]);
        let ids: Vec<&str> = offered.categories.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["classic", "colors", "organic", "electric", "earth", "sky", "space", "ocean", "arcade"]);
        let vector = offered.find("arcade.vector").unwrap();
        assert_eq!((vector.category.as_str(), vector.package.as_deref(), vector.look.mark), ("arcade", Some("Arcade"), Some(Mark::Star)));
        assert_eq!(offered.find("arcade.starfighter").unwrap().category, "space");
        assert_eq!(offered.left_out.len(), 1);
        assert_eq!(offered.left_out[0].1, "Pale");
        assert!(offered.left_out[0].2.starts_with("its colours don't read well"), "{}", offered.left_out[0].2);
        let unknown = Offered::with(&[arcade("#39ff88", Some("hedgehog"))]);
        assert!(unknown.find("arcade.vector").is_none());
        assert!(unknown.left_out.iter().any(|(_, name, why)| name == "Vector" && why == "Task Proxy has no mark called hedgehog"));
        // Task Proxy's own are found by their ids and names, the default as none
        assert_eq!(offered.find("").unwrap().id, "task-proxy");
        assert_eq!(offered.find("Deep Sea").unwrap().id, "deep-sea");
        // A theme from a package not installed is not found, and the default is shown in its place
        let none = Offered::with(&[]);
        assert!(none.find("arcade.vector").is_none());
        assert_eq!(none.chosen("arcade.vector").unwrap().id, "task-proxy");
    }

    /// A package's theme, chosen, is drawn with its colours and look, with the colours adjusted in it.
    #[test]
    fn a_packages_theme_chosen_is_drawn_with_its_colours() {
        let offered = Offered::with(&[arcade("#39ff88", None)]);
        let vector = offered.find("arcade.vector").unwrap();
        let made = Theme::from_palette(&Palette::from_hex(vector.dark, vector.colors), &vector.look);
        assert_eq!(made.palette.map(|p| p.primary), Some(fabric_ui::hex(0x39ff88)));
        assert_eq!(vector.look.segment, SegmentLook::Neon);
        assert_eq!(vector.saved_as(), "arcade.vector");
    }

    /// The Theme tool shows a package's category as a tab of its own, with its themes; a theme chosen from a package
    /// that's gone says so, and Get More Themes asks for the Themes tab.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_theme_tool_shows_package_categories_and_says_when_a_chosen_package_is_gone() {
        use fabric_ui::Harness;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let packages = vec![arcade("#39ff88", None)];
        OFFERED.with(|o| *o.borrow_mut() = Some((theme_packages::changes(), Rc::new(Offered::with(&packages)))));
        let drawn = app.clone();
        let category = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let more = std::rc::Rc::new(std::cell::Cell::new(false));
        let (at, asked) = (category.clone(), more.clone());
        let mut harness = Harness::new(move |ui| {
            let mut c = at.get();
            if theme_ui(ui, &drawn, &mut c, &mut crate::kept_tab::KeptTab::new("_themeTab")) {
                asked.set(true);
            }
            at.set(c);
        });
        harness.set_size(vec2(500.0, 1400.0)).step();
        harness.click(Role::Tab, "Arcade");
        harness.step();
        harness.get(Role::ToggleButton, "Vector");
        assert!(harness.query(Role::ToggleButton, "Starfighter").is_none(), "in Space");
        harness.click(Role::Button, "Get More Themes");
        harness.step();
        assert!(more.get());
        // Chosen, then its package removed
        choose(&app, "gone.theme");
        harness.step();
        harness.get_label("The theme you chose came from a theme package that isn't installed now, so Task Proxy's own theme is shown. Choose another, or install the package again from Get More Themes.");
        OFFERED.with(|o| *o.borrow_mut() = None);
    }

    /// A theme by name at Web UI's text size, as every native area draws it.
    fn web_sized(name: &str) -> Theme {
        let mut t = Theme::named(name).unwrap();
        // (Never with its heading mark: Erik asked for it gone everywhere)
        t.mark = None;
        let f = WEB_TEXT_SIZE / t.text_size;
        t.scaled(f)
    }

    #[test]
    fn colours_adjusted_in_a_theme_are_drawn_in_it() {
        assert_eq!(parse_hex("#ff8000").map(to_hex).as_deref(), Some("#ff8000"));
        assert_eq!(parse_hex("red"), None);
        let plain = theme_of("nocturne", &Value::Null);
        let adjusted = theme_of("nocturne", &json!({ "--color-primary": "#123456", "--color-primary-offset": "var(--color-white)" }));
        assert_eq!(adjusted.palette.unwrap().primary, fabric_ui::hex(0x123456));
        assert_ne!(adjusted, plain);
        // (No theme saved is the default)
        assert_eq!(theme_of("", &Value::Null), web_sized("task-proxy"));
        assert_eq!(theme_of("", &Value::Null).text_size, WEB_TEXT_SIZE);
    }

    #[test]
    fn theme_tiles_go_as_many_to_a_row_as_fit_at_their_least() {
        // (5.5em at 16 points is 88; these use 80, 8 between)
        assert_eq!(tiles_per_row(168.0, 80.0, 8.0), 2);
        assert_eq!(tiles_per_row(167.0, 80.0, 8.0), 1);
        assert_eq!(tiles_per_row(400.0, 80.0, 8.0), 4);
        // Narrower than one, one still shows
        assert_eq!(tiles_per_row(60.0, 80.0, 8.0), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_theme_tool_lays_tiles_in_rows_by_scheme_and_colours_end_their_rows() {
        use fabric_ui::Harness;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let drawn = app.clone();
        let mut category = 0;
        let mut harness = Harness::new(move |ui| { theme_ui(ui, &drawn, &mut category, &mut crate::kept_tab::KeptTab::new("_themeTab")); });
        // (As wide as the Tools drawer usually is)
        let room = 400.0;
        harness.set_size(vec2(room, 1400.0));
        harness.step();
        let shown = Category::ALL[0];
        let tiles = |dark: bool| -> Vec<Rect> {
            fabric_ui::themes::ALL.iter().filter(|e| e.category == shown && e.dark == dark).map(|e| harness.get(Role::ToggleButton, e.name).rect).collect()
        };
        let (light, dark) = (tiles(false), tiles(true));
        assert!(light.len() > 1 && dark.len() > 1, "themes in both schemes");
        // Several to a row in a drawer this narrow, each scheme in its own half, light at the left
        assert_eq!(light[0].min.y, light[1].min.y, "light themes share a row");
        assert_eq!(dark[0].min.y, dark[1].min.y, "dark themes share a row");
        let light_right = light.iter().map(|r| r.max.x).fold(0.0, f32::max);
        assert!(dark.iter().all(|r| r.min.x > light_right), "dark themes beside the light ones");
        // Each colour is its name with a swatch at the row's end: every swatch in one column, inside the tool and past
        // the light themes' column at its left
        let swatches: Vec<Rect> = EDITABLE.iter().map(|(_, label)| harness.get(Role::ColorWell, label).rect).collect();
        assert!(swatches.iter().all(|r| r.max.x == swatches[0].max.x && r.max.x <= room && r.min.x > light_right), "in view: {swatches:?}");
        assert!(swatches.windows(2).all(|w| w[1].min.y > w[0].max.y), "one colour to a row");
        // Choosing a tile saves it as the web one does
        let pick = fabric_ui::themes::ALL.iter().find(|e| e.category == shown && e.dark && e.id != "task-proxy").unwrap();
        harness.click(Role::ToggleButton, pick.name).step();
        // (Failing after 60 s, only to end a test that would hang)
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while taskproxy::shell_view::app_value(&app, "session-theme") != json!(pick.id) {
            assert!(std::time::Instant::now() < deadline, "never saved");
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(taskproxy::shell_view::app_value(&app, "session-theme"), json!(pick.id));
        harness.step();
        assert_eq!(harness.get(Role::ToggleButton, pick.name).selected, Some(true));
    }

    /// Two settings changed before the first's save lands are both kept: the second builds on the first, not on app
    /// data read before it landed (which kept only the second). On one thread, so no save lands until the test waits.
    #[tokio::test]
    async fn two_settings_changed_at_once_are_both_kept() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        save_accessibility(&app, "reduceMotion", json!(true));
        save_accessibility(&app, "tooltips", json!(false));
        assert!(theme(&app).reduce_motion, "shown at once, before it lands");
        let work = taskproxy::app::settle::here();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while work.going() > 0 {
            assert!(std::time::Instant::now() < deadline, "the saves never landed");
            tokio::task::yield_now().await;
        }
        let kept = taskproxy::shell_view::app_value(&app, "app-accessibility");
        assert_eq!((kept["reduceMotion"].clone(), kept["tooltips"].clone()), (json!(true), json!(false)), "{kept}");
    }

    #[test]
    fn saved_settings_are_read_as_the_web_one_keeps_them() {
        let a = accessibility(&json!({ "textSize": 300, "reduceMotion": true, "tooltips": false }));
        assert_eq!(
            (a.text_scale, a.reduce_motion, a.tooltips, a.underline_links),
            (1.6, true, false, false)
        );
        assert_eq!(accessibility(&Value::Null), Accessibility::default());
    }

    /// The theme is made once for what it's made from, not by every area every frame (2026-12-06: six areas a frame
    /// each made it again), and made again once what it's made from changes.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_theme_is_made_again_only_when_its_settings_change() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let made = THEMES_MADE.with(|n| n.get());
        for _ in 0..10 {
            assert_eq!(theme(&app), web_sized("task-proxy").with_accessibility(&Accessibility::default()));
        }
        assert!(THEMES_MADE.with(|n| n.get()) - made <= 1, "made once");
        save(&app, "session-theme", json!("nocturne"));
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while taskproxy::shell_view::app_value(&app, "session-theme") != json!("nocturne") {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("saved");
        let made = THEMES_MADE.with(|n| n.get());
        for _ in 0..10 {
            assert_eq!(theme(&app), web_sized("nocturne").with_accessibility(&Accessibility::default()));
        }
        assert_eq!(THEMES_MADE.with(|n| n.get()) - made, 1, "made again once");
    }

    /// The Theme tool's Adjust Colors shows the theme's colours without making the theme again every frame it draws.
    #[tokio::test(flavor = "multi_thread")]
    async fn adjust_colors_shows_the_themes_colours_without_making_it_every_frame() {
        use fabric_ui::Harness;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let drawn = app.clone();
        let mut harness = Harness::new(move |ui| colors_ui(ui, &drawn, ""));
        harness.set_size(vec2(400.0, 800.0)).step();
        let made = THEMES_MADE.with(|n| n.get());
        harness.steps(5);
        assert_eq!(THEMES_MADE.with(|n| n.get()) - made, 0, "kept between frames");
        harness.get(Role::ColorWell, "Primary");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_theme_chosen_and_the_text_size_reach_every_native_area() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(
            Ok(dir.path().join("data")),
            crate::host::TestHost::default(),
        );
        assert_eq!(
            theme(&app),
            web_sized("task-proxy")
                .with_accessibility(&Accessibility::default())
        );
        save(&app, "session-theme", json!("nocturne"));
        save_accessibility(&app, "textSize", json!(150));
        let wanted = web_sized("nocturne")
            .with_accessibility(&Accessibility {
                text_scale: 1.5,
                ..Default::default()
            });
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while theme(&app) != wanted {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("saved");
        // A theme no longer offered is the default
        save(&app, "session-theme", json!("gone"));
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while taskproxy::shell_view::app_value(&app, "session-theme") != json!("gone") {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("saved");
        assert_eq!(
            theme(&app),
            web_sized("task-proxy")
                .with_accessibility(&Accessibility {
                    text_scale: 1.5,
                    ..Default::default()
                })
        );
    }
}
