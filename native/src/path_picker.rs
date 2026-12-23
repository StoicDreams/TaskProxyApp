//! Choosing files and folders of a project (`PathPicker`): a button opening a dialog with the project's files as a tree
//! drawn as the Files page draws its own (the same rows, icons, git marks, dimmed ignored entries and keys), a field
//! finding files by name, and Choose (or Add) at its right. Files offered can be kept to some extensions or to a list
//! given, and then show as a tree of their own folders, all open. Never drawn in the page itself: a list there pushed
//! what's below it out of reach (2026-12-21, a chat's Send).

use crate::files::{TreeKeyRow, TreeStep, entry_icon, parent_of, tree_step};
use crate::pickers::{Ask, matches};
use crate::widgets::{Action, TreeRow};
use fabric_ui::{Direction, Rect, Ui, vec2};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// The most entries listed at once (the most `project_paths` gives).
const MOST: usize = 1_000;
/// The tree's height, where the window has room for it.
const TREE_HEIGHT: f32 = 440.0;

/// A file or folder chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picked {
    pub path: String,
    pub folder: bool,
}

/// An entry of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    path: String,
    name: String,
    folder: bool,
    ignored: bool,
}

/// The entries `project_paths` answered with.
fn entries_of(list: &Value) -> Vec<Entry> {
    let entry = |p: &Value| Some(Entry { path: p["path"].as_str()?.to_string(), name: p["name"].as_str()?.to_string(), folder: p["folder"] == true, ignored: p["ignored"] == true });
    list.as_array().into_iter().flatten().filter_map(entry).collect()
}

/// `files` as the folders under `base` holding them, each folder's entries folders first, then by name.
fn tree_of(files: &[String], base: &str) -> HashMap<String, Vec<Entry>> {
    let mut folders: HashMap<String, BTreeMap<(bool, String, String), Entry>> = HashMap::new();
    folders.entry(base.to_string()).or_default();
    for file in files {
        let (mut path, mut folder) = (file.clone(), false);
        while !path.is_empty() && path != base {
            let parent = parent_of(&path);
            let name = path.rsplit('/').next().unwrap_or_default().to_string();
            let key = (!folder, name.to_lowercase(), name.clone());
            // (Its folders are there already, once one of its files put them there)
            let known = folders.entry(parent.clone()).or_default().insert(key, Entry { path, name, folder, ignored: false }).is_some();
            if known {
                break;
            }
            (path, folder) = (parent, true);
        }
    }
    folders.into_iter().map(|(dir, entries)| (dir, entries.into_values().collect())).collect()
}

/// What came back for the dialog.
enum Incoming {
    Listed { serial: u64, dir: String, result: Result<Value, String> },
    Found { serial: u64, key: String, result: Result<Value, String> },
    Marks { serial: u64, marks: BTreeMap<String, char> },
}

/// The dialog while it's open.
struct Shown {
    /// Which opening it is: an answer to one before is dropped.
    serial: u64,
    /// The project listed.
    project: String,
    /// Each folder read, and those being read.
    listed: HashMap<String, Result<Vec<Entry>, String>>,
    asked: BTreeSet<String>,
    expanded: BTreeSet<String>,
    search: String,
    found: Ask,
    picked: Vec<Picked>,
    /// What's chosen already, shown chosen and scrolled to once its folder is read.
    reveal: Option<String>,
    marks: BTreeMap<String, char>,
    /// The rows drawn, and which has focus, for the keys.
    rows: Vec<TreeKeyRow>,
    entries: Vec<Entry>,
    focus: Option<usize>,
    /// A file double-clicked: chosen at once.
    accept: bool,
}

/// Chooses files and folders of the open project (or of `in_project`'s) in a dialog.
pub struct PathPicker {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    serial: u64,
    files: bool,
    folders: bool,
    many: bool,
    extensions: Vec<String>,
    /// The files offered, in place of the project's.
    given: Option<Vec<String>>,
    hide_ignored: bool,
    base: String,
    root: Option<String>,
    shown: Option<Shown>,
}

impl PathPicker {
    /// A picker of a file or a folder.
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> PathPicker {
        PathPicker { app, wake, inbox: Arc::default(), serial: 0, files: true, folders: true, many: false, extensions: Vec::new(), given: None, hide_ignored: true, base: String::new(), root: None, shown: None }
    }

    /// Only files ending with `extensions` can be chosen: they alone show, in their folders.
    pub fn files_with(mut self, extensions: &[&str]) -> PathPicker {
        self.extensions = extensions.iter().map(|e| e.to_string()).collect();
        self.files_only()
    }

    /// Only files can be chosen (folders still opened to find them).
    pub fn files_only(mut self) -> PathPicker {
        self.folders = false;
        self
    }

    /// Only folders can be chosen.
    pub fn folders_only(mut self) -> PathPicker {
        self.files = false;
        self
    }

    /// Several files can be chosen at once, each click choosing one or taking it back.
    pub fn many(mut self) -> PathPicker {
        self.many = true;
        self.files_only()
    }

    /// What git ignores shows from the start (logs usually are), rather than once Hide ignored is turned off.
    pub fn with_ignored(mut self) -> PathPicker {
        self.hide_ignored = false;
        self
    }

    /// Lists the saved project at `root` (a chat's), whichever project is open.
    pub fn in_project(mut self, root: &str) -> PathPicker {
        self.root = Some(root.to_string());
        self
    }

    /// Lists only what's in folder `dir` of the project ("" for all of it).
    pub fn set_base(&mut self, dir: &str) {
        self.base = dir.trim_matches('/').to_string();
    }

    /// Whether every file offered is known at once, rather than read folder by folder.
    fn flat(&self) -> bool {
        self.given.is_some() || !self.extensions.is_empty()
    }

    fn project(&self) -> String {
        self.root.clone().or_else(|| taskproxy::shell_view::open_project_path(&self.app)).unwrap_or_default()
    }

    /// Opens the dialog; for one file or folder, showing the one `chosen` already.
    pub fn open(&mut self, chosen: &[String]) {
        self.serial += 1;
        let mut shown = Shown {
            serial: self.serial,
            project: self.project(),
            listed: HashMap::new(),
            asked: BTreeSet::new(),
            expanded: BTreeSet::new(),
            search: String::new(),
            found: Ask::default(),
            picked: Vec::new(),
            reveal: None,
            marks: BTreeMap::new(),
            rows: Vec::new(),
            entries: Vec::new(),
            focus: None,
            accept: false,
        };
        // (A path outside the project, whole or from home, isn't in the tree)
        if !self.many && let Some(now) = chosen.first().map(|c| c.trim().trim_matches('/')).filter(|c| !c.is_empty() && !c.starts_with('~') && !c.contains(['*', ':'])) {
            let mut dir = parent_of(now);
            while !dir.is_empty() {
                shown.expanded.insert(dir.clone());
                dir = parent_of(&dir);
            }
            shown.reveal = Some(now.to_string());
        }
        if let Some(files) = &self.given {
            let tree = tree_of(files, &self.base);
            shown.expanded.extend(tree.keys().cloned());
            shown.listed = tree.into_iter().map(|(dir, entries)| (dir, Ok(entries))).collect();
        }
        // (Git's marks are the open project's)
        if taskproxy::shell_view::open_project_path(&self.app).is_some_and(|open| open.replace('\\', "/") == shown.project.replace('\\', "/")) {
            let (app, inbox, wake, serial) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), self.serial);
            taskproxy::app::spawn(async move {
                if let Some(marks) = crate::files::read_git_marks(&app).await
                    && let Ok(mut inbox) = inbox.lock()
                {
                    inbox.push(Incoming::Marks { serial, marks });
                }
                wake();
            });
        }
        self.shown = Some(shown);
    }

    fn ask(&self, query: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        crate::ui::spawn_command(app.turns(), false, async move {
            let result = match Args::new(json!({ "query": query })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "project_paths", args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    /// Takes what came back.
    fn receive(&self, shown: &mut Shown) {
        for incoming in self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default() {
            match incoming {
                Incoming::Listed { serial, dir, result } if serial == shown.serial => {
                    if self.flat() {
                        match result {
                            Ok(list) => {
                                let files: Vec<String> = entries_of(&list).into_iter().map(|e| e.path).collect();
                                let tree = tree_of(&files, &self.base);
                                shown.expanded.extend(tree.keys().cloned());
                                shown.listed = tree.into_iter().map(|(dir, entries)| (dir, Ok(entries))).collect();
                            }
                            Err(err) => {
                                shown.listed.insert(dir, Err(err));
                            }
                        }
                    } else {
                        shown.listed.insert(dir, result.map(|list| entries_of(&list)));
                    }
                }
                Incoming::Found { serial, key, result } if serial == shown.serial => shown.found.answer(key, result),
                Incoming::Marks { serial, marks } if serial == shown.serial => shown.marks = marks,
                _ => {}
            }
        }
    }

    /// Reads the folders open that haven't been, and what the words typed find.
    fn read(&self, shown: &mut Shown) {
        let serial = shown.serial;
        let mut wanted = vec![self.base.clone()];
        if !self.flat() {
            wanted.extend(shown.expanded.iter().cloned());
        }
        for dir in wanted {
            if shown.listed.contains_key(&dir) || !shown.asked.insert(dir.clone()) {
                continue;
            }
            // (Everything there: Hide ignored leaves out what git ignores as it's drawn)
            let flat = self.flat();
            let query = json!({ "dir": dir, "files": self.files, "folders": !flat, "extensions": self.extensions, "ignored": !flat || !self.hide_ignored, "limit": MOST, "root": self.root });
            self.ask(query, move |result| Incoming::Listed { serial, dir, result });
        }
        let search = shown.search.trim().to_string();
        if search.is_empty() || self.given.is_some() {
            return;
        }
        let key = format!("{}\n{search}", self.hide_ignored);
        if shown.found.start(&key) {
            let query = json!({ "dir": self.base, "search": search, "files": self.files, "folders": self.folders, "extensions": self.extensions, "ignored": !self.hide_ignored, "hidden": !self.flat(), "limit": MOST, "root": self.root });
            self.ask(query, move |result| Incoming::Found { serial, key, result });
        }
    }

    /// The button `label` opening the dialog of the same name, and the dialog; what was chosen this frame. `chosen`
    /// is what's chosen already.
    pub fn ui(&mut self, ui: &mut Ui, label: &str, chosen: &[String]) -> Vec<Picked> {
        self.ui_named(ui, label, label, chosen)
    }

    /// `ui`, the button named `name` to a screen reader and the dialog titled it, where two on one form read alike.
    pub fn ui_named(&mut self, ui: &mut Ui, label: &str, name: &str, chosen: &[String]) -> Vec<Picked> {
        // (Under an id of its own, so two pickers on one form are apart)
        ui.push_id(("picker", name), |ui| {
            let button = crate::widgets::icon_button(ui, if self.files { "file" } else { "folder-open" }, label, "secondary");
            if let Some(node) = ui.access_get(button.id) {
                node.label = name.to_string();
            }
            if button.clicked() {
                self.open(chosen);
            }
            self.dialog(ui, name, chosen)
        })
    }

    /// The dialog, titled `title`, while it's open; what was chosen this frame.
    pub fn dialog(&mut self, ui: &mut Ui, title: &str, chosen: &[String]) -> Vec<Picked> {
        // (Another project opened meanwhile: its files are listed instead)
        if self.shown.as_ref().is_some_and(|s| s.project != self.project()) {
            self.open(&[]);
        }
        let Some(mut shown) = self.shown.take() else { return Vec::new() };
        self.receive(&mut shown);
        self.read(&mut shown);
        let new = |shown: &Shown| shown.picked.iter().filter(|p| !chosen.contains(&p.path)).cloned().collect::<Vec<Picked>>();
        let picked = new(&shown);
        let hint = match (&shown.picked[..], picked.len()) {
            ([], _) => String::from(match (self.many, self.files, self.folders) {
                (true, ..) => "Click each file to choose it. Click it again to take it back.",
                (_, true, true) => "Click a file or folder to choose it.",
                (_, true, _) => "Click a file to choose it.",
                _ => "Click a folder to choose it.",
            }),
            (_, 0) => String::from("Chosen already."),
            ([one], _) => one.path.clone(),
            (_, n) => format!("{n} files chosen"),
        };
        let mut open = true;
        let answer = crate::layout::DialogForm::new(title, &[Action::icon(if self.many { "Add" } else { "Choose" }, if self.many { "plus" } else { "check" }, "success").enabled(!picked.is_empty())])
            .width(640.0)
            .hint(Some(&hint))
            .show(ui, &mut open, |ui| self.fields_ui(ui, &mut shown));
        let picked = new(&shown);
        if (answer.pressed == Some(0) || shown.accept) && !picked.is_empty() {
            return picked;
        }
        shown.accept = false;
        if !answer.cancelled {
            self.shown = Some(shown);
        }
        Vec::new()
    }

    /// The field finding files, Hide ignored beside it (as Files has them), and the tree.
    fn fields_ui(&mut self, ui: &mut Ui, shown: &mut Shown) {
        let row_h = ui.theme().row_height;
        let row = ui.allocate(vec2(ui.available_width(), row_h));
        let find = if self.files { "Find files by name" } else { "Find folders by name" };
        let check_w = if self.flat() { 0.0 } else { 130.0_f32.min(row.width() / 2.0) };
        let field = Rect::from_min_max(row.min, vec2(row.max.x - if check_w > 0.0 { check_w + 6.0 } else { 0.0 }, row.max.y));
        ui.child_ui(field, Direction::Vertical).text_edit(&mut shown.search, find);
        if check_w > 0.0 {
            let check = Rect::from_min_max(vec2(row.max.x - check_w, row.min.y), row.max);
            ui.child_ui(check, Direction::Vertical).checkbox(&mut self.hide_ignored, "Hide ignored");
        }
        // (As tall whatever it shows, so the dialog doesn't move under the pointer as folders open)
        let window = ui.ctx().window_rect().map_or(700.0, |r| r.height());
        let height = (window - 260.0 - row_h).clamp(120.0, TREE_HEIGHT);
        shown.rows.clear();
        shown.entries.clear();
        shown.focus = None;
        ui.scroll_area("picker-tree", height, |ui| {
            if shown.search.trim().is_empty() {
                let base = self.base.clone();
                self.folder_ui(ui, shown, &base, 0);
            } else {
                self.found_ui(ui, shown);
            }
        });
        self.keys(ui, shown);
    }

    /// Whether an entry can be chosen.
    fn choosable(&self, entry: &Entry) -> bool {
        if entry.folder { self.folders } else { self.files }
    }

    fn pick(&self, shown: &mut Shown, entry: &Entry) {
        if !self.choosable(entry) {
            return;
        }
        let picked = Picked { path: entry.path.clone(), folder: entry.folder };
        if !self.many {
            shown.picked = vec![picked];
        } else if let Some(at) = shown.picked.iter().position(|p| *p == picked) {
            shown.picked.remove(at);
        } else {
            shown.picked.push(picked);
        }
    }

    fn folder_ui(&self, ui: &mut Ui, shown: &mut Shown, dir: &str, depth: usize) {
        let entries = match shown.listed.get(dir) {
            None => {
                ui.weak("Reading…");
                return;
            }
            Some(Err(err)) => {
                ui.wrapped_label(&err.clone());
                return;
            }
            Some(Ok(entries)) => entries.clone(),
        };
        if depth == 0 && entries.is_empty() {
            ui.weak(match (self.flat(), self.files) {
                (true, _) => "The project has no files to choose here.",
                (_, true) => "This folder has no files.",
                _ => "This folder has no folders in it.",
            });
        }
        for entry in entries.iter().filter(|e| !(e.ignored && self.hide_ignored)) {
            if shown.reveal.as_deref() == Some(entry.path.as_str()) && shown.picked.is_empty() {
                self.pick(shown, entry);
            }
            self.row_ui(ui, shown, entry, depth, false);
            if entry.folder && shown.expanded.contains(&entry.path) {
                self.folder_ui(ui, shown, &entry.path, depth + 1);
            }
        }
        if entries.len() >= MOST {
            ui.weak(&format!("Only the first {MOST} show: find others by name."));
        }
    }

    fn found_ui(&self, ui: &mut Ui, shown: &mut Shown) {
        let found = match &self.given {
            Some(files) => files.iter().filter(|f| matches(f, &shown.search)).take(MOST).map(|f| Entry { path: f.clone(), name: f.rsplit('/').next().unwrap_or(f).to_string(), folder: false, ignored: false }).collect(),
            None => match shown.found.last() {
                None => {
                    ui.weak("Reading…");
                    return;
                }
                Some(Err(err)) => {
                    ui.wrapped_label(&err.clone());
                    return;
                }
                Some(Ok(list)) => entries_of(list),
            },
        };
        if found.is_empty() {
            ui.weak(if self.files { "No files match." } else { "No folders match." });
        }
        for entry in &found {
            self.row_ui(ui, shown, entry, 0, true);
        }
    }

    /// An entry's row; one found by name shows the folder it's in, and isn't opened there.
    fn row_ui(&self, ui: &mut Ui, shown: &mut Shown, entry: &Entry, depth: usize, found: bool) {
        let open = entry.folder && !found && shown.expanded.contains(&entry.path);
        let folder = parent_of(&entry.path);
        let row = TreeRow {
            depth,
            icon: entry_icon(entry.folder, open),
            name: &entry.name,
            folder: found.then_some(folder.as_str()),
            chosen: shown.picked.iter().any(|p| p.path == entry.path),
            ignored: entry.ignored,
            expanded: (entry.folder && !found).then_some(open),
            mark: shown.marks.get(&entry.path).copied(),
            unsaved: false,
        };
        let wanted = row.chosen || shown.reveal.as_deref() == Some(entry.path.as_str());
        let (id, drawn) = crate::widgets::tree_row_near(ui, ("entry", entry.path.as_str()), wanted, |ui| crate::widgets::tree_row(ui, &row));
        if drawn.as_ref().is_some_and(|r| r.has_focus) {
            shown.focus = Some(shown.rows.len());
        }
        shown.rows.push(TreeKeyRow { path: entry.path.clone(), id, dir: entry.folder && !found, open, depth });
        shown.entries.push(entry.clone());
        let Some(response) = drawn else { return };
        if shown.reveal.as_deref() == Some(entry.path.as_str()) {
            ui.scroll_to_rect(response.rect);
            shown.reveal = None;
        }
        if response.double_clicked && !entry.folder && !self.many {
            self.pick(shown, entry);
            shown.accept = true;
        } else if response.clicked() {
            self.pick(shown, entry);
            if entry.folder && !found {
                set_open(shown, &entry.path, !open);
            }
        }
    }

    /// The tree's keys, as Files' own. For one file or folder, the row gone to is chosen.
    fn keys(&self, ui: &mut Ui, shown: &mut Shown) {
        let Some(at) = shown.focus else { return };
        match tree_step(ui, &shown.rows, at) {
            Some(TreeStep::To(to)) => {
                ui.ctx().request_focus_visible(shown.rows[to].id);
                if !self.many {
                    let entry = shown.entries[to].clone();
                    self.pick(shown, &entry);
                }
            }
            Some(TreeStep::Open(open)) => {
                let path = shown.rows[at].path.clone();
                set_open(shown, &path, open);
            }
            None => {}
        }
    }
}

fn set_open(shown: &mut Shown, path: &str, open: bool) {
    if open {
        shown.expanded.insert(path.to_string());
    } else {
        shown.expanded.remove(path);
    }
}

/// The button `label` and its dialog, choosing one of `files` (paths of the project) with `picker` in place of `value`.
pub fn choose_given(ui: &mut Ui, picker: &mut PathPicker, label: &str, files: &[String], value: &str) -> Option<String> {
    let chosen = [value.to_string()];
    if crate::widgets::icon_button(ui, "file", label, "secondary").clicked() {
        // (Copied as the dialog opens alone, never each frame: the list can hold every file of the project)
        picker.given = Some(files.to_vec());
        picker.open(&chosen);
    }
    picker.dialog(ui, label, &chosen).pop().map(|p| p.path)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    fn until(h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool) {
        let started = Instant::now();
        while !done(h) {
            assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
            crate::ui::settle(h);
        }
        crate::ui::settle(h);
    }

    /// Opens the dialog of button `label`, clicks each of `rows` in turn, and Choose.
    pub(crate) fn choose(h: &mut Harness<'_>, label: &str, rows: &[&str]) {
        choose_with(h, label, rows, "Choose");
    }

    /// `choose`, ending with button `done`.
    pub(crate) fn choose_with(h: &mut Harness<'_>, label: &str, rows: &[&str], done: &str) {
        until(h, label, &|h| h.query(Role::Button, label).is_some());
        h.request(Role::Button, label, fabric_ui::AccessAction::ScrollIntoView);
        crate::ui::settle(h);
        h.click(Role::Button, label).step();
        for row in rows {
            until(h, row, &|h| h.query(Role::TreeItem, row).is_some());
            h.click(Role::TreeItem, row).step();
        }
        crate::ui::settle(h);
        h.click(Role::Button, done).step();
        crate::ui::settle(h);
        assert!(h.query(Role::Dialog, label).is_none(), "the dialog closes");
    }

    fn files_in(root: &std::path::Path, files: &[&str]) {
        for file in files {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), "x").unwrap();
        }
    }

    async fn open_project(app: &AppCtx, name: &str, root: &std::path::Path) {
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": name, "path": path } })).unwrap()).await.unwrap();
    }

    async fn app_at(dir: &std::path::Path, files: &[&str]) -> AppCtx {
        let root = dir.join("repo");
        files_in(&root, files);
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.join("data")), crate::host::TestHost::default());
        open_project(&app, "Repo", &root).await;
        app
    }

    type Kept = Rc<RefCell<Vec<Picked>>>;

    /// `picker`'s button, named Pick, and what it has chosen.
    fn harness(mut picker: PathPicker, chosen: &[&str]) -> (Kept, Harness<'static>) {
        let kept = Kept::default();
        let into = kept.clone();
        let chosen: Vec<String> = chosen.iter().map(|c| c.to_string()).collect();
        let mut h = Harness::new(move |ui| into.borrow_mut().extend(picker.ui(ui, "Pick", &chosen)));
        h.set_size(vec2(900.0, 900.0)).step();
        (kept, h)
    }

    fn file(path: &str) -> Picked {
        Picked { path: path.to_string(), folder: false }
    }

    fn rows(h: &Harness<'_>) -> Vec<String> {
        h.all(Role::TreeItem).into_iter().map(|n| n.label).collect()
    }

    #[test]
    fn files_given_are_a_tree_of_their_folders_first_then_files() {
        let files = [String::from("b.ps1"), String::from("tools/x/Z.ps1"), String::from("tools/a.ps1"), String::from("Apps/c.ps1")];
        let tree = tree_of(&files, "");
        let names = |dir: &str| tree[dir].iter().map(|e| (e.name.as_str(), e.folder)).collect::<Vec<_>>();
        assert_eq!(names(""), [("Apps", true), ("tools", true), ("b.ps1", false)]);
        assert_eq!(names("tools"), [("x", true), ("a.ps1", false)]);
        assert_eq!(tree_of(&files[1..3], "tools")["tools"].len(), 2, "under the folder it starts in");
        assert!(tree_of(&[], "")[""].is_empty());
    }

    /// Nothing is listed in the page itself. In the dialog folders open and close in place, a file or a folder is
    /// chosen, and a file is found by its name.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_or_folder_is_chosen_in_a_dialog_drawn_as_the_files_tree() {
        let dir = tempfile::tempdir().unwrap();
        let app = app_at(dir.path(), &["site/forms/contact.cfm", "site/forms/order.cfm", "scripts/Deploy.ps1"]).await;
        let (picked, mut h) = harness(PathPicker::new(app, Arc::new(|| {})), &[]);
        assert!(rows(&h).is_empty(), "only a button in the page");
        h.click(Role::Button, "Pick").step();
        until(&mut h, "the project's folders", &|h| h.query(Role::TreeItem, "site").is_some());
        h.click(Role::TreeItem, "site").step();
        until(&mut h, "site's folders", &|h| h.query(Role::TreeItem, "forms").is_some());
        h.click(Role::TreeItem, "forms").step();
        until(&mut h, "its files", &|h| h.query(Role::TreeItem, "order.cfm").is_some());
        assert_eq!(rows(&h), ["scripts", "site", "forms", "contact.cfm", "order.cfm"], "in place, folders first");
        h.click(Role::Button, "Choose").step();
        assert_eq!(picked.borrow().last(), Some(&Picked { path: String::from("site/forms"), folder: true }));
        crate::ui::settle(&mut h);
        choose(&mut h, "Pick", &["site", "forms", "order.cfm"]);
        assert_eq!(picked.borrow().last(), Some(&file("site/forms/order.cfm")));
        // Found by name, with its folder; Cancel chooses nothing
        h.click(Role::Button, "Pick").step();
        h.focus(Role::TextInput, "Find files by name");
        h.type_text("deploy");
        until(&mut h, "found", &|h| rows(h) == ["Deploy.ps1"]);
        h.click(Role::TreeItem, "Deploy.ps1").step();
        h.click(Role::Button, "Cancel").step();
        crate::ui::settle(&mut h);
        assert!(h.query(Role::Dialog, "Pick").is_none());
        assert_eq!(picked.borrow().len(), 2);
    }

    /// Several files at once: a click chooses one, another takes it back; one chosen already isn't given again.
    #[tokio::test(flavor = "multi_thread")]
    async fn several_files_are_chosen_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let app = app_at(dir.path(), &["a.rs", "b.rs", "c.rs", "d.rs"]).await;
        let (picked, mut h) = harness(PathPicker::new(app, Arc::new(|| {})).many(), &["d.rs"]);
        choose_with(&mut h, "Pick", &["a.rs", "b.rs", "c.rs", "b.rs", "d.rs"], "Add");
        assert_eq!(*picked.borrow(), [file("a.rs"), file("c.rs")]);
    }

    /// Scripts alone show, in their folders, all open; the one chosen now is shown chosen.
    #[tokio::test(flavor = "multi_thread")]
    async fn files_of_an_extension_show_in_their_folders_with_the_one_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let app = app_at(dir.path(), &["scripts/Deploy.ps1", "scripts/notes.md", "tools/db/Reset.ps1", "README.md"]).await;
        let (_, mut h) = harness(PathPicker::new(app, Arc::new(|| {})).files_with(&[".ps1"]), &["tools/db/Reset.ps1"]);
        h.click(Role::Button, "Pick").step();
        until(&mut h, "the scripts", &|h| h.query(Role::TreeItem, "Reset.ps1").is_some());
        assert_eq!(rows(&h), ["scripts", "Deploy.ps1", "tools", "db", "Reset.ps1"]);
        assert_eq!(h.get(Role::TreeItem, "Reset.ps1").selected, Some(true));
        assert!(h.query(Role::Label, "Chosen already.").is_some(), "{}", h.tree().dump());
    }

    /// What git ignores shows once Hide ignored is off; hidden files git keeps always do, as in Files.
    #[tokio::test(flavor = "multi_thread")]
    async fn ignored_entries_show_once_hide_ignored_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let app = app_at(dir.path(), &[".env.example", "logs/app.log", "main.rs"]).await;
        std::fs::write(dir.path().join("repo/.gitignore"), "logs/\n").unwrap();
        let (_, mut h) = harness(PathPicker::new(app, Arc::new(|| {})), &[]);
        h.click(Role::Button, "Pick").step();
        until(&mut h, "the files", &|h| h.query(Role::TreeItem, "main.rs").is_some());
        assert!(h.query(Role::TreeItem, ".env.example").is_some() && h.query(Role::TreeItem, "logs").is_none(), "{:?}", rows(&h));
        h.click(Role::CheckBox, "Hide ignored").step();
        until(&mut h, "ignored too", &|h| h.query(Role::TreeItem, "logs").is_some());
    }

    /// The tree's keys go through it as Files' own do.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_keys_open_folders_and_choose_the_row_gone_to() {
        use fabric_ui::Key;
        let dir = tempfile::tempdir().unwrap();
        let app = app_at(dir.path(), &["src/main.rs", "README.md"]).await;
        let (picked, mut h) = harness(PathPicker::new(app, Arc::new(|| {})).files_only(), &[]);
        h.click(Role::Button, "Pick").step();
        until(&mut h, "the files", &|h| h.query(Role::TreeItem, "src").is_some());
        h.focus(Role::TreeItem, "src");
        h.press(Key::Right).step();
        until(&mut h, "src open", &|h| h.query(Role::TreeItem, "main.rs").is_some());
        h.press(Key::Down).step();
        h.step();
        h.click(Role::Button, "Choose").step();
        assert_eq!(*picked.borrow(), [file("src/main.rs")]);
    }

    /// A picker kept while another project opens (Git Across Repos' script picker lives as long as its screen) went
    /// on listing the project open before.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_picker_kept_while_another_project_opens_lists_that_ones_files() {
        let dir = tempfile::tempdir().unwrap();
        let app = app_at(dir.path(), &["First.ps1"]).await;
        let second = dir.path().join("second");
        files_in(&second, &["Second.ps1"]);
        let (_, mut h) = harness(PathPicker::new(app.clone(), Arc::new(|| {})).files_with(&[".ps1"]), &[]);
        h.click(Role::Button, "Pick").step();
        until(&mut h, "the first project's script", &|h| h.query(Role::TreeItem, "First.ps1").is_some());
        open_project(&app, "Second", &second).await;
        until(&mut h, "the second project's script", &|h| h.query(Role::TreeItem, "Second.ps1").is_some());
        assert!(h.query(Role::TreeItem, "First.ps1").is_none(), "the project open before's");
    }

    /// Two pickers on one form (a trigger's "Only when these files changed" and "When files change") are told apart,
    /// and each chooses for itself.
    #[tokio::test(flavor = "multi_thread")]
    async fn two_pickers_on_one_form_choose_apart() {
        let dir = tempfile::tempdir().unwrap();
        let app = app_at(dir.path(), &["package-lock.json"]).await;
        let picked = Rc::new(RefCell::new(Vec::<(usize, Picked)>::new()));
        let kept = picked.clone();
        let mut pickers = [PathPicker::new(app.clone(), Arc::new(|| {})), PathPicker::new(app, Arc::new(|| {}))];
        let mut h = Harness::new(move |ui| {
            for (i, (picker, name)) in pickers.iter_mut().zip(["Choose: first", "Choose: second"]).enumerate() {
                kept.borrow_mut().extend(picker.ui_named(ui, "Choose", name, &[]).into_iter().map(|p| (i, p)));
            }
        });
        h.set_size(vec2(900.0, 900.0)).step();
        choose(&mut h, "Choose: second", &["package-lock.json"]);
        assert_eq!(*picked.borrow(), [(1, file("package-lock.json"))]);
    }
}
