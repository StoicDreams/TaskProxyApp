//! Tasks (`/tasks`): the project's Problems, Solutions and Tasks, one type at a time, and its Stories apart, kept by
//! the services' item store (`taskproxy::services::tasks`: the project's `.taskproxy/data/`, or this computer's
//! encrypted items).
//!
//! - **The dashboard:** toggles by type, status, quick tag and any tag decide what the list shows (kept per project in
//!   `_tasksFilter`); the list is in priority order, dragged to reorder (or Alt+Up/Down on a row); each entry shows its
//!   type, status, quick tags and links. New Item (a dialog) gets the toggles' tags.
//! - **The item chosen** opens beside the list on its Details (every field with content, read-only), with a tab per
//!   field asking its question, status and quick tags as toggle chips, and links added by choosing an item. Save sends
//!   the edit with the version it started from: a file changed on disk meanwhile comes back as a conflict showing
//!   both, to choose from.
//! - **Scope:** This Project, This Computer (synced with your other computers when switched on, conflicts shown to
//!   choose from), or Every Project (read only). Kept per project in `_tasksScope`.
//! - **Stories:** listed apart and searchable; a problem whose solutions are all Done or Cancelled is published from
//!   its Details (Publish Story).
//! - **Import:** the project's Feature Ideas, Tasks and Review pages, chosen with the page picker, previewed with AI's
//!   suggested problem for each solution as a choice, then saved. Dialogs are `tasks_dialogs.rs`.

#[path = "tasks_dialogs.rs"]
mod dialogs;

use crate::kept_tab::KeptTab;
use fabric_ui::{CursorIcon, Rect, Role, Sense, Ui, vec2};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::tasks::items::{Kind, Status, is_quick_tag};

/// What the Tasks screen says about how work moves through it, above its tabs.
pub(crate) const HOW_TITLE: &str = "How work moves through Tasks";
pub(crate) const HOW_IT_WORKS: &str = "1. **Define the problem.** A problem is anything that needs solving: something people struggle with, or a feature or goal the project should reach.
2. **Propose solutions.** Add each idea as a solution to the problem. Research them, compare them, and prototype them if that helps, then choose the one to build. Choosing it cancels the others.
3. **Track the work in tasks.** Whoever works on the chosen solution adds tasks for what they're doing, and keeps them up to date as the work goes.

In a project shared by several people, anyone can add and update problems and solutions. Tasks belong to the person doing the work: only they see, add and update them. A task records work someone is doing; it isn't a way to assign work to someone.";

/// The scopes, as the switch names them, and as kept and sent.
pub const SCOPES: [(&str, &str); 3] = [("This Project", "project"), ("This Computer", "computer"), ("Every Project", "all")];
/// The page's tabs.
pub const TABS: [&str; 2] = ["Dashboard", "Stories"];
/// The kinds on the dashboard (Stories are apart).
pub const LISTED: [Kind; 3] = [Kind::Problem, Kind::Solution, Kind::Task];
const FILTER_KEY: &str = "_tasksFilter";
const SCOPE_KEY: &str = "_tasksScope";

/// A kind's icon (Web UI's).
pub fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "problem" => "bullseye",
        "solution" => "lightbulb",
        "task" => "clipboard-check",
        _ => "book-open",
    }
}

/// The Web UI colour a status is shown in.
pub fn status_theme(tag: &str) -> &'static str {
    match Status::from_tag(tag) {
        Some(Status::Concept) => "secondary",
        Some(Status::Planned) => "info",
        Some(Status::InProgress) => "primary",
        Some(Status::QaReady | Status::InReview) => "warning",
        Some(Status::Done) => "success",
        Some(Status::Cancelled) | None => "tertiary",
    }
}

fn quick_theme(tag: &str) -> &'static str {
    match tag {
        "bug" => "danger",
        "blocked" => "warning",
        _ => "tertiary",
    }
}

/// The dashboard's toggles, as kept and sent (`tasks::FilterArg`).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Toggles {
    pub kinds: Vec<String>,
    pub statuses: Vec<String>,
    pub quick: Vec<String>,
    pub tags: Vec<String>,
}

impl Toggles {
    /// The one type shown (Problems when none or another is kept).
    pub fn shown(&self) -> Kind {
        self.kinds.first().and_then(|k| Kind::from_name(k)).filter(|k| LISTED.contains(k)).unwrap_or(Kind::Problem)
    }

    /// As the dashboard asks with them: one type shown, and only the statuses that type has.
    pub fn settled(mut self) -> Toggles {
        let kind = self.shown();
        self.kinds = vec![kind.name().to_string()];
        let offered: Vec<String> = statuses_for(kind).iter().map(|s| s.tag()).collect();
        self.statuses.retain(|s| offered.contains(s));
        self
    }

    /// Nothing narrows the type shown: no status, quick tag or other tag chosen.
    pub fn narrows(&self) -> bool {
        !(self.statuses.is_empty() && self.quick.is_empty() && self.tags.is_empty())
    }

    fn flip(list: &mut Vec<String>, value: &str) {
        match list.iter().position(|v| v == value) {
            Some(at) => {
                list.remove(at);
            }
            None => list.push(value.to_string()),
        }
    }
}

/// An item's fields as markdown: each with content under its `##` heading.
pub fn details_markdown(item: &Value) -> String {
    fields_markdown(&fields_of(item))
}

fn fields_of(item: &Value) -> Vec<(String, String)> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    item["fields"].as_array().into_iter().flatten().map(|f| (text(&f["name"]), text(&f["value"]))).collect()
}

/// Fields (their names and text) as markdown, each under its `##` heading.
fn fields_markdown(fields: &[(String, String)]) -> String {
    fields.iter().map(|(name, value)| format!("## {name}\n\n{value}")).collect::<Vec<_>>().join("\n\n")
}

/// The field holding task number `task` of `fields` drawn as one markdown (`fields_markdown`), and its text with that
/// task ticked or unticked.
fn toggle_field_task(fields: &[(String, String)], task: usize) -> Option<(String, String)> {
    let mut with = fields.to_vec();
    fields.iter().enumerate().find_map(|(at, (name, value))| {
        let cell = std::cell::RefCell::new(&mut with);
        let toggled = fabric_ui::widgets::toggle_task_read(value, task, |text| {
            let mut with = cell.borrow_mut();
            with[at].1 = text.to_string();
            crate::page_media::tasks(&fields_markdown(&with))
        });
        with[at].1.clone_from(value);
        toggled.map(|text| (name.clone(), text))
    })
}

fn field_of(item: &Value, name: &str) -> String {
    item["fields"].as_array().into_iter().flatten().find(|f| f["name"] == name).and_then(|f| f["value"].as_str()).unwrap_or_default().to_string()
}

/// The edit of the item chosen: each field's text as typed, and the version it started from.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub id: String,
    pub base: Option<String>,
    pub fields: BTreeMap<String, String>,
    /// What each field held when the edit started.
    pub was: BTreeMap<String, String>,
}

impl Draft {
    fn of(item: &Value) -> Draft {
        let fields: BTreeMap<String, String> = item["questions"].as_array().into_iter().flatten().filter_map(|q| q["name"].as_str()).map(|name| (name.to_string(), field_of(item, name))).collect();
        Draft { id: item["id"].as_str().unwrap_or_default().to_string(), base: item["version"].as_str().map(String::from), was: fields.clone(), fields }
    }

    pub fn changed(&self) -> bool {
        self.fields != self.was
    }
}

pub(crate) enum Incoming {
    /// The list, for the ask it answers (by its number: only the last asked is taken).
    Listed(u64, Result<Value, String>),
    /// Every project's items, for the ask it answers (numbered as `Listed`'s).
    All(u64, Result<Value, String>),
    /// The plugins syncing the project, and how each goes.
    Syncs(Result<Value, String>),
    /// An item read, for the ask it answers, and its id.
    Item(u64, String, Result<Value, String>),
    Stories(u64, Result<Value, String>),
    /// A save of the item `id`, with the fields it sent (none for a name or type), and its answer (a conflict's with
    /// the item sent as its `sent`, to send again with Keep Mine).
    Saved(String, Option<BTreeMap<String, String>>, Result<Value, String>),
    /// A change made (new, tag, move, link, delete, publish, import): the item to choose after (with the scope it's
    /// in), and what to say.
    Changed(Option<(usize, String)>, Result<Value, String>, &'static str),
    Sync(Result<Value, String>),
    Dialog(dialogs::Reply),
    /// A choice kept in the project's data (nothing to do).
    Kept,
}

/// A row dragged to reorder, by item id.
#[derive(Clone, Debug)]
struct Moving(String);

/// What's asked about before the changes to the item chosen are let go: another item chosen (None: none), or another
/// scope.
#[derive(Clone, Debug, PartialEq)]
pub enum Leave {
    Item(Option<String>),
    Scope(usize),
}

pub struct TasksPage {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    /// Set by `tasks-changed` and `sync-changed`: read again.
    stale: Arc<AtomicBool>,
    project: Option<String>,
    pub scope: usize,
    pub tab: usize,
    tab_kept: KeptTab,
    pub field_tab: usize,
    field_tab_kept: KeptTab,
    pub toggles: Toggles,
    /// The list asked for (its scope and toggles), and its answer.
    asked: Option<String>,
    /// Every ask for the list, an item or the stories is numbered, and an answer is taken only when it's newer than the
    /// last of its kind taken (2026-12-09: answers land in any order, and an older read landing after a newer one
    /// showed what had changed since, or rebuilt an item's edit from before its save), and no older than its floor:
    /// the first ask for the scope, toggles or search asked last, or the item's save.
    /// (Not only the last asked: under a stream of changes each answer had been asked again before it landed, and
    /// none was ever taken, 2026-12-09)
    asks: u64,
    list_taken: u64,
    list_floor: u64,
    /// What the list was last asked for (its scope and toggles), kept when `asked` is cleared to read it again.
    list_key: String,
    item_taken: u64,
    item_floor: u64,
    stories_taken: u64,
    stories_floor: u64,
    stories_key: String,
    /// (Shared, not copied: the page is drawn from it every frame)
    pub list: Option<Result<Rc<Value>, String>>,
    pub all: Option<Result<Rc<Value>, String>>,
    pub chosen: Option<String>,
    pub item: Option<Result<Value, String>>,
    pub draft: Option<Draft>,
    pub conflict: Option<Value>,
    pub story_search: String,
    stories_asked: Option<String>,
    pub stories: Option<Result<Rc<Value>, String>>,
    pub story_chosen: Option<String>,
    pub sync: Option<Result<Value, String>>,
    /// The plugins syncing the project, as last read, and whether to read them again.
    syncs: Vec<Value>,
    syncs_stale: Arc<AtomicBool>,
    /// A plugin's page to open.
    pub open_page: Option<String>,
    pub note: Option<(String, &'static str)>,
    pub dialog: Option<dialogs::Dialog>,
    confirm_delete: Option<String>,
    /// Make Tasks Private asked about: how many tasks.
    confirm_private: Option<u64>,
    /// Another item or scope asked for while the item chosen has changes that aren't saved: asked first.
    pub leave: Option<Leave>,
    saving: bool,
    /// The item (by its id) and its fields as last ticked in its details, while the save that sends them is on its way:
    /// ticked again meanwhile, it's saved again, and nothing says it has changes that aren't saved.
    ticking: Option<(String, BTreeMap<String, String>)>,
    /// The pane to bring forward while the list and the item can't both show: the item once one is chosen.
    reveal: Option<fabric_ui::widgets::SplitPane>,
    /// The story's pane to show once one is chosen (when narrow, one pane at a time).
    story_reveal: Option<fabric_ui::widgets::SplitPane>,
}

impl Drop for TasksPage {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl TasksPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> TasksPage {
        let stale = Arc::new(AtomicBool::new(false));
        let syncs_stale = Arc::new(AtomicBool::new(true));
        let listener = {
            let (stale, syncs_stale, wake) = (stale.clone(), syncs_stale.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, _| {
                if event == taskproxy::services::tasks::CHANGED || event == "sync-changed" {
                    stale.store(true, Ordering::SeqCst);
                    wake();
                } else if event == taskproxy::plugins::sync::CHANGED || event == "plugins-changed" {
                    syncs_stale.store(true, Ordering::SeqCst);
                    wake();
                }
            })
        };
        TasksPage {
            listener,
            app,
            wake,
            inbox: Arc::default(),
            stale,
            project: None,
            scope: 0,
            tab: 0,
            tab_kept: KeptTab::new("_tasksTab"),
            field_tab: 0,
            field_tab_kept: KeptTab::new("_tasksFieldTab"),
            toggles: Toggles::default(),
            asked: None,
            asks: 0,
            list_taken: 0,
            list_floor: 0,
            list_key: String::new(),
            item_taken: 0,
            item_floor: 0,
            stories_taken: 0,
            stories_floor: 0,
            stories_key: String::new(),
            list: None,
            all: None,
            chosen: None,
            item: None,
            draft: None,
            conflict: None,
            story_search: String::new(),
            stories_asked: None,
            stories: None,
            story_chosen: None,
            sync: None,
            syncs: Vec::new(),
            syncs_stale,
            open_page: None,
            note: None,
            dialog: None,
            confirm_delete: None,
            confirm_private: None,
            leave: None,
            saving: false,
            ticking: None,
            reveal: None,
            story_reveal: None,
        }
    }

    pub(crate) fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    /// The scope sent with commands: the dashboard's, or the project's for Every Project (whose items are read only).
    pub fn scope_name(&self) -> &'static str {
        SCOPES[self.scope.min(1)].1
    }

    fn every_project(&self) -> bool {
        self.scope == 2
    }

    /// Keeps a value in the open project's data.
    fn keep(&self, key: &str, value: Value) {
        let Some((id, _)) = taskproxy::shell_view::project_variables(&self.app) else { return };
        self.call("patch_project_data", json!({ "id": id, "patch": { "set": { key: value } }, "screen": "tasks" }), |_| Incoming::Kept);
    }

    fn load(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project == self.project {
            return;
        }
        self.project = project;
        self.asked = None;
        // (Another project's: what was asked in the one before is no answer to this)
        self.list_key.clear();
        self.stories_key.clear();
        self.list = None;
        self.all = None;
        self.chosen = None;
        self.item = None;
        self.draft = None;
        self.conflict = None;
        self.stories = None;
        self.stories_asked = None;
        self.story_chosen = None;
        self.dialog = None;
        // (A Delete asked about in the project before is that one's: Yes here would delete this one's with its id)
        self.confirm_delete = None;
        self.confirm_private = None;
        self.syncs.clear();
        self.syncs_stale.store(true, Ordering::SeqCst);
        self.leave = None;
        // (Its alert was the project before's: alerts stay with the project they're for)
        self.note = None;
        self.reveal = Some(fabric_ui::widgets::SplitPane::First);
        // What was chosen last time in this project
        let kept = |key: &str| taskproxy::shell_view::project_value(&self.app, key).map(|(_, v)| v);
        self.scope = kept(SCOPE_KEY).and_then(|v| v.as_str().and_then(|s| SCOPES.iter().position(|(_, k)| *k == s))).unwrap_or(0);
        self.toggles = kept(FILTER_KEY).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    }

    /// Asks for what the page shows when it isn't asked for yet, or changed since.
    fn ask(&mut self) {
        let stale = self.stale.swap(false, Ordering::SeqCst);
        if stale {
            self.asked = None;
            self.stories_asked = None;
            self.sync = None;
            if let Some(id) = self.chosen.clone() {
                self.ask_item(&id);
            }
        }
        self.toggles = self.toggles.clone().settled();
        let key = format!("{}|{}", self.scope, serde_json::to_string(&self.toggles).unwrap_or_default());
        if self.asked.as_deref() != Some(key.as_str()) {
            let number = self.next_ask();
            // (Read for other toggles or another scope: what was asked before is no answer to this)
            if self.list_key != key {
                self.list_floor = number;
                self.list_key = key.clone();
            }
            self.asked = Some(key);
            if self.every_project() {
                self.call("tasks_all_projects", json!({ "filter": self.toggles }), move |r| Incoming::All(number, r));
            } else {
                self.call("tasks_list", json!({ "scope": self.scope_name(), "filter": self.toggles }), move |r| Incoming::Listed(number, r));
            }
        }
        if self.tab == 1 && !self.every_project() {
            let key = format!("{}|{}", self.scope, self.story_search.trim());
            if self.stories_asked.as_deref() != Some(key.as_str()) {
                let number = self.next_ask();
                if self.stories_key != key {
                    self.stories_floor = number;
                    self.stories_key = key.clone();
                }
                self.stories_asked = Some(key);
                self.call("tasks_stories", json!({ "scope": self.scope_name(), "search": self.story_search.trim() }), move |r| Incoming::Stories(number, r));
            }
        }
        if self.project.is_some() && self.syncs_stale.swap(false, Ordering::SeqCst) {
            self.call("plugin_syncs", json!({}), Incoming::Syncs);
        }
        if self.scope == 1 && self.sync.is_none() && !crate::remote_screens::is_remote() {
            self.sync = Some(Ok(Value::Null));
            self.call("sync_status", json!({}), Incoming::Sync);
        }
    }

    fn ask_item(&mut self, id: &str) {
        let id = id.to_string();
        let number = self.next_ask();
        self.call("tasks_get", json!({ "scope": self.scope_name(), "id": id.clone() }), move |r| Incoming::Item(number, id, r));
    }

    /// Whether the list's answer to ask `number` is taken: newer than the last taken, and asked for what's asked now.
    fn list_takes(&mut self, number: u64) -> bool {
        let takes = number > self.list_taken && number >= self.list_floor && self.asked.is_some();
        if takes {
            self.list_taken = number;
        }
        takes
    }

    /// A new ask's number.
    fn next_ask(&mut self) -> u64 {
        self.asks += 1;
        self.asks
    }

    /// Chooses an item (None: none), reading it.
    pub fn choose(&mut self, id: Option<String>) {
        if self.chosen == id {
            return;
        }
        self.chosen = id.clone();
        self.reveal = Some(if id.is_some() { fabric_ui::widgets::SplitPane::Second } else { fabric_ui::widgets::SplitPane::First });
        self.item = None;
        self.draft = None;
        self.conflict = None;
        if let Some(id) = id.filter(|_| !self.every_project()) {
            self.ask_item(&id);
        }
    }

    /// Whether the item chosen has changes that aren't saved.
    pub fn unsaved(&self) -> bool {
        self.draft.as_ref().is_some_and(|d| self.chosen.as_deref() == Some(d.id.as_str()) && d.changed())
    }

    /// Chooses an item as the person asked (a row, a link): with changes to the one chosen not saved, asked first
    /// (they were dropped without a word).
    pub fn pick(&mut self, id: Option<String>) {
        if self.chosen == id {
            return;
        }
        if self.unsaved() {
            self.leave = Some(Leave::Item(id));
        } else {
            self.choose(id);
        }
    }

    /// Shows another scope (kept for the project), its lists read anew: what the scope before showed is no list of
    /// this one's (2026-12-10: its items showed, dragged and offered New Item's links until the answer came).
    fn set_scope(&mut self, scope: usize) {
        if scope == self.scope {
            return;
        }
        self.keep(SCOPE_KEY, json!(SCOPES[scope.min(SCOPES.len() - 1)].1));
        self.scope = scope;
        self.asked = None;
        self.stories_asked = None;
        self.sync = None;
        self.list = None;
        self.all = None;
        self.stories = None;
        self.story_chosen = None;
        self.choose(None);
    }

    /// The answer to Unsaved Changes: Discard Changes goes on to what was asked for; Keep Editing stays.
    pub fn answer_leave(&mut self, discard: bool) {
        let Some(leave) = self.leave.take() else { return };
        if !discard {
            return;
        }
        self.draft = None;
        match leave {
            Leave::Item(id) => self.choose(id),
            Leave::Scope(scope) => self.set_scope(scope),
        }
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                // (Only the answer to what was asked last: an older one, for toggles since changed or read before a
                // change, arriving after it would show items as they no longer are)
                Incoming::Listed(number, result) => {
                    if self.list_takes(number) {
                        self.list = Some(result.map(Rc::new));
                    }
                }
                Incoming::All(number, result) => {
                    if self.list_takes(number) {
                        self.all = Some(result.map(Rc::new));
                    }
                }
                Incoming::Item(number, id, result) => {
                    if number > self.item_taken && number >= self.item_floor && self.chosen.as_deref() == Some(id.as_str()) {
                        self.item_taken = number;
                        // (An edit going on keeps its text, and its version: saving it shows any change made since)
                        let editing = self.draft.as_ref().is_some_and(|d| d.id == id && d.changed());
                        if let (Ok(item), false) = (&result, editing) {
                            self.draft = Some(Draft::of(item));
                        }
                        if result.as_ref().is_err() && self.list.is_some() {
                            // (Gone: deleted, published, or read again from disk without it)
                            self.chosen = None;
                            self.draft = None;
                        } else {
                            self.item = Some(result);
                        }
                    }
                }
                Incoming::Stories(number, result) => {
                    if number > self.stories_taken && number >= self.stories_floor && self.stories_asked.is_some() {
                        self.stories_taken = number;
                        self.stories = Some(result.map(Rc::new));
                    }
                }
                Incoming::Saved(id, sent, result) => {
                    self.saving = false;
                    let ticking = self.ticking.take();
                    // (Another item chosen meanwhile keeps showing: the answer is only said)
                    let shown = self.chosen.as_deref() == Some(id.as_str());
                    match result {
                        Ok(answer) if answer["conflict"].is_object() && shown => self.conflict = Some(answer["conflict"].clone()),
                        Ok(answer) if answer["conflict"].is_object() => {
                            self.note = Some((String::from("It wasn't saved: its file changed on disk meanwhile."), "warning"));
                        }
                        Ok(answer) => {
                            if shown {
                                self.saved(&id, sent.as_ref(), &answer["saved"]);
                            }
                            self.asked = None;
                            // (A task ticked says nothing; one ticked since goes now, on the file as it is saved)
                            match self.draft.clone().filter(|d| shown && d.changed() && ticking.as_ref().is_some_and(|t| is_ticked(t, d))) {
                                Some(draft) => {
                                    self.ticking = ticking;
                                    let base = draft.base.clone();
                                    self.save(&draft, base);
                                }
                                None if ticking.is_some() => {}
                                None => self.note = Some((String::from("Saved."), "success")),
                            }
                        }
                        Err(err) => self.note = Some((format!("It couldn't be saved: {err}"), "danger")),
                    }
                }
                Incoming::Changed(choose, result, said) => match result {
                    Ok(_) => {
                        self.asked = None;
                        self.stories_asked = None;
                        // (An item made in a scope left since isn't one of this scope's to choose)
                        if let Some((_, id)) = choose.filter(|(scope, _)| *scope == self.scope) {
                            if self.unsaved() {
                                self.leave = Some(Leave::Item(Some(id)));
                            } else {
                                self.chosen = None;
                                self.choose(Some(id));
                            }
                        } else if let Some(id) = self.chosen.clone() {
                            self.ask_item(&id);
                        }
                        if !said.is_empty() {
                            self.note = Some((said.to_string(), "success"));
                        }
                    }
                    Err(err) => self.note = Some((err, "danger")),
                },
                Incoming::Sync(result) => self.sync = Some(result),
                Incoming::Syncs(result) => self.syncs = result.ok().and_then(|list| list.as_array().cloned()).unwrap_or_default(),
                Incoming::Kept => {}
                Incoming::Dialog(reply) => {
                    if let Some(dialog) = self.dialog.as_mut() {
                        dialog.receive(reply);
                    }
                }
            }
        }
    }

    /// The item chosen as saved, keeping what was typed into it since the save was sent (or, for a name or type,
    /// what was typed and not saved yet) as an edit still to save. Read again when its type changed, since its
    /// fields and their questions did.
    fn saved(&mut self, id: &str, sent: Option<&BTreeMap<String, String>>, saved: &Value) {
        let was = self.item.as_ref().and_then(|i| i.as_ref().ok());
        let same_kind = was.is_some_and(|was| was["kind"] == saved["kind"]);
        let mut with_questions = saved.clone();
        if let Some(was) = was.filter(|_| same_kind) {
            with_questions["questions"] = was["questions"].clone();
        }
        // (A read of it asked before the save answers with the item as it was: it's left)
        self.item_floor = self.next_ask();
        let mut draft = Draft::of(&with_questions);
        if let Some(typed) = self.draft.as_ref().filter(|d| same_kind && d.id == id && sent.map_or(d.changed(), |sent| d.fields != *sent)) {
            draft.fields = typed.fields.clone();
        }
        self.conflict = None;
        self.draft = Some(draft);
        self.item = Some(Ok(with_questions));
        if !same_kind {
            self.ask_item(id);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load();
        self.receive();
        self.ask();
        self.header_ui(ui);
        ui.collapsing_with_id("tasks-how", HOW_TITLE, true, |ui| {
            crate::webui_md::markdown_ui(ui, HOW_IT_WORKS);
        });
        if self.project.is_none() && self.scope == 0 {
            ui.wrapped_label("Open a project to see its tasks, or switch to This Computer for your own.");
        }
        self.dialogs_ui(ui);
        // The scope, then the tabs
        let mut scope = self.scope;
        crate::layout::toolbar(
            ui,
            |ui| {
                let names: Vec<&str> = SCOPES.iter().map(|(n, _)| *n).collect();
                ui.segmented(&mut scope, &names);
            },
            &[],
        );
        if scope != self.scope {
            if self.unsaved() {
                self.leave = Some(Leave::Scope(scope));
            } else {
                self.set_scope(scope);
            }
        }
        if !self.every_project() {
            let mut tab = self.tab;
            if self.tab_kept.tabs(ui, &self.app, &mut tab, &TABS) && tab != self.tab {
                self.tab = tab;
            }
        }
        if self.scope == 1 && !crate::remote_screens::is_remote() {
            self.sync_ui(ui);
        }
        if self.scope == 0 {
            self.syncs_ui(ui);
        }
        if self.tab == 1 && !self.every_project() {
            self.stories_ui(ui);
            return;
        }
        if self.every_project() {
            // (Every project's items run long: scrolled under the header)
            let me = &mut *self;
            crate::layout::page_scroll_area(ui, "tasks-every-project", |ui| me.every_project_ui(ui));
            return;
        }
        self.dashboard_ui(ui);
    }

    /// "Tasks" with Import Pages and New Item at its right (on the dashboard of a scope that can be added to), then
    /// what an action just said.
    fn header_ui(&mut self, ui: &mut Ui) {
        let shown = self.tab == 0 && !self.every_project() && matches!(self.list, Some(Ok(_)));
        let mut actions = Vec::new();
        if shown {
            if self.scope == 0 {
                actions.push(crate::widgets::Action::icon("Import Pages", "upload", "secondary"));
            }
            actions.push(crate::widgets::Action::icon("New Item", "plus", "success"));
        }
        let pressed = crate::layout::screen_header(ui, "Tasks", Some("Define a problem, propose solutions, choose one, then track its tasks."), &actions);
        if shown {
            if self.scope == 0 && pressed[0].clicked() {
                self.dialog = Some(dialogs::Dialog::import(&self.app));
            }
            if pressed.last().is_some_and(|p| p.clicked())
                && let Some(Ok(list)) = &self.list
            {
                self.dialog = Some(dialogs::Dialog::new_item(list, Kind::Problem, None));
            }
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
    }

    /// Switching the computer's items' sync, and the conflicts to choose from.
    fn sync_ui(&mut self, ui: &mut Ui) {
        let Some(Ok(status)) = self.sync.clone() else { return };
        if status.is_null() {
            return;
        }
        let mut on = status["tasks"]["on"].as_bool().unwrap_or(false);
        let computers = status["computers"].as_array().map_or(0, Vec::len);
        crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, None, |ui| {
            if ui.toggle(&mut on, "Sync with your other computers").changed() {
                self.call("sync_set", json!({ "scope": "tasks", "name": null, "on": on }), Incoming::Sync);
            }
            if computers == 0 {
                ui.small("No computer is approved for sync yet: approve one in Tools, Account, under Remote Connections.");
            } else if let Some(by) = status["tasks"]["last"]["by"].as_str() {
                ui.small(&format!("Last change from {by}."));
            }
            for conflict in status["tasks"]["conflicts"].as_array().into_iter().flatten() {
                let file = conflict["file"].as_str().unwrap_or_default().to_string();
                ui.add_space(4.0);
                crate::widgets::alert(ui, "Changed on two computers at once: choose which to keep.", "warning", false);
                for (at, choice) in conflict["choices"].as_array().into_iter().flatten().enumerate() {
                    let name = choice["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("(deleted)");
                    let by = choice["by"].as_str().unwrap_or_default();
                    let label = format!("Keep {name} from {by}");
                    if ui.push_id((&file, at), |ui| crate::widgets::icon_button(ui, "check", &label, if at == 0 { "secondary" } else { "primary" })).clicked() {
                        self.call("sync_resolve", json!({ "scope": "tasks", "env": "", "name": file.clone(), "choice": at }), Incoming::Sync);
                    }
                }
            }
        });
    }

    /// How each plugin that syncs the project goes: what it last said, its page about it, and Sync Now.
    fn syncs_ui(&mut self, ui: &mut Ui) {
        for sync in self.syncs.clone() {
            let text = |name: &str| sync[name].as_str().unwrap_or_default();
            let (id, name, running) = (text("id").to_string(), text("name"), sync["running"] == true);
            let (label, variant) = match text("state") {
                _ if running => ("Syncing…", "info"),
                "synced" => ("In Sync", "success"),
                "paused" => ("Paused", "warning"),
                "setup" => ("Not Connected", "secondary"),
                "" => ("Waiting", "secondary"),
                _ => ("Needs You", "warning"),
            };
            ui.push_id(("plugin-sync", &id), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.wrapped_label(name);
                    crate::widgets::badge(ui, label, variant);
                    if !text("text").is_empty() {
                        ui.wrapped_label(text("text"));
                    }
                    if let Some(page) = sync["page"].as_str()
                        && crate::widgets::icon_button(ui, text("icon"), &format!("Open {name}"), "secondary").clicked()
                    {
                        self.open_page = Some(crate::plugin_page::page_url(&id, page, &sync["params"].as_object().cloned().unwrap_or_default()));
                    }
                    if !running && text("state") != "setup" && crate::widgets::icon_button(ui, "refresh", "Sync Now", "primary").clicked() {
                        self.call("plugin_sync_now", json!({ "id": id }), |r| match r {
                            Ok(_) => Incoming::Kept,
                            Err(err) => Incoming::Changed(None, Err(err), ""),
                        });
                    }
                });
            });
        }
    }

    /// A project's tasks that aren't private yet, being files in its folder, or that are kept for it where its folder
    /// was before, each with the button that makes them so.
    fn private_ui(&mut self, ui: &mut Ui, list: &Value) {
        let tasks = |count: u64| if count == 1 { String::from("1 task") } else { format!("{count} tasks") };
        let in_folder = list["inFolder"].as_u64().unwrap_or(0);
        if in_folder > 0 {
            let (is, its) = if in_folder == 1 { ("is a file", "it's") } else { ("are files", "they're") };
            crate::widgets::alert(
                ui,
                &format!("{} {is} in this project's {}, so {its} committed with it for everyone to see. New tasks are private to you.", tasks(in_folder), taskproxy::services::tasks::DATA_DIR),
                "warning",
                false,
            );
            if crate::widgets::icon_button(ui, "lock", "Make Tasks Private", "primary").clicked() {
                self.confirm_private = Some(in_folder);
            }
        }
        for kept in list["elsewhere"].as_array().into_iter().flatten() {
            let (path, count) = (kept["path"].as_str().unwrap_or_default().to_string(), kept["tasks"].as_u64().unwrap_or(0));
            crate::widgets::alert(ui, &format!("{} of this project's solutions {} kept for {path}, a folder that's gone.", tasks(count), if count == 1 { "is" } else { "are" }), "info", false);
            if ui.push_id(&path, |ui| crate::widgets::icon_button(ui, "download", "Use Them Here", "primary")).clicked() {
                self.call("tasks_take", json!({ "from": path }), |r| Incoming::Changed(None, r, "The tasks are in this project now."));
            }
        }
    }

    /// The toggles deciding what the list shows, each in a box of its own, side by side: the type shown (one at a
    /// time), its statuses, quick tags (and editing which there are), and any other tag chosen from the items'.
    fn toggles_ui(&mut self, ui: &mut Ui, list: &Value) {
        use crate::layout::{Chip, chip_toggles};
        let mut next = self.toggles.clone().settled();
        let shown = next.shown();
        let statuses = statuses_for(shown);
        let quick: Vec<String> = list["quickTags"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect();
        let editable = !self.every_project();
        let names = tag_names(list);
        let offered: Vec<String> = list["tags"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).filter(|t| !next.tags.contains(t)).collect();
        let mut edit = false;
        crate::layout::boxes(ui, "filters", 4, |at, ui| match at {
            0 => crate::widgets::small(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    crate::widgets::row_label(ui, "Show");
                    let labels: Vec<String> = LISTED.iter().map(|k| format!("{}s", k.label())).collect();
                    let shown_labels: Vec<&str> = labels.iter().map(String::as_str).collect();
                    let mut chosen = LISTED.iter().position(|k| *k == shown).unwrap_or(0);
                    if ui.segmented(&mut chosen, &shown_labels).changed() {
                        next.kinds = vec![LISTED[chosen].name().to_string()];
                        next = next.clone().settled();
                    }
                });
            }),
            1 if statuses.is_empty() => crate::widgets::small(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    crate::widgets::row_label(ui, "Status");
                    ui.weak("Problems have none: their solutions do");
                });
            }),
            1 => {
                let access: Vec<String> = statuses.iter().map(|s| format!("Show {}", s.label())).collect();
                let chips: Vec<Chip> = statuses.iter().zip(&access).map(|(s, a)| Chip::new(s.label(), next.statuses.contains(&s.tag())).named(a)).collect();
                if let (Some(c), _) = chip_toggles(ui, Some("Status"), &chips, |_| {}) {
                    Toggles::flip(&mut next.statuses, &statuses[c].tag());
                }
            }
            2 => {
                let access: Vec<String> = quick.iter().map(|t| format!("Show {t}")).collect();
                let chips: Vec<Chip> = quick.iter().zip(&access).map(|(t, a)| Chip::new(t, next.quick.contains(t)).named(a)).collect();
                let (clicked, editing) = chip_toggles(ui, Some("Tags"), &chips, |ui| editable && crate::widgets::icon_button(ui, "tags", "Quick Tags", "secondary").clicked());
                if let Some(c) = clicked {
                    Toggles::flip(&mut next.quick, &quick[c]);
                }
                edit |= editing;
            }
            _ => {
                // Other tags: those chosen as removable chips, and the rest offered in a list beside them
                let name = |t: &str| names.get(t).cloned().unwrap_or_else(|| t.to_string());
                crate::widgets::small(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        crate::widgets::row_label(ui, "Tagged");
                        let mut removed = None;
                        for (at, tag) in next.tags.iter().enumerate() {
                            if ui.push_id(("tag-filter", at), |ui| crate::pickers::chip(ui, "tag", &name(tag))) {
                                removed = Some(at);
                            }
                        }
                        if let Some(at) = removed {
                            next.tags.remove(at);
                        }
                        if !offered.is_empty() {
                            let mut labels = vec![String::from("Any tag")];
                            labels.extend(offered.iter().map(|t| name(t)));
                            let shown: Vec<&str> = labels.iter().map(String::as_str).collect();
                            let mut at = 0;
                            let width = ui.available_width().clamp(120.0, 240.0);
                            if crate::widgets::themed_combo(ui, "Show only items tagged", "", width, &mut at, &shown).changed() && at > 0 {
                                next.tags.push(offered[at - 1].clone());
                            }
                        }
                    });
                });
            }
        });
        if edit {
            self.dialog = Some(dialogs::Dialog::quick_tags(quick.clone()));
        }
        if next != self.toggles {
            self.toggles = next;
            self.keep(FILTER_KEY, json!(self.toggles));
        }
    }

    fn dashboard_ui(&mut self, ui: &mut Ui) {
        let list = match &self.list {
            None => {
                ui.weak("Reading the items…");
                return;
            }
            Some(Err(err)) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            Some(Ok(list)) => list.clone(),
        };
        self.private_ui(ui, &list);
        self.toggles_ui(ui, &list);
        for unreadable in list["unreadable"].as_array().into_iter().flatten() {
            crate::widgets::alert(ui, &format!("{} can't be read: {}", unreadable["file"].as_str().unwrap_or_default(), unreadable["why"].as_str().unwrap_or_default()), "warning", false);
        }
        let items = list["items"].as_array().map(Vec::as_slice).unwrap_or_default();
        ui.add_space(crate::layout::ROW_GAP);
        // The list beside the item chosen; one at a time when narrow, the item once one is chosen
        let reveal = self.reveal.take();
        let me = std::cell::RefCell::new(&mut *self);
        crate::layout::list_detail(
            ui,
            "tasks-split",
            crate::layout::ListDetail::new("Items and the item chosen", ("Items", "Item")),
            reveal,
            |ui| ui.scroll_area("tasks-list", f32::INFINITY, |ui| me.borrow_mut().list_ui(ui, items)),
            |ui| crate::layout::scroll_clear_of_help(ui, "tasks-item", f32::INFINITY, |ui| me.borrow_mut().item_ui(ui, &list)),
        );
    }

    /// The list, in order, each row draggable to reorder.
    fn list_ui(&mut self, ui: &mut Ui, items: &[Value]) {
        if items.is_empty() {
            if self.toggles.narrows() {
                ui.weak("No items match the toggles.");
            } else if crate::layout::empty_state(ui, "No items yet", "Items are the problems people have, the solutions proposed for them, and the tasks of the work on the one chosen, kept in priority order with the project.", Some(crate::widgets::Action::icon("New Item", "plus", "success"))) {
                let list = self.list.clone().and_then(Result::ok).unwrap_or_default();
                self.dialog = Some(dialogs::Dialog::new_item(&list, Kind::Problem, None));
            }
            return;
        }
        let mut moved: Option<(String, Option<String>, Option<String>)> = None;
        let mut chosen = None;
        let dragging = ui.drag_payload::<Moving>().map(|m| m.0.clone());
        for (at, item) in items.iter().enumerate() {
            let id = item["id"].as_str().unwrap_or_default().to_string();
            // (Only those near what's in view are drawn: a project can have thousands)
            let picked = self.chosen.as_deref() == Some(id.as_str());
            let Some(r) = ui.near_view(("task", id.as_str()), None, picked || dragging.as_deref() == Some(id.as_str()), |ui| row_ui(ui, item, picked)) else { continue };
            if r.clicked() {
                chosen = Some(id.clone());
            }
            if dragging.as_deref() == Some(id.as_str()) {
                let dim = ui.theme().panel_bg.alpha(0.6);
                ui.paint_rect(r.rect, dim, 0.0);
            }
            if ui.drag_source(&r, Moving(id.clone())) {
                let name = item["name"].as_str().unwrap_or_default().to_string();
                let icon = kind_icon(item["kind"].as_str().unwrap_or_default());
                ui.drag_ghost(|ui| {
                    let size = ui.theme().text_size;
                    let rect = ui.allocate(vec2(size, size));
                    let color = ui.theme().text;
                    crate::icons::paint(ui, icon, rect, color);
                    ui.label(&name);
                });
            }
            let neighbour = |at: Option<usize>| at.and_then(|at| items.get(at)).and_then(|i| i["id"].as_str()).map(String::from);
            if ui.drag_hovering::<Moving>(r.rect)
                && let Some(p) = ui.pointer()
            {
                let before = p.y < r.rect.center().y;
                let y = if before { r.rect.min.y } else { r.rect.max.y };
                let theme = ui.theme().clone();
                let color = theme.named_color("info").unwrap_or(theme.accent);
                ui.paint_dashed_stroke(Rect::from_min_max(vec2(r.rect.min.x + 4.0, y - 1.0), vec2(r.rect.max.x - 4.0, y + 1.0)), color, 0.0, 1.0);
                if let Some(Moving(from)) = ui.drop_target_unmarked::<Moving>(r.rect)
                    && from != id
                {
                    let (above, below) = if before { (neighbour(at.checked_sub(1)), Some(id.clone())) } else { (Some(id.clone()), neighbour(Some(at + 1))) };
                    // (Dropped beside itself: where it is)
                    if above.as_deref() != Some(from.as_str()) && below.as_deref() != Some(from.as_str()) {
                        moved = Some((from, above, below));
                    }
                }
            }
            // Alt+Up and Alt+Down move the row with focus
            if r.has_focus {
                for (action, up) in [("list.moveUp", true), ("list.moveDown", false)] {
                    if ui.action(action) {
                        let (above, below) = if up {
                            (at.checked_sub(2).and_then(|a| neighbour(Some(a))), neighbour(at.checked_sub(1)))
                        } else {
                            (neighbour(Some(at + 1)), neighbour(Some(at + 2)))
                        };
                        if (up && at > 0) || (!up && at + 1 < items.len()) {
                            moved = Some((id.clone(), above, below));
                        }
                    }
                }
            }
        }
        if let Some(id) = chosen {
            self.pick(Some(id));
        }
        if let Some((id, above, below)) = moved {
            self.move_item(&id, above, below);
        }
    }

    /// Moves an item between two others (ids; None for an end).
    pub fn move_item(&mut self, id: &str, above: Option<String>, below: Option<String>) {
        self.call("tasks_move", json!({ "scope": self.scope_name(), "id": id, "above": above, "below": below }), |r| Incoming::Changed(None, r, ""));
    }

    pub(crate) fn tag(&self, id: &str, tag: &str, on: bool) {
        self.call("tasks_tag", json!({ "scope": self.scope_name(), "id": id, "tag": tag, "on": on }), |r| Incoming::Changed(None, r, ""));
    }

    /// The item chosen: its name, status and quick tags, links, then its Details and a tab per field.
    fn item_ui(&mut self, ui: &mut Ui, list: &Value) {
        let Some(id) = self.chosen.clone() else {
            ui.weak("Choose an item to see it here.");
            return;
        };
        let item = match &self.item {
            None => {
                ui.weak("Reading the item…");
                return;
            }
            Some(Err(err)) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            Some(Ok(item)) => item.clone(),
        };
        let kind = item["kind"].as_str().unwrap_or_default().to_string();
        let name = item["name"].as_str().unwrap_or_default().to_string();
        // Its type and name, and its actions at the right: Edit (where Delete is too), then Publish Story when it can be
        let mut actions = vec![crate::widgets::Action::icon("Edit", "pencil", "secondary")];
        if item["publishable"].as_bool() == Some(true) {
            actions.push(crate::widgets::Action::icon("Publish Story", "rocket", "success"));
        }
        let (_, pressed) = crate::widgets::action_row(
            ui,
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    let size = ui.theme().text_size * 1.3;
                    let rect = ui.allocate(vec2(size, size));
                    let color = crate::widgets::color(ui, "title").unwrap_or(ui.theme().accent);
                    crate::icons::paint(ui, kind_icon(&kind), rect, color);
                    crate::widgets::badge(ui, item["kindLabel"].as_str().unwrap_or_default(), "secondary");
                    ui.heading(&name);
                });
            },
            &actions,
        );
        if pressed[0].clicked() {
            self.dialog = Some(dialogs::Dialog::edit(&item));
        }
        if pressed.get(1).is_some_and(|p| p.clicked()) {
            self.dialog = Some(dialogs::Dialog::publish(&id));
            let of = id.clone();
            self.call("tasks_story_preview", json!({ "scope": self.scope_name(), "id": id.clone() }), move |r| Incoming::Dialog(dialogs::Reply::Preview(of, r)));
        }
        // A task's place: its problem and solution, and the solution's other tasks a click away
        if let Some(go) = task_context_ui(ui, &item) {
            self.pick(Some(go));
        }
        // Status, quick tags and links, a click away, side by side, each in a box of its own (one under another when
        // narrow)
        let status = item["status"].as_str().map(String::from);
        let quick: Vec<String> = item["quick"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect();
        let offered: Vec<String> = list["quickTags"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect();
        let links = item_links(&item);
        let (mut toggled, mut unlinked, mut add) = (None, None, false);
        {
            use crate::layout::{Chip, chip_toggles};
            let statuses = statuses_for(Kind::from_name(&kind).unwrap_or(Kind::Task));
            let status_chips: Vec<Chip> = statuses.iter().map(|s| Chip::new(s.label(), status.as_deref() == Some(s.tag().as_str()))).collect();
            let tag_chips: Vec<Chip> = offered.iter().map(|t| Chip::new(t, quick.contains(t))).collect();
            crate::layout::boxes(ui, "item-groups", 3, |at, ui| match at {
                        0 if statuses.is_empty() => {
                            crate::widgets::small(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    crate::widgets::row_label(ui, "Status");
                                    ui.weak("Its solutions carry it");
                                });
                            });
                        }
                        0 => {
                            if let (Some(c), _) = chip_toggles(ui, Some("Status"), &status_chips, |_| {}) {
                                toggled = Some((statuses[c].tag(), !status_chips[c].on));
                            }
                        }
                        1 => {
                            if let (Some(c), _) = chip_toggles(ui, Some("Tags"), &tag_chips, |_| {}) {
                                toggled = Some((offered[c].clone(), !tag_chips[c].on));
                            }
                        }
                        _ => (unlinked, add) = link_chips(ui, &links),
            });
        }
        if let Some((tag, on)) = toggled {
            self.tag(&id, &tag, on);
        }
        if let Some(at) = unlinked {
            self.tag(&id, &links[at].0, false);
        }
        if add {
            let tags: Vec<String> = links.iter().map(|(t, _)| t.clone()).collect();
            self.dialog = Some(dialogs::Dialog::link(&id, Kind::from_name(item["kind"].as_str().unwrap_or_default()).unwrap_or(Kind::Task), &tags));
        }
        self.next_step_ui(ui, &item, list);
        self.links_ui(ui, &item);
        // Details, then a tab per field
        ui.add_space(crate::layout::ROW_GAP);
        let questions: Vec<(String, String)> = item["questions"].as_array().into_iter().flatten().map(|q| (q["name"].as_str().unwrap_or_default().to_string(), q["question"].as_str().unwrap_or_default().to_string())).collect();
        let mut names: Vec<&str> = vec!["Details"];
        names.extend(questions.iter().map(|(n, _)| n.as_str()));
        let mut tab = self.field_tab.min(names.len() - 1);
        self.field_tab_kept.tabs(ui, &self.app, &mut tab, &names);
        self.field_tab = tab;
        let draft = self.draft.clone().filter(|d| d.id == id);
        if tab == 0 {
            let fields = match &draft {
                Some(d) if d.changed() => fields_of_draft(d, &questions),
                _ => fields_of(&item),
            };
            let shown = fields_markdown(&fields);
            if shown.trim().is_empty() {
                ui.weak("Nothing written yet: choose a tab above to write it.");
            } else {
                // (With the pictures and videos dropped into its fields, from the project's .taskproxy/files)
                let own = self.scope == 0;
                let (_, ticked) = crate::webui_md::with_tasks(|| if own { crate::page_media::markdown_ui(ui, &self.app, &shown) } else { crate::webui_md::markdown_ui(ui, &shown) });
                if let Some((field, text)) = ticked.and_then(|t| toggle_field_task(&fields, t.task)) {
                    self.tick(&item, field, text);
                }
            }
        } else if let (Some((field, question)), Some(mut d)) = (questions.get(tab - 1).cloned(), draft.clone()) {
            ui.wrapped_label(&question);
            let text = d.fields.entry(field.clone()).or_default();
            // (Files dropped in go into the project with the item, in a folder named by it: not for this computer's
            // own items, which no project holds)
            let options = crate::layout::MarkdownEditor::new(&question, 12).theme("info");
            let options = if self.scope == 0 { options.files(&d.id) } else { options };
            crate::layout::markdown_editor(ui, &self.app, ("task-field", field.as_str()), text, options);
            self.draft = Some(d);
        }
        // (Nothing said while what was just ticked is being saved)
        if let Some(d) = self.draft.clone().filter(|d| d.id == id && d.changed() && !self.ticking.as_ref().is_some_and(|t| is_ticked(t, d))) {
            crate::widgets::alert(ui, "This item has changes that aren't saved.", "warning", false);
            let (revert, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::button(ui, "Revert", "secondary").clicked(), &[crate::widgets::Action::icon("Save Item", "check", "success").enabled(!self.saving)]);
            if revert {
                self.draft = Some(Draft { fields: d.was.clone(), ..d.clone() });
            }
            if pressed[0].clicked() {
                self.save(&d, d.base.clone());
            }
        }
        // What's left before its story, after everything else
        if let Some(go) = story_ui(ui, &item) {
            self.pick(Some(go));
        }
    }

    /// The flow's next step for the item, said in a box with the buttons that take it: Propose a Solution, Choose
    /// This Solution, Add Task.
    fn next_step_ui(&mut self, ui: &mut Ui, item: &Value, list: &Value) {
        let (said, actions) = next_step(item);
        if said.is_empty() {
            return;
        }
        let bg = ui.theme().group_bg;
        let buttons: Vec<crate::widgets::Action> = actions.iter().map(|a| crate::widgets::Action::icon(a, step_icon(a), if *a == CHOOSE { "success" } else { "secondary" })).collect();
        let accent = ui.theme().accent;
        crate::widgets::bordered(ui, bg, Some(accent), |ui| {
            let (_, pressed) = crate::widgets::action_row(
                ui,
                |ui| {
                    crate::widgets::small(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            crate::widgets::row_label(ui, "Next Step");
                            ui.wrapped_label(&said);
                        });
                    });
                },
                &buttons,
            );
            for (at, action) in actions.iter().enumerate() {
                if pressed.get(at).is_some_and(|p| p.clicked()) {
                    let own = item["ownTag"].as_str().map(String::from);
                    match *action {
                        PROPOSE => self.dialog = Some(dialogs::Dialog::new_item(list, Kind::Solution, own)),
                        ADD_TASK => self.dialog = Some(dialogs::Dialog::new_item(list, Kind::Task, own)),
                        _ => {
                            let id = item["id"].clone();
                            self.call("tasks_choose_solution", json!({ "scope": self.scope_name(), "id": id }), |r| {
                                let n = r.as_ref().ok().and_then(|v| v["changed"].as_array()).map_or(0, |c| c.len().saturating_sub(1));
                                Incoming::Changed(None, r, if n == 0 { "Chosen: it's Planned." } else { "Chosen: it's Planned, and the other proposals are Cancelled." })
                            });
                        }
                    }
                }
            }
        });
    }

    /// Saves the draft from `base`.
    pub fn save(&mut self, draft: &Draft, base: Option<String>) {
        let (args, sent) = self.draft_request(draft, base);
        self.send_save(draft.id.clone(), args, Some(sent));
    }

    /// A task ticked (or unticked) in the item's details: `field` is `text` now, saved at once. With other changes not
    /// saved yet, it's one more of them, saved with Save Item.
    fn tick(&mut self, item: &Value, field: String, text: String) {
        let mut draft = self.draft.clone().filter(|d| item["id"] == d.id.as_str()).unwrap_or_else(|| Draft::of(item));
        let saved = !draft.changed() || self.ticking.as_ref().is_some_and(|t| is_ticked(t, &draft));
        draft.fields.insert(field, text);
        self.draft = Some(draft.clone());
        if saved {
            self.ticking = Some((draft.id.clone(), draft.fields.clone()));
            // (One on its way: this goes once it's answered, on the version that save makes)
            if !self.saving {
                let base = draft.base.clone();
                self.save(&draft, base);
            }
        }
    }

    /// `tasks_save`'s arguments saving the draft's fields from `base`, and the fields sent.
    fn draft_request(&self, draft: &Draft, base: Option<String>) -> (Value, BTreeMap<String, String>) {
        let fields: Vec<Value> = draft.fields.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect();
        (json!({ "scope": self.scope_name(), "item": { "id": draft.id, "fields": fields }, "base": base }), draft.fields.clone())
    }

    /// Sends a save of item `id` (`tasks_save`'s `args`, with the fields it sends, none for a name or type). A
    /// conflict's answer carries the item sent, so Keep Mine sends what was saved, whichever edit it was.
    pub(crate) fn send_save(&mut self, id: String, args: Value, sent: Option<BTreeMap<String, String>>) {
        self.saving = true;
        let item = args["item"].clone();
        self.call("tasks_save", args, move |r| {
            let r = r.map(|mut answer| {
                if answer["conflict"].is_object() {
                    answer["conflict"]["sent"] = item;
                }
                answer
            });
            Incoming::Saved(id, sent, r)
        });
    }

    /// What Keep Mine sends over the file changed on disk (from its version, `theirsVersion`): a name or type edit as
    /// it was sent (2026-12-10: the item's fields were sent instead, as read before the file changed, so the edit was
    /// lost and the file's newer fields written over); a fields edit as it is now, with what's typed since.
    pub fn kept_mine(&self, conflict: &Value) -> Option<(Value, Option<BTreeMap<String, String>>)> {
        let base = conflict["theirsVersion"].as_str().map(String::from);
        let sent = &conflict["sent"];
        if sent.is_object() && sent.get("fields").is_none() {
            return Some((json!({ "scope": self.scope_name(), "item": sent, "base": base }), None));
        }
        let draft = self.draft.as_ref()?;
        let (args, fields) = self.draft_request(draft, base);
        Some((args, Some(fields)))
    }

    /// The items it links to (chips, each removable), the items linked to it, and adding a link by choosing an item.
    fn links_ui(&mut self, ui: &mut Ui, item: &Value) {
        if item["needsLink"] == true {
            crate::widgets::alert(ui, "Every Solution links to a Problem and every Task to a Solution: add the link before changing it.", "warning", false);
        }
        let mut go = None;
        for (title, key) in [("Problem", "problems"), ("Solutions", "solutions"), ("Tasks", "tasks"), ("Linked here", "linked")] {
            let mut list: Vec<Value> = item[key].as_array().cloned().unwrap_or_default();
            if key == "linked" {
                // (Solutions and a solution's tasks are listed above)
                list.retain(|l| l["kind"] != "solution" && !(l["kind"] == "task" && item["kind"] == "solution"));
            }
            if list.is_empty() {
                continue;
            }
            let (followed, set) = ui.push_id(("linked-table", key), |ui| linked_table(ui, title, key, &list));
            go = followed.or(go);
            if let Some((id, tag)) = set {
                self.tag(&id, &tag, true);
            }
        }
        if go.is_some() {
            self.pick(go);
        }
    }

    /// Stories, searchable, and the one chosen.
    fn stories_ui(&mut self, ui: &mut Ui) {
        crate::widgets::text_field(ui, "Find a story", &mut self.story_search, "Words in its name or text", false);
        let stories = match &self.stories {
            None => {
                ui.weak("Reading the stories…");
                return;
            }
            Some(Err(err)) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            Some(Ok(list)) => list.clone(),
        };
        let stories = stories.as_array().map(Vec::as_slice).unwrap_or_default();
        if stories.is_empty() {
            ui.weak(if self.story_search.trim().is_empty() { "No stories yet: a problem is published as one once its solutions are all Done or Cancelled." } else { "No stories match." });
            return;
        }
        ui.add_space(crate::layout::ROW_GAP);
        // The stories beside the one chosen, each scrolled on its own; one at a time when narrow
        let reveal = self.story_reveal.take();
        let me = std::cell::RefCell::new(&mut *self);
        crate::layout::list_detail(
            ui,
            "stories-split",
            crate::layout::ListDetail::new("Stories and the story chosen", ("Stories", "Story")),
            reveal,
            |ui| {
                ui.scroll_area("stories-list", f32::INFINITY, |ui| {
                    let mut me = me.borrow_mut();
                    let mut chosen = None;
                    for story in stories {
                        let id = story["id"].as_str().unwrap_or_default();
                        let picked = me.story_chosen.as_deref() == Some(id);
                        if ui.near_view(("story", id), None, picked, |ui| row_ui(ui, story, picked)).is_some_and(|r| r.clicked()) {
                            chosen = Some(id.to_string());
                        }
                    }
                    if chosen.is_some() {
                        me.story_chosen = chosen;
                        me.story_reveal = Some(fabric_ui::widgets::SplitPane::Second);
                    }
                })
            },
            |ui| {
                crate::layout::scroll_clear_of_help(ui, "stories-story", f32::INFINITY, |ui| {
                    let me = me.borrow();
                    match stories.iter().find(|s| s["id"].as_str() == me.story_chosen.as_deref()) {
                        Some(story) => {
                            ui.heading(story["name"].as_str().unwrap_or_default());
                            crate::webui_md::markdown_ui(ui, &details_markdown(story));
                        }
                        None => {
                            ui.weak("Choose a story to read it.");
                        }
                    }
                })
            },
        );
    }

    /// Every saved project's items and the computer's, read only, by project.
    fn every_project_ui(&mut self, ui: &mut Ui) {
        let all = match &self.all {
            None => {
                ui.weak("Reading every project's items…");
                return;
            }
            Some(Err(err)) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            Some(Ok(all)) => all.clone(),
        };
        let list = json!({ "quickTags": [], "tags": [] });
        self.toggles_ui(ui, &list);
        let mut groups: Vec<(&str, &Value)> = all["projects"].as_array().into_iter().flatten().map(|p| (p["name"].as_str().unwrap_or_default(), p)).collect();
        groups.push(("This Computer", &all["computer"]));
        let mut chosen = None;
        for (name, group) in groups {
            let items = group["items"].as_array().map(Vec::as_slice).unwrap_or_default();
            if items.is_empty() && group["error"].is_null() {
                continue;
            }
            crate::layout::section_header(ui, name, &[]);
            if let Some(err) = group["error"].as_str() {
                ui.weak(err);
            }
            for item in items {
                let id = item["id"].as_str().unwrap_or_default();
                let picked = self.chosen.as_deref() == Some(id);
                if ui.near_view(("all", name, id), None, picked, |ui| row_ui(ui, item, picked)).is_some_and(|r| r.clicked()) {
                    chosen = Some(id.to_string());
                }
                if self.chosen.as_deref() == Some(id) {
                    crate::widgets::inset(ui, 16.0, 0.0, |ui| {
                        let text = details_markdown(item);
                        if text.trim().is_empty() {
                            ui.weak("Nothing written yet.");
                        } else {
                            crate::webui_md::markdown_ui(ui, &text);
                        }
                    });
                }
            }
        }
        if chosen.is_some() {
            self.chosen = chosen;
        }
    }

    fn dialogs_ui(&mut self, ui: &mut Ui) {
        if let Some(id) = self.confirm_delete.clone() {
            let mut open = true;
            let name = self.item.as_ref().and_then(|i| i.as_ref().ok()).and_then(|i| i["name"].as_str()).unwrap_or("this item").to_string();
            if let Some(yes) = ui.confirm_dialog(&mut open, "Delete Item", &delete_question(&name, self.item.as_ref().and_then(|i| i.as_ref().ok()).and_then(|i| i["kind"].as_str()), self.scope), "Delete", "Cancel") {
                if yes {
                    self.chosen = None;
                    self.item = None;
                    self.draft = None;
                    self.call("tasks_delete", json!({ "scope": self.scope_name(), "id": id }), |r| Incoming::Changed(None, r, "Deleted."));
                }
                self.confirm_delete = None;
            } else if !open {
                self.confirm_delete = None;
            }
        }
        if let Some(tasks) = self.confirm_private {
            let mut open = true;
            let folder = format!("{}/{}", self.project.as_deref().unwrap_or_default(), taskproxy::services::tasks::DATA_DIR);
            let (what, them) = if tasks == 1 { (String::from("the 1 task"), "its file") } else { (format!("the {tasks} tasks"), "their files") };
            let question = format!("Keep {what} in {folder} privately on this computer, and remove {them} from that folder? Anyone else working on the project loses {them} once you commit and push.");
            if let Some(yes) = ui.confirm_dialog(&mut open, "Make Tasks Private", &question, "Make Private", "Cancel") {
                if yes {
                    self.call("tasks_make_private", json!({}), |r| Incoming::Changed(None, r, "The tasks are private to you now."));
                }
                self.confirm_private = None;
            } else if !open {
                self.confirm_private = None;
            }
        }
        if self.leave.is_some() {
            let mut open = true;
            let name = self.item.as_ref().and_then(|i| i.as_ref().ok()).and_then(|i| i["name"].as_str()).unwrap_or("This item").to_string();
            if let Some(discard) = ui.confirm_dialog(&mut open, "Unsaved Changes", &format!("{name} has changes that aren't saved. Discard them?"), "Discard Changes", "Keep Editing") {
                self.answer_leave(discard);
            } else if !open {
                self.answer_leave(false);
            }
        }
        self.conflict_ui(ui);
        let Some(mut dialog) = self.dialog.take() else { return };
        if dialog.ui(ui, self) {
            self.dialog = Some(dialog);
        }
    }

    /// The item changed on disk while edited: both shown, and the person chooses.
    fn conflict_ui(&mut self, ui: &mut Ui) {
        let Some(conflict) = self.conflict.clone() else { return };
        let window = ui.ctx().window_rect();
        let width = (window.map_or(900.0, |r| r.width()) - 32.0).clamp(300.0, 900.0);
        let room = (window.map_or(600.0, |r| r.height()) - 260.0).max(160.0);
        let (mut open, mut mine, mut theirs) = (true, false, false);
        fabric_ui::widgets::Dialog::new("Changed on Disk").width(width).show(ui, &mut open, |ui| {
            ui.wrapped_label("This item's file changed on disk while you edited it (a pull, or another tool). Choose which to keep.");
            ui.scroll_area_fitted("conflict", room, |ui| {
                ui.columns(2, |at, ui| {
                    let (title, side) = if at == 0 { ("Yours", &conflict["mine"]) } else { ("On disk now", &conflict["theirs"]) };
                    crate::widgets::strong(ui, title);
                    if side.is_null() {
                        ui.weak("The file was removed.");
                    } else {
                        ui.weak(side["name"].as_str().unwrap_or_default());
                        crate::webui_md::markdown_ui(ui, &details_markdown(side));
                    }
                });
            });
            let (back, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::button(ui, "Keep the File's", "secondary").clicked(), &[crate::widgets::Action::icon("Keep Mine", "check", "primary")]);
            theirs = back;
            mine = pressed[0].clicked();
        });
        if mine {
            if let (Some(id), Some((args, sent))) = (self.chosen.clone(), self.kept_mine(&conflict)) {
                self.send_save(id, args, sent);
            }
            self.conflict = None;
        } else if theirs || !open {
            self.conflict = None;
            self.draft = None;
            if let Some(id) = self.chosen.clone() {
                self.ask_item(&id);
            }
        }
    }
}

/// What Delete Item asks: only a project's problems and solutions are files git keeps.
fn delete_question(name: &str, kind: Option<&str>, scope: usize) -> String {
    if scope == 0 && kind != Some("task") {
        format!("Delete {name}? Its file is removed; git history keeps it.")
    } else {
        format!("Delete {name}? It's kept only on this computer, so it can't be brought back.")
    }
}

/// Whether `draft` holds just what was last ticked.
fn is_ticked(ticking: &(String, BTreeMap<String, String>), draft: &Draft) -> bool {
    ticking.0 == draft.id && ticking.1 == draft.fields
}

/// The draft's fields with something in them, in the kind's order.
fn fields_of_draft(draft: &Draft, questions: &[(String, String)]) -> Vec<(String, String)> {
    questions.iter().filter_map(|(name, _)| draft.fields.get(name).filter(|v| !v.trim().is_empty()).map(|v| (name.clone(), v.clone()))).collect()
}

/// Each tag's name to show: an item's own tag by the item's kind and name.
pub fn tag_names(list: &Value) -> BTreeMap<String, String> {
    list["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let kind = Kind::from_name(c["kind"].as_str()?)?;
            Some((c["ownTag"].as_str()?.to_string(), format!("{}: {}", kind.label(), c["name"].as_str()?)))
        })
        .collect()
}

/// What a row says under an item's name: its status and quick tags as chips (text, colour), and its links.
pub fn row_chips(item: &Value) -> (Vec<(String, &'static str)>, String) {
    let mut chips = Vec::new();
    if let Some(status) = item["status"].as_str() {
        chips.push((item["statusLabel"].as_str().unwrap_or(status).to_string(), status_theme(status)));
    }
    for q in item["quick"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        chips.push((q.to_string(), quick_theme(q)));
    }
    if item["needsLink"] == true {
        chips.push((String::from(if item["kind"] == "task" { "No solution" } else { "No problem" }), "danger"));
    }
    let solutions = item["solutions"].as_array().map_or(0, Vec::len);
    let belongs = |kind: &str| {
        item["links"].as_array().into_iter().flatten().find(|l| l["item"]["kind"] == kind).and_then(|l| l["item"]["name"].as_str()).map(String::from)
    };
    let links = match item["kind"].as_str() {
        Some("problem") => {
            let left = item["story"]["blockers"].as_array().map_or(0, Vec::len);
            let story = if left == 0 { String::from("story ready") } else { format!("{left} left before its story") };
            format!("{solutions} solution{} · {story}", if solutions == 1 { "" } else { "s" })
        }
        Some("solution" | "task") => match (item["kind"] == "solution").then(|| belongs("problem")).flatten() {
            Some(problem) => format!("Solves {problem}"),
            None => match (item["kind"] == "task").then(|| belongs("solution")).flatten() {
                Some(solution) => format!("Work on {solution}"),
                None => belongs("problem").map(|to| format!("Part of {to}")).unwrap_or_default(),
            },
        },
        _ => String::new(),
    };
    (chips, links)
}

/// An item's links: each tag with what it shows ("Problem: name", or the tag when it names no item kept here).
fn item_links(item: &Value) -> Vec<(String, String)> {
    item["links"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| {
            let tag = l["tag"].as_str().unwrap_or_default().to_string();
            let shown = match l["item"]["name"].as_str() {
                Some(name) => format!("{}: {name}", Kind::from_name(l["item"]["kind"].as_str().unwrap_or_default()).map_or("Item", |k| k.label())),
                None => tag.clone(),
            };
            (tag, shown)
        })
        .collect()
}

/// The links as removable chips after "Links", then Add Link: the link removed, and whether Add Link was clicked.
fn link_chips(ui: &mut Ui, links: &[(String, String)]) -> (Option<usize>, bool) {
    crate::widgets::small(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            crate::widgets::row_label(ui, "Links");
            let mut removed = None;
            for (at, (_, shown)) in links.iter().enumerate() {
                if ui.push_id(("link", at), |ui| crate::pickers::chip(ui, "link", shown)) {
                    removed = Some(at);
                }
            }
            (removed, crate::widgets::icon_button(ui, "plus", "Add Link", "secondary").clicked())
        })
    })
}

/// A task's place, at the top of its details: for each solution it's work on, its problem and the solution side by
/// side (each with its status and Summary, its name opening it), then the solution's tasks as chips, this one
/// chosen, each a click away. The id of an item to open.
fn task_context_ui(ui: &mut Ui, item: &Value) -> Option<String> {
    let mut go = None;
    for (at, context) in item["context"].as_array().into_iter().flatten().enumerate() {
        ui.push_id(("task-context", at), |ui| {
            let mut parts: Vec<Value> = context["problems"].as_array().cloned().unwrap_or_default();
            parts.push(context["solution"].clone());
            let (bg, line) = (ui.theme().group_bg, ui.theme().text.alpha(0.25));
            let mut part_ui = |ui: &mut Ui, part: &Value| {
                ui.push_id(("part", part["id"].as_str().unwrap_or_default()), |ui| {
                    let (_, rect) = crate::widgets::bordered(ui, bg, None, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            crate::widgets::badge(ui, part["kindLabel"].as_str().unwrap_or_default(), "secondary");
                            if crate::widgets::link(ui, part["name"].as_str().unwrap_or_default()).clicked() {
                                go = part["id"].as_str().map(String::from);
                            }
                            if let Some(status) = part["status"].as_str() {
                                crate::widgets::badge(ui, part["statusLabel"].as_str().unwrap_or(status), status_theme(status));
                            }
                        });
                        let summary = part["summary"].as_str().unwrap_or_default();
                        if summary.trim().is_empty() {
                            ui.weak("No summary written yet.");
                        } else {
                            ui.scroll_area_fitted("summary", 180.0, |ui| {
                                crate::webui_md::markdown_ui(ui, summary);
                            });
                        }
                    });
                    ui.paint_stroke(rect, line, ui.theme().radius, 1.0);
                });
            };
            if ui.available_width() >= 640.0 {
                // (Problems at the left, the solution at the right)
                let (problems, solution) = parts.split_at(parts.len() - 1);
                ui.columns(2, |col, ui| {
                    for part in if col == 0 { problems } else { solution } {
                        part_ui(ui, part);
                    }
                });
            } else {
                for part in &parts {
                    part_ui(ui, part);
                }
            }
            // The solution's tasks, this one chosen: another is a click away
            let tasks = context["tasks"].as_array().cloned().unwrap_or_default();
            let texts: Vec<String> = tasks
                .iter()
                .map(|t| format!("{} · {}", t["name"].as_str().unwrap_or_default(), t["statusLabel"].as_str().unwrap_or("No status")))
                .collect();
            let access: Vec<String> = tasks.iter().map(|t| format!("Go to task {}", t["name"].as_str().unwrap_or_default())).collect();
            let chips: Vec<crate::layout::Chip> = texts.iter().zip(&access).zip(&tasks).map(|((text, a), t)| crate::layout::Chip::new(text, t["id"] == item["id"]).named(a)).collect();
            let label = format!("Tasks in {}", context["solution"]["name"].as_str().unwrap_or_default());
            if let (Some(c), _) = crate::layout::chip_toggles(ui, Some(&label), &chips, |_| {})
                && tasks[c]["id"] != item["id"]
            {
                go = tasks[c]["id"].as_str().map(String::from);
            }
        });
    }
    go
}

/// The Next Step box's buttons.
pub const PROPOSE: &str = "Propose a Solution";
pub const CHOOSE: &str = "Choose This Solution";
pub const ADD_TASK: &str = "Add Task";

fn step_icon(action: &str) -> &'static str {
    match action {
        PROPOSE => "lightbulb",
        ADD_TASK => "plus",
        _ => "check",
    }
}

/// The statuses an item of `kind` is given: a solution any, a task any but Concept (a task is work on a chosen
/// solution), a problem none (its solutions carry it).
pub fn statuses_for(kind: Kind) -> Vec<Status> {
    match kind {
        Kind::Solution => Status::ALL.to_vec(),
        Kind::Task => Status::ALL.into_iter().filter(|s| *s != Status::Concept).collect(),
        _ => Vec::new(),
    }
}

/// What the flow asks of an item next, and the buttons that do it. A problem is defined, solutions are
/// proposed for it (Concepts), one is chosen (Planned, the rest Cancelled), and tasks track the work on it.
pub fn next_step(item: &Value) -> (String, Vec<&'static str>) {
    let status = |v: &Value| v["status"].as_str().and_then(Status::from_tag);
    let finished = |s: Option<Status>| matches!(s, Some(Status::Done | Status::Cancelled));
    let names = |list: &[&Value]| list.iter().filter_map(|v| v["name"].as_str()).collect::<Vec<_>>().join(", ");
    let listed = |key: &str| item[key].as_array().cloned().unwrap_or_default();
    match item["kind"].as_str() {
        Some("problem") => {
            let solutions = listed("solutions");
            let open: Vec<&Value> = solutions.iter().filter(|s| !finished(status(s))).collect();
            let proposed: Vec<&Value> = open.iter().copied().filter(|s| matches!(status(s), None | Some(Status::Concept))).collect();
            let working: Vec<&Value> = open.iter().copied().filter(|s| !matches!(status(s), None | Some(Status::Concept))).collect();
            if solutions.is_empty() {
                (String::from("Propose a solution for it: a proposal starts as a Concept, and you can propose more than one."), vec![PROPOSE])
            } else if !working.is_empty() {
                (format!("Being worked on: {}. Its tasks are on the solution.", names(&working)), vec![])
            } else if !proposed.is_empty() {
                let n = proposed.len();
                (format!("Choose one of its {n} proposal{} ({}): open it and Choose This Solution, or propose another.", if n == 1 { "" } else { "s" }, names(&proposed)), vec![PROPOSE])
            } else {
                (String::from("Every solution is Done or Cancelled: Publish Story writes its story."), vec![])
            }
        }
        Some("solution") => {
            let tasks = listed("tasks");
            match status(item) {
                None | Some(Status::Concept) => (String::from("A proposal. Choose This Solution to plan it: the other proposals for what it belongs to are Cancelled."), vec![CHOOSE]),
                s if finished(s) => (String::new(), vec![]),
                _ if tasks.is_empty() => (String::from("Add the tasks for the work on it, as whoever does it goes."), vec![ADD_TASK]),
                _ => {
                    let done = tasks.iter().filter(|t| finished(status(t))).count();
                    (format!("{done} of {} task{} finished.", tasks.len(), if tasks.len() == 1 { "" } else { "s" }), vec![ADD_TASK])
                }
            }
        }
        Some("task") => {
            let solutions: Vec<Value> = item["links"].as_array().into_iter().flatten().filter(|l| l["item"]["kind"] == "solution").map(|l| l["item"].clone()).collect();
            if solutions.is_empty() {
                (String::from("Link it to the solution it's work for (Add Link), so it goes into that solution's story."), vec![])
            } else {
                (String::new(), vec![])
            }
        }
        _ => (String::new(), vec![]),
    }
}

/// What stands between the item's problem (itself, or each a solution or task belongs to) and its story, each thing
/// said as what to do, its item a link. The id of an item followed.
fn story_ui(ui: &mut Ui, item: &Value) -> Option<String> {
    let stories: Vec<Value> = if item["story"].is_object() { vec![item["story"].clone()] } else { item["stories"].as_array().cloned().unwrap_or_default() };
    let mut go = None;
    for story in &stories {
        let own = story["problem"]["id"] == item["id"];
        let name = story["problem"]["name"].as_str().unwrap_or_default();
        let blockers = story["blockers"].as_array().cloned().unwrap_or_default();
        ui.add_space(6.0);
        let body = |ui: &mut Ui| -> Option<String> {
            let mut go = None;
            if blockers.is_empty() {
                let ready = if own { "Ready: every solution is Done or Cancelled, so Publish Story writes it." } else { "Ready to publish from its problem." };
                crate::widgets::alert(ui, ready, "success", false);
            } else {
                let count = blockers.len();
                ui.wrapped_label(&format!("{count} thing{} left before {} can be published as a story:", if count == 1 { "" } else { "s" }, if own { "it" } else { name }));
                for (at, b) in blockers.iter().enumerate() {
                    ui.push_id(("blocker", story["problem"]["id"].as_str().unwrap_or_default(), at), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            crate::widgets::badge(ui, b["item"]["statusLabel"].as_str().unwrap_or(if b["item"].is_null() { "To do" } else { "No status" }), b["item"]["status"].as_str().map_or("secondary", status_theme));
                            ui.wrapped_label(b["why"].as_str().unwrap_or_default());
                            if let Some(id) = b["item"]["id"].as_str().filter(|id| item["id"] != *id)
                                && crate::widgets::link(ui, &format!("Open {}", b["item"]["name"].as_str().unwrap_or_default())).clicked()
                            {
                                go = Some(id.to_string());
                            }
                        });
                    });
                }
            }
            if !own && crate::widgets::link(ui, &format!("Open {name}")).clicked() {
                go = story["problem"]["id"].as_str().map(String::from);
            }
            go
        };
        if own {
            crate::widgets::strong(ui, "Its story");
            go = body(ui).or(go);
        } else {
            // Another item's story: folded away until asked for, its title saying where it stands
            let left = if blockers.is_empty() { String::from("ready") } else { format!("{} left", blockers.len()) };
            let title = format!("The story of {name} ({left})");
            let shown = ui.collapsing_with_id(("story-of", story["problem"]["id"].as_str().unwrap_or_default()), &title, false, body);
            if let Some(Some(id)) = shown.body {
                go = Some(id);
            }
        }
    }
    go
}

/// The items linked one way (a problem's solutions, a solution's problems, the rest linked here) as a table under
/// `title`: each one's name (a link to it), type, status (chosen there) and tags. The id of the one followed, and the
/// one given another status, with its tag.
fn linked_table(ui: &mut Ui, title: &str, key: &str, list: &[Value]) -> (Option<String>, Option<(String, String)>) {
    use fabric_ui::widgets::{Column, ListOptions, Selection};
    ui.add_space(6.0);
    crate::widgets::strong(ui, &format!("{title} ({})", list.len()));
    let w = ui.available_width().max(320.0);
    // (The status with room for its longest and the arrow)
    let (kind_w, status_w) = (90.0, 140.0);
    let rest = (w - kind_w - status_w - 24.0).max(200.0);
    let columns = [
        Column::new("name", "Name", rest * 0.6).unsortable(),
        Column::new("kind", "Type", kind_w).unsortable(),
        Column::new("status", "Status", status_w).unsortable(),
        Column::new("tags", "Tags", rest * 0.4).unsortable(),
    ];
    // (Room for the status's dropdown, whole, in its row)
    let row_h = ui.theme().row_height + 10.0;
    let height = ((list.len() as f32 + 1.0) * row_h + 8.0).min(row_h * 13.0);
    let (mut selection, mut sort) = (Selection::new(), None);
    let (mut go, mut set) = (None, None);
    let table = ui.table(("linked", key), ListOptions::new(title, list.len()).height(height).row_height(row_h).not_selectable(), &columns, &mut sort, &mut selection, |ui, cell| {
        let Some(l) = list.get(cell.row) else { return };
        match cell.column {
            0 => {
                if crate::widgets::link(ui, l["name"].as_str().unwrap_or_default()).clicked() {
                    go = l["id"].as_str().map(String::from);
                }
            }
            1 => {
                ui.label(l["kindLabel"].as_str().unwrap_or_default());
            }
            2 => {
                if let Some(tag) = status_cell(ui, l) {
                    set = l["id"].as_str().map(|id| (id.to_string(), tag));
                }
            }
            _ => {
                ui.horizontal_wrapped(|ui| {
                    // (Links are the table's own rows and columns, so only the other tags)
                    for tag in l["tags"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|t| !taskproxy::services::tasks::items::is_link_tag(t)) {
                        crate::widgets::badge(ui, tag, if is_quick_tag(tag) { quick_theme(tag) } else { "secondary" });
                    }
                });
            }
        }
    });
    (go.or_else(|| table.list.activated.and_then(|at| list.get(at)).and_then(|l| l["id"].as_str().map(String::from))), set)
}

/// A table's status cell: the item's status in its colour, and the statuses its kind is offered to choose from. The tag
/// of one chosen. Blank for a problem, which has none.
fn status_cell(ui: &mut Ui, item: &Value) -> Option<String> {
    let statuses = statuses_for(Kind::from_name(item["kind"].as_str()?)?);
    if statuses.is_empty() {
        return None;
    }
    let status = item["status"].as_str();
    let mut labels: Vec<&str> = statuses.iter().map(|s| s.label()).collect();
    // (One without a status, or with one its kind isn't offered, says so until it's given another)
    let now = statuses.iter().position(|s| Some(s.tag().as_str()) == status).unwrap_or_else(|| {
        labels.push(item["statusLabel"].as_str().or(status).unwrap_or("No status"));
        labels.len() - 1
    });
    let mut at = now;
    let width = ui.available_width();
    let label = format!("Status of {}", item["name"].as_str().unwrap_or_default());
    crate::widgets::themed_combo(ui, &label, status.map_or("", status_theme), width, &mut at, &labels);
    (at != now).then(|| statuses.get(at).map(|s| s.tag())).flatten()
}

/// A row of the list: the kind's icon and the item's name (wrapped), then its status and quick tags as chips and its
/// links, the one chosen in the active colour. A toggle to a screen reader, named by the item's kind and name.
fn row_ui(ui: &mut Ui, item: &Value, chosen: bool) -> fabric_ui::Response {
    let t = ui.theme().clone();
    let pad = 6.0;
    let w = ui.available_width().max(80.0);
    let icon = t.text_size;
    let text_w = (w - pad * 3.0 - icon).max(20.0);
    let name = item["name"].as_str().unwrap_or_default();
    let kind = item["kind"].as_str().unwrap_or_default();
    let label = format!("{} {name}", item["kindLabel"].as_str().unwrap_or_default());
    let name_g = ui.layout_text(name, t.text_size, Some(text_w));
    let (chips, links) = row_chips(item);
    let small = t.small_text_size;
    // Chips laid out in rows within the text's width
    let mut placed = Vec::new();
    let (mut x, mut y, mut line_h) = (0.0f32, 0.0f32, 0.0f32);
    let mut texts: Vec<(String, Option<&str>)> = chips.iter().map(|(c, theme)| (c.clone(), Some(*theme))).collect();
    if !links.is_empty() {
        texts.push((links.clone(), None));
    }
    for (text, theme) in texts {
        let g = ui.layout_text(&text, small, Some(text_w - 8.0));
        let size = vec2(g.size.x + if theme.is_some() { 8.0 } else { 0.0 }, g.size.y + 2.0);
        if x > 0.0 && x + size.x > text_w {
            x = 0.0;
            y += line_h + 3.0;
            line_h = 0.0;
        }
        placed.push((vec2(x, y), size, g, theme));
        x += size.x + 4.0;
        line_h = line_h.max(size.y);
    }
    let chips_h = if placed.is_empty() { 0.0 } else { y + line_h + 4.0 };
    let h = pad + name_g.size.y + 2.0 + chips_h + pad;
    let rect = ui.allocate(vec2(w, h));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    let (bg, ink) = if chosen { crate::widgets::active(ui) } else { (if r.hovered { t.text.alpha(0.06) } else { fabric_ui::Color::TRANSPARENT }, t.text) };
    ui.paint_rect(rect, bg, t.radius);
    if r.has_focus {
        ui.paint_stroke(rect, t.accent, t.radius, 2.0);
    }
    let icon_rect = Rect::from_min_size(vec2(rect.min.x + pad, rect.min.y + pad + 1.0), vec2(icon, icon));
    crate::icons::paint(ui, kind_icon(kind), icon_rect, ink);
    let text_x = rect.min.x + pad * 2.0 + icon;
    ui.paint_galley(vec2(text_x, rect.min.y + pad), &name_g, ink);
    let top = rect.min.y + pad + name_g.size.y + 4.0;
    for (at, size, g, theme) in placed {
        let r2 = Rect::from_min_size(vec2(text_x + at.x, top + at.y), size);
        match theme.and_then(|th| crate::widgets::filled(ui, th)) {
            Some((fill, text)) => {
                ui.paint_rect(r2, fill, size.y / 2.0);
                ui.paint_galley(vec2(r2.min.x + 4.0, r2.min.y + 1.0), &g, text);
            }
            None => ui.paint_galley(vec2(r2.min.x, r2.min.y + 1.0), &g, ink.alpha(0.8)),
        }
    }
    if r.hovered {
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.access(&r, Role::ToggleButton, &label).selected = Some(chosen);
    r
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
