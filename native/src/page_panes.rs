//! The page area's split views (a child of `shell.rs`): the page area split across and down into panes, as Files
//! splits its files (`panes`), each pane with tabs of routes (a project's page, a plugin's page, a screen, one of the
//! app's pages) and the one it shows. The pane last used has focus: the header's title, Help, Search's and the AI
//! Guide's "here", favorites' and Variables' page values all follow its page, and a link from the nav opens in it.
//! A nav link or a pane's tab dragged near a pane's edge splits it with the page in the new half, and dropped in its
//! middle goes into its tabs.
//!
//! Each tab is a page of its own: the shell's fields for the page shown (`native_page`, `page`, `doc`, `pages`,
//! `plugin_page`) hold the focused pane's tab, and every other tab's are kept in a `PaneSlot` by its route, swapped
//! in while its pane is drawn. A route shows in one tab at a time: going to one open in another tab shows that tab
//! instead (so a screen the app has one of, such as Files, is only ever in one pane). Closing a tab whose page has
//! unsaved changes asks first, as leaving it does. The panes, their tabs and the focused pane are kept per project
//! on this computer (`_pagePanes`).

use super::{NativePage, PageInfo, Shell, is_page_path};
use crate::panes::{Node, Zone};
use fabric_ui::widgets::TabBarOptions;
use fabric_ui::{Direction, Rect, Ui, Vec2, vec2};
use std::collections::{HashMap, HashSet};
use taskproxy::shell_view;

/// Where the panes are kept in each project's data.
pub const PANES_KEY: &str = "_pagePanes";
/// The route a page's Unsaved Changes goes on to when its tab is being closed: the tab closes.
pub const CLOSE_TAB: &str = "#close-tab";

/// A tab's page while another is shown in its place: what the shell holds for the page shown.
pub struct PaneSlot {
    native_page: Option<NativePage>,
    page: PageInfo,
    doc: String,
    pages: crate::pages::Pages,
    plugin_page: crate::plugin_page::PluginPage,
}

/// A nav link (a page, a plugin's page or a screen) being dragged: its route, and where the pointer is in the window
/// (the nav and the page may be areas of their own), let go of once `dropped`.
#[derive(Clone, Debug, PartialEq)]
pub struct NavDrag {
    pub route: String,
    pub at: Vec2,
    pub dropped: bool,
}

/// What a pane asked for while the panes were drawn, done once they all are.
#[derive(Clone, Debug, PartialEq)]
enum PaneOp {
    /// Going to a route another tab holds (or that this one does through another tab).
    Go(String),
    /// A tab chosen in a pane's bar.
    Show(Vec<u8>, String),
    /// The pane used, which takes focus.
    Focus(Vec<u8>),
    /// A tab closed, asked first when its page had unsaved changes.
    Close(String),
    /// A route dragged (from a pane, or the nav when None) and dropped on a pane, at its edge or in its middle.
    Move { route: String, from: Option<Vec<u8>>, to: Vec<u8>, zone: Zone },
}

/// The page area's panes.
#[derive(Default)]
pub struct PagePanes {
    pub tree: Node,
    /// The focused pane.
    pub focus: Vec<u8>,
    /// The pane whose tab the shell's page fields hold: the focused one, but while another is drawn.
    held: Vec<u8>,
    /// Every other tab's page, by its route.
    slots: HashMap<String, PaneSlot>,
    /// The panes are being drawn: what changes them waits for the end (`ops`).
    pub(super) drawing: bool,
    ops: Vec<PaneOp>,
    /// A nav link being dragged, for the page area to show where it would go and take it when let go of.
    pub nav_drag: Option<NavDrag>,
    /// The project the panes are for (its folder), restored when it opens.
    project: Option<String>,
    /// The page held was made for the project open before this one: never kept as one of this project's tabs.
    pub(super) held_before: bool,
    /// What was last kept with it.
    kept: Option<serde_json::Value>,
    /// Where a drag would go was drawn in the page area's last frame.
    preview_shown: bool,
}

impl PagePanes {
    /// Whether the page area draws again after each of the nav's frames: a nav link is dragged (the pointer is the
    /// nav's while it is), or where one would go still shows. The nav's frames for pointer moves alone draw no other
    /// area, so in a window whose nav is an area of its own (GTK's) the page showed where a drag would go only as it
    /// was let go of (2026-12-08).
    pub fn follows_nav(&self) -> bool {
        self.nav_drag.is_some() || self.preview_shown
    }

    /// The tabs' pages kept apart whose pane shows them now, and each one's screen.
    pub fn shown_pages(&mut self) -> Vec<(Option<NativePage>, &mut crate::pages::Pages)> {
        let shown: HashSet<String> = self.tree.panes().iter().filter_map(|p| self.tree.pane(p).and_then(|(_, a)| a.map(String::from))).collect();
        self.slots.iter_mut().filter(|(route, _)| shown.contains(*route)).map(|(_, s)| (s.native_page, &mut s.pages)).collect()
    }
}

/// A point in the window (`at`) in an area of it whose window is `host` there (`Context::host_window_rect`: the
/// window's rect in the area's points, None when the area is the whole window).
pub fn window_to_area(at: Vec2, host: Option<Rect>) -> Vec2 {
    at + host.map_or(Vec2::ZERO, |w| w.min)
}

/// Where a tab or nav link let go of at `at` lands among the panes laid out at `rects`: the pane, the part of it
/// (an edge or its middle) and that part's rect, for showing it.
pub fn landing(rects: &[(Vec<u8>, Rect)], at: Vec2) -> Option<(Vec<u8>, Zone, Rect)> {
    let (to, target) = rects.iter().find(|(_, r)| r.contains(at))?;
    let z = crate::panes::zone(*target, at);
    Some((to.clone(), z, crate::panes::zone_rect(*target, z)))
}

/// The route a tab holds after going to `path`: a link to log lines shows the Logs screen.
pub fn route_key(path: &str) -> String {
    if crate::logs::parse_link(path).is_some() { NativePage::Logs.path().to_string() } else { path.to_string() }
}

/// What makes two routes one page of the app: another computer's screens are one screen.
pub fn instance(route: &str) -> &str {
    if crate::peer_screen::PeerScreen::parse(route).is_some() { NativePage::Peer.path() } else { route }
}

/// The route of a page as the shell holds it.
fn route_of(native_page: Option<NativePage>, page: &PageInfo) -> String {
    match native_page {
        Some(NativePage::Page | NativePage::Plugin | NativePage::Doc | NativePage::Peer | NativePage::NotFound) | None => page.path.clone(),
        Some(NativePage::Home) => String::from("/"),
        Some(p) => p.path().to_string(),
    }
}

/// Where each pane of `node` (at `route`, in `rect`) goes, and each split's edge: its split, the split's rect, the
/// edge's, and whether it's across.
fn lay_out(node: &Node, route: Vec<u8>, rect: Rect, panes: &mut Vec<(Vec<u8>, Rect)>, dividers: &mut Vec<(Vec<u8>, Rect, Rect, bool)>) {
    match node {
        Node::Pane { .. } => panes.push((route, rect)),
        Node::Split { across, ratio, a, b } => {
            let (ra, divider, rb) = crate::panes::split_rects(rect, *across, *ratio);
            lay_out(a, [route.clone(), vec![0]].concat(), ra, panes, dividers);
            lay_out(b, [route.clone(), vec![1]].concat(), rb, panes, dividers);
            dividers.push((route, rect, divider, *across));
        }
    }
}

/// The names nav links give their routes, the project's and plugins'.
fn link_names(links: &[shell_view::NavLink], out: &mut HashMap<String, String>) {
    for link in links {
        if let Some(url) = &link.url {
            out.entry(url.clone()).or_insert_with(|| link.name.clone());
        }
        link_names(&link.children, out);
    }
}

impl Shell {
    /// The route of the page the shell holds (the focused pane's).
    pub fn held_route(&self) -> String {
        route_of(self.native_page, &self.page)
    }

    /// A tab's page made new, its websites' events told where every page's are.
    fn new_slot(&self) -> PaneSlot {
        let mut pages = crate::pages::Pages::new(self.app.clone(), self.wake.clone());
        pages.sites.events = self.pages.sites.events.clone();
        PaneSlot {
            native_page: None,
            page: PageInfo::default(),
            doc: String::new(),
            pages,
            plugin_page: crate::plugin_page::PluginPage::new(self.app.clone(), self.wake.clone()),
        }
    }

    /// Puts `slot`'s page in the shell's place for the page shown, and the shell's in the slot.
    fn swap_held(&mut self, slot: &mut PaneSlot) {
        std::mem::swap(&mut self.native_page, &mut slot.native_page);
        std::mem::swap(&mut self.page, &mut slot.page);
        std::mem::swap(&mut self.doc, &mut slot.doc);
        std::mem::swap(&mut self.pages, &mut slot.pages);
        std::mem::swap(&mut self.plugin_page, &mut slot.plugin_page);
    }

    /// Restores the panes kept with the project open now, when it isn't the one they're for (none on a remote
    /// browser's screen, whose pages are its own).
    /// Whether it did.
    pub(super) fn panes_follow_project(&mut self) -> bool {
        let open = shell_view::open_project(&self.app).map(|p| p.path);
        if open == self.panes.project {
            return false;
        }
        self.panes.project = open;
        self.panes.held_before = true;
        self.panes.slots.clear();
        let kept = if crate::remote_screens::is_remote() { None } else { shell_view::project_value(&self.app, PANES_KEY).map(|(_, v)| v) };
        let mut tree = kept.as_ref().and_then(|k| serde_json::from_value::<Node>(k["tree"].clone()).ok()).unwrap_or_default();
        // (A page in one tab only, kept in the first holding it)
        tree.dedupe(|t: &str| instance(t).to_string());
        if tree.paths().is_empty() {
            tree = Node::default();
        }
        let focus: Vec<u8> = kept.as_ref().and_then(|k| serde_json::from_value(k["focus"].clone()).ok()).unwrap_or_default();
        self.panes.kept = kept;
        self.panes.focus = if tree.pane(&focus).is_some() { focus } else { tree.panes().into_iter().next().unwrap_or_default() };
        self.panes.held = self.panes.focus.clone();
        self.panes.tree = tree;
        true
    }

    /// Keeps the panes with the project they're for, when they changed.
    fn keep_panes(&mut self) {
        if crate::remote_screens::is_remote() || self.panes.project.is_none() || shell_view::open_project(&self.app).map(|p| p.path) != self.panes.project {
            return;
        }
        let value = serde_json::json!({ "tree": self.panes.tree, "focus": self.panes.focus });
        if self.panes.kept.as_ref() != Some(&value) {
            self.panes.kept = Some(value.clone());
            self.keep_project_value(PANES_KEY, value);
        }
    }

    /// The held pane shows the route the shell holds: gone to there, it takes the place of the tab it was.
    pub(super) fn sync_held(&mut self) {
        let held = self.held_route();
        let at = self.panes.held.clone();
        let Some(Node::Pane { tabs, active }) = self.panes.tree.at(&at) else { return };
        if active.as_deref() == Some(held.as_str()) {
            return;
        }
        if !tabs.contains(&held) {
            match active.as_ref().and_then(|a| tabs.iter().position(|t| t == a)) {
                Some(i) => tabs[i] = held.clone(),
                None => tabs.push(held.clone()),
            }
        }
        *active = Some(held.clone());
        // (A tab of it kept apart is this one now)
        self.panes.slots.remove(&held);
    }

    /// The focused pane's tab is the one the shell holds, its page made when it has none yet; tabs no pane holds any
    /// more are let go (their unsaved changes kept with the project, as leaving a page keeps them).
    pub(super) fn reconcile(&mut self) {
        if self.panes.tree.pane(&self.panes.focus).is_none() {
            self.panes.focus = self.panes.tree.panes().into_iter().next().unwrap_or_default();
        }
        self.panes.held = self.panes.focus.clone();
        let want = self.panes.tree.pane(&self.panes.focus).and_then(|(_, a)| a.map(String::from));
        let held = self.held_route();
        if let Some(want) = want.filter(|w| *w != held) {
            let fresh = !self.panes.slots.contains_key(&want);
            let mut slot = self.panes.slots.remove(&want).unwrap_or_else(|| self.new_slot());
            self.swap_held(&mut slot);
            // (The page of the project open before, though this one has a tab of the same address: kept as it, a
            // plugin's page showed that project's repository, 2026-12-31)
            if std::mem::take(&mut self.panes.held_before) {
                slot.pages.keep_draft();
            } else {
                self.panes.slots.insert(held, slot);
            }
            if fresh {
                self.go_here(&want);
            }
        } else if self.panes.held_before && self.panes.project.is_some() && self.native_page == Some(NativePage::Plugin) {
            self.go_here(&self.held_route());
        }
        let open: HashSet<String> = self.panes.tree.paths().into_iter().collect();
        self.panes.slots.retain(|route, slot| {
            let keep = open.contains(route);
            if !keep {
                slot.pages.keep_draft();
            }
            keep
        });
    }

    /// The focused pane's page: where it is now that the tree changed, else the first pane.
    fn refocus(&mut self, shown: Option<String>) {
        let at = shown.and_then(|s| self.panes.tree.find(&s));
        self.panes.focus = at.unwrap_or_else(|| self.panes.tree.panes().into_iter().next().unwrap_or_default());
    }

    fn focused_active(&self) -> Option<String> {
        self.panes.tree.pane(&self.panes.focus).and_then(|(_, a)| a.map(String::from))
    }

    /// Goes to `path` in the tab holding it already, when another does: true when it did (or will, once the panes
    /// are drawn).
    pub(super) fn go_to_tab(&mut self, path: &str) -> bool {
        let key = route_key(path);
        if instance(&key) == instance(&self.held_route()) {
            return false;
        }
        let Some(pane) = self.panes.tree.find_by(|t| instance(t) == instance(&key)) else { return false };
        if self.panes.drawing {
            self.panes.ops.push(PaneOp::Go(path.to_string()));
            return true;
        }
        let tab = self.panes.tree.pane(&pane).and_then(|(tabs, _)| tabs.iter().find(|t| instance(t) == instance(&key)).cloned()).unwrap_or(key);
        if let Some(Node::Pane { active, .. }) = self.panes.tree.at(&pane) {
            *active = Some(tab.clone());
        }
        self.panes.focus = pane;
        self.reconcile();
        // (A link to log lines, or another computer: on from there)
        if path != tab {
            self.go_here(path);
            self.sync_held();
        }
        true
    }

    /// Once the page area is split, a page gone to from outside the panes (the nav, the header, Search) opens in a new
    /// tab of the focused pane, after its tab shown, rather than in that tab's place (Erik, 2026-12-08): true when it
    /// did. A link followed in a page goes on in its own tab.
    pub(super) fn open_tab_here(&mut self, path: &str) -> bool {
        let key = route_key(path);
        if self.panes.drawing || path == CLOSE_TAB || self.panes.tree.panes().len() < 2 || key == self.held_route() {
            return false;
        }
        let focus = self.panes.focus.clone();
        let Some(Node::Pane { tabs, active }) = self.panes.tree.at(&focus) else { return false };
        let at = active.as_ref().and_then(|a| tabs.iter().position(|t| t == a)).map_or(tabs.len(), |i| i + 1);
        tabs.insert(at, key.clone());
        *active = Some(key.clone());
        self.reconcile();
        if path != key {
            self.go_here(path);
            self.sync_held();
        }
        true
    }

    /// The held tab's page was let go of (its Unsaved Changes answered): its tab closes.
    pub(super) fn close_held(&mut self) {
        let route = self.held_route();
        self.panes.ops.push(PaneOp::Close(route));
        if !self.panes.drawing {
            self.apply_pane_ops();
        }
    }

    /// Whether tab `route`'s page has unsaved changes.
    fn tab_changed(&self, route: &str) -> bool {
        is_page_path(route) && if route == self.held_route() { self.pages.changed() } else { self.panes.slots.get(route).is_some_and(|s| s.pages.changed()) }
    }

    /// The page in tab `route`, when it's a project's page.
    fn tab_pages(&mut self, route: &str) -> Option<&mut crate::pages::Pages> {
        if route == self.held_route() {
            return Some(&mut self.pages);
        }
        self.panes.slots.get_mut(route).map(|s| &mut s.pages)
    }

    /// Closes tab `route` of pane `pane`: its page's Unsaved Changes asked first, shown in its tab.
    fn close_tab(&mut self, pane: &[u8], route: &str) {
        if self.tab_changed(route) {
            self.panes.ops.push(PaneOp::Show(pane.to_vec(), route.to_string()));
            if let Some(pages) = self.tab_pages(route) {
                pages.ask_to_leave(CLOSE_TAB);
            }
        } else {
            self.panes.ops.push(PaneOp::Close(route.to_string()));
        }
    }

    /// Opens `route` (a nav link's) in a pane split off the focused one at `zone`, or as a tab in it (`Center`).
    pub fn open_in_pane(&mut self, route: &str, zone: Zone) {
        let to = self.panes.focus.clone();
        self.panes.ops.push(PaneOp::Move { route: route.to_string(), from: None, to, zone });
        if !self.panes.drawing {
            self.apply_pane_ops();
        }
    }

    /// Does what the panes asked for while drawn.
    fn apply_pane_ops(&mut self) {
        for op in std::mem::take(&mut self.panes.ops) {
            let shown = self.focused_active();
            match op {
                PaneOp::Go(path) => self.go(&path),
                PaneOp::Focus(pane) => {
                    if self.panes.tree.pane(&pane).is_some() {
                        self.panes.focus = pane;
                        self.reconcile();
                    }
                }
                PaneOp::Show(pane, route) => {
                    if let Some(Node::Pane { tabs, active }) = self.panes.tree.at(&pane)
                        && tabs.contains(&route)
                    {
                        *active = Some(route);
                        self.panes.focus = pane;
                        self.reconcile();
                    }
                }
                PaneOp::Close(route) => {
                    let Some(pane) = self.panes.tree.find(&route) else { continue };
                    if let Some(Node::Pane { tabs, active }) = self.panes.tree.at(&pane)
                        && let Some(i) = tabs.iter().position(|t| *t == route)
                    {
                        tabs.remove(i);
                        if active.as_deref() == Some(route.as_str()) {
                            *active = tabs.get(i.saturating_sub(1)).or(tabs.first()).cloned();
                        }
                    }
                    // (Its page let go without asking again: it was asked, or had nothing unsaved)
                    if let Some(pages) = self.tab_pages(&route)
                        && let Some(id) = pages.loaded_id()
                    {
                        pages.keep_draft();
                        pages.discard(&id);
                    }
                    self.panes.tree.prune();
                    if self.panes.tree.paths().is_empty() {
                        self.panes.tree = Node::Pane { tabs: vec![String::from("/")], active: Some(String::from("/")) };
                    }
                    let keep = if shown.as_deref() == Some(route.as_str()) { self.panes.tree.pane(&pane).and_then(|(_, a)| a.map(String::from)) } else { shown };
                    self.refocus(keep);
                    self.reconcile();
                }
                PaneOp::Move { route, from, to, zone } => {
                    let key = route_key(&route);
                    let from = from.or_else(|| self.panes.tree.find_by(|t| instance(t) == instance(&key)));
                    let placed = match &from {
                        Some(from) => {
                            let tab = self.panes.tree.pane(from).and_then(|(tabs, _)| tabs.iter().find(|t| instance(t) == instance(&key)).cloned()).unwrap_or(key.clone());
                            self.panes.tree.place(&tab, from, &to, zone)
                        }
                        None => self.panes.tree.insert(&key, &to, zone),
                    };
                    let Some(placed) = placed else { continue };
                    self.panes.focus = placed;
                    self.reconcile();
                    if route != key {
                        self.go_here(&route);
                        self.sync_held();
                    }
                }
            }
        }
    }

    /// The page area: its panes, each with its tabs (while there's more than one pane, or tab) and its page, and the
    /// edges between them; where a dragged tab or nav link would go, and it going there when let go of.
    pub(super) fn panes_ui(&mut self, ui: &mut Ui) {
        // (The page held is another project's once it opened: the focused pane's is made for it)
        if !self.panes_follow_project() {
            self.sync_held();
        }
        self.reconcile();
        let full = ui.max_rect();
        let tree = self.panes.tree.clone();
        let several = tree.panes().len() > 1;
        // (Tabs are named as the nav names their pages)
        let mut names = HashMap::new();
        if several || tree.paths().len() > 1 {
            if let Some(open) = shell_view::open_project(&self.app) {
                link_names(&open.navigation, &mut names);
            }
            link_names(self.plugin_nav.links(), &mut names);
        }
        let mut rects: Vec<(Vec<u8>, Rect)> = Vec::new();
        let mut dividers: Vec<(Vec<u8>, Rect, Rect, bool)> = Vec::new();
        // (A phone shows the focused pane alone: a page in another is gone to from the start menu, which focuses it)
        if self.phone && tree.pane(&self.panes.focus).is_some() {
            rects.push((self.panes.focus.clone(), full));
        } else {
            lay_out(&tree, Vec::new(), full, &mut rects, &mut dividers);
        }
        let mut drag: Option<(Option<Vec<u8>>, String, Vec2, bool)> = None;
        self.panes.drawing = true;
        // (The focused pane first: the keys its page takes are its, before another's could)
        let mut order = rects.clone();
        order.sort_by_key(|(route, _)| *route != self.panes.focus);
        for (route, rect) in order {
            if let Some((tabs, active)) = tree.pane(&route) {
                self.pane_ui(ui, &route, tabs, active, rect, several, &names, &mut drag);
            }
        }
        for (route, rect, divider, across) in dividers {
            if let Some(share) = crate::panes::divider_ui(ui, &route, rect, divider, across)
                && let Some(Node::Split { ratio, .. }) = self.panes.tree.at(&route)
            {
                *ratio = share;
            }
        }
        self.panes.drawing = false;
        self.panes.held = self.panes.focus.clone();
        // A nav link dragged over the page, where the window has it
        if drag.is_none()
            && let Some(nav) = self.panes.nav_drag.clone()
        {
            let at = window_to_area(nav.at, ui.ctx().host_window_rect());
            if nav.dropped {
                self.panes.nav_drag = None;
            }
            drag = Some((None, nav.route, at, nav.dropped));
        }
        self.panes.preview_shown = false;
        if let Some((from, route, at, dropped)) = drag
            && let Some((to, z, part)) = landing(&rects, at)
        {
            if dropped {
                self.panes.ops.push(PaneOp::Move { route, from, to, zone: z });
            } else {
                let accent = ui.theme().accent;
                ui.paint_rect_on_top(part, accent.alpha(0.25), 4.0);
                self.panes.preview_shown = true;
            }
        }
        self.apply_pane_ops();
        self.keep_panes();
        self.close_peer_unless_shown();
    }

    /// Ends another computer's screen once no pane shows it (gone from, its tab closed): it went on asking for frames,
    /// and its screen kept the focus it last had here, so links and copies that computer asked for were still carried
    /// out here.
    fn close_peer_unless_shown(&mut self) {
        if self.peer_screen.desktop_id.is_empty() {
            return;
        }
        let shown = self.native_page == Some(NativePage::Peer)
            || self.panes.tree.panes().iter().any(|p| self.panes.tree.pane(p).and_then(|(_, a)| a).is_some_and(|a| crate::peer_screen::PeerScreen::parse(a).is_some()));
        if !shown {
            self.peer_screen.close();
            self.peer_screen.desktop_id.clear();
        }
    }

    /// A tab's name: the nav's for its page, else the page's own title, the app's page's, or the screen's.
    fn tab_title(&self, route: &str, names: &HashMap<String, String>) -> String {
        if let Some(name) = names.get(route) {
            return name.clone();
        }
        let held = route == self.held_route();
        if is_page_path(route) {
            let pages = if held { Some(&self.pages) } else { self.panes.slots.get(route).map(|s| &s.pages) };
            return pages.and_then(|p| p.title()).map(|(t, _)| t).filter(|t| !t.is_empty()).unwrap_or_else(|| String::from("Page"));
        }
        if crate::plugin_page::parse_url(route).is_some() {
            let plugin = if held { Some(&self.plugin_page) } else { self.panes.slots.get(route).map(|s| &s.plugin_page) };
            return plugin.map(|p| p.title().0).filter(|t| !t.is_empty()).unwrap_or_else(|| NativePage::Plugin.title().to_string());
        }
        if route == "/" {
            return String::from("Settings");
        }
        if let Some((title, _)) = crate::app_pages::doc_title(route) {
            return title;
        }
        if crate::peer_screen::PeerScreen::parse(route).is_some() {
            return NativePage::Peer.title().to_string();
        }
        crate::shell::SCREENS.iter().find(|p| p.path() == route).map_or_else(|| route.to_string(), |p| p.title().to_string())
    }

    /// One pane: its tabs (each closed, its menu, dragged to another pane), and its page, padded from its edges.
    #[allow(clippy::too_many_arguments)]
    fn pane_ui(&mut self, ui: &mut Ui, route: &[u8], tabs: &[String], active: Option<&str>, rect: Rect, several: bool, names: &HashMap<String, String>, drag: &mut Option<(Option<Vec<u8>>, String, Vec2, bool)>) {
        let focused = self.panes.focus == route;
        // Another pane's tab is swapped in while it's drawn
        let mut swapped = None;
        if !focused {
            let key = active.map(String::from).unwrap_or_default();
            let fresh = !self.panes.slots.contains_key(&key);
            let mut slot = self.panes.slots.remove(&key).unwrap_or_else(|| self.new_slot());
            self.swap_held(&mut slot);
            swapped = Some(slot);
            self.panes.held = route.to_vec();
            if fresh && !key.is_empty() {
                self.go_here(&key);
            }
        }
        let shown = active.map(instance).unwrap_or_default().to_string();
        // (Ids by the page shown, never by the order drawn: the focused pane draws first, so a click that moved focus
        // swapped every widget's id between the panes, and the press, scroll and focus went to the other pane's)
        ui.push_id(("pane", shown), |ui| {
            let ui = &mut ui.child_ui_clipped(rect, Direction::Vertical);
            if several && focused {
                let accent = ui.theme().accent;
                ui.paint_stroke(rect.expand(-1.0), accent.alpha(0.6), 2.0, 1.0);
            }
            let mut top = rect.min.y;
            if several || tabs.len() > 1 {
                let mut bar = ui.child_ui(Rect::from_min_max(rect.min + vec2(6.0, 4.0), vec2(rect.max.x - 6.0, rect.max.y)), Direction::Vertical);
                self.tabs_ui(&mut bar, route, tabs, active, rect, names, drag);
                top = bar.cursor().y;
            }
            let inner = super::page_inner(Rect::from_min_max(vec2(rect.min.x, top), rect.max));
            self.pages.keys = focused;
            let key = super::page_key(self.native_page, &self.page.path);
            let mut padded = ui.child_ui(inner, Direction::Vertical);
            padded.page_transition("page change", key, |ui| self.screen_ui(ui));
        });
        // The pane used (a press in it, not on a popup over it) has focus
        let input = ui.ctx().input();
        let pressed = input.primary.pressed || input.secondary.pressed;
        if !focused
            && pressed
            && let Some(p) = ui.pointer()
            && rect.contains(p)
            && !ui.ctx().on_popup(p)
        {
            self.panes.ops.push(PaneOp::Focus(route.to_vec()));
        }
        self.sync_held();
        if let Some(mut slot) = swapped {
            self.swap_held(&mut slot);
            let key = route_of(slot.native_page, &slot.page);
            self.panes.slots.insert(key, slot);
            self.panes.held = self.panes.focus.clone();
        }
    }

    /// A pane's tabs: one chosen shows it, closed (asking first for unsaved changes), moved in the bar, its menu, and
    /// dragged off the bar to another pane or an edge.
    #[allow(clippy::too_many_arguments)]
    fn tabs_ui(&mut self, ui: &mut Ui, route: &[u8], tabs: &[String], active: Option<&str>, rect: Rect, names: &HashMap<String, String>, drag: &mut Option<(Option<Vec<u8>>, String, Vec2, bool)>) {
        let titles: Vec<String> = tabs.iter().map(|t| self.tab_title(t, names)).collect();
        let names_shown: Vec<&str> = titles.iter().map(String::as_str).collect();
        let marked: Vec<bool> = tabs.iter().map(|t| self.tab_changed(t)).collect();
        let mut chosen = active.and_then(|a| tabs.iter().position(|t| t == a)).unwrap_or(0);
        let bar = ui.tab_bar_marked("page-tabs", &mut chosen, &names_shown, &marked, TabBarOptions { closable: true, reorderable: true, ..Default::default() });
        let mut close: Vec<String> = bar.closed.and_then(|at| tabs.get(at)).cloned().into_iter().collect();
        let count = tabs.len();
        for (at, response) in bar.tabs.iter().enumerate() {
            ui.context_menu(response, |ui| {
                if ui.menu_item("Close").clicked() {
                    close = vec![tabs[at].clone()];
                }
                if count > 1 && ui.menu_item("Close Others").clicked() {
                    close = tabs.iter().enumerate().filter(|(o, _)| *o != at).map(|(_, t)| t.clone()).collect();
                }
                // (As a drag to the pane's right or bottom edge would)
                for (label, zone) in [("Split Right", Zone::Right), ("Split Down", Zone::Bottom)] {
                    if count > 1 && ui.menu_item(label).clicked() {
                        let at_edge = if zone == Zone::Right { vec2(rect.max.x - 2.0, rect.center().y) } else { vec2(rect.center().x, rect.max.y - 2.0) };
                        *drag = Some((Some(route.to_vec()), tabs[at].clone(), at_edge, true));
                    }
                }
            });
        }
        if let Some((from, to)) = bar.moved
            && let Some(Node::Pane { tabs, .. }) = self.panes.tree.at(route)
            && from < tabs.len()
            && to < tabs.len()
        {
            let t = tabs.remove(from);
            tabs.insert(to, t);
        }
        if let Some((at, p)) = bar.dragging.or(bar.dropped)
            && let Some(tab) = tabs.get(at)
        {
            *drag = Some((Some(route.to_vec()), tab.clone(), p, bar.dropped.is_some()));
        }
        for tab in close {
            self.close_tab(route, &tab);
        }
        if bar.changed
            && let Some(tab) = tabs.get(chosen)
        {
            self.panes.ops.push(PaneOp::Show(route.to_vec(), tab.clone()));
        }
    }

    /// Every tab's page kept apart, for what each of them does (drafts kept, search marks taken away, websites).
    pub(super) fn other_pages(&mut self) -> impl Iterator<Item = &mut crate::pages::Pages> {
        self.panes.slots.values_mut().map(|s| &mut s.pages)
    }

    /// Whether some pane shows `page` (a screen the app has one of).
    pub(super) fn pane_shows(&self, page: NativePage) -> bool {
        self.native_page == Some(page) || self.panes.tree.panes().iter().any(|p| self.panes.tree.pane(p).and_then(|(_, a)| a) == Some(page.path()))
    }

    /// Takes `route` out of every pane (its page deleted), the panes left showing what they have.
    pub(super) fn forget_route(&mut self, route: &str) {
        let shown = self.focused_active().filter(|a| a != route);
        self.panes.tree.forget(route);
        self.panes.tree.prune();
        if self.panes.tree.paths().is_empty() {
            self.panes.tree = Node::Pane { tabs: vec![String::from("/")], active: Some(String::from("/")) };
        }
        self.refocus(shown);
        self.reconcile();
    }

    /// A nav link (`route`, its widget `r`) dragged: where the pointer is in the window, for the page area.
    pub(super) fn nav_drag_source(&mut self, ui: &mut Ui, r: &fabric_ui::Response, route: &str) {
        if !ui.drag_source(r, route.to_string()) {
            return;
        }
        let window = ui.ctx().host_window_rect().map_or(Vec2::ZERO, |w| w.min);
        let at = ui.pointer().map(|p| p - window).or_else(|| self.panes.nav_drag.as_ref().map(|d| d.at)).unwrap_or_default();
        let dropped = ui.ctx().input().primary.released;
        self.panes.nav_drag = Some(NavDrag { route: route.to_string(), at, dropped });
        ui.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};
    use std::cell::RefCell;
    use std::rc::Rc;
    use taskproxy::app::AppCtx;

    const ALPHA: &str = "/3b8e5d21-7c4f-4a90-b6e2-9d1f0a5c8e41";
    const BETA: &str = "/3b8e5d21-7c4f-4a90-b6e2-9d1f0a5c8e42";
    const SIZE: Vec2 = Vec2 { x: 1400.0, y: 900.0 };

    /// A drag from the nav (an area of its own in GTK's window, the pointer in the window's points) lands where the
    /// page area has the pointer, and the page area follows the nav's frames while it's dragged, and once after, so
    /// where it would go shows as it moves (2026-12-08: it showed only as it was let go of).
    #[test]
    fn a_nav_drag_lands_where_the_page_area_has_the_pointer_and_the_page_follows_it() {
        // (The page area at (330, 50) in the window: the window from there is at (-330, -50))
        let host = Some(Rect::from_min_size(vec2(-330.0, -50.0), vec2(1400.0, 900.0)));
        let at = window_to_area(vec2(1300.0, 400.0), host);
        assert_eq!(at, vec2(970.0, 350.0));
        let rects = vec![(vec![0], Rect::from_min_size(vec2(0.0, 0.0), vec2(500.0, 800.0))), (vec![1], Rect::from_min_size(vec2(506.0, 0.0), vec2(494.0, 800.0)))];
        let (to, zone, part) = landing(&rects, at).unwrap();
        assert_eq!((to, zone), (vec![1], Zone::Right));
        assert_eq!(part, crate::panes::zone_rect(rects[1].1, Zone::Right));
        assert_eq!(landing(&rects, vec2(-5.0, 10.0)), None, "over the nav, nowhere");
        let mut panes = PagePanes::default();
        assert!(!panes.follows_nav());
        panes.nav_drag = Some(NavDrag { route: String::from(ALPHA), at: vec2(1300.0, 400.0), dropped: false });
        assert!(panes.follows_nav(), "while dragged");
        panes.nav_drag = None;
        panes.preview_shown = true;
        assert!(panes.follows_nav(), "once more, to take away what it showed");
    }

    /// In a window with the nav beside the page as an area of its own, a nav link dragged over the page shows where
    /// it would go as the pointer moves, before it's let go of.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_nav_link_dragged_over_the_page_shows_where_it_would_go_before_it_is_let_go_of() {
        let (app, dir) = app();
        two_pages(&app, &dir).await;
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        shell.borrow_mut().go(ALPHA);
        let (n, p) = (shell.clone(), shell.clone());
        let mut nav = Harness::new(move |ui| n.borrow_mut().nav_ui(ui));
        // (Each area of one window, as GTK's tells them where the window is)
        nav.ctx().set_window_rect(Some(Rect::from_min_size(vec2(0.0, 0.0), SIZE)));
        nav.set_size(vec2(crate::shell::NAV_W, SIZE.y)).steps(2);
        let mut page = Harness::new(move |ui| p.borrow_mut().native_page_ui(ui));
        page.ctx().set_window_rect(Some(Rect::from_min_size(vec2(-crate::shell::NAV_W, 0.0), SIZE)));
        page.set_size(vec2(SIZE.x - crate::shell::NAV_W, SIZE.y)).step();
        // The nav's pointer goes past its own edge, held (as GTK's grab gives the nav every move)
        let from = nav.get(Role::ToggleButton, "Beta").rect.center();
        nav.drag_hold(from, vec2(SIZE.x - 20.0, SIZE.y / 2.0)).step();
        assert!(shell.borrow().panes.follows_nav());
        page.step();
        assert!(shell.borrow().panes.preview_shown, "shown while held");
        assert_eq!(shell.borrow().panes.tree.paths(), [ALPHA], "not placed yet");
        nav.release_at(vec2(SIZE.x - 20.0, SIZE.y / 2.0)).step();
        page.step();
        assert_eq!(shell.borrow().panes.tree.paths(), [ALPHA, BETA]);
        assert!(!shell.borrow().panes.follows_nav());
    }

    /// Another computer's screen ends once the page area leaves it (it went on asking for frames, with the focus it
    /// last had here), and is shown again when gone back to.
    /// A phone shows one pane of a page split in two: the focused one, over the whole width, and the split is there
    /// again in a wide window.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_phone_shows_the_focused_pane_alone() {
        let (app, dir) = app();
        two_pages(&app, &dir).await;
        let (shell, mut wide) = window(&app);
        shell.borrow_mut().open_in_pane(BETA, Zone::Right);
        wide.steps(4);
        let shown = |h: &Harness| ["Alpha text.", "Beta text."].map(|text| h.tree().find_label(text).is_some());
        wait(&mut wide, |h| shown(h) == [true, true]);
        let size = vec2(376.0, 700.0);
        let drawn = shell.clone();
        let mut phone = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        phone.set_size(size).steps(3);
        assert_eq!(shown(&phone), [false, true], "{}", phone.tree().dump());
        wide.steps(2);
        assert_eq!(shown(&wide), [true, true], "the split is kept");
    }

    #[test]
    fn leaving_another_computers_screen_ends_it() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().go("/computer/d1");
        let drawn = shell.clone();
        let mut page = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        page.set_size(SIZE).step();
        assert_eq!(shell.borrow().peer_screen.desktop_id, "d1", "open while shown");
        shell.borrow_mut().go("/files");
        page.step();
        assert!(shell.borrow().peer_screen.desktop_id.is_empty(), "ended once left");
        shell.borrow_mut().go("/computer/d1");
        page.step();
        assert_eq!(shell.borrow().peer_screen.desktop_id, "d1", "shown again");
    }

    #[test]
    fn a_route_is_one_tab_by_its_page() {
        assert_eq!(route_key("/logs?source=app&line=4"), "/logs");
        assert_eq!(route_key("/files"), "/files");
        assert_eq!(instance("/computer/d1"), instance("/computer/d2"));
        assert_ne!(instance("/files"), instance("/git-controller"));
    }

    fn app() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        (app, dir)
    }

    /// A project open with two pages in its nav, Alpha and Beta.
    async fn two_pages(app: &AppCtx, dir: &tempfile::TempDir) {
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::write(root.join(".taskproxy/Navigation.json"), format!(r#"[{{"name":"Alpha","icon":"page","url":"{ALPHA}"}},{{"name":"Beta","icon":"page","url":"{BETA}"}}]"#)).unwrap();
        for (route, name) in [(ALPHA, "Alpha"), (BETA, "Beta")] {
            std::fs::write(root.join(format!(".taskproxy/pages{route}.md")), format!("---\ntitle: \"{name} Page\"\nsubtitle: \"\"\n---\n\n{name} text.\n")).unwrap();
        }
        let path = root.to_string_lossy().replace('\\', "/");
        let args = taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap();
        taskproxy::commands::from_window(app, "taskproxy", "get_project_data", args).await.unwrap();
    }

    /// The whole window, drawn as winit's is, on page Alpha once it's read.
    fn window(app: &AppCtx) -> (Rc<RefCell<Shell>>, Harness<'static>) {
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        shell.borrow_mut().go(ALPHA);
        let drawn = shell.clone();
        let mut window = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, SIZE));
        window.set_size(SIZE).steps(2);
        wait(&mut window, |_| shell.borrow().pages.loaded_id().is_some());
        (shell, window)
    }

    /// Draws frames until `done` (at most 60 s, only to end a test that would hang).
    fn wait(window: &mut Harness<'static>, mut done: impl FnMut(&Harness<'static>) -> bool) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !done(window) {
            assert!(std::time::Instant::now() < until, "it never happened: {}", window.tree().dump());
            window.step();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        crate::ui::settle(window);
    }

    /// Splits the page area with Beta at its right edge, dragged there from the nav.
    fn drag_beta_right(window: &mut Harness<'static>) {
        let from = window.get(Role::ToggleButton, "Beta").rect.center();
        window.drag_at(from, vec2(SIZE.x - 20.0, SIZE.y / 2.0), 8).steps(2);
    }

    /// A nav link dragged to the page's right edge splits it, the page in the new pane; each pane draws its own page,
    /// and the header's title is the focused pane's, following a click in the other.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_nav_link_dropped_at_a_panes_edge_splits_it_and_the_title_follows_focus() {
        let (app, dir) = app();
        two_pages(&app, &dir).await;
        let (shell, mut window) = window(&app);
        assert!(window.query(Role::TabList, "").is_none(), "one page alone has no tabs");
        drag_beta_right(&mut window);
        let tree = shell.borrow().panes.tree.clone();
        assert!(matches!(&tree, Node::Split { across: true, .. }), "{tree:?}");
        assert_eq!(tree.paths(), [ALPHA, BETA]);
        assert_eq!(shell.borrow().panes.focus, vec![1], "the new pane has focus");
        // Both pages drawn, each by its own pane, and the header titled by the focused one's
        wait(&mut window, |w| {
            let all = w.tree().dump();
            all.contains("Alpha text.") && all.contains("Beta text.") && w.query(Role::Heading, "Beta Page").is_some()
        });
        assert_eq!(shell.borrow().pages.loaded_id().map(|id| format!("/{id}")).as_deref(), Some(BETA));
        // A click in the other pane gives it focus, and the title
        let alpha = window.get(Role::Tab, "Alpha").rect;
        window.click_at(vec2(alpha.center().x, SIZE.y - 120.0)).steps(2);
        assert_eq!(shell.borrow().panes.focus, vec![0]);
        wait(&mut window, |w| w.query(Role::Heading, "Alpha Page").is_some());
        assert_eq!(shell.borrow().held_route(), ALPHA);
        // A link from the nav to a page another pane shows goes to that pane
        shell.borrow_mut().go(BETA);
        assert_eq!((shell.borrow().panes.focus.clone(), shell.borrow().held_route()), (vec![1], BETA.to_string()));
        // Split, a page gone to from the nav opens in a new tab of the focused pane, its page left in its own tab
        shell.borrow_mut().go("/files");
        assert_eq!(shell.borrow().panes.tree.pane(&[1]), Some((&[BETA.to_string(), String::from("/files")][..], Some("/files"))));
        assert_eq!(shell.borrow().native_page, Some(NativePage::Files));
        // and one already a tab there is shown, not added again
        shell.borrow_mut().go(BETA);
        assert_eq!(shell.borrow().panes.tree.paths(), [ALPHA, BETA, "/files"], "never in two");
        assert_eq!(shell.borrow().held_route(), BETA);
    }

    /// A click that gives another pane focus leaves each pane's widgets as they were: its page stays scrolled where it
    /// was, and its widgets keep their ids, so the press reaches what was clicked (the focused pane draws first, and
    /// the panes' ids came from the order drawn, so they swapped between the panes on every change of focus).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_click_giving_a_pane_focus_keeps_its_scroll_and_widgets() {
        let (app, dir) = app();
        two_pages(&app, &dir).await;
        let lines: Vec<String> = (1..=150).map(|i| format!("Alpha line {i}.")).collect();
        std::fs::write(dir.path().join(format!("repo/.taskproxy/pages{ALPHA}.md")), format!("---\ntitle: \"Alpha Page\"\nsubtitle: \"\"\n---\n\n{}\n", lines.join("\n\n"))).unwrap();
        let (shell, mut window) = window(&app);
        drag_beta_right(&mut window);
        wait(&mut window, |w| {
            let all = w.tree().dump();
            all.contains("Alpha line 1.") && all.contains("Beta text.")
        });
        assert_eq!(shell.borrow().panes.focus, vec![1], "Beta's pane has focus");
        // Alpha's page scrolled down, its pane still not focused
        let over_alpha = vec2(SIZE.x / 4.0, SIZE.y / 2.0);
        window.scroll_at(over_alpha, vec2(0.0, -1200.0)).steps(3);
        assert_eq!(shell.borrow().panes.focus, vec![1]);
        let line = |w: &Harness<'static>| w.tree().iter().find(|n| n.label == "Alpha line 40.").map(|n| (n.id, n.rect.min.y));
        let tab = |w: &Harness<'static>| w.get(Role::Tab, "Alpha").id;
        let (before, alpha_tab) = (line(&window), tab(&window));
        assert!(before.is_some(), "line 40 in sight: {}", window.tree().dump());
        // A click in Alpha's pane (its tab) gives it focus, and nothing in it moves or changes
        let at = window.get(Role::Tab, "Alpha").rect.center();
        window.click_at(at).steps(3);
        assert_eq!(shell.borrow().panes.focus, vec![0], "Alpha's pane has focus");
        assert_eq!(line(&window), before, "Alpha's page stays where it was scrolled to");
        assert_eq!(tab(&window), alpha_tab, "Alpha's widgets keep their ids");
    }

    /// With one pane, a page gone to from the nav takes the place of the page shown, as before panes.
    #[tokio::test(flavor = "multi_thread")]
    async fn with_one_pane_a_page_gone_to_replaces_the_one_shown() {
        let (app, dir) = app();
        two_pages(&app, &dir).await;
        let (shell, mut window) = window(&app);
        shell.borrow_mut().go(BETA);
        window.step();
        assert_eq!(shell.borrow().panes.tree.paths(), [BETA]);
        assert_eq!(shell.borrow().held_route(), BETA);
    }

    /// A pane holds tabs: one dropped in a pane's middle goes into its tabs, a tab chosen shows its page (each kept as
    /// it was), and a tab whose page has unsaved changes asks before it closes.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pane_holds_tabs_and_asks_before_closing_one_with_unsaved_changes() {
        let (app, dir) = app();
        two_pages(&app, &dir).await;
        let (shell, mut window) = window(&app);
        shell.borrow_mut().open_in_pane(BETA, Zone::Center);
        window.steps(2);
        assert_eq!(shell.borrow().panes.tree.pane(&[]), Some((&[ALPHA.to_string(), BETA.to_string()][..], Some(BETA))));
        wait(&mut window, |w| w.query(Role::Heading, "Beta Page").is_some() && w.query(Role::Tab, "Alpha").is_some());
        // Back to Alpha's tab: its page as it was left, not read again
        window.click(Role::Tab, "Alpha").steps(2);
        assert_eq!(shell.borrow().held_route(), ALPHA);
        assert!(shell.borrow().pages.loaded_id().is_some(), "kept");
        wait(&mut window, |w| w.query(Role::Heading, "Alpha Page").is_some());
        // Alpha changed and closed: asked first, and closed once left without saving
        let segments = |text: &str| vec![String::from(text)];
        shell.borrow_mut().pages.show_for_test(segments("Alpha text."), segments("Alpha changed."));
        window.step();
        window.click(Role::Button, "Close Alpha").steps(2);
        assert!(shell.borrow().panes.tree.paths().contains(&ALPHA.to_string()), "not before it's answered");
        wait(&mut window, |w| w.query(Role::Button, "Leave Without Saving").is_some());
        window.click(Role::Button, "Leave Without Saving").steps(2);
        assert_eq!(shell.borrow().panes.tree.paths(), [BETA]);
        assert_eq!(shell.borrow().held_route(), BETA);
        assert!(window.query(Role::TabList, "").is_none(), "one page alone again");
    }

    /// Once the page area is split, Even Out Panes shows left of Search in the header, and sizes the panes evenly.
    #[tokio::test(flavor = "multi_thread")]
    async fn even_out_panes_shows_left_of_search_once_split_and_evens_them() {
        let (app, dir) = app();
        two_pages(&app, &dir).await;
        let (shell, mut window) = window(&app);
        assert!(window.query(Role::Button, crate::shell::EVEN_OUT).is_none(), "not with one pane");
        drag_beta_right(&mut window);
        let (even, search) = (window.get(Role::Button, crate::shell::EVEN_OUT).rect, window.get(Role::Button, "Search").rect);
        // (Right beside it: on its row, before it, and no other button between them)
        let same_row = |a: fabric_ui::Rect, b: fabric_ui::Rect| a.min.y < b.max.y && b.min.y < a.max.y;
        let between: Vec<String> = window.all(Role::Button).into_iter().filter(|b| same_row(b.rect, search) && b.rect.min.x >= even.max.x && b.rect.max.x <= search.min.x).map(|b| b.label).collect();
        assert!(same_row(even, search) && even.max.x <= search.min.x && between.is_empty(), "left of Search: {even:?} {search:?} {between:?}");
        if let Node::Split { ratio, .. } = &mut shell.borrow_mut().panes.tree {
            *ratio = 0.8;
        }
        window.click(Role::Button, crate::shell::EVEN_OUT).steps(2);
        assert!(matches!(shell.borrow().panes.tree, Node::Split { ratio, .. } if (ratio - 0.5).abs() < 1e-6));
    }

    /// The panes, their tabs and the focused pane are kept with the project, and come back when it's opened again.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_panes_are_kept_with_the_project_and_restored() {
        let (app, dir) = app();
        two_pages(&app, &dir).await;
        let (shell, mut window) = window(&app);
        drag_beta_right(&mut window);
        let kept = || shell_view::project_value(&app, PANES_KEY).map(|(_, v)| v);
        wait(&mut window, |_| kept().is_some_and(|k| k["tree"]["kind"] == "split"));
        let tree = shell.borrow().panes.tree.clone();
        drop(window);
        // (The app started again on the project, on its page last shown)
        let again = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        again.borrow_mut().go(BETA);
        assert_eq!(again.borrow().panes.tree, tree);
        assert_eq!(again.borrow().panes.focus, vec![1]);
        let drawn = again.clone();
        let mut window = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, SIZE));
        window.set_size(SIZE).step();
        wait(&mut window, |w| {
            let all = w.tree().dump();
            all.contains("Alpha text.") && all.contains("Beta text.")
        });
        assert_eq!(again.borrow().panes.tree, tree, "drawn as kept");
        // Kept with a page in two panes (from before): in the first alone
        let mut two = Node::Split { across: true, ratio: 0.5, a: Box::new(Node::Pane { tabs: vec![ALPHA.into(), BETA.into()], active: Some(ALPHA.into()) }), b: Box::new(Node::Pane { tabs: vec![BETA.into()], active: Some(BETA.into()) }) };
        let id = shell_view::open_project(&app).unwrap().id;
        let args = taskproxy::commands::Args::new(serde_json::json!({ "id": id, "patch": { "set": { PANES_KEY: { "tree": two, "focus": [1] } } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", args).await.unwrap();
        let mut third = Shell::new(app.clone(), std::sync::Arc::new(|| {}));
        third.go(ALPHA);
        two.dedupe(|t: &str| t.to_string());
        assert_eq!(third.panes.tree, two);
        assert_eq!(third.panes.tree.paths(), [ALPHA, BETA]);
    }

    /// A plugin notification's link in Alerts opens its page in a new tab of the focused pane, leaving the split and
    /// the Tools drawer as they are (2026-12-08: following GitHub's Actions link closed both).
    /// A plugin's page open in one project isn't shown as the next one's tab of the same address, in front or behind
    /// another (2026-12-31: Actions showed the project before's runs, and its Refresh failed).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_plugins_page_is_made_again_for_the_next_project() {
        let (app, dir) = app();
        let open = async |name: &str| {
            let root = dir.path().join(name);
            std::fs::create_dir_all(&root).unwrap();
            let args = taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": name, "path": root.to_string_lossy().replace('\\', "/") } })).unwrap();
            taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
        };
        let (actions, pulls) = ("/plugin/github/actions", "/plugin/github/pulls");
        for (name, active) in [("behind", pulls), ("front", actions)] {
            open(name).await;
            let id = shell_view::open_project(&app).unwrap().id;
            let tree = Node::Pane { tabs: vec![actions.into(), pulls.into()], active: Some(active.into()) };
            let args = taskproxy::commands::Args::new(serde_json::json!({ "id": id, "patch": { "set": { PANES_KEY: { "tree": tree, "focus": [] } } }, "screen": "test" })).unwrap();
            taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", args).await.unwrap();
        }
        for next in ["behind", "front"] {
            open("first").await;
            let mut shell = Shell::new(app.clone(), std::sync::Arc::new(|| {}));
            shell.go(actions);
            shell.plugin_page.shown = Some(Ok(Rc::new(serde_json::json!({ "type": "text", "text": "the first project's runs" }))));
            open(next).await;
            assert!(shell.panes_follow_project());
            shell.reconcile();
            shell.go(actions);
            assert_eq!(shell.held_route(), actions);
            assert!(shell.plugin_page.shown.is_none(), "{next}: read again for this project");
            // (Kept as ever from then on)
            shell.plugin_page.shown = Some(Ok(Rc::new(serde_json::json!({ "type": "text", "text": "its own runs" }))));
            shell.go(pulls);
            shell.go(actions);
            assert!(shell.plugin_page.shown.is_some(), "{next}: kept while another tab shows");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_alerts_link_opens_its_page_in_a_tab_keeping_the_panes_and_tools() {
        let (app, dir) = app();
        two_pages(&app, &dir).await;
        let (shell, mut window) = window(&app);
        drag_beta_right(&mut window);
        let link = (String::from("Actions"), String::from("actions"), serde_json::Map::new());
        let n = crate::notifications::Notification { plugin: "github".into(), id: "1".into(), title: "Run failed".into(), meta: String::new(), text: "see Actions".into(), theme: "danger", links: vec![link] };
        shell.borrow_mut().notifications.shown.insert("github/1".into(), n);
        shell.borrow_mut().open_screen("alerts", None, None);
        shell.borrow_mut().tools_docked = true;
        window.steps(2);
        window.click(Role::Link, "Actions").steps(3);
        let s = shell.borrow();
        assert_eq!(s.panes.tree.panes().len(), 2, "{:?}", s.panes.tree);
        let paths = s.panes.tree.paths();
        assert!(paths.contains(&ALPHA.to_string()) && paths.contains(&BETA.to_string()) && paths.contains(&"/plugin/github/actions".to_string()), "{paths:?}");
        assert_eq!(s.panel, Some(crate::shell::Panel::Alerts), "the docked Tools drawer stays open");
    }
}
