//! The Tasks page's items (Problems, Solutions, Tasks and Stories), kept by the `taskproxy-items` store:
//!
//! - **Project items:** the open project's problems, solutions and stories in its `.taskproxy/data/`, one markdown file
//!   each, committed with it, and its tasks, private to the person, in an encrypted file in the app-local data folder
//!   (`project_files.rs`). The store is
//!   opened for the project open when first asked, and opened again when another project opens. Files changed on disk
//!   (a pull, a checkout, an agent) come through the project watcher (`project_watch`'s `project-files-changed`) into
//!   `reload_changed`, and the window is told (`tasks-changed`).
//! - **Computer items** (in no project): the same files kept in one encrypted file in the app-local data folder
//!   (`encrypted.rs`), synced between your computers when switched on, as synced variables are
//!   (`remote::variable_sync`'s `tasks` scope: directly computer to computer, a change made on both at once kept as a
//!   conflict to choose from).
//!
//! Commands read at View and change at Work. An edit is saved against the version it started from, so a file changed
//! on disk meanwhile comes back as a conflict showing both, never overwritten. A browser (or a remote screen) can't
//! set an item Done: only a person at the computer does (agents move finished work to In Review).

#[path = "tasks/encrypted.rs"]
mod encrypted;
#[path = "tasks/import.rs"]
mod import;
#[path = "tasks/project_files.rs"]
mod project_files;
#[path = "tasks/plugins.rs"]
pub(crate) mod plugins;
#[cfg(test)]
#[path = "tasks/tests.rs"]
mod tests;

pub use taskproxy_items as items;

pub(crate) use encrypted::EncryptedFiles;
use project_files::ProjectFiles;
pub use import::{ImportItem, ImportPages, tasks_import, tasks_import_preview};

use crate::prelude::*;
use serde_json::json;
use std::collections::BTreeSet;
use taskproxy_items::{StoryBlocker, Filter, Item, Kind, QUICK_TAGS_FILE, Status, Store, StoreError, Version, is_link_tag, normalize_tag, split_file_name};

/// What the window follows to read items again: `{scope, changed, removed}`.
pub const CHANGED: &str = "tasks-changed";
/// Where a project keeps its items, but for its tasks.
pub const DATA_DIR: &str = ".taskproxy/data";
/// The computer's items, in the app-local data folder.
pub(crate) const COMPUTER_FILE: &str = "computer-items.enc";

/// Which items a command is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The open project's.
    Project,
    /// This computer's, in no project.
    Computer,
}

impl Scope {
    /// `"computer"`, else the open project's.
    pub fn named(name: Option<&str>) -> Scope {
        if name == Some("computer") { Scope::Computer } else { Scope::Project }
    }

    pub fn name(self) -> &'static str {
        match self {
            Scope::Project => "project",
            Scope::Computer => "computer",
        }
    }
}

/// The open project's store.
struct OpenProject {
    root: PathBuf,
    files: ProjectFiles,
    store: Store,
    /// Private tasks kept for it at a folder that's gone, with how many.
    elsewhere: Vec<(String, usize)>,
}

/// The stores open: the open project's (with its folder) and the computer's (with sync's handle on its files).
#[derive(Default)]
pub(crate) struct TasksState {
    project: Mutex<Option<OpenProject>>,
    computer: Mutex<Option<(EncryptedFiles, Store)>>,
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn error(err: StoreError) -> String {
    err.to_string()
}

/// Refuses a change that would leave a solution or task with no problem to belong to: one changed that
/// has none, or one whose problem is removed or no longer one (see [`Store::left_unlinked`]).
pub(crate) fn require_links(store: &Store, changed: &[Item], removed: &[&str]) -> Result<(), String> {
    let left = store.left_unlinked(changed, removed);
    if left.is_empty() {
        return Ok(());
    }
    let mut names: Vec<String> = left.iter().take(3).map(|i| format!("{} \"{}\"", i.kind.label(), i.name)).collect();
    if left.len() > 3 {
        names.push(format!("{} more", left.len() - 3));
    }
    let list = match names.as_slice() {
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    };
    Err(format!("Every Solution links to a Problem and every Task to a Solution, and {list} would have none. Add the link first."))
}

fn open_root(app: &AppCtx) -> Result<PathBuf, String> {
    let path = app.try_state::<CurrentProject>().and_then(|p| p.lock().ok().map(|p| p.path.clone())).unwrap_or_default();
    if path.is_empty() { Err(String::from("Open a project to see its tasks.")) } else { Ok(PathBuf::from(path)) }
}

/// The computer's files, opened when first asked (sync's handle on them; the store shares it).
pub(crate) fn computer_files(app: &AppCtx) -> Result<EncryptedFiles, String> {
    with_store(app, Scope::Computer, |_| Ok(()))?;
    let held = app.state::<TasksState>().computer.lock().map_err(|e| e.to_string())?;
    held.as_ref().map(|(files, _)| files.clone()).ok_or_else(|| String::from("The computer's task items aren't open."))
}

/// Runs `work` on the open project's store and files, opening them when they aren't (or another project opened since).
fn with_project<T>(app: &AppCtx, work: impl FnOnce(&mut OpenProject) -> Result<T, String>) -> Result<T, String> {
    let state = app.state::<TasksState>();
    let root = open_root(app)?;
    let mut held = state.project.lock().map_err(|e| e.to_string())?;
    // (`.taskproxy` may be a link a repository brought, leading out of the project: asked each time, as a
    // checkout or pull can make it one after the store opened, and its writes would follow it)
    crate::common::ensure_inside_root(&root, &root.join(DATA_DIR))
        .map_err(|_| format!("{DATA_DIR} leads outside the project, so its tasks aren't read or written."))?;
    if held.as_ref().is_none_or(|open| open.root != root) {
        let data = crate::appdata::app_data_dir(app)?;
        let files = ProjectFiles::open(&data, &root)?;
        let store = Store::with_backend(files.clone()).map_err(|err| format!("The project's tasks can't be read: {err}"))?;
        let elsewhere = project_files::kept_elsewhere(&data, &files, &store);
        *held = Some(OpenProject { root, files, store, elsewhere });
    }
    work(held.as_mut().expect("opened"))
}

/// Runs `work` on a scope's store, opening it first when it isn't (or another project opened since).
pub(crate) fn with_store<T>(app: &AppCtx, scope: Scope, work: impl FnOnce(&mut Store) -> Result<T, String>) -> Result<T, String> {
    match scope {
        Scope::Project => with_project(app, |open| work(&mut open.store)),
        Scope::Computer => {
            let state = app.state::<TasksState>();
            let mut held = state.computer.lock().map_err(|e| e.to_string())?;
            if held.is_none() {
                let files = EncryptedFiles::load(crate::appdata::app_data_dir(app)?.join(COMPUTER_FILE))?;
                let store = Store::with_backend(files.clone()).map_err(|err| format!("The computer's task items can't be read: {err}"))?;
                *held = Some((files, store));
            }
            work(&mut held.as_mut().expect("opened").1)
        }
    }
}

/// Whether a file of the computer's syncs between computers: an item's, or the quick tags.
pub(crate) fn syncs(name: &str) -> bool {
    split_file_name(name).is_some() || name == QUICK_TAGS_FILE
}

/// Tells the window (and browsers) a scope's items changed.
fn changed(app: &AppCtx, scope: Scope, ids: &[String], removed: &[String]) {
    crate::events::send(app, CHANGED, json!({ "scope": scope.name(), "changed": ids, "removed": removed }));
}

/// Taken before changing a scope's items and given to `after`: while held, sync can't compare the computer's items. (An
/// exchange with another computer ending between a change and its comparison took the item's older text for the one to
/// keep and wrote it over the change, 2026-12-13.)
async fn hold(app: &AppCtx, scope: Scope) -> Option<crate::remote::variable_sync::Working<'_>> {
    match scope {
        Scope::Computer => Some(crate::remote::variable_sync::hold(app).await),
        Scope::Project => None,
    }
}

/// After a change: the window told, and the computer's items compared for sync, still `held` from before the change.
async fn after(app: &AppCtx, scope: Scope, ids: &[String], removed: &[String], held: Option<crate::remote::variable_sync::Working<'_>>) {
    changed(app, scope, ids, removed);
    if let Some(working) = held {
        crate::remote::variable_sync::tasks_edited(app, working).await;
    }
}

// ----- Items as the window reads them -----

fn version_text(version: Option<Version>) -> Option<String> {
    version.map(|v| format!("{:016x}", v.0))
}

fn version_of(text: Option<&str>) -> Result<Option<Version>, String> {
    text.filter(|t| !t.is_empty())
        .map(|t| u64::from_str_radix(t, 16).map(Version).map_err(|_| format!("{t} isn't an item's version")))
        .transpose()
}

/// An item as it is, without what the store knows of it: its kind, name, tags, order, times and fields.
pub fn plain(item: &Item) -> Value {
    json!({
        "id": item.id,
        "kind": item.kind.name(),
        "kindLabel": item.kind.label(),
        "name": item.name,
        "tags": item.tags,
        "order": item.order,
        "created": item.created,
        "updated": item.updated,
        "fields": item.fields.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect::<Vec<_>>(),
        "status": item.status().map(Status::tag),
        "statusLabel": item.status().map(Status::label),
        "quick": item.quick_tags().collect::<Vec<_>>(),
        "ownTag": item.own_tag(),
        "markdown": item.to_markdown(),
    })
}

fn brief(item: &Item) -> Value {
    json!({
        "id": item.id,
        "kind": item.kind.name(),
        "kindLabel": item.kind.label(),
        "name": item.name,
        "ownTag": item.own_tag(),
        "status": item.status().map(Status::tag),
        "statusLabel": item.status().map(Status::label),
        "tags": item.tags.iter().filter(|t| Status::from_tag(t).is_none()).collect::<Vec<_>>(),
    })
}

/// An item as the dashboard shows it: `plain`, its version, the items it links to (each link tag with the item it
/// names, when one does), the items linked to it, a problem's solutions and a solution's problems, and whether a
/// problem can be published.
fn shown(store: &Store, item: &Item) -> Value {
    let mut out = plain(item);
    out["version"] = json!(version_text(store.version(&item.id)));
    let links: Vec<Value> = item
        .tags
        .iter()
        .filter(|t| is_link_tag(t))
        .map(|tag| {
            let named = store.tagged(tag).into_iter().find(|other| other.id != item.id && other.own_tag() == *tag);
            json!({ "tag": tag, "item": named.map(brief) })
        })
        .collect();
    out["links"] = json!(links);
    out["linked"] = json!(store.linked_to(&item.id).into_iter().map(brief).collect::<Vec<_>>());
    out["solutions"] = json!(store.solutions_of(&item.id).into_iter().map(brief).collect::<Vec<_>>());
    out["tasks"] = json!(if item.kind == Kind::Solution { store.tasks_of(&item.id).into_iter().map(brief).collect::<Vec<_>>() } else { Vec::new() });
    out["problems"] = json!(store.problems_of(&item.id).into_iter().map(brief).collect::<Vec<_>>());
    out["publishable"] = json!(item.kind == Kind::Problem && store.publishable(&item.id));
    out["needsLink"] = json!(store.lacks_link(item));
    // A task's place: each solution it's work on, with that solution's problems and all its tasks in order
    out["context"] = json!(if item.kind == Kind::Task { task_context(store, item) } else { Vec::new() });
    // What's left before a problem becomes a story: its own, or for a solution or task, each of its problems'
    out["story"] = if item.kind == Kind::Problem { story_of(store, item) } else { Value::Null };
    out["stories"] = json!(if item.kind.needs_link() { problems_above(store, item).into_iter().map(|p| story_of(store, p)).collect::<Vec<_>>() } else { Vec::new() });
    out
}

/// `brief`, with the item's Summary.
fn brief_summary(item: &Item) -> Value {
    let mut out = brief(item);
    out["summary"] = json!(item.field("Summary").unwrap_or_default());
    out
}

/// For a task: each solution it's work on (with its Summary), that solution's problems (with theirs), and the
/// solution's tasks in order, this one among them.
fn task_context(store: &Store, task: &Item) -> Vec<Value> {
    store
        .links_of(&task.id)
        .into_iter()
        .filter(|s| s.kind == Kind::Solution)
        .map(|s| {
            json!({
                "solution": brief_summary(s),
                "problems": store.problems_of(&s.id).into_iter().map(brief_summary).collect::<Vec<_>>(),
                "tasks": store.tasks_of(&s.id).into_iter().map(brief).collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// The problems an item is under: a solution's own, a task's through its solutions.
fn problems_above<'a>(store: &'a Store, item: &Item) -> Vec<&'a Item> {
    let mut problems: Vec<&Item> = Vec::new();
    let solutions: Vec<&Item> = if item.kind == Kind::Task { store.links_of(&item.id).into_iter().filter(|i| i.kind == Kind::Solution).collect() } else { vec![] };
    let mut found: Vec<&Item> = if item.kind == Kind::Solution { store.problems_of(&item.id) } else { Vec::new() };
    for s in solutions {
        found.extend(store.problems_of(&s.id));
    }
    for p in found {
        if !problems.iter().any(|q| q.id == p.id) {
            problems.push(p);
        }
    }
    problems
}

/// What stands between a problem and its story: `{problem, ready, blockers: [{why, item}]}`, each blocker said as
/// what to do about it.
fn story_of(store: &Store, problem: &Item) -> Value {
    let blockers: Vec<Value> = store
        .story_blockers(&problem.id)
        .into_iter()
        .map(|b| match b {
            StoryBlocker::NoSolutions => json!({ "why": "It has no solutions yet: add the solution that solves it.", "item": null }),
            StoryBlocker::Unfinished(s) => {
                let now = s.status().map_or(String::from("has no status"), |st| format!("is {}", st.label()));
                json!({ "why": format!("{} {now}: it needs to be Done or Cancelled.", s.name), "item": brief(&s) })
            }
            StoryBlocker::LinkedOnlyHere(i) => json!({ "why": format!("{} {} would be left without what it belongs to: link it elsewhere first.", i.kind.label(), i.name), "item": brief(&i) }),
        })
        .collect();
    json!({ "problem": brief(problem), "ready": blockers.is_empty(), "blockers": blockers })
}

/// The dashboard's filter as the window sends it: kinds by name, statuses by tag or label, quick tags and other tags.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FilterArg {
    pub kinds: Vec<String>,
    pub statuses: Vec<String>,
    pub quick: Vec<String>,
    pub tags: Vec<String>,
}

impl FilterArg {
    pub fn filter(&self) -> Filter {
        Filter {
            kinds: self.kinds.iter().filter_map(|k| Kind::from_name(k)).filter(|k| *k != Kind::Story).collect(),
            statuses: self
                .statuses
                .iter()
                .filter_map(|s| Status::from_tag(s).or_else(|| Status::ALL.into_iter().find(|a| a.label().eq_ignore_ascii_case(s))))
                .collect(),
            quick: self.quick.iter().map(|t| normalize_tag(t)).filter(|t| !t.is_empty()).collect(),
            tags: self.tags.iter().map(|t| normalize_tag(t)).filter(|t| !t.is_empty()).collect(),
        }
    }
}

/// Every tag the items carry that a filter can be set to: link and other tags, not statuses or quick tags (those have
/// their own toggles), each once, in order.
fn known_tags(store: &Store) -> Vec<String> {
    let quick = store.quick_tags();
    let mut tags: BTreeSet<String> = BTreeSet::new();
    for item in store.items() {
        if item.kind != Kind::Story {
            tags.insert(item.own_tag());
        }
        for tag in &item.tags {
            if Status::from_tag(tag).is_none() && !quick.contains(tag) {
                tags.insert(tag.clone());
            }
        }
    }
    tags.into_iter().collect()
}

/// The dashboard: the items the filter shows, in order, the quick tags offered, every tag to filter by, every item
/// that can be linked to (`choices`), how many stories there are, and files that couldn't be read.
///
/// A project's also say how many tasks are still files in its folder (`inFolder`), and the tasks kept for it where its
/// folder was before (`elsewhere`: `[{path, tasks}]`).
pub fn tasks_list(app: &AppCtx, scope: Scope, filter: FilterArg) -> Result<Value, String> {
    let (in_folder, elsewhere) = match scope {
        Scope::Computer => (0, Vec::new()),
        Scope::Project => with_project(app, |open| Ok((open.files.in_folder().map_err(|err| err.to_string())?.len(), open.elsewhere.clone())))?,
    };
    with_store(app, scope, |store| {
        let filter = filter.filter();
        let items: Vec<Value> = store.list(&filter).into_iter().map(|item| shown(store, item)).collect();
        let choices: Vec<Value> = store.items().into_iter().filter(|i| i.kind != Kind::Story).map(brief).collect();
        let problems: Vec<Value> = store.problems().map(|(file, why)| json!({ "file": file, "why": why })).collect();
        Ok(json!({
            "scope": scope.name(),
            "items": items,
            "quickTags": store.quick_tags(),
            "tags": known_tags(store),
            "choices": choices,
            "stories": store.of_kind(Kind::Story).len(),
            "unreadable": problems,
            "inherits": filter.inherited_tags(),
            "inFolder": in_folder,
            "elsewhere": elsewhere.iter().map(|(path, tasks)| json!({ "path": path, "tasks": tasks })).collect::<Vec<_>>(),
        }))
    })
}

/// One item, as the dashboard shows it, with its kind's fields and the question each asks.
pub fn tasks_get(app: &AppCtx, scope: Scope, id: &str) -> Result<Value, String> {
    with_store(app, scope, |store| {
        let item = store.get(id).ok_or_else(|| format!("No item {id}"))?;
        let mut out = shown(store, item);
        out["questions"] = json!(item.kind.fields().iter().map(|f| json!({ "name": f.name, "question": f.question })).collect::<Vec<_>>());
        Ok(out)
    })
}

/// A field's text, as the window sends it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FieldArg {
    pub name: String,
    pub value: String,
}

/// An edit of an item, as the window sends it: what's given replaces what the item has.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ItemEdit {
    pub id: String,
    pub kind: Option<String>,
    pub name: Option<String>,
    pub tags: Option<Vec<String>>,
    pub fields: Option<Vec<FieldArg>>,
}

/// `item` with `edit` applied. A kind changed keeps every field: those the new kind lacks go into its first field,
/// each under its own heading.
fn edited(mut item: Item, edit: &ItemEdit) -> Result<Item, String> {
    if let Some(name) = &edit.name {
        if name.trim().is_empty() {
            return Err(String::from("An item needs a name."));
        }
        item.name = name.trim().to_string();
    }
    if let Some(tags) = &edit.tags {
        item.tags.clear();
        for tag in tags {
            item.add_tag(tag);
        }
    }
    if let Some(fields) = &edit.fields {
        for field in fields {
            if !item.set_field(&field.name, &field.value) {
                return Err(format!("A {} has no field {}.", item.kind.label(), field.name));
            }
        }
    }
    if let Some(kind) = edit.kind.as_deref() {
        let kind = Kind::from_name(kind).ok_or_else(|| format!("There's no kind of item '{kind}'."))?;
        if kind == Kind::Story {
            return Err(String::from("Stories are made only by publishing a problem."));
        }
        if kind != item.kind {
            let old = std::mem::take(&mut item.fields);
            item.kind = kind;
            let mut moved = Vec::new();
            for (name, value) in old {
                if !item.set_field(&name, &value) {
                    moved.push(format!("### {name}\n\n{value}"));
                }
            }
            if !moved.is_empty() {
                let first = kind.fields()[0].name;
                let mut text = item.field(first).unwrap_or_default().to_string();
                for part in moved {
                    if !text.is_empty() {
                        text.push_str("\n\n");
                    }
                    text.push_str(&part);
                }
                item.set_field(first, &text);
            }
        }
    }
    Ok(item)
}

/// Refuses a status on a problem: where it stands is its solutions'.
fn check_status_kind(item: &Item) -> Result<(), String> {
    if item.kind == Kind::Problem && item.status().is_some() {
        return Err(format!("A {} has no status: its solutions carry it. Propose a solution (Concept), or choose one (Planned).", item.kind.label()));
    }
    Ok(())
}

/// The flow's defaults (a problem is defined, solutions are proposed for it, one is chosen, and tasks
/// track the work on it): a new solution starts as a Concept and a new task as Planned, a problem carries
/// no status, and a task carries only its solution's tag (its problem is the solution's).
fn follow_flow(item: &mut Item, new: bool) {
    if !item.kind.has_status() {
        item.set_status(None);
    } else if new && item.status().is_none() {
        item.set_status(Some(if item.kind == Kind::Solution { Status::Concept } else { Status::Planned }));
    }
    if item.kind == Kind::Task {
        // A task belongs to its solution alone: its problem is the solution's, never tagged on the task
        item.tags.retain(|t| !t.starts_with("problem:"));
    }
}

/// Refuses Done set from a browser or a remote screen: only a person at the computer sets it (an agent moves
/// finished work to In Review).
fn check_done(from_browser: bool, before: Option<&Item>, after: &Item) -> Result<(), String> {
    let was = before.and_then(Item::status);
    if from_browser && after.status() == Some(Status::Done) && was != Some(Status::Done) {
        return Err(String::from("Only a person at the computer sets an item Done. Set it In Review with what to check."));
    }
    Ok(())
}

/// Saves an item and moves its own tag on the items linked to it when its name or kind changed, so links follow.
/// Returns the ids changed.
fn save_following_links(store: &mut Store, item: Item, base: Option<Version>, old_tag: Option<String>) -> Result<Vec<String>, StoreError> {
    let new_tag = item.own_tag();
    let id = item.id.clone();
    let mut followers: Vec<Item> = Vec::new();
    if let Some(old_tag) = old_tag.filter(|old| *old != new_tag) {
        followers = store.tagged(&old_tag).into_iter().filter(|i| i.id != id && !i.kind.is_read_only() && i.tags.contains(&old_tag)).cloned().collect();
        for other in &mut followers {
            other.remove_tag(&old_tag);
            other.add_tag(&new_tag);
        }
    }
    let changed: Vec<Item> = std::iter::once(item.clone()).chain(followers.iter().cloned()).collect();
    require_links(store, &changed, &[]).map_err(StoreError::Invalid)?;
    store.save_based_on(item, base)?;
    let mut ids = vec![id];
    for other in followers {
        ids.push(other.id.clone());
        store.save(other)?;
    }
    Ok(ids)
}

/// Saves an edit made from `base` (the version the window read). Answers `{saved: item}`, or `{conflict: {mine,
/// theirs, theirsVersion}}` when the file changed on disk meanwhile: nothing is written then, and saving again with
/// `theirsVersion` as the base keeps the edit.
pub async fn tasks_save(app: &AppCtx, scope: Scope, edit: ItemEdit, base: Option<String>, from_browser: bool) -> Result<Value, String> {
    let base = version_of(base.as_deref())?;
    let held = hold(app, scope).await;
    let answer = with_store(app, scope, |store| {
        let stored = store.get(&edit.id).cloned();
        let start = match (&stored, edit.kind.as_deref().and_then(Kind::from_name)) {
            (Some(item), _) => item.clone(),
            // (Its file gone meanwhile and kept anyway, from a conflict's Keep Mine)
            (None, Some(kind)) => Item::new(edit.id.clone(), kind, edit.name.clone().unwrap_or_default()),
            (None, None) => return Err(format!("No item {}", edit.id)),
        };
        let mut item = edited(start, &edit)?;
        if edit.tags.is_some() {
            check_status_kind(&item)?;
        }
        follow_flow(&mut item, false);
        check_done(from_browser, stored.as_ref(), &item)?;
        if stored.as_ref() == Some(&item) {
            return Ok((json!({ "saved": shown(store, &item) }), Vec::new()));
        }
        item.updated = now();
        if item.created.is_empty() {
            item.created = item.updated.clone();
        }
        let old_tag = stored.as_ref().map(Item::own_tag);
        match save_following_links(store, item.clone(), base, old_tag) {
            Ok(ids) => {
                let saved = store.get(&item.id).map(|i| shown(store, i)).unwrap_or(Value::Null);
                Ok((json!({ "saved": saved }), ids))
            }
            Err(StoreError::Conflict(conflict)) => Ok((
                json!({ "conflict": {
                    "mine": plain(&conflict.mine),
                    "theirs": conflict.theirs.as_ref().map(plain),
                    "theirsVersion": version_text(conflict.theirs_version),
                } }),
                Vec::new(),
            )),
            Err(err) => Err(error(err)),
        }
    })?;
    if !answer.1.is_empty() {
        after(app, scope, &answer.1, &[], held).await;
    }
    Ok(answer.0)
}

/// Makes and saves a new item named `name`, with the tags of the filter it was made under (so a solution made while
/// looking at a problem is linked to it). The item, as the dashboard shows it.
pub async fn tasks_new(app: &AppCtx, scope: Scope, kind: &str, name: &str, filter: FilterArg, from_browser: bool) -> Result<Value, String> {
    let kind = Kind::from_name(kind).ok_or_else(|| format!("There's no kind of item '{kind}'."))?;
    if kind == Kind::Story {
        return Err(String::from("Stories are made only by publishing a problem."));
    }
    if name.trim().is_empty() {
        return Err(String::from("An item needs a name."));
    }
    let held = hold(app, scope).await;
    let item = with_store(app, scope, |store| {
        let mut item = store.new_item(kind, name, &filter.filter().inherited_tags(), &now());
        follow_flow(&mut item, true);
        check_done(from_browser, None, &item)?;
        require_links(store, std::slice::from_ref(&item), &[])?;
        store.save_based_on(item.clone(), None).map_err(error)?;
        Ok(shown(store, store.get(&item.id).unwrap_or(&item)))
    })?;
    let id = item["id"].as_str().unwrap_or_default().to_string();
    after(app, scope, &[id], &[], held).await;
    Ok(item)
}

/// Chooses a proposed solution: it becomes Planned (unless it's further along already), and the other solutions still
/// proposed (Concept, or with no status) for the same problems are Cancelled. The ids changed.
pub async fn tasks_choose_solution(app: &AppCtx, scope: Scope, id: &str) -> Result<Value, String> {
    let held = hold(app, scope).await;
    let changed = with_store(app, scope, |store| {
        let chosen = store.get(id).cloned().ok_or_else(|| format!("No item {id}"))?;
        if chosen.kind != Kind::Solution {
            return Err(format!("{} isn't a solution.", chosen.name));
        }
        let proposed = |i: &Item| matches!(i.status(), None | Some(Status::Concept));
        let mut others: Vec<Item> = Vec::new();
        for target in chosen.tags.iter().filter(|t| t.starts_with("problem:")) {
            for other in store.tagged(target) {
                if other.kind == Kind::Solution && other.id != chosen.id && proposed(other) && !others.iter().any(|o| o.id == other.id) {
                    others.push(other.clone());
                }
            }
        }
        let stamp = now();
        let mut changed = Vec::new();
        if proposed(&chosen) {
            let mut planned = chosen.clone();
            planned.set_status(Some(Status::Planned));
            planned.updated = stamp.clone();
            store.save(planned).map_err(error)?;
            changed.push(chosen.id.clone());
        }
        for mut other in others {
            other.set_status(Some(Status::Cancelled));
            other.updated = stamp.clone();
            changed.push(other.id.clone());
            store.save(other).map_err(error)?;
        }
        Ok(changed)
    })?;
    after(app, scope, &changed, &[], held).await;
    Ok(json!({ "changed": changed }))
}

/// Removes an item's file.
pub async fn tasks_delete(app: &AppCtx, scope: Scope, id: &str) -> Result<Value, String> {
    let held = hold(app, scope).await;
    let item = with_store(app, scope, |store| {
        require_links(store, &[], &[id])?;
        store.delete(id).map_err(error)
    })?;
    if scope == Scope::Project {
        plugins::add_gone(app, std::slice::from_ref(&item), "deleted", None);
    }
    after(app, scope, &[], std::slice::from_ref(&item.id), held).await;
    Ok(json!({ "deleted": item.id }))
}

/// Moves an item between two others (by id; none for the start or end), writing only its file. Its new sort key.
pub async fn tasks_move(app: &AppCtx, scope: Scope, id: &str, above: Option<String>, below: Option<String>) -> Result<Value, String> {
    let held = hold(app, scope).await;
    let order = with_store(app, scope, |store| store.move_between(id, above.as_deref(), below.as_deref()).map_err(error))?;
    after(app, scope, &[id.to_string()], &[], held).await;
    Ok(json!({ "order": order }))
}

/// Sets (`on`) or removes a tag on an item, as a chip's click does: a status tag replaces any other. A browser can't
/// set Done.
pub async fn tasks_tag(app: &AppCtx, scope: Scope, id: &str, tag: &str, on: bool, from_browser: bool) -> Result<Value, String> {
    let tag = normalize_tag(tag);
    if tag.is_empty() {
        return Err(String::from("That isn't a tag."));
    }
    let held = hold(app, scope).await;
    let answer = with_store(app, scope, |store| {
        let before = store.get(id).cloned().ok_or_else(|| format!("No item {id}"))?;
        let mut item = before.clone();
        if on { item.add_tag(&tag) } else { item.remove_tag(&tag) };
        check_status_kind(&item)?;
        follow_flow(&mut item, false);
        check_done(from_browser, Some(&before), &item)?;
        if item == before {
            return Ok((shown(store, &before), false));
        }
        require_links(store, std::slice::from_ref(&item), &[])?;
        item.updated = now();
        store.save(item).map_err(error)?;
        let saved = store.get(id).map(|i| shown(store, i)).unwrap_or(Value::Null);
        Ok((saved, true))
    })?;
    if answer.1 {
        after(app, scope, &[id.to_string()], &[], held).await;
    }
    Ok(answer.0)
}

/// Moves the open project's tasks that are files in its folder to the person's private ones. How many moved.
pub async fn tasks_make_private(app: &AppCtx) -> Result<Value, String> {
    let moved = with_project(app, |open| {
        let moved = open.files.make_private();
        // (Read again either way: some may have moved before one failed)
        open.store.reload_all().map_err(|err| err.to_string())?;
        moved
    });
    changed(app, Scope::Project, &[], &[]);
    Ok(json!({ "moved": moved?.len() }))
}

/// Gives the open project the private tasks kept for it when its folder was at `from`, one of those its list offers.
/// How many it took.
pub async fn tasks_take(app: &AppCtx, from: &str) -> Result<Value, String> {
    let data = crate::appdata::app_data_dir(app)?;
    let taken = with_project(app, |open| {
        if !open.elsewhere.iter().any(|(path, _)| path == from) {
            return Err(format!("No tasks of this project are kept for {from}."));
        }
        let taken = open.files.take_from(&data, from)?;
        open.store.reload_all().map_err(|err| err.to_string())?;
        open.elsewhere.clear();
        Ok(taken)
    })?;
    changed(app, Scope::Project, &[], &[]);
    Ok(json!({ "moved": taken.len() }))
}

/// The quick tags the dashboard offers.
pub fn tasks_quick_tags(app: &AppCtx, scope: Scope) -> Result<Value, String> {
    with_store(app, scope, |store| Ok(json!(store.quick_tags())))
}

/// Sets the quick tags offered (plain words, each once). The set kept.
pub async fn tasks_set_quick_tags(app: &AppCtx, scope: Scope, tags: Vec<String>) -> Result<Value, String> {
    let held = hold(app, scope).await;
    let kept = with_store(app, scope, |store| {
        store.set_quick_tags(&tags).map_err(|err| err.to_string())?;
        Ok(store.quick_tags())
    })?;
    after(app, scope, &[], &[], held).await;
    Ok(json!(kept))
}

/// What publishing a problem would write: the story, and the solutions it lists as Implemented and Dropped.
pub fn tasks_story_preview(app: &AppCtx, scope: Scope, id: &str) -> Result<Value, String> {
    with_store(app, scope, |store| {
        let story = store.story_preview(id, &now()).map_err(error)?;
        let solutions = store.solutions_of(id);
        let of = |status: Status| solutions.iter().filter(|s| s.status() == Some(status)).map(|s| brief(s)).collect::<Vec<_>>();
        Ok(json!({ "story": plain(&story), "implemented": of(Status::Done), "dropped": of(Status::Cancelled) }))
    })
}

/// Publishes a problem: writes its story and removes the problem, its solutions and their tasks. The story.
pub async fn tasks_publish(app: &AppCtx, scope: Scope, id: &str) -> Result<Value, String> {
    let held = hold(app, scope).await;
    let (story, parts) = with_store(app, scope, |store| {
        let parts: Vec<Item> = store.story_parts(id).into_iter().chain(store.get(id)).cloned().collect();
        let gone: Vec<&str> = parts.iter().map(|item| item.id.as_str()).chain([id]).collect();
        require_links(store, &[], &gone)?;
        let story = store.publish(id, &now()).map_err(error)?;
        Ok((plain(&story), parts))
    })?;
    if scope == Scope::Project {
        plugins::add_gone(app, &parts, "published", None);
    }
    let removed: Vec<String> = parts.into_iter().map(|item| item.id).collect();
    let story_id = story["id"].as_str().unwrap_or_default().to_string();
    after(app, scope, &[story_id], &removed, held).await;
    Ok(story)
}

/// The stories whose name or text holds `search` (all for none), in order.
pub fn tasks_stories(app: &AppCtx, scope: Scope, search: &str) -> Result<Value, String> {
    with_store(app, scope, |store| Ok(json!(store.stories(search).into_iter().map(plain).collect::<Vec<_>>())))
}

/// Every saved project's items the filter shows, and the computer's, read off the window's thread: `{projects:
/// [{name, path, open, items, error?}], computer: {items, error?}}`.
pub async fn tasks_all_projects(app: &AppCtx, filter: FilterArg) -> Result<Value, String> {
    let projects: Vec<(String, String)> = app.state::<SharedProjects>().lock().map_err(|e| e.to_string())?.iter().map(|p| (p.name.clone(), p.path.clone())).collect();
    let open = app.state::<CurrentProject>().lock().map(|p| p.path.clone()).unwrap_or_default();
    let shown_filter = filter.filter();
    let data = crate::appdata::app_data_dir(app)?;
    let listed = task::spawn_blocking({
        let filter = shown_filter.clone();
        move || {
            projects
                .into_iter()
                .map(|(name, path)| {
                    let dir = Path::new(&path).join(DATA_DIR);
                    // (As the open project's are: never through a `.taskproxy` that's a link out of the project)
                    let read = if crate::common::ensure_inside_root(Path::new(&path), &dir).is_err() {
                        Err(format!("{DATA_DIR} leads outside the project, so its tasks aren't read."))
                    } else {
                        ProjectFiles::open(&data, Path::new(&path)).and_then(|files| Store::with_backend(files).map_err(|err| err.to_string()))
                    };
                    match read {
                        Ok(store) => json!({ "name": name, "path": path, "open": path == open, "items": store.list(&filter).into_iter().map(|i| shown(&store, i)).collect::<Vec<_>>() }),
                        Err(err) => json!({ "name": name, "path": path, "open": path == open, "items": [], "error": err }),
                    }
                })
                .collect::<Vec<Value>>()
        }
    })
    .await
    .map_err(|err| err.to_string())?;
    let computer = match with_store(app, Scope::Computer, |store| Ok(store.list(&shown_filter).into_iter().map(|i| shown(store, i)).collect::<Vec<_>>())) {
        Ok(items) => json!({ "items": items }),
        Err(err) => json!({ "items": [], "error": err }),
    };
    Ok(json!({ "projects": listed, "computer": computer }))
}

/// Reads again the open project's item files the watcher says changed, and tells the window.
fn files_changed(app: &AppCtx, root: &str, files: &[String]) {
    let paths: Vec<&String> = files.iter().filter(|f| f.starts_with(&format!("{DATA_DIR}/"))).collect();
    if paths.is_empty() {
        return;
    }
    let reloaded = (|| {
        let state = app.try_state::<TasksState>()?;
        let mut held = state.project.lock().ok()?;
        let OpenProject { root: at, store, .. } = held.as_mut()?;
        if at.to_string_lossy().replace('\\', "/") != root {
            return None;
        }
        let at = at.clone();
        store.reload_changed(paths.iter().map(|p| at.join(p))).ok()
    })();
    if let Some(found) = reloaded
        && (!found.changed.is_empty() || !found.removed.is_empty() || found.quick_tags)
    {
        changed(app, Scope::Project, &found.changed, &found.removed);
    }
}

/// Follows the project watcher, so files changed on disk (a pull, a checkout, an agent) are read again.
pub(crate) fn watch(app: &AppCtx) {
    let me = app.clone();
    crate::events::listen(app, move |event, payload| {
        if event != super::project_watch::CHANGED {
            return;
        }
        let root = payload["root"].as_str().unwrap_or_default();
        let files: Vec<String> = payload["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect();
        files_changed(&me, root, &files);
    });
}

/// Applies items another computer synced: each file written or removed (only item files and the quick tags), then
/// the computer's store reads them again and the window is told.
pub(crate) fn apply_synced(app: &AppCtx, files: &EncryptedFiles, apply: &[(String, Option<String>)]) -> Result<(), String> {
    let apply: Vec<(String, Option<String>)> = apply.iter().filter(|(name, _)| syncs(name)).cloned().collect();
    if apply.is_empty() {
        return Ok(());
    }
    files.change(&apply).map_err(|err| format!("The computer's task items couldn't be saved: {err}"))?;
    let found = with_store(app, Scope::Computer, |store| store.reload_names(apply.iter().map(|(name, _)| name.clone())).map_err(|e| e.to_string()))?;
    changed(app, Scope::Computer, &found.changed, &found.removed);
    Ok(())
}
