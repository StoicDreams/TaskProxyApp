//! Pickers any screen can use in place of a typed path or route (Erik's rule: offer choices, never ask for what the
//! app can list): `PathPicker` goes through the project's folders as a tree or searches them (`project_paths`),
//! choosing a file or a folder, filtered by kind and extension; `PagePicker` finds the project's pages by title and
//! nav folder; `chips` show what's chosen, each removable; `Ask` asks a question again only when what it's asked with
//! changes, one at a time.

use fabric_ui::{CursorIcon, Rect, Role, Sense, Ui, vec2};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// The most entries a picker lists at once.
pub const SHOWN: usize = 12;

/// One question asked again whenever what it's asked with changes: one at a time, the newest asked once the one in
/// flight is answered, the last answer shown meanwhile.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ask {
    asking: Option<String>,
    got: Option<(String, Result<Value, String>)>,
}

impl Ask {
    /// Whether `key` is to be asked now (marking it asked): nothing in flight, and not what was last answered.
    pub fn start(&mut self, key: &str) -> bool {
        let wanted = self.asking.is_none() && self.got.as_ref().is_none_or(|(k, _)| k != key);
        if wanted {
            self.asking = Some(key.to_string());
        }
        wanted
    }

    pub fn answer(&mut self, key: String, result: Result<Value, String>) {
        if self.asking.as_deref() == Some(key.as_str()) {
            self.asking = None;
        }
        self.got = Some((key, result));
    }

    /// The answer for `key`, once it came.
    pub fn of(&self, key: &str) -> Option<&Result<Value, String>> {
        self.got.as_ref().filter(|(k, _)| k == key).map(|(_, r)| r)
    }

    /// The last answer, whatever it was asked with (shown while a newer one is asked).
    pub fn last(&self) -> Option<&Result<Value, String>> {
        self.got.as_ref().map(|(_, r)| r)
    }
}

/// A chosen item as a pill: its icon, its text (ending with "…" and showing all of it as a tooltip when there's no
/// room) and a button removing it, named "Remove" and the text. Whether that was clicked.
pub fn chip(ui: &mut Ui, icon: &str, text: &str) -> bool {
    let t = ui.theme().clone();
    let size = (t.text_size * 0.9).round();
    let pad = (size * 0.5).round();
    let h = t.row_height.max(size + pad);
    let extra = pad + size + pad * 0.5 + pad + size + pad;
    let full = ui.layout_text(text, size, None);
    let most = ui.max_rect().width();
    let room = if most.is_finite() && most > extra { most - extra } else { full.size.x };
    let (galley, cut) = if full.size.x > room + 0.5 { ui.layout_text_fitted(text, size, room) } else { (full, false) };
    let rect = ui.allocate(vec2(extra + galley.size.x, h));
    ui.paint_rect(rect, t.text.alpha(0.08), h * 0.5);
    ui.paint_stroke(rect, t.text.alpha(0.25), h * 0.5, 1.0);
    let icon_at = Rect::from_min_size(vec2(rect.min.x + pad, rect.center().y - size * 0.5), vec2(size, size));
    crate::icons::paint(ui, icon, icon_at, t.text);
    let text_at = vec2(icon_at.max.x + pad * 0.5, rect.center().y - galley.size.y * 0.5);
    ui.paint_galley(text_at, &galley, t.text);
    let id = ui.next_id();
    let label = ui.interact(Rect::from_min_size(text_at, galley.size), id, Sense::HOVER);
    ui.access(&label, Role::Label, text);
    if cut {
        ui.tooltip(&label, text);
    }
    let x = Rect::from_min_size(vec2(rect.max.x - pad - size, rect.min.y), vec2(size + pad, h));
    let id = ui.next_id();
    let r = ui.interact(x, id, Sense::CLICK);
    if r.hovered {
        ui.paint_rect(Rect::from_min_max(x.min + vec2(2.0, 2.0), x.max - vec2(2.0, 2.0)), t.text.alpha(0.15), (h - 4.0) * 0.5);
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    crate::icons::paint(ui, "xmark", Rect::from_min_size(x.center() - vec2(size, size) * 0.4, vec2(size * 0.8, size * 0.8)), t.text);
    ui.access(&r, Role::Button, &format!("Remove {text}"));
    ui.tooltip(&r, "Remove");
    r.clicked()
}

/// Chips for `items` (each shown as `name` gives it), wrapping; the index of one whose remove button was clicked.
pub fn chips(ui: &mut Ui, id: &str, icon: &str, items: &[String], name: impl Fn(&str) -> String) -> Option<usize> {
    let mut removed = None;
    ui.horizontal_wrapped(|ui| {
        for (i, item) in items.iter().enumerate() {
            if ui.push_id((id, i), |ui| chip(ui, icon, &name(item))) {
                removed = Some(i);
            }
        }
    });
    removed
}

/// Answers come back to a picker on: what each was asked with, and the answer.
type Answers = Arc<Mutex<Vec<(String, Result<Value, String>)>>>;

/// A file or folder chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picked {
    pub path: String,
    pub folder: bool,
}

/// A picker of the open project's files and folders: the folder shown's entries (a folder's name goes into it, the
/// path above goes back up), or, once words are typed, every entry whose path holds them. Files offered can be kept
/// to some extensions (then listed from the whole project at once), and folders can be chosen too.
pub struct PathPicker {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Answers,
    ask: Ask,
    /// Files can be chosen.
    pub files: bool,
    /// Folders can be chosen.
    pub folders: bool,
    /// Only files ending with these (`.ps1`).
    pub extensions: Vec<String>,
    /// Ignored and hidden entries are offered too (logs usually are ignored).
    pub ignored: bool,
    /// The folder shown, from the project's ("" its own).
    pub dir: String,
    /// The words typed.
    pub search: String,
}

impl PathPicker {
    /// A picker of files and folders.
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> PathPicker {
        PathPicker { app, wake, inbox: Arc::default(), ask: Ask::default(), files: true, folders: true, extensions: Vec::new(), ignored: false, dir: String::new(), search: String::new() }
    }

    /// Only files ending with `extensions` can be chosen.
    pub fn files_with(mut self, extensions: &[&str]) -> PathPicker {
        self.folders = false;
        self.extensions = extensions.iter().map(|e| e.to_string()).collect();
        self
    }

    /// Only files can be chosen (folders still gone into to find them).
    pub fn files_only(mut self) -> PathPicker {
        self.folders = false;
        self
    }

    /// Only folders can be chosen.
    pub fn folders_only(mut self) -> PathPicker {
        self.files = false;
        self
    }

    /// What git ignores and hidden entries are offered too.
    pub fn with_ignored(mut self) -> PathPicker {
        self.ignored = true;
        self
    }

    /// Listed from the whole project at once rather than folder by folder.
    fn flat(&self) -> bool {
        !self.extensions.is_empty()
    }

    /// What a listing is asked with: the open project too, so a picker kept while another opens lists that one's.
    fn key(&self) -> String {
        let project = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        format!("{project}\n{}\n{}", self.dir, self.search.trim())
    }

    fn receive_and_ask(&mut self) {
        let got = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for (key, result) in got {
            self.ask.answer(key, result);
        }
        let key = self.key();
        if !self.ask.start(&key) {
            return;
        }
        // (Folders are offered while searching for one, or to go into; with extensions, only files)
        let query = json!({ "dir": self.dir, "search": self.search.trim(), "files": self.files, "folders": !self.flat(), "extensions": self.extensions, "ignored": self.ignored, "limit": 60 });
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        crate::ui::spawn_command(app.turns(), false, async move {
            let result = match Args::new(json!({ "query": query })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "project_paths", args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push((key, result));
            }
            wake();
        });
    }

    /// Goes to folder `dir` (from the project's), the words typed cleared.
    pub fn go(&mut self, dir: &str) {
        self.dir = dir.trim_matches('/').to_string();
        self.search.clear();
    }

    /// The picker, its search field named `label`; what was chosen this frame. Entries in `chosen` aren't offered.
    pub fn ui(&mut self, ui: &mut Ui, label: &str, chosen: &[String]) -> Option<Picked> {
        // (Under an id of its own, so two pickers on one form listing the same files keep their entries apart)
        ui.push_id(("picker", label), |ui| self.draw(ui, label, chosen))
    }

    fn draw(&mut self, ui: &mut Ui, label: &str, chosen: &[String]) -> Option<Picked> {
        self.receive_and_ask();
        let mut picked = None;
        let mut go_to: Option<String> = None;
        let hint = if self.flat() { "Type to narrow them" } else { "Type to search, or go through the folders below" };
        crate::widgets::text_field(ui, label, &mut self.search, hint, false);
        let searching = !self.search.trim().is_empty();
        if !self.flat() && !searching {
            // Where it is: the project's folder, then each folder down to the one shown
            ui.horizontal_wrapped(|ui| {
                if !self.dir.is_empty() && crate::widgets::icon_button(ui, "folder-open", "Project", "secondary").clicked() {
                    go_to = Some(String::new());
                }
                let segments: Vec<&str> = self.dir.split('/').filter(|s| !s.is_empty()).collect();
                for (i, seg) in segments.iter().enumerate() {
                    let path = segments[..=i].join("/");
                    if i + 1 == segments.len() {
                        crate::widgets::strong(ui, &format!("/ {seg}"));
                    } else if ui.push_id(("up", i), |ui| crate::widgets::icon_button(ui, "folder", seg, "secondary")).clicked() {
                        go_to = Some(path);
                    }
                }
                if self.folders && !self.dir.is_empty() && !chosen.contains(&self.dir) && crate::widgets::icon_button(ui, "check", &format!("Choose {}", self.dir), "success").clicked() {
                    picked = Some(Picked { path: self.dir.clone(), folder: true });
                }
            });
        }
        match self.ask.last() {
            None => {
                ui.small("Reading the project's files…");
            }
            Some(Err(err)) => {
                ui.small(&err.clone());
            }
            Some(Ok(list)) => {
                let listed: Vec<(String, String, bool)> = list.as_array().into_iter().flatten().filter_map(|p| Some((p["path"].as_str()?.to_string(), p["name"].as_str().unwrap_or_default().to_string(), p["folder"] == true))).collect();
                let any = !listed.is_empty();
                let entries: Vec<(String, String, bool)> = listed.into_iter().filter(|(path, _, _)| !chosen.contains(path)).collect();
                // (Every one chosen already isn't a project with none)
                if entries.is_empty() {
                    ui.small(if any { "Every one is chosen." } else if searching { "Nothing matches." } else if self.flat() { "The project has none." } else { "This folder is empty." });
                }
                for (path, name, folder) in entries.iter().take(SHOWN) {
                    let shown = if searching || self.flat() { path.as_str() } else { name.as_str() };
                    ui.push_id(("entry", path.as_str()), |ui| {
                        ui.horizontal(|ui| {
                            if *folder {
                                if crate::widgets::icon_button(ui, "folder", shown, "secondary").clicked() {
                                    go_to = Some(path.clone());
                                }
                                if self.folders && crate::widgets::icon_only_button(ui, "check", &format!("Choose {path}"), "success").clicked() {
                                    picked = Some(Picked { path: path.clone(), folder: true });
                                }
                            } else if self.files && crate::widgets::icon_button(ui, "file", shown, "secondary").clicked() {
                                picked = Some(Picked { path: path.clone(), folder: false });
                            }
                        });
                    });
                }
                if entries.len() > SHOWN {
                    ui.small(&format!("{} more: type to narrow them.", entries.len() - SHOWN));
                }
            }
        }
        if let Some(dir) = go_to {
            self.go(&dir);
        }
        // (What was searched for is found: the field's free for the next)
        if picked.is_some() && searching {
            self.search.clear();
        }
        picked
    }
}

/// A page of the project's: its title, its route, and the nav folders it's in ("Guides / Setup").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageChoice {
    pub title: String,
    pub route: String,
    pub folder: String,
}

impl PageChoice {
    /// How it's listed: its folder, then its title.
    pub fn label(&self) -> String {
        if self.folder.is_empty() { self.title.clone() } else { format!("{} / {}", self.folder, self.title) }
    }
}

/// The pages of a navigation (`navigation_value`'s), with the folders each is in.
pub fn pages_in(nav: &Value, folder: &str) -> Vec<PageChoice> {
    let mut out = Vec::new();
    for entry in nav.as_array().into_iter().flatten() {
        let name = entry["name"].as_str().unwrap_or_default();
        if let Some(url) = entry["url"].as_str().filter(|u| !u.is_empty()) {
            out.push(PageChoice { title: if name.is_empty() { url.to_string() } else { name.to_string() }, route: url.to_string(), folder: folder.to_string() });
        }
        let inner = if folder.is_empty() { name.to_string() } else { format!("{folder} / {name}") };
        out.extend(pages_in(&entry["children"], &inner));
    }
    out
}

/// The open project's pages.
pub fn project_pages(app: &AppCtx) -> Vec<PageChoice> {
    pages_in(&taskproxy::shell_view::navigation_value(app), "")
}

/// An id for something named `name`: the name lowercased with anything but ASCII letters and digits as `-` (none at
/// either end), `fallback` when that leaves nothing, and `-2`, `-3` and on added until `taken` says it's free.
pub fn unique_id(name: &str, fallback: &str, taken: impl Fn(&str) -> bool) -> String {
    let base: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let base = base.trim_matches('-');
    let base = if base.is_empty() { fallback } else { base };
    (1..).map(|n| if n == 1 { base.to_string() } else { format!("{base}-{n}") }).find(|id| !taken(id)).unwrap_or_else(|| base.to_string())
}

/// Where the item an Edit dialog opened on (`was`; None for a new one) is in `list` now: the one with its id (`id`
/// gives it), or, when it has none, the one still as it was. Never the place it had when the dialog opened: the list
/// may have changed meanwhile (a pull, another screen), and that place may hold another item now. None when it's gone.
pub fn edited_at<T: PartialEq>(list: &[T], was: Option<&T>, id: impl Fn(&T) -> &str) -> Option<usize> {
    let was = was?;
    let key = id(was);
    list.iter().position(|old| if key.is_empty() { old == was } else { id(old) == key })
}

/// `list` with `item` in place `at` (from `edited_at`), else added at the end.
pub fn put<T: Clone>(list: &[T], at: Option<usize>, item: T) -> Vec<T> {
    let mut next = list.to_vec();
    match at.filter(|at| *at < next.len()) {
        Some(at) => next[at] = item,
        None => next.push(item),
    }
    next
}

/// Whether every word of `search` is in `text`, ignoring case.
pub fn matches(text: &str, search: &str) -> bool {
    let text = text.to_lowercase();
    search.to_lowercase().split_whitespace().all(|w| text.contains(w))
}

/// A picker of the project's pages: a field finding them by title or nav folder, and the pages it finds.
#[derive(Clone, Debug, Default)]
pub struct PagePicker {
    pub search: String,
}

impl PagePicker {
    /// The picker over `pages`, its field named `label`; the route chosen this frame. Routes in `chosen` aren't offered.
    pub fn ui(&mut self, ui: &mut Ui, label: &str, pages: &[PageChoice], chosen: &[String]) -> Option<String> {
        if pages.is_empty() {
            ui.small("The project has no pages yet.");
            return None;
        }
        crate::widgets::text_field(ui, label, &mut self.search, "A title or nav folder", false);
        let shown: Vec<&PageChoice> = pages.iter().filter(|p| !chosen.contains(&p.route) && matches(&p.label(), &self.search)).collect();
        if shown.is_empty() {
            ui.small("No other pages match.");
        }
        let mut picked = None;
        for page in shown.iter().take(SHOWN) {
            if ui.push_id(("page", page.route.as_str()), |ui| crate::widgets::icon_button(ui, "book", &page.label(), "secondary")).clicked() {
                picked = Some(page.route.clone());
            }
        }
        if shown.len() > SHOWN {
            ui.small(&format!("{} more: type to narrow them.", shown.len() - SHOWN));
        }
        picked
    }
}

/// The ports offered for a service or a requirement, those development servers use most.
pub const PORTS: [u16; 10] = [3000, 3001, 4200, 5000, 5173, 5432, 6379, 8000, 8080, 9000];

/// How often something can repeat, in minutes, as offered.
pub const EVERY: [u32; 9] = [5, 10, 15, 30, 60, 120, 240, 480, 1440];

/// The times of day offered, every half hour.
pub fn times() -> Vec<String> {
    (0..48).map(|half| format!("{:02}:{:02}", half / 2, (half % 2) * 30)).collect()
}

/// An interval as people say it.
pub fn every_text(minutes: u32) -> String {
    match minutes {
        m if m % 1440 == 0 => format!("Every {} day{}", m / 1440, if m == 1440 { "" } else { "s" }),
        m if m % 60 == 0 => format!("Every {} hour{}", m / 60, if m == 60 { "" } else { "s" }),
        m => format!("Every {m} minutes"),
    }
}

/// Choices from `offered`, with "" shown as `none` first and a value kept that isn't among them: (values, labels).
pub fn choices(none: &str, offered: &[String], now: &str) -> (Vec<String>, Vec<String>) {
    let mut values = vec![String::new()];
    values.extend(offered.iter().cloned());
    if !now.is_empty() && !values.iter().any(|v| v == now) {
        values.push(now.to_string());
    }
    let labels = values.iter().map(|v| if v.is_empty() { none.to_string() } else { v.clone() }).collect();
    (values, labels)
}

/// A combo named `label` choosing `value` from `offered` ("" shown as `none`, first), a value set elsewhere kept as one
/// of them; whether it changed.
pub fn choose(ui: &mut Ui, label: &str, none: &str, offered: &[String], value: &mut String) -> bool {
    let (values, labels) = choices(none, offered, value);
    let mut at = values.iter().position(|v| v == value).unwrap_or(0);
    let shown: Vec<&str> = labels.iter().map(String::as_str).collect();
    if ui.combo(label, &mut at, &shown).changed() {
        *value = values[at].clone();
        return true;
    }
    false
}

/// The project's environments by name, as the Variables tool keeps them.
pub fn environments(app: &taskproxy::app::AppCtx) -> Vec<String> {
    let list = taskproxy::shell_view::project_value(app, "_environments").map(|(_, v)| v).unwrap_or(serde_json::Value::Null);
    let names: Vec<String> = list.as_array().into_iter().flatten().filter_map(|e| e["name"].as_str().map(String::from)).collect();
    if names.is_empty() { vec![String::from("dev")] } else { names }
}

/// The variables that can hold a password: the project's secret ones first, then the rest of the project's and the
/// global ones, by name.
pub fn password_variables(app: &taskproxy::app::AppCtx) -> Vec<String> {
    let name_of = |d: &String| d.split('|').next().unwrap_or_default().to_string();
    let project = taskproxy::shell_view::project_variables(app).map(|(_, v)| v).unwrap_or_default();
    let mut names: Vec<String> = project.iter().filter(|d| d.split('|').nth(1) == Some("secret")).map(name_of).collect();
    for d in project.iter().chain(taskproxy::shell_view::app_variables(app).iter()) {
        let name = name_of(d);
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// A daily time or an interval in minutes ("" for neither), chosen, never typed: "Each day at" and "Or repeating"
/// combos, each clearing the other. Whether either changed.
pub fn schedule_ui(ui: &mut Ui, at: &mut String, every: &mut String) -> bool {
    let mut changed = false;
    if choose(ui, "Each day at", "Not daily", &times(), at) {
        changed = true;
        if !at.is_empty() {
            every.clear();
        }
    }
    let offered: Vec<String> = EVERY.iter().map(u32::to_string).collect();
    let (values, _) = choices("", &offered, every);
    let labels: Vec<String> = values.iter().map(|v| if v.is_empty() { String::from("Not repeating") } else { v.parse().map(every_text).unwrap_or_else(|_| v.clone()) }).collect();
    let mut chosen = values.iter().position(|v| v == every).unwrap_or(0);
    let shown: Vec<&str> = labels.iter().map(String::as_str).collect();
    if ui.combo("Or repeating", &mut chosen, &shown).changed() {
        *every = values[chosen].clone();
        changed = true;
        if !every.is_empty() {
            at.clear();
        }
    }
    changed
}

/// The log searches a form offers, from `logs_reports`' answer: errors, warnings, then each saved report's search.
pub fn log_searches(answer: Result<Value, String>) -> Vec<String> {
    let reports = answer.ok().map(|v| v["reports"].clone()).unwrap_or(Value::Null);
    let mut searches = vec![String::from("level:error"), String::from("level:warning")];
    for report in reports.as_array().into_iter().flatten() {
        if let Some(search) = report["query"]["search"].as_str().filter(|s| !s.is_empty() && !searches.iter().any(|x| x == s)) {
            searches.push(search.to_string());
        }
    }
    searches
}

/// The pattern a file or folder chosen stands for: a file's own path, everything under a folder (`folder/**`).
pub fn pattern_of(picked: &Picked) -> String {
    if picked.folder { format!("{}/**", picked.path.trim_end_matches('/')) } else { picked.path.clone() }
}

/// A file pattern (`src/**/*.scss`), chosen rather than typed: what's set as a removable chip, then `picker` to choose
/// a folder (everything in it) or a file, and the pattern itself to type or narrow (`*` within a name, `**` across
/// folders). Whether it changed.
pub fn pattern_ui(ui: &mut Ui, picker: &mut PathPicker, label: &str, pattern: &mut String) -> bool {
    let mut changed = false;
    crate::widgets::strong(ui, label);
    if !pattern.trim().is_empty() && chip(ui, "file", pattern.trim()) {
        pattern.clear();
        changed = true;
    }
    if let Some(picked) = picker.ui(ui, &format!("Find a folder or file for {}", label.to_lowercase()), std::slice::from_ref(pattern)) {
        *pattern = pattern_of(&picked);
        changed = true;
    }
    changed |= crate::widgets::text_field(ui, &format!("{label}, as a pattern"), pattern, "src/**/*.scss", false).changed();
    changed
}

/// A script of the project (`.ps1`), chosen with `picker`: what's set as a removable chip, then the picker. Whether it
/// changed.
pub fn script_ui(ui: &mut Ui, picker: &mut PathPicker, label: &str, script: &mut String) -> bool {
    let mut changed = false;
    if !script.trim().is_empty() && chip(ui, "file", script.trim()) {
        script.clear();
        changed = true;
    }
    if let Some(picked) = picker.ui(ui, label, std::slice::from_ref(script)) {
        *script = picked.path;
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};
    use std::time::{Duration, Instant};

    #[test]
    fn a_unique_id_is_the_name_made_plain_numbered_past_those_taken() {
        let taken = ["web-1", "web-1-2", "server"];
        let is_taken = |id: &str| taken.contains(&id);
        assert_eq!(unique_id("Web 1", "server", is_taken), "web-1-3");
        assert_eq!(unique_id("  Größe!  ", "server", is_taken), "gr--e");
        assert_eq!(unique_id(" -- ", "thing", is_taken), "thing");
        assert_eq!(unique_id("  ", "server", is_taken), "server-2", "the fallback numbered too");
        assert_eq!(unique_id("API", "service", |_| false), "api");
    }

    #[test]
    fn an_edited_item_is_found_by_its_id_or_as_it_was_never_by_its_old_place() {
        let list = [(String::from("lint"), 1), (String::from("build"), 2), (String::from("deps"), 3)];
        fn id(item: &(String, i32)) -> &str {
            item.0.as_str()
        }
        // Opened on "deps" when it was first: found where it is now
        assert_eq!(edited_at(&list, Some(&(String::from("deps"), 0)), id), Some(2));
        assert_eq!(edited_at(&list, Some(&(String::from("gone"), 0)), id), None, "removed meanwhile");
        assert_eq!(edited_at(&list, None, id), None, "a new one");
        // Without an id: the one still as it was
        assert_eq!(edited_at(&list, Some(&(String::new(), 0)), id), None);
        let unnamed = [(String::from("lint"), 1), (String::new(), 2)];
        assert_eq!(edited_at(&unnamed, Some(&(String::new(), 2)), id), Some(1));
        assert_eq!(put(&list, Some(1), (String::from("build"), 9))[1].1, 9);
        assert_eq!(put(&list, None, (String::from("new"), 4)).len(), 4);
        assert_eq!(put(&list, Some(7), (String::from("new"), 4)).len(), 4, "a place past the end adds");
    }

    #[test]
    fn a_question_is_asked_once_for_each_change_one_at_a_time() {
        let mut ask = Ask::default();
        assert!(ask.start("a"));
        assert!(!ask.start("ab"), "one at a time");
        ask.answer(String::from("a"), Ok(json!(1)));
        assert!(!ask.start("a"), "answered");
        assert_eq!(ask.of("a"), Some(&Ok(json!(1))));
        assert!(ask.start("ab"), "changed since");
        assert_eq!(ask.of("ab"), None);
        assert_eq!(ask.last(), Some(&Ok(json!(1))), "the last answer shows meanwhile");
    }

    #[test]
    fn times_and_intervals_are_offered_as_people_say_them_and_folders_stand_for_whats_in_them() {
        let times = times();
        assert_eq!((times.len(), times[0].as_str(), times[15].as_str()), (48, "00:00", "07:30"));
        assert_eq!(every_text(15), "Every 15 minutes");
        assert_eq!(every_text(120), "Every 2 hours");
        assert_eq!(every_text(1440), "Every 1 day");
        let (values, labels) = choices("Not daily", &times, "07:45");
        assert_eq!(values.last().map(String::as_str), Some("07:45"), "a time kept that isn't offered stays");
        assert_eq!(labels[0], "Not daily");
        assert_eq!(pattern_of(&Picked { path: String::from("src/styles"), folder: true }), "src/styles/**");
        assert_eq!(pattern_of(&Picked { path: String::from("package.json"), folder: false }), "package.json");
    }

    #[test]
    fn pages_are_listed_with_their_nav_folders() {
        let nav = json!([{ "name": "Guide", "url": "/a", "children": [{ "name": "Forms", "url": "/b", "children": null }] }, { "name": "Folder", "url": "", "children": [{ "name": "Setup", "url": "/c" }] }]);
        let labels: Vec<String> = pages_in(&nav, "").iter().map(PageChoice::label).collect();
        assert_eq!(labels, ["Guide", "Guide / Forms", "Folder / Setup"]);
    }

    #[test]
    fn a_page_is_found_by_its_folder_and_chosen() {
        let pages = pages_in(&json!([{ "name": "Guides", "url": "", "children": [{ "name": "Setup", "url": "/setup" }, { "name": "Deploy", "url": "/deploy" }] }, { "name": "Home", "url": "/home" }]), "");
        let mut picker = PagePicker::default();
        let chosen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let kept = chosen.clone();
        let mut h = Harness::new(move |ui| {
            let already = kept.borrow().clone();
            if let Some(route) = picker.ui(ui, "Find pages", &pages, &already) {
                kept.borrow_mut().push(route);
            }
        });
        h.step();
        assert!(h.query(Role::Button, "Home").is_some());
        h.focus(Role::TextInput, "Find pages");
        h.type_text("guides dep");
        h.step();
        assert!(h.query(Role::Button, "Home").is_none(), "{}", h.tree().dump());
        h.click(Role::Button, "Guides / Deploy").step();
        assert_eq!(*chosen.borrow(), ["/deploy"]);
        assert!(h.query(Role::Button, "Guides / Deploy").is_none(), "a page chosen isn't offered again");
    }

    #[test]
    fn a_chip_is_removed_by_its_button() {
        let items = std::rc::Rc::new(std::cell::RefCell::new(vec![String::from("site/forms"), String::from("api")]));
        let kept = items.clone();
        let mut h = Harness::new(move |ui| {
            let shown = kept.borrow().clone();
            if let Some(i) = chips(ui, "code", "code", &shown, str::to_string) {
                kept.borrow_mut().remove(i);
            }
        });
        h.step();
        h.get(Role::Label, "site/forms");
        h.click(Role::Button, "Remove site/forms").step();
        assert_eq!(*items.borrow(), ["api"]);
    }

    /// The picker goes into a folder by its name and back up by the path above, chooses a folder or a file there, and
    /// finds one by the words of its path.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_or_folder_is_chosen_by_going_through_folders_or_searching() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        for file in ["site/forms/contact.cfm", "site/forms/order.cfm", "scripts/Deploy.ps1"] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), "x").unwrap();
        }
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let picked = std::rc::Rc::new(std::cell::RefCell::new(Vec::<Picked>::new()));
        let kept = picked.clone();
        let mut picker = PathPicker::new(app, Arc::new(|| {}));
        let mut h = Harness::new(move |ui| {
            if let Some(p) = picker.ui(ui, "Find files and folders", &[]) {
                kept.borrow_mut().push(p);
            }
        });
        h.set_size(vec2(900.0, 900.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "the project's folders", &|h| h.query(Role::Button, "site").is_some());
        h.click(Role::Button, "site").step();
        until(&mut h, "site's folders", &|h| h.query(Role::Button, "forms").is_some());
        h.click(Role::Button, "Choose site/forms").step();
        assert_eq!(picked.borrow().last(), Some(&Picked { path: String::from("site/forms"), folder: true }));
        h.click(Role::Button, "forms").step();
        until(&mut h, "its files", &|h| h.query(Role::Button, "order.cfm").is_some());
        h.click(Role::Button, "order.cfm").step();
        assert_eq!(picked.borrow().last(), Some(&Picked { path: String::from("site/forms/order.cfm"), folder: false }));
        h.click(Role::Button, "Project").step();
        until(&mut h, "back at the project's folder", &|h| h.query(Role::Button, "scripts").is_some());
        h.focus(Role::TextInput, "Find files and folders");
        h.type_text("deploy");
        until(&mut h, "found by its words", &|h| h.query(Role::Button, "scripts/Deploy.ps1").is_some());
        h.click(Role::Button, "scripts/Deploy.ps1").step();
        assert_eq!(picked.borrow().last(), Some(&Picked { path: String::from("scripts/Deploy.ps1"), folder: false }));
    }

    /// A picker kept while another project opens (Git Across Repos' script picker lives as long as its screen) went
    /// on listing the project open before.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_picker_kept_while_another_project_opens_lists_that_ones_files() {
        let dir = tempfile::tempdir().unwrap();
        let (first, second) = (dir.path().join("first"), dir.path().join("second"));
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        std::fs::write(first.join("First.ps1"), "x").unwrap();
        std::fs::write(second.join("Second.ps1"), "x").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let open = |root: &std::path::Path, name: &str| {
            let args = Args::new(json!({ "project": { "name": name, "path": root.to_string_lossy().replace('\\', "/") } })).unwrap();
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap() }
        };
        open(&first, "First").await;
        let mut picker = PathPicker::new(app.clone(), Arc::new(|| {})).files_with(&[".ps1"]);
        let mut h = Harness::new(move |ui| {
            picker.ui(ui, "Find a script", &[]);
        });
        h.set_size(vec2(900.0, 900.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "the first project's script", &|h| h.query(Role::Button, "First.ps1").is_some());
        open(&second, "Second").await;
        until(&mut h, "the second project's script", &|h| h.query(Role::Button, "Second.ps1").is_some());
        assert!(h.query(Role::Button, "First.ps1").is_none(), "the project open before's");
    }

    /// Two pickers on one form (a trigger's "Only when these files changed" and "When files change") list the same
    /// files apart: each entry its own widget, and a click on one picks only in its picker (2026-12-09: their entries
    /// shared ids, so the two package-lock.json buttons read as one stretching over both lists).
    #[tokio::test(flavor = "multi_thread")]
    async fn two_pickers_on_one_form_keep_their_entries_apart() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("package-lock.json"), "{}").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let picked = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(usize, Picked)>::new()));
        let kept = picked.clone();
        let mut pickers = [PathPicker::new(app.clone(), Arc::new(|| {})), PathPicker::new(app, Arc::new(|| {}))];
        let mut h = Harness::new(move |ui| {
            for (i, (picker, label)) in pickers.iter_mut().zip(["Find a file for only when these changed", "Find a file for when files change"]).enumerate() {
                if let Some(p) = picker.ui(ui, label, &[]) {
                    kept.borrow_mut().push((i, p));
                }
            }
        });
        h.set_size(vec2(900.0, 900.0)).step();
        let started = Instant::now();
        while h.all(Role::Button).iter().filter(|n| n.label == "package-lock.json").count() < 2 {
            assert!(started.elapsed() < Duration::from_secs(60), "both lists: {}", h.tree().dump());
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        let both: Vec<fabric_ui::Rect> = h.all(Role::Button).into_iter().filter(|n| n.label == "package-lock.json").map(|n| n.rect).collect();
        assert!(!both[0].intersect(&both[1]).is_positive(), "each in its own list, not one over both: {both:?}");
        h.click(Role::Button, "package-lock.json").step();
        assert_eq!(picked.borrow().as_slice(), &[(0, Picked { path: String::from("package-lock.json"), folder: false })]);
    }
}
