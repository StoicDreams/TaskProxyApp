//! Web UI's code block (`webui-code`), as pages' code blocks show code: a bar in the info
//! colour with the block's title and a Copy button at its left and the language at its right, then the code beneath
//! it in the theme's code box, highlighted as Files highlights it.

use fabric_ui::{Color, CursorIcon, Direction, Rect, Role, Sense, Ui, vec2};

/// Each line's highlighted runs: (length in UTF-16 units, Fabric UI's code class).
pub type LineTokens = Vec<Vec<(u32, u16)>>;

/// `code` highlighted as a file at `path` (its extension saying the language) is.
pub fn highlight(path: &str, code: &str) -> LineTokens {
    taskproxy::services::highlight::highlight_text(path, code)
        .into_iter()
        .map(|line| line.into_iter().map(|(len, class)| (len as u32, fabric_ui::widgets::code_class(class))).collect())
        .collect()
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

/// `code` in the theme's code box under a `bar`, in the code font, coloured by `tokens` (from `highlight`), each line
/// wrapped where it's wider than the box when `wrap` (Web UI's `pre-wrap`), or left to run on.
pub fn lines(ui: &mut Ui, code: &str, tokens: &LineTokens, wrap: bool) {
    let theme = ui.theme().clone();
    let code_theme = theme.code.clone();
    let font = theme.code_font;
    ui.frame(code_theme.bg, 10.0, |ui| {
        let all: Vec<&str> = if code.is_empty() { vec![""] } else { code.lines().collect() };
        for (n, line) in all.into_iter().enumerate() {
            let mut rich = fabric_ui::widgets::RichText::new();
            if !wrap {
                rich = rich.no_wrap();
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
            if line.is_empty() {
                rich = rich.text(" ").font(font);
            }
            ui.rich_label(&rich);
        }
    });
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
        assert!(h.query(Role::Label, "Icon Code").is_some());
        h.click(Role::Button, "Copy Icon Code").step();
        assert_eq!(*h.state(), 1);
    }
}
