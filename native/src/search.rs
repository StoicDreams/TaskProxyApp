//! Search (the header's magnifying glass, `search.open`): one place to search the open project, a floating panel over
//! the page that grows open, is moved by its header and sized by its corner, keeps its place (`PANEL_KEY` in app
//! data), and closes with Escape or the button again. What it searches are toggles above the field, several at once
//! and kept per project (`CHOICES_KEY`): This Page (while a page shows), All Pages, This File (while Files shows
//! one), All Files, and Pending Changes, with Match Case, Whole Word, Pattern and files to search or leave out. It
//! searches as you type, after a pause, off the window's thread (`project_search`), an answer for older text let go;
//! results come grouped by where they were found, Up and Down move through them, and Enter or a click opens one
//! (`Go`), the panel staying open. Secret values are masked before anything is searched, so they're never found.

use fabric_ui::widgets::Found;
use fabric_ui::{Rect, Role, Sense, Ui, vec2};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// Where the panel was left, in app data: `{left, top, width, height}` from the area's corner.
pub const PANEL_KEY: &str = "app-search-panel";
/// What to search and how, kept per project: `{scopes, caseSensitive, wholeWord, regex, include, exclude}`.
pub const CHOICES_KEY: &str = "_search";
/// How long typing pauses before a search, in seconds.
const PAUSE: f64 = 0.3;

/// The places, as the services name them and as shown.
pub const SCOPES: [(&str, &str); 5] = [("page", "This Page"), ("pages", "All Pages"), ("file", "This File"), ("files", "All Files"), ("changes", "Pending Changes")];

/// Where you are, which says what applies: the page shown (its id) and the file shown in Files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Here {
    pub page: Option<String>,
    pub file: Option<String>,
}

impl Here {
    /// Whether `scope` applies here: This Page only with a page shown, This File only with a file.
    pub fn applies(&self, scope: &str) -> bool {
        match scope {
            "page" => self.page.is_some(),
            "file" => self.file.is_some(),
            _ => true,
        }
    }
}

/// Where a result opens, with what was found there (`found`), which the place it opens marks.
#[derive(Clone, Debug, PartialEq)]
pub enum Go {
    /// A page, scrolled to its segment.
    Page { id: String, segment: usize, found: Found },
    /// A file in Files, the match chosen.
    File { path: String, line: usize, ch: usize, end_ch: usize, found: Found },
    /// A pending change, in the Git Controller: its path from its repository's folder, and the line (from 0) in the
    /// file now.
    Change { path: String, line: usize, found: Found },
}

/// Where a result `m` of `group` (as the services answer) opens, what it found marked there in any case unless
/// `case_sensitive`.
pub fn go_of(group: &Value, m: &Value, case_sensitive: bool) -> Option<Go> {
    let line = m["line"].as_u64().unwrap_or(0) as usize;
    let text = m["text"].as_str().unwrap_or_default();
    let found = Found::new(text, case_sensitive);
    match group["scope"].as_str()? {
        // (A page's markdown, which shows without its marks: `**roll` found shows as "roll")
        "page" => Some(Go::Page { id: group["page"].as_str()?.to_string(), segment: m["segment"].as_u64().unwrap_or(0) as usize, found: Found::new(shown_text(text), case_sensitive) }),
        "changes" => Some(Go::Change { path: group["file"].as_str().or(group["path"].as_str())?.to_string(), line, found }),
        _ => Some(Go::File { path: group["path"].as_str()?.to_string(), line, ch: m["ch"].as_u64().unwrap_or(0) as usize, end_ch: m["endCh"].as_u64().unwrap_or(0) as usize, found }),
    }
}

/// Markdown found as it shows: without the marks for emphasis, code, headings, quotes and links round it.
fn shown_text(text: &str) -> &str {
    let trimmed = text.trim_matches(|c: char| "*_`#>[]()~|".contains(c)).trim();
    if trimmed.is_empty() { text } else { trimmed }
}

/// What to search and how, as kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Choices {
    pub scopes: Vec<String>,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub include: String,
    pub exclude: String,
}

impl Default for Choices {
    fn default() -> Self {
        Choices { scopes: ["page", "pages", "files"].map(String::from).to_vec(), case_sensitive: false, whole_word: false, regex: false, include: String::new(), exclude: String::new() }
    }
}

impl Choices {
    fn read(value: &Value) -> Choices {
        if !value.is_object() {
            return Choices::default();
        }
        Choices {
            scopes: value["scopes"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_else(|| Choices::default().scopes),
            case_sensitive: value["caseSensitive"] == true,
            whole_word: value["wholeWord"] == true,
            regex: value["regex"] == true,
            include: value["include"].as_str().unwrap_or_default().to_string(),
            exclude: value["exclude"].as_str().unwrap_or_default().to_string(),
        }
    }

    fn value(&self) -> Value {
        json!({ "scopes": self.scopes, "caseSensitive": self.case_sensitive, "wholeWord": self.whole_word, "regex": self.regex, "include": self.include, "exclude": self.exclude })
    }

    /// The scopes searched here: those chosen that apply (one chosen that doesn't is kept, for when it does).
    pub fn searched(&self, here: &Here) -> Vec<String> {
        self.scopes.iter().filter(|s| here.applies(s)).cloned().collect()
    }
}

enum Incoming {
    Found(u64, Result<Value, String>),
}

pub struct SearchPanel {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    pub open: bool,
    /// Focus the field on the next frame (just opened).
    focus_field: bool,
    pub text: String,
    /// The choices as last chosen here, until the project's values have them, and the project they're for.
    chosen: Option<(String, Choices)>,
    /// The search's results, for the text and choices asked (by their number), and the last asked.
    pub results: Option<Result<Value, String>>,
    asked: u64,
    asked_for: Option<(String, Vec<String>, Choices, Here)>,
    /// When the text or choices last changed (the frames' clock), for searching after a pause.
    changed_at: Option<f64>,
    pub selected: usize,
    /// Where the panel is (from the area's corner), and a drag going on: what's held (the header, else the corner)
    /// and where it was taken from the panel's corner.
    rect: Option<Rect>,
    grab: Option<(fabric_ui::Vec2, bool)>,
    project: Option<String>,
    /// Search Across Projects was clicked: the text and choices, for Git Across Repos' Search & Replace tab.
    pub across: Option<(String, Choices)>,
}

impl SearchPanel {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> SearchPanel {
        let rect = {
            let kept = taskproxy::shell_view::app_value(&app, PANEL_KEY);
            let n = |k: &str| kept[k].as_f64().map(|v| v as f32);
            match (n("left"), n("top"), n("width"), n("height")) {
                (Some(l), Some(t), Some(w), Some(h)) => Some(Rect::from_min_size(vec2(l, t), vec2(w, h))),
                _ => None,
            }
        };
        SearchPanel { app, wake, inbox: Arc::default(), open: false, focus_field: false, text: String::new(), chosen: None, results: None, asked: 0, asked_for: None, changed_at: None, selected: 0, rect, grab: None, project: None, across: None }
    }

    /// Opens it (or closes it, open with no `text` given), the field focused, with each of `scopes` turned on where
    /// it's off; with `text` (Files' selection), searching that.
    pub fn toggle(&mut self, text: Option<String>, scopes: &[&str]) {
        if self.open && text.is_none() {
            self.open = false;
            return;
        }
        self.open = true;
        self.focus_field = true;
        if let Some(text) = text.filter(|t| !t.is_empty() && !t.contains('\n')) {
            self.text = text;
            self.changed_at = Some(f64::NEG_INFINITY);
        }
        if !scopes.is_empty() {
            let mut choices = self.choices();
            let off: Vec<String> = scopes.iter().filter(|scope| !choices.scopes.iter().any(|s| s == *scope)).map(|scope| scope.to_string()).collect();
            if !off.is_empty() {
                choices.scopes.extend(off);
                self.keep(choices);
            }
            self.changed_at = Some(f64::NEG_INFINITY);
        }
    }

    /// The choices for the open project: as chosen here last, else as kept.
    pub fn choices(&self) -> Choices {
        let project = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        match &self.chosen {
            Some((for_project, chosen)) if *for_project == project => chosen.clone(),
            _ => taskproxy::shell_view::project_value(&self.app, CHOICES_KEY).map(|(_, v)| Choices::read(&v)).unwrap_or_default(),
        }
    }

    /// Keeps the choices for the open project.
    fn keep(&mut self, choices: Choices) {
        let project = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        self.chosen = Some((project, choices.clone()));
        let Some((id, _)) = taskproxy::shell_view::project_value(&self.app, CHOICES_KEY) else { return };
        let app = self.app.clone();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            if let Ok(args) = Args::new(json!({ "id": id, "patch": { "set": { CHOICES_KEY: choices.value() } }, "screen": "native-search" })) {
                let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await;
            }
        });
    }

    /// Keeps where the panel is.
    fn keep_place(&self) {
        let Some(r) = self.rect else { return };
        let app = self.app.clone();
        let kept = json!({ "left": r.min.x.round(), "top": r.min.y.round(), "width": r.width().round(), "height": r.height().round() });
        taskproxy::app::spawn_ordered(app.turns(), async move {
            if let Ok(args) = Args::new(json!({ "patch": { "set": { PANEL_KEY: kept } }, "screen": "native-search" })) {
                let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await;
            }
        });
    }

    /// Asks for the search, its answer numbered so one for older text is let go.
    fn ask(&mut self, here: &Here) {
        let choices = self.choices();
        let scopes = choices.searched(here);
        self.asked += 1;
        let number = self.asked;
        self.asked_for = Some((self.text.clone(), scopes.clone(), choices.clone(), here.clone()));
        if self.text.is_empty() || scopes.is_empty() {
            self.results = None;
            return;
        }
        let ask = json!({
            "text": self.text, "scopes": scopes, "caseSensitive": choices.case_sensitive, "wholeWord": choices.whole_word, "regex": choices.regex,
            "include": choices.include, "exclude": choices.exclude, "page": here.page, "file": here.file, "asker": "window",
        });
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        crate::ui::spawn_command(app.turns(), false, async move {
            let result = match Args::new(json!({ "ask": ask })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "project_search", args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Found(number, result));
            }
            wake();
        });
    }

    /// Every result in order, as where it is: its group's place and its match's in that group (asked every frame,
    /// so nothing is copied: a copy of each match's whole group grew with the square of the results).
    fn flat(&self) -> Vec<(usize, usize)> {
        let Some(Ok(found)) = &self.results else { return Vec::new() };
        found["groups"].as_array().into_iter().flatten().enumerate().flat_map(|(g, group)| (0..group["matches"].as_array().map_or(0, Vec::len)).map(move |m| (g, m))).collect()
    }

    /// Where the result at `at` (as `flat` gives it) opens.
    fn go_at(&self, (g, m): (usize, usize)) -> Option<Go> {
        let Some(Ok(found)) = &self.results else { return None };
        let group = found["groups"].get(g)?;
        go_of(group, group["matches"].get(m)?, self.choices().case_sensitive)
    }

    /// The panel, over the page (`area` the whole of it, the window when it's known): what was chosen to open.
    pub fn ui(&mut self, ui: &mut Ui, area: Rect, here: &Here) -> Option<Go> {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project != self.project {
            self.project = project;
            self.results = None;
            self.chosen = None;
            self.asked_for = None;
            // An answer still coming for the project left lands nowhere (2026-12-09: it was shown in the new one, and
            // choosing a result opened a path of the other project)
            self.asked += 1;
        }
        for item in self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default() {
            match item {
                Incoming::Found(number, result) if number == self.asked => {
                    self.results = Some(result);
                    self.selected = 0;
                }
                Incoming::Found(..) => {}
            }
        }
        let open = ui.animate_bool_timed("search-open", self.open, fabric_ui::widgets::animate::ENTER, fabric_ui::widgets::animate::EXIT);
        if open <= 0.0 {
            return None;
        }
        // Searched after typing pauses, or at once when choices change
        let now = ui.ctx().input().time;
        let choices = self.choices();
        let wanted = (self.text.clone(), choices.searched(here), choices.clone(), here.clone());
        if self.asked_for.as_ref() != Some(&wanted) && self.changed_at.is_none() {
            self.changed_at = Some(now);
        }
        if let Some(at) = self.changed_at {
            if now - at >= PAUSE {
                self.changed_at = None;
                self.ask(here);
            } else {
                ui.ctx().request_repaint_after(PAUSE - (now - at));
            }
        }
        let theme = ui.theme().clone();
        let (min_w, min_h) = (320.0_f32, 200.0_f32);
        let default = {
            let w = (area.width() * 0.4).clamp(min_w.min(area.width()), 640.0);
            let h = (area.height() * 0.7).max(min_h.min(area.height()));
            Rect::from_min_size(vec2(area.max.x - area.min.x - w - 16.0, 56.0), vec2(w, h))
        };
        let mut kept = self.rect.unwrap_or(default).translate(area.min);
        // Held by its header or corner: where the pointer is this frame
        let input = ui.ctx().input();
        if let (Some(p), true, Some((g, sizing))) = (input.pointer, input.primary.down, self.grab) {
            kept = if sizing {
                let max = p + g;
                Rect::from_min_max(kept.min, vec2(max.x.max(kept.min.x + min_w), max.y.max(kept.min.y + min_h)))
            } else {
                Rect::from_min_size(p - g, kept.size())
            };
        }
        let size = vec2(kept.width().clamp(min_w.min(area.width()), area.width()), kept.height().clamp(min_h.min(area.height()), area.height()));
        // (Never `clamp`, which panics when the far bound comes out a hair under the near one)
        let at = vec2(kept.min.x.min(area.max.x - size.x).max(area.min.x), kept.min.y.min(area.max.y - size.y).max(area.min.y));
        let rect = Rect::from_min_size(at, size);
        // (Kept as it moves: on the frame it's let go the button is already up, so it would be drawn where it was taken
        // from, and kept there)
        if self.grab.is_some() && input.primary.down {
            self.rect = Some(rect.translate(vec2(-area.min.x, -area.min.y)));
        }
        // (Grows from the header's corner, where its button is)
        let from = Rect::from_min_size(vec2(rect.max.x - 40.0, area.min.y + 4.0), vec2(36.0, 36.0));
        let lerp = |a: f32, b: f32| a + (b - a) * open;
        let shown = Rect::from_min_max(vec2(lerp(from.min.x, rect.min.x), lerp(from.min.y, rect.min.y)), vec2(lerp(from.max.x, rect.max.x), lerp(from.max.y, rect.max.y)));
        let mut go = None;
        let mut close = false;
        let mut grab = self.grab;
        let mut placed = false;
        let whole = open >= 1.0;
        ui.floating_area("search-panel", shown, |ui| {
            ui.paint_rect(shown, theme.popup_bg, theme.radius * 2.0);
            ui.paint_stroke(shown, theme.accent, theme.radius * 2.0, 1.0);
            ui.with_opacity((open - 0.35) / 0.65, |ui| {
                // The header moves it
                let header = Rect::from_min_size(rect.min, vec2(rect.width(), 40.0));
                let close_rect = Rect::from_min_size(vec2(header.max.x - 38.0, header.min.y + 4.0), vec2(32.0, 32.0));
                let handle = Rect::from_min_max(header.min, vec2(close_rect.min.x - 4.0, header.max.y));
                let hid = ui.make_id("search-move");
                let hr = ui.interact(handle, hid, Sense::DRAG);
                let pointer = ui.pointer();
                if hr.pressed {
                    grab = pointer.map(|p| (p - rect.min, false));
                }
                if hr.hovered {
                    ui.set_cursor_icon(if hr.is_pointer_down { fabric_ui::CursorIcon::Grabbing } else { fabric_ui::CursorIcon::Grab });
                }
                ui.access(&hr, Role::Button, "Move search");
                let title = ui.layout_text("Search", theme.heading_size, None);
                ui.paint_galley(vec2(header.min.x + 16.0, header.center().y - title.size.y / 2.0), &title, theme.strong_text);
                let mut row = ui.child_ui(close_rect, fabric_ui::Direction::Horizontal { wrap: false });
                if crate::icons::button_tip(&mut row, "xmark", 28.0, "Close search", "Close search (Escape)").clicked() {
                    close = true;
                }
                drop(row);
                // The field, the places and options, and the results
                let body = Rect::from_min_max(vec2(rect.min.x + 12.0, header.max.y), vec2(rect.max.x - 12.0, rect.max.y - 14.0));
                let mut content = ui.child_ui_clipped(body, fabric_ui::Direction::Vertical);
                // Up and Down move through the results, Enter opens one: taken before the field, which would take them
                let flat = self.flat();
                if !flat.is_empty() {
                    if content.consume_plain_key(fabric_ui::Key::Down) {
                        self.selected = (self.selected + 1).min(flat.len() - 1);
                    }
                    if content.consume_plain_key(fabric_ui::Key::Up) {
                        self.selected = self.selected.saturating_sub(1);
                    }
                    if content.consume_plain_key(fabric_ui::Key::Enter)
                        && let Some(at) = flat.get(self.selected)
                    {
                        go = self.go_at(*at);
                    }
                }
                let field = content.text_edit(&mut self.text, "Search the project");
                if self.focus_field {
                    content.ctx().request_focus(field.id);
                    self.focus_field = false;
                }
                if field.changed() {
                    self.changed_at = Some(now);
                }
                let mut choices = self.choices();
                let before = choices.clone();
                // Where it searches and how, as rows of toggle chips
                let places: Vec<(&str, &str)> = SCOPES.iter().copied().filter(|(s, _)| here.applies(s)).collect();
                let chips: Vec<crate::layout::Chip> = places.iter().map(|(scope, label)| crate::layout::Chip::new(label, choices.scopes.iter().any(|s| s == scope))).collect();
                if let (Some(at), ()) = crate::layout::chip_toggles(&mut content, Some("Search in"), &chips, |_| {}) {
                    let scope = places[at].0;
                    if chips[at].on {
                        choices.scopes.retain(|s| s != scope);
                    } else {
                        choices.scopes.push(scope.to_string());
                    }
                }
                let options = [("Match Case", choices.case_sensitive), ("Whole Word", choices.whole_word), ("Pattern", choices.regex)];
                let chips: Vec<crate::layout::Chip> = options.iter().map(|(label, on)| crate::layout::Chip::new(label, *on)).collect();
                match crate::layout::chip_toggles(&mut content, Some("Match"), &chips, |_| {}).0 {
                    Some(0) => choices.case_sensitive = !choices.case_sensitive,
                    Some(1) => choices.whole_word = !choices.whole_word,
                    Some(2) => choices.regex = !choices.regex,
                    _ => {}
                }
                let files = choices.scopes.iter().any(|s| s == "files" || s == "changes");
                if files {
                    content.horizontal_wrapped(|ui| {
                        ui.text_edit(&mut choices.include, "Files to search (src/**, *.rs)");
                        ui.text_edit(&mut choices.exclude, "Files to leave out");
                    });
                }
                // (The same search of files in many saved projects at once, in Git Across Repos)
                let r = crate::widgets::link(&mut content, "Search Across Projects");
                content.tooltip(&r, "Search the files of every saved project, a group, or the ones picked, and replace in them, in Git Across Repos.");
                if r.clicked() {
                    self.across = Some((self.text.clone(), choices.clone()));
                }
                if choices != before {
                    self.keep(choices);
                }
                match &self.results {
                    None if self.text.is_empty() => {
                        content.weak("Type to search what's chosen above.");
                    }
                    None => {
                        content.weak("Searching…");
                    }
                    Some(Err(err)) => {
                        content.wrapped_label(err);
                    }
                    Some(Ok(found)) => {
                        let groups = found["groups"].as_array().map(Vec::as_slice).unwrap_or_default();
                        let count: usize = groups.iter().map(|g| g["matches"].as_array().map_or(0, Vec::len)).sum();
                        content.weak(&format!("{count} {} in {} {}{}", if count == 1 { "match" } else { "matches" }, groups.len(), if groups.len() == 1 { "place" } else { "places" }, if found["truncated"] == true { ", stopped at the most it shows" } else { "" }));
                        let left = content.available_height();
                        let mut index = 0;
                        let selected = self.selected;
                        let case_sensitive = self.choices().case_sensitive;
                        content.scroll_area("search-results", left, |ui| {
                            for g in groups {
                                let matches = g["matches"].as_array().map(Vec::as_slice).unwrap_or_default();
                                crate::terminals::bold_label(ui, &format!("{} ({})", g["label"].as_str().unwrap_or_default(), matches.len()));
                                for m in matches {
                                    // (Only those near what's in view are drawn)
                                    let text = || format!("{}  {}{}{}", m["line"].as_u64().unwrap_or(0) + 1, m["before"].as_str().unwrap_or_default().trim_start(), m["text"].as_str().unwrap_or_default(), m["after"].as_str().unwrap_or_default().trim_end());
                                    let Some(r) = ui.near_view(("result", index), None, index == selected, |ui| ui.selectable(index == selected, &text())) else {
                                        index += 1;
                                        continue;
                                    };
                                    if r.clicked() {
                                        go = go_of(g, m, case_sensitive);
                                        self.selected = index;
                                    }
                                    if index == selected && r.rect.is_positive() {
                                        ui.scroll_to_rect(r.rect);
                                    }
                                    index += 1;
                                }
                            }
                        });
                    }
                }
                drop(content);
                // Its corner sizes it
                let corner = Rect::from_min_size(rect.max - vec2(16.0, 16.0), vec2(16.0, 16.0));
                let cid = ui.make_id("search-size");
                let cr = ui.interact(corner, cid, Sense::DRAG);
                if cr.pressed {
                    grab = pointer.map(|p| (rect.max - p, true));
                }
                if cr.hovered || cr.is_pointer_down {
                    ui.set_cursor_icon(fabric_ui::CursorIcon::ResizeNwSe);
                }
                ui.access(&cr, Role::Splitter, "Resize search");
                if whole && (hr.drag_released || cr.drag_released) {
                    placed = true;
                }
                if !(hr.is_pointer_down || cr.is_pointer_down) {
                    grab = None;
                }
                if ui.consume_plain_key(fabric_ui::Key::Escape) {
                    close = true;
                }
            });
        });
        self.grab = grab;
        if placed {
            self.keep_place();
        }
        if close {
            self.open = false;
        }
        go
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_apply_where_you_are_and_results_open_their_place() {
        let nowhere = Here::default();
        let choices = Choices { scopes: vec![String::from("page"), String::from("files"), String::from("file")], ..Choices::default() };
        assert_eq!(choices.searched(&nowhere), vec!["files"], "This Page and This File kept, not searched");
        let here = Here { page: Some(String::from("p1")), file: Some(String::from("a.rs")) };
        assert_eq!(choices.searched(&here), vec!["page", "files", "file"]);
        let page = json!({ "scope": "page", "page": "p1" });
        assert_eq!(go_of(&page, &json!({ "segment": 2, "text": "**Roll" }), true), Some(Go::Page { id: String::from("p1"), segment: 2, found: Found::new("Roll", true) }));
        let file = json!({ "scope": "files", "path": "src/a.rs" });
        assert_eq!(go_of(&file, &json!({ "line": 4, "ch": 1, "endCh": 3, "text": "ol" }), false), Some(Go::File { path: String::from("src/a.rs"), line: 4, ch: 1, end_ch: 3, found: Found::new("ol", false) }));
        assert_eq!(go_of(&json!({ "scope": "changes", "path": "x" }), &json!({ "line": 6, "text": "ab" }), false), Some(Go::Change { path: String::from("x"), line: 6, found: Found::new("ab", false) }));
        assert!(Choices::read(&json!({ "scopes": ["files"], "regex": true })).regex);
    }

    /// Opened, it searches what's typed once typing pauses, in the places chosen (kept for the project), lists the
    /// results by where they were found, and Down then Enter opens the second.
    #[tokio::test(flavor = "multi_thread")]
    async fn typing_searches_and_enter_opens_a_result() {
        use fabric_ui::Harness;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::write(root.join(".taskproxy/pages/p1.md"), "---\ntitle: \"Deploying\"\n---\n\nIntro.\n\n<!-- segment -->\n\nRun the rollout.\n").unwrap();
        std::fs::write(root.join("notes.txt"), "rollout notes\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let panel = std::rc::Rc::new(std::cell::RefCell::new(SearchPanel::new(app, Arc::new(|| {}))));
        panel.borrow_mut().toggle(None, &[]);
        let went: std::rc::Rc<std::cell::RefCell<Vec<Go>>> = Default::default();
        let (drawn, kept) = (panel.clone(), went.clone());
        let mut h = Harness::new(move |ui| {
            let area = ui.max_rect();
            if let Some(go) = drawn.borrow_mut().ui(ui, area, &Here::default()) {
                kept.borrow_mut().push(go);
            }
        });
        h.set_size(vec2(1200.0, 900.0)).step();
        h.pass_time(1.0).steps(2);
        // (All Files is on from the start, as All Pages is)
        h.focus(Role::TextInput, "Search the project");
        h.type_text("rollout");
        let started = std::time::Instant::now();
        while !h.tree().dump().contains("notes.txt (1)") {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{}", h.tree().dump());
            h.pass_time(0.1).step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert!(h.tree().dump().contains("Deploying (1)"), "{}", h.tree().dump());
        assert!(panel.borrow().choices().scopes.contains(&String::from("files")), "All Files on without being chosen");
        h.press(fabric_ui::Key::Down).step();
        h.press(fabric_ui::Key::Enter).step();
        assert_eq!(went.borrow().clone(), vec![Go::File { path: String::from("notes.txt"), line: 0, ch: 0, end_ch: 7, found: Found::new("rollout", false) }], "the second result: the file, after the page");
        assert!(panel.borrow().open, "it stays open");
        h.press(fabric_ui::Key::Escape).step();
        assert!(!panel.borrow().open);
    }

    /// An answer asked for in one project and landing after another was opened isn't shown in it (2026-12-09: it was,
    /// and choosing a result opened a path of the project left).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_answer_for_the_project_left_is_not_shown() {
        use fabric_ui::Harness;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let panel = std::rc::Rc::new(std::cell::RefCell::new(SearchPanel::new(app.clone(), Arc::new(|| {}))));
        panel.borrow_mut().toggle(None, &[]);
        let drawn = panel.clone();
        let mut h = Harness::new(move |ui| {
            let area = ui.max_rect();
            drawn.borrow_mut().ui(ui, area, &Here::default());
        });
        h.set_size(vec2(1200.0, 900.0)).step();
        // A search asked in the project open then (none here), its answer still coming
        panel.borrow_mut().asked += 1;
        let number = panel.borrow().asked;
        // Another project opened, then the answer lands
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        panel.borrow().inbox.lock().unwrap().push(Incoming::Found(number, Ok(json!({ "groups": [{ "scope": "files", "path": "old.rs", "matches": [{ "line": 1, "text": "x" }] }] }))));
        h.step();
        assert!(panel.borrow().results.is_none(), "{:?}", panel.borrow().results);
    }

    /// Results are listed in order by where they are, groups first to last.
    #[test]
    fn results_are_listed_in_order_by_where_they_are() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut panel = SearchPanel::new(app, Arc::new(|| {}));
        panel.results = Some(Ok(json!({ "groups": [
            { "scope": "files", "path": "a.rs", "matches": [{ "line": 1, "text": "x" }, { "line": 2, "text": "x" }] },
            { "scope": "files", "path": "b.rs", "matches": [{ "line": 3, "text": "x" }] },
        ] })));
        let flat = panel.flat();
        assert_eq!(flat, vec![(0, 0), (0, 1), (1, 0)]);
        assert_eq!(panel.go_at(flat[2]), Some(Go::File { path: String::from("b.rs"), line: 3, ch: 0, end_ch: 0, found: Found::new("x", false) }));
        assert_eq!(panel.go_at((5, 0)), None);
    }

    /// Dragged by its header and let go, it stays where it was dropped (it went back to where it was taken from).
    #[test]
    fn a_dragged_panel_stays_where_it_is_let_go() {
        use fabric_ui::Harness;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let panel = std::rc::Rc::new(std::cell::RefCell::new(SearchPanel::new(app, Arc::new(|| {}))));
        panel.borrow_mut().toggle(None, &[]);
        let drawn = panel.clone();
        let mut h = Harness::new(move |ui| {
            let area = ui.max_rect();
            drawn.borrow_mut().ui(ui, area, &Here::default());
        });
        h.set_size(vec2(1200.0, 900.0)).step();
        h.pass_time(1.0).steps(2);
        let before = h.get(Role::Button, "Move search").rect;
        h.drag(Role::Button, "Move search", vec2(-300.0, 200.0)).steps(2);
        let after = h.get(Role::Button, "Move search").rect;
        assert!((after.min.x - (before.min.x - 300.0)).abs() < 1.0 && (after.min.y - (before.min.y + 200.0)).abs() < 1.0, "{before:?} -> {after:?}");
        assert!(panel.borrow().rect.is_some_and(|r| (r.min.x - (before.min.x - 300.0)).abs() < 1.0), "kept where it was let go");
    }
}
