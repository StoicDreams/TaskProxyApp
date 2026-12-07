//! The Navigation Manager page (`/nav-manager`), as the web one is (`nav-manager.js`, `nav-preview.js`): Cancel and
//! Save over the project's navigation as it'll show, each link and folder chosen to edit (moved with Alt+Up and
//! Alt+Down, or by dragging), Add Folder and Add Page below; beside it the item chosen, its name, its icon and the icon
//! search to choose one, and Delete. While an item is dragged it stays in the list dimmed, a dashed line shows where it
//! will land between items, and each folder shows dashed places to drop it before, at its start, at its end and after
//! it, as the web one does.

use crate::icon_search::IconSearch;
use fabric_ui::{Rect, Role, Sense, Ui, vec2};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::shell_view::NavLink;

/// Where an item is: its index in each list down to it.
pub type At = Vec<usize>;

/// The item at `at`.
pub fn get<'a>(nav: &'a [NavLink], at: &[usize]) -> Option<&'a NavLink> {
    let (first, rest) = at.split_first()?;
    let item = nav.get(*first)?;
    if rest.is_empty() { Some(item) } else { get(&item.children, rest) }
}

fn get_mut<'a>(nav: &'a mut [NavLink], at: &[usize]) -> Option<&'a mut NavLink> {
    let (first, rest) = at.split_first()?;
    let item = nav.get_mut(*first)?;
    if rest.is_empty() { Some(item) } else { get_mut(&mut item.children, rest) }
}

/// The list holding the item at `at`.
fn list_mut<'a>(nav: &'a mut Vec<NavLink>, at: &[usize]) -> Option<&'a mut Vec<NavLink>> {
    match at.split_last() {
        Some((_, [])) => Some(nav),
        Some((_, parent)) => get_mut(nav, parent).map(|p| &mut p.children),
        None => None,
    }
}

/// Moves the item at `at` one place up or down its list; returns where it is now.
pub fn shift(nav: &mut Vec<NavLink>, at: &[usize], up: bool) -> Option<At> {
    let index = *at.last()?;
    let list = list_mut(nav, at)?;
    let to = if up { index.checked_sub(1)? } else { (index + 1 < list.len()).then_some(index + 1)? };
    list.swap(index, to);
    let mut now = at.to_vec();
    *now.last_mut()? = to;
    Some(now)
}

/// Where a dragged item goes: into the list of the folder at `parent` (empty: the top list), before its `index`th
/// item (past its end: at its end).
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub parent: At,
    pub index: usize,
}

/// Takes the item at `from` out and puts it at `to` (as it is before the item is taken out); returns where it is now.
pub fn move_to(nav: &mut Vec<NavLink>, from: &[usize], to: &Place) -> Option<At> {
    // (Not into itself or a folder inside it)
    if to.parent.starts_with(from) {
        return None;
    }
    let (index, depth) = (*from.last()?, from.len() - 1);
    // (Only into a folder: checked before anything moves)
    get(nav, from)?;
    if !to.parent.is_empty() && get(nav, &to.parent).is_none_or(|f| f.url.is_some()) {
        return None;
    }
    let item = list_mut(nav, from)?.remove(index);
    // The folder's place, or the place in the same list, moves up when it came after the item
    let mut parent = to.parent.clone();
    if parent.len() > depth && parent[..depth] == from[..depth] && parent[depth] > index {
        parent[depth] -= 1;
    }
    let mut at = to.index;
    if parent[..] == from[..depth] && at > index {
        at -= 1;
    }
    let list = if parent.is_empty() { nav } else { &mut get_mut(nav, &parent)?.children };
    let at = at.min(list.len());
    list.insert(at, item);
    parent.push(at);
    Some(parent)
}


/// Removes the item at `at`.
pub fn remove(nav: &mut Vec<NavLink>, at: &[usize]) {
    if let (Some(index), Some(list)) = (at.last().copied(), list_mut(nav, at))
        && index < list.len()
    {
        list.remove(index);
    }
}

/// An item dragged: where it was.
struct Dragged(At);

pub struct NavManager {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// The project the navigation shown is of, and the navigation as saved and as edited.
    project: Option<String>,
    saved: Vec<NavLink>,
    pub nav: Vec<NavLink>,
    pub chosen: Option<At>,
    pub icons: IconSearch,
    note: Arc<Mutex<Option<(String, &'static str)>>>,
    /// Where the item being dragged was, while one is.
    dragging: Option<At>,
    /// A page whose Delete was pressed: whether to delete its file too is asked first.
    ask_delete: Option<At>,
    /// Pages deleted (their routes), whose files go to the system's trash when the navigation is saved.
    pub trash: Vec<String>,
}

/// How tall a place to drop an item into a folder, or before or after it, is.
const ZONE_H: f32 = 30.0;

impl NavManager {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> NavManager {
        NavManager {
            icons: IconSearch::new(app.clone(), wake.clone()),
            app,
            wake,
            project: None,
            saved: Vec::new(),
            nav: Vec::new(),
            chosen: None,
            note: Arc::default(),
            dragging: None,
            ask_delete: None,
            trash: Vec::new(),
        }
    }

    /// Reads the open project's navigation again (Cancel), unless it's the one shown.
    fn load(&mut self, force: bool) {
        let open = taskproxy::shell_view::open_project(&self.app);
        let id = open.as_ref().map(|o| o.id.clone());
        if !force && id == self.project {
            return;
        }
        self.project = id;
        self.saved = open.map(|o| o.navigation).unwrap_or_default();
        self.nav = self.saved.clone();
        self.chosen = None;
        self.trash.clear();
    }

    pub fn changed(&self) -> bool {
        self.nav != self.saved
    }

    fn save(&mut self) {
        let (app, wake, note, nav) = (self.app.clone(), self.wake.clone(), self.note.clone(), self.nav.clone());
        // (A page deleted, then put back before saving, keeps its file)
        let trash: Vec<String> = std::mem::take(&mut self.trash).into_iter().filter(|url| crate::page_manage::find_url(&nav, url).is_none()).collect();
        self.saved = self.nav.clone();
        taskproxy::app::spawn(async move {
            let mut result = taskproxy::shell_view::save_navigation(&app, &nav).await;
            // The pages deleted: their files to the system's trash, once the navigation no longer names them
            if result.is_ok() {
                for url in trash {
                    let file = crate::page_manage::page_file(&url);
                    let args = |v: serde_json::Value| taskproxy::commands::Args::new(v);
                    let Ok(read) = args(serde_json::json!({ "filePath": file })) else { continue };
                    if taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_project_file", read).await.is_err() {
                        continue;
                    }
                    let Ok(delete) = args(serde_json::json!({ "path": file })) else { continue };
                    if let Err(err) = taskproxy::commands::from_window(&app, crate::host::WINDOW, "explorer_delete", delete).await {
                        result = Err(err);
                    }
                }
            }
            if let Ok(mut n) = note.lock() {
                *n = Some(match result {
                    Ok(text) => (text, "success"),
                    Err(err) => (err, "danger"),
                });
            }
            wake();
        });
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load(false);
        if self.project.is_none() {
            ui.wrapped_label("Open a project to manage its navigation.");
            return;
        }
        // Ctrl+S (Cmd+S on macOS) saves, as Save does
        if ui.shortcut(fabric_ui::Modifiers::COMMAND, fabric_ui::Key::S) && self.changed() {
            self.save();
        }
        self.delete_ui(ui);
        if let Some((text, variant)) = self.note.lock().ok().and_then(|n| n.clone())
            && crate::widgets::alert(ui, &text, variant, true)
            && let Ok(mut n) = self.note.lock()
        {
            *n = None;
        }
        let area = Rect::from_min_max(ui.cursor(), ui.max_rect().max);
        let left_w = 300.0_f32.min(area.width() * 0.4);
        let left = Rect::from_min_size(area.min, vec2(left_w, area.height()));
        let right = Rect::from_min_max(vec2(area.min.x + left_w + 12.0, area.min.y), area.max);
        ui.reserve(area);
        let mut l = ui.child_ui(left, fabric_ui::Direction::Vertical);
        let changed = self.changed();
        // Cancel at the column's left edge, Save at its right
        let (cancel, save) = crate::widgets::action_row(&mut l, |ui| ui.add_enabled(changed, |ui| crate::widgets::button(ui, "Cancel", "warning")), &[crate::widgets::Action::new("Save", "success").enabled(changed)]);
        l.tooltip(&cancel, if changed { "Reset all nav changes" } else { "No navigation changes to reset" });
        l.tooltip(&save[0], if changed { "Save all nav changes" } else { "No navigation changes to save" });
        if cancel.clicked() {
            self.load(true);
        }
        if save[0].clicked() {
            self.save();
        }
        self.dragging = l.drag_payload::<Dragged>().map(|d| d.0.clone());
        let nav = self.nav.clone();
        l.scroll_area("nav-preview", (left.height() - 120.0).max(120.0), |ui| self.items_ui(ui, &nav, &[], false));
        // The bottom of the list takes an item dragged to the end of the navigation
        if self.dragging.is_some() {
            self.zone_ui(&mut l, "Navigation End", 0.0, Place { parent: Vec::new(), index: nav.len() });
        } else {
            l.allocate(vec2(left_w, ZONE_H));
        }
        l.horizontal(|ui| {
            if ui.button("Add Folder").clicked() {
                self.nav.push(NavLink { name: String::new(), icon: String::from("diamond"), url: None, children: Vec::new() });
                self.chosen = Some(vec![self.nav.len() - 1]);
            }
            if ui.button("Add Page").clicked() {
                self.nav.push(NavLink { name: String::new(), icon: String::from("star"), url: Some(format!("/{}", taskproxy::shell_view::new_page_id())), children: Vec::new() });
                self.chosen = Some(vec![self.nav.len() - 1]);
            }
        });
        drop(l);
        let mut r = ui.child_ui(right, fabric_ui::Direction::Vertical);
        self.detail_ui(&mut r);
    }

    /// The list of links and folders at `at`, each chosen when clicked, moved with Alt+Up and Alt+Down or dragged
    /// (`in_dragged`: the list is in the folder being dragged, where nothing can be dropped).
    fn items_ui(&mut self, ui: &mut Ui, list: &[NavLink], at: &[usize], in_dragged: bool) {
        let indent = at.len() as f32 * 16.0;
        for (index, item) in list.iter().enumerate() {
            let mut here = at.to_vec();
            here.push(index);
            let chosen = self.chosen.as_ref() == Some(&here);
            let folder = item.url.is_none();
            let name = if item.name.is_empty() { if folder { "New Folder" } else { "New Page" } } else { item.name.as_str() };
            let dragged = self.dragging.as_ref() == Some(&here);
            // (Places to drop only while something is dragged, and none in or beside the item dragged itself)
            let places = self.dragging.is_some() && !in_dragged && !dragged;
            if folder && places {
                ui.push_id((&here, "before"), |ui| self.zone_ui(ui, &format!("Before {name}"), indent, Place { parent: at.to_vec(), index }));
            }
            let r = ui.push_id(&here, |ui| crate::widgets::nav_link(ui, &item.icon, name, chosen, indent));
            ui.access(&r, Role::ToggleButton, &format!("{name}, Alt+Up or Alt+Down to move")).selected = Some(chosen);
            if r.clicked() {
                self.chosen = Some(here.clone());
                self.icons.set(&item.icon);
            }
            // The item dragged stays where it was, dimmed, its icon and name following the pointer
            if dragged || in_dragged {
                let dim = ui.theme().panel_bg.alpha(0.6);
                ui.paint_rect(r.rect, dim, 0.0);
            }
            if ui.drag_source(&r, Dragged(here.clone())) {
                ghost_ui(ui, &item.icon, name);
            }
            // Over an item: a dashed line where the one dragged would land, before it (its top half) or after it (a
            // folder: first in it)
            if places
                && ui.drag_hovering::<Dragged>(r.rect)
                && let Some(p) = ui.pointer()
            {
                let before = p.y < r.rect.center().y;
                let (place, y, x) = match (before, folder) {
                    (true, _) => (Place { parent: at.to_vec(), index }, r.rect.min.y, indent),
                    (false, true) => (Place { parent: here.clone(), index: 0 }, r.rect.max.y, indent + 16.0),
                    (false, false) => (Place { parent: at.to_vec(), index: index + 1 }, r.rect.max.y, indent),
                };
                let theme = ui.theme().clone();
                let color = theme.named_color("info").unwrap_or(theme.accent);
                let line = Rect::from_min_max(vec2(r.rect.min.x + 8.0 + x, y - 1.0), vec2(r.rect.max.x - 4.0, y + 1.0));
                ui.paint_dashed_stroke(line, color, 0.0, 1.0);
                if let Some(Dragged(from)) = ui.drop_target_unmarked::<Dragged>(r.rect) {
                    self.drop(&from, &place);
                }
            }
            if chosen && r.has_focus {
                let alt = fabric_ui::Modifiers { alt: true, ..fabric_ui::Modifiers::NONE };
                for (key, up) in [(fabric_ui::Key::Up, true), (fabric_ui::Key::Down, false)] {
                    if ui.shortcut(alt, key)
                        && let Some(now) = shift(&mut self.nav, &here, up)
                    {
                        self.chosen = Some(now);
                    }
                }
            }
            if folder {
                let inner = indent + 16.0;
                if places {
                    ui.push_id((&here, "start"), |ui| self.zone_ui(ui, &format!("{name} Start"), inner, Place { parent: here.clone(), index: 0 }));
                }
                self.items_ui(ui, &item.children, &here, in_dragged || dragged);
                if places {
                    let end = Place { parent: here.clone(), index: item.children.len() };
                    ui.push_id((&here, "end"), |ui| self.zone_ui(ui, &format!("{name} End"), inner, end));
                    ui.push_id((&here, "after"), |ui| self.zone_ui(ui, &format!("After {name}"), indent, Place { parent: at.to_vec(), index: index + 1 }));
                }
            }
        }
    }

    /// A place to drop the item dragged (`label`, centred in a dashed box), putting it at `place`.
    fn zone_ui(&mut self, ui: &mut Ui, label: &str, indent: f32, place: Place) {
        let width = ui.available_width();
        let rect = ui.allocate(vec2(width, ZONE_H));
        let id = ui.next_id();
        let r = ui.interact(rect, id, Sense::HOVER);
        ui.access(&r, Role::Group, label);
        let theme = ui.theme().clone();
        let zone = Rect::from_min_max(vec2(rect.min.x + 8.0 + indent, rect.min.y + 2.0), vec2(rect.max.x - 4.0, rect.max.y - 2.0));
        ui.paint_dashed_stroke(zone, theme.weak_text, theme.radius, 1.0);
        // (Ended with "…" where it's wider than the box, its whole text the tooltip)
        let (galley, cut) = ui.layout_text_fitted(label, theme.text_size * 0.9, (zone.width() - 12.0).max(0.0));
        ui.paint_galley(zone.center() - galley.size * 0.5, &galley, theme.weak_text);
        if cut {
            ui.tooltip(&r, label);
        }
        if let Some(Dragged(from)) = ui.drop_target::<Dragged>(zone) {
            self.drop(&from, &place);
        }
    }

    /// Moves the item dragged from `from` to `place`.
    fn drop(&mut self, from: &[usize], place: &Place) {
        if move_to(&mut self.nav, from, place).is_some() {
            self.chosen = None;
        }
    }

    /// Delete Page?, asked before a page leaves the navigation: only its link, or the page too (its file to the system's
    /// trash when the navigation is saved).
    fn delete_ui(&mut self, ui: &mut Ui) {
        let Some(at) = self.ask_delete.clone() else { return };
        let Some(item) = get(&self.nav, &at).cloned() else {
            self.ask_delete = None;
            return;
        };
        let name = if item.name.is_empty() { String::from("this page") } else { item.name.clone() };
        let mut open = true;
        let (mut cancel, mut link_only, mut page) = (false, false, false);
        ui.dialog(&mut open, "Delete Page?", |ui| {
            ui.wrapped_label(&format!("Remove {name} from the navigation only, or delete the page too? A page deleted has its file moved to the system's trash when you save the navigation."));
            let (c, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[crate::widgets::Action::new("Remove Link Only", "secondary"), crate::widgets::Action::new("Delete Page", "danger")]);
            cancel = c;
            link_only = pressed[0].clicked();
            page = pressed[1].clicked();
        });
        if cancel || !open {
            self.ask_delete = None;
        } else if link_only || page {
            self.ask_delete = None;
            if page && let Some(url) = &item.url {
                self.trash.push(url.clone());
            }
            remove(&mut self.nav, &at);
            self.chosen = None;
        }
    }

    /// The item chosen: what it is, Delete, its name and icon, and the icon search.
    fn detail_ui(&mut self, ui: &mut Ui) {
        let Some(at) = self.chosen.clone() else {
            ui.weak("Choose a link or folder to change it.");
            return;
        };
        let Some(item) = get(&self.nav, &at).cloned() else {
            self.chosen = None;
            return;
        };
        ui.horizontal(|ui| {
            ui.label(&match &item.url {
                Some(url) => format!("Page {url}"),
                None => String::from("Folder"),
            });
            let w = crate::widgets::buttons_width(ui, &["Delete"]);
            ui.add_space((ui.available_width() - w).max(0.0));
            let r = crate::widgets::button(ui, "Delete", "danger");
            ui.tooltip(&r, "Delete current nav item");
            if r.clicked() {
                // A page asks whether its file goes too; a folder goes with what's in it
                if item.url.is_some() {
                    self.ask_delete = Some(at.clone());
                } else {
                    remove(&mut self.nav, &at);
                    self.chosen = None;
                }
            }
        });
        if self.chosen.is_none() {
            return;
        }
        let mut name = item.name.clone();
        if ui.text_edit(&mut name, "Name").changed()
            && let Some(item) = get_mut(&mut self.nav, &at)
        {
            item.name = name;
        }
        ui.add_enabled(false, |ui| {
            let mut icon = item.icon.clone();
            ui.text_edit(&mut icon, "Icon")
        });
        ui.scroll_area("nav-icon-search", f32::INFINITY, |ui| self.icons.ui(ui));
        if let Some(icon) = self.icons.piped()
            && icon != item.icon
            && let Some(item) = get_mut(&mut self.nav, &at)
        {
            item.icon = icon;
        }
    }
}

/// What follows the pointer while an item is dragged: its icon and name (ended with "…" past 240 points).
fn ghost_ui(ui: &mut Ui, icon: &str, name: &str) {
    let (icon, name) = (icon.to_string(), name.to_string());
    ui.drag_ghost(move |ui| {
        let theme = ui.theme().clone();
        let (galley, _) = ui.layout_text_fitted(&name, theme.text_size, 240.0);
        let side = 20.0;
        let h = galley.size.y.max(side);
        let rect = ui.allocate(vec2(side + 6.0 + galley.size.x, h));
        if !icon.is_empty() {
            crate::icons::paint(ui, &icon, Rect::from_min_size(vec2(rect.min.x, rect.center().y - side / 2.0), vec2(side, side)), theme.text);
        }
        ui.paint_galley(vec2(rect.min.x + side + 6.0, rect.center().y - galley.size.y / 2.0), &galley, theme.text);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(name: &str, url: Option<&str>, children: Vec<NavLink>) -> NavLink {
        NavLink { name: name.into(), icon: String::from("star"), url: url.map(String::from), children }
    }

    fn names(nav: &[NavLink]) -> String {
        nav.iter()
            .map(|l| if l.url.is_some() { l.name.clone() } else { format!("{}[{}]", l.name, names(&l.children)) })
            .collect::<Vec<_>>()
            .join(",")
    }

    #[test]
    fn items_move_up_and_down_and_into_and_out_of_folders() {
        let mut nav = vec![link("A", Some("/a"), vec![]), link("F", None, vec![link("C", Some("/c"), vec![])]), link("B", Some("/b"), vec![])];
        assert_eq!(shift(&mut nav, &[2], true), Some(vec![1]));
        assert_eq!(names(&nav), "A,B,F[C]");
        assert_eq!(shift(&mut nav, &[0], true), None);
        // A into the folder (after it in the list), then C out to the top
        assert!(move_to(&mut nav, &[0], &Place { parent: vec![2], index: usize::MAX }).is_some());
        assert_eq!(names(&nav), "B,F[C,A]");
        assert!(move_to(&mut nav, &[1, 0], &Place { parent: vec![], index: usize::MAX }).is_some());
        assert_eq!(names(&nav), "B,F[A],C");
        // Not into itself, nor into a page
        assert!(move_to(&mut nav, &[1], &Place { parent: vec![1], index: 0 }).is_none());
        assert!(move_to(&mut nav, &[0], &Place { parent: vec![2], index: 0 }).is_none());
        remove(&mut nav, &[1, 0]);
        assert_eq!(names(&nav), "B,F[],C");
        assert_eq!(get(&nav, &[2]).map(|l| l.name.as_str()), Some("C"));
    }

    #[test]
    fn items_move_to_a_place_before_after_and_inside_folders() {
        let mut nav = vec![link("A", Some("/a"), vec![]), link("F", None, vec![link("C", Some("/c"), vec![])]), link("B", Some("/b"), vec![])];
        let place = |parent: &[usize], index| Place { parent: parent.to_vec(), index };
        // A first in the folder after it
        assert_eq!(move_to(&mut nav, &[0], &place(&[1], 0)), Some(vec![0, 0]));
        assert_eq!(names(&nav), "F[A,C],B");
        // B before the folder, then after it again (later in the same list)
        assert_eq!(move_to(&mut nav, &[1], &place(&[], 0)), Some(vec![0]));
        assert_eq!(names(&nav), "B,F[A,C]");
        assert_eq!(move_to(&mut nav, &[0], &place(&[], 2)), Some(vec![1]));
        assert_eq!(names(&nav), "F[A,C],B");
        // C out of the folder, between it and B; the folder not into itself
        assert_eq!(move_to(&mut nav, &[0, 1], &place(&[], 1)), Some(vec![1]));
        assert_eq!(names(&nav), "F[A],C,B");
        assert_eq!(move_to(&mut nav, &[0], &place(&[0], 0)), None);
        assert_eq!(move_to(&mut nav, &[1], &place(&[2], 0)), None, "not into a page");
    }

    async fn project() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::NativeHost::default());
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let args = taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
        (app, dir)
    }

    /// Cancel at the left edge of the navigation's column and Save at its right.
    #[tokio::test(flavor = "multi_thread")]
    async fn cancel_is_at_the_columns_left_and_save_at_its_right() {
        use fabric_ui::Harness;
        let (app, _dir) = project().await;
        let mut manager = NavManager::new(app, Arc::new(|| {}));
        let column = std::rc::Rc::new(std::cell::Cell::new(Rect::default()));
        let seen = column.clone();
        let mut h = Harness::new(move |ui| {
            let (at, w) = (ui.cursor(), ui.available_width());
            manager.ui(ui);
            // (As the manager splits its area: the navigation's column 300 wide, or 40% when narrower)
            seen.set(Rect::from_min_size(at, vec2(300.0_f32.min(w * 0.4), 1.0)));
        });
        h.set_size(vec2(900.0, 800.0)).step();
        h.step();
        let column = column.get();
        let (cancel, save) = (h.get(Role::Button, "Cancel").rect, h.get(Role::Button, "Save").rect);
        assert!((cancel.min.x - column.min.x).abs() < 0.5, "Cancel at the left: {cancel:?} in {column:?}");
        assert!((save.max.x - column.max.x).abs() < 0.5, "Save at the right: {save:?} in {column:?}");
    }

    /// While an item is dragged, each folder shows places to drop it before, at its start and end, and after it, and
    /// each item a line before or after it; the drop goes where they show, and Save keeps it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dragged_item_lands_where_the_folder_places_and_the_line_show() {
        use fabric_ui::Harness;
        use std::cell::RefCell;
        use std::rc::Rc;
        let (app, _dir) = project().await;
        let manager = Rc::new(RefCell::new(NavManager::new(app.clone(), Arc::new(|| {}))));
        let drawn = manager.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(900.0, 1000.0)).step();
        manager.borrow_mut().nav = vec![link("A", Some("/a"), vec![]), link("F", None, vec![link("C", Some("/c"), vec![])]), link("B", Some("/b"), vec![])];
        h.step();
        let row = |h: &Harness, name: &str| h.get(Role::ToggleButton, &format!("{name}, Alt+Up or Alt+Down to move")).rect;
        let zone = |h: &Harness, label: &str| h.get(Role::Group, label).rect.center();
        assert!(h.query(Role::Group, "F Start").is_none(), "no places to drop until something is dragged");
        // A onto the folder's start
        let a = row(&h, "A").center();
        h.drag_hold(a, a + vec2(0.0, 10.0));
        assert!(h.query(Role::Group, "Before F").is_some() && h.query(Role::Group, "F End").is_some());
        h.release_at(zone(&h, "F Start"));
        assert_eq!(names(&manager.borrow().nav), "F[A,C],B");
        assert!(h.query(Role::Group, "After F").is_none(), "gone once dropped");
        // B before the folder, then C after it
        let b = row(&h, "B").center();
        h.drag_hold(b, b - vec2(0.0, 10.0));
        h.release_at(zone(&h, "Before F"));
        assert_eq!(names(&manager.borrow().nav), "B,F[A,C]");
        let c = row(&h, "C").center();
        h.drag_hold(c, c + vec2(0.0, 10.0));
        h.release_at(zone(&h, "After F"));
        assert_eq!(names(&manager.borrow().nav), "B,F[A],C");
        // A onto the bottom half of B: the line after it
        let a = row(&h, "A").center();
        h.drag_hold(a, a + vec2(0.0, 10.0));
        let b = row(&h, "B");
        h.release_at(vec2(b.center().x, b.max.y - 4.0));
        assert_eq!(names(&manager.borrow().nav), "B,A,F[],C");
        h.click(Role::Button, "Save").step();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while taskproxy::shell_view::open_project(&app).map(|o| names(&o.navigation)).as_deref() != Some("B,A,F[],C") {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("saved where it was dropped");
    }

    /// A page's Delete asks whether its file goes too: Remove Link Only keeps it, Delete Page sends it to the trash
    /// when the navigation is saved (Cancel forgets that); Ctrl+S saves.
    #[tokio::test(flavor = "multi_thread")]
    async fn deleting_a_page_asks_whether_its_file_goes_too_and_ctrl_s_saves() {
        use fabric_ui::Harness;
        use std::cell::RefCell;
        use std::rc::Rc;
        taskproxy::shell_view::testing::use_throwaway_key();
        let (app, _dir) = project().await;
        let manager = Rc::new(RefCell::new(NavManager::new(app.clone(), Arc::new(|| {}))));
        let drawn = manager.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(900.0, 800.0)).step();
        manager.borrow_mut().nav = vec![link("A", Some("/a"), vec![]), link("B", Some("/b"), vec![]), link("C", Some("/c"), vec![])];
        h.step();
        let delete = |h: &mut Harness, name: &str| {
            h.click(Role::ToggleButton, &format!("{name}, Alt+Up or Alt+Down to move")).step();
            h.click(Role::Button, "Delete").step();
            h.step();
            h.step();
        };
        delete(&mut h, "A");
        h.get(Role::Dialog, "Delete Page?");
        h.click(Role::Button, "Remove Link Only").step();
        h.step();
        h.step();
        assert_eq!(names(&manager.borrow().nav), "B,C");
        assert!(manager.borrow().trash.is_empty(), "its file stays");
        delete(&mut h, "B");
        h.click(Role::Button, "Delete Page").step();
        assert_eq!(manager.borrow().trash, vec![String::from("/b")]);
        h.step();
        h.step();
        assert!(h.query(Role::Dialog, "Delete Page?").is_none());
        // Cancel puts the navigation back, and forgets the file
        h.click(Role::Button, "Cancel").step();
        assert!(manager.borrow().trash.is_empty());
        manager.borrow_mut().nav = vec![link("C", Some("/c"), vec![])];
        h.step();
        h.shortcut(fabric_ui::Modifiers::COMMAND, fabric_ui::Key::S);
        assert!(!manager.borrow().changed(), "saved");
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while taskproxy::shell_view::open_project(&app).map(|o| o.navigation.len()) != Some(1) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("saved");
    }
}
