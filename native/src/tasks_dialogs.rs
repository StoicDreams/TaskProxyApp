//! The Tasks page's dialogs (a child of `tasks.rs`): New Item, Edit Name and Type, Link to an Item (chosen from the
//! items, never typed), Quick Tags, Publish Story (with the story's preview) and Import Pages (pages chosen with the
//! page picker, then each item checked, a solution's problem chosen with AI's suggestion first).

use super::{Incoming, LISTED, TasksPage, details_markdown, kind_icon};
use crate::pickers::{PageChoice, PagePicker};
use fabric_ui::Ui;
use crate::layout::DialogForm;
use fabric_ui::widgets::Dialog as Window;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use taskproxy::services::tasks::items::Kind;

/// An answer for the dialog open: the story previewed for an item (by its id), or the preview of the pages chosen.
pub enum Reply {
    Preview(String, Result<Value, String>),
    Import([Option<String>; 3], Result<Value, String>),
}

/// What the person sees from Import Pages: the pages chosen, then the preview to check.
pub struct Import {
    /// The pages chosen: Feature Ideas, Tasks, Review (routes).
    pub chosen: [Option<String>; 3],
    pickers: [PagePicker; 3],
    pub preview: Option<Result<Value, String>>,
    pub checked: Vec<bool>,
    /// Each solution's problem chosen, by the solution's id: the problem's place in the preview's problems, or none.
    pub problem_for: BTreeMap<String, usize>,
    pub asking: bool,
}

/// The parts of an import: what each page is, and its title as most projects name it.
pub const IMPORT_PAGES: [(&str, &str); 3] = [("Feature Ideas page", "feature ideas"), ("Tasks page", "tasks"), ("Review page", "review")];

/// A project's page that is most likely `title`: one named so, else none.
pub fn guess(pages: &[PageChoice], title: &str) -> Option<String> {
    pages.iter().find(|p| p.title.trim().eq_ignore_ascii_case(title)).map(|p| p.route.clone())
}

pub enum Dialog {
    /// `choices` are the items listed (what a solution or task may belong to is chosen from them by its kind, see
    /// [`link_targets`]); `link` the own tag chosen in Belongs to.
    NewItem { kind: usize, name: String, inherits: Vec<String>, names: BTreeMap<String, String>, choices: Value, link: Option<String> },
    Edit { id: String, base: Option<String>, name: String, kind: usize },
    /// `of` is the kind of the item linked from: a task links only to a solution.
    Link { id: String, of: Kind, have: Vec<String>, kind: usize, search: String },
    QuickTags { tags: Vec<String>, adding: String },
    Publish { id: String, preview: Option<Result<Value, String>> },
    Import(Box<Import>),
}

/// The width a dialog is given, and the height its scrolling part may take.
fn room(ui: &mut Ui, most: f32) -> (f32, f32) {
    let window = ui.ctx().window_rect();
    ((window.map_or(most, |r| r.width()) - 32.0).clamp(280.0, most), (window.map_or(600.0, |r| r.height()) - 240.0).max(160.0))
}

impl Dialog {
    /// New Item from the list, of `kind`, belonging to the item whose own tag is `link` when given (Propose a
    /// Solution, Add Task), else to what the dashboard shows.
    pub fn new_item(list: &Value, kind: Kind, link: Option<String>) -> Dialog {
        let inherits: Vec<String> = if link.is_some() { Vec::new() } else { list["inherits"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect() };
        let kind = LISTED.iter().position(|k| *k == kind).unwrap_or(1);
        Dialog::NewItem { kind, name: String::new(), inherits, names: super::tag_names(list), choices: list["choices"].clone(), link }
    }

    pub fn edit(item: &Value) -> Dialog {
        let kind = LISTED.iter().position(|k| k.name() == item["kind"].as_str().unwrap_or_default()).unwrap_or(0);
        Dialog::Edit { id: item["id"].as_str().unwrap_or_default().into(), base: item["version"].as_str().map(String::from), name: item["name"].as_str().unwrap_or_default().into(), kind }
    }

    pub fn link(id: &str, of: Kind, have: &[String]) -> Dialog {
        // (A task's only choices are solutions: its problem is its solution's)
        let kind = if of == Kind::Task { 2 } else { 0 };
        Dialog::Link { id: id.into(), of, have: have.to_vec(), kind, search: String::new() }
    }

    pub fn quick_tags(tags: Vec<String>) -> Dialog {
        Dialog::QuickTags { tags, adding: String::new() }
    }

    pub fn publish(id: &str) -> Dialog {
        Dialog::Publish { id: id.into(), preview: None }
    }

    pub fn import(app: &taskproxy::app::AppCtx) -> Dialog {
        let pages = crate::pickers::project_pages(app);
        let chosen = IMPORT_PAGES.map(|(_, title)| guess(&pages, title));
        Dialog::Import(Box::new(Import { chosen, pickers: Default::default(), preview: None, checked: Vec::new(), problem_for: BTreeMap::new(), asking: false }))
    }

    pub fn receive(&mut self, reply: Reply) {
        // (Only for the dialog that asked: a preview asked by one closed since isn't this one's, 2026-12-10: another
        // item's story showed above Publish)
        match (self, reply) {
            (Dialog::Publish { id, preview }, Reply::Preview(of, r)) if *id == of => *preview = Some(r),
            (Dialog::Import(import), Reply::Import(pages, r)) if import.asking => {
                import.asking = false;
                // (Pages chosen again while it was read: Preview asks for those)
                if import.chosen != pages {
                    return;
                }
                if let Ok(answer) = &r {
                    let items = answer["items"].as_array().cloned().unwrap_or_default();
                    import.checked = vec![true; items.len()];
                    let problems = answer["problems"].as_array().cloned().unwrap_or_default();
                    import.problem_for = answer["suggestions"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter_map(|(solution, problem)| Some((solution.clone(), problems.iter().position(|p| p["id"] == *problem)?)))
                        .collect();
                }
                import.preview = Some(r);
            }
            _ => {}
        }
    }

    /// Draws the dialog; whether it stays open.
    pub fn ui(&mut self, ui: &mut Ui, page: &mut TasksPage) -> bool {
        match self {
            Dialog::NewItem { kind, name, inherits, names, choices, link } => new_item_ui(ui, page, kind, name, inherits, names, choices, link),
            Dialog::Edit { id, base, name, kind } => edit_ui(ui, page, id, base, name, kind),
            Dialog::Link { id, of, have, kind, search } => link_ui(ui, page, id, *of, have, kind, search),
            Dialog::QuickTags { tags, adding } => quick_tags_ui(ui, page, tags, adding),
            Dialog::Publish { id, preview } => publish_ui(ui, page, id, preview),
            Dialog::Import(import) => import_ui(ui, page, import),
        }
    }
}

fn kind_labels() -> Vec<&'static str> {
    LISTED.iter().map(|k| k.label()).collect()
}

/// What an item of `kind` may belong to, from the items listed, as (own tag, "Problem: name"): for a solution the
/// problems; for a task the solutions still being worked on (it tracks the work on one; its problem is that
/// solution's); nothing for the rest.
pub fn link_targets(choices: &Value, kind: Kind) -> Vec<(String, String)> {
    let rank = |c: &Value| -> Option<usize> {
        let finished = matches!(c["status"].as_str(), Some("status:done" | "status:cancelled"));
        match (kind, c["kind"].as_str()?) {
            (Kind::Solution, "problem") => Some(0),
            (Kind::Task, "solution") if !finished => Some(0),
            _ => None,
        }
    };
    let mut targets: Vec<(usize, String, String)> = choices
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let label = Kind::from_name(c["kind"].as_str()?)?.label();
            Some((rank(c)?, c["ownTag"].as_str()?.to_string(), format!("{label}: {}", c["name"].as_str()?)))
        })
        .collect();
    targets.sort_by_key(|t| t.0);
    targets.into_iter().map(|(_, tag, label)| (tag, label)).collect()
}

/// Where each kind of item comes in the flow, said in New Item.
pub fn flow_note(kind: Kind) -> &'static str {
    match kind {
        Kind::Problem => "Something wrong or missing, said from the user's side, never as the fix. Propose solutions for it next.",
        Kind::Solution => "A proposal for a problem. It starts as a Concept; Choose This Solution plans it and cancels the other proposals.",
        Kind::Task => "A piece of the work on a chosen solution, added by whoever does it. It starts as Planned.",
        Kind::Story => "",
    }
}

#[allow(clippy::too_many_arguments)]
fn new_item_ui(ui: &mut Ui, page: &mut TasksPage, kind: &mut usize, name: &mut String, inherits: &[String], names: &BTreeMap<String, String>, choices: &Value, link: &mut Option<String>) -> bool {
    let mut open = true;
    let chosen_kind = LISTED[(*kind).min(LISTED.len() - 1)];
    let targets = link_targets(choices, chosen_kind);
    // A solution or task belongs to something: the dashboard's, or one chosen here.
    let inherited = inherits.iter().any(|t| targets.iter().any(|(tag, _)| tag == t));
    let needs_choice = chosen_kind.needs_link() && !inherited;
    let mut at = link.as_ref().and_then(|l| targets.iter().position(|(tag, _)| tag == l)).map_or(0, |p| p + 1);
    let linked = !needs_choice || at > 0;
    let ready = !name.trim().is_empty() && linked;
    let hint = if name.trim().is_empty() {
        Some("Give it a name to add it.")
    } else if !linked && targets.is_empty() && chosen_kind == Kind::Task {
        Some("Choose a solution first (Choose This Solution on a proposal): a task is work on one.")
    } else if !linked && targets.is_empty() {
        Some("Add a Problem first: every Solution belongs to one.")
    } else if !linked && chosen_kind == Kind::Task {
        Some("Choose the solution it's work for.")
    } else if !linked {
        Some("Choose the Problem it's proposed for.")
    } else {
        None
    };
    let answer = DialogForm::new("New Item", &[crate::widgets::Action::icon("Add Item", "plus", "success").enabled(ready)])
        .width(560.0)
        .hint(hint)
        .show(ui, &mut open, |ui| {
            let labels = kind_labels();
            let icons: Vec<&str> = LISTED.iter().map(|k| kind_icon(k.name())).collect();
            crate::widgets::select_with(ui, "Type", kind, &labels, &icons, fabric_ui::TileSelect::default());
            ui.small(flow_note(chosen_kind));
            crate::widgets::text_field(ui, "Name", name, "What it is, in a few words", false);
            if needs_choice && !targets.is_empty() {
                let mut offered = vec!["Choose one"];
                offered.extend(targets.iter().map(|(_, label)| label.as_str()));
                if ui.combo("Belongs to", &mut at, &offered).changed() {
                    *link = at.checked_sub(1).and_then(|i| targets.get(i)).map(|(tag, _)| tag.clone());
                }
            }
            if !inherits.is_empty() {
                let shown: Vec<String> = inherits.iter().map(|t| names.get(t).cloned().unwrap_or_else(|| t.clone())).collect();
                ui.small(&format!("It gets the dashboard's tags: {}.", shown.join(", ")));
            }
        });
    if answer.pressed == Some(0) && ready {
        let kind = chosen_kind;
        // It gets the dashboard's tags only when it was offered them (not when made for an item)
        let mut filter = if inherits.is_empty() { super::Toggles::default() } else { page.toggles.clone() };
        if needs_choice && let Some((tag, _)) = at.checked_sub(1).and_then(|i| targets.get(i)) {
            filter.tags.push(tag.clone());
        }
        let scope = page.scope;
        page.call("tasks_new", json!({ "scope": page.scope_name(), "kind": kind.name(), "name": name.trim(), "filter": filter }), move |r| {
            let id = r.as_ref().ok().and_then(|v| v["id"].as_str()).map(|id| (scope, id.to_string()));
            Incoming::Changed(id, r, "Added.")
        });
        return false;
    }
    answer.stays_open()
}

/// Edit Item: its type and name, saved together, and Delete (asked first) beside Cancel.
fn edit_ui(ui: &mut Ui, page: &mut TasksPage, id: &str, base: &Option<String>, name: &mut String, kind: &mut usize) -> bool {
    let mut open = true;
    let ready = !name.trim().is_empty();
    let answer = DialogForm::new("Edit Item", &[crate::widgets::Action::icon("Save", "check", "success").enabled(ready)])
        .width(560.0)
        .danger(Some(crate::widgets::Action::icon("Delete Item", "trash", "danger")))
        .hint((!ready).then_some("Give it a name to save it."))
        .show(ui, &mut open, |ui| {
            let labels = kind_labels();
            let icons: Vec<&str> = LISTED.iter().map(|k| kind_icon(k.name())).collect();
            crate::widgets::select_with(ui, "Type", kind, &labels, &icons, fabric_ui::TileSelect::default());
            crate::widgets::text_field(ui, "Name", name, "What it is, in a few words", false);
            ui.small("Items linked to it follow a new name. A field the new type lacks moves into its first field.");
        });
    if answer.danger {
        page.confirm_delete = Some(id.to_string());
        return false;
    }
    if answer.pressed == Some(0) {
        let kind = LISTED[(*kind).min(LISTED.len() - 1)];
        let args = json!({ "scope": page.scope_name(), "item": { "id": id, "name": name.trim(), "kind": kind.name() }, "base": base });
        page.send_save(id.to_string(), args, None);
        return false;
    }
    answer.stays_open()
}

/// The items offered to link to: of the kind chosen (0: any), matching the search, not itself or linked already;
/// problems first, then solutions, each in the list's order (2026-12-08: Any showed the first two
/// dozen in the list's order, all solutions, and never a problem).
pub fn link_choices(list: &Value, id: &str, have: &[String], kind: usize, search: &str) -> Vec<Value> {
    const KINDS: [Option<&str>; 3] = [None, Some("problem"), Some("solution")];
    let mut offered: Vec<Value> = list["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["id"] != id && !have.iter().any(|t| c["ownTag"] == t.as_str()))
        .filter(|c| c["kind"] != "task")
        .filter(|c| KINDS.get(kind).copied().flatten().is_none_or(|k| c["kind"] == k))
        .filter(|c| crate::pickers::matches(c["name"].as_str().unwrap_or_default(), search))
        .cloned()
        .collect();
    offered.sort_by_key(|c| KINDS.iter().position(|k| *k == c["kind"].as_str()).unwrap_or(KINDS.len()));
    offered
}

fn link_ui(ui: &mut Ui, page: &mut TasksPage, id: &str, of: Kind, have: &mut Vec<String>, kind: &mut usize, search: &mut String) -> bool {
    let list = page.list.clone().and_then(Result::ok).unwrap_or_default();
    let mut open = true;
    let mut picked = None;
    let answer = DialogForm::new("Add Link", &[]).width(620.0).cancel("Done").show(ui, &mut open, |ui| {
        if of == Kind::Task {
            ui.wrapped_label("Choose the solution this task is work on. Its problem is that solution's.");
            *kind = 2;
        } else {
            ui.wrapped_label("Choose the problem it's proposed for, or a solution it follows.");
            ui.segmented(kind, &["Any", "Problems", "Solutions"]);
        }
        crate::widgets::text_field(ui, "Find an item", search, "Words in its name", false);
        let offered = link_choices(&list, id, have, *kind, search);
        if offered.is_empty() {
            ui.weak("No other items match.");
        }
        for choice in &offered {
            let label = format!("{}: {}", Kind::from_name(choice["kind"].as_str().unwrap_or_default()).map_or("Item", |k| k.label()), choice["name"].as_str().unwrap_or_default());
            if ui.push_id(("link", choice["id"].as_str().unwrap_or_default()), |ui| crate::widgets::icon_button(ui, kind_icon(choice["kind"].as_str().unwrap_or_default()), &label, "secondary")).clicked() {
                picked = choice["ownTag"].as_str().map(String::from);
            }
        }
    });
    if let Some(tag) = picked {
        page.tag(id, &tag, true);
        have.push(tag);
    }
    answer.stays_open()
}

fn quick_tags_ui(ui: &mut Ui, page: &mut TasksPage, tags: &mut Vec<String>, adding: &mut String) -> bool {
    let mut open = true;
    let answer = DialogForm::new("Quick Tags", &[crate::widgets::Action::icon("Save Quick Tags", "check", "success")]).width(560.0).show(ui, &mut open, |ui| {
        ui.wrapped_label("The tags offered as toggles on every item and on the dashboard, besides the status. Kept with the items, so everyone working on them has the same.");
        if let Some(at) = crate::pickers::chips(ui, "quick-tags", "tag", tags, |t| t.to_string()) {
            tags.remove(at);
        }
        let can_add = !adding.trim().is_empty();
        let (_, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::text_field(ui, "New quick tag", adding, "A word, such as urgent", false), &[crate::widgets::Action::icon("Add Tag", "plus", "secondary").enabled(can_add)]);
        if pressed[0].clicked() {
            let tag = taskproxy::services::tasks::items::normalize_tag(adding);
            if taskproxy::services::tasks::items::is_quick_tag(&tag) && !tags.contains(&tag) {
                tags.push(tag);
            }
            adding.clear();
        }
    });
    if answer.pressed == Some(0) {
        page.call("tasks_set_quick_tags", json!({ "scope": page.scope_name(), "tags": tags }), |r| Incoming::Changed(None, r, "Quick tags saved."));
        return false;
    }
    answer.stays_open()
}

fn names_of(list: &Value) -> String {
    list.as_array().into_iter().flatten().filter_map(|s| s["name"].as_str()).collect::<Vec<_>>().join(", ")
}

fn publish_ui(ui: &mut Ui, page: &mut TasksPage, id: &str, preview: &Option<Result<Value, String>>) -> bool {
    let mut open = true;
    let ready = matches!(preview, Some(Ok(_)));
    let answer = DialogForm::new("Publish Story", &[crate::widgets::Action::icon("Publish", "rocket", "success").enabled(ready)]).width(820.0).show(ui, &mut open, |ui| {
        match preview {
            None => {
                ui.weak("Writing the story…");
            }
            Some(Err(err)) => {
                crate::widgets::alert(ui, err, "danger", false);
            }
            Some(Ok(preview)) => {
                ui.wrapped_label("Publishing writes one story holding the problem and its solutions, and removes them and their tasks (git history keeps the problem's and solutions' files; tasks are private, so none of them is kept). Stories can't be edited.");
                ui.horizontal_wrapped(|ui| {
                    crate::widgets::badge(ui, "Implemented", "success");
                    ui.label(&names_of(&preview["implemented"]));
                });
                ui.horizontal_wrapped(|ui| {
                    crate::widgets::badge(ui, "Dropped", "tertiary");
                    let dropped = names_of(&preview["dropped"]);
                    ui.label(if dropped.is_empty() { "None" } else { &dropped });
                });
                crate::widgets::strong(ui, preview["story"]["name"].as_str().unwrap_or_default());
                crate::webui_md::markdown_ui(ui, &details_markdown(&preview["story"]));
            }
        }
    });
    if answer.pressed == Some(0) {
        page.chosen = None;
        page.item = None;
        page.draft = None;
        page.call("tasks_publish", json!({ "scope": page.scope_name(), "id": id }), |r| Incoming::Changed(None, r, "Published as a story: see Stories."));
        return false;
    }
    answer.stays_open()
}

/// The items checked, as `tasks_import` takes them, each solution with its problem's tag.
pub fn import_items(preview: &Value, checked: &[bool], problem_for: &BTreeMap<String, usize>) -> Vec<Value> {
    let problems = preview["problems"].as_array().cloned().unwrap_or_default();
    preview["items"]
        .as_array()
        .into_iter()
        .flatten()
        .zip(checked)
        .filter(|(_, on)| **on)
        .map(|(item, _)| {
            let mut tags = item["tags"].as_array().cloned().unwrap_or_default();
            if let Some(problem) = item["id"].as_str().and_then(|id| problem_for.get(id)).and_then(|at| problems.get(*at)) {
                tags.push(problem["ownTag"].clone());
            }
            json!({ "kind": item["kind"], "name": item["name"], "tags": tags, "fields": item["fields"] })
        })
        .collect()
}

fn import_ui(ui: &mut Ui, page: &mut TasksPage, import: &mut Import) -> bool {
    let (width, height) = room(ui, 860.0);
    let pages = crate::pickers::project_pages(&page.app);
    let (mut open, mut cancel, mut ask, mut save) = (true, false, false, false);
    Window::new("Import Pages").width(width).show(ui, &mut open, |ui| {
        let Some(preview) = import.preview.clone() else {
            ui.wrapped_label("Choose the project's pages to move over. Each ## or ### section becomes an item: Feature Ideas as Problems (Concept), Tasks as Solutions (Planned), Review as Solutions (In Review). The pages are kept.");
            ui.scroll_area_fitted("import-pages", height, |ui| {
                for (at, (label, _)) in IMPORT_PAGES.iter().enumerate() {
                    ui.add_space(6.0);
                    crate::widgets::strong(ui, label);
                    match import.chosen[at].clone() {
                        Some(route) => {
                            let title = pages.iter().find(|p| p.route == route).map(PageChoice::label).unwrap_or(route.clone());
                            if crate::pickers::chips(ui, &format!("import-{at}"), "book", &[route], |_| title.clone()).is_some() {
                                import.chosen[at] = None;
                            }
                        }
                        None => {
                            if let Some(route) = ui.push_id(("import-picker", at), |ui| import.pickers[at].ui(ui, &format!("Find the {}", label.to_lowercase()), &pages, &[])) {
                                import.chosen[at] = Some(route);
                            }
                        }
                    }
                }
            });
            if import.asking {
                ui.weak("Reading the pages…");
            }
            let ready = import.chosen.iter().any(Option::is_some) && !import.asking;
            let (back, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[crate::widgets::Action::icon("Preview", "eye", "primary").enabled(ready)]);
            cancel = back;
            ask = pressed[0].clicked() && ready;
            return;
        };
        match preview {
            Err(err) => {
                crate::widgets::alert(ui, &err, "danger", false);
                let (back, _) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Back"), &[]);
                if back {
                    import.preview = None;
                }
            }
            Ok(preview) => {
                let items = preview["items"].as_array().cloned().unwrap_or_default();
                let problems = preview["problems"].as_array().cloned().unwrap_or_default();
                match preview["ai"].as_str() {
                    Some("used") => ui.small("AI suggested each solution's problem: check them before importing."),
                    Some("off") => ui.small("Choose each solution's problem. Turn on AI for Tasks in Settings, AI, Use AI For to have them suggested."),
                    Some("nothing to link") => ui.small("There are no problems or no solutions to link."),
                    Some(err) => ui.small(&format!("AI couldn't suggest problems: {err}")),
                    None => ui.small(""),
                };
                let mut labels = vec![String::from("Choose its problem")];
                labels.extend(problems.iter().map(|p| format!("{}{}", p["name"].as_str().unwrap_or_default(), if p["kept"] == true { " (already kept)" } else { "" })));
                let shown: Vec<&str> = labels.iter().map(String::as_str).collect();
                ui.scroll_area_fitted("import-preview", height, |ui| {
                    for (at, item) in items.iter().enumerate() {
                        let id = item["id"].as_str().unwrap_or_default().to_string();
                        ui.push_id(("import-item", id.as_str()), |ui| {
                            ui.add_space(4.0);
                            let label = format!("{}: {}", item["kindLabel"].as_str().unwrap_or_default(), item["name"].as_str().unwrap_or_default());
                            if let Some(on) = import.checked.get_mut(at) {
                                ui.checkbox(on, &label);
                            }
                            if item["kind"] == "solution" && import.checked.get(at) == Some(&true) {
                                let mut chosen = import.problem_for.get(&id).map_or(0, |p| p + 1);
                                if ui.combo(&format!("Problem for {}", item["name"].as_str().unwrap_or_default()), &mut chosen, &shown).changed() {
                                    if chosen == 0 {
                                        import.problem_for.remove(&id);
                                    } else {
                                        import.problem_for.insert(id.clone(), chosen - 1);
                                    }
                                }
                            }
                        });
                    }
                });
                let count = import.checked.iter().filter(|c| **c).count();
                // Every solution belongs to a problem
                let unlinked = items.iter().enumerate().filter(|(at, item)| item["kind"] == "solution" && import.checked.get(*at) == Some(&true) && !import.problem_for.contains_key(item["id"].as_str().unwrap_or_default())).count();
                if unlinked > 0 {
                    ui.small(&format!("Choose the problem of each solution checked ({unlinked} to go): every Solution links to a Problem."));
                }
                let text = format!("Import {count} Item{}", if count == 1 { "" } else { "s" });
                let (back, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Back"), &[crate::widgets::Action::icon(&text, "upload", "success").enabled(count > 0 && unlinked == 0)]);
                if back {
                    import.preview = None;
                }
                save = pressed[0].clicked() && count > 0 && unlinked == 0;
            }
        }
    });
    if ask {
        import.asking = true;
        let pages = import.chosen.clone();
        let [feature_ideas, tasks, review] = pages.clone();
        page.call("tasks_import_preview", json!({ "pages": { "featureIdeas": feature_ideas, "tasks": tasks, "review": review } }), move |r| Incoming::Dialog(Reply::Import(pages, r)));
    }
    if save && let Some(Ok(preview)) = &import.preview {
        let items = import_items(preview, &import.checked, &import.problem_for);
        page.call("tasks_import", json!({ "items": items }), |r| Incoming::Changed(None, r, "Imported. The pages are kept."));
        return false;
    }
    open && !cancel
}
