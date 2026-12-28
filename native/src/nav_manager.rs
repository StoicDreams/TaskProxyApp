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
    /// A save's answer, taken by the next frame.
    done: Arc<Mutex<Option<SaveDone>>>,
    /// A save is going: another waits for its answer, or the second's would take the first's place before it's read
    /// (and the pages a failed first kept for the trash with it).
    saving: bool,
    /// Where the item being dragged was, while one is.
    dragging: Option<At>,
    /// A page whose Delete was pressed: whether to delete its file too is asked first.
    ask_delete: Option<At>,
    /// Pages deleted (their routes), whose files go to the system's trash when the navigation is saved.
    pub trash: Vec<String>,
    /// The item last shown, so a new choice brings its pane forward when only one fits.
    shown: Option<At>,
}

/// A save's answer: the project it was made in, the navigation it saved (None: it wasn't saved), and the pages whose
/// files it didn't send to the trash, kept for the next save.
struct SaveDone {
    project: String,
    saved: Option<Vec<NavLink>>,
    trash: Vec<String>,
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
            done: Arc::default(),
            saving: false,
            dragging: None,
            ask_delete: None,
            trash: Vec::new(),
            shown: None,
        }
    }

    /// Reads the open project's navigation again (Cancel), unless it's the one shown.
    /// Says `note` in its alert, as an action's answer does (for tests).
    #[cfg(test)]
    pub fn say(&mut self, note: (String, &'static str)) {
        if let Ok(mut said) = self.note.lock() {
            *said = Some(note);
        }
    }

    /// What its alert says (for tests).
    #[cfg(test)]
    pub fn said(&self) -> Option<(String, &'static str)> {
        self.note.lock().ok().and_then(|n| n.clone())
    }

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
        // (Its alert was the project before's: alerts stay with the project they're for)
        if let Ok(mut note) = self.note.lock() {
            *note = None;
        }
    }

    /// Takes a save's answer: what it saved is the navigation as saved, and a failed one's pages are kept for the
    /// trash; one for a project left since changes nothing here.
    fn take_done(&mut self) {
        let Some(done) = self.done.lock().ok().and_then(|mut d| d.take()) else { return };
        self.saving = false;
        if self.project.as_deref() != Some(done.project.as_str()) {
            return;
        }
        match done.saved {
            Some(saved) => self.saved = saved,
            None => {
                for url in done.trash {
                    if !self.trash.contains(&url) {
                        self.trash.push(url);
                    }
                }
            }
        }
    }

    pub fn changed(&self) -> bool {
        self.nav != self.saved
    }

    fn save(&mut self) {
        if self.saving {
            return;
        }
        self.saving = true;
        let (app, wake, note, done, nav) = (self.app.clone(), self.wake.clone(), self.note.clone(), self.done.clone(), self.nav.clone());
        // (Saved in the project it was made in, and only while that's the one open)
        let project = self.project.clone().unwrap_or_default();
        // (A page deleted, then put back before saving, keeps its file)
        let trash: Vec<String> = std::mem::take(&mut self.trash).into_iter().filter(|url| crate::page_manage::find_url(&nav, url).is_none()).collect();
        // (What's saved is kept as saved only once the save says so: one that fails leaves the changes to save again. In
        // turn as it's asked: taken from the task, a change sent after it could land before it)
        let saving = crate::page_manage::save_navigation_in(&app, &project, crate::page_manage::Navigation::Links(nav.clone()));
        taskproxy::app::spawn(async move {
            let mut result = saving.await;
            let saved = result.is_ok().then_some(nav);
            // The pages deleted: their files to the system's trash, once the navigation no longer names them (kept for
            // the next save when this one failed)
            let left = if saved.is_none() {
                trash
            } else {
                for url in trash {
                    // (Only a page's own file: a link's route isn't always a page's)
                    let Some(file) = crate::page_manage::page_file_of(&url) else { continue };
                    let args = |v: serde_json::Value| taskproxy::commands::Args::new(v);
                    let Ok(read) = args(serde_json::json!({ "filePath": file })) else { continue };
                    if taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_project_file", read).await.is_err() {
                        continue;
                    }
                    let Ok(delete) = args(serde_json::json!({ "path": file, "project": project })) else { continue };
                    if let Err(err) = taskproxy::commands::from_window(&app, crate::host::WINDOW, "explorer_delete", delete).await {
                        result = Err(err);
                    }
                }
                Vec::new()
            };
            if let Ok(mut d) = done.lock() {
                *d = Some(SaveDone { project, saved, trash: left });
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
        use crate::widgets::Action;
        // (The keymap's actions, as bound now, for drawing on its own too)
        crate::keys::apply(ui, &self.app);
        self.load(false);
        self.take_done();
        let open = self.project.is_some();
        let changed = open && self.changed();
        // The title, then Revert, Add Folder, Add Page and Save (the primary action, last) at its right
        let actions = [
            Action::icon("Revert", "undo", "warning").enabled(changed),
            Action::icon("Add Folder", "folder-plus", "secondary").enabled(open),
            Action::icon("Add Page", "plus", "secondary").enabled(open),
            Action::new("Save", "success").enabled(changed && !self.saving),
        ];
        let pressed = crate::layout::screen_header(ui, "Project Navigation", Some("The project's pages and folders, in the order the navigation shows them. Drag them, or move them with Alt+Up and Alt+Down."), &actions);
        if !open {
            crate::layout::empty_state(ui, "No project open", "Open a project to manage its navigation.", None);
            return;
        }
        ui.tooltip(&pressed[0], if changed { "Put the navigation back as it was saved" } else { "No navigation changes to revert" });
        ui.tooltip(&pressed[3], if changed { "Save all nav changes" } else { "No navigation changes to save" });
        if pressed[0].clicked() {
            self.load(true);
        }
        if pressed[1].clicked() {
            self.nav.push(NavLink { name: String::new(), icon: String::from("diamond"), url: None, children: Vec::new() });
            self.chosen = Some(vec![self.nav.len() - 1]);
        }
        if pressed[2].clicked() {
            self.nav.push(NavLink { name: String::new(), icon: String::from("star"), url: Some(format!("/{}", taskproxy::shell_view::new_page_id())), children: Vec::new() });
            self.chosen = Some(vec![self.nav.len() - 1]);
        }
        // Ctrl+S (Cmd+S on macOS) saves, as Save does
        if pressed[3].clicked() || (self.changed() && ui.action("save")) {
            self.save();
        }
        self.delete_ui(ui);
        if self.changed() {
            crate::widgets::alert(ui, "The navigation has changes not saved yet.", "warning", false);
        }
        if let Some((text, variant)) = self.note.lock().ok().and_then(|n| n.clone())
            && crate::widgets::alert(ui, &text, variant, true)
            && let Ok(mut n) = self.note.lock()
        {
            *n = None;
        }
        // The navigation at the left, the item chosen at the right
        let show = (self.chosen != self.shown).then(|| if self.chosen.is_some() { fabric_ui::widgets::SplitPane::Second } else { fabric_ui::widgets::SplitPane::First });
        self.shown = self.chosen.clone();
        let mut layout = crate::layout::ListDetail::new("Navigation and the item chosen", ("Navigation", "Item"));
        layout.min = (240.0, 300.0);
        layout.share = 0.36;
        // (Both panes change the manager, one after the other)
        let me = std::cell::RefCell::new(self);
        crate::layout::list_detail(
            ui,
            "nav-manager",
            layout,
            show,
            |l| {
                let this = &mut **me.borrow_mut();
                this.dragging = l.drag_payload::<Dragged>().map(|d| d.0.clone());
                let nav = this.nav.clone();
                if nav.is_empty() {
                    l.weak("No pages or folders yet. Add one with Add Page or Add Folder.");
                }
                let width = l.available_width();
                l.scroll_area("nav-preview", (l.available_height() - ZONE_H - 8.0).max(120.0), |ui| this.items_ui(ui, &nav, &[], false));
                // The bottom of the list takes an item dragged to the end of the navigation
                if this.dragging.is_some() {
                    this.zone_ui(l, "Navigation End", 0.0, Place { parent: Vec::new(), index: nav.len() });
                } else {
                    l.allocate(vec2(width, ZONE_H));
                }
            },
            |r| me.borrow_mut().detail_ui(r),
        );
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
                for (id, up) in [("list.moveUp", true), ("list.moveDown", false)] {
                    if ui.action(id)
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

    /// Delete Page? or Delete Folder?, asked before an item leaves the navigation: a page's link only, or the page too
    /// (its file to the system's trash when the navigation is saved); a folder with what's in it, the pages' files kept.
    fn delete_ui(&mut self, ui: &mut Ui) {
        use crate::widgets::Action;
        let Some(at) = self.ask_delete.clone() else { return };
        let Some(item) = get(&self.nav, &at).cloned() else {
            self.ask_delete = None;
            return;
        };
        let page = item.url.is_some();
        let name = match (item.name.is_empty(), page) {
            (false, _) => item.name.clone(),
            (true, true) => format!("the page {}", item.url.as_deref().unwrap_or_default()),
            (true, false) => String::from("the folder with no name"),
        };
        let mut open = true;
        let answer = if page {
            crate::layout::DialogForm::new("Delete Page?", &[Action::new("Remove Link Only", "primary")])
                .danger(Some(Action::icon("Delete Page", "trash", "danger")))
                .width(520.0)
                .show(ui, &mut open, |ui| {
                    ui.wrapped_label(&format!("Remove {name} from the navigation only, or delete the page too? A page deleted has its file moved to the system's trash when you save the navigation."));
                })
        } else {
            crate::layout::DialogForm::new("Delete Folder?", &[Action::new("Delete Folder", "danger")]).width(520.0).show(ui, &mut open, |ui| {
                ui.wrapped_label(&format!("Remove {name} and the {} links in it from the navigation? Their pages' files are kept.", count(&item.children)));
            })
        };
        if answer.cancelled {
            self.ask_delete = None;
        } else if answer.pressed == Some(0) || answer.danger {
            self.ask_delete = None;
            if answer.danger && let Some(url) = &item.url {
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
        let what = match &item.url {
            Some(url) => format!("Page {url}"),
            None => String::from("Folder"),
        };
        let title = if item.name.is_empty() { what.clone() } else { item.name.clone() };
        crate::layout::section_header(ui, &title, &[]);
        ui.weak(&what);
        let mut name = item.name.clone();
        if crate::widgets::text_field_above(ui, "Name", &mut name, "Name", false).changed()
            && let Some(item) = get_mut(&mut self.nav, &at)
        {
            item.name = name;
        }
        crate::layout::section(ui, "Icon", Some(&item.icon), |_| {});
        let room = (ui.available_height() - crate::layout::SECTION_GAP - crate::widgets::button_height(ui) - 8.0).max(160.0);
        ui.scroll_area("nav-icon-search", room, |ui| self.icons.ui(ui));
        if let Some(icon) = self.icons.piped()
            && icon != item.icon
            && let Some(item) = get_mut(&mut self.nav, &at)
        {
            item.icon = icon;
        }
        // Delete, last and small, asked first
        ui.add_space(crate::layout::SECTION_GAP);
        let r = crate::widgets::small(ui, |ui| crate::widgets::icon_button(ui, "trash", "Delete", "danger"));
        ui.tooltip(&r, if item.url.is_some() { "Delete this page from the navigation (asked first)" } else { "Delete this folder and what's in it from the navigation (asked first)" });
        if r.clicked() {
            self.ask_delete = Some(at.clone());
        }
    }
}

/// How many links and folders `list` holds, at every depth.
fn count(list: &[NavLink]) -> usize {
    list.iter().map(|l| 1 + count(&l.children)).sum()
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
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let args = taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
        (app, dir)
    }

    /// The header holds Revert, Add Folder, Add Page and Save, in that order at the right of the title, Revert and
    /// Save pressable only with changes, which a warning says are there.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_header_holds_the_actions_save_last_and_changes_are_said() {
        use fabric_ui::Harness;
        let (app, _dir) = project().await;
        let manager = std::rc::Rc::new(std::cell::RefCell::new(NavManager::new(app, Arc::new(|| {}))));
        let drawn = manager.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(900.0, 800.0)).step();
        h.step();
        let title = h.get(Role::Heading, "Project Navigation").rect;
        let order: Vec<Rect> = ["Revert", "Add Folder", "Add Page", "Save"].iter().map(|b| h.get(Role::Button, b).rect).collect();
        assert!(order[0].min.x > title.max.x && order.windows(2).all(|w| w[0].max.x <= w[1].min.x), "in order at the title's right: {order:?}");
        assert!(h.get(Role::Button, "Save").disabled && h.get(Role::Button, "Revert").disabled, "nothing to save");
        assert!(!h.tree().dump().contains("The navigation has changes not saved yet."));
        h.click(Role::Button, "Add Page").step();
        h.step();
        assert!(!h.get(Role::Button, "Save").disabled && !h.get(Role::Button, "Revert").disabled);
        h.get_label("The navigation has changes not saved yet.");
        h.click(Role::Button, "Revert").step();
        h.step();
        assert!(!manager.borrow().changed(), "put back");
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
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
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
        // Revert puts the navigation back, and forgets the file
        h.click(Role::Button, "Revert").step();
        assert!(manager.borrow().trash.is_empty());
        manager.borrow_mut().nav = vec![link("C", Some("/c"), vec![])];
        h.step();
        h.shortcut(fabric_ui::Modifiers::COMMAND, fabric_ui::Key::S);
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while manager.borrow().changed() {
                h.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("kept as saved once saved");
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while taskproxy::shell_view::open_project(&app).map(|o| o.navigation.len()) != Some(1) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("saved");
    }

    /// A Save while another was still going took the pages deleted since, and its answer took the first's place before
    /// it was read, so the pages a failed first save kept for the trash were lost: one save goes at a time.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_save_waits_for_the_first_and_keeps_its_pages_for_the_trash() {
        let (app, dir) = project().await;
        std::fs::create_dir_all(dir.path().join("repo/.taskproxy/Navigation.json")).unwrap();
        let mut manager = NavManager::new(app, Arc::new(|| {}));
        manager.load(false);
        manager.nav = vec![link("A", Some("/a"), vec![])];
        manager.trash = vec![String::from("/b")];
        manager.save();
        manager.trash.push(String::from("/c"));
        manager.save();
        assert_eq!(manager.trash, vec![String::from("/c")], "the second waits");
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while manager.saving {
                manager.take_done();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the first answered");
        assert_eq!(manager.trash, vec![String::from("/c"), String::from("/b")], "the failed save's page kept for the next");
    }

    /// A save that fails leaves the changes to save again and says why, and keeps the pages deleted for the next save
    /// (it took the navigation as saved before the save answered, so a failed one looked saved).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_save_keeps_the_changes_and_says_why() {
        use fabric_ui::Harness;
        let (app, dir) = project().await;
        // (Its file can't be written: a folder holds its place)
        std::fs::create_dir_all(dir.path().join("repo/.taskproxy/Navigation.json")).unwrap();
        let manager = std::rc::Rc::new(std::cell::RefCell::new(NavManager::new(app, Arc::new(|| {}))));
        let drawn = manager.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(900.0, 800.0)).step();
        manager.borrow_mut().nav = vec![link("A", Some("/a"), vec![])];
        manager.borrow_mut().trash = vec![String::from("/b")];
        h.step();
        h.click(Role::Button, "Save").step();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !manager.borrow().note.lock().unwrap().as_ref().is_some_and(|(_, variant)| *variant == "danger") {
                h.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the failure said");
        h.step();
        assert!(manager.borrow().changed(), "still to save");
        assert_eq!(manager.borrow().trash, vec![String::from("/b")]);
    }
}
