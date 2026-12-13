//! Fabric UI's layout components in a page's markdown, written as HTML comments on lines of their own, as tabs are:
//!
//! - `<!-- split -->` … `<!-- pane: Name -->` … `<!-- /split -->`: two panes side by side (or `vertical`, one above
//!   the other), the bar between them dragged, and either one alone, behind a strip naming the other, when there
//!   isn't room for both (or always, with `single`): FabricUI's `split_collapsing`, as Terminals' Script | Terminal.
//!   Options after `split:`, by commas: `vertical`, `single`, the first pane's share (`40%`), its height (`300px`).
//! - `<!-- columns -->` (or `columns: 3`) … `<!-- column -->` … `<!-- /columns -->`: columns side by side, as many as
//!   fit, the rest wrapping below.
//! - `<!-- details: Title -->` (or `Title (open)`) … `<!-- /details -->`: a section shown or hidden by its title.
//! - `<!-- card: Title -->` (or `Title (icon: rocket)`) … `<!-- /card -->`: a panel with a heading.
//!
//! `pages::parts` reads them into `Part::Layout`, each pane's own parts inside (code in them still runs); this draws
//! one, its panes drawn by the caller's `draw`.

use crate::pages::PageTab;
use fabric_ui::widgets::{SplitOptions, SplitPane};
use fabric_ui::{Color, Direction, Rect, Ui, vec2};
use std::cell::RefCell;
use std::collections::HashMap;

/// A layout component and its options.
#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    /// Two panes: side by side, or one above the other (`vertical`); the first's share of the room, the height
    /// (side by side: as tall as the taller pane's content until set), and `single`, one pane at a time.
    Split { vertical: bool, share: Option<f32>, height: Option<f32>, single: bool },
    /// Columns, at most `count` side by side (as many as panes when not said).
    Columns { count: Option<usize> },
    /// A section shown or hidden by its title, open at first with `(open)`.
    Details { title: String, open: bool },
    /// A panel with a heading, and an icon beside it.
    Card { title: String, icon: Option<String> },
}

/// The narrowest a column, or a split's pane side by side, is drawn.
const MIN_COLUMN: f32 = 240.0;
/// Between columns, and between a split's panes and the bar.
const GAP: f32 = 12.0;
/// The tallest a split's panes grow to fit their content before they scroll, unless a height is set.
const MOST_SPLIT: f32 = 600.0;

impl Layout {
    /// What a comment line starting one says (`split: vertical, 40%` is a vertical split, its first pane 40%).
    pub fn start(said: &str) -> Option<Layout> {
        let (name, rest) = match said.split_once(':') {
            Some((name, rest)) => (name.trim(), rest.trim()),
            None => (said.trim(), ""),
        };
        match name {
            "split" => {
                let (mut vertical, mut share, mut height, mut single) = (false, None, None, false);
                for option in rest.split(',').map(str::trim).filter(|o| !o.is_empty()) {
                    if option == "vertical" {
                        vertical = true;
                    } else if option == "single" {
                        single = true;
                    // (Numbers only: `NaN%` read as a share no clamp keeps in range, and the split was laid out at
                    // NaN, 2026-12-10)
                    } else if let Some(n) = option.strip_suffix('%').and_then(|n| n.trim().parse::<f32>().ok()).filter(|n| !n.is_nan()) {
                        share = Some((n / 100.0).clamp(0.1, 0.9));
                    } else if let Some(n) = option.strip_suffix("px").and_then(|n| n.trim().parse::<f32>().ok()).filter(|n| !n.is_nan()) {
                        height = Some(n.clamp(80.0, 4000.0));
                    }
                }
                Some(Layout::Split { vertical, share, height, single })
            }
            "columns" => Some(Layout::Columns { count: rest.parse::<usize>().ok().filter(|n| *n > 0) }),
            "details" => {
                let (title, open) = match rest.strip_suffix("(open)") {
                    Some(title) => (title.trim(), true),
                    None => (rest, false),
                };
                Some(Layout::Details { title: if title.is_empty() { String::from("Details") } else { title.to_string() }, open })
            }
            "card" => {
                let (title, icon) = match rest.rsplit_once('(').and_then(|(title, icon)| Some((title, icon.trim().strip_suffix(')')?.trim().strip_prefix("icon:")?))) {
                    Some((title, icon)) => (title.trim(), Some(icon.trim().to_string()).filter(|i| !i.is_empty())),
                    None => (rest, None),
                };
                Some(Layout::Card { title: title.to_string(), icon })
            }
            _ => None,
        }
    }

    /// The name of a new pane when `said` (a comment line inside, not nested) starts one: `pane: Name` in a split,
    /// `column` in columns. Details and cards are one pane.
    pub fn pane(&self, said: &str) -> Option<String> {
        let word = match self {
            Layout::Split { .. } => "pane",
            Layout::Columns { .. } => "column",
            _ => return None,
        };
        let rest = said.strip_prefix(word)?;
        if rest.trim().is_empty() {
            return Some(String::new());
        }
        rest.trim_start().strip_prefix(':').map(|name| name.trim().to_string())
    }
}

/// Whether a comment line ends a layout or tabs (`/split`, `/columns`, `/details`, `/card`, `/tabs`).
pub fn is_end(said: &str) -> bool {
    matches!(said, "/split" | "/columns" | "/details" | "/card" | "/tabs")
}

thread_local! {
    /// Each split's panes' content heights, as last drawn (by the split's id), so it's sized to them.
    static MEASURED: RefCell<HashMap<u64, [f32; 2]>> = RefCell::new(HashMap::new());
}

/// Draws `layout`, `draw` drawing its panes by index.
pub fn ui(ui: &mut Ui, layout: &Layout, panes: &[PageTab], draw: &mut dyn FnMut(&mut Ui, usize)) {
    if panes.is_empty() {
        return;
    }
    match layout {
        Layout::Split { vertical, share, height, single } => split_ui(ui, *vertical, *share, *height, *single, panes, draw),
        Layout::Columns { count } => columns_ui(ui, count.unwrap_or(panes.len()), panes.len(), draw),
        Layout::Details { title, open } => {
            ui.collapsing(title, *open, |ui| {
                for k in 0..panes.len() {
                    draw(ui, k);
                }
            });
        }
        Layout::Card { title, icon } => card_ui(ui, title, icon.as_deref(), panes.len(), draw),
    }
}

/// A split: the panes sized to their content (or the height set), each scrolling past it.
fn split_ui(ui: &mut Ui, vertical: bool, share: Option<f32>, height: Option<f32>, single: bool, panes: &[PageTab], draw: &mut dyn FnMut(&mut Ui, usize)) {
    let id = ui.make_id("page-split").0;
    let measured = MEASURED.with(|m| m.borrow().get(&id).copied()).unwrap_or([160.0, 160.0]);
    let name = |k: usize, or: &str| panes.get(k).map(|p| p.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| or.to_string());
    let (first, second) = (name(0, "First"), name(1, "Second"));
    let label = format!("{first} and {second}");
    let bar = ui.theme().item_spacing.x.max(6.0);
    let options = if vertical {
        let fit = |h: f32| h.clamp(60.0, MOST_SPLIT / 2.0);
        let total = height.unwrap_or(fit(measured[0]) + fit(measured[1]) + bar + GAP * 2.0);
        let initial = share.map(|s| total * s).unwrap_or(fit(measured[0]) + GAP);
        SplitOptions::vertical(&label, initial).min(60.0, 60.0).height(total)
    } else {
        let total = height.unwrap_or(measured[0].max(measured[1]).clamp(80.0, MOST_SPLIT));
        let initial = ui.available_width() * share.unwrap_or(0.5);
        SplitOptions::horizontal(&label, initial).min(MIN_COLUMN, MIN_COLUMN).height(total)
    }
    .alone_first(SplitPane::First);
    let draw = RefCell::new(draw);
    let heights = RefCell::new(measured);
    // A pane: padded from the bar, scrolling past its room, its content's height noted
    let pane = |ui: &mut Ui, k: usize| {
        let whole = ui.max_rect();
        let inner = match (vertical, k) {
            (false, 0) => Rect::from_min_max(whole.min, vec2((whole.max.x - GAP).max(whole.min.x), whole.max.y)),
            (false, _) => Rect::from_min_max(vec2((whole.min.x + GAP).min(whole.max.x), whole.min.y), whole.max),
            (true, 0) => Rect::from_min_max(whole.min, vec2(whole.max.x, (whole.max.y - GAP).max(whole.min.y))),
            (true, _) => Rect::from_min_max(vec2(whole.min.x, (whole.min.y + GAP).min(whole.max.y)), whole.max),
        };
        let mut child = ui.child_ui(inner, Direction::Vertical);
        let used = child.scroll_area(("pane", k), f32::INFINITY, |ui| {
            let top = ui.cursor().y;
            let mut draw = draw.borrow_mut();
            if k == 0 {
                draw(ui, 0);
            } else {
                // (A third pane and on go under the second)
                for at in 1..panes.len() {
                    draw(ui, at);
                }
            }
            ui.cursor().y - top
        });
        heights.borrow_mut()[k.min(1)] = used + 4.0;
    };
    ui.split_collapsing("page-split", options, (&first, &second), single, |ui| pane(ui, 0), |ui| pane(ui, 1));
    let heights = heights.into_inner();
    if (heights[0] - measured[0]).abs() > 1.0 || (heights[1] - measured[1]).abs() > 1.0 {
        MEASURED.with(|m| m.borrow_mut().insert(id, heights));
        ui.request_repaint();
    }
}

/// Columns: as many side by side as fit (at most `count`), each at least `MIN_COLUMN` wide, the rest in rows below.
pub(crate) fn columns_ui(ui: &mut Ui, count: usize, panes: usize, draw: &mut dyn FnMut(&mut Ui, usize)) {
    let width = ui.available_width();
    let fit = (((width + GAP) / (MIN_COLUMN + GAP)).floor() as usize).max(1);
    let across = count.max(1).min(fit).min(panes);
    let column_w = (width - GAP * (across - 1) as f32) / across as f32;
    for row in (0..panes).collect::<Vec<_>>().chunks(across) {
        let start = ui.cursor();
        let mut tallest = 0.0_f32;
        for (c, k) in row.iter().enumerate() {
            let at = vec2(start.x + c as f32 * (column_w + GAP), start.y);
            let mut child = ui.child_ui(Rect::from_min_size(at, vec2(column_w, 100_000.0)), Direction::Vertical);
            child.push_id(("column", *k), |ui| draw(ui, *k));
            tallest = tallest.max(child.used_rect().height());
        }
        ui.reserve(Rect::from_min_size(start, vec2(width, tallest)));
        ui.add_space(GAP / 2.0);
    }
}

/// A card: a panel of its own with its heading (and icon) on a bar, as Settings' cards are.
fn card_ui(ui: &mut Ui, title: &str, icon: Option<&str>, panes: usize, draw: &mut dyn FnMut(&mut Ui, usize)) {
    let theme = ui.theme().clone();
    let info = crate::widgets::color(ui, "info").unwrap_or(theme.accent);
    let (_, frame) = ui.frame(theme.segment_bg(), 8.0, |ui| {
        if !title.is_empty() || icon.is_some() {
            ui.horizontal(|ui| {
                if let Some(icon) = icon {
                    let side = ui.layout_heading("Ag").size.y;
                    let r = ui.allocate(vec2(side, side));
                    ui.paint_rect(r, info, theme.radius);
                    crate::icons::paint(ui, icon, r.expand(-4.0), Color::WHITE);
                }
                if !title.is_empty() {
                    ui.heading(title);
                }
            });
            ui.separator();
        }
        for k in 0..panes {
            draw(ui, k);
        }
    });
    ui.paint_rect(Rect::from_min_size(frame.min, vec2(frame.width(), 3.0)), info, 0.0);
    ui.paint_stroke(frame, theme.separator, theme.radius, 1.0);
    ui.add_space(4.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::{Part, parts};
    use fabric_ui::{Harness, Role};

    /// Each component's start line, with its options, and the lines that start panes in it.
    #[test]
    fn layout_lines_read_with_their_options() {
        assert_eq!(Layout::start("split"), Some(Layout::Split { vertical: false, share: None, height: None, single: false }));
        assert_eq!(Layout::start("split: vertical, 40%, 300px, single"), Some(Layout::Split { vertical: true, share: Some(0.4), height: Some(300.0), single: true }));
        assert_eq!(Layout::start("columns: 3"), Some(Layout::Columns { count: Some(3) }));
        assert_eq!(Layout::start("columns"), Some(Layout::Columns { count: None }));
        assert_eq!(Layout::start("details: Why (open)"), Some(Layout::Details { title: String::from("Why"), open: true }));
        assert_eq!(Layout::start("card: Deploy (icon: rocket)"), Some(Layout::Card { title: String::from("Deploy"), icon: Some(String::from("rocket")) }));
        assert_eq!(Layout::start("segment"), None);
        // (Only numbers: NaN isn't a share or a height)
        assert_eq!(Layout::start("split: NaN%, nanpx"), Some(Layout::Split { vertical: false, share: None, height: None, single: false }));
        let split = Layout::start("split").unwrap();
        assert_eq!(split.pane("pane: Script"), Some(String::from("Script")));
        assert_eq!(split.pane("panes"), None);
        assert_eq!(Layout::start("columns").unwrap().pane("column"), Some(String::new()));
    }

    /// A page's components read into their panes, each pane's parts its own (code in them kept whole, and a
    /// component in a pane nested), lines before the first pane making one of their own.
    #[test]
    fn components_read_into_panes_with_their_parts() {
        let text = "Before.\n<!-- split: 30% -->\n<!-- pane: Script -->\n```pwsh\n# <!-- pane: not one -->\nWrite-Host hi\n```\n<!-- pane: Notes -->\n<!-- card: Tip -->\nKeep it short.\n<!-- /card -->\n<!-- /split -->\n<!-- columns -->\nOne.\n<!-- column -->\nTwo.\n<!-- /columns -->\nAfter.";
        let found = parts(text);
        let [Part::Prose(_), Part::Layout { layout: Layout::Split { share: Some(_), .. }, panes }, Part::Layout { layout: Layout::Columns { .. }, panes: columns }, Part::Prose(after)] = &found[..] else { panic!("{found:?}") };
        assert_eq!(after, "After.");
        assert_eq!(panes.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["Script", "Notes"]);
        assert!(matches!(&panes[0].parts[..], [Part::Code { code, .. }] if code.contains("not one")), "{:?}", panes[0].parts);
        assert!(matches!(&panes[1].parts[..], [Part::Layout { layout: Layout::Card { .. }, .. }]), "{:?}", panes[1].parts);
        assert_eq!(columns.len(), 2);
        // (Code in a component is found with the rest, for numbering and runbooks)
        assert_eq!(crate::pages::every_part(&found).iter().filter(|p| matches!(p, Part::Code { .. })).count(), 1);
    }

    fn drawn(text: &'static str, size: fabric_ui::Vec2) -> Harness<'static> {
        let found = parts(text);
        let mut harness = Harness::new(move |ui| {
            for part in &found {
                if let Part::Layout { layout, panes } = part {
                    super::ui(ui, layout, panes, &mut |ui, k| {
                        for p in &panes[k].parts {
                            if let Part::Prose(text) = p {
                                ui.label(text);
                            }
                        }
                    });
                }
            }
        });
        harness.set_size(size).steps(3);
        harness
    }

    /// A split shows its panes side by side where both fit, the second beside the first; narrow, one at a time,
    /// the strip named for the other showing it.
    #[test]
    fn a_split_shows_both_panes_or_one_with_a_strip_for_the_other() {
        let text = "<!-- split -->\n<!-- pane: Left -->\nOn the left.\n<!-- pane: Right -->\nOn the right.\n<!-- /split -->";
        let harness = drawn(text, vec2(900.0, 600.0));
        let (left, right) = (harness.get_label("On the left.").rect, harness.get_label("On the right.").rect);
        assert!(right.min.x > left.max.x, "{left:?} {right:?}");
        let mut harness = drawn(text, vec2(400.0, 600.0));
        harness.get_label("On the left.");
        assert!(harness.query(Role::Label, "On the right.").is_none());
        harness.click(Role::Button, "Right").steps(2);
        harness.get_label("On the right.");
    }

    /// Columns sit side by side where they fit and wrap below where they don't; details hide what's in them until
    /// opened; a card shows its heading over what it holds.
    #[test]
    fn columns_wrap_details_open_and_cards_have_headings() {
        let text = "<!-- columns -->\nA.\n<!-- column -->\nB.\n<!-- column -->\nC.\n<!-- /columns -->\n<!-- details: More -->\nHidden.\n<!-- /details -->\n<!-- card: Tip -->\nIn the card.\n<!-- /card -->";
        let harness = drawn(text, vec2(900.0, 900.0));
        let (a, b, c) = (harness.get_label("A.").rect, harness.get_label("B.").rect, harness.get_label("C.").rect);
        assert!(a.min.y == b.min.y && b.min.y == c.min.y && a.max.x < b.min.x, "across: {a:?} {b:?} {c:?}");
        let mut harness = drawn(text, vec2(560.0, 900.0));
        let (a, b, c) = (harness.get_label("A.").rect, harness.get_label("B.").rect, harness.get_label("C.").rect);
        assert!(a.min.y == b.min.y && c.min.y > a.max.y, "two across, then below: {a:?} {b:?} {c:?}");
        assert!(harness.query(Role::Label, "Hidden.").is_none());
        harness.click(Role::Button, "More").steps(2);
        harness.get_label("Hidden.");
        let (tip, inside) = (harness.get(Role::Heading, "Tip").rect, harness.get_label("In the card.").rect);
        assert!(inside.min.y > tip.max.y);
    }
}
