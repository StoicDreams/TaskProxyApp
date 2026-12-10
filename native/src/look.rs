//! How the native screens look, and the Theme and Accessibility tools that choose it (the Hybrid Native UI Plan's
//! Phase 3). Both are the web app's own choices, shared with it through the app's data: the theme chosen
//! (`session-theme`, one of Fabric UI's `themes`, which are Task Proxy's 48) and the accessibility settings
//! (`app-accessibility`: text size, reduce motion, underlined links, a stronger focus outline, tooltips). Every
//! native area draws with them (`apply`), and the page follows them as the web tools set them.

use fabric_ui::themes::{Category, ThemeEntry};
use fabric_ui::{Accessibility, Color, Mark, Palette, Rect, Role, Sense, Theme, Ui, vec2};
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
    let entry = Some(saved).filter(|n| !n.is_empty()).and_then(fabric_ui::themes::entry).or_else(|| fabric_ui::themes::entry("task-proxy"));
    let Some(entry) = entry else { return Theme::default() };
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

/// The heading mark of the theme saved as `saved` (the default's for none, or one no longer offered).
pub fn mark_of(saved: &str) -> Option<Mark> {
    Some(saved).filter(|n| !n.is_empty()).and_then(fabric_ui::themes::entry).or_else(|| fabric_ui::themes::entry("task-proxy")).and_then(|entry| entry.look.mark)
}

thread_local! {
    /// The heading mark of the theme the areas on this thread draw with (`apply`).
    static MARK: std::cell::Cell<Option<Mark>> = const { std::cell::Cell::new(None) };
}

/// Sets the heading mark of the theme on this thread to `mark`, as `apply` does with the app's theme's.
#[cfg(test)]
pub fn use_mark(mark: Option<Mark>) {
    MARK.with(|m| m.set(mark));
}

/// Web UI's base text size, which the native screens match.
pub const WEB_TEXT_SIZE: f32 = 16.0;

/// The theme the app's data chooses, with its adjusted colours and the accessibility settings applied.
pub fn theme(app: &AppCtx) -> Theme {
    let name = taskproxy::shell_view::app_value(app, "session-theme");
    let name = name.as_str().unwrap_or_default().to_string();
    let colors = taskproxy::shell_view::app_value(app, COLORS_KEY)[&name].clone();
    let saved = taskproxy::shell_view::app_value(app, "app-accessibility");
    // (Made again only when what it's made from changes: every area made it every frame, several times a frame)
    let from = (name, colors, saved);
    BUILT.with(|built| {
        let mut built = built.borrow_mut();
        if let Some((made_from, theme)) = built.as_ref()
            && *made_from == from
        {
            return theme.clone();
        }
        let theme = theme_of(&from.0, &from.1).with_accessibility(&accessibility(&from.2));
        *built = Some((from, theme.clone()));
        theme
    })
}

/// What a theme is made from: its name, its adjusted colours and the accessibility settings.
type MadeFrom = (String, Value, Value);

thread_local! {
    /// The theme last made on this thread, with the theme's name, its adjusted colours and the accessibility settings
    /// it was made from.
    static BUILT: std::cell::RefCell<Option<(MadeFrom, Theme)>> = const { std::cell::RefCell::new(None) };
}

/// Draws `ui`'s context with the app's theme from now on, when it changed.
pub fn apply(ui: &mut Ui, app: &AppCtx) {
    // (The app's key bindings, as they're kept: every area's keymap, a remote screen's too)
    crate::keys::apply(ui, app);
    let name = taskproxy::shell_view::app_value(app, "session-theme");
    MARK.with(|m| m.set(mark_of(name.as_str().unwrap_or_default())));
    let mut wanted = theme(app);
    // Code in the system's monospaced font, as the web app's code is (found once, then the same id)
    if let Some(mono) = ui.ctx().fonts.load_family(&["monospace"]) {
        wanted.code_font = mono;
    }
    if ui.ctx().theme != wanted {
        ui.ctx().theme = wanted;
    }
}

/// Saves an app value, as the web tools do.
fn save(app: &AppCtx, key: &str, value: Value) {
    let app = app.clone();
    let key = key.to_string();
    taskproxy::app::spawn_ordered(app.turns(), async move {
        let patch = json!({ "patch": { "set": { key: value } }, "screen": "native-look" });
        if let Ok(args) = taskproxy::commands::Args::new(patch) {
            let _ =
                taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args)
                    .await;
        }
    });
}

/// Saves one accessibility setting, keeping the others.
pub fn save_accessibility(app: &AppCtx, key: &str, value: Value) {
    let mut saved = taskproxy::shell_view::app_value(app, "app-accessibility");
    if !saved.is_object() {
        saved = json!({});
    }
    saved[key] = value;
    save(app, "app-accessibility", saved);
}

/// The Accessibility tool.
pub fn accessibility_ui(ui: &mut Ui, app: &AppCtx) {
    let saved = taskproxy::shell_view::app_value(app, "app-accessibility");
    let now = accessibility(&saved);
    crate::layout::screen_header(ui, "Accessibility", Some("Kept for you on this computer, for every project."), &[]);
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
fn tile(ui: &mut Ui, rect: Rect, entry: &ThemeEntry, chosen: bool) -> bool {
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
    let (name, _) = ui.layout_text_fitted(entry.name, em, inner_w);
    ui.paint_galley(vec2(rect.center().x - name.size.x / 2.0, preview.max.y + em * 0.35), &name, theme.text);
    if r.hovered {
        ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
    }
    ui.access(&r, Role::ToggleButton, entry.name).selected = Some(chosen);
    r.clicked()
}

/// A bold heading as Web UI's `.heading` is in the Theme tool ("Light", "Dark", "Adjust colors").
fn bold(ui: &mut Ui, text: &str) {
    ui.rich_label(&fabric_ui::RichText::new().bold(text));
}

/// One scheme's pane (`.scheme`: 0.5em of padding and between): its heading, then its themes as tiles, as many to
/// a row as fit. Which one was clicked, if one was.
fn scheme_ui<'e>(ui: &mut Ui, label: &str, entries: &[&'e ThemeEntry], is_chosen: &dyn Fn(&ThemeEntry) -> bool) -> Option<&'e ThemeEntry> {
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
                if ui.push_id(entry.id, |ui| tile(ui, Rect::from_min_size(at, vec2(tile_w, tile_h)), entry, is_chosen(entry))) {
                    pick = Some(*entry);
                }
            }
            ui.add_space(pad - ui.theme().item_spacing.y);
        });
    });
    pick
}

/// The Theme tool, as the web one is: a tab for each category, its light themes beside its dark ones as tiles, and
/// Adjust colors for the theme chosen.
pub fn theme_ui(ui: &mut Ui, app: &AppCtx, category: &mut usize, kept: &mut crate::kept_tab::KeptTab) {
    let chosen = taskproxy::shell_view::app_value(app, "session-theme").as_str().unwrap_or_default().to_string();
    let names: Vec<&str> = Category::ALL.iter().map(|c| c.name()).collect();
    crate::layout::screen_header(ui, "Theme", Some("The app's colours, for every project. Choose one, then adjust its colours if you like."), &[]);
    kept.tabs(ui, app, category, &names);
    let Some(shown) = Category::ALL.get(*category).copied() else {
        return;
    };
    let entries: Vec<&ThemeEntry> = fabric_ui::themes::ALL.iter().filter(|e| e.category == shown).collect();
    // (The default is saved as no theme, as the web one keeps it)
    let saved_as = |entry: &ThemeEntry| if entry.id == "task-proxy" { "" } else { entry.id };
    let is_chosen = |entry: &ThemeEntry| chosen == saved_as(entry);
    let mut pick = None;
    ui.columns(2, |column, ui| {
        let dark = column == 1;
        let shown: Vec<&ThemeEntry> = entries.iter().copied().filter(|e| e.dark == dark).collect();
        if let Some(entry) = scheme_ui(ui, if dark { "Dark" } else { "Light" }, &shown, &is_chosen) {
            pick = Some(saved_as(entry).to_string());
        }
    });
    if let Some(id) = pick {
        save(app, "session-theme", Value::String(id));
    }
    colors_ui(ui, app, &chosen);
}

/// Adjust colors (`.editor`: 1.5em above, 0.75em between): each of the theme's colours to change, its name at the
/// row's left and a small swatch at its right that opens the colour picker, kept for that theme, and Reset while any
/// are.
fn colors_ui(ui: &mut Ui, app: &AppCtx, chosen: &str) {
    let name = fabric_ui::themes::entry(if chosen.is_empty() { "task-proxy" } else { chosen }).map_or("current", |e| e.name);
    let theme_now = ui.theme().clone();
    let em = theme_now.text_size;
    let between = (em * 0.75 - theme_now.item_spacing.y).max(0.0);
    // Adjust Colors, with Reset at the right of its title while any are changed
    let adjusted_now = taskproxy::shell_view::app_value(app, COLORS_KEY)[chosen].as_object().is_some_and(|o| !o.is_empty());
    let reset_text = format!("Reset {name} colors");
    let reset: Vec<crate::widgets::Action> = if adjusted_now { vec![crate::widgets::Action::icon(&reset_text, "refresh", "")] } else { Vec::new() };
    let reset_clicked = crate::layout::section_header(ui, "Adjust Colors", &reset).first().is_some_and(|r| r.clicked());
    ui.wrapped_label(&format!("Changes apply to the {name} theme. Text on each color switches between white and black to stay readable."));
    let mut all = taskproxy::shell_view::app_value(app, COLORS_KEY);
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
        let mut harness = Harness::new(move |ui| theme_ui(ui, &drawn, &mut category, &mut crate::kept_tab::KeptTab::new("_themeTab")));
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
