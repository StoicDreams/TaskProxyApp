//! Tools' AI tab: the Guide (`ai_guide`), and chats with AI models, as in Claude Desktop. Each chat is a tab, made with
//! a name, a model and a project (the open one first), and keeps its messages. A message can carry pictures and text
//! files, dropped on the chat or picked from its project, and a chat can carry on with another model. Beside the chats,
//! as Terminals has its Script and Terminal, the Running list shows every chat answering now, in any project, each
//! with its Stop.
//!
//! The chats run in the services (`taskproxy::services::ai_chat`), so they carry on whatever is shown here. A chat's
//! model may change its project's files and run commands there, asking first: the chat shows each question with Deny
//! and Allow. Under each reply is the exact model that wrote it, as its provider said.

use crate::ai::AiModel;
use crate::layout::DialogForm;
use crate::widgets::Action;
use fabric_ui::widgets::{SplitPane, TabBarOptions};
use fabric_ui::{Role, Ui};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

type Wake = Arc<dyn Fn() + Send + Sync>;

/// Tools' tab for AI.
pub const TAB: &str = "AI";
/// The Guide's tab, always first.
pub const GUIDE: &str = "Guide";
/// Every plan's usage, beside the Guide.
pub const USAGE: &str = "Usage";
/// The tabs that always stay: the Guide and Usage.
const FIXED: usize = 2;
/// What makes a chat.
pub const NEW_CHAT: &str = "New Chat";
/// A chat's message field.
pub const MESSAGE_HINT: &str = "Message the chat";
/// The open chats' tabs and the one shown, kept for the app (a chat names its own project).
const TABS_KEY: &str = "app-ai-chat-tabs";
/// Whether the tabs show every project's chats open, or only the open project's.
const ALL_KEY: &str = "app-ai-chat-all-projects";
/// The tab filter's choices, in its order.
pub const SCOPES: [&str; 2] = ["This Project", "All Projects"];
/// Whether a chat asks before each change, or only when Auto's check says to, in its choice's order.
pub const MODES: [&str; 2] = ["Ask First", "Auto"];
/// Whether only the chats or the Running list shows at a time.
const SINGLE_KEY: &str = "app-ai-chat-single";
/// The least room for each side of the split.
const SPLIT_MIN: f32 = 280.0;

/// What came back from the services.
enum Incoming {
    Models(Vec<AiModel>),
    /// The running list, `{running, version}`.
    Running(Value),
    /// The open project's chats (`ai_chats`), for the project they were asked for (none open: none), and the running
    /// list as it was then.
    Listed(Option<String>, Vec<Value>, Value),
    /// A piece of a running chat's reply: the chat, the text, and its number.
    Delta(String, String, u64),
    /// A chat read, and which read of it this was.
    Chat(String, u64, Result<Value, String>),
    Created(Result<Value, String>),
    /// A message sent to a chat was taken, or why it wasn't.
    Sent(String, Result<Value, String>),
    /// A change of a chat's model or permissions (its number) was kept, or why it wasn't.
    Changed(String, u64, Result<Value, String>),
    /// A chat (its id and name) was deleted, or why it wasn't.
    Deleted(String, String, Result<Value, String>),
    /// How much of the plan a chat's model (its provider and model) runs on is used (`ai_plan_usage`).
    Plan((String, String), Result<Value, String>),
    /// Every plan's usage (`ai_plan_usages`).
    Usages(Result<Value, String>),
    /// Any other of a chat's commands answered: the chat, and why it failed if it did.
    Done(String, Result<Value, String>),
}

/// Something given with the next message.
#[derive(Clone, Debug, PartialEq)]
enum Attached {
    /// A file of the chat's project, by its path there.
    Project(String),
    /// A file dropped on the chat, by its full path.
    Dropped(PathBuf),
}

impl Attached {
    fn name(&self) -> String {
        match self {
            Attached::Project(path) => path.clone(),
            Attached::Dropped(path) => path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        }
    }

    fn sent(&self) -> Value {
        match self {
            Attached::Project(path) => json!({ "path": path }),
            Attached::Dropped(path) => json!({ "file": path.to_string_lossy() }),
        }
    }
}

/// Said while Claude Code hasn't confirmed yet that it left Auto.
const LEAVING_AUTO: &str = "Leaving Auto: Claude Code hasn't confirmed it yet, so it may still act without asking for a moment.";

/// The least height a chat's messages show in.
const LEAST_MESSAGES: f32 = 120.0;

/// A chat shown in a tab.
struct OpenChat {
    id: String,
    project: String,
    name: String,
    /// As `ai_chat_get` gave it, read again when it ends a reply.
    chat: Option<Rc<Value>>,
    reading: bool,
    /// What's shown is read again, and how many reads were asked for: an earlier one answering late is left.
    stale: bool,
    reads: u64,
    /// The model or permissions chosen and not kept yet, with the change's number; what's shown stays what's kept.
    changing: Vec<(u64, &'static str, Value)>,
    changes: u64,
    /// What's being written now.
    message: String,
    attached: Vec<Attached>,
    /// Add Files' dialog.
    picker: Option<crate::pickers::PathPicker>,
    /// How tall the message field and what's round it were drawn, so the messages leave it room.
    input_height: f32,
    /// Why something asked of it failed, shown by the message field.
    note: Option<String>,
    sending: bool,
    /// What's being sent, given back to the field if it can't be.
    pending: Option<(String, Vec<Attached>)>,
}

impl OpenChat {
    fn new(id: String, project: String, name: String) -> OpenChat {
        OpenChat { id, project, name, chat: None, reading: false, stale: false, reads: 0, changing: Vec::new(), changes: 0, message: String::new(), attached: Vec::new(), picker: None, input_height: 200.0, note: None, sending: false, pending: None }
    }

    /// Reads the chat again, what's shown staying until it answers.
    fn read_again(&mut self) {
        self.stale = true;
        self.reading = false;
    }

    /// What's being changed of `what`, if anything: the newest choice.
    fn changing_to(&self, what: &str) -> Option<&Value> {
        self.changing.iter().rev().find(|c| c.1 == what).map(|c| &c.2)
    }

    /// Notes a change on its way: its number.
    fn change(&mut self, what: &'static str, to: Value) -> u64 {
        self.changes += 1;
        self.changing.push((self.changes, what, to));
        self.changes
    }
}

/// The New Chat dialog's choices.
struct NewChat {
    name: String,
    model: usize,
    project: usize,
    /// Which of `MODES`.
    mode: usize,
}

pub struct ChatsPanel {
    app: AppCtx,
    wake: Wake,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    listener: u64,
    open: Vec<OpenChat>,
    /// The tab shown: 0 the Guide (or Usage, when `on_usage`), then each open chat.
    at: usize,
    on_usage: bool,
    restored: bool,
    single: bool,
    /// A chat was just opened: where only one side fits, the chats' comes forward.
    bring_chats: bool,
    /// The tabs show every project's chats, not only the open project's.
    all: bool,
    running: Vec<Value>,
    models: Option<Vec<AiModel>>,
    new_chat: Option<NewChat>,
    renaming: Option<(String, String)>,
    deleting: Option<String>,
    /// Why making a chat failed, shown by New Chat.
    note: Option<String>,
    /// The open project's chats, and the project they were read for ("" before they're asked for).
    listed: Vec<Value>,
    listed_for: Option<String>,
    /// The version of the running list shown, so an older one heard later is left.
    version: u64,
    plan: Plan,
    usage: crate::ai_usage::Usage,
}

/// The plan usage shown by the chat's Send or Stop.
#[derive(Default)]
struct Plan {
    /// The chat's model it's of, and whether it was answering when last asked.
    of: (String, String),
    answering: bool,
    asked: Option<std::time::Instant>,
    /// `ai_plan_usage`'s latest answer: null for a model that runs on no plan.
    usage: Value,
}

/// How long the plan's usage shown stands while the chat answers, and while it doesn't.
const PLAN_ANSWERING: std::time::Duration = std::time::Duration::from_secs(60);
const PLAN_IDLE: std::time::Duration = std::time::Duration::from_secs(300);

impl Drop for ChatsPanel {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl ChatsPanel {
    pub fn new(app: AppCtx, wake: Wake) -> ChatsPanel {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                let item = match event {
                    "ai-chats-changed" => Incoming::Running(payload.clone()),
                    "ai-chat-delta" => Incoming::Delta(payload["chat"].as_str().unwrap_or_default().to_string(), payload["text"].as_str().unwrap_or_default().to_string(), payload["written"].as_u64().unwrap_or(0)),
                    "ai-settings-changed" => Incoming::Models(crate::ai::models_of(payload)),
                    _ => return,
                };
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(item);
                }
                wake();
            })
        };
        ChatsPanel { app, wake, inbox, listener, open: Vec::new(), at: 0, restored: false, single: false, bring_chats: false, all: true, running: Vec::new(), models: None, new_chat: None, renaming: None, deleting: None, note: None, listed: Vec::new(), listed_for: None, version: 0, plan: Plan::default(), on_usage: false, usage: crate::ai_usage::Usage::default() }
    }

    /// Runs a command in the background, its answer handed to `then` for the inbox.
    fn call(&self, name: &'static str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        crate::ui::spawn_command(app.turns(), false, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, name, args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    /// Keeps a value for the app (`patch_app_data`), in order with the others.
    fn keep(&self, key: &str, value: Value) {
        let args = json!({ "patch": { "set": { key: value } }, "screen": "native-ai" });
        let app = self.app.clone();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            if let Ok(args) = Args::new(args) {
                let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await;
            }
        });
    }

    fn keep_tabs(&self) {
        let open: Vec<Value> = self.open.iter().map(|c| json!({ "id": c.id, "project": c.project, "name": c.name })).collect();
        self.keep(TABS_KEY, json!({ "open": open, "at": self.at, "usage": self.on_usage }));
    }

    /// Where the person left off: the chats open, the one shown, and the models and running chats read.
    fn restore(&mut self) {
        self.restored = true;
        let kept = taskproxy::shell_view::app_value(&self.app, TABS_KEY);
        for tab in kept["open"].as_array().into_iter().flatten() {
            if let (Some(id), Some(project)) = (tab["id"].as_str(), tab["project"].as_str()) {
                self.open.push(OpenChat::new(id.to_string(), project.to_string(), tab["name"].as_str().unwrap_or("Chat").to_string()));
            }
        }
        self.at = kept["at"].as_u64().map(|a| a as usize).filter(|a| *a <= self.open.len()).unwrap_or(0);
        self.on_usage = self.at == 0 && kept["usage"] == true;
        self.single = taskproxy::shell_view::app_value(&self.app, SINGLE_KEY) == json!(true);
        self.all = taskproxy::shell_view::app_value(&self.app, ALL_KEY) != json!(false);
        self.call("ai_settings", json!({}), |r| Incoming::Models(r.map(|v| crate::ai::models_of(&v)).unwrap_or_default()));
        self.list_chats();
    }

    /// Reads the open project's chats again (none with no project open), and every chat running.
    fn list_chats(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        // (Another project's aren't shown as this one's while its own are read)
        if project.is_none() || self.listed_for != project {
            self.listed.clear();
        }
        self.listed_for = project.clone();
        self.call("ai_chats", json!({ "project": project }), move |r| {
            let found = r.unwrap_or_default();
            Incoming::Listed(project, found["chats"].as_array().cloned().unwrap_or_default(), json!({ "running": found["running"], "version": found["version"] }))
        });
    }

    /// Shows the running list `snapshot` (`{running, version}`) unless a newer one is shown. Whether it was.
    fn take_running(&mut self, snapshot: &Value) -> bool {
        let (Some(running), Some(version)) = (snapshot["running"].as_array(), snapshot["version"].as_u64()) else { return false };
        if version <= self.version {
            return false;
        }
        self.version = version;
        // A chat that stopped running is read again, with its reply
        let ended: Vec<String> = self.running.iter().filter_map(|r| r["chat"].as_str()).filter(|id| !running.iter().any(|n| n["chat"].as_str() == Some(id))).map(str::to_string).collect();
        self.running = running.clone();
        for chat in self.open.iter_mut().filter(|c| ended.contains(&c.id)) {
            chat.read_again();
        }
        !ended.is_empty()
    }

    fn receive(&mut self) {
        // (Another project opened: its chats)
        if self.restored && self.listed_for != taskproxy::shell_view::open_project_path(&self.app) {
            self.list_chats();
        }
        let mut list_again = false;
        let mut renamed = false;
        for item in self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default() {
            match item {
                Incoming::Listed(project, chats, snapshot) => {
                    if self.listed_for == project {
                        self.listed = chats;
                    }
                    self.take_running(&snapshot);
                }
                Incoming::Models(models) => self.models = Some(models),
                Incoming::Running(snapshot) => {
                    // (A chat started or ended: the project's chats again)
                    let before: Vec<String> = self.running.iter().filter_map(|r| r["chat"].as_str().map(str::to_string)).collect();
                    if self.take_running(&snapshot) {
                        list_again = true;
                    }
                    if self.running.iter().any(|r| !before.iter().any(|b| r["chat"].as_str() == Some(b.as_str()))) {
                        list_again = true;
                    }
                }
                Incoming::Delta(chat, text, number) => {
                    // (Only a piece the list shown doesn't have yet: the list can come with it already)
                    if let Some(running) = self.running.iter_mut().find(|r| r["chat"].as_str() == Some(chat.as_str()))
                        && number > running["written"].as_u64().unwrap_or(0)
                    {
                        // (Added to where it is, not copied whole for each piece)
                        match &mut running["text"] {
                            Value::String(written) => written.push_str(&text),
                            other => *other = json!(text),
                        }
                        running["written"] = json!(number);
                        running["state"] = json!("writing");
                    }
                }
                Incoming::Chat(id, read, result) => {
                    if let Some(chat) = self.open.iter_mut().find(|c| c.id == id && c.reads == read && !c.stale) {
                        chat.reading = false;
                        match result {
                            Ok(found) => {
                                let name = found["chat"]["name"].as_str().unwrap_or(&chat.name).to_string();
                                renamed |= name != chat.name;
                                chat.name = name;
                                chat.chat = Some(Rc::new(found));
                            }
                            Err(err) => {
                                chat.note = Some(err);
                                chat.chat = Some(Rc::new(json!({ "missing": true })));
                            }
                        }
                    }
                }
                Incoming::Created(result) => match result {
                    Ok(made) => {
                        let id = made["id"].as_str().unwrap_or_default().to_string();
                        self.show_chat(&id, made["project"].as_str().unwrap_or_default(), made["name"].as_str().unwrap_or("Chat"));
                        list_again = true;
                    }
                    Err(err) => self.note = Some(format!("The chat couldn't be made: {err}")),
                },
                Incoming::Sent(id, result) => {
                    list_again = true;
                    if let Some(chat) = self.open.iter_mut().find(|c| c.id == id) {
                        chat.sending = false;
                        let sent = chat.pending.take();
                        match result {
                            Ok(_) => chat.read_again(),
                            Err(err) => {
                                chat.note = Some(err);
                                // (What wasn't sent is there again, to change and send, before anything typed since)
                                if let Some((text, attached)) = sent {
                                    chat.message = [text.trim(), chat.message.trim()].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join("\n\n");
                                    for a in attached {
                                        if !chat.attached.contains(&a) {
                                            chat.attached.push(a);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Incoming::Changed(id, change, result) => {
                    if let Some(chat) = self.open.iter_mut().find(|c| c.id == id) {
                        if let Some(at) = chat.changing.iter().position(|c| c.0 == change) {
                            let (_, what, to) = chat.changing.remove(at);
                            // (Kept: shown now. Not kept: what's kept is still what's shown)
                            if result.is_ok()
                                && let Some(found) = chat.chat.as_mut().filter(|f| f["chat"].is_object())
                            {
                                Rc::make_mut(found)["chat"][what] = to;
                            }
                        }
                        chat.read_again();
                    }
                    if let Err(err) = result {
                        self.failed(&id, format!("It couldn't be changed: {err}"));
                    }
                }
                Incoming::Deleted(id, name, result) => {
                    list_again = true;
                    match result {
                        Ok(_) => {
                            if let Some(at) = self.open.iter().position(|c| c.id == id) {
                                self.close(at);
                            }
                        }
                        // (Its tab stays, to try again)
                        Err(err) => self.note = Some(format!("{name} couldn't be deleted: {err}")),
                    }
                }
                Incoming::Usages(result) => self.usage.take(result),
                // (One that can't be told leaves what was last said)
                Incoming::Plan(of, result) => {
                    if self.plan.of == of
                        && let Ok(usage) = result
                    {
                        self.plan.usage = usage;
                    }
                }
                Incoming::Done(id, result) => {
                    list_again = true;
                    if let Some(chat) = self.open.iter_mut().find(|c| c.id == id) {
                        chat.read_again();
                    }
                    if let Err(err) = result {
                        self.failed(&id, err);
                    }
                }
            }
        }
        if renamed {
            self.keep_tabs();
        }
        if list_again {
            self.list_chats();
        }
    }

    /// Says why something asked of a chat failed: by its message field when it's the one shown, else above the tabs,
    /// where it's seen (2026-12-22: one failing for a chat not open, as Stop in Running, said nothing).
    fn failed(&mut self, id: &str, err: String) {
        let shown = self.at.checked_sub(1).filter(|i| self.open.get(*i).is_some_and(|c| c.id == id && self.shows(&c.project)));
        match shown {
            Some(i) => self.open[i].note = Some(err),
            None => {
                let name = self.open.iter().find(|c| c.id == id).map(|c| c.name.clone()).or_else(|| self.running.iter().find(|r| r["chat"].as_str() == Some(id)).and_then(|r| r["name"].as_str().map(str::to_string)));
                self.note = Some(name.map(|name| format!("{name}: {err}")).unwrap_or(err));
            }
        }
    }

    /// Opens a chat's tab (a running one chosen in the list), or shows it when it's open.
    fn show_chat(&mut self, id: &str, project: &str, name: &str) {
        // (A chat of another project opened while only this project's show: every project's show, so it's there)
        if !self.all && !self.shows(project) {
            self.all = true;
            self.keep(ALL_KEY, json!(true));
        }
        self.on_usage = false;
        match self.open.iter().position(|c| c.id == id) {
            Some(at) => self.at = at + 1,
            None => {
                self.open.push(OpenChat::new(id.to_string(), project.to_string(), name.to_string()));
                self.at = self.open.len();
            }
        }
        self.bring_chats = true;
        (self.wake)();
        self.keep_tabs();
    }

    fn close(&mut self, at: usize) {
        if at < self.open.len() {
            self.open.remove(at);
            if self.at > at {
                self.at -= 1;
            }
            self.at = self.at.min(self.open.len());
            self.keep_tabs();
        }
    }

    /// The AI tab: the Guide or a chat beside the Running list. `guide` draws the Guide.
    pub fn ui(&mut self, ui: &mut Ui, guide: impl FnOnce(&mut Ui)) {
        if !self.restored {
            self.restore();
        }
        self.receive();
        self.dialogs_ui(ui);
        let options = fabric_ui::widgets::SplitOptions::horizontal("Chats and running", 420.0).min(SPLIT_MIN, SPLIT_MIN).alone_first(SplitPane::First);
        // (A chat opened from Running while one side shows: its side comes forward)
        if std::mem::take(&mut self.bring_chats) {
            ui.show_split_pane("ai-split", SplitPane::First);
        }
        let panel = std::cell::RefCell::new(self);
        let single = panel.borrow().single;
        let mut guide = Some(guide);
        ui.split_collapsing(
            "ai-split",
            options,
            ("Chats", "Running"),
            single,
            |ui| {
                let whole = ui.max_rect();
                let inner = fabric_ui::Rect::from_min_max(whole.min, fabric_ui::vec2((whole.max.x - 6.0).max(whole.min.x), whole.max.y));
                let mut pane = ui.child_ui(inner, fabric_ui::Direction::Vertical);
                panel.borrow_mut().chats_ui(&mut pane, &mut guide)
            },
            |ui| {
                let whole = ui.max_rect();
                let inner = fabric_ui::Rect::from_min_max(fabric_ui::vec2((whole.min.x + 6.0).min(whole.max.x), whole.min.y), whole.max);
                let mut pane = ui.child_ui(inner, fabric_ui::Direction::Vertical);
                panel.borrow_mut().running_ui(&mut pane)
            },
        );
    }

    /// Whether a chat of `project` has its tab shown, as the filter says.
    fn shows(&self, project: &str) -> bool {
        self.all || taskproxy::shell_view::open_project_path(&self.app).is_some_and(|open| same_path(&open, project))
    }

    /// The tabs, and the Guide or the chat shown.
    fn chats_ui(&mut self, ui: &mut Ui, guide: &mut Option<impl FnOnce(&mut Ui)>) {
        let (_, pressed) = crate::widgets::action_row(
            ui,
            |ui| {
                let label = if self.single { "Show Both" } else { "One at a Time" };
                if crate::widgets::icon_button(ui, if self.single { "table-columns" } else { "square" }, label, "secondary").clicked() {
                    self.single = !self.single;
                    self.keep(SINGLE_KEY, json!(self.single));
                }
            },
            &[Action::icon(NEW_CHAT, "plus", "success")],
        );
        if pressed[0].clicked() {
            self.note = None;
            self.start_new_chat();
        }
        if let Some(note) = self.note.clone()
            && crate::widgets::alert(ui, &note, "danger", true)
        {
            self.note = None;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Tabs for");
            let mut scope = usize::from(self.all);
            let r = ui.segmented(&mut scope, &SCOPES);
            if r.changed() {
                self.all = scope == 1;
                self.keep(ALL_KEY, json!(self.all));
            }
        });
        // The chats whose tabs show, as places in `open`
        let open_project = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        let visible: Vec<usize> = (0..self.open.len()).filter(|i| self.shows(&self.open[*i].project)).collect();
        let mut names: Vec<String> = vec![GUIDE.to_string(), USAGE.to_string()];
        for i in &visible {
            let chat = &self.open[*i];
            names.push(if same_path(&chat.project, &open_project) { chat.name.clone() } else { format!("{} ({})", chat.name, project_name(&chat.project)) });
        }
        let shown: Vec<&str> = names.iter().map(String::as_str).collect();
        // (The chat shown hidden by the filter: the Guide, until it shows again)
        let mut at = self.at.checked_sub(1).and_then(|i| visible.iter().position(|v| *v == i)).map_or(usize::from(self.at == 0 && self.on_usage), |p| p + FIXED);
        let was = at;
        let bar = ui.tab_bar("ai-tabs", &mut at, &shown, TabBarOptions { closable: true, reorderable: true, pinned: FIXED, ..Default::default() });
        let of = |n: usize| n.checked_sub(FIXED).and_then(|p| visible.get(p).copied());
        let mut close = bar.closed.and_then(of);
        for (n, response) in bar.tabs.iter().enumerate().skip(FIXED) {
            let Some(i) = of(n) else { continue };
            ui.context_menu(response, |ui| {
                if ui.menu_item("Rename").clicked() {
                    self.renaming = Some((self.open[i].id.clone(), self.open[i].name.clone()));
                }
                if ui.menu_item("Close").clicked() {
                    close = Some(i);
                }
                if ui.menu_item("Delete").clicked() {
                    self.deleting = Some(self.open[i].id.clone());
                }
            });
        }
        // Moved among the tabs shown: to the place of the one it went to (the Guide and Usage stay first)
        if let Some((from, to)) = bar.moved
            && let (Some(from), Some(to)) = (of(from), of(to))
        {
            let chat = self.open.remove(from);
            self.open.insert(to, chat);
            self.at = to + 1;
            self.keep_tabs();
        } else if bar.changed && at != was {
            self.at = of(at).map_or(0, |i| i + 1);
            self.on_usage = at == 1;
            self.keep_tabs();
        }
        if let Some(c) = close {
            self.close(c);
        }
        let showing = self.at.checked_sub(1).filter(|i| visible.contains(i) && *i < self.open.len());
        match showing {
            Some(index) => self.chat_ui(ui, index),
            None if self.at == 0 && self.on_usage => {
                if self.usage.ui(ui) {
                    self.call("ai_plan_usages", json!({}), Incoming::Usages);
                }
            }
            None => {
                if let Some(guide) = guide.take() {
                    guide(ui);
                }
            }
        }
    }

    fn start_new_chat(&mut self) {
        let projects = chat_projects(&self.app);
        let open = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        let project = projects.iter().position(|p| p.path == open).unwrap_or(0);
        let models = self.models.clone().unwrap_or_default();
        let model = crate::ai::pick(&self.app, &models, None, "ai-chat").and_then(|m| models.iter().position(|k| *k == m)).unwrap_or(0);
        self.new_chat = Some(NewChat { name: String::new(), model, project, mode: 0 });
    }

    /// The New Chat, Rename and Delete dialogs, when open.
    fn dialogs_ui(&mut self, ui: &mut Ui) {
        if let Some(mut new_chat) = self.new_chat.take() {
            let projects = chat_projects(&self.app);
            let models = self.models.clone().unwrap_or_default();
            let on = crate::ai::is_on(&self.app, "ai-chat");
            let ready = on && !projects.is_empty() && !models.is_empty();
            let hint = if !on {
                Some("AI Chats is off: turn it on in Settings' AI tab, under Use AI For.")
            } else if models.is_empty() {
                Some("Add an AI provider and its models in Settings' AI tab first.")
            } else if projects.is_empty() {
                Some("Add a project to Task Proxy first: a chat is about one.")
            } else {
                None
            };
            let mut open = true;
            let answer = DialogForm::new(NEW_CHAT, &[Action::icon("Start Chat", "send", "success").enabled(ready)]).width(520.0).hint(hint).show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Name", &mut new_chat.name, &format!("Chat {}", self.open.len() + 1), false);
                let labels: Vec<&str> = models.iter().map(|m| m.label.as_str()).collect();
                if !labels.is_empty() {
                    ui.combo("Model", &mut new_chat.model, &labels);
                }
                let names: Vec<&str> = projects.iter().map(|p| p.name.as_str()).collect();
                if !names.is_empty() {
                    crate::widgets::select(ui, "Project", &mut new_chat.project, &names);
                }
                ui.combo("Permissions", &mut new_chat.mode, &MODES);
                ui.wrapped_label(if new_chat.mode == 1 {
                    "Auto works without asking about each step. What isn't clearly safe and part of what you asked for still asks you. The check can be wrong, so use it where a mistake can be undone."
                } else {
                    "Ask First asks you before each file it changes and each command it runs."
                });
            });
            if answer.pressed == Some(0) && ready {
                let model = &models[new_chat.model.min(models.len() - 1)];
                let project = &projects[new_chat.project.min(projects.len() - 1)];
                self.call("ai_chat_new", json!({ "name": new_chat.name.trim(), "model": { "provider": model.provider, "model": model.model }, "project": project.path, "auto": new_chat.mode == 1 }), Incoming::Created);
            } else if open && !answer.cancelled {
                self.new_chat = Some(new_chat);
            }
        }
        if let Some((id, mut name)) = self.renaming.take() {
            let mut open = true;
            let answer = DialogForm::new("Rename Chat", &[Action::new("Rename", "primary").enabled(!name.trim().is_empty())]).width(440.0).show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Name", &mut name, "The chat's name", false);
            });
            if answer.pressed == Some(0) && !name.trim().is_empty() {
                if let Some(chat) = self.open.iter_mut().find(|c| c.id == id) {
                    chat.name = name.trim().to_string();
                    let project = chat.project.clone();
                    self.call("ai_chat_rename", json!({ "project": project, "chat": id, "name": name.trim() }), move |r| Incoming::Done(id, r));
                    self.keep_tabs();
                }
            } else if open && !answer.cancelled {
                self.renaming = Some((id, name));
            }
        }
        if let Some(id) = self.deleting.take() {
            let name = self.open.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_default();
            let mut open = true;
            let answer = DialogForm::new("Delete Chat", &[]).width(440.0).danger(Some(Action::icon("Delete", "trash", "danger"))).show(ui, &mut open, |ui| {
                ui.wrapped_label(&format!("Delete {name} and all its messages? This can't be undone."));
            });
            if answer.danger {
                if let Some(chat) = self.open.iter().find(|c| c.id == id) {
                    let project = chat.project.clone();
                    self.call("ai_chat_delete", json!({ "project": project, "chat": id }), move |r| Incoming::Deleted(id, name, r));
                }
            } else if open && !answer.cancelled {
                self.deleting = Some(id);
            }
        }
    }

    /// Every chat answering now, in any project, each with its Stop; then the open project's other chats.
    fn running_ui(&mut self, ui: &mut Ui) {
        crate::widgets::strong(ui, "Running");
        if self.running.is_empty() {
            ui.weak("No chats are answering now.");
        } else {
            self.running_list_ui(ui);
        }
        self.project_chats_ui(ui);
    }

    /// The open project's chats that aren't open as tabs, newest first: clicked, a chat opens.
    fn project_chats_ui(&mut self, ui: &mut Ui) {
        let Some(project) = self.listed_for.clone() else { return };
        // (A running one is in Running)
        let closed: Vec<Value> = self.listed.iter().filter(|c| !self.open.iter().any(|o| c["id"].as_str() == Some(o.id.as_str())) && c["running"] != true).cloned().collect();
        ui.add_space(crate::layout::SECTION_GAP);
        crate::widgets::strong(ui, &format!("Chats in {}", project_name(&project)));
        if closed.is_empty() {
            ui.weak(if self.listed.is_empty() { "None yet: New Chat starts one." } else { "Every one is open." });
            return;
        }
        let mut chosen = None;
        for chat in &closed {
            let (id, name) = (chat["id"].as_str().unwrap_or_default(), chat["name"].as_str().unwrap_or("Chat"));
            if ui.push_id(("closed", id), |ui| crate::widgets::icon_button(ui, "comment", name, "secondary").clicked()) {
                chosen = Some((id.to_string(), name.to_string()));
            }
        }
        if let Some((id, name)) = chosen {
            self.show_chat(&id, &project, &name);
        }
    }

    fn running_list_ui(&mut self, ui: &mut Ui) {
        let now = chrono::Utc::now().timestamp_millis();
        let mut chosen = None;
        let mut stop = None;
        for running in self.running.clone() {
            let id = running["chat"].as_str().unwrap_or_default().to_string();
            ui.push_id(("running", id.as_str()), |ui| {
                ui.add_space(crate::layout::ROW_GAP);
                let name = running["name"].as_str().unwrap_or("Chat");
                let (left, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::icon_button(ui, "comment", name, "secondary").clicked(), &[Action::icon("Stop", "stop", "danger")]);
                if left {
                    chosen = Some((id.clone(), running["project"].as_str().unwrap_or_default().to_string(), name.to_string()));
                }
                if pressed[0].clicked() {
                    stop = Some(id.clone());
                }
                let seconds = (now - running["started"].as_i64().unwrap_or(now)).max(0) / 1000;
                ui.small(&format!("{} · {} · {}", project_name(running["project"].as_str().unwrap_or_default()), state_text(&running), elapsed(seconds)));
                ui.small(&model_line(&running));
            });
        }
        if let Some((id, project, name)) = chosen {
            self.show_chat(&id, &project, &name);
        }
        if let Some(id) = stop {
            self.call("ai_chat_stop", json!({ "chat": id }), move |r| Incoming::Done(id, r));
        }
        // (Its time counts up while it runs)
        ui.ctx().request_repaint_after(1.0);
    }

    /// A chat: its messages, what it's writing or asking now, and the message being written. Where the panel is too
    /// short for both, it all scrolls, so Send can always be reached.
    fn chat_ui(&mut self, ui: &mut Ui, index: usize) {
        let Some(chat) = self.open.get(index) else { return };
        let (whole, room) = (ui.max_rect(), ui.available_height());
        if room.is_finite() && room < chat.input_height + LEAST_MESSAGES {
            let id = chat.id.clone();
            ui.scroll_area(("ai-chat", id), room, |ui| self.chat_body(ui, index, whole, Some(LEAST_MESSAGES)));
        } else {
            self.chat_body(ui, index, whole, None);
        }
    }

    /// The chat, its messages `height` tall, else in what the message being written leaves of the room; files dropped
    /// anywhere on `whole` are given with the message.
    fn chat_body(&mut self, ui: &mut Ui, index: usize, whole: fabric_ui::Rect, height: Option<f32>) {
        let Some(chat) = self.open.get_mut(index) else { return };
        if (chat.chat.is_none() || chat.stale) && !chat.reading {
            (chat.reading, chat.stale) = (true, false);
            chat.reads += 1;
            let read = chat.reads;
            let (id, project) = (chat.id.clone(), chat.project.clone());
            let then = id.clone();
            self.call("ai_chat_get", json!({ "project": project, "chat": id }), move |r| Incoming::Chat(then, read, r));
        }
        let chat = &mut self.open[index];
        let Some(found) = chat.chat.clone() else {
            ui.weak("Reading the chat…");
            return;
        };
        if found["missing"] == true {
            crate::widgets::alert(ui, chat.note.as_deref().unwrap_or("This chat isn't there any more."), "warning", false);
            return;
        }
        let running = self.running.iter().find(|r| r["chat"].as_str() == Some(chat.id.as_str())).cloned();
        let models = self.models.clone().unwrap_or_default();
        // Dropped on the chat: given with the next message
        for file in ui.take_dropped_files(whole) {
            let dropped = Attached::Dropped(file);
            if !chat.attached.contains(&dropped) {
                chat.attached.push(dropped);
            }
        }
        if found["trusted"] == false {
            crate::widgets::alert(ui, "This project isn't trusted in Task Proxy, so the chat can't change its files or run commands: it answers from what you give it. Trust the project to let it work there.", "info", false);
        }
        let mut answer: Option<(bool, Value)> = None;
        let mut link = None;
        let room = height.unwrap_or_else(|| (ui.available_height() - chat.input_height).max(LEAST_MESSAGES));
        ui.scroll_area(("ai-chat-messages", chat.id.as_str()), room, |ui| {
            // (Only those near what's in view are drawn, however long the chat)
            for (n, message) in found["chat"]["messages"].as_array().into_iter().flatten().enumerate() {
                if let Some(Some(followed)) = ui.near_view(("message", n), None, false, |ui| message_ui(ui, message)) {
                    link = Some(followed);
                }
            }
            if let Some(running) = &running {
                ui.add_space(crate::layout::ROW_GAP);
                crate::widgets::strong(ui, &model_line(running));
                let written = running["text"].as_str().unwrap_or_default();
                if !written.is_empty() {
                    crate::webui_md::markdown_growing_ui(ui, &chat.id, written, crate::webui_md::Reading::WEB);
                }
                ui.weak(&state_text(running));
                if running["inAuto"] == true && found["chat"]["auto"] == false {
                    ui.weak(LEAVING_AUTO);
                }
                if let Some(waiting) = running["waiting"].as_object() {
                    let about = waiting.get("about").and_then(Value::as_str).unwrap_or_default();
                    crate::widgets::alert(ui, &format!("It asks to: {about}"), "warning", false);
                    if let Some(why) = waiting.get("why").and_then(Value::as_str) {
                        ui.wrapped_label(&format!("Auto left this to you: {why}"));
                    }
                    if let Some(input) = waiting.get("input").filter(|i| !i.is_null()) {
                        // (Open, unless the line above already says all of it: a file's new text was closed away beside
                        // Allow, 2026-12-22)
                        let told = matches!(waiting.get("tool").and_then(Value::as_str), Some("run_command" | "read_file" | "Bash" | "WebFetch" | "WebSearch"));
                        ui.collapsing("What it would use", !told, |ui| {
                            ui.scroll_area("would-use", 240.0, |ui| {
                                ui.small(&would_use(input));
                            });
                        });
                    }
                    let (deny, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::button(ui, "Deny", "secondary").clicked(), &[Action::icon("Allow", "check", "success")]);
                    if deny {
                        answer = Some((false, running["waiting"].clone()));
                    } else if pressed[0].clicked() {
                        answer = Some((true, running["waiting"].clone()));
                    }
                }
            }
        });
        if let Some(link) = link.filter(|l| l.starts_with("https://") || l.starts_with("http://") || l.starts_with("mailto:")) {
            let then = chat.id.clone();
            self.call("open_url", json!({ "url": link }), move |r| Incoming::Done(then, r.map(|_| Value::Null)));
        }
        let chat = &mut self.open[index];
        let id = chat.id.clone();
        if let Some((approved, waiting)) = answer {
            let then = id.clone();
            self.call("ai_chat_approve", json!({ "chat": id, "approved": approved, "waiting": waiting }), move |r| Incoming::Done(then, r));
        }
        let top = ui.cursor().y;
        self.input_ui(ui, index, running.is_some(), &models, whole.height());
        let used = ui.cursor().y - top;
        if let Some(chat) = self.open.get_mut(index)
            && (chat.input_height - used).abs() > 0.5
        {
            chat.input_height = used;
            ui.request_repaint();
        }
    }

    /// Asks how much of the plan the chat's model runs on is used: when another chat's model shows, when a reply ends,
    /// and now and then while it shows.
    fn ask_plan(&mut self, ui: &mut Ui, of: &(String, String), answering: bool) {
        let every = if answering { PLAN_ANSWERING } else { PLAN_IDLE };
        if self.plan.of != *of {
            self.plan = Plan { of: of.clone(), ..Plan::default() };
        }
        let ended = self.plan.answering && !answering;
        self.plan.answering = answering;
        if of.0.is_empty() {
            return;
        }
        let left = self.plan.asked.map(|at| every.saturating_sub(at.elapsed())).unwrap_or_default();
        if !ended && !left.is_zero() {
            ui.ctx().request_repaint_after(left.as_secs_f64());
            return;
        }
        self.plan.asked = Some(std::time::Instant::now());
        ui.ctx().request_repaint_after(every.as_secs_f64());
        let then = of.clone();
        self.call("ai_plan_usage", json!({ "provider": of.0, "model": of.1 }), move |r| Incoming::Plan(then, r));
    }

    /// The message being written, what's given with it, the model, and Send (Stop while it answers), in a chat drawn
    /// `room` tall: the message's box never takes over half of it, so Send stays in view.
    fn input_ui(&mut self, ui: &mut Ui, index: usize, answering: bool, models: &[AiModel], room: f32) {
        let (app, wake) = (self.app.clone(), self.wake.clone());
        let chat = &mut self.open[index];
        let found = chat.chat.clone().unwrap_or_default();
        ui.add_space(crate::layout::ROW_GAP);
        if let Some(note) = chat.note.clone()
            && crate::widgets::alert(ui, &note, "danger", true)
        {
            chat.note = None;
        }
        if !chat.attached.is_empty() {
            let names: Vec<String> = chat.attached.iter().map(Attached::name).collect();
            let id = format!("ai-attached-{}", chat.id);
            // (Many scroll in a few rows of their own, never growing over the messages)
            let most = crate::widgets::button_height(ui) * 3.0;
            if let Some(removed) = ui.scroll_area_fitted(id.as_str(), most, |ui| crate::pickers::chips(ui, &id, "paperclip", &names, |n| n.to_string())) {
                chat.attached.remove(removed);
            }
        }
        if let Some(picker) = chat.picker.as_mut() {
            let chosen: Vec<String> = chat.attached.iter().filter_map(|a| if let Attached::Project(p) = a { Some(p.clone()) } else { None }).collect();
            chat.attached.extend(picker.dialog(ui, "Add Files", &chosen).into_iter().map(|p| Attached::Project(p.path)));
        }
        // (Enter adds a line, as Shift+Enter does: only Send sends)
        let options = fabric_ui::widgets::TextBoxOptions { rows: 3, most: room * 0.5, ..Default::default() };
        let field = ui.push_id(("ai-chat-field", chat.id.as_str()), |ui| crate::widgets::message_box(ui, &mut chat.message, None, MESSAGE_HINT, options, ""));
        ui.access(&field, Role::MultilineTextInput, MESSAGE_HINT);
        let model_now = (found["chat"]["model"]["provider"].as_str().unwrap_or_default().to_string(), found["chat"]["model"]["model"].as_str().unwrap_or_default().to_string());
        self.ask_plan(ui, &model_now, answering);
        let limits = crate::ai_usage::limits(&self.plan.usage);
        let chat = &mut self.open[index];
        let mut model_at = models.iter().position(|m| m.provider == model_now.0 && m.model == model_now.1).unwrap_or(usize::MAX);
        let ready = (!chat.message.trim().is_empty() || !chat.attached.is_empty()) && !chat.sending;
        let action = if answering { Action::icon("Stop", "stop", "danger") } else { Action::icon("Send", "send", "success").enabled(ready) };
        let mut add_files = false;
        let mut model_changed = false;
        let mut mode = usize::from(found["chat"]["auto"] == true);
        let mut mode_changed = false;
        let mut choices = |ui: &mut Ui| {
            ui.horizontal_wrapped(|ui| {
                add_files = crate::widgets::icon_button(ui, "paperclip", "Add Files", "secondary").clicked();
                let mut labels: Vec<&str> = models.iter().map(|m| m.label.as_str()).collect();
                if model_at == usize::MAX {
                    labels.push("A model no longer set up");
                    model_at = labels.len() - 1;
                }
                model_changed = ui.combo("Model", &mut model_at, &labels).changed();
                mode_changed = ui.combo("Permissions", &mut mode, &MODES).changed();
            });
        };
        // (With a plan's usage, that's what's beside Send or Stop)
        let (_, pressed) = if limits.is_empty() {
            crate::widgets::action_row(ui, choices, &[action])
        } else {
            choices(ui);
            ui.add_space(crate::layout::ROW_GAP);
            let plan = self.plan.usage["plan"].as_str().unwrap_or_default();
            // (In brief where they'd put Send on a row of its own)
            let t = ui.theme().clone();
            let need: f32 = limits.iter().map(|l| ui.layout_text(&l.short, t.small_text_size, None).size.x + t.item_spacing.x).sum();
            let brief = need + action.width(ui) > ui.available_width();
            crate::widgets::action_row(
                ui,
                |ui| {
                    for limit in &limits {
                        let label = ui.small(if brief { &limit.brief } else { &limit.short });
                        ui.tooltip(&label, &format!("{plan} plan. {}", limit.full));
                    }
                },
                &[action],
            )
        };
        // (The choices show what's kept: one on its way is said, and shows once it's kept)
        if let Some(to) = chat.changing_to("auto") {
            ui.weak(&format!("Switching to {}…", MODES[usize::from(*to == true)]));
        }
        if let Some(to) = chat.changing_to("model") {
            let label = models.iter().find(|m| to["provider"] == m.provider.as_str() && to["model"] == m.model.as_str()).map(|m| m.label.clone()).unwrap_or_default();
            ui.weak(&format!("Switching to {label}…"));
        }
        if add_files {
            chat.picker.get_or_insert_with(|| crate::pickers::PathPicker::new(app, wake).many().in_project(&chat.project)).open(&[]);
        }
        let (id, project) = (chat.id.clone(), chat.project.clone());
        if model_changed && let Some(model) = models.get(model_at) {
            let change = chat.change("model", json!({ "provider": model.provider, "model": model.model }));
            let then = id.clone();
            self.call("ai_chat_model", json!({ "project": project, "chat": id, "model": { "provider": model.provider, "model": model.model } }), move |r| Incoming::Changed(then, change, r));
            return;
        }
        if mode_changed {
            let change = chat.change("auto", json!(mode == 1));
            let then = id.clone();
            self.call("ai_chat_auto", json!({ "project": project, "chat": id, "auto": mode == 1 }), move |r| Incoming::Changed(then, change, r));
            return;
        }
        let chat = &mut self.open[index];
        if answering && pressed[0].clicked() {
            let then = id.clone();
            self.call("ai_chat_stop", json!({ "chat": id }), move |r| Incoming::Done(then, r));
        } else if !answering && ready && pressed[0].clicked() {
            let attachments: Vec<Value> = chat.attached.iter().map(Attached::sent).collect();
            let text = std::mem::take(&mut chat.message);
            chat.pending = Some((text.clone(), std::mem::take(&mut chat.attached)));
            chat.sending = true;
            let then = id.clone();
            self.call("ai_chat_send", json!({ "project": project, "chat": id, "text": text, "attachments": attachments }), move |r| Incoming::Sent(then, r));
        }
    }
}

/// A message of the chat: who said it, its parts, and under a reply the exact model that wrote it. A link clicked.
fn message_ui(ui: &mut Ui, message: &Value) -> Option<String> {
    let mut link = None;
    ui.add_space(crate::layout::ROW_GAP);
    let reply = message["role"] == "assistant";
    let pieces = message["pieces"].as_array().map(Vec::as_slice).unwrap_or_default();
    // (What Task Proxy gave back from a tool is shown under the call, not as the user's)
    if !reply && pieces.iter().all(|p| p["type"] == "toolResult") {
        for piece in pieces {
            tool_result_ui(ui, piece);
        }
        return None;
    }
    crate::widgets::strong(ui, if reply { "AI" } else { "You" });
    for (n, piece) in pieces.iter().enumerate() {
        ui.push_id(("piece", n), |ui| match piece["type"].as_str().unwrap_or_default() {
            "text" => {
                if let Some(followed) = crate::webui_md::markdown_read_ui(ui, piece["text"].as_str().unwrap_or_default(), crate::webui_md::Reading::WEB) {
                    link = Some(followed);
                }
            }
            "image" => {
                ui.small(&format!("Picture: {}", piece["name"].as_str().unwrap_or_default()));
            }
            "file" => {
                ui.small(&format!("File: {}", piece["name"].as_str().unwrap_or_default()));
            }
            "toolUse" => {
                let name = piece["name"].as_str().unwrap_or_default();
                ui.collapsing(&format!("Used {name}"), false, |ui| {
                    ui.small(&serde_json::to_string_pretty(&piece["input"]).unwrap_or_default());
                });
            }
            "toolResult" => tool_result_ui(ui, piece),
            "approval" => {
                let about = piece["about"].as_str().unwrap_or_default();
                ui.small(&if piece["auto"] == true { format!("Allowed by Auto: {about}") } else if piece["approved"] == true { format!("Allowed: {about}") } else { format!("Denied: {about}") });
            }
            "note" => {
                let text = piece["text"].as_str().unwrap_or_default();
                crate::widgets::alert(ui, text, if text == "Stopped." { "info" } else { "danger" }, false);
            }
            _ => {}
        });
    }
    if reply {
        ui.small(&model_line(message));
    }
    link
}

fn tool_result_ui(ui: &mut Ui, piece: &Value) {
    let title = if piece["error"] == true { "It failed" } else { "It returned" };
    ui.push_id(("result", piece["id"].as_str().unwrap_or_default()), |ui| {
        ui.collapsing(title, false, |ui| {
            ui.small(piece["text"].as_str().unwrap_or_default());
        });
    });
}

/// The model a reply or a running chat is with, and the exact model it ran as when said.
fn model_line(of: &Value) -> String {
    let chosen = of["modelName"].as_str().map(str::to_string).or_else(|| of["model"]["model"].as_str().map(str::to_string)).unwrap_or_default();
    match of["ranAs"].as_str().filter(|r| !r.is_empty()) {
        Some(ran_as) if ran_as != chosen && !chosen.ends_with(ran_as) => format!("{ran_as} · {chosen}"),
        Some(ran_as) => ran_as.to_string(),
        None => format!("{chosen} · its version wasn't said"),
    }
}

/// What a running chat is doing, in words.
fn state_text(running: &Value) -> String {
    match running["state"].as_str().unwrap_or_default() {
        "writing" => String::from("Writing…"),
        "waiting" => String::from("Waiting for your answer"),
        "tool" => String::from("Using a tool…"),
        "checking" => String::from("Checking whether it can go ahead…"),
        _ => String::from("Thinking…"),
    }
}

fn elapsed(seconds: i64) -> String {
    if seconds < 60 { format!("{seconds}s") } else { format!("{}m {}s", seconds / 60, seconds % 60) }
}

/// The projects a chat can be about: Task Proxy's, and the open one when it isn't among them.
fn chat_projects(app: &AppCtx) -> Vec<taskproxy::shell_view::ProjectEntry> {
    let mut projects = taskproxy::shell_view::projects(app);
    if let Some(open) = taskproxy::shell_view::open_project_path(app)
        && !projects.iter().any(|p| same_path(&p.path, &open))
    {
        projects.insert(0, taskproxy::shell_view::ProjectEntry { name: project_name(&open), path: open });
    }
    projects
}

/// Whether two paths name one folder, whichever slashes they're written with.
fn same_path(a: &str, b: &str) -> bool {
    a.replace('\\', "/").trim_end_matches('/') == b.replace('\\', "/").trim_end_matches('/')
}

fn project_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string())
}

/// What a tool was given, each part under its name as its own text, with nothing in it hidden.
fn would_use(input: &Value) -> String {
    let shown = match input.as_object() {
        Some(parts) => parts.iter().map(|(name, value)| format!("{name}:\n{}", value.as_str().map(str::to_string).unwrap_or_else(|| serde_json::to_string_pretty(value).unwrap_or_default()))).collect::<Vec<_>>().join("\n\n"),
        None => serde_json::to_string_pretty(input).unwrap_or_default(),
    };
    taskproxy::common::plainly(&shown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_guide::tests::until;
    use fabric_ui::{Harness, vec2};

    /// An app with the project Shop open at `root` (its folder made) and trusted, chats on, and a played command
    /// provider whose each run `play` answers.
    async fn played(dir: &std::path::Path, root: &std::path::Path, play: impl Fn(taskproxy::os::played::Call) -> i32 + Send + Sync + 'static) -> AppCtx {
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Shop", "path": path.clone() } })).unwrap()).await.unwrap();
        let on = json!({ "patch": { "set": { "app-trusted-projects": [path], "app-ai-integrations": { "ai-chat": true } } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(on).unwrap()).await.unwrap();
        let providers = json!({ "settings": { "providers": [{ "name": "Played", "kind": "command", "command": "llm", "models": [{ "id": "opus", "name": "" }] }] } });
        taskproxy::commands::from_window(&app, "taskproxy", "ai_save_settings", Args::new(providers).unwrap()).await.unwrap();
        taskproxy::os::play(&app).pwsh(play);
        app
    }

    /// Steps `h` until `done`, at most 60 seconds, without waiting for the background work to end (a chat answering
    /// is work that goes on until it's stopped).
    fn until_shown(h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool) {
        let started = std::time::Instant::now();
        while !done(h) {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{what}: {}", h.tree().dump());
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn panel_harness(app: &AppCtx) -> (std::rc::Rc<std::cell::RefCell<ChatsPanel>>, Harness<'static>) {
        let panel = std::rc::Rc::new(std::cell::RefCell::new(ChatsPanel::new(app.clone(), Arc::new(|| {}))));
        let drawn = panel.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, |ui| {
            ui.label("The Guide");
        }));
        h.set_size(vec2(1300.0, 900.0)).steps(2);
        (panel, h)
    }

    /// How much of its model's plan is used shows beside the chat's Send, when a limit starts again said once it's
    /// nearly used, and is asked for again once a reply ends. A model that runs on no plan shows none.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_chat_shows_how_much_of_its_models_plan_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        let used = Arc::new(std::sync::atomic::AtomicU32::new(16));
        let now_used = used.clone();
        let app = played(dir.path(), &root, move |mut call| {
            if !call.arg_after("-Command").is_some_and(|c| c.contains("app-server")) {
                call.read_input();
                call.print("Done.");
                // (The reply used some of the plan)
                now_used.store(85, std::sync::atomic::Ordering::SeqCst);
                return 0;
            }
            while let Some(line) = call.read_line() {
                if line.contains("rateLimits/read") {
                    let week = now_used.load(std::sync::atomic::Ordering::SeqCst);
                    let limits = json!({ "planType": "plus", "primary": { "usedPercent": 4, "windowDurationMins": 300, "resetsAt": 1798681190 }, "secondary": { "usedPercent": week, "windowDurationMins": 10080, "resetsAt": 1799249292 } });
                    call.print(&format!("{}\n", json!({ "id": 2, "result": { "rateLimits": limits } })));
                }
            }
            0
        })
        .await;
        let project = root.to_string_lossy().replace('\\', "/");
        let save = |command: &str| json!({ "settings": { "providers": [{ "name": "Played", "kind": "command", "command": command, "models": [{ "id": "opus", "name": "" }] }] } });
        let settings = taskproxy::commands::from_window(&app, "taskproxy", "ai_save_settings", Args::new(save("codex exec -m {model} -")).unwrap()).await.unwrap();
        let provider = settings["providers"][0]["id"].clone();
        let (panel, mut h) = panel_harness(&app);
        let made = taskproxy::commands::from_window(&app, "taskproxy", "ai_chat_new", Args::new(json!({ "name": "Cart", "model": { "provider": provider, "model": "opus" }, "project": project, "attachments": [], "auto": false })).unwrap()).await.unwrap();
        panel.borrow_mut().show_chat(made["id"].as_str().unwrap(), &project, "Cart");
        // Usage, always beside the Guide, shows the same plan, and stays the tab shown in a new panel
        assert!(h.query(Role::Button, "Close Usage").is_none());
        h.click(Role::Tab, USAGE).step();
        until(&mut h, "every plan", &|h| h.query(Role::ProgressIndicator, "Week").is_some_and(|b| b.value.as_deref() == Some("16%")));
        assert!(h.tree().dump().contains("ChatGPT Plus"));
        let (_, mut again) = panel_harness(&app);
        until(&mut again, "kept on Usage", &|h| h.query(Role::Tab, "Cart").is_some() && h.query(Role::ProgressIndicator, "Week").is_some());
        drop(again);
        h.click(Role::Tab, "Cart").step();
        until(&mut h, "the plan", &|h| h.query(Role::Label, "Week: 16% used").is_some());
        let (limit, send) = (h.get(Role::Label, "5 hours: 4% used").rect, h.get(Role::Button, "Send").rect);
        assert!(limit.max.x <= send.min.x && limit.min.y < send.max.y && limit.max.y > send.min.y, "at the left of Send: {limit:?} {send:?}");
        h.focus(Role::MultilineTextInput, MESSAGE_HINT);
        h.type_text("Go");
        h.step();
        // (Its last answer stands for a few seconds: a new one is asked for after them)
        panel.borrow_mut().plan.asked = None;
        h.click(Role::Button, "Send").step();
        until(&mut h, "the reply", &|h| h.query(Role::Paragraph, "Done.").is_some());
        let started = std::time::Instant::now();
        while !h.tree().dump().contains("Week: 85% used, resets ") {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{}", h.tree().dump());
            panel.borrow_mut().plan.asked = None;
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        // Too narrow for when it starts again: said in brief, still beside Send
        h.set_size(vec2(400.0, 900.0)).steps(3);
        let (limit, send) = (h.get(Role::Label, "Week: 85% used").rect, h.get(Role::Button, "Send").rect);
        assert!(limit.max.x <= send.min.x && limit.min.y < send.max.y && limit.max.y > send.min.y, "{limit:?} {send:?}");
    }

    /// New Chat makes a chat in the open project as a tab beside the Guide; a message sent there is answered, with the
    /// model under the reply, and the tab is there again in a new panel.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_chat_is_in_the_open_project_answers_and_is_kept_as_a_tab() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        let sent: Arc<Mutex<String>> = Arc::default();
        let heard = sent.clone();
        let app = played(dir.path(), &root, move |mut call| {
            *heard.lock().unwrap() = call.read_input();
            call.print("The cart total is in cart.rs.");
            0
        })
        .await;
        let (panel, mut h) = panel_harness(&app);
        h.get_label("The Guide");
        h.get(Role::Tab, GUIDE);
        h.click(Role::Button, NEW_CHAT).step();
        until(&mut h, "the dialog", &|h| h.query(Role::Dialog, NEW_CHAT).is_some());
        h.focus(Role::TextInput, "Name");
        h.type_text("Cart");
        h.step();
        h.click(Role::Button, "Start Chat").step();
        until(&mut h, "the chat's tab", &|h| h.query(Role::Tab, "Cart").is_some() && h.query(Role::MultilineTextInput, MESSAGE_HINT).is_some());
        assert!(h.query(Role::Button, "Close Guide").is_none() && h.query(Role::Button, "Close Cart").is_some(), "the Guide stays");
        assert_eq!(panel.borrow().open[0].project, root.to_string_lossy().replace('\\', "/"), "the open project");
        h.focus(Role::MultilineTextInput, MESSAGE_HINT);
        h.type_text("Where's the total?");
        // (Enter only adds a line: Send alone sends)
        h.press(fabric_ui::Key::Enter).step();
        h.type_text("In cart.rs?");
        h.step();
        assert_eq!(panel.borrow().open[0].message, "Where's the total?\nIn cart.rs?");
        h.click(Role::Button, "Send").step();
        until(&mut h, "the reply", &|h| h.query(Role::Paragraph, "The cart total is in cart.rs.").is_some() && h.query(Role::Label, "opus · its version wasn't said").is_some());
        assert!(sent.lock().unwrap().contains("Where's the total?\nIn cart.rs?"));
        assert!(h.query(Role::Label, "No chats are answering now.").is_some(), "it ended");
        // Kept: a new panel has the tab, shown
        drop(h);
        let (_, mut again) = panel_harness(&app);
        until(&mut again, "the kept tab", &|h| h.query(Role::Tab, "Cart").is_some() && h.query(Role::Paragraph, "The cart total is in cart.rs.").is_some());
    }

    /// A chat can be started in Auto and switched back while it's open, each kept with the chat; what Auto leaves to
    /// the user says why.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_chat_is_started_in_auto_says_why_it_asks_and_is_switched_back() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        let app = played(dir.path(), &root, |mut call| {
            let prompt = call.read_input();
            call.print(if prompt.contains("The user refused this") { "Left alone." } else { r#"{"tool": "write_file", "args": {"path": ".env", "text": "A=1"}}"# });
            0
        })
        .await;
        let (panel, mut h) = panel_harness(&app);
        h.click(Role::Button, NEW_CHAT).step();
        until(&mut h, "the dialog", &|h| h.query(Role::ComboBox, "Permissions").is_some());
        h.click(Role::ComboBox, "Permissions").step();
        h.click(Role::ListBoxOption, "Auto").step();
        h.click(Role::Button, "Start Chat").step();
        until(&mut h, "the chat", &|h| h.query(Role::MultilineTextInput, MESSAGE_HINT).is_some());
        h.focus(Role::MultilineTextInput, MESSAGE_HINT);
        h.type_text("Set A");
        h.click(Role::Button, "Send").step();
        until_shown(&mut h, "what it asks", &|h| h.query(Role::Button, "Allow").is_some());
        assert!(h.tree().dump().contains("Auto left this to you: Auto always asks"), "{}", h.tree().dump());
        h.click(Role::Button, "Deny").step();
        until(&mut h, "the reply", &|h| h.query(Role::Paragraph, "Left alone.").is_some());
        let which = json!({ "project": root.to_string_lossy().replace('\\', "/"), "chat": panel.borrow().open[0].id.clone() });
        let kept = async || taskproxy::commands::from_window(&app, "taskproxy", "ai_chat_get", Args::new(which.clone()).unwrap()).await.unwrap()["chat"]["auto"].clone();
        assert_eq!(kept().await, json!(true));
        h.click(Role::ComboBox, "Permissions").step();
        h.click(Role::ListBoxOption, "Ask First").step();
        crate::ui::settle(&mut h);
        assert_eq!(kept().await, json!(false));
    }

    /// A long chat draws only the messages near what's in view; what a tool would do is open beside Allow, unless the
    /// line above says all of it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_long_chat_draws_only_whats_near_the_view_and_shows_what_it_asks_to_do() {
        let dir = tempfile::tempdir().unwrap();
        let app = played(dir.path(), &dir.path().join("shop"), |_| 0).await;
        let (panel, mut h) = panel_harness(&app);
        crate::ui::settle(&mut h);
        let messages: Vec<Value> = (0..600).map(|n| json!({ "role": if n % 2 == 0 { "user" } else { "assistant" }, "modelName": "opus", "pieces": [{ "type": "text", "text": format!("Message {n}.") }] })).collect();
        let mut chat = OpenChat::new("c".into(), "/shop".into(), "Long".into());
        chat.chat = Some(Rc::new(json!({ "trusted": true, "chat": { "name": "Long", "messages": messages, "auto": false } })));
        panel.borrow_mut().open.push(chat);
        panel.borrow_mut().at = 1;
        h.steps(3);
        let drawn = h.tree().dump().matches("Paragraph \"Message ").count();
        assert!(h.query(Role::Paragraph, "Message 0.").is_some() && drawn < 150, "{drawn}: {}", h.tree().dump());
        // What it asks to do is beside Allow
        panel.borrow_mut().open[0].chat = Some(Rc::new(json!({ "trusted": true, "chat": { "name": "Long", "messages": [], "auto": false } })));
        for (tool, open) in [("write_file", true), ("run_command", false)] {
            panel.borrow_mut().running = vec![json!({ "chat": "c", "text": "", "state": "waiting", "waiting": { "tool": tool, "about": "change a.txt", "input": { "text": "the new text" } } })];
            h.steps(3);
            assert!(h.query(Role::Button, "Allow").is_some(), "{}", h.tree().dump());
            assert_eq!(h.tree().dump().contains("the new text"), open, "{tool}: {}", h.tree().dump());
        }
    }

    /// Add Files opens a dialog, and neither it, many files nor a short panel puts the message field or Send out of
    /// reach (2026-12-21: files were listed in the chat itself, pushing both out of the panel).
    #[tokio::test(flavor = "multi_thread")]
    async fn send_stays_in_reach_whatever_is_attached() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        let app = played(dir.path(), &root, |_| 0).await;
        let files: Vec<String> = (10..60).map(|n| format!("a-file-of-the-shop-{n}.rs")).collect();
        for file in &files {
            std::fs::write(root.join(file), "x").unwrap();
        }
        let (panel, mut h) = panel_harness(&app);
        h.set_size(vec2(900.0, 640.0)).steps(2);
        h.click(Role::Button, NEW_CHAT).step();
        until(&mut h, "the dialog", &|h| h.query(Role::Dialog, NEW_CHAT).is_some());
        h.click(Role::Button, "Start Chat").step();
        until(&mut h, "the chat", &|h| h.query(Role::Button, "Add Files").is_some());
        let in_reach = |h: &Harness<'_>, height: f32| {
            for (role, name) in [(Role::MultilineTextInput, MESSAGE_HINT), (Role::Button, "Send")] {
                let rect = h.get(role, name).rect;
                assert!(rect.min.y >= 0.0 && rect.max.y <= height + 0.5, "{name} at {rect:?} in {height}");
            }
        };
        in_reach(&h, 640.0);
        h.click(Role::Button, "Add Files").step();
        until(&mut h, "the files", &|h| h.query(Role::Dialog, "Add Files").is_some() && h.query(Role::TreeItem, &files[1]).is_some());
        in_reach(&h, 640.0);
        h.click(Role::TreeItem, &files[0]).step();
        h.click(Role::TreeItem, &files[1]).step();
        h.click(Role::Button, "Add").step();
        until(&mut h, "added", &|h| h.query(Role::Dialog, "Add Files").is_none());
        assert_eq!(panel.borrow().open[0].attached, files[..2].iter().cloned().map(Attached::Project).collect::<Vec<_>>());
        panel.borrow_mut().open[0].attached = files.iter().cloned().map(Attached::Project).collect();
        h.steps(3);
        crate::ui::settle(&mut h);
        assert!(h.query(Role::Button, &format!("Remove {}", files[49])).is_some(), "all of them shown");
        in_reach(&h, 640.0);
        // Too short for both: the chat scrolls to them
        h.set_size(vec2(900.0, 260.0)).steps(2);
        crate::ui::settle(&mut h);
        h.request(Role::Button, "Send", fabric_ui::AccessAction::ScrollIntoView);
        crate::ui::settle(&mut h);
        let send = h.get(Role::Button, "Send").rect;
        assert!(send.min.y >= 0.0 && send.max.y <= 260.5, "{send:?}");
    }

    /// A long message in a box as tall as its text stops at half the chat, scrolling there, with Send still in view.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_long_message_in_a_fitted_box_leaves_send_in_view() {
        let dir = tempfile::tempdir().unwrap();
        let app = played(dir.path(), &dir.path().join("shop"), |_| 0).await;
        let (panel, mut h) = panel_harness(&app);
        h.set_size(vec2(900.0, 640.0)).steps(2);
        h.click(Role::Button, NEW_CHAT).step();
        until(&mut h, "the dialog", &|h| h.query(Role::Dialog, NEW_CHAT).is_some());
        h.click(Role::Button, "Start Chat").step();
        until(&mut h, "the chat", &|h| h.query(Role::MultilineTextInput, MESSAGE_HINT).is_some());
        let before = h.get(Role::MultilineTextInput, MESSAGE_HINT).rect.height();
        panel.borrow_mut().open[0].message = vec!["line"; 200].join("\n");
        h.click(Role::Button, "Fit height to text").steps(3);
        crate::ui::settle(&mut h);
        let field = h.get(Role::MultilineTextInput, MESSAGE_HINT).rect;
        assert!(field.height() > before * 2.0 && field.height() <= 320.0, "{field:?} from {before}");
        let send = h.get(Role::Button, "Send").rect;
        assert!(field.min.y >= 0.0 && send.max.y <= 640.5, "{field:?}, {send:?}");
    }

    /// A message that couldn't be sent comes back to the field, before anything typed since, whatever else of the chat
    /// was answered while it was sent (2026-12-21: a change of model took it, and typing since lost it).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_not_sent_comes_back_before_what_was_typed_since() {
        let dir = tempfile::tempdir().unwrap();
        let app = played(dir.path(), &dir.path().join("shop"), |_| 0).await;
        let mut panel = ChatsPanel::new(app, Arc::new(|| {}));
        let mut chat = OpenChat::new("c".into(), String::new(), "Cart".into());
        let file = Attached::Project("a.zip".into());
        (chat.sending, chat.pending, chat.message) = (true, Some(("Look at this".into(), vec![file.clone()])), "And that".into());
        panel.open.push(chat);
        panel.inbox.lock().unwrap().push(Incoming::Done("c".into(), Ok(Value::Null)));
        panel.receive();
        assert!(panel.open[0].sending && panel.open[0].pending.is_some(), "still being sent");
        panel.inbox.lock().unwrap().push(Incoming::Sent("c".into(), Err("a.zip can't be given".into())));
        panel.receive();
        let chat = &panel.open[0];
        assert_eq!((chat.message.as_str(), chat.sending, chat.attached.as_slice()), ("Look at this\n\nAnd that", false, [file].as_slice()));
    }

    /// Another project opened, the last one's chats aren't listed as its own while its are read (2026-12-21: one clicked
    /// then was opened, and kept, in the wrong project).
    #[tokio::test(flavor = "multi_thread")]
    async fn another_projects_chats_are_never_listed_as_this_ones() {
        let dir = tempfile::tempdir().unwrap();
        let app = played(dir.path(), &dir.path().join("shop"), |_| 0).await;
        let mut panel = ChatsPanel::new(app, Arc::new(|| {}));
        panel.listed = vec![json!({ "id": "old", "name": "Old" })];
        panel.listed_for = Some("/another/project".into());
        panel.list_chats();
        assert!(panel.listed.is_empty() && panel.listed_for.as_deref() != Some("/another/project"));
        // (The same project read again keeps its rows meanwhile)
        panel.listed = vec![json!({ "id": "new", "name": "New" })];
        panel.list_chats();
        assert_eq!(panel.listed.len(), 1);
    }

    /// A chat made for another project shows its tab, though only the open project's were showing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_chat_made_for_another_project_is_shown() {
        let dir = tempfile::tempdir().unwrap();
        let app = played(dir.path(), &dir.path().join("shop"), |_| 0).await;
        let (panel, mut h) = panel_harness(&app);
        crate::ui::settle(&mut h);
        panel.borrow_mut().all = false;
        panel.borrow().inbox.lock().unwrap().push(Incoming::Created(Ok(json!({ "id": "new", "project": "/another/site", "name": "Menu" }))));
        h.steps(3);
        assert!(h.query(Role::Tab, "Menu (site)").is_some() && h.query(Role::Label, "The Guide").is_none(), "{}", h.tree().dump());
    }

    /// What can't be kept says so and changes nothing shown: the permissions stay as they are, and a chat not deleted
    /// keeps its tab, to try again (2026-12-22: Ask First showed while the chat was still in Auto).
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_change_or_deletion_that_fails_says_so_and_shows_whats_kept() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let app = played(dir.path(), &dir.path().join("shop"), |_| 0).await;
        let (panel, mut h) = panel_harness(&app);
        h.click(Role::Button, NEW_CHAT).step();
        until(&mut h, "the dialog", &|h| h.query(Role::ComboBox, "Permissions").is_some());
        h.focus(Role::TextInput, "Name");
        h.type_text("Cart");
        h.click(Role::ComboBox, "Permissions").step();
        h.click(Role::ListBoxOption, "Auto").step();
        h.click(Role::Button, "Start Chat").step();
        until(&mut h, "the chat", &|h| h.query(Role::MultilineTextInput, MESSAGE_HINT).is_some());
        crate::ui::settle(&mut h);
        let kept = dir.path().join("data/ai-chats");
        let writable = |on: bool| std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(if on { 0o755 } else { 0o555 })).unwrap();
        writable(false);
        h.click(Role::ComboBox, "Permissions").step();
        h.click(Role::ListBoxOption, "Ask First").step();
        crate::ui::settle(&mut h);
        h.steps(3);
        assert_eq!(h.get(Role::ComboBox, "Permissions").value.as_deref(), Some("Auto"), "still in Auto");
        assert!(h.tree().dump().contains("It couldn't be changed: "), "{}", h.tree().dump());
        let delete = |h: &mut Harness<'_>| {
            let id = panel.borrow().open[0].id.clone();
            panel.borrow_mut().deleting = Some(id);
            h.steps(2);
            h.click(Role::Button, "Delete").step();
            crate::ui::settle(h);
            h.steps(3);
        };
        delete(&mut h);
        assert!(h.query(Role::Tab, "Cart").is_some() && h.tree().dump().contains("Cart couldn't be deleted: "), "{}", h.tree().dump());
        writable(true);
        delete(&mut h);
        assert!(h.query(Role::Tab, "Cart").is_none() && panel.borrow().open.is_empty());
    }

    /// In a panel with room for one side, the Guide and chats show first, and a chat clicked in Running comes into view
    /// (2026-12-21: Running showed first, with the Guide and chats behind a strip, and a chat clicked there stayed
    /// hidden).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_narrow_panel_shows_the_chats_first_and_a_chat_clicked_in_running() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        let app = played(dir.path(), &root, |_| 0).await;
        let path = root.to_string_lossy().replace('\\', "/");
        let providers = taskproxy::commands::from_window(&app, "taskproxy", "ai_settings", Args::new(json!({})).unwrap()).await.unwrap();
        let provider = providers["providers"][0]["id"].as_str().unwrap().to_string();
        taskproxy::commands::from_window(&app, "taskproxy", "ai_chat_new", Args::new(json!({ "name": "Early", "model": { "provider": provider, "model": "opus" }, "project": path })).unwrap()).await.unwrap();
        let (_panel, mut h) = panel_harness(&app);
        h.set_size(vec2(480.0, 900.0)).steps(2);
        h.get(Role::Tab, GUIDE);
        h.get(Role::Button, NEW_CHAT);
        h.click(Role::Button, "Running").steps(2);
        until(&mut h, "the project's chats", &|h| h.query(Role::Button, "Early").is_some() && h.query(Role::Tab, GUIDE).is_none());
        h.click(Role::Button, "Early").step();
        until(&mut h, "the chat", &|h| h.query(Role::Tab, "Early").is_some() && h.query(Role::MultilineTextInput, MESSAGE_HINT).is_some());
    }

    /// A chat answering shows in Running, in any tab, and its Stop there stops it; a file dropped on a chat is given
    /// with the next message, and can be taken off.
    #[tokio::test(flavor = "multi_thread")]
    async fn running_lists_a_chat_its_stop_stops_it_and_a_dropped_file_is_attached() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        let app = played(dir.path(), &root, |call| {
            call.wait_until_ended();
            1
        })
        .await;
        let path = root.to_string_lossy().replace('\\', "/");
        let providers = taskproxy::commands::from_window(&app, "taskproxy", "ai_settings", Args::new(json!({})).unwrap()).await.unwrap();
        let provider = providers["providers"][0]["id"].as_str().unwrap().to_string();
        taskproxy::commands::from_window(&app, "taskproxy", "ai_chat_new", Args::new(json!({ "name": "Slow", "model": { "provider": provider, "model": "opus" }, "project": path, "message": "Take your time" })).unwrap()).await.unwrap();
        let (panel, mut h) = panel_harness(&app);
        until_shown(&mut h, "running", &|h| h.query(Role::Button, "Slow").is_some());
        h.click(Role::Button, "Slow").step();
        until_shown(&mut h, "its tab", &|h| h.query(Role::Tab, "Slow").is_some() && h.query(Role::MultilineTextInput, MESSAGE_HINT).is_some());
        // A file dropped on the chat
        let notes = root.join("notes.txt");
        std::fs::write(&notes, "Remember the tax.").unwrap();
        h.drop_files(std::slice::from_ref(&notes), Some(vec2(300.0, 300.0))).steps(2);
        h.get_label("notes.txt");
        assert_eq!(panel.borrow().open[0].attached, vec![Attached::Dropped(notes)]);
        // Stopped from Running
        assert_eq!(h.all(Role::Button).iter().filter(|b| b.label == "Stop").count(), 2, "Running's, and the chat's in place of Send");
        let stop = h.all(Role::Button).into_iter().find(|b| b.label == "Stop").unwrap();
        h.click_at(stop.rect.center()).step();
        until(&mut h, "stopped", &|h| h.query(Role::Label, "No chats are answering now.").is_some());
        until(&mut h, "said", &|h| h.query(Role::Label, "Stopped.").is_some());
        assert!(h.query(Role::Button, "Send").is_some());
    }

    /// A chat's tab closed is kept: the project's chats list it, and it opens again from there. A message that can't be
    /// sent (a file of a kind a chat can't take) is back in the field, with what was attached, saying why.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_closed_chat_opens_again_and_a_message_that_cant_be_sent_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        let app = played(dir.path(), &root, |mut call| {
            call.read_input();
            call.print("Hello.");
            0
        })
        .await;
        let (panel, mut h) = panel_harness(&app);
        h.click(Role::Button, NEW_CHAT).step();
        until(&mut h, "the dialog", &|h| h.query(Role::Dialog, NEW_CHAT).is_some());
        h.click(Role::Button, "Start Chat").step();
        until(&mut h, "its tab", &|h| h.query(Role::Tab, "Chat 1").is_some() && h.query(Role::MultilineTextInput, MESSAGE_HINT).is_some());
        // Refused: a file a chat can't take
        let archive = root.join("site.zip");
        std::fs::write(&archive, [0u8, 159, 146, 150]).unwrap();
        h.drop_files(std::slice::from_ref(&archive), Some(vec2(300.0, 300.0))).steps(2);
        h.focus(Role::MultilineTextInput, MESSAGE_HINT);
        h.type_text("Look at this");
        h.step();
        h.click(Role::Button, "Send").step();
        until(&mut h, "refused", &|h| h.all(Role::Alert).iter().any(|a| a.label.contains("site.zip")) || h.all(Role::Label).iter().any(|l| l.label.contains("site.zip") && l.label.len() > 10));
        assert_eq!(h.get(Role::MultilineTextInput, MESSAGE_HINT).value.as_deref(), Some("Look at this"), "the message is kept");
        assert_eq!(panel.borrow().open[0].attached, vec![Attached::Dropped(archive)], "and what was attached");
        // Closed, and opened again from the project's chats
        h.click(Role::Button, "Close Chat 1").step();
        until(&mut h, "listed", &|h| h.query(Role::Tab, "Chat 1").is_none() && h.query(Role::Button, "Chat 1").is_some());
        h.get_label("Chats in shop");
        h.click(Role::Button, "Chat 1").step();
        until(&mut h, "open again", &|h| h.query(Role::Tab, "Chat 1").is_some() && h.query(Role::MultilineTextInput, MESSAGE_HINT).is_some());
        h.get_label("Every one is open.");
    }

    /// Tabs for This Project shows only the open project's chats (the Guide always), All Projects every one open, and the
    /// choice is kept; opening another project's chat from Running shows every project's again, so it's there.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_tabs_show_this_projects_chats_or_every_projects() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        let app = played(dir.path(), &root, |_| 0).await;
        let other = dir.path().join("blog");
        std::fs::create_dir_all(&other).unwrap();
        let providers = taskproxy::commands::from_window(&app, "taskproxy", "ai_settings", Args::new(json!({})).unwrap()).await.unwrap();
        let model = json!({ "provider": providers["providers"][0]["id"], "model": "opus" });
        let mut made = Vec::new();
        for (name, project) in [("Cart", &root), ("Posts", &other)] {
            let path = project.to_string_lossy().replace('\\', "/");
            let chat = taskproxy::commands::from_window(&app, "taskproxy", "ai_chat_new", Args::new(json!({ "name": name, "model": model, "project": path })).unwrap()).await.unwrap();
            made.push((chat["id"].as_str().unwrap().to_string(), path, name));
        }
        let (panel, mut h) = panel_harness(&app);
        for (id, path, name) in &made {
            panel.borrow_mut().show_chat(id, path, name);
        }
        h.steps(2);
        h.get(Role::Tab, "Cart");
        h.get(Role::Tab, "Posts (blog)");
        h.click(Role::RadioButton, SCOPES[0]).steps(2);
        assert!(h.query(Role::Tab, "Posts (blog)").is_none(), "another project's tab is hidden");
        h.get(Role::Tab, "Cart");
        h.get(Role::Tab, GUIDE);
        h.click(Role::Tab, "Cart").steps(2);
        until(&mut h, "the chat", &|h| h.query(Role::MultilineTextInput, MESSAGE_HINT).is_some());
        crate::ui::settle(&mut h);
        // Kept for the next panel
        drop(h);
        let (panel, mut h) = panel_harness(&app);
        until(&mut h, "kept", &|h| h.query(Role::Tab, "Cart").is_some());
        assert!(h.query(Role::Tab, "Posts (blog)").is_none());
        // Another project's chat opened (as from Running): every project's show
        let (id, path, name) = &made[1];
        panel.borrow_mut().show_chat(id, path, name);
        h.steps(2);
        h.get(Role::Tab, "Posts (blog)");
        assert_eq!(h.get(Role::RadioButton, SCOPES[1]).selected, Some(true));
    }

    /// The running list heard with a piece of the reply in it doesn't get that piece again, and an older list heard
    /// after a newer one is left.
    #[test]
    fn a_reply_piece_already_in_the_list_isnt_added_again() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut panel = ChatsPanel::new(app, Arc::new(|| {}));
        panel.restored = true;
        let list = |text: &str, written: u64, version: u64| json!({ "running": [{ "chat": "c", "name": "C", "project": "", "state": "writing", "text": text, "written": written }], "version": version });
        panel.inbox.lock().unwrap().extend([Incoming::Running(list("Hi", 1, 5)), Incoming::Delta("c".into(), "Hi".into(), 1), Incoming::Delta("c".into(), " there".into(), 2), Incoming::Running(list("", 0, 4))]);
        panel.receive();
        assert_eq!(panel.running[0]["text"], json!("Hi there"));
    }

    /// A chat already answering when the panel is made (asking before a tool, so nothing more is said) shows in
    /// Running at once, from the services' list.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_chat_answering_before_the_panel_is_made_shows_in_running() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        let app = played(dir.path(), &root, |call| {
            call.wait_until_ended();
            1
        })
        .await;
        let providers = taskproxy::commands::from_window(&app, "taskproxy", "ai_settings", Args::new(json!({})).unwrap()).await.unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "ai_chat_new", Args::new(json!({ "name": "Early", "model": { "provider": providers["providers"][0]["id"], "model": "opus" }, "project": path, "message": "Go" })).unwrap()).await.unwrap();
        // (Every word it says has been said before the panel listens)
        std::thread::sleep(std::time::Duration::from_millis(200));
        let (_panel, mut h) = panel_harness(&app);
        until_shown(&mut h, "running", &|h| h.query(Role::Button, "Early").is_some());
        let stop = h.all(Role::Button).into_iter().find(|b| b.label == "Stop").unwrap();
        h.click_at(stop.rect.center()).step();
        until_shown(&mut h, "stopped", &|h| h.query(Role::Label, "No chats are answering now.").is_some());
    }

    /// With chats off, or no models, New Chat says what to set up first and can't start one.
    #[tokio::test(flavor = "multi_thread")]
    async fn new_chat_says_what_to_set_up_first() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let (_, mut h) = panel_harness(&app);
        h.click(Role::Button, NEW_CHAT).step();
        until(&mut h, "the dialog", &|h| h.query(Role::Dialog, NEW_CHAT).is_some());
        h.get_label("AI Chats is off: turn it on in Settings' AI tab, under Use AI For.");
        assert!(h.get(Role::Button, "Start Chat").disabled);
        let on = json!({ "patch": { "set": { "app-ai-integrations": { "ai-chat": true } } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(on).unwrap()).await.unwrap();
        h.steps(2);
        h.get_label("Add an AI provider and its models in Settings' AI tab first.");
        assert!(h.get(Role::Button, "Start Chat").disabled);
    }

    #[test]
    fn a_reply_names_the_exact_model_that_wrote_it() {
        assert_eq!(model_line(&json!({ "model": { "model": "opus" }, "ranAs": "claude-opus-5-5" })), "claude-opus-5-5 · opus");
        assert_eq!(model_line(&json!({ "model": { "model": "claude-opus-5-5" }, "ranAs": "claude-opus-5-5" })), "claude-opus-5-5");
        assert_eq!(model_line(&json!({ "modelName": "Played: llm" })), "Played: llm · its version wasn't said");
    }

    #[test]
    fn a_running_chat_says_what_its_doing() {
        assert_eq!(state_text(&json!({ "state": "waiting" })), "Waiting for your answer");
        assert_eq!(state_text(&json!({ "state": "tool" })), "Using a tool…");
        assert_eq!(elapsed(75), "1m 15s");
    }
}
