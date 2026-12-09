//! Split views, shared by Files (its open files) and the page area (its pages): a tree of panes, split across (side
//! by side) and down (one over another), each split again, the edge between two panes dragged to size them. Each
//! pane has its tabs (a file's path, a page's route) and the one it shows. A tab dragged near another pane's top,
//! right, bottom or left splits that pane that way with the tab in the new half, and dropped in its middle moves into
//! its tabs. A pane closes with its last tab.

use fabric_ui::{Rect, Sense, Ui, Vec2, vec2};
use serde::{Deserialize, Serialize};

/// How close to a pane's edge (its share of the pane) a dropped tab splits it.
const EDGE: f32 = 0.25;
/// The edge between two panes, dragged to size them.
pub const DIVIDER: f32 = 6.0;
/// The least a pane may be sized to, in points.
const LEAST: f32 = 140.0;

/// A pane, or two split across or down.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Node {
    Pane {
        tabs: Vec<String>,
        active: Option<String>,
    },
    Split {
        /// Side by side (else one over another).
        across: bool,
        /// The first's share.
        ratio: f32,
        a: Box<Node>,
        b: Box<Node>,
    },
}

impl Default for Node {
    fn default() -> Self {
        Node::Pane { tabs: Vec::new(), active: None }
    }
}

/// Where a dropped tab goes in a pane: into its tabs, or a new pane at one of its edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zone {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

/// Where point `p` falls in pane `rect`: near an edge (`EDGE` of it), else its middle.
pub fn zone(rect: Rect, p: Vec2) -> Zone {
    let (x, y) = ((p.x - rect.min.x) / rect.width().max(1.0), (p.y - rect.min.y) / rect.height().max(1.0));
    let near = [(x, Zone::Left), (1.0 - x, Zone::Right), (y, Zone::Top), (1.0 - y, Zone::Bottom)];
    near.into_iter().filter(|(d, _)| *d < EDGE).min_by(|a, b| a.0.total_cmp(&b.0)).map_or(Zone::Center, |(_, z)| z)
}

/// The part of `rect` a dropped tab would take in `zone`.
pub fn zone_rect(rect: Rect, zone: Zone) -> Rect {
    let (w, h) = (rect.width() / 2.0, rect.height() / 2.0);
    match zone {
        Zone::Center => rect,
        Zone::Left => Rect::from_min_size(rect.min, vec2(w, rect.height())),
        Zone::Right => Rect::from_min_size(vec2(rect.min.x + w, rect.min.y), vec2(w, rect.height())),
        Zone::Top => Rect::from_min_size(rect.min, vec2(rect.width(), h)),
        Zone::Bottom => Rect::from_min_size(vec2(rect.min.x, rect.min.y + h), vec2(rect.width(), h)),
    }
}

/// A split's two halves of `rect` and the edge between them, `ratio` the first's share, each at least `LEAST` where
/// there's room.
pub fn split_rects(rect: Rect, across: bool, ratio: f32) -> (Rect, Rect, Rect) {
    let total = if across { rect.width() } else { rect.height() };
    let first = (total * ratio).clamp(LEAST.min(total / 2.0), (total - LEAST).max(total / 2.0)) - DIVIDER / 2.0;
    if across {
        (
            Rect::from_min_size(rect.min, vec2(first, rect.height())),
            Rect::from_min_size(vec2(rect.min.x + first, rect.min.y), vec2(DIVIDER, rect.height())),
            Rect::from_min_max(vec2(rect.min.x + first + DIVIDER, rect.min.y), rect.max),
        )
    } else {
        (
            Rect::from_min_size(rect.min, vec2(rect.width(), first)),
            Rect::from_min_size(vec2(rect.min.x, rect.min.y + first), vec2(rect.width(), DIVIDER)),
            Rect::from_min_max(vec2(rect.min.x, rect.min.y + first + DIVIDER), rect.max),
        )
    }
}

/// The edge `divider` between the halves of split `route` (laid out in `rect`), dragged to size them: the first's
/// new share while it's dragged.
pub fn divider_ui(ui: &mut Ui, route: &[u8], rect: Rect, divider: Rect, across: bool) -> Option<f32> {
    let id = ui.make_id(("pane-divider", route));
    let r = ui.interact(divider, id, Sense::DRAG);
    let line = ui.theme().separator;
    ui.paint_rect(divider.expand(-2.0), if r.hovered || r.is_pointer_down { ui.theme().accent } else { line }, 1.0);
    if r.hovered || r.is_pointer_down {
        ui.set_cursor_icon(if across { fabric_ui::CursorIcon::ResizeHorizontal } else { fabric_ui::CursorIcon::ResizeVertical });
    }
    ui.access(&r, fabric_ui::Role::Splitter, if across { "Size the panes side by side" } else { "Size the panes one over another" });
    let total = if across { rect.width() } else { rect.height() };
    let p = ui.pointer().filter(|_| r.is_pointer_down)?;
    let share = if across { (p.x - rect.min.x) / total } else { (p.y - rect.min.y) / total };
    Some(share.clamp(0.1, 0.9))
}

impl Node {
    /// The node at `route` (each step 0 for a split's first, 1 for its second).
    pub fn at(&mut self, route: &[u8]) -> Option<&mut Node> {
        match (route.split_first(), self) {
            (None, node) => Some(node),
            (Some((step, rest)), Node::Split { a, b, .. }) => if *step == 0 { a.at(rest) } else { b.at(rest) },
            _ => None,
        }
    }

    /// The node at `route`, to read.
    pub fn get(&self, route: &[u8]) -> Option<&Node> {
        match (route.split_first(), self) {
            (None, node) => Some(node),
            (Some((step, rest)), Node::Split { a, b, .. }) => if *step == 0 { a.get(rest) } else { b.get(rest) },
            _ => None,
        }
    }

    /// The tabs and the tab shown of the pane at `route`, when it's a pane.
    pub fn pane(&self, route: &[u8]) -> Option<(&[String], Option<&str>)> {
        match self.get(route)? {
            Node::Pane { tabs, active } => Some((tabs, active.as_deref())),
            Node::Split { .. } => None,
        }
    }

    /// Every pane's route, in order.
    pub fn panes(&self) -> Vec<Vec<u8>> {
        match self {
            Node::Pane { .. } => vec![Vec::new()],
            Node::Split { a, b, .. } => {
                let mut out: Vec<Vec<u8>> = a.panes().into_iter().map(|r| [vec![0], r].concat()).collect();
                out.extend(b.panes().into_iter().map(|r| [vec![1], r].concat()));
                out
            }
        }
    }

    /// Every tab of every pane.
    pub fn paths(&self) -> Vec<String> {
        match self {
            Node::Pane { tabs, .. } => tabs.clone(),
            Node::Split { a, b, .. } => [a.paths(), b.paths()].concat(),
        }
    }

    /// Takes `path` out of every pane (its file closed).
    pub fn forget(&mut self, path: &str) {
        match self {
            Node::Pane { tabs, active } => {
                tabs.retain(|t| t != path);
                if active.as_deref() == Some(path) {
                    *active = tabs.first().cloned();
                }
            }
            Node::Split { a, b, .. } => {
                a.forget(path);
                b.forget(path);
            }
        }
    }

    /// Closes panes left with no tabs, the other side of their split taking their room (the panel itself stays).
    pub fn prune(&mut self) {
        if let Node::Split { a, b, .. } = self {
            a.prune();
            b.prune();
            let empty = |n: &Node| matches!(n, Node::Pane { tabs, .. } if tabs.is_empty());
            if empty(a) {
                *self = std::mem::take(b.as_mut());
            } else if empty(b) {
                *self = std::mem::take(a.as_mut());
            }
        }
    }

    /// The route of the pane showing `path` as its tab shown, or holding it, the first such.
    pub fn find(&self, path: &str) -> Option<Vec<u8>> {
        self.find_by(|t| t == path)
    }

    /// The route of the pane showing a tab `matches` takes, or holding one, the first such.
    pub fn find_by(&self, matches: impl Fn(&str) -> bool) -> Option<Vec<u8>> {
        let mut holding = None;
        for route in self.panes() {
            if let Some((tabs, active)) = self.pane(&route) {
                if active.is_some_and(&matches) {
                    return Some(route);
                }
                if holding.is_none() && tabs.iter().any(|t| matches(t)) {
                    holding = Some(route);
                }
            }
        }
        holding
    }

    /// Moves `path` from pane `from` to pane `to`: into its tabs (`Center`), or a new pane split off at its edge. Its
    /// new pane's route.
    pub fn place(&mut self, path: &str, from: &[u8], to: &[u8], zone: Zone) -> Option<Vec<u8>> {
        if from == to {
            // (A pane's only tab dropped on itself changes nothing; in its own middle, it's shown)
            let alone = matches!(self.at(from), Some(Node::Pane { tabs, .. }) if tabs.len() == 1);
            if alone {
                return None;
            }
            if zone == Zone::Center {
                if let Some(Node::Pane { active, .. }) = self.at(to) {
                    *active = Some(path.to_string());
                }
                return Some(to.to_vec());
            }
        }
        // Out of the pane it was in
        if let Some(Node::Pane { tabs, active }) = self.at(from) {
            tabs.retain(|t| t != path);
            if active.as_deref() == Some(path) {
                *active = tabs.first().cloned();
            }
        }
        self.insert(path, to, zone)
    }

    /// Leaves each tab in only the first pane holding it (`same` saying which tabs are one), as panes kept from before
    /// a tab could show in one pane only may have it in two; panes left empty close.
    pub fn dedupe(&mut self, same: impl Fn(&str) -> String) {
        fn walk(node: &mut Node, seen: &mut std::collections::HashSet<String>, same: &dyn Fn(&str) -> String) {
            match node {
                Node::Pane { tabs, active } => {
                    tabs.retain(|t| seen.insert(same(t)));
                    if active.as_ref().is_some_and(|a| !tabs.contains(a)) {
                        *active = tabs.first().cloned();
                    }
                }
                Node::Split { a, b, .. } => {
                    walk(a, seen, same);
                    walk(b, seen, same);
                }
            }
        }
        walk(self, &mut std::collections::HashSet::new(), &same);
        self.prune();
    }

    /// How many panes lie side by side (`across`) or one over another across this node at its widest.
    fn count(&self, across: bool) -> usize {
        match self {
            Node::Pane { .. } => 1,
            Node::Split { across: a_across, a, b, .. } if *a_across == across => a.count(across) + b.count(across),
            Node::Split { a, b, .. } => a.count(across).max(b.count(across)),
        }
    }

    /// Sizes every split so its panes share the room evenly: each pane in a row as wide as the others, each in a
    /// column as high (a split with n panes on one side and m on the other along it gives the first n / (n + m)).
    pub fn even_out(&mut self) {
        if let Node::Split { across, ratio, a, b } = self {
            let (n, m) = (a.count(*across), b.count(*across));
            *ratio = n as f32 / (n + m) as f32;
            a.even_out();
            b.even_out();
        }
    }

    /// Puts `path` (in no pane) into pane `to`: into its tabs, shown (`Center`), or a new pane split off at its edge.
    /// Its pane's route.
    pub fn insert(&mut self, path: &str, to: &[u8], zone: Zone) -> Option<Vec<u8>> {
        let target = self.at(to)?;
        let new_route = match zone {
            Zone::Center => {
                if let Node::Pane { tabs, active } = target {
                    if !tabs.iter().any(|t| t == path) {
                        tabs.push(path.to_string());
                    }
                    *active = Some(path.to_string());
                }
                to.to_vec()
            }
            edge => {
                let old = std::mem::take(target);
                let new = Node::Pane { tabs: vec![path.to_string()], active: Some(path.to_string()) };
                let (across, first) = match edge {
                    Zone::Left => (true, true),
                    Zone::Right => (true, false),
                    Zone::Top => (false, true),
                    _ => (false, false),
                };
                *target = if first {
                    Node::Split { across, ratio: 0.5, a: Box::new(new), b: Box::new(old) }
                } else {
                    Node::Split { across, ratio: 0.5, a: Box::new(old), b: Box::new(new) }
                };
                [to.to_vec(), vec![u8::from(!first)]].concat()
            }
        };
        // (Its route is found again after empty panes close, which can move it)
        self.prune();
        self.find(path).or(Some(new_route))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(tabs: &[&str]) -> Node {
        Node::Pane { tabs: tabs.iter().map(|t| t.to_string()).collect(), active: tabs.first().map(|t| t.to_string()) }
    }

    #[test]
    fn a_point_falls_in_a_panes_edge_or_middle() {
        let r = Rect::from_min_size(vec2(0.0, 0.0), vec2(400.0, 200.0));
        assert_eq!(zone(r, vec2(200.0, 100.0)), Zone::Center);
        assert_eq!(zone(r, vec2(20.0, 100.0)), Zone::Left);
        assert_eq!(zone(r, vec2(390.0, 100.0)), Zone::Right);
        assert_eq!(zone(r, vec2(200.0, 10.0)), Zone::Top);
        assert_eq!(zone(r, vec2(200.0, 190.0)), Zone::Bottom);
        assert_eq!(zone_rect(r, Zone::Right), Rect::from_min_size(vec2(200.0, 0.0), vec2(200.0, 200.0)));
    }

    #[test]
    fn a_tab_dropped_at_an_edge_splits_and_one_in_the_middle_moves() {
        let mut node = pane(&["a.rs", "b.rs"]);
        // b.rs to the right edge: split across, b in the new right pane
        let route = node.place("b.rs", &[], &[], Zone::Right).unwrap();
        assert_eq!(route, vec![1]);
        assert!(matches!(&node, Node::Split { across: true, a, b, .. } if **a == pane(&["a.rs"]) && **b == pane(&["b.rs"])));
        // a.rs to the bottom of b's pane: split down there; a's pane, emptied, closes
        let route = node.place("a.rs", &[0], &[1], Zone::Bottom).unwrap();
        assert!(matches!(&node, Node::Split { across: false, .. }), "{node:?}");
        assert_eq!(route, vec![1]);
        // b.rs into a's pane's middle: a pane again
        node.place("b.rs", &[0], &[1], Zone::Center);
        assert_eq!(node, Node::Pane { tabs: vec![String::from("a.rs"), String::from("b.rs")], active: Some(String::from("b.rs")) });
        // A pane's only tab dropped on itself changes nothing
        let mut one = pane(&["a.rs"]);
        assert_eq!(one.place("a.rs", &[], &[], Zone::Left), None);
        assert_eq!(one, pane(&["a.rs"]));
        // One from outside goes in as a new pane at the edge, or a tab in the middle
        let mut node = pane(&["a.rs"]);
        assert_eq!(node.insert("c.rs", &[], Zone::Top), Some(vec![0]));
        assert!(matches!(&node, Node::Split { across: false, a, .. } if **a == pane(&["c.rs"])));
        assert_eq!(node.insert("d.rs", &[1], Zone::Center), Some(vec![1]));
        assert_eq!(node.pane(&[1]), Some((&[String::from("a.rs"), String::from("d.rs")][..], Some("d.rs"))));
    }

    /// Evened out, every pane in a row is as wide as the others and every one in a column as high: a pane beside two
    /// side by side takes a third, not a half.
    #[test]
    fn evened_out_panes_share_the_room_evenly() {
        let split = |across, ratio, a: Node, b: Node| Node::Split { across, ratio, a: Box::new(a), b: Box::new(b) };
        let mut node = split(true, 0.8, pane(&["a"]), split(true, 0.2, pane(&["b"]), split(false, 0.9, pane(&["c"]), pane(&["d"]))));
        node.even_out();
        let Node::Split { ratio, b, .. } = &node else { panic!() };
        assert!((ratio - 1.0 / 3.0).abs() < 1e-6, "{ratio}");
        let Node::Split { ratio, b, .. } = b.as_ref() else { panic!() };
        assert!((ratio - 0.5).abs() < 1e-6, "{ratio}");
        let Node::Split { ratio, .. } = b.as_ref() else { panic!() };
        assert!((ratio - 0.5).abs() < 1e-6, "{ratio}");
    }

    /// Panes kept with a tab in two (before a tab could show in one pane only) keep it in the first alone.
    #[test]
    fn a_tab_in_two_panes_is_kept_in_the_first() {
        let mut node = Node::Split { across: true, ratio: 0.5, a: Box::new(pane(&["a.rs", "b.rs"])), b: Box::new(Node::Split { across: false, ratio: 0.5, a: Box::new(pane(&["b.rs", "c.rs"])), b: Box::new(pane(&["a.rs"])) }) };
        node.dedupe(|t: &str| t.to_string());
        assert_eq!(node, Node::Split { across: true, ratio: 0.5, a: Box::new(pane(&["a.rs", "b.rs"])), b: Box::new(pane(&["c.rs"])) });
    }

    #[test]
    fn a_closed_file_leaves_every_pane_and_empty_panes_close() {
        let mut node = Node::Split { across: true, ratio: 0.5, a: Box::new(pane(&["a.rs"])), b: Box::new(pane(&["b.rs", "a.rs"])) };
        node.forget("a.rs");
        node.prune();
        assert_eq!(node, pane(&["b.rs"]));
        assert_eq!(node.find("b.rs"), Some(Vec::new()));
        let kept = serde_json::to_value(&Node::Split { across: false, ratio: 0.3, a: Box::new(pane(&["x"])), b: Box::new(pane(&["y"])) }).unwrap();
        assert_eq!(kept["kind"], "split");
        assert_eq!(serde_json::from_value::<Node>(kept).unwrap().paths(), ["x", "y"]);
    }
}
