//! The web app's own widgets that Fabric UI doesn't have as they look there: nav links (an icon and a name, the
//! current page's shown in the theme's active colour), nav folders, and the header's title bar.

use fabric_ui::{ButtonStyle, Color, CursorIcon, Rect, Response, Role, Sense, Ui, contrast, hex, vec2};

/// How tall a nav link is, and its icon.
pub const LINK_H: f32 = 40.0;
const LINK_ICON: f32 = 28.0;

/// Whichever of white and black reads better on `bg`.
pub fn text_on(bg: Color) -> Color {
    if contrast(Color::WHITE, bg) >= contrast(Color::BLACK, bg) { Color::WHITE } else { Color::BLACK }
}

/// A colour by Web UI's name for it (`--color-{name}`): the theme's seven, or Web UI's message colours, which no
/// theme changes.
pub fn color(ui: &Ui, name: &str) -> Option<Color> {
    match name {
        "info" => Some(hex(0x0b78ce)),
        "success" => Some(hex(0x19890d)),
        "warning" => Some(Color::rgb(191.0 / 255.0, 84.0 / 255.0, 31.0 / 255.0)),
        "danger" => Some(Color::rgb(183.0 / 255.0, 5.0 / 255.0, 5.0 / 255.0)),
        _ => ui.theme().named_color(name),
    }
}

/// The colour drawn on Web UI's colour `name` (`--color-{name}-offset`): white on its message colours, as Web UI
/// has it, and whichever of white and black reads on the theme's.
pub fn offset(ui: &Ui, name: &str) -> Option<Color> {
    match name {
        "info" | "success" | "warning" | "danger" => Some(Color::WHITE),
        _ => ui.theme().named_color(name).map(text_on),
    }
}

/// What's drawn filled in Web UI's colour `name` (a badge, a button, a pill, an alert): the colour, and its text in
/// Web UI's paired colour (`offset`). Where that text wouldn't read (WCAG's 4.5:1), the colour is darkened (or
/// lightened) just enough that it does, so white text stays white on `success`, as the web app drew it, rather than
/// turning black.
pub fn filled(ui: &Ui, name: &str) -> Option<(Color, Color)> {
    let bg = color(ui, name)?;
    let ink = offset(ui, name).unwrap_or_else(|| text_on(bg));
    Some((under(bg, ink), ink))
}

/// `bg` moved toward black or white only as far as `ink` on it needs to read (4.5:1).
pub fn under(bg: Color, ink: Color) -> Color {
    let opaque = ink.alpha(1.0);
    if contrast(opaque, bg) >= 4.5 { bg } else { fabric_ui::readable(bg, &[opaque], 4.5) }
}

/// A button in one of Web UI's colours (`webui-button`'s `theme`), its text Web UI's paired colour (`filled`).
/// Another name is an ordinary button.
pub fn button(ui: &mut Ui, text: &str, theme: &str) -> Response {
    match filled(ui, theme) {
        Some((bg, ink)) => {
            let style = ButtonStyle::from_color(bg, ink);
            ui.button_with(text, &style, None)
        }
        None => ui.button(text),
    }
}

/// The style of a button in Web UI's colour `theme`, or the theme's ordinary button for another name.
pub(crate) fn button_style(ui: &Ui, theme: &str) -> ButtonStyle {
    match filled(ui, theme) {
        Some((bg, ink)) => ButtonStyle::from_color(bg, ink),
        None => ui.theme().button,
    }
}

/// Paints a button's back in `style` for how `r` is (disabled, held, hovered), and returns its text colour.
fn paint_button(ui: &mut Ui, r: &Response, style: &ButtonStyle) -> Color {
    let v = if !r.enabled {
        style.disabled
    } else if r.is_pointer_down || r.pressed {
        style.active
    } else if r.hovered {
        style.hovered
    } else {
        style.idle
    };
    let radius = ui.theme().radius;
    ui.paint_rect(r.rect, v.bg, radius);
    ui.paint_stroke(r.rect, v.border, radius, 1.0);
    if r.hovered && r.enabled {
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    v.text
}

/// A button in Web UI's colour `theme` with Web UI's icon `icon` before its text, as a `webui-button` with a
/// `start-icon` is. Text that has no room ends with "…", its whole text the tooltip.
pub fn icon_button(ui: &mut Ui, icon: &str, text: &str, theme: &str) -> Response {
    let style = button_style(ui, theme);
    let t = ui.theme().clone();
    let (side, gap) = (t.text_size, (t.button_padding.x * 0.5).round());
    let galley = ui.layout_text(text, t.text_size, None);
    let wanted = side + gap + galley.size.x + t.button_padding.x * 2.0;
    let most = ui.max_rect().width();
    let w = if most.is_finite() && most > 0.0 { wanted.min(most) } else { wanted };
    let rect = ui.allocate(vec2(w, t.row_height.max(galley.size.y + t.button_padding.y * 2.0)));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    let ink = paint_button(ui, &r, &style);
    let room = (w - side - gap - t.button_padding.x * 2.0).max(0.0);
    let cut = galley.size.x > room + 0.5;
    let galley = if cut { ui.layout_text_fitted(text, t.text_size, room).0 } else { galley };
    let left = rect.min.x + t.button_padding.x;
    crate::icons::paint(ui, icon, Rect::from_min_size(vec2(left, rect.center().y - side * 0.5), vec2(side, side)), ink);
    ui.paint_galley(vec2(left + side + gap, rect.center().y - galley.size.y * 0.5), &galley, ink);
    ui.access(&r, Role::Button, text);
    if cut {
        ui.tooltip(&r, text);
    }
    r
}

/// A button in Web UI's colour `theme` showing only Web UI's icon `icon`, as tall as a button and square, named
/// `label` for a screen reader and showing it as its tooltip, as a `webui-button` with only a `start-icon`, a `title`
/// and an `aria-label` is.
pub fn icon_only_button(ui: &mut Ui, icon: &str, label: &str, theme: &str) -> Response {
    let style = button_style(ui, theme);
    let t = ui.theme().clone();
    let h = t.row_height.max(t.text_size + t.button_padding.y * 2.0);
    let rect = ui.allocate(vec2(h, h));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    let ink = paint_button(ui, &r, &style);
    let side = t.text_size;
    crate::icons::paint(ui, icon, Rect::from_min_size(rect.center() - vec2(side, side) * 0.5, vec2(side, side)), ink);
    ui.access(&r, Role::Button, label);
    ui.tooltip(&r, label);
    r
}

/// How wide buttons with `texts` are side by side (with the spacing between them), to place them at a row's end.
pub fn buttons_width(ui: &mut Ui, texts: &[&str]) -> f32 {
    let theme = ui.theme().clone();
    let each: f32 = texts.iter().map(|t| ui.layout_text(t, theme.text_size, None).size.x + theme.button_padding.x * 2.0).sum();
    (each + theme.item_spacing.x * texts.len().saturating_sub(1) as f32).ceil()
}

/// A button in an `action_row`: its text (the label of an icon-only one), its look, its Web UI colour `theme`, and
/// whether it can be pressed.
#[derive(Clone, Copy, Debug)]
pub struct Action<'a> {
    pub text: &'a str,
    pub look: ActionLook<'a>,
    pub theme: &'a str,
    pub enabled: bool,
}

/// How an `Action` is drawn: `button`, `icon_button` with an icon, or Fabric UI's `button`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionLook<'a> {
    Text,
    Plain,
    Icon(&'a str),
}

impl<'a> Action<'a> {
    /// A `button` with `text` in Web UI's colour `theme`.
    pub fn new(text: &'a str, theme: &'a str) -> Action<'a> {
        Action { text, look: ActionLook::Text, theme, enabled: true }
    }

    /// An `icon_button`: Web UI's icon `icon` before its text.
    pub fn icon(text: &'a str, icon: &'a str, theme: &'a str) -> Action<'a> {
        Action { text, look: ActionLook::Icon(icon), theme, enabled: true }
    }

    /// Fabric UI's `button`, in the theme's ordinary colours.
    pub fn plain(text: &'a str) -> Action<'a> {
        Action { text, look: ActionLook::Plain, theme: "", enabled: true }
    }

    /// Pressable only when `on`.
    pub fn enabled(mut self, on: bool) -> Action<'a> {
        self.enabled = on;
        self
    }

    /// How wide it's drawn.
    pub fn width(&self, ui: &mut Ui) -> f32 {
        let t = ui.theme().clone();
        match self.look {
            ActionLook::Text | ActionLook::Plain => ui.layout_text(self.text, t.text_size, None).size.x + t.button_padding.x * 2.0,
            ActionLook::Icon(_) => t.text_size + (t.button_padding.x * 0.5).round() + ui.layout_text(self.text, t.text_size, None).size.x + t.button_padding.x * 2.0,
        }
    }

    /// Draws it where `ui` places it (an `action_row` places its own).
    pub fn ui(&self, ui: &mut Ui) -> Response {
        ui.add_enabled(self.enabled, |ui| match self.look {
            ActionLook::Text => button(ui, self.text, self.theme),
            ActionLook::Plain => ui.button(self.text),
            ActionLook::Icon(icon) => icon_button(ui, icon, self.text, self.theme),
        })
    }
}

/// A dialog's Cancel (or Keep Editing): a secondary button with `text`, the dialog's default (focused as it opens),
/// for the left of an `action_row`. Returns whether it was clicked.
pub fn dialog_cancel(ui: &mut Ui, text: &str) -> bool {
    let cancel = button(ui, text, "secondary");
    ui.dialog_default(&cancel);
    cancel.clicked()
}

/// A panel's footer row, as Erik's standard has it: what `left` places (Cancel, Discard, Revert, or anything else)
/// from the row's left edge, and the buttons `right` (the primary action last) ending at its right edge, on the same
/// row when there's room, else on a row of their own below, still at the right; too narrow even for them, they wrap
/// from the left, the primary action still last. Returns what `left` returned and `right`'s responses, in order.
pub fn action_row<R>(ui: &mut Ui, left: impl FnOnce(&mut Ui) -> R, right: &[Action]) -> (R, Vec<Response>) {
    let t = ui.theme().clone();
    let gap = t.item_spacing.x;
    let widths: Vec<f32> = right.iter().map(|a| a.width(ui)).collect();
    let need = widths.iter().sum::<f32>() + gap * right.len().saturating_sub(1) as f32;
    let top = ui.cursor();
    let width = ui.available_width();
    let end = top.x + width;
    let h = button_height(ui);
    // The left part, wrapping in the row's width
    let (r, used, after) = {
        let mut child = ui.child_ui(Rect::from_min_max(top, vec2(end, top.y + 1e5)), fabric_ui::Direction::Horizontal { wrap: true });
        let r = left(&mut child);
        (r, child.used_rect(), child.cursor())
    };
    let placed = used.width() > 0.0 || used.height() > 0.0;
    // Beside the left part's last row when there's room after it, else below it
    let (x, y) = if need > width {
        (top.x, if placed { used.max.y + t.item_spacing.y } else { top.y })
    } else if !placed {
        (end - need, top.y)
    } else if after.x + need <= end + 0.5 {
        (end - need, after.y)
    } else {
        (end - need, used.max.y + t.item_spacing.y)
    };
    let (responses, bottom) = {
        // (A point to spare at the end: text measured a hair wider when drawn than when summed put the last button on
        // a row of its own, 2026-12-08)
        let mut child = ui.child_ui(Rect::from_min_max(vec2(x, y), vec2(end + 1.0, y + 1e5)), fabric_ui::Direction::Horizontal { wrap: true });
        let responses: Vec<Response> = right.iter().map(|a| a.ui(&mut child)).collect();
        let used_right = child.used_rect();
        let bottom = if right.is_empty() { y } else { used_right.max.y.max(y + h) };
        (responses, bottom)
    };
    let bottom = if placed { bottom.max(used.max.y) } else { bottom };
    ui.allocate(vec2(width, bottom - top.y));
    (r, responses)
}

/// How tall a button is (`button`, `icon_button`, `icon_only_button`): the theme's row, or its text with the button's
/// padding when that's taller.
pub fn button_height(ui: &mut Ui) -> f32 {
    let t = ui.theme().clone();
    let line = ui.layout_text("Ag", t.text_size, None).size.y;
    t.row_height.max(line + t.button_padding.y * 2.0)
}

/// Places a widget `size` big in a button row: a slot as tall as a button, the widget `f` places centred in it, so a
/// checkbox or a label sits on the row's middle with the buttons beside it.
fn centred_in_row<R>(ui: &mut Ui, size: fabric_ui::Vec2, f: impl FnOnce(&mut Ui) -> R) -> R {
    let h = button_height(ui).max(size.y);
    let slot = ui.allocate(vec2(size.x, h));
    let inner = Rect::from_min_size(vec2(slot.min.x, slot.center().y - size.y * 0.5), size);
    f(&mut ui.child_ui(inner, fabric_ui::Direction::Vertical))
}

/// A checkbox in a row of buttons, centred on the row as tall as they are.
pub fn row_checkbox(ui: &mut Ui, value: &mut bool, text: &str) -> Response {
    let t = ui.theme().clone();
    // (As wide as Fabric UI's checkbox: its box, the spacing, then its text)
    let w = t.row_height * 0.72 + t.item_spacing.x + ui.layout_text(text, t.text_size, None).size.x;
    centred_in_row(ui, vec2(w.ceil(), t.row_height), |ui| ui.checkbox(value, text))
}

/// A label in a row of buttons, centred on the row as tall as they are, ending with "…" (its whole text the tooltip)
/// where the row is too narrow for it.
pub fn row_label(ui: &mut Ui, text: &str) -> Response {
    let t = ui.theme().clone();
    let size = ui.layout_text(text, t.text_size, None).size;
    let room = ui.max_rect().width();
    let w = if room.is_finite() && room > 0.0 { size.x.min(room) } else { size.x };
    centred_in_row(ui, vec2(w.ceil(), size.y), |ui| ui.label(text))
}

/// Bold text in a row of buttons, centred on the row as they are, ending with "…" (its whole text the tooltip) where
/// the row is too narrow for it, as a `<strong>` beside the web app's buttons.
pub fn row_strong(ui: &mut Ui, text: &str) -> Response {
    let t = ui.theme().clone();
    let size = ui.layout_text(text, t.text_size, None).size;
    let room = ui.max_rect().width();
    let w = if room.is_finite() && room > 0.0 { (size.x + 1.0).min(room) } else { size.x + 1.0 };
    centred_in_row(ui, vec2(w.ceil(), size.y), |ui| strong(ui, text))
}

/// Draws `f` in Web UI's small text, with buttons and rows to match (`font-size: 0.85rem` with smaller padding).
pub fn small<R>(ui: &mut Ui, f: impl FnOnce(&mut Ui) -> R) -> R {
    let t = ui.theme();
    let saved = (t.text_size, t.button_padding, t.row_height);
    let small = t.small_text_size;
    {
        let t = &mut ui.ctx().theme;
        t.text_size = small;
        t.button_padding = vec2(saved.1.x * 0.625, saved.1.y * 0.5);
        t.row_height = saved.2 * (5.0 / 6.0);
    }
    let r = f(ui);
    let t = &mut ui.ctx().theme;
    (t.text_size, t.button_padding, t.row_height) = saved;
    r
}

/// A small label on one of Web UI's colours, in its paired text colour, as the web app's status badges are.
pub fn badge(ui: &mut Ui, text: &str, theme: &str) -> Response {
    let t = ui.theme().clone();
    let (bg, ink) = filled(ui, theme).unwrap_or((t.accent, text_on(t.accent)));
    // (Longer than a whole row, it wraps: 2026-12-23, in a phone's width it ran past the page's edge)
    let whole = (ui.max_rect().width() - 10.0).max(40.0);
    let mut galley = ui.layout_text(text, t.text_size, None);
    if galley.size.x > whole {
        galley = ui.layout_text(text, t.text_size, Some(whole));
    }
    let rect = ui.allocate(vec2(galley.size.x + 10.0, galley.size.y + 2.0));
    ui.paint_rect(rect, bg, t.radius);
    ui.paint_galley(vec2(rect.min.x + 5.0, rect.min.y + 1.0), &galley, ink);
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::HOVER);
    ui.access(&r, Role::Label, text);
    r
}

/// A badge kept to the room left on its row (in a table's cell, say): ended with "…" when its text doesn't fit, the
/// whole text its tooltip.
pub fn badge_fitted(ui: &mut Ui, text: &str, theme: &str) -> Response {
    badge_fitted_as(ui, text, theme, false)
}

/// `badge_fitted`, or a button drawn as one when `clickable` (lighter while hovered, a hand over it).
fn badge_fitted_as(ui: &mut Ui, text: &str, theme: &str, clickable: bool) -> Response {
    let t = ui.theme().clone();
    let (bg, ink) = filled(ui, theme).unwrap_or((t.accent, text_on(t.accent)));
    let (galley, cut) = ui.layout_text_fitted(text, t.text_size, (ui.available_width() - 10.0).max(0.0));
    let rect = ui.allocate(vec2(galley.size.x + 10.0, galley.size.y + 2.0));
    let id = ui.next_id();
    let r = ui.interact(rect, id, if clickable { Sense::CLICK } else { Sense::HOVER });
    let lit = clickable && (r.hovered || r.has_focus);
    ui.paint_rect(rect, if lit { fabric_ui::widgets::mix(bg, Color::WHITE, 0.15) } else { bg }, t.radius);
    ui.paint_galley(vec2(rect.min.x + 5.0, rect.min.y + 1.0), &galley, ink);
    if clickable && r.hovered {
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.access(&r, if clickable { Role::Button } else { Role::Label }, text);
    if cut {
        ui.tooltip(&r, text);
    }
    r
}

/// One line of text kept to the room left on its row (a table's cell): ended with "…" when it doesn't fit, the whole
/// text its tooltip, in the weak text colour when `weak` and drawn bold when `bold` (2026-12-09: a long file's path
/// wrapped onto a second line its table row hid, so the cell looked empty).
pub fn fitted_label(ui: &mut Ui, text: &str, weak: bool, bold: bool) -> Response {
    let t = ui.theme().clone();
    let (galley, cut) = ui.layout_text_fitted(text, t.text_size, ui.available_width().max(0.0));
    let rect = ui.allocate(vec2(galley.size.x + if bold { 1.0 } else { 0.0 }, t.row_height.max(galley.size.y)));
    let at = vec2(rect.min.x, rect.center().y - galley.size.y / 2.0);
    let color = if weak { t.weak_text } else if bold { t.strong_text } else { t.text };
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::HOVER);
    let selected = ui.select_painted(&r, at, &galley, text);
    ui.paint_galley(at, &galley, color);
    if bold {
        // (Drawn twice, a little apart, as the default font has no bold face)
        ui.paint_galley(at + vec2(0.6, 0.0), &galley, color);
    }
    ui.access(&r, Role::Label, text).text_selection = selected;
    if cut {
        ui.tooltip(&r, text);
    }
    r
}

/// Badges in a row kept to the room left on it, each a button: as many as fit whole, then "+N" for the rest, which
/// lists them as its tooltip (a single one that doesn't fit ends with "…"). Each is (text, theme, tooltip); returns
/// which was clicked, by index ("+N" for the first of the rest it stands for).
pub fn badge_buttons_fitted(ui: &mut Ui, items: &[(String, &str, String)]) -> Option<usize> {
    let t = ui.theme().clone();
    let mut clicked = None;
    let gap = t.item_spacing.x;
    let width = |ui: &mut Ui, text: &str| ui.layout_text(text, t.text_size, None).size.x + 10.0;
    for (at, (text, theme, tip)) in items.iter().enumerate() {
        let room = ui.available_width();
        let left = items.len() - at - 1;
        let more = if left > 0 { width(ui, &format!("+{left}")) + gap } else { 0.0 };
        if at > 0 && width(ui, text) + more > room {
            let rest: Vec<&str> = items[at..].iter().map(|(text, ..)| text.as_str()).collect();
            let r = badge_fitted_as(ui, &format!("+{}", rest.len()), "secondary", true);
            ui.tooltip(&r, &rest.join("\n"));
            if let Some(node) = ui.access_get(r.id) {
                node.label = format!("{} more: {}", rest.len(), rest.join(", "));
            }
            if r.clicked() {
                clicked = Some(at);
            }
            break;
        }
        let r = badge_fitted_as(ui, text, theme, true);
        if !tip.is_empty() {
            ui.tooltip(&r, tip);
        }
        if r.clicked() {
            clicked = Some(at);
        }
    }
    clicked
}

/// Text after a bold term, as the web app's `<strong>Term:</strong> value` lines: one label to a screen reader.
pub fn term(ui: &mut Ui, term: &str, value: &str) -> Response {
    let t = ui.theme().clone();
    // (Ended with "…" when the room left can't hold it, the whole as its tooltip. In a row that wraps, what doesn't
    // fit what's left of the row goes on the next, with the whole row's width)
    let room = term_room(ui, term, value);
    let (bold, cut_term) = ui.layout_text_fitted(term, t.text_size, room);
    let (rest, cut_value) = ui.layout_text_fitted(value, t.text_size, (room - bold.size.x - 5.0).max(0.0));
    let rect = ui.allocate(vec2(bold.size.x + 5.0 + rest.size.x, bold.size.y.max(rest.size.y)));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::HOVER);
    // (The term and its value selected as two texts, each over a part of its own)
    let value_at = vec2(rect.min.x + bold.size.x + 5.0, rect.min.y);
    let value_id = ui.next_id();
    let value_r = ui.interact(Rect::from_min_size(value_at, rest.size), value_id, Sense::HOVER);
    let term_id = ui.next_id();
    let term_r = ui.interact(Rect::from_min_size(rect.min, bold.size), term_id, Sense::HOVER);
    ui.select_painted(&term_r, rect.min, &bold, term);
    ui.select_painted(&value_r, value_at, &rest, value);
    // (Bold drawn twice, a little apart, as the default font has no bold face)
    ui.paint_galley(rect.min, &bold, t.strong_text);
    ui.paint_galley(rect.min + vec2(0.6, 0.0), &bold, t.strong_text);
    ui.paint_galley(value_at, &rest, t.text);
    if cut_term || cut_value {
        ui.tooltip(&r, format!("{term} {value}").trim());
    }
    ui.access(&r, Role::Label, format!("{term} {value}").trim());
    r
}

/// The room a `term` has: what's left of the row, or in a row that wraps, the whole row's width when it doesn't fit
/// in what's left (the next row's, where it goes).
fn term_room(ui: &mut Ui, term: &str, value: &str) -> f32 {
    let left = ui.available_width();
    let wraps = matches!(ui.direction(), fabric_ui::Direction::Horizontal { wrap: true });
    let row_start = ui.cursor().x <= ui.max_rect().min.x + 0.5;
    if !wraps || row_start {
        return left;
    }
    let size = ui.theme().text_size;
    let need = ui.layout_text(term, size, None).size.x + 5.0 + ui.layout_text(value, size, None).size.x;
    if need <= left { left } else { ui.max_rect().width() }
}

/// A list to choose from drawn in one of Web UI's colours (`theme`), named `label` for a screen reader: what `combo`
/// draws, `width` wide.
pub fn themed_combo(ui: &mut Ui, label: &str, theme: &str, width: f32, selected: &mut usize, options: &[&str]) -> Response {
    let h = ui.theme().row_height;
    let rect = ui.allocate(vec2(width, h));
    let t = ui.theme();
    let saved = (t.field_bg, t.field_bg_hovered, t.text, t.separator);
    if let Some((bg, ink)) = filled(ui, theme) {
        let t = &mut ui.ctx().theme;
        (t.field_bg, t.field_bg_hovered, t.text, t.separator) = (bg, bg.lerp(Color::WHITE, 0.12), ink, bg);
    }
    let r = {
        let mut inner = ui.child_ui(rect, fabric_ui::Direction::Vertical);
        let r = inner.combo("", selected, options);
        inner.access(&r, Role::ComboBox, label);
        r
    };
    let t = &mut ui.ctx().theme;
    (t.field_bg, t.field_bg_hovered, t.text, t.separator) = saved;
    r
}

/// The colour the current page's link is drawn in (Web UI's `--color-active`), and its text.
pub fn active(ui: &Ui) -> (Color, Color) {
    let theme = ui.theme();
    let bg = theme.named_color("active").unwrap_or(theme.button_on.idle.bg);
    (bg, text_on(bg))
}

/// A nav link: `icon` (an icon's piped form, or none) and `name`, across the width it's given, the current page's
/// (`selected`) in the active colour. A screen reader reads it as a toggle, pressed when it's the current page.
/// How wide a nav link (or with `group`, a folder with its caret) is with its whole name showing: what the nav
/// widens to, as Web UI's nav takes its content's width.
pub fn nav_item_width(ui: &mut Ui, icon: &str, name: &str, indent: f32, group: bool) -> f32 {
    let size = ui.theme().text_size * 1.1;
    let text = ui.layout_text(name, size, None).size.x;
    8.0 + indent + if icon.is_empty() { 0.0 } else { LINK_ICON + 8.0 } + text + 4.0 + if group { 24.0 } else { 0.0 }
}

pub fn nav_link(ui: &mut Ui, icon: &str, name: &str, selected: bool, indent: f32) -> Response {
    let width = ui.available_width();
    let rect = ui.allocate(vec2(width, LINK_H));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    let theme = ui.theme().clone();
    let (active_bg, _) = active(ui);
    let text = if selected {
        ui.paint_rect(rect, active_bg.alpha(0.35), 0.0);
        ui.paint_stroke(rect, active_bg, 0.0, 1.0);
        theme.strong_text
    } else {
        if r.hovered {
            ui.paint_rect(rect, theme.button.hovered.bg.alpha(0.35), 0.0);
        }
        theme.text
    };
    let mut x = rect.min.x + 8.0 + indent;
    if !icon.is_empty() {
        let icon_rect = Rect::from_min_size(vec2(x, rect.center().y - LINK_ICON / 2.0), vec2(LINK_ICON, LINK_ICON));
        crate::icons::paint(ui, icon, icon_rect, theme.text);
        x += LINK_ICON + 8.0;
    }
    // (Ended with "…" where the nav is narrower than it, its whole name its tooltip)
    let (galley, cut) = ui.layout_text_fitted(name, theme.text_size * 1.1, rect.max.x - 4.0 - x);
    let at = vec2(x, rect.center().y - galley.size.y / 2.0);
    ui.paint_galley(at, &galley, text);
    // (Underlined while the pointer is on it, as a link is)
    if r.hovered && !selected {
        let y = at.y + galley.size.y - 1.0;
        ui.paint_rect(Rect::from_min_max(vec2(at.x, y), vec2(at.x + galley.size.x, y + 1.0)), text, 0.0);
    }
    if r.hovered {
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.access(&r, Role::ToggleButton, name).selected = Some(selected);
    if cut {
        ui.tooltip(&r, name);
    }
    r
}

/// A folder of nav links: `icon`, `name` and a caret, opening or closing what's in it when clicked. Returns the
/// header's response and whether it's open now.
pub fn nav_group(ui: &mut Ui, icon: &str, name: &str, open: &mut bool, indent: f32) -> Response {
    let width = ui.available_width();
    let rect = ui.allocate(vec2(width, LINK_H));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    let theme = ui.theme().clone();
    if r.hovered {
        ui.paint_rect(rect, theme.button.hovered.bg.alpha(0.35), 0.0);
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    // (Indented as a link at its depth is, as Web UI's nav does a group in a group)
    let mut x = rect.min.x + 8.0 + indent;
    if !icon.is_empty() {
        let icon_rect = Rect::from_min_size(vec2(x, rect.center().y - LINK_ICON / 2.0), vec2(LINK_ICON, LINK_ICON));
        crate::icons::paint(ui, icon, icon_rect, theme.text);
        x += LINK_ICON + 8.0;
    }
    // (Room left for its caret)
    let (galley, cut) = ui.layout_text_fitted(name, theme.text_size * 1.1, rect.max.x - 4.0 - 24.0 - x);
    ui.paint_galley(vec2(x, rect.center().y - galley.size.y / 2.0), &galley, theme.text);
    // Web UI's caret: down while closed, up while open
    let caret = Rect::from_min_size(vec2(x + galley.size.x + 10.0, rect.center().y - 6.0), vec2(14.0, 12.0));
    ui.paint_triangle(caret, theme.text, if *open { 3 } else { 1 });
    if r.clicked() {
        *open = !*open;
    }
    let node = ui.access(&r, Role::Button, name);
    node.expanded = Some(*open);
    if cut {
        ui.tooltip(&r, name);
    }
    r
}

/// A plugin's choice in a cell, as the web page's `.plugin-select` is: a small pill, its text and a ▾, outlined and
/// tinted faintly in the text's colour (the outline whole while hovered), or filled in `info` or `success` when it
/// names one. A button to a screen reader, labelled with its text.
pub fn select_pill(ui: &mut Ui, text: &str, theme_name: Option<&str>) -> Response {
    let theme = ui.theme().clone();
    let size = theme.text_size * 0.9;
    let shown = format!("{text} ▾");
    let galley = ui.layout_text(&shown, size, None);
    let pad = vec2(size * 0.5, size * 0.15);
    let rect = ui.allocate(vec2(galley.size.x + pad.x * 2.0, galley.size.y + pad.y * 2.0));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    let radius = rect.height() / 2.0;
    let fill = theme_name.filter(|t| matches!(*t, "info" | "success")).and_then(|t| filled(ui, t));
    let ink = match fill {
        Some((fill, ink)) => {
            ui.paint_rect(rect, fill, radius);
            ink
        }
        None => {
            ui.paint_rect(rect, theme.text.alpha(0.06), radius);
            ui.paint_stroke(rect, theme.text.alpha(if r.hovered { 1.0 } else { 0.25 }), radius, 1.0);
            theme.text
        }
    };
    ui.paint_galley(rect.min + pad, &galley, if r.enabled { ink } else { ink.alpha(0.5) });
    if r.hovered && r.enabled {
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.access(&r, Role::Button, &shown);
    r
}

/// A one-line field and whether Enter was pressed in it, to do what it's for. `field` draws it. (The field takes Enter
/// to end its edit and gives focus up, so asking after it whether it has focus and Enter was pressed is never so:
/// 2026-12-23, Enter did nothing in a website's address, nor in four other fields.)
pub fn entered(ui: &mut Ui, field: impl FnOnce(&mut Ui) -> Response) -> (Response, bool) {
    let m = ui.modifiers();
    let enter = ui.key_pressed(fabric_ui::Key::Enter) && !(m.command || m.ctrl || m.alt);
    let r = field(ui);
    let done = enter && r.lost_focus && !ui.key_pressed(fabric_ui::Key::Enter);
    (r, done)
}

/// Text that's a link: in the text's own colour (white or black for the page, never a decorative colour: Erik's
/// standard, as the web app's `.plugin-link { color: inherit }`), underlined, and a link to a screen reader. Longer
/// than the room left on its row, it ends with "…", its whole text the tooltip (a plugin's long link ran past its
/// alert). In a row that wraps it goes onto the next line instead, and is cut only when a whole line is too short for it
/// (2026-12-23: a task's Open link after a long sentence was only "…").
pub fn link(ui: &mut Ui, text: &str) -> Response {
    let theme = ui.theme().clone();
    let left = ui.available_width();
    let wraps = matches!(ui.direction(), fabric_ui::Direction::Horizontal { wrap: true });
    let most = if wraps && ui.layout_text(text, theme.text_size, None).size.x > left { ui.max_rect().width() } else { left };
    let (galley, cut) = if most.is_finite() { ui.layout_text_fitted(text, theme.text_size, most.max(0.0)) } else { (ui.layout_text(text, theme.text_size, None), false) };
    let rect = ui.allocate(vec2(galley.size.x, galley.size.y));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    ui.paint_galley(rect.min, &galley, theme.text);
    ui.paint_rect(Rect::from_min_max(vec2(rect.min.x, rect.max.y - 1.0), rect.max), theme.text, 0.0);
    if r.hovered {
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.access(&r, Role::Link, text);
    if cut {
        ui.tooltip(&r, text);
    }
    r
}

/// The icon `webui-alert` shows for a variant.
fn alert_icon(variant: &str) -> &'static str {
    match variant {
        "danger" => "octo_exclamation|bordered|backing",
        "success" => "circle_thumbs-up|fill|shade:tri|bordered|backing",
        "info" => "circle_exclamation|bordered|backing",
        _ => "triangle_exclamation|bordered|backing",
    }
}

/// Web UI's quote (`webui-quote`, a markdown `>` quote): the text in the page's own colour on a faint panel, with a bar
/// of the theme `variant`'s colour down its left side (an alert is the whole box in that colour, which a quote isn't).
pub fn quote(ui: &mut Ui, text: &str, variant: &str) {
    let theme = ui.theme().clone();
    let bar = color(ui, variant).unwrap_or(theme.accent);
    let width = ui.available_width();
    let (bar_w, pad) = (6.0, vec2(theme.button_padding.x * 1.5, theme.button_padding.y + 2.0));
    let galley = ui.layout_text(text, theme.text_size, Some((width - bar_w - pad.x * 2.0).max(40.0)));
    let rect = ui.allocate(vec2(width, galley.size.y + pad.y * 2.0));
    ui.paint_rect(rect, theme.text.alpha(0.06), 0.0);
    ui.paint_rect(Rect::from_min_size(rect.min, vec2(bar_w, rect.height())), bar, 0.0);
    let at = vec2(rect.min.x + bar_w + pad.x, rect.min.y + pad.y);
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::HOVER);
    let selected = ui.select_painted(&r, at, &galley, text);
    ui.paint_galley(at, &galley, theme.text);
    ui.access(&r, Role::Label, text).text_selection = selected;
}

/// A message in Web UI's colour for `variant` (`info`, `success`, `warning` or `danger`), with its icon, as
/// `webui-alert` draws one; with a close button when `closable`. Returns whether it was closed.
/// One saying Claude Code isn't signed in, or soon won't be, has a **Sign In** button beside it, whichever screen says it, which the shell
/// runs (`take_sign_in`).
pub fn alert(ui: &mut Ui, text: &str, variant: &str, closable: bool) -> bool {
    if !text.contains(taskproxy::shell_view::CLAUDE_SIGNED_OUT) && !text.starts_with(crate::claude_login::ENDS) {
        return alert_box(ui, text, variant, closable);
    }
    let (closed, button) = alert_beside(ui, text, variant, closable, &Action::icon("Sign In", "user", "primary"));
    if button.clicked() {
        SIGN_IN.set(true);
    }
    closed
}

thread_local! {
    /// Whether an alert's Sign In was clicked, until the shell drawing it takes it, in the same frame.
    static SIGN_IN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether an alert's **Sign In** to Claude Code was clicked since this was last asked.
pub fn take_sign_in() -> bool {
    SIGN_IN.take()
}

/// The alert itself (`alert`).
fn alert_box(ui: &mut Ui, text: &str, variant: &str, closable: bool) -> bool {
    let theme = ui.theme().clone();
    let (bg, ink) = filled(ui, variant).unwrap_or((theme.accent, text_on(theme.accent)));
    let width = ui.available_width();
    let pad = vec2(theme.button_padding.x * 1.5, theme.button_padding.y + 4.0);
    let icon = (theme.text_size * 1.6).round();
    let close = if closable { theme.row_height } else { 0.0 };
    let wrap = (width - pad.x * 2.0 - icon - 8.0 - close).max(40.0);
    let galley = ui.layout_text(text, theme.text_size, Some(wrap));
    let h = galley.size.y.max(icon) + pad.y * 2.0;
    let rect = ui.allocate(vec2(width, h));
    ui.paint_rect(rect, bg, theme.radius);
    let icon_rect = Rect::from_min_size(vec2(rect.min.x + pad.x, rect.center().y - icon / 2.0), vec2(icon, icon));
    let spec = alert_icon(variant);
    if let Some(glyph) = crate::icons::glyph(&fabric_ui::IconSpec::parse(spec).name) {
        let style = fabric_ui::IconSpec::parse(spec).style;
        let colors = fabric_ui::IconColors { main: ink, offset: bg, count_bg: ink, count_text: bg };
        ui.paint_styled_icon(&glyph, &style, icon_rect, &colors);
    }
    let at = vec2(icon_rect.max.x + 8.0, rect.center().y - galley.size.y / 2.0);
    // (Ids from what it says, not how many widgets are above it, so one shown or gone never moves the ids of what's
    // under it, and with them the focus of a field being typed in, 2026-12-21. The same words twice are told apart.)
    let mut nth = 0;
    let mut id = ui.make_id(("alert", text, nth));
    while ui.access_get(id).is_some() {
        nth += 1;
        id = ui.make_id(("alert", text, nth));
    }
    let r = ui.interact(rect, id, Sense::HOVER);
    // (Selected and copied as a page's text is: an error's whole message, say)
    let selected = ui.select_painted(&r, at, &galley, text);
    ui.paint_galley(at, &galley, ink);
    ui.access(&r, Role::Label, text).text_selection = selected;
    if !closable {
        return false;
    }
    let b = Rect::from_min_size(vec2(rect.max.x - close - 4.0, rect.center().y - close / 2.0), vec2(close, close));
    let bid = id.with("close");
    let br = ui.interact(b, bid, Sense::CLICK);
    if br.hovered {
        ui.paint_rect(b, ink.alpha(0.15), theme.radius);
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    crate::icons::paint(ui, "xmark", b.expand(-close * 0.2), ink);
    ui.access(&br, Role::Button, "Close");
    ui.tooltip(&br, "Close");
    br.clicked()
}

/// An alert (`alert`) and a button beside it, outside it, in one row, as a web page puts them in one flex row: the
/// alert takes the room the button leaves (Running… then Stop), so no row is spent on the button alone; the button
/// goes under it only where the room is too narrow for both. Returns the button's response.
pub fn alert_with(ui: &mut Ui, text: &str, variant: &str, action: &Action) -> Response {
    alert_beside(ui, text, variant, false, action).1
}

/// `alert_with`, closable or not: whether it was closed, and the button's response.
fn alert_beside(ui: &mut Ui, text: &str, variant: &str, closable: bool, action: &Action) -> (bool, Response) {
    let gap = ui.theme().item_spacing.x;
    let need = action.width(ui);
    let width = ui.available_width();
    // (Too narrow to share a line: the alert, then the button under it at the right, as `action_row` places it)
    if width < need + gap + 160.0 {
        let closed = alert_box(ui, text, variant, closable);
        return (closed, action_row(ui, |_| {}, std::slice::from_ref(action)).1.remove(0));
    }
    let top = ui.cursor();
    let (used, closed) = {
        let mut child = ui.child_ui(Rect::from_min_max(top, vec2(top.x + width - need - gap, top.y + 1e5)), fabric_ui::Direction::Vertical);
        let closed = alert_box(&mut child, text, variant, closable);
        (child.used_rect(), closed)
    };
    let h = button_height(ui);
    let y = (used.center().y - h / 2.0).max(top.y);
    let response = {
        let mut child = ui.child_ui(Rect::from_min_max(vec2(top.x + width - need, y), vec2(top.x + width + 1.0, y + h)), fabric_ui::Direction::Horizontal { wrap: false });
        action.ui(&mut child)
    };
    ui.allocate(vec2(width, used.height().max(y + h - top.y)));
    (closed, response)
}

/// A row of a file tree, as the web Files draws one.
pub struct TreeRow<'a> {
    /// How deep it is (0 at the top).
    pub depth: usize,
    /// Its icon's piped form.
    pub icon: &'a str,
    pub name: &'a str,
    /// The folder it's in, shown after its name (for a file a filter found).
    pub folder: Option<&'a str>,
    pub chosen: bool,
    /// Left out by `.gitignore`: dimmed.
    pub ignored: bool,
    /// A folder's: whether it's open.
    pub expanded: Option<bool>,
    /// Git's mark: `M`, `A` or `D`.
    pub mark: Option<char>,
    /// Has changes not saved.
    pub unsaved: bool,
}

/// What a tree row's git mark says.
pub fn mark_title(mark: char) -> &'static str {
    match mark {
        'A' => "New, not committed",
        'D' => "Deleted, not committed",
        _ => "Changed, not committed",
    }
}

/// How much room a `tree_row` takes, with the space after it (`Ui::near_view`'s height).
pub fn tree_row_room(ui: &Ui) -> f32 {
    ui.theme().row_height + 4.0 + ui.theme().item_spacing.y
}

/// A `tree_row` drawn under `source` when it's near what's in view (or `always`): its widget's id either way, and
/// what happened to it when it was drawn.
pub fn tree_row_near(ui: &mut Ui, source: impl std::hash::Hash, always: bool, row: impl FnOnce(&mut Ui) -> Response) -> (fabric_ui::Id, Option<Response>) {
    let room = tree_row_room(ui);
    match ui.near_view(&source, Some(room), always, row) {
        Some(r) => (r.id, Some(r)),
        // (The first widget drawn there is the row)
        None => (ui.push_id(&source, |ui| ui.next_id()), None),
    }
}

/// A row of a file tree: its icon, name (and folder), and on the right its git mark and a dot when it has changes
/// not saved. A screen reader reads it as a tree item, selected when chosen and saying whether a folder is open.
pub fn tree_row(ui: &mut Ui, row: &TreeRow) -> Response {
    let theme = ui.theme().clone();
    let h = theme.row_height + 4.0;
    let width = ui.available_width();
    let rect = ui.allocate(vec2(width, h));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    if row.chosen {
        let info = color(ui, "info").unwrap_or(theme.accent);
        ui.paint_rect(rect, info.alpha(0.2), theme.radius);
    } else if r.hovered {
        ui.paint_rect(rect, theme.text.alpha(0.08), theme.radius);
    }
    let fade = if row.ignored { 0.5 } else { 1.0 };
    let mut x = rect.min.x + 6.0 + row.depth as f32 * 16.0;
    let side = (theme.text_size * 1.4).round();
    let icon_rect = Rect::from_min_size(vec2(x, rect.center().y - side / 2.0), vec2(side, side));
    crate::icons::paint(ui, row.icon, icon_rect, theme.text);
    if row.ignored {
        // (Dimmed as the web one is: the panel drawn over it, half through)
        ui.paint_rect(icon_rect, theme.panel_bg.alpha(0.5), 0.0);
    }
    x += side + 6.0;
    let right = rect.max.x - 6.0;
    let mut right_x = right;
    if let Some(mark) = row.mark {
        let c = match mark {
            'A' => color(ui, "success"),
            'D' => color(ui, "danger"),
            _ => color(ui, "warning"),
        }
        .unwrap_or(theme.accent);
        let g = ui.layout_text(&mark.to_string(), theme.small_text_size, None);
        right_x -= g.size.x;
        ui.paint_galley(vec2(right_x, rect.center().y - g.size.y / 2.0), &g, readable(c, theme.panel_bg));
        right_x -= 6.0;
    }
    if row.unsaved {
        let g = ui.layout_text("●", theme.small_text_size, None);
        right_x -= g.size.x;
        ui.paint_galley(vec2(right_x, rect.center().y - g.size.y / 2.0), &g, theme.text);
        right_x -= 6.0;
    }
    // (Its name, then its folder, each ended with "…" before its marks)
    let (galley, _) = ui.layout_text_fitted(row.name, theme.text_size, right_x - 4.0 - x);
    let text = theme.text.alpha(fade);
    ui.paint_galley(vec2(x, rect.center().y - galley.size.y / 2.0), &galley, text);
    if let Some(folder) = row.folder.filter(|f| !f.is_empty()) {
        let at = x + galley.size.x + 8.0;
        if at < right_x - 24.0 {
            let (g, _) = ui.layout_text_fitted(folder, theme.small_text_size, right_x - 4.0 - at);
            ui.paint_galley(vec2(at, rect.center().y - g.size.y / 2.0), &g, theme.weak_text);
        }
    }
    if r.hovered {
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    let mut tip = row.name.to_string();
    if row.ignored {
        tip.push_str(" (ignored by .gitignore)");
    }
    if let Some(mark) = row.mark {
        tip = format!("{tip} ({})", mark_title(mark).to_lowercase());
    }
    ui.tooltip(&r, &tip);
    let node = ui.access(&r, Role::TreeItem, row.name);
    node.selected = Some(row.chosen);
    node.expanded = row.expanded;
    r
}

/// `c`, moved toward white or black until it reads on `bg`.
fn readable(c: Color, bg: Color) -> Color {
    fabric_ui::readable(c, &[bg], 3.0)
}

/// The header's bar, `rect`, in the title colour; returns the colour its text is drawn in.
pub fn title_bar(ui: &mut Ui, rect: Rect) -> Color {
    let theme = ui.theme().clone();
    let bg = theme.named_color("title").unwrap_or(theme.header_bg);
    ui.paint_rect(rect, bg, 0.0);
    text_on(bg)
}

/// The icons a project's or repo's git status shows, as the web app's `gitStatusMarkersHtml` has them: its CI result,
/// then its changed files, commits behind and commits ahead, each count a badge on its icon (Web UI's icon specs).
pub fn git_marker_specs(status: &serde_json::Value, ci: &serde_json::Value) -> Vec<String> {
    let mut specs = Vec::new();
    match ci["state"].as_str() {
        Some("running") => specs.push(String::from("spinner|theme:info")),
        Some("success") => specs.push(String::from("check|theme:success")),
        Some("failure") => specs.push(String::from("xmark|theme:danger")),
        _ => {}
    }
    for (key, icon, theme) in [("changes", "code-commit", "info"), ("behind", "download", "danger"), ("ahead", "upload", "success")] {
        if let Some(n) = status[key].as_u64().filter(|n| *n > 0) {
            specs.push(format!("{icon}|theme:{theme}|count:{n}"));
        }
    }
    specs
}

/// Draws a git status's icons (`git_marker_specs`) at the end of `row`, each in its colour; returns how wide they are.
pub fn git_markers(ui: &mut Ui, status: &serde_json::Value, ci: &serde_json::Value, row: Rect) -> f32 {
    // (Web UI's icons are 3ch tall, about 1.65 of the text's size, within the row)
    let side = (ui.theme().text_size * 1.65).min(row.height());
    git_markers_sized(ui, status, ci, row, side)
}

/// `git_markers` with each icon `side` pixels square, as a project's tile has them: as tall as its badge row.
pub fn git_markers_sized(ui: &mut Ui, status: &serde_json::Value, ci: &serde_json::Value, row: Rect, side: f32) -> f32 {
    let specs = git_marker_specs(status, ci);
    // (A count's bubble sits over its icon's top right corner: the gap leaves it room, so it never covers the next)
    let gap = (side * 0.45).max(4.0);
    let mut x = row.max.x - 4.0 - side * 0.3;
    for spec in specs.iter().rev() {
        x -= side;
        let theme = spec.split('|').find_map(|p| p.strip_prefix("theme:")).unwrap_or("info");
        let color = color(ui, theme).unwrap_or(ui.theme().text);
        crate::icons::paint(ui, spec, Rect::from_min_size(vec2(x, row.center().y - side / 2.0), vec2(side, side)), color);
        x -= gap;
    }
    row.max.x - x
}

/// How many pixels a side an SVG picture is drawn at for a texture (it's shown smaller, scaled): enough for a
/// project's icon on a card at twice the screen's pixels.
const SVG_PICTURE_PX: u32 = 256;

/// A picture file's pixels: PNG, JPEG, GIF or WebP decoded, or an SVG drawn in its own colours (a project's logo is
/// often one), as the web app's `<img>` shows any of them.
pub fn decode_picture(bytes: &[u8]) -> Option<fabric_ui::images::DecodedImage> {
    #[cfg(test)]
    DECODED_HERE.with(|n| n.set(n.get() + 1));
    if let Ok(image) = fabric_ui::images::decode(bytes) {
        return Some(image);
    }
    let text = std::str::from_utf8(bytes).ok()?;
    if !text.contains("<svg") {
        return None;
    }
    // (In full colour, gradients, transforms and blurs as a browser draws them, 2026-12-05: an icon's flat colours
    // left most logos black)
    fabric_ui::svg::rasterize(text, SVG_PICTURE_PX, SVG_PICTURE_PX).ok()
}

#[cfg(test)]
thread_local! {
    /// How many pictures `decode_picture` decoded on this thread, for tests that check a screen leaves it to another.
    pub static DECODED_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Web UI's paper (`--color-paper`) and the text on it, which no theme changes.
pub const PAPER: u32 = 0xecddcb;
pub const PAPER_INK: u32 = 0x101010;

/// A text area as Web UI's `webui-input-message` draws one: on paper, in dark ink, framed in the colour `theme` (the
/// page's line for none), under a bar in that colour naming it when `label` is given. `hint` names it to a screen
/// reader and shows while it's empty.
pub fn message_field(ui: &mut Ui, text: &mut String, label: Option<&str>, hint: &str, rows: usize, theme: &str) -> Response {
    message_box(ui, text, label, hint, fabric_ui::widgets::TextBoxOptions { rows, ..Default::default() }, theme)
}

/// `message_field` with the box `options` say (such as the tallest it gets, for one with buttons under it to keep in
/// view).
pub fn message_box(ui: &mut Ui, text: &mut String, label: Option<&str>, hint: &str, options: fabric_ui::widgets::TextBoxOptions, theme: &str) -> Response {
    let frame = color(ui, theme);
    if let (Some(label), Some((bg, ink))) = (label, filled(ui, theme)) {
        let bar = ui.allocate(vec2(ui.available_width(), ui.theme().row_height));
        ui.paint_rect(bar, bg, 0.0);
        let g = ui.layout_text(label, ui.theme().small_text_size, None);
        ui.paint_galley(vec2(bar.min.x + 8.0, bar.center().y - g.size.y / 2.0), &g, ink);
    }
    let saved = ui.theme().clone();
    {
        let (paper, ink) = (hex(PAPER), hex(PAPER_INK));
        let t = &mut ui.ctx().theme;
        t.field_bg = paper;
        t.field_bg_hovered = paper;
        t.text = ink;
        t.strong_text = ink;
        t.weak_text = ink.lerp(paper, 0.4);
        t.separator = frame.unwrap_or(saved.separator);
        // (Focus in Web UI's info colour, as its fields have it)
        t.field_border_focused = hex(0x0b78ce);
        t.selection = hex(0x0b78ce).alpha(0.35);
    }
    let r = ui.text_box(text, hint, options);
    ui.ctx().theme = saved;
    r
}

/// A select whose options open as a grid of tiles (Web UI's `webui-select`), each its monogram: `select_with` for
/// pictures, tooltips and tile size.
pub fn select(ui: &mut Ui, label: &str, at: &mut usize, labels: &[&str]) -> Response {
    select_with(ui, label, at, labels, &[], fabric_ui::TileSelect::default())
}

/// `select`, each option drawn with the Web UI icon `icons[i]` ("" or past the end: its monogram), as `look` says.
pub fn select_with(ui: &mut Ui, label: &str, at: &mut usize, labels: &[&str], icons: &[&str], look: fabric_ui::TileSelect) -> Response {
    ui.tile_select_with(label, at, labels, look, |ui, i, part, rect| match (part, icons.get(i)) {
        (fabric_ui::TilePart::Picture, Some(icon)) if !icon.is_empty() => {
            let color = color(ui, "title").unwrap_or(ui.theme().accent);
            crate::icons::paint(ui, icon, rect, color);
            1.0
        }
        _ => 0.0,
    })
}

/// Web UI's spacing (`--padding`).
pub const PADDING: f32 = 8.0;

/// A Web UI tabs' bar (`webui-tabs` with `theme`): each tab an icon and its name (`tabs`: names, then icons), the one
/// `selected` in the active colour, wrapping onto more rows when they don't fit, and Web UI's toggle at the row's end
/// that shows them as just their icons (`icons`), each named by its tooltip. A screen reader hears them as tabs by
/// name either way. True when another tab was chosen.
pub fn web_tabs(ui: &mut Ui, selected: &mut usize, tabs: &[(&str, &str)], icons: &mut bool, theme: &str) -> bool {
    let t = ui.theme().clone();
    let base = color(ui, theme).unwrap_or(t.tab.idle.bg);
    let (on_bg, _) = active(ui);
    let h = t.row_height.max(t.text_size + t.button_padding.y * 2.0);
    let (side, gap, pad) = (t.text_size, (t.button_padding.x * 0.5).round(), t.button_padding.x);
    let start = ui.cursor();
    let w = ui.available_width().max(h * 2.0);
    // Each tab's place, onto a new row when the row is full (the first row keeps the toggle's room at its end)
    let galleys: Vec<_> = tabs.iter().map(|(name, _)| ui.layout_text(name, t.text_size, None)).collect();
    let mut rects = Vec::with_capacity(tabs.len());
    let (mut x, mut y, mut row) = (start.x, start.y, 0);
    for g in &galleys {
        let room = if row == 0 { w - h } else { w };
        let want = if *icons { h } else { (pad * 2.0 + side + gap + g.size.x).min(room) };
        if x > start.x && x + want > start.x + room {
            (x, y, row) = (start.x, y + h, row + 1);
        }
        rects.push(Rect::from_min_size(vec2(x, y), vec2(want, h)));
        x += want;
    }
    let bar = Rect::from_min_max(start, vec2(start.x + w, y + h));
    // (The bar: the theme's colour, 30% over the page)
    ui.paint_rect(bar, base.lerp(t.panel_bg, 0.7), t.radius);
    let mut changed = false;
    for (i, ((name, icon), rect)) in tabs.iter().zip(&rects).enumerate() {
        let id = ui.next_id();
        let r = ui.interact(*rect, id, Sense::CLICK);
        let on = i == *selected;
        let bg = if on { on_bg } else if r.hovered { base.lerp(Color::WHITE, 0.12) } else { base };
        ui.paint_rect(*rect, bg, t.radius);
        let ink = text_on(bg);
        if *icons {
            crate::icons::paint(ui, icon, Rect::from_min_size(rect.center() - vec2(side, side) * 0.5, vec2(side, side)), ink);
            ui.tooltip(&r, name);
        } else {
            let left = rect.min.x + pad;
            crate::icons::paint(ui, icon, Rect::from_min_size(vec2(left, rect.center().y - side * 0.5), vec2(side, side)), ink);
            let room = (rect.width() - pad * 2.0 - side - gap).max(0.0);
            let g = if galleys[i].size.x > room + 0.5 { ui.layout_text_fitted(name, t.text_size, room).0 } else { galleys[i].clone() };
            ui.paint_galley(vec2(left + side + gap, rect.center().y - g.size.y * 0.5), &g, ink);
            if g.size.x + 0.5 < galleys[i].size.x {
                ui.tooltip(&r, name);
            }
        }
        if r.hovered {
            ui.set_cursor_icon(CursorIcon::PointingHand);
        }
        ui.access(&r, Role::Tab, name).selected = Some(on);
        if r.clicked() && !on {
            *selected = i;
            changed = true;
        }
    }
    // Web UI's toggle: inward arrows to show just icons, outward to show names again
    let (spec, label) = if *icons { ("expand", "Show tab names") } else { ("compress", "Show tabs as icons") };
    let toggle = Rect::from_min_size(vec2(start.x + w - h, start.y), vec2(h, h));
    let id = ui.next_id();
    let r = ui.interact(toggle, id, Sense::CLICK);
    if r.hovered {
        ui.paint_rect(toggle.expand(-2.0), t.text.alpha(0.08), t.radius);
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    crate::icons::paint(ui, spec, Rect::from_min_size(toggle.center() - vec2(side, side) * 0.5, vec2(side, side)), text_on(base.lerp(t.panel_bg, 0.7)));
    ui.access(&r, Role::ToggleButton, label).selected = Some(*icons);
    ui.tooltip(&r, label);
    if r.clicked() {
        *icons = !*icons;
    }
    ui.allocate(bar.size());
    changed
}

/// Paints the frame Web UI's tabs draw round what a tab shows (`webui-tabs`' section): a line in the colour `theme`
/// from `top` (the bar's foot) to the bottom of what's placed since.
pub fn tab_frame(ui: &mut Ui, top: f32, theme: &str) {
    let t = ui.theme().clone();
    let line = color(ui, theme).unwrap_or(t.separator);
    let (left, w) = (ui.max_rect().min.x, ui.available_width());
    let bottom = ui.cursor().y.max(top + 1.0);
    ui.paint_stroke(Rect::from_min_max(vec2(left, top), vec2(left + w, bottom)), line, t.radius, 1.0);
    ui.add_space(PADDING);
}

/// Text in bold (a `<strong>` or an `h4`), at `size`, cut with "…" to the width it has.
pub fn strong_sized(ui: &mut Ui, text: &str, size: f32) -> Response {
    let t = ui.theme().clone();
    let most = ui.available_width();
    let (g, cut) = if most.is_finite() { ui.layout_text_fitted(text, size, most.max(0.0)) } else { (ui.layout_text(text, size, None), false) };
    let rect = ui.allocate(vec2(g.size.x + 0.6, g.size.y));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::HOVER);
    let selected = ui.select_painted(&r, rect.min, &g, text);
    // (Bold drawn twice, a little apart, as the default font has no bold face)
    ui.paint_galley(rect.min, &g, t.strong_text);
    ui.paint_galley(rect.min + vec2(0.6, 0.0), &g, t.strong_text);
    ui.access(&r, Role::Label, text).text_selection = selected;
    if cut {
        ui.tooltip(&r, text);
    }
    r
}

/// Text in bold at the normal size.
pub fn strong(ui: &mut Ui, text: &str) -> Response {
    let size = ui.theme().text_size;
    strong_sized(ui, text, size)
}

/// Text in the theme's weak colour at `size`, on one line cut with "…" to the width it has.
pub fn weak_sized(ui: &mut Ui, text: &str, size: f32) -> Response {
    let t = ui.theme().clone();
    let most = ui.available_width();
    let (g, cut) = if most.is_finite() { ui.layout_text_fitted(text, size, most.max(0.0)) } else { (ui.layout_text(text, size, None), false) };
    let rect = ui.allocate(g.size);
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::HOVER);
    let selected = ui.select_painted(&r, rect.min, &g, text);
    ui.paint_galley(rect.min, &g, t.weak_text);
    ui.access(&r, Role::Label, text).text_selection = selected;
    if cut {
        ui.tooltip(&r, text);
    }
    r
}

/// What `f` places, `left` and `right` in from the sides, taking the room it used.
pub fn inset<R>(ui: &mut Ui, left: f32, right: f32, f: impl FnOnce(&mut Ui) -> R) -> R {
    let start = ui.cursor();
    let w = (ui.available_width() - left - right).max(0.0);
    let inner = Rect::from_min_size(vec2(start.x + left, start.y), vec2(w, 1e6));
    let (r, used) = {
        let mut child = ui.child_ui(inner, fabric_ui::Direction::Vertical);
        let r = f(&mut child);
        (r, child.used_rect())
    };
    let bottom = if used.height() > 0.0 { used.max.y } else { start.y };
    ui.reserve(Rect::from_min_max(start, vec2(start.x + left + w + right, bottom)));
    r
}

/// A bordered box across the width (a card, as the web app's `.plugin-card` and `.language-pack` are): a faint line
/// round it, Web UI's padding inside, on `bg`, and down its left side a bar in `accent`, when given.
pub fn bordered<R>(ui: &mut Ui, bg: Color, accent: Option<Color>, f: impl FnOnce(&mut Ui) -> R) -> (R, Rect) {
    let t = ui.theme().clone();
    let bar = if accent.is_some() { 4.0 } else { 0.0 };
    let (r, rect) = ui.frame(bg, PADDING, |ui| inset(ui, bar, 0.0, f));
    ui.paint_stroke(rect, t.text.alpha(0.25), t.radius, 1.0);
    if let Some(accent) = accent {
        ui.paint_rect(Rect::from_min_size(rect.min, vec2(bar, rect.height())), accent, t.radius.min(2.0));
    }
    (r, rect)
}

/// A command to run, in code (wrapped), with its Run button on the same line at its right, as Web UI shows a step's
/// command; under it only when the row is too narrow for the command at 16em. Whether Run was clicked.
pub fn command_run(ui: &mut Ui, code: &str) -> bool {
    let t = ui.theme().clone();
    let run_w = icon_buttons_width(ui, &["Run"], 0.0);
    let w = ui.available_width();
    let beside = w >= 256.0 + PADDING + run_w;
    let code_w = if beside { w - run_w - PADDING } else { w };
    let start = ui.cursor();
    let (_, rect) = {
        let mut c = ui.child_ui(Rect::from_min_size(start, vec2(code_w, 1e6)), fabric_ui::Direction::Vertical);
        let size = (t.text_size * 0.85).round();
        c.frame(t.text.alpha(0.1), PADDING * 0.5, |ui| {
            let g = ui.layout_text_in(code, t.code_font, size, Some(ui.available_width()));
            let at = ui.allocate(g.size);
            let id = ui.next_id();
            let r = ui.interact(at, id, Sense::HOVER);
            // (Selected and copied as other text is: a step's command, to run elsewhere)
            let selected = ui.select_painted(&r, at.min, &g, code);
            ui.paint_galley(at.min, &g, t.text);
            ui.access(&r, Role::Label, code).text_selection = selected;
        })
    };
    if beside {
        let mut b = ui.child_ui(Rect::from_min_size(vec2(start.x + code_w + PADDING, start.y), vec2(run_w, 1e6)), fabric_ui::Direction::Vertical);
        let clicked = icon_button(&mut b, "play", "Run", "success").clicked();
        let used = b.used_rect();
        ui.reserve(Rect::from_min_max(start, vec2(start.x + w, rect.max.y.max(used.max.y))));
        clicked
    } else {
        ui.reserve(rect);
        icon_button(ui, "play", "Run", "success").clicked()
    }
}


/// A short bit of code (a file extension) on a faint chip, as the web app's `<code>` in a pack's files.
pub fn code_chip(ui: &mut Ui, text: &str) -> Response {
    let t = ui.theme().clone();
    let size = (t.text_size * 0.85).round();
    let g = ui.layout_text_in(text, t.code_font, size, None);
    let rect = ui.allocate(vec2(g.size.x + 0.8 * size, g.size.y + 2.0));
    ui.paint_rect(rect, t.text.alpha(0.1), t.radius.min(4.0));
    let at = vec2(rect.min.x + 0.4 * size, rect.min.y + 1.0);
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::HOVER);
    let selected = ui.select_painted(&r, at, &g, text);
    ui.paint_galley(at, &g, t.text);
    ui.access(&r, Role::Label, text).text_selection = selected;
    r
}

/// A word on a state, outlined in `color` and written in it (the web app's `.pack-state`).
pub fn outlined_pill(ui: &mut Ui, text: &str, color: Color) -> Response {
    let t = ui.theme().clone();
    let size = (t.text_size * 0.85).round();
    let g = ui.layout_text(text, size, None);
    let rect = ui.allocate(vec2(g.size.x + 1.2 * size, g.size.y + 0.2 * size));
    ui.paint_stroke(rect, color, rect.height() * 0.5, 1.0);
    ui.paint_galley(vec2(rect.min.x + 0.6 * size, rect.min.y + 0.1 * size), &g, color);
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::HOVER);
    ui.access(&r, Role::Label, text);
    r
}

/// How wide `outlined_pill` draws `text`.
pub fn outlined_pill_width(ui: &mut Ui, text: &str) -> f32 {
    let size = (ui.theme().text_size * 0.85).round();
    ui.layout_text(text, size, None).size.x + 1.2 * size
}

/// How wide `icon_button`s with `texts` are side by side (with `gap` between them), to place them at a row's end.
pub fn icon_buttons_width(ui: &mut Ui, texts: &[&str], gap: f32) -> f32 {
    let t = ui.theme().clone();
    let one = |ui: &mut Ui, text: &str| t.text_size + (t.button_padding.x * 0.5).round() + ui.layout_text(text, t.text_size, None).size.x + t.button_padding.x * 2.0;
    let each: f32 = texts.iter().map(|text| one(ui, text)).sum();
    (each + gap * texts.len().saturating_sub(1) as f32).ceil()
}

/// How narrow a block's container is before each part of a `name: field` row is on its own line.
pub const NARROW_FIELDS: f32 = 400.0;
/// How many characters wide a field starts.
const FIELD_CHARS: usize = 10;

/// A field as wide as `FIELD_CHARS` characters, growing with what's typed up to the row's width (all of it, on a line
/// of its own, when `full`), drawn after its name in a `horizontal_wrapped` row, which puts it on the next line once
/// it's wider than the room left after the name. With `lines`, it's a row tall for each line it holds (up to 8; Enter
/// adds a line, for an address or a note); without, one line.
pub fn growing_field(ui: &mut Ui, text: &mut String, hint: &str, full: bool, lines: bool) -> Response {
    let theme = ui.theme().clone();
    let least = ui.layout_text(&"0".repeat(FIELD_CHARS), theme.text_size, None).size.x;
    let widest = text.lines().map(|line| ui.layout_text(line, theme.text_size, None).size.x).fold(0.0, f32::max);
    let room = (ui.max_rect().max.x - ui.max_rect().min.x).max(least);
    if lines {
        // (Its rows as they wrap in it, with the box's own button beside them)
        let beside = ui.text_box_width(0.0);
        let width = if full { room } else { ui.text_box_width(least.max(widest)).min(room) };
        let line = ui.layout_text("Ag", theme.text_size, None).size.y;
        let tall = ui.layout_text(text, theme.text_size, Some((width - beside).max(1.0))).size.y;
        let rows = ((tall / line).round() as usize).clamp(1, 8);
        return ui.text_box(text, hint, fabric_ui::widgets::TextBoxOptions { rows, width, ..Default::default() });
    }
    let width = if full { room } else { (least.max(widest) + theme.button_padding.x * 2.0 + 4.0).min(room) };
    let rect = ui.allocate(vec2(width, theme.row_height));
    ui.child_ui(rect, fabric_ui::Direction::Vertical).text_edit(text, hint)
}

/// A one-line text field as Web UI's `webui-input-text` draws one: its `label` before it and the field filling the
/// rest of the row (the label above it when the row is under 400 points, as Web UI's container query has it),
/// `hint` showing while it's empty, and its value drawn as dots when `secret`. Named by its label.
pub fn text_field(ui: &mut Ui, label: &str, text: &mut String, hint: &str, secret: bool) -> Response {
    let stacked = ui.available_width() < 400.0;
    text_field_as(ui, label, text, hint, secret, stacked)
}

/// `text_field` with its label always above it, as fields side by side in a row are (lined up along their bottoms
/// with the row's buttons).
pub fn text_field_above(ui: &mut Ui, label: &str, text: &mut String, hint: &str, secret: bool) -> Response {
    text_field_as(ui, label, text, hint, secret, true)
}

fn text_field_as(ui: &mut Ui, label: &str, text: &mut String, hint: &str, secret: bool, stacked: bool) -> Response {
    let t = ui.theme().clone();
    let size = (t.text_size * 0.9).round();
    let w = ui.available_width();
    let g = ui.layout_text(label, size, None);
    let start = ui.cursor();
    let label_w = if stacked { w } else { (g.size.x + PADDING).min(w * 0.4) };
    let label_rect = if stacked { Rect::from_min_size(start, vec2(w, g.size.y)) } else { Rect::from_min_size(start, vec2(label_w, t.row_height)) };
    let room = (label_w - if stacked { 0.0 } else { PADDING }).max(0.0);
    let (shown, cut) = if g.size.x > room + 0.5 { ui.layout_text_fitted(label, size, room) } else { (g, false) };
    let at = if stacked { label_rect.min } else { vec2(label_rect.min.x + PADDING, label_rect.center().y - shown.size.y * 0.5) };
    ui.paint_galley(at, &shown, t.text);
    let field = if stacked {
        Rect::from_min_size(vec2(start.x, label_rect.max.y + 2.0), vec2(w, t.row_height))
    } else {
        Rect::from_min_size(vec2(start.x + label_w + PADDING, start.y), vec2((w - label_w - PADDING).max(0.0), t.row_height))
    };
    let r = {
        let mut child = ui.child_ui(field, fabric_ui::Direction::Vertical);
        if secret { child.secret_edit(text, hint) } else { child.text_edit(text, hint) }
    };
    if let Some(node) = ui.access_get(r.id) {
        node.label = label.to_string();
    }
    if cut {
        let id = ui.next_id();
        let lr = ui.interact(label_rect, id, Sense::HOVER);
        ui.tooltip(&lr, label);
    }
    ui.allocate(vec2(w, field.max.y - start.y));
    r
}

/// Files or folders as a select shows them (the web app's `fileOptions`): each by its name, with its folder added when
/// another has the same name, and its whole path as its tooltip.
pub fn file_options(paths: &[String]) -> (Vec<String>, Vec<String>) {
    let name_of = |path: &str| path.split(['/', '\\']).rfind(|s| !s.is_empty()).unwrap_or(path).to_string();
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for path in paths {
        *counts.entry(name_of(path)).or_default() += 1;
    }
    let shown = paths
        .iter()
        .map(|path| {
            let name = name_of(path);
            let folder = path[..path.rfind(name.as_str()).unwrap_or(0)].trim_end_matches(['/', '\\']);
            if counts[&name] > 1 && !folder.is_empty() { format!("{name} ({folder})") } else { name }
        })
        .collect();
    (shown, paths.to_vec())
}

/// A progress bar across the width (Web UI's `<progress>`): `done` of it filled (0 to 1) in Web UI's colour
/// `theme`, read by a screen reader as `label` at its percent.
pub fn progress_bar(ui: &mut Ui, done: f32, label: &str, theme: &str) -> Response {
    let t = ui.theme().clone();
    let done = if done.is_finite() { done.clamp(0.0, 1.0) } else { 0.0 };
    let w = ui.available_width();
    let rect = ui.allocate(vec2(w, (t.text_size * 0.6).round().max(6.0)));
    ui.paint_rect(rect, t.text.alpha(0.15), rect.height() * 0.5);
    if done > 0.0 {
        let fill = color(ui, theme).unwrap_or(t.accent);
        ui.paint_rect(Rect::from_min_size(rect.min, vec2((rect.width() * done).max(rect.height()), rect.height())), fill, rect.height() * 0.5);
    }
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::HOVER);
    ui.access(&r, Role::ProgressIndicator, label).value = Some(format!("{}%", (done * 100.0).round() as u32));
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::Harness;

    /// A badge longer than its row wraps in it, and one that fits is one line as before (2026-12-23: the Git
    /// Controller's sync status ran past a phone's page).
    #[test]
    fn a_badge_longer_than_its_row_wraps_in_it() {
        const LONG: &str = "No remote tracking branch set. Publish this branch to synchronize.";
        let mut h = Harness::new(|ui| {
            badge(ui, "Short", "danger");
            badge(ui, LONG, "danger");
        });
        h.set_size(vec2(300.0, 300.0)).step();
        let (short, long) = (h.get(Role::Label, "Short").rect, h.get(Role::Label, LONG).rect);
        assert!(long.max.x <= 300.0 && long.height() > short.height() * 1.5, "{short:?} {long:?}");
        h.set_size(vec2(900.0, 300.0)).step();
        assert_eq!(h.get(Role::Label, LONG).rect.height(), short.height());
    }

    /// An alert that Claude Code isn't signed in offers Sign In, wide or narrow, and still closes; any other has none.
    #[test]
    fn an_alert_that_claude_code_isnt_signed_in_offers_sign_in() {
        for width in [700.0, 200.0] {
            let mut h = Harness::new_state(|ui, closed: &mut bool| *closed |= alert(ui, taskproxy::shell_view::CLAUDE_SIGNED_OUT, "danger", true), false);
            h.set_size(vec2(width, 300.0)).step();
            assert!(!take_sign_in());
            h.click(Role::Button, "Sign In").step();
            assert!(take_sign_in() && !take_sign_in(), "once");
            assert!(!*h.state());
            h.click(Role::Button, "Close").step();
            assert!(*h.state(), "{width}");
        }
        let mut h = Harness::new(|ui| _ = alert(ui, "It failed.", "danger", true));
        h.step();
        assert!(h.query(Role::Button, "Sign In").is_none());
    }

    /// An alert shown above a field being typed in leaves its focus, so every key goes into it (2026-12-21: only the
    /// first letter of a page's title was kept). The same words said twice are two alerts, each closed by its own Close.
    #[test]
    fn an_alert_shown_above_a_field_keeps_its_focus() {
        let kept = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let typed = kept.clone();
        let closed = std::rc::Rc::new(std::cell::Cell::new([false; 2]));
        let shut = closed.clone();
        let mut h = Harness::new(move |ui| {
            if !typed.borrow().is_empty() {
                let now = [alert(ui, "Not saved", "warning", true), alert(ui, "Not saved", "warning", true)];
                let was = shut.get();
                shut.set([was[0] || now[0], was[1] || now[1]]);
            }
            ui.text_edit(&mut typed.borrow_mut(), "Title");
        });
        h.steps(2);
        h.focus(Role::TextInput, "Title");
        for key in ["a", "b", "c"] {
            h.type_text(key).step();
        }
        assert_eq!(*kept.borrow(), "abc");
        let closes: Vec<Rect> = h.all(Role::Button).into_iter().filter(|b| b.label == "Close").map(|b| b.rect).collect();
        assert_eq!(closes.len(), 2);
        h.click_at(closes[1].center()).step();
        assert_eq!(closed.get(), [false, true]);
    }

    /// An alert's message is selected with the mouse and copied, as a page's text is, and so are quotes, terms and
    /// the other text these widgets paint themselves (2026-12-09: a push's long refusal in the Git Controller
    /// couldn't be copied).
    #[test]
    fn text_painted_by_alerts_quotes_and_labels_is_selected_and_copied() {
        let message = "Push rejected by remote. refs/heads/main: pre-receive hook declined";
        let mut harness = Harness::new(move |ui| {
            alert(ui, message, "danger", true);
            quote(ui, "A quote", "info");
            term(ui, "Term", "its value");
            strong(ui, "Strong");
            weak_sized(ui, "Weak", 14.0);
            code_chip(ui, "chip");
            fitted_label(ui, "Fitted", false, false);
            command_run(ui, "cargo build");
        });
        let mut drag_over = |name: &str| {
            let r = harness.get(Role::Label, name).rect;
            harness.drag_at(vec2(r.min.x + 1.0, r.center().y), vec2(r.max.x - 1.0, r.center().y), 4);
            harness.shortcut(fabric_ui::Modifiers::COMMAND, fabric_ui::Key::C);
            harness.take_copied()
        };
        assert_eq!(drag_over(message).as_deref(), Some(message));
        assert_eq!(drag_over("A quote").as_deref(), Some("A quote"));
        assert_eq!(drag_over("Strong").as_deref(), Some("Strong"));
        assert_eq!(drag_over("Weak").as_deref(), Some("Weak"));
        assert_eq!(drag_over("chip").as_deref(), Some("chip"));
        assert_eq!(drag_over("Fitted").as_deref(), Some("Fitted"));
        assert_eq!(drag_over("cargo build").as_deref(), Some("cargo build"), "a step's command");
        assert_eq!(drag_over("Term its value").as_deref(), Some("Term\nits value"));
    }

    /// Buttons at a row's right stay on one row when there's room for them all, whatever the text's size and the
    /// row's spacing (2026-12-08: Logs' Copy Shown wrapped under the others on a wide row).
    #[test]
    fn an_action_rows_buttons_stay_on_one_row_when_they_fit() {
        for (text_size, spacing) in [(13.0, 8.0), (16.0, 8.0), (16.0, 16.0), (20.0, 4.0)] {
            let mut harness = Harness::new(move |ui| {
                ui.ctx().theme.text_size = text_size;
                ui.ctx().theme.item_spacing.x = spacing;
                let actions = [
                    Action::new("Clear", "secondary"),
                    Action::new("Copy Link", "secondary").enabled(false),
                    Action::new("Copy Selected", "secondary").enabled(false),
                    Action::new("Copy Shown", "secondary"),
                ];
                action_row(ui, |ui| { ui.label("715 of 715 lines"); }, &actions);
            });
            harness.set_size(vec2(1900.0, 300.0)).steps(2);
            let tops: Vec<f32> = ["Clear", "Copy Link", "Copy Selected", "Copy Shown"].iter().map(|b| harness.get(Role::Button, b).rect.min.y).collect();
            assert!(tops.iter().all(|t| (t - tops[0]).abs() < 0.5), "{text_size} {spacing}: {tops:?}");
            assert!(harness.get(Role::Button, "Copy Shown").rect.max.x <= 1900.5);
        }
    }

    #[test]
    fn a_progress_bar_says_its_percent_and_keeps_within_its_ends() {
        let mut harness = Harness::new(|ui| {
            progress_bar(ui, 0.456, "Pulling llama3.2:3b", "success");
            ui.push_id(1, |ui| progress_bar(ui, 7.0, "Too far", "success"));
            ui.push_id(2, |ui| progress_bar(ui, f32::NAN, "Unknown", "success"));
        });
        harness.step();
        assert_eq!(harness.get(Role::ProgressIndicator, "Pulling llama3.2:3b").value.as_deref(), Some("46%"));
        assert_eq!(harness.get(Role::ProgressIndicator, "Too far").value.as_deref(), Some("100%"));
        assert_eq!(harness.get(Role::ProgressIndicator, "Unknown").value.as_deref(), Some("0%"));
    }
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn an_svg_picture_is_decoded_in_its_gradients_colours() {
        let svg = br##"<svg viewBox="0 0 10 10"><defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs><g transform="scale(0.5)"><rect width="20" height="20" fill="url(#g)"/></g></svg>"##;
        let image = decode_picture(svg).expect("an SVG picture");
        let px = image.width as usize;
        let at = |x: usize| &image.rgba[(px / 2 * px + x) * 4..(px / 2 * px + x) * 4 + 4];
        let (left, right) = (at(2), at(px - 3));
        assert!(left[0] > 230 && left[2] < 25 && left[3] == 255, "red at the left: {left:?}");
        assert!(right[2] > 230 && right[0] < 25 && right[3] == 255, "blue at the right: {right:?}");
    }

    /// A term at the end of a row that wraps, too wide for what's left of it, goes whole onto the next row (it was cut
    /// to "…" there, as the Git Controller's Sync Status was, 2026-12-07).
    #[test]
    fn a_term_too_wide_for_the_rest_of_a_wrapping_row_goes_whole_onto_the_next() {
        let whole = Rc::new(Cell::new(0.0f32));
        let seen = whole.clone();
        let mut harness = Harness::new(move |ui| {
            ui.horizontal_wrapped(|ui| {
                let w = ui.available_width();
                ui.allocate(vec2(w - 40.0, 10.0));
                let size = ui.theme().text_size;
                seen.set(ui.layout_text("Sync Status:", size, None).size.x + 5.0 + ui.layout_text("Up to date", size, None).size.x);
                term(ui, "Sync Status:", "Up to date");
            });
        });
        harness.step();
        let node = harness.get(Role::Label, "Sync Status: Up to date");
        assert!(node.rect.width() >= whole.get() - 0.5, "shown whole: {:?}, {}", node.rect, whole.get());
    }

    #[test]
    fn a_message_field_edits_its_text_and_keeps_the_page_theme_for_what_follows() {
        let text = Rc::new(std::cell::RefCell::new(String::new()));
        let seen = text.clone();
        let mut harness = Harness::new(move |ui| {
            let before = ui.theme().clone();
            message_field(ui, &mut seen.borrow_mut(), Some("Commit Message"), "Commit Message", 3, "title");
            assert_eq!(*ui.theme(), before);
        });
        harness.step();
        harness.focus(Role::MultilineTextInput, "Commit Message").type_text("Fix it").step();
        assert_eq!(*text.borrow(), "Fix it");
    }

    #[test]
    fn an_action_row_puts_cancel_at_the_left_edge_and_the_primary_action_at_the_right() {
        let row = Rc::new(Cell::new(Rect::default()));
        let seen = row.clone();
        let mut harness = Harness::new(move |ui| {
            let start = ui.cursor();
            let w = ui.available_width();
            action_row(ui, |ui| button(ui, "Cancel", "secondary"), &[Action::new("Save", "secondary"), Action::icon("Add", "plus", "primary")]);
            seen.set(Rect::from_min_size(start, vec2(w, 1.0)));
        });
        harness.step();
        let row = row.get();
        let (cancel, save, add) = (harness.get(Role::Button, "Cancel").rect, harness.get(Role::Button, "Save").rect, harness.get(Role::Button, "Add").rect);
        assert!((cancel.min.x - row.min.x).abs() < 0.5, "Cancel at the left edge: {cancel:?} in {row:?}");
        assert!((add.max.x - row.max.x).abs() < 0.5, "the primary action at the right edge: {add:?} in {row:?}");
        assert!(save.max.x <= add.min.x && cancel.max.x < save.min.x, "Cancel, then Save, then the primary action");
        assert!((cancel.center().y - add.center().y).abs() < 0.5, "on one row");
    }

    #[test]
    fn an_action_row_too_narrow_keeps_its_primary_action_last_at_the_right() {
        let row = Rc::new(Cell::new(Rect::default()));
        let seen = row.clone();
        let mut harness = Harness::new(move |ui| {
            let w = (button_height(ui) * 5.0).min(ui.available_width());
            let at = ui.cursor();
            let r = Rect::from_min_size(at, vec2(w, 400.0));
            let mut narrow = ui.child_ui(r, fabric_ui::Direction::Vertical);
            action_row(&mut narrow, |ui| button(ui, "Discard Changes", "secondary"), &[Action::new("Save", "primary")]);
            seen.set(r);
        });
        harness.step();
        let row = row.get();
        let (discard, save) = (harness.get(Role::Button, "Discard Changes").rect, harness.get(Role::Button, "Save").rect);
        assert!((save.max.x - row.max.x).abs() < 0.5, "Save at the right edge: {save:?} in {row:?}");
        assert!(save.min.y >= discard.max.y, "on a row of its own below");
        assert!((discard.min.x - row.min.x).abs() < 0.5, "Discard at the left edge");
    }

    #[test]
    fn a_nav_link_is_a_toggle_pressed_when_its_page_shows() {
        let clicked = Rc::new(Cell::new(0));
        let seen = clicked.clone();
        let mut harness = Harness::new(move |ui| {
            if nav_link(ui, "", "Start", true, 0.0).clicked() {
                seen.set(seen.get() + 1);
            }
            nav_link(ui, "", "Setup", false, 0.0);
        });
        harness.step();
        assert_eq!(harness.get(Role::ToggleButton, "Start").selected, Some(true));
        assert_eq!(harness.get(Role::ToggleButton, "Setup").selected, Some(false));
        harness.click(Role::ToggleButton, "Start").step();
        assert_eq!(clicked.get(), 1);
    }

    #[test]
    fn a_nav_group_opens_and_closes_and_says_which() {
        let open = Rc::new(Cell::new(false));
        let state = open.clone();
        let mut harness = Harness::new(move |ui| {
            let mut now = state.get();
            nav_group(ui, "", "Docs", &mut now, 0.0);
            state.set(now);
        });
        harness.step();
        assert_eq!(harness.get(Role::Button, "Docs").expanded, Some(false));
        harness.click(Role::Button, "Docs").step();
        assert!(open.get());
        assert_eq!(harness.get(Role::Button, "Docs").expanded, Some(true));
    }

    #[test]
    fn a_themed_button_is_a_button_in_web_uis_colour() {
        let clicked = Rc::new(Cell::new(false));
        let seen = clicked.clone();
        let mut harness = Harness::new(move |ui| {
            // (Web UI's message colours are its own, apart from each other; the rest are the theme's)
            let messages: Vec<Option<Color>> = ["info", "success", "warning", "danger"].iter().map(|n| color(ui, n)).collect();
            assert!(messages.iter().all(Option::is_some) && messages.iter().enumerate().all(|(i, a)| messages[i + 1..].iter().all(|b| a != b)), "{messages:?}");
            assert_eq!(color(ui, "primary"), ui.theme().named_color("primary"));
            if button(ui, "Revert All", "danger").clicked() {
                seen.set(true);
            }
        });
        harness.step();
        harness.click(Role::Button, "Revert All").step();
        assert!(clicked.get());
    }

    /// A command and its Run button share one line, Run at the right, however long the command (it wraps beside Run).
    #[test]
    fn a_commands_run_button_is_on_its_line_at_the_right() {
        let code = "bash -c 'curl -fsSL https://example.com/install.sh | bash' && echo a long command that wraps onto more lines";
        let clicked = Rc::new(Cell::new(false));
        let seen = clicked.clone();
        let mut harness = Harness::new(move |ui| {
            if command_run(ui, code) {
                seen.set(true);
            }
        });
        harness.set_size(vec2(500.0, 300.0)).step();
        let (command, run) = (harness.get(Role::Label, code).rect, harness.get(Role::Button, "Run").rect);
        assert!(run.min.x >= command.max.x, "Run after the command: {command:?} {run:?}");
        assert!(run.min.y < command.max.y && run.max.y > command.min.y, "on the command's line: {command:?} {run:?}");
        harness.click(Role::Button, "Run").step();
        assert!(clicked.get());
    }

    #[test]
    fn icon_buttons_are_buttons_named_by_their_text_or_label() {
        let clicked = Rc::new(Cell::new((false, false)));
        let seen = clicked.clone();
        let mut harness = Harness::new(move |ui| {
            ui.horizontal(|ui| {
                let write = icon_button(ui, "sparkles", "Write with AI", "tertiary").clicked();
                let book = icon_only_button(ui, "book", "Instructions for AI", "secondary").clicked();
                let (w, b) = seen.get();
                seen.set((w || write, b || book));
            });
        });
        harness.step();
        harness.click(Role::Button, "Write with AI").step();
        assert_eq!(clicked.get(), (true, false));
        harness.click(Role::Button, "Instructions for AI").step();
        assert_eq!(clicked.get(), (true, true));
    }

    #[test]
    fn a_tree_row_is_a_tree_item_saying_whether_its_chosen_and_open() {
        let mut harness = Harness::new(|ui| {
            tree_row(ui, &TreeRow { depth: 0, icon: "", name: "src", folder: None, chosen: true, ignored: false, expanded: Some(false), mark: Some('M'), unsaved: false });
            tree_row(ui, &TreeRow { depth: 1, icon: "", name: "main.rs", folder: None, chosen: false, ignored: false, expanded: None, mark: None, unsaved: true });
        });
        harness.step();
        let src = harness.get(Role::TreeItem, "src");
        assert_eq!((src.selected, src.expanded), (Some(true), Some(false)));
        assert_eq!(harness.get(Role::TreeItem, "main.rs").expanded, None);
        assert_eq!(mark_title('A'), "New, not committed");
    }

    /// Web UI's message colours keep their white text, as the web app drew it, on a colour darkened only where white
    /// wouldn't read: black reads a hair better on `success` and `info`, so it was picked for them before.
    #[test]
    fn a_filled_message_colour_keeps_its_white_text_and_darkens_until_it_reads() {
        let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let into = got.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            *into.borrow_mut() = ["info", "success", "warning", "danger"].iter().map(|n| (color(ui, n).unwrap(), filled(ui, n).unwrap())).collect();
        });
        harness.step();
        for (given, (bg, ink)) in got.borrow().iter() {
            assert_eq!(*ink, Color::WHITE);
            assert!(contrast(*ink, *bg) >= 4.5, "white on {bg:?} reads {}", contrast(*ink, *bg));
            if contrast(Color::WHITE, *given) >= 4.5 {
                assert_eq!(bg, given, "a colour white already reads on is kept");
            }
        }
        // (Black reads a hair better on success's green, which is why text_on chose it)
        assert_eq!(text_on(hex(0x19890d)), Color::BLACK);
        assert_eq!(under(Color::BLACK, Color::WHITE), Color::BLACK);
        let darkened = under(hex(0x7fbf7f), Color::WHITE);
        assert!(contrast(Color::WHITE, darkened) >= 4.5 && fabric_ui::luminance(darkened) < fabric_ui::luminance(hex(0x7fbf7f)), "a light colour darkens until white reads on it");
    }

    #[test]
    fn text_on_a_colour_is_whichever_reads() {
        assert_eq!(text_on(Color::BLACK), Color::WHITE);
        assert_eq!(text_on(Color::WHITE), Color::BLACK);
    }

    #[test]
    fn files_show_by_name_with_their_folder_when_names_are_shared_and_their_path_as_the_tooltip() {
        let paths = vec![String::from("scripts/Publish.ps1"), String::from("tools/Build.ps1"), String::from("other/Build.ps1"), String::from("Run.ps1")];
        let (shown, titles) = file_options(&paths);
        assert_eq!(shown, ["Publish.ps1", "Build.ps1 (tools)", "Build.ps1 (other)", "Run.ps1"]);
        assert_eq!(titles, paths);
    }

    #[test]
    fn a_select_opens_its_options_as_tiles_and_picks_one() {
        let chosen = Rc::new(Cell::new(0usize));
        let seen = chosen.clone();
        let mut harness = Harness::new(move |ui| {
            let mut at = seen.get();
            select(ui, "Scope", &mut at, &["Project Level", "Global Level"]);
            seen.set(at);
        });
        harness.set_size(fabric_ui::vec2(800.0, 600.0)).step();
        harness.click(Role::ComboBox, "Scope").step();
        // (Tiles side by side, not a list's rows one under another)
        let (first, second) = (harness.get(Role::ListBoxOption, "Project Level").rect, harness.get(Role::ListBoxOption, "Global Level").rect);
        assert!(second.min.x >= first.max.x - 0.5 && second.min.y < first.max.y && second.max.y > first.min.y, "tiles beside each other, not a list's rows: {first:?} {second:?}");
        harness.click(Role::ListBoxOption, "Global Level").step();
        assert_eq!(chosen.get(), 1);
    }

    /// A link longer than the room it has ends with "…", its whole text its tooltip, and stays a link by its whole
    /// text.
    #[test]
    fn a_link_too_long_for_its_room_ends_with_an_ellipsis_and_says_it_whole() {
        let text = "Open the pull request for the branch that fixes the build on every platform";
        let mut harness = Harness::new(move |ui| {
            link(ui, text);
        });
        harness.set_size(fabric_ui::vec2(160.0, 100.0)).step();
        let node = harness.get(Role::Link, text);
        assert_eq!(node.description.as_deref(), Some(text), "its whole text as its tooltip");
    }

    /// In a row that wraps, a link that doesn't fit after what's before it goes onto the next line whole (2026-12-23:
    /// "Open" and a task's name after a long sentence was only "…"); longer than a whole line, it's cut to the line.
    #[test]
    fn a_link_in_a_wrapping_row_goes_onto_the_next_line_before_its_cut() {
        for (text, cut) in [("Open the pull request", false), ("Open the pull request for the branch that fixes the build on every platform", true)] {
            let mut harness = Harness::new(move |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("It needs to be Done or");
                    link(ui, text);
                });
            });
            harness.set_size(fabric_ui::vec2(240.0, 200.0)).step();
            let (before, node) = (harness.get(Role::Label, "It needs to be Done or").rect, harness.get(Role::Link, text));
            assert!(node.rect.min.y >= before.max.y, "{text}: on the next line, {:?} after {before:?}", node.rect);
            assert_eq!(node.description.as_deref(), cut.then_some(text), "{text}");
        }
    }

    #[test]
    fn a_nav_link_too_long_for_the_nav_ends_with_an_ellipsis_and_says_its_whole_name() {
        let name = "Hybrid Window Spike and everything after it";
        let mut harness = Harness::new(move |ui| {
            nav_link(ui, "", name, false, 0.0);
        });
        harness.set_size(fabric_ui::vec2(180.0, 100.0)).step();
        let link = harness.get(Role::ToggleButton, name);
        assert_eq!(link.description.as_deref(), Some(name), "its whole name as its tooltip");
        // Short enough, nothing is added
        let mut harness = Harness::new(|ui| {
            nav_link(ui, "", "Dev", false, 0.0);
        });
        harness.set_size(fabric_ui::vec2(180.0, 100.0)).step();
        assert_eq!(harness.get(Role::ToggleButton, "Dev").description, None);
    }
}
