//! Files' split views (a child of `files.rs`): the file panel split across (side by side) and down (one over another),
//! each split again, the edge between two panes dragged to size them. Each pane has its own tabs and the file it shows;
//! a tab dragged near another pane's top, right, bottom or left splits that pane that way with the file in the new
//! half, and dropped in its middle moves into its tabs. A pane closes with its last tab. The pane last used has focus:
//! its file is the one Files' tools (find, save, the language server) work on, `Files::active`. Kept per project with
//! the open tabs (`_explorer`'s `panes`).
//!
//! `Files::tabs` stays the open files, each once; panes name them by path, and a file shows in one pane at a time:
//! one opened that another pane holds shows there, that pane focused (`sync_panes`), and a tab dropped on another
//! pane moves there. Each pane keeps a view of its own of a file's editor (carets, selections and scrolling:
//! `show_view`, FabricUI's `EditorView`).

use super::Files;
pub use crate::panes::{Node, zone, zone_rect};
use fabric_ui::widgets::TabBarOptions;
use fabric_ui::{Rect, Ui, Vec2, vec2};
use std::time::Instant;

/// A tab being dragged this frame: from which pane, which file, and where the pointer is.
#[derive(Clone, Debug)]
pub struct TabDrag {
    from: Vec<u8>,
    path: String,
    at: Vec2,
    dropped: bool,
}

impl Files {
    /// Keeps the panes and the open files in step: a file closed leaves every pane, one opened goes in the focused
    /// pane, the focused pane shows the file shown (`active`), and panes left empty close.
    pub(super) fn sync_panes(&mut self) {
        let open: Vec<String> = self.tabs.iter().map(|t| t.path.clone()).collect();
        for path in self.panes.paths() {
            if !open.contains(&path) {
                self.panes.forget(&path);
            }
        }
        self.panes.prune();
        if self.panes.at(&self.focus).is_none_or(|n| !matches!(n, Node::Pane { .. })) {
            self.focus = self.panes.panes().into_iter().next().unwrap_or_default();
        }
        let shown: Vec<String> = self.panes.paths();
        let active = self.active.and_then(|at| self.tabs.get(at)).map(|t| t.path.clone());
        // A file shows in one pane only: the file shown that another pane holds is shown there, that pane focused
        // (2026-12-08: one opened from the tree went into the focused pane too, so it showed in two)
        if let Some(active) = &active
            && let Some(holder) = self.panes.find_by(|t| t == active)
            && holder != self.focus
            && !self.panes.pane(&self.focus).is_some_and(|(tabs, _)| tabs.contains(active))
        {
            self.focus = holder;
        }
        if let Some(Node::Pane { tabs, active: pane_active }) = self.panes.at(&self.focus) {
            for path in open.iter().filter(|p| !shown.contains(p)) {
                tabs.push(path.clone());
            }
            if let Some(active) = active {
                if !tabs.contains(&active) {
                    tabs.push(active.clone());
                }
                *pane_active = Some(active);
            }
        }
    }

    /// The file panel: its panes, each with its tabs and its file, and the edges between them.
    pub(super) fn panes_ui(&mut self, ui: &mut Ui) {
        self.sync_panes();
        // (Views of files no longer open go)
        let open: std::collections::HashSet<&str> = self.tabs.iter().map(|t| t.path.as_str()).collect();
        self.views.retain(|(_, path), _| open.contains(path.as_str()));
        self.view_holder.retain(|path, _| open.contains(path.as_str()));
        if self.tabs.is_empty() {
            ui.add_space(8.0);
            ui.wrapped_label("Choose a file to open it.");
            return;
        }
        let rect = Rect::from_min_size(ui.cursor(), vec2(ui.available_width(), ui.available_height().max(200.0)));
        let mut drag: Option<TabDrag> = None;
        let mut rects: Vec<(Vec<u8>, Rect)> = Vec::new();
        let node = self.panes.clone();
        self.node_ui(ui, &node, Vec::new(), rect, &mut drag, &mut rects);
        ui.reserve(rect);
        // (A sound or video plays only while some pane shows its file)
        let shown: Vec<String> = rects.iter().filter_map(|(route, _)| match self.panes.clone().at(route) {
            Some(Node::Pane { active, .. }) => active.clone(),
            _ => None,
        }).collect();
        if !shown.iter().any(|p| self.media.shows(p)) {
            self.media.stop();
        }
        // A tab dragged over a pane shows where it would go, and dropped there goes
        if let Some(drag) = drag {
            let Some((to, target)) = rects.iter().find(|(_, r)| r.contains(drag.at)).cloned() else { return };
            let z = zone(target, drag.at);
            if drag.dropped {
                if let Some(route) = self.panes.place(&drag.path, &drag.from, &to, z) {
                    self.focus = route;
                    if let Some(at) = self.tabs.iter().position(|t| t.path == drag.path) {
                        self.active = Some(at);
                    }
                    self.unsynced = Some(Instant::now());
                }
            } else {
                let accent = ui.theme().accent;
                ui.paint_rect_on_top(zone_rect(target, z), accent.alpha(0.25), 4.0);
            }
        }
    }

    fn node_ui(&mut self, ui: &mut Ui, node: &Node, route: Vec<u8>, rect: Rect, drag: &mut Option<TabDrag>, rects: &mut Vec<(Vec<u8>, Rect)>) {
        match node {
            Node::Pane { tabs, active } => {
                rects.push((route.clone(), rect));
                let mut child = ui.child_ui_clipped(rect, fabric_ui::Direction::Vertical);
                child.push_id(("pane", &route), |ui| self.pane_ui(ui, &route, tabs, active.as_deref(), rect, drag));
            }
            Node::Split { across, ratio, a, b } => {
                let (ra, divider, rb) = crate::panes::split_rects(rect, *across, *ratio);
                self.node_ui(ui, a, [route.clone(), vec![0]].concat(), ra, drag, rects);
                self.node_ui(ui, b, [route.clone(), vec![1]].concat(), rb, drag, rects);
                // The edge between them, dragged to size them
                if let Some(share) = crate::panes::divider_ui(ui, &route, rect, divider, *across) {
                    if let Some(Node::Split { ratio, .. }) = self.panes.at(&route) {
                        *ratio = share;
                    }
                    self.unsynced = Some(Instant::now());
                }
            }
        }
    }

    /// One pane: its tabs (each closed, its menu, dragged to another pane), and the file it shows.
    fn pane_ui(&mut self, ui: &mut Ui, route: &[u8], tabs: &[String], active: Option<&str>, rect: Rect, drag: &mut Option<TabDrag>) {
        let several = self.panes.panes().len() > 1;
        let focused = self.focus == route;
        if several && focused {
            let accent = ui.theme().accent;
            ui.paint_stroke(rect.expand(-1.0), accent.alpha(0.6), 2.0, 1.0);
        }
        let names: Vec<&str> = tabs.iter().map(|p| p.rsplit('/').next().unwrap_or(p)).collect();
        let marked: Vec<bool> = tabs.iter().map(|p| self.tabs.iter().any(|t| t.path == *p && t.dirty)).collect();
        let mut chosen = active.and_then(|a| tabs.iter().position(|t| t == a)).unwrap_or(0);
        let bar = ui.tab_bar_marked("files-tabs", &mut chosen, &names, &marked, TabBarOptions { closable: true, reorderable: true, ..Default::default() });
        let mut close: Option<Vec<String>> = bar.closed.and_then(|at| tabs.get(at)).map(|p| vec![p.clone()]);
        // The tab's menu (right-click, Shift+F10, the menu key), as in the web Files
        let count = tabs.len();
        for (at, response) in bar.tabs.iter().enumerate() {
            ui.context_menu(response, |ui| {
                let pick = |which: Vec<usize>| Some(which.into_iter().filter_map(|i| tabs.get(i).cloned()).collect());
                self.copy_entry_item(ui, &tabs[at], false);
                if ui.menu_item("Close").clicked() {
                    close = pick(vec![at]);
                }
                if count > 1 && ui.menu_item("Close Others").clicked() {
                    close = pick((0..count).filter(|o| *o != at).collect());
                }
                if at > 0 && ui.menu_item("Close to the Left").clicked() {
                    close = pick((0..at).collect());
                }
                if at + 1 < count && ui.menu_item("Close to the Right").clicked() {
                    close = pick((at + 1..count).collect());
                }
                if ui.menu_item("Close All").clicked() {
                    close = pick((0..count).collect());
                }
                // (As a drag to the pane's right or bottom edge would)
                for (label, right) in [("Split Right", true), ("Split Down", false)] {
                    if count > 1 && ui.menu_item(label).clicked() {
                        let at_edge = if right { vec2(rect.max.x - 2.0, rect.center().y) } else { vec2(rect.center().x, rect.max.y - 2.0) };
                        *drag = Some(TabDrag { from: route.to_vec(), path: tabs[at].clone(), at: at_edge, dropped: true });
                    }
                }
            });
        }
        // Moved in the bar: the pane's own order
        if let Some((from, to)) = bar.moved
            && let Some(Node::Pane { tabs, .. }) = self.panes.at(route)
            && from < tabs.len() && to < tabs.len()
        {
            let t = tabs.remove(from);
            tabs.insert(to, t);
            self.unsynced = Some(Instant::now());
        }
        if let Some((at, p)) = bar.dragging.or(bar.dropped)
            && let Some(path) = tabs.get(at)
        {
            *drag = Some(TabDrag { from: route.to_vec(), path: path.clone(), at: p, dropped: bar.dropped.is_some() });
        }
        if let Some(paths) = close {
            self.close_in_pane(route, &paths);
            return;
        }
        if bar.changed && let Some(path) = tabs.get(chosen) {
            self.focus_pane(route, path);
        }
        // The pane used (a press in it) has focus
        let used = ui.ctx().input().primary.pressed && ui.pointer().is_some_and(|p| rect.contains(p));
        if used && !focused && let Some(path) = active.or(tabs.first().map(String::as_str)) {
            self.focus_pane(route, &path.to_string());
        }
        let Some(path) = active.or(tabs.first().map(String::as_str)) else { return };
        let Some(at) = self.tabs.iter().position(|t| t.path == path) else { return };
        self.show_view(route, at);
        self.tab_ui(ui, at, self.focus == route);
    }

    /// Makes tab `at`'s editor show pane `route`'s view of it: the view it shows now put aside for the pane it was
    /// for, and this pane's put back (a pane showing it the first time starts from the view it had).
    pub(super) fn show_view(&mut self, route: &[u8], at: usize) {
        let path = self.tabs[at].path.clone();
        let holder = self.view_holder.get(&path).cloned();
        if holder.as_deref() == Some(route) {
            return;
        }
        if let Some(editor) = self.tabs[at].editor.as_mut() {
            if let Some(holder) = holder {
                self.views.insert((holder, path.clone()), editor.take_view());
            }
            if let Some(view) = self.views.remove(&(route.to_vec(), path.clone())) {
                editor.put_view(view);
            }
        }
        self.view_holder.insert(path, route.to_vec());
    }

    /// Gives pane `route` focus, showing `path`.
    fn focus_pane(&mut self, route: &[u8], path: &String) {
        self.focus = route.to_vec();
        if let Some(Node::Pane { active, .. }) = self.panes.at(route) {
            *active = Some(path.clone());
        }
        if let Some(at) = self.tabs.iter().position(|t| t.path == *path) {
            self.active = Some(at);
        }
        self.reveal(path);
        self.unsynced = Some(Instant::now());
    }

    /// Closes `paths` in pane `route`: a file another pane still shows stays open there, else it closes.
    fn close_in_pane(&mut self, route: &[u8], paths: &[String]) {
        if let Some(Node::Pane { tabs, active }) = self.panes.at(route) {
            tabs.retain(|t| !paths.contains(t));
            if active.as_ref().is_some_and(|a| paths.contains(a)) {
                *active = tabs.first().cloned();
            }
        }
        let still: Vec<String> = self.panes.paths();
        let closing: Vec<usize> = paths.iter().filter(|p| !still.contains(p)).filter_map(|p| self.tabs.iter().position(|t| t.path == *p)).collect();
        // (The focused pane shows what it has left)
        if self.focus == route
            && let Some(Node::Pane { active: Some(a), .. }) = self.panes.at(route).cloned()
        {
            self.active = self.tabs.iter().position(|t| t.path == a);
        }
        self.close_tabs(closing);
        self.panes.prune();
        self.unsynced = Some(Instant::now());
    }

    /// Restores the panes kept with the project, keeping only files open now (`sync_panes` does the rest).
    pub(super) fn restore_panes(&mut self, kept: &serde_json::Value) {
        self.panes = serde_json::from_value(kept.clone()).unwrap_or_default();
        // (Kept from before a file showed in one pane only: in the first holding it)
        self.panes.dedupe(|t: &str| t.to_string());
        self.focus = Vec::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file shows in one pane only: opened (from the tree) while another pane holds it, it shows there, that pane
    /// focused, never added to the focused pane too (2026-12-08: it showed in both); panes kept with one in two keep
    /// it in the first.
    #[test]
    fn a_file_opened_that_another_pane_holds_shows_there_not_in_two() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut files = Files::new(app, std::sync::Arc::new(|| {}));
        files.open_tab_for_test("a.rs", "a");
        files.open_tab_for_test("b.rs", "b");
        let pane = |p: &str| Node::Pane { tabs: vec![p.to_string()], active: Some(p.to_string()) };
        files.panes = Node::Split { across: true, ratio: 0.5, a: Box::new(pane("a.rs")), b: Box::new(pane("b.rs")) };
        files.focus = vec![1];
        files.active = Some(0);
        files.sync_panes();
        assert_eq!(files.panes.paths(), ["a.rs", "b.rs"]);
        assert_eq!(files.focus, vec![0]);
        files.restore_panes(&serde_json::json!({ "kind": "split", "across": true, "ratio": 0.5, "a": { "kind": "pane", "tabs": ["a.rs", "b.rs"], "active": "a.rs" }, "b": { "kind": "pane", "tabs": ["a.rs"], "active": "a.rs" } }));
        assert_eq!(files.panes, Node::Pane { tabs: vec![String::from("a.rs"), String::from("b.rs")], active: Some(String::from("a.rs")) });
    }

    /// One file in two panes: one editor, a caret and scroll for each pane, each kept as the other is drawn.
    #[test]
    fn a_file_in_two_panes_keeps_a_caret_for_each() {
        use fabric_ui::widgets::code_editor::{Pos, Selection};
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut files = Files::new(app, std::sync::Arc::new(|| {}));
        files.open_tab_for_test("a.rs", "one\ntwo\nthree");
        let caret = |files: &Files| files.tabs[0].editor.as_ref().unwrap().primary_selection().head;
        let set = |files: &mut Files, at: Pos| files.tabs[0].editor.as_mut().unwrap().set_selections(vec![Selection::caret(at)], None, false);
        files.show_view(&[0], 0);
        set(&mut files, Pos::new(2, 1));
        // The second pane starts where the first was, then goes its own way
        files.show_view(&[1], 0);
        assert_eq!(caret(&files), Pos::new(2, 1));
        set(&mut files, Pos::new(0, 0));
        files.show_view(&[0], 0);
        assert_eq!(caret(&files), Pos::new(2, 1), "the first pane's caret");
        files.show_view(&[1], 0);
        assert_eq!(caret(&files), Pos::new(0, 0), "the second's");
    }
}
