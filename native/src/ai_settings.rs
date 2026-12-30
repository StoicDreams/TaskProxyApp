//! Settings' AI tab, as the web one is (`ai-settings.js`, `ai-model-picker.js`, `ai-instructions.js`): Providers (a
//! tab each, set up from a choice with its steps, saved together with Save Providers, changes kept until saved or
//! discarded), Use AI For (the integrations turned on), Default Models (global and the open project's), and
//! Instructions (the built-in ones shown, then the global and project boxes, saved once typing pauses).

use crate::ai_presets::{self as presets, CLAUDE_MODELS, ELSEWHERE, GROUPS, HERE, NO, PRESETS, Preset, YES};
use fabric_ui::{Direction, Rect, Ui, vec2};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

pub const INTEGRATIONS: [(&str, &str, &str); 12] = [
    ("git", "Git commit messages", "Writes the commit message from the files you include."),
    ("review", "Code reviews", "A Review tab in the Git Controller reviews the changes or the whole project."),
    ("pages", "Pages", "Writes or rewrites a part of a page as you edit it."),
    ("scripts", "Scripts", "Writes or changes a PowerShell script open in Files, or in Terminals."),
    ("files", "Files", "Writes or changes any other text file open in Files."),
    ("markdown", "Importing markdown files", "Suggests titles, descriptions, and navigation for imported pages."),
    ("plugins", "Plugins", "Lets plugins set up for a project write drafts with AI, such as a pull request's description, sending what they ask about to your provider."),
    ("tasks", "Tasks", "Suggests which problem each solution answers when pages are imported on the Tasks page."),
    ("setup", "Setup", "The AI Guide on a project's Setup page reads its manifests, CI workflows, scripts and README, and proposes the requirements to add or change."),
    ("ai-chat", "AI Chats", "Chats in Tools' AI tab, each about a project, which can read its files and, as you allow each time, change them and run commands there."),
    ("ai-guide", "AI Guide", "The AI Guide, in Tools' AI tab, answers questions about the screen shown and Task Proxy, and proposes a project's services, parts, triggers and agents from its files, saved only as you choose."),
    ("release", "Release notes", "The Git Controller's Release tab rewrites a release's notes from its commits for the people who use the software."),
];
const PRIVACY: &str = "AI drafts send what you are working on to the provider you choose: the files you include in a commit or review, the page or script you are editing, or the files you import. Ollama and LM Studio keep it on this computer. The tools you use with a subscription, such as Claude Code, Codex, and GitHub Copilot, and the API and cloud providers send it to their servers. Task Proxy's variables and their values, secrets included, are never sent, but with Look at the project on, Claude Code can read any file in the project, such as a .env file or a key kept there, and send it too, as Codex, GitHub Copilot, Cursor, and Qwen Code always can. Every draft lands where you can change it before anything is saved or committed.";
const UNSAVED: &str = "You have changes that aren't saved. Choose Save Providers to keep them. Until then they are lost when Task Proxy closes.";
/// The choices of whose tools Claude Code works with in a chat.
const CHAT_TOOLS: [&str; 2] = ["Its Own", "Task Proxy's"];

/// One provider being set up, with what's typed in its fields.
#[derive(Clone)]
pub struct Card {
    /// As saved (or as it was when the changes were kept).
    pub provider: Value,
    pub preset: Option<&'static str>,
    pub name: String,
    pub reads: bool,
    /// For Claude Code: whether a chat uses Task Proxy's tools only, rather than its own.
    pub task_proxy_tools: bool,
    pub claude: [bool; 3],
    pub here: bool,
    pub host: String,
    pub port: String,
    pub url: String,
    pub region: String,
    pub project: String,
    pub location: String,
    pub command: String,
    /// Another computer's provider: the computer's id, and the provider's id there.
    pub computer: String,
    pub computer_provider: String,
    /// Models typed in: the name shown and the id.
    pub rows: Vec<(String, String)>,
    pub key: String,
    pub clear_key: bool,
    /// Listed models unchecked.
    pub hidden: Vec<String>,
    /// Limits typed in by model: seconds and characters.
    pub limits: BTreeMap<String, (String, String)>,
    pub status: Option<(String, &'static str)>,
    pub step_inputs: HashMap<usize, String>,
    /// A setup step's problem, by step.
    pub step_problems: HashMap<usize, String>,
    /// This card's own number, never another's: a step's answer finds its card by it, as places change when one's
    /// removed.
    uid: u64,
    pub busy: bool,
    /// What it read as when drawn, to tell whether it has changes; None for one new or kept unsaved.
    saved: Option<Value>,
}

impl Card {
    pub fn new(provider: Value, restored: bool) -> Card {
        let has = provider["id"].as_str().is_some_and(|id| !id.is_empty());
        let preset = if has || provider["kind"].as_str().is_some_and(|k| k != "openAi") || provider["baseUrl"].as_str().is_some_and(|u| !u.is_empty()) {
            Some(presets::preset_of(&provider))
        } else {
            None
        };
        let text = |key: &str| provider[key].as_str().unwrap_or_default().to_string();
        let models: Vec<(String, String)> = provider["models"].as_array().into_iter().flatten().map(|m| (m["name"].as_str().unwrap_or_default().to_string(), m["id"].as_str().unwrap_or_default().to_string())).collect();
        let base_url = url::Url::parse(&text("baseUrl")).ok();
        let host = base_url.as_ref().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| String::from("localhost"));
        static VERTEX: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"/projects/([^/]+)/locations/([^/]+)$").expect("pattern"));
        static BEDROCK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^https://bedrock-runtime\.([^.]+)\.").expect("pattern"));
        let vertex = VERTEX.captures(&text("baseUrl")).map(|c| (c[1].to_string(), c[2].to_string()));
        let mut card = Card {
            name: text("name"),
            reads: presets::claude_reads(&text("command")).unwrap_or(true),
            task_proxy_tools: provider["chatTools"] == "taskProxy",
            claude: CLAUDE_MODELS.map(|(id, ..)| if has || restored { models.iter().any(|m| m.1 == id) } else { true }),
            here: presets::is_local_host(&host),
            host: if presets::is_local_host(&host) { String::new() } else { host },
            port: String::new(),
            url: text("baseUrl"),
            region: BEDROCK.captures(&text("baseUrl")).map(|c| c[1].to_string()).unwrap_or_default(),
            project: vertex.as_ref().map(|v| v.0.clone()).unwrap_or_default(),
            location: vertex.map(|v| v.1).unwrap_or_else(|| String::from("global")),
            command: text("command"),
            computer: text("computer"),
            computer_provider: text("computerProvider"),
            rows: models,
            key: text("draftKey"),
            clear_key: provider["clearKey"].as_bool().unwrap_or(false),
            hidden: provider["hidden"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect(),
            limits: provider["limits"].as_object().into_iter().flatten().map(|(model, set)| (model.clone(), (set["timeoutSecs"].as_u64().map(|n| n.to_string()).unwrap_or_default(), set["maxChars"].as_u64().map(|n| n.to_string()).unwrap_or_default()))).collect(),
            status: provider["lastError"].as_str().map(|err| (format!("Last call failed: {err}"), "danger")),
            step_inputs: HashMap::new(),
            step_problems: HashMap::new(),
            uid: {
                static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            },
            busy: false,
            saved: None,
            preset,
            provider,
        };
        card.port = match (&base_url, card.preset.and_then(presets::preset)) {
            (Some(url), _) => url.port().map(|p| p.to_string()).unwrap_or_else(|| String::from("80")),
            (None, Some(p)) => p.port.map(|p| p.to_string()).unwrap_or_default(),
            _ => String::new(),
        };
        if card.preset == Some("azure") {
            card.url = base_url.as_ref().and_then(|u| u.host_str()).map(|h| format!("https://{h}/")).unwrap_or_default();
        }
        if card.preset.is_some() {
            card.chose_preset(has || restored);
        }
        if has && !restored {
            card.saved = Some(card.read());
        }
        card
    }

    /// A choice made: the fields it starts with.
    fn chose_preset(&mut self, kept: bool) {
        let Some(p) = self.preset.and_then(presets::preset) else { return };
        if self.name.is_empty() {
            self.name = p.name.to_string();
        }
        if self.port.is_empty() {
            self.port = p.port.map(|p| p.to_string()).unwrap_or_default();
        }
        if !kept && (p.key == "command" || p.key == "azure" || !p.models.is_empty()) {
            self.rows = p.models.iter().map(|(id, name)| (name.to_string(), id.to_string())).collect();
            if let Some(most) = p.windows_max_chars.filter(|_| cfg!(windows)) {
                for (id, _) in p.models {
                    self.limits.insert(id.to_string(), (String::new(), most.to_string()));
                }
            }
        }
        if self.rows.is_empty() && (p.key == "command" || p.key == "azure") {
            self.rows.push(Default::default());
        }
    }

    pub fn is_new(&self) -> bool {
        self.provider["id"].as_str().is_none_or(str::is_empty)
    }

    pub fn title(&self) -> String {
        let name = self.name.trim();
        if !name.is_empty() {
            return name.to_string();
        }
        self.preset.and_then(presets::preset).map(|p| p.name).filter(|n| !n.is_empty()).unwrap_or("New Provider").to_string()
    }

    fn preset(&self) -> Option<&'static Preset> {
        self.preset.and_then(presets::preset)
    }

    /// Models typed in (or chosen), when this choice has them; None for a server's listed ones.
    fn typed_models(&self) -> Option<Vec<Value>> {
        let p = self.preset()?;
        if p.key == "claude" {
            let others = self.provider["models"].as_array().into_iter().flatten().filter(|m| !CLAUDE_MODELS.iter().any(|c| m["id"] == c.0)).cloned();
            return Some(CLAUDE_MODELS.iter().zip(self.claude).filter(|(_, on)| *on).map(|((id, name, _), _)| json!({ "id": id, "name": name })).chain(others).collect());
        }
        if p.key == "command" || p.key == "azure" || !p.models.is_empty() {
            return Some(
                self.rows
                    .iter()
                    .filter_map(|(shown, value)| {
                        let (shown, id) = (shown.trim(), row_model(shown, value));
                        (!id.is_empty()).then(|| json!({ "name": if shown == id { "" } else { shown }, "id": id }))
                    })
                    .collect(),
            );
        }
        None
    }

    /// The models limits can be set on: chosen, typed in, or listed and checked.
    pub fn limit_models(&self) -> Vec<(String, String)> {
        let list = self.typed_models().unwrap_or_else(|| self.provider["models"].as_array().cloned().unwrap_or_default().into_iter().filter(|m| !self.hidden.iter().any(|h| m["id"] == *h)).collect());
        list.iter().map(|m| (m["id"].as_str().unwrap_or_default().to_string(), m["name"].as_str().filter(|n| !n.is_empty()).or(m["id"].as_str()).unwrap_or_default().to_string())).collect()
    }

    fn base_url(&self) -> String {
        let Some(p) = self.preset() else { return String::new() };
        match p.key {
            "ollama" | "lmstudio" => {
                let port = presets::port_of(&self.port, p.port.unwrap_or(80)).unwrap_or(p.port.unwrap_or(80));
                if self.here { presets::server_url("localhost", port) } else { presets::other_server(&self.host, port).unwrap_or_else(|_| self.host.trim().to_string()) }
            }
            "server" => self.url.trim().to_string(),
            "azure" => presets::azure_url(&self.url).unwrap_or_else(|_| self.url.trim().to_string()),
            "bedrock" => presets::bedrock_url(&self.region).unwrap_or_default(),
            "vertex" => presets::vertex_url(&self.project, &self.location).unwrap_or_default(),
            _ => p.url.unwrap_or_default().to_string(),
        }
    }

    fn command_text(&self) -> String {
        match self.preset() {
            Some(p) if p.key == "claude" => presets::claude_command(self.reads),
            Some(p) if p.key == "command" => self.command.clone(),
            Some(p) => p.command.unwrap_or_default().to_string(),
            None => String::new(),
        }
    }

    /// Why it can't be saved as it is.
    pub fn problem(&self) -> Option<String> {
        let p = self.preset()?;
        let problem = match p.key {
            "ollama" | "lmstudio" => {
                let usual = p.port.unwrap_or(80);
                presets::port_of(&self.port, usual).err().or_else(|| if self.here { None } else { presets::other_server(&self.host, presets::port_of(&self.port, usual).unwrap_or(usual)).err() })
            }
            "azure" => presets::azure_url(&self.url).err(),
            "bedrock" => presets::bedrock_url(&self.region).err(),
            "vertex" => presets::vertex_url(&self.project, &self.location).err(),
            "computer" if self.computer.is_empty() => Some(String::from("Choose one of your computers.")),
            "computer" if self.computer_provider.is_empty() => Some(String::from("Choose which of its providers to use.")),
            _ => None,
        };
        problem.or_else(|| {
            let typed = p.key == "command" || p.key == "azure" || !p.models.is_empty();
            (typed && self.typed_models().is_some_and(|m| m.is_empty())).then(|| format!("Add at least one {}.", if p.key == "azure" { "deployment" } else { "model" }))
        })
    }

    /// What's sent to be saved for it.
    pub fn read(&self) -> Value {
        let p = self.preset();
        let limits: Map<String, Value> = self
            .limit_models()
            .into_iter()
            .filter_map(|(id, _)| {
                let (secs, chars) = self.limits.get(&id).cloned().unwrap_or_default();
                let mut set = Map::new();
                if let Some(n) = presets::limit_of(&secs) {
                    set.insert(String::from("timeoutSecs"), json!(n));
                }
                if let Some(n) = presets::limit_of(&chars) {
                    set.insert(String::from("maxChars"), json!(n));
                }
                (!set.is_empty()).then_some((id, Value::Object(set)))
            })
            .collect();
        let listed = self.provider["models"].as_array().cloned().unwrap_or_default();
        let hidden: Vec<&String> = if self.typed_models().is_some() { Vec::new() } else { self.hidden.iter().filter(|h| listed.iter().any(|m| m["id"] == **h)).collect() };
        let name = self.name.trim();
        let mut update = json!({
            "id": self.provider["id"].as_str().unwrap_or_default(),
            "name": if name.is_empty() { p.map(|p| p.name).unwrap_or_default() } else { name },
            "kind": p.map(|p| p.kind).unwrap_or("openAi"),
            "baseUrl": self.base_url(),
            "command": self.command_text(),
            "hidden": hidden,
            "limits": limits,
        });
        if p.is_some_and(|p| p.kind == "computer") {
            update["computer"] = json!(self.computer);
            update["computerProvider"] = json!(self.computer_provider);
        }
        if let Some(models) = self.typed_models() {
            update["models"] = json!(models);
        }
        if p.is_some_and(|p| p.key == "claude") {
            update["chatTools"] = json!(if self.task_proxy_tools { "taskProxy" } else { "own" });
        }
        if !self.key.trim().is_empty() {
            update["apiKey"] = json!(self.key.trim());
        } else if self.clear_key {
            update["apiKey"] = json!("");
        }
        update
    }

    pub fn changed(&self) -> bool {
        self.saved.as_ref().is_none_or(|saved| *saved != self.read())
    }
}

enum Incoming {
    View(Value),
    Saved(Result<Value, String>, usize),
    Refreshed(String, Result<Value, String>),
    Tested(String, Result<String, String>),
    Started(String),
    /// A setup step's command couldn't start: the card's `uid`, the step, and why.
    StepFailed(u64, usize, String),
    Changed(Value),
    /// The computers connected, for an Another computer provider.
    Computers(Vec<(String, String)>),
    /// A computer's providers (id and name), or why they couldn't be read.
    PeerProviders(String, Result<Vec<(String, String)>, String>),
}

pub struct AiSettings {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub tab: usize,
    /// The saved providers' ids when Save was last pressed, to tell which the save added.
    saved_from: Vec<String>,
    view: Option<Value>,
    asked: bool,
    pub cards: Vec<Card>,
    pub shown: usize,
    /// Where the tab and the provider shown are kept with the project.
    kept_tab: crate::kept_tab::KeptTab,
    kept_card: crate::kept_tab::KeptTab,
    pub dirty: bool,
    edits: usize,
    pub saving: bool,
    pub note: Option<(String, &'static str)>,
    /// Why a choice made in a tab couldn't be kept, said under the tabs until closed (2026-12-09: the failure was
    /// dropped, and the choice shown wasn't the one kept).
    not_kept: Option<String>,
    /// A step just started: its terminal, for Terminals to show.
    pub started: Option<String>,
    /// Manage Ollama and Its Models was chosen, for Settings to show its Local Models tab.
    pub open_local_models: bool,
    /// Instructions: every block, global and the open project's, as a row's Instructions for AI edits its own.
    pub instructions: crate::ai_instructions::Editor,
    /// The computers connected now (id and name), once asked, for an Another computer provider.
    computers: Option<Vec<(String, String)>>,
    /// Each computer's providers, once asked.
    peer_providers: HashMap<String, Result<Vec<(String, String)>, String>>,
    /// Remove Provider asking first: the card's place.
    confirm_remove: Option<usize>,
    /// Use AI For's and Default Models' choices sent, shown until they land.
    chosen: crate::settings::Chosen,
}

impl Drop for AiSettings {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl AiSettings {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> AiSettings {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                if event != "ai-settings-changed" {
                    return;
                }
                if let Ok(mut i) = inbox.lock() {
                    i.push(Incoming::Changed(payload.clone()));
                }
                wake();
            })
        };
        AiSettings {
            listener,
            instructions: crate::ai_instructions::Editor::all(app.clone(), wake.clone()),
            app,
            inbox,
            wake,
            tab: 0,
            kept_tab: crate::kept_tab::KeptTab::new("_aiSettingsTab"),
            kept_card: crate::kept_tab::KeptTab::new("_aiProviderTab"),
            view: None,
            saved_from: Vec::new(),
            asked: false,
            cards: Vec::new(),
            shown: 0,
            dirty: false,
            edits: 0,
            saving: false,
            note: None,
            not_kept: None,
            started: None,
            open_local_models: false,
            computers: None,
            peer_providers: HashMap::new(),
            confirm_remove: None,
            chosen: crate::settings::Chosen::default(),
        }
    }

    /// Asks which computers are connected, and what providers the chosen one has.
    fn ask_computers(&mut self) {
        self.computers = Some(Vec::new());
        self.call("peer_list", json!({}), |r| {
            let list = r.ok()?;
            let connected = list["computers"].as_array()?.iter().filter(|c| c["state"] == "connected").filter_map(|c| Some((c["desktopId"].as_str()?.to_string(), c["name"].as_str().unwrap_or_default().to_string()))).collect();
            Some(Incoming::Computers(connected))
        });
    }

    fn ask_peer_providers(&mut self, computer: &str) {
        self.peer_providers.insert(computer.to_string(), Ok(Vec::new()));
        let peer = computer.to_string();
        self.call("peer_request", json!({ "peer": computer, "cmd": "ai_models_for_peers", "args": {} }), move |r| {
            let read = r.map(|v| v["providers"].as_array().into_iter().flatten().filter_map(|p| Some((p["id"].as_str()?.to_string(), p["name"].as_str().unwrap_or_default().to_string()))).collect());
            Some(Incoming::PeerProviders(peer, read))
        });
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Option<Incoming> + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Some(item) = then(result)
                && let Ok(mut inbox) = inbox.lock()
            {
                inbox.push(item);
            }
            wake();
        });
    }

    /// Reads the saved providers again; discarding throws the changes away.
    pub fn load(&mut self) {
        self.asked = true;
        self.call("ai_settings", json!({}), |r| Some(match r {
            Ok(view) => Incoming::View(view),
            Err(err) => Incoming::Saved(Err(format!("Your AI providers couldn't be loaded: {err}")), usize::MAX),
        }));
    }

    fn windows(&self) -> bool {
        self.view.as_ref().map_or(cfg!(windows), |v| v["os"] == "windows")
    }

    fn draw_cards(&mut self) {
        let providers = self.view.as_ref().and_then(|v| v["providers"].as_array().cloned()).unwrap_or_default();
        self.cards = providers.into_iter().map(|p| Card::new(p, false)).collect();
        self.shown = self.shown.min(self.cards.len().saturating_sub(1));
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
        self.edits += 1;
        self.note = Some((String::from(UNSAVED), "warning"));
    }

    pub fn take_incoming(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::View(view) => {
                    self.view = Some(view);
                    if !self.dirty {
                        self.draw_cards();
                    }
                }
                Incoming::Computers(list) => self.computers = Some(list),
                Incoming::PeerProviders(peer, read) => {
                    self.peer_providers.insert(peer, read);
                }
                Incoming::Changed(view) => {
                    self.view = Some(view);
                    if !self.dirty && !self.saving {
                        self.draw_cards();
                    }
                }
                Incoming::Saved(Err(err), edits) => {
                    if edits != usize::MAX {
                        self.saving = false;
                    }
                    self.note = Some((err, "danger"));
                }
                Incoming::Saved(Ok(view), edits) => {
                    self.saving = false;
                    // (The providers there were when Save was pressed: the settings-changed event can bring the new
                    // ones before the save's own answer, which made a provider just added look old, its models never
                    // listed)
                    let before = std::mem::take(&mut self.saved_from);
                    self.view = Some(view.clone());
                    if self.edits != edits {
                        // Changed while it saved: kept, each card knowing what it was saved as.
                        for (card, saved) in self.cards.iter_mut().zip(view["providers"].as_array().cloned().unwrap_or_default()) {
                            let mut saved = saved;
                            saved["restored"] = json!(true);
                            card.provider = saved;
                        }
                        self.note = Some((String::from("Your providers are saved, but not the changes made while they were being saved. Choose Save Providers to keep those too."), "warning"));
                    } else {
                        self.dirty = false;
                        self.note = Some((String::from("Your providers are saved."), "success"));
                        self.draw_cards();
                    }
                    // A server added just now lists its models.
                    for provider in view["providers"].as_array().into_iter().flatten() {
                        let id = provider["id"].as_str().unwrap_or_default().to_string();
                        if !before.contains(&id) && provider["kind"] != "command" && provider["models"].as_array().is_none_or(Vec::is_empty) {
                            self.refresh(&id);
                        }
                    }
                }
                Incoming::Refreshed(id, result) => {
                    let dirty = self.dirty;
                    if let Some(card) = self.cards.iter_mut().find(|c| c.provider["id"] == id) {
                        card.busy = false;
                        match result {
                            Ok(view) => {
                                if let Some(updated) = view["providers"].as_array().into_iter().flatten().find(|p| p["id"] == id) {
                                    card.provider = updated.clone();
                                    card.status = None;
                                    // (What it's saved as now, read from the provider: read from the card, its changes
                                    // not saved yet counted as saved, and Save Providers left them unsaved)
                                    if card.saved.is_some() {
                                        card.saved = Some(Card::new(updated.clone(), false).read());
                                    }
                                }
                                self.view = Some(view);
                            }
                            Err(err) => card.status = Some((format!("Last call failed: {err}"), "danger")),
                        }
                    }
                    self.dirty = dirty;
                }
                Incoming::Tested(id, result) => {
                    if let Some(card) = self.cards.iter_mut().find(|c| c.provider["id"] == id) {
                        card.busy = false;
                        card.status = Some(match result {
                            Ok(reply) => (reply, "success"),
                            Err(err) => (format!("Last call failed: {err}"), "danger"),
                        });
                    }
                }
                Incoming::Started(name) => self.started = Some(name),
                Incoming::StepFailed(uid, step, err) => {
                    if let Some(card) = self.cards.iter_mut().find(|c| c.uid == uid) {
                        card.step_problems.insert(step, err);
                    }
                }
            }
        }
        if !self.asked {
            self.load();
        }
    }

    fn refresh(&mut self, id: &str) {
        if let Some(card) = self.cards.iter_mut().find(|c| c.provider["id"] == id) {
            card.busy = true;
        }
        let id = id.to_string();
        self.call("ai_models", json!({ "providerId": id }), move |r| Some(Incoming::Refreshed(id, r)));
    }

    pub fn save(&mut self) {
        if self.saving {
            return;
        }
        if self.cards.iter().any(|c| c.preset.is_none()) {
            self.note = Some((String::from("Choose what each new provider uses first, or remove it, then save."), "warning"));
            return;
        }
        let mut problems = Vec::new();
        for card in &mut self.cards {
            if let Some(problem) = card.problem() {
                card.status = Some((problem, "warning"));
                problems.push(card.title());
            }
        }
        if !problems.is_empty() {
            self.note = Some((format!("Nothing was saved. Fix what is said on {} first.", problems.join(", ")), "warning"));
            return;
        }
        self.saving = true;
        self.saved_from = self.cards.iter().filter_map(|c| c.provider["id"].as_str().filter(|id| !id.is_empty()).map(String::from)).collect();
        let edits = self.edits;
        let providers: Vec<Value> = self.cards.iter().map(Card::read).collect();
        self.call("ai_save_settings", json!({ "settings": { "providers": providers } }), move |r| Some(Incoming::Saved(r.map_err(|err| format!("Your providers weren't saved: {err}")), edits)));
    }

    pub fn discard(&mut self) {
        if self.saving {
            return;
        }
        self.dirty = false;
        self.note = None;
        self.draw_cards();
        self.load();
    }

    pub fn add_provider(&mut self) {
        if self.saving {
            return;
        }
        self.cards.push(Card::new(json!({ "id": "", "name": "", "kind": "openAi", "baseUrl": "", "command": "", "models": [], "hidden": [], "keySet": false }), false));
        self.shown = self.cards.len() - 1;
        self.mark_dirty();
    }

    /// Takes in what's come, as drawing does, without drawing.
    #[cfg(test)]
    fn ui_less_take(&mut self) {
        self.take_incoming();
        if let Some(err) = self.chosen.take_failed() {
            self.not_kept = Some(err);
        }
    }

    /// Whether the providers differ from those saved: one added, removed, or changed.
    pub fn has_changes(&self) -> bool {
        let saved: Vec<&str> = self.view.as_ref().and_then(|v| v["providers"].as_array()).into_iter().flatten().map(|p| p["id"].as_str().unwrap_or_default()).collect();
        let shown: Vec<&str> = self.cards.iter().map(|c| c.provider["id"].as_str().unwrap_or_default()).collect();
        saved != shown || self.cards.iter().any(Card::changed)
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.take_incoming();
        if let Some(err) = self.chosen.take_failed() {
            self.not_kept = Some(err);
        }
        self.flush_instructions(false);
        crate::layout::screen_header(ui, "AI", Some(PRIVACY), &[]);
        let app = self.app.clone();
        self.kept_tab.tabs(ui, &app, &mut self.tab, &["Providers", "Use AI For", "Default Models", "Instructions"]);
        if let Some(err) = self.not_kept.clone()
            && crate::widgets::alert(ui, &format!("The choice couldn't be kept: {err}"), "danger", true)
        {
            self.not_kept = None;
        }
        match self.tab {
            0 => self.providers_ui(ui),
            1 => self.integrations_ui(ui),
            2 => self.defaults_ui(ui),
            _ => self.instructions_ui(ui),
        }
    }

    fn providers_ui(&mut self, ui: &mut Ui) {
        // Discard Changes (while there are some), Add Provider, then Save Providers at the right, only with changes to
        // save (2026-12-10: a change typed and taken back left it on, with the warning)
        let changes = self.dirty && self.has_changes();
        if self.dirty && !changes && self.note.as_ref().is_some_and(|(text, _)| text == UNSAVED) {
            self.note = None;
        }
        let mut actions = Vec::new();
        if self.dirty {
            actions.push(crate::widgets::Action::icon("Discard Changes", "xmark", "").enabled(!self.saving));
        }
        actions.push(crate::widgets::Action::icon("Add Provider", "plus", "").enabled(!self.saving));
        actions.push(crate::widgets::Action::icon("Save Providers", "save", "primary").enabled(changes && !self.saving));
        let pressed = crate::layout::section_header(ui, "Providers", &actions);
        let clicked = |name: &str| actions.iter().position(|a| a.text == name).is_some_and(|i| pressed[i].clicked() && actions[i].enabled);
        let (discard, add, save) = (clicked("Discard Changes"), clicked("Add Provider"), clicked("Save Providers"));
        ui.wrapped_label("Add the AI you want drafts written with. You can add more than one, such as a free model on this computer for commit messages and Claude for reviews, and choose between their models wherever you write with AI.");
        if add {
            self.add_provider();
        }
        if discard {
            self.discard();
        }
        if save {
            self.save();
        }
        if let Some((text, variant)) = self.note.clone() {
            crate::widgets::alert(ui, &text, variant, false);
        }
        if self.view.is_none() && self.cards.is_empty() {
            ui.weak("Loading…");
            return;
        }
        if self.cards.is_empty() {
            let what = "Choose Add Provider, and choose what you want to use: each choice shows what to do to set it up. Save it, and Test that it answers. Then, in Use AI For, turn on where you want to write with AI.";
            if crate::layout::empty_state(ui, "No providers yet", what, Some(crate::widgets::Action::icon("Add Provider", "plus", "success"))) {
                self.add_provider();
            }
            return;
        }
        let titles: Vec<String> = self.cards.iter().map(Card::title).collect();
        let names: Vec<&str> = titles.iter().map(String::as_str).collect();
        self.shown = self.shown.min(self.cards.len() - 1);
        let app = self.app.clone();
        self.kept_card.tabs(ui, &app, &mut self.shown, &names);
        let at = self.shown;
        ui.push_id(("ai-card", at), |ui| self.card_ui(ui, at));
    }

    fn card_ui(&mut self, ui: &mut Ui, at: usize) {
        let windows = self.windows();
        let view = self.view.clone().unwrap_or(Value::Null);
        let mut dirty = false;
        let mut remove = false;
        let mut refresh = None;
        let mut versions = None;
        let mut test = None;
        let mut run = None;
        let mut open = None;
        let (mut ask_computers, mut ask_providers) = (false, None::<String>);
        {
            let card = &mut self.cards[at];
            let Some(preset) = card.preset() else {
                crate::widgets::strong(ui, "What do you want to use?");
                let mut heading = "";
                for p in PRESETS {
                    if p.group != heading {
                        heading = p.group;
                        ui.add_space(6.0);
                        ui.label(GROUPS.iter().find(|g| g.0 == heading).map(|g| g.1).unwrap_or_default());
                    }
                    if ui.radio(false, p.title).clicked() {
                        card.preset = Some(p.key);
                        card.chose_preset(false);
                        dirty = true;
                    }
                    ui.small(p.about);
                }
                ui.add_space(crate::layout::ROW_GAP);
                if crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon("Remove Provider", "trash", "")]).1[0].clicked() {
                    remove = true;
                }
                self.finish(at, dirty, remove);
                return;
            };
            // Its name, and Choose Something Else at the right while it's new
            let back: Vec<crate::widgets::Action> = if card.is_new() { vec![crate::widgets::Action::icon("Choose Something Else", "arrow|rotate:180", "")] } else { Vec::new() };
            let pressed = crate::layout::section_header(ui, preset.title, &back);
            ui.wrapped_label(preset.about);
            if pressed.first().is_some_and(|r| r.clicked()) {
                card.preset = None;
                card.name.clear();
                card.rows.clear();
                self.finish(at, false, false);
                return;
            }
            // Steps
            for (n, step) in preset.steps.iter().enumerate() {
                ui.wrapped_label(&format!("{}. {}", n + 1, step.text));
                if let Some((label, value)) = step.input {
                    let typed = card.step_inputs.entry(n).or_insert_with(|| value.to_string());
                    ui.text_edit(typed, label);
                }
                let typed = card.step_inputs.get(&n).cloned();
                if let Some(command) = step.command(windows, typed.as_deref())
                    && ui.push_id(("step", n), |ui| crate::widgets::command_run(ui, &command))
                {
                    run = Some((n, step.name, command.clone()));
                }
                if let Some(problem) = card.step_problems.get(&n) {
                    crate::widgets::alert(ui, problem, "warning", false);
                }
                if let (Some(url), Some(label)) = (step.url, step.site_label())
                    && crate::widgets::button(ui, &label, "info").clicked()
                {
                    open = Some((card.uid, n, url));
                }
            }
            // Ollama on this computer: installed, started and its models pulled in Settings' Local Models tab
            if preset.key == "ollama" && card.here {
                ui.wrapped_label("Or install Ollama, start it, and choose models that fit this computer in Settings' Local Models tab, with nothing typed in a terminal. Models pulled there are listed here at once.");
                if crate::widgets::icon_button(ui, "microchip", "Manage Ollama and Its Models", "info").clicked() {
                    self.open_local_models = true;
                }
            }
            ui.add_space(6.0);
            // The form: each field's label in a column on the left, its control and help on the right
            dirty |= form_row(ui, "Name", |ui| {
                let changed = ui.text_edit(&mut card.name, if preset.name.is_empty() { "Such as Work Server" } else { preset.name }).changed();
                ui.wrapped_label("Shown before each of its models when you choose one, as in \"Ollama · llama3\".");
                changed
            });
            match preset.key {
                "claude" => {
                    form_row(ui, "Look at the project", |ui| {
                        let mut choice = usize::from(!card.reads);
                        if ui.segmented(&mut choice, &[YES, NO]).changed() {
                            card.reads = choice == 0;
                            dirty = true;
                        }
                        ui.wrapped_label("Yes lets Claude Code read other files in the project to understand what changed, for better reviews and messages. It can read any file in the project, including a .env file, keys, or local settings kept there, and what it reads is sent to Anthropic. Choose No for a project with secrets in its files. It can never change files or run commands in a draft; a chat in Tools' AI tab asks you before each change or command.");
                    });
                    form_row(ui, "Tools in chats", |ui| {
                        let mut choice = usize::from(card.task_proxy_tools);
                        if ui.segmented(&mut choice, &CHAT_TOOLS).changed() {
                            card.task_proxy_tools = choice == 1;
                            dirty = true;
                        }
                        ui.wrapped_label("Claude Code's own reads, edits and runs commands as it does, and its replies show as they're written. Each change and command asks you first, but what it reads itself, such as a .env file, isn't masked before it's sent to Anthropic. Task Proxy's turns its own off: it works step by step with Task Proxy's tools, every secret Task Proxy knows is masked in what it's given, and each reply shows once it's whole.");
                    });
                    let seen_in = seen_of(&view, &card.provider["id"]);
                    form_row(ui, "Models", |ui| {
                        for (i, (id, name, help)) in CLAUDE_MODELS.iter().enumerate() {
                            dirty |= ui.push_id(("claude-model", i), |ui| model_check(ui, &mut card.claude[i], name, help));
                            ui.small(&seen_line(&seen_in, id));
                        }
                        ui.wrapped_label("Each is always Claude Code's newest of its kind: under each is the exact model it ran as last, which Check Versions asks Claude Code for without using your plan.");
                        if !card.is_new() && crate::widgets::icon_button(ui, "refresh", "Check Versions", "secondary").clicked() && !card.busy {
                            versions = card.provider["id"].as_str().map(String::from);
                        }
                    });
                }
                "ollama" | "lmstudio" => {
                    form_row(ui, "Running on", |ui| {
                        let mut choice = usize::from(!card.here);
                        if ui.segmented(&mut choice, &[HERE, ELSEWHERE]).changed() {
                            card.here = choice == 0;
                            dirty = true;
                        }
                        ui.wrapped_label(&format!("Usually this computer. Another computer must let {} take requests from others on your network.", preset.name));
                    });
                    if !card.here {
                        dirty |= text_row(ui, "Its address", &mut card.host, "Such as 192.168.1.20 or my-pc.local", "The other computer's name or IP address.");
                    }
                    let usual = preset.port.unwrap_or_default().to_string();
                    dirty |= text_row(ui, "Port", &mut card.port, &usual, &format!("{} uses {usual} unless you changed it.", preset.name));
                }
                "server" => dirty |= text_row(ui, "Server address", &mut card.url, "https://example.com/v1", "Where its API starts, usually ending in /v1."),
                "azure" => dirty |= text_row(ui, "Endpoint", &mut card.url, "https://my-resource.openai.azure.com/", "From the resource's Keys and Endpoint page, or just the resource's name."),
                "bedrock" => dirty |= text_row(ui, "Region", &mut card.region, "us-east-1", "The AWS region your key is for, such as us-east-1, eu-west-1, or ap-northeast-1. A short-term key only works in its own region."),
                "vertex" => {
                    dirty |= text_row(ui, "Project ID", &mut card.project, "my-project", "Your Google Cloud project's ID, as the console shows it.");
                    dirty |= text_row(ui, "Location", &mut card.location, "global", "global, unless your company keeps its data in one region, such as us-central1 or europe-west4.");
                }
                "command" => dirty |= text_row(ui, "Command", &mut card.command, "my-ai --model {model}", "Runs in PowerShell in the project's folder. The request is sent to its input, and what it prints is the draft."),
                "computer" => {
                    if self.computers.is_none() {
                        ask_computers = true;
                    }
                    let mut computers = self.computers.clone().unwrap_or_default();
                    // (One chosen before, not connected now, still shows as chosen)
                    if !card.computer.is_empty() && !computers.iter().any(|c| c.0 == card.computer) {
                        computers.push((card.computer.clone(), String::from("A computer not connected now")));
                    }
                    form_row(ui, "Computer", |ui| {
                        if computers.is_empty() {
                            ui.wrapped_label("No other computer is connected. Connect to one in Tools, Account, under Remote Connections, Your Computers.");
                        } else {
                            let mut at = computers.iter().position(|c| c.0 == card.computer).map_or(0, |i| i + 1);
                            let labels: Vec<&str> = std::iter::once("Choose a computer").chain(computers.iter().map(|c| c.1.as_str())).collect();
                            if crate::widgets::select(ui, "Computer", &mut at, &labels).changed() {
                                card.computer = at.checked_sub(1).map(|i| computers[i].0.clone()).unwrap_or_default();
                                card.computer_provider.clear();
                                dirty = true;
                            }
                        }
                        if crate::widgets::icon_button(ui, "refresh", "Refresh Computers", "info").clicked() {
                            ask_computers = true;
                        }
                    });
                    if !card.computer.is_empty() {
                        match self.peer_providers.get(&card.computer) {
                            None => ask_providers = Some(card.computer.clone()),
                            Some(Err(err)) => {
                                crate::widgets::alert(ui, &format!("Its providers couldn't be read: {err}"), "warning", false);
                            }
                            Some(Ok(providers)) => {
                                let mut providers = providers.clone();
                                if !card.computer_provider.is_empty() && !providers.iter().any(|p| p.0 == card.computer_provider) {
                                    providers.push((card.computer_provider.clone(), String::from("A provider it doesn't list now")));
                                }
                                form_row(ui, "Its provider", |ui| {
                                    let mut at = providers.iter().position(|p| p.0 == card.computer_provider).map_or(0, |i| i + 1);
                                    let labels: Vec<&str> = std::iter::once("Choose a provider").chain(providers.iter().map(|p| p.1.as_str())).collect();
                                    if crate::widgets::select(ui, "Its provider", &mut at, &labels).changed() {
                                        card.computer_provider = at.checked_sub(1).map(|i| providers[i].0.clone()).unwrap_or_default();
                                        dirty = true;
                                    }
                                    ui.wrapped_label("One of the AI providers set up in Task Proxy on that computer.");
                                });
                            }
                        }
                    }
                }
                _ => {}
            }
            // Models typed in
            if preset.key == "command" || preset.key == "azure" || !preset.models.is_empty() {
                let azure = preset.key == "azure";
                let value_label = if azure { "Deployment name" } else if preset.kind == "command" { "Value for {model}" } else { "Model ID" };
                form_row(ui, if azure { "Deployments" } else { "Models" }, |ui| {
                    let mut gone = None;
                    let seen_in = seen_of(&view, &card.provider["id"]);
                    for (i, (shown, value)) in card.rows.iter_mut().enumerate() {
                        ui.push_id(("model-row", i), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                dirty |= ui.text_edit(shown, "Name to show").changed();
                                dirty |= ui.text_edit(value, value_label).changed();
                                if crate::widgets::icon_only_button(ui, "trash", &format!("Remove model {}", i + 1), "").clicked() {
                                    gone = Some(i);
                                }
                            });
                            let id = row_model(shown, value);
                            if !id.is_empty() {
                                ui.small(&seen_line(&seen_in, id));
                            }
                        });
                    }
                    if let Some(i) = gone {
                        card.rows.remove(i);
                        dirty = true;
                    }
                    if crate::widgets::button(ui, if azure { "Add Deployment" } else { "Add Model" }, "success").clicked() {
                        card.rows.push(Default::default());
                        dirty = true;
                    }
                    ui.wrapped_label(if azure { "Each deployment by its name in Azure, with a name to show if you like." } else { preset.models_help.unwrap_or("Leave the value empty to use the name.") });
                });
            }
            // The key
            if preset.kind != "command" && preset.kind != "vertex" && (preset.needs_key || preset.key == "server") {
                form_row(ui, if preset.needs_key { "API key" } else { "API key (if it needs one)" }, |ui| {
                    let key_set = card.provider["keySet"].as_bool().unwrap_or(false);
                    let hint = if card.clear_key { "Removed when saved" } else if key_set { "Saved. Type a new key to replace it." } else { "Not set" };
                    ui.horizontal_wrapped(|ui| {
                        dirty |= ui.secret_edit(&mut card.key, hint).changed();
                        if key_set && !card.clear_key && crate::widgets::button(ui, "Remove Key", "").clicked() {
                            card.clear_key = true;
                            card.key.clear();
                            dirty = true;
                        }
                    });
                    ui.wrapped_label("Kept encrypted on this computer, and only sent to this provider.");
                });
            }
            // A server's listed models
            if card.typed_models().is_none() {
                form_row(ui, "Models to show", |ui| {
                    let listed = card.provider["models"].as_array().cloned().unwrap_or_default();
                    if listed.is_empty() {
                        ui.wrapped_label(if card.is_new() { "Listed once you Save." } else { "None listed yet. Choose Refresh Models." });
                    }
                    let seen_in = seen_of(&view, &card.provider["id"]);
                    for model in &listed {
                        let id = model["id"].as_str().unwrap_or_default().to_string();
                        let mut on = !card.hidden.contains(&id);
                        if ui.checkbox(&mut on, model["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&id)).changed() {
                            card.hidden.retain(|h| *h != id);
                            if !on {
                                card.hidden.push(id.clone());
                            }
                            dirty = true;
                        }
                        ui.small(&seen_line(&seen_in, &id));
                    }
                    ui.wrapped_label("Uncheck any you don't want to choose from.");
                });
            }
            // Limits
            let local = matches!(preset.key, "ollama" | "lmstudio");
            form_row(ui, "Limits per model", |ui| {
                let models = card.limit_models();
                if models.is_empty() {
                    ui.wrapped_label("Each model's limits can be set once it is listed.");
                } else {
                    dirty |= limits_table(ui, &view, &models, &card.provider["contexts"], &mut card.limits);
                }
                ui.wrapped_label(&format!(
                    "How long to wait for each model, and the most characters of changes, files, or a page sent to it at once: larger changes are cut down to fit, and larger reviews are done in parts. Leave one empty to use the limit suggested for that model, shown in it.{}",
                    if preset.key == "ollama" {
                        String::from(" A model's suggestion comes from its own context length once its models are listed: Task Proxy asks Ollama to run it with a context long enough for what it sends. Without it, Ollama often runs a model with only 4K tokens of context.")
                    } else if local {
                        format!(" {0} often runs a model with only 4K tokens of context. Set the model's context length to 16K or more in {0}, or send fewer characters.", preset.name)
                    } else {
                        String::new()
                    }
                ));
            });
            // Its own actions at the right: Refresh Models, Test, and Remove Provider last (asking first)
            let mut actions = Vec::new();
            if card.typed_models().is_none() {
                actions.push(crate::widgets::Action::icon("Refresh Models", "refresh", "").enabled(!card.busy));
            }
            actions.push(crate::widgets::Action::icon("Test", "play", "").enabled(!card.busy));
            actions.push(crate::widgets::Action::icon("Remove Provider", "trash", "").enabled(!self.saving));
            ui.add_space(crate::layout::ROW_GAP);
            let pressed = crate::widgets::action_row(ui, |_| {}, &actions).1;
            let clicked = |name: &str| actions.iter().position(|a| a.text == name).is_some_and(|i| pressed[i].clicked() && actions[i].enabled);
            if clicked("Refresh Models") {
                if card.is_new() {
                    card.status = Some((String::from("Save the provider first, then refresh its models."), "info"));
                } else {
                    refresh = card.provider["id"].as_str().map(String::from);
                }
            }
            if clicked("Test") {
                test = Some(());
            }
            if clicked("Remove Provider") {
                self.confirm_remove = Some(at);
            }
            if let Some((text, variant)) = card.status.clone() {
                crate::widgets::alert(ui, &text, variant, false);
            }
        }
        if let Some(id) = refresh {
            self.refresh(&id);
        }
        if let Some(id) = versions {
            if let Some(card) = self.cards.iter_mut().find(|c| c.provider["id"] == id) {
                card.busy = true;
                card.status = Some((String::from("Asking Claude Code which models it runs…"), "info"));
            }
            let then = id.clone();
            self.call("ai_model_versions", json!({ "providerId": id }), move |r| Some(Incoming::Refreshed(then, r)));
        }
        if test.is_some() {
            self.test(at);
        }
        if let Some((step, name, command)) = run {
            self.run_step(at, step, name, &command);
        }
        // (Said by its step, as a step's command that couldn't start is)
        if let Some((uid, step, url)) = open {
            self.call("open_url", json!({ "url": url }), move |r| r.err().map(|err| Incoming::StepFailed(uid, step, format!("The page couldn't be opened: {err}"))));
        }
        if ask_computers {
            self.ask_computers();
        }
        if let Some(computer) = ask_providers {
            self.ask_peer_providers(&computer);
        }
        if self.confirm_remove == Some(at) {
            let mut open = true;
            let name = self.cards[at].title();
            let answer = ui.confirm_dialog(&mut open, "Remove Provider", &format!("Remove {name}? It's gone once you Save Providers; Discard Changes brings it back until then."), "Remove Provider", "Cancel");
            remove |= answer == Some(true);
            if answer.is_some() || !open {
                self.confirm_remove = None;
            }
        }
        self.finish(at, dirty, remove);
    }

    fn finish(&mut self, at: usize, dirty: bool, remove: bool) {
        // (Never while saving: the save's answer is matched to the cards by their places, so a card removed meanwhile
        // gave each one after it the next one's id, and its key)
        let remove = remove && !self.saving;
        if remove {
            self.cards.remove(at);
            self.shown = self.shown.min(self.cards.len().saturating_sub(1));
        }
        if dirty || remove {
            self.mark_dirty();
        }
    }

    /// Test uses what is saved for it, so only its own changes need saving first.
    fn test(&mut self, at: usize) {
        let card = &mut self.cards[at];
        if card.is_new() || card.changed() {
            card.status = Some((String::from("Save your changes first, then test."), "warning"));
            return;
        }
        let hidden = card.hidden.clone();
        let Some(model) = card.provider["models"].as_array().into_iter().flatten().find(|m| !hidden.iter().any(|h| m["id"] == *h)).cloned() else {
            card.status = Some((String::from("This provider has no models to test with yet."), "warning"));
            return;
        };
        let shown = model["name"].as_str().filter(|n| !n.is_empty()).or(model["id"].as_str()).unwrap_or_default().to_string();
        card.busy = true;
        card.status = Some((
            format!("Asking {shown} to answer. {}", if card.provider["kind"] == "command" { "A command such as Claude Code can take several seconds to start." } else { "A model on this computer can take a while to load the first time." }),
            "info",
        ));
        let id = card.provider["id"].as_str().unwrap_or_default().to_string();
        let args = json!({ "model": { "provider": id, "model": model["id"] } });
        self.call("ai_test", args, move |r| Some(Incoming::Tested(id, r.map(|reply| format!("{shown} answered: {}", reply.as_str().map(String::from).unwrap_or_else(|| reply.to_string()))).map_err(|err| format!("{err} ({shown} was asked. Uncheck it to test with the next model.)")))));
    }

    /// Runs a setup step's command in Terminals, where it can be watched and answered.
    fn run_step(&mut self, card: usize, step: usize, name: &str, command: &str) {
        let Some(shown) = self.cards.get_mut(card) else { return };
        shown.step_problems.remove(&step);
        let card = shown.uid;
        if taskproxy::shell_view::open_project(&self.app).is_none() {
            shown.step_problems.insert(step, String::from("Open a project first. Its commands run in Terminals."));
            return;
        }
        let terminal = name.to_string();
        self.call("run_script", json!({ "terminalId": name, "scriptContent": command, "args": [], "inSeparateWindow": false, "queue": false, "isPageScript": false }), move |r| Some(match r {
            Ok(_) => Incoming::Started(terminal),
            Err(err) => Incoming::StepFailed(card, step, err),
        }));
    }

    /// Turns use `key` of Use AI For on or off: its field of `app-ai-integrations`, read and changed in its turn, so a
    /// switch clicked before the one before it landed doesn't put that one back.
    fn set_integration(&self, key: &str, on: bool) {
        self.chosen.save_app_field(&self.app, &self.wake, "native-ai", "app-ai-integrations", key, json!(on));
    }

    /// Where `chosen` keeps the project's own `_ai` part's `kind` (models) sent for the project and not landed yet.
    fn project_ai_key(project: &str, kind: &str) -> String {
        format!("{project}\u{0}_ai.{kind}")
    }

    /// Sets the project's own `_ai` part (instructions or models) for the project it was meant for. Read and changed
    /// in its turn, once the changes sent before it have landed (2026-12-09: read as the frame saw it, an instruction
    /// saved before a model's change had landed put the model back). Shown as chosen until it lands; when the project
    /// was closed first, nothing is saved, and it says so (2026-12-10: it was dropped without a word).
    fn patch_project_ai(&self, project: &str, kind: &str, key: &str, value: Value) {
        let send = self.chosen.sent([(crate::settings::field_key(&Self::project_ai_key(project, kind), key), value.clone())]);
        let (app, wake, chosen) = (self.app.clone(), self.wake.clone(), self.chosen.clone());
        let (project, kind, key) = (project.to_string(), kind.to_string(), key.to_string());
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let open = taskproxy::shell_view::project_value(&app, "_ai").or_else(|| taskproxy::shell_view::project_variables(&app).map(|(id, _)| (id, Value::Null)));
            let Some((id, mut ai)) = open.filter(|(id, _)| *id == project) else {
                chosen.landed(send, Err(String::from("the project was closed before it went in")));
                wake();
                return;
            };
            if !ai.is_object() {
                ai = json!({});
            }
            if !ai[&kind].is_object() {
                ai[&kind] = json!({});
            }
            let empty = value.is_null() || value.as_str().is_some_and(|t| t.trim().is_empty());
            if empty {
                ai[&kind].as_object_mut().map(|o| o.remove(&key));
            } else {
                ai[&kind][&key] = value;
            }
            let kept = match Args::new(json!({ "id": id, "patch": { "set": { "_ai": ai } }, "screen": "native-ai" })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            chosen.landed(send, kept);
            wake();
        });
    }

    fn open_project_id(&self) -> Option<String> {
        taskproxy::shell_view::project_variables(&self.app).map(|(id, _)| id)
    }

    fn integrations_ui(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Turn on the places you want a Write with AI button. Nothing is sent until you choose it there.");
        let on = taskproxy::shell_view::app_value(&self.app, "app-ai-integrations");
        for (key, label, help) in INTEGRATIONS {
            let mut checked = self.chosen.get(&crate::settings::field_key("app-ai-integrations", key)).unwrap_or_else(|| on[key].clone()).as_bool().unwrap_or(false);
            if ui.checkbox(&mut checked, label).changed() {
                self.set_integration(key, checked);
            }
            ui.small(help);
        }
    }

    fn defaults_ui(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Each place you write with AI starts on the project's model for it, then the project's default, then the global model for it, then the global default. You can pick another there for one request.");
        let Some(view) = self.view.clone() else {
            ui.weak("Loading models");
            return;
        };
        let models = crate::ai::models_of(&view);
        let project = self.open_project_id();
        let global = taskproxy::shell_view::app_value(&self.app, "app-ai-models");
        let own = taskproxy::shell_view::project_value(&self.app, "_ai").map(|(_, ai)| ai["models"].clone()).unwrap_or(Value::Null);
        let rows: Vec<(&str, &str)> = std::iter::once(("default", "Default")).chain(INTEGRATIONS.iter().map(|(k, l, _)| (*k, *l))).collect();
        for (key, label) in rows {
            ui.label(label);
            ui.horizontal_wrapped(|ui| {
                let scopes: Vec<(&str, &Value)> = std::iter::once(("global", &global)).chain(project.as_ref().map(|_| ("project", &own))).collect();
                for (scope, set) in scopes {
                    // (As chosen here until its save lands)
                    let sent = match (scope, &project) {
                        ("global", _) => self.chosen.get(&crate::settings::field_key("app-ai-models", key)),
                        (_, Some(id)) => self.chosen.get(&crate::settings::field_key(&Self::project_ai_key(id, "models"), key)),
                        _ => None,
                    };
                    let current = &sent.unwrap_or_else(|| set[key].clone());
                    let mut options = vec![String::from("Not set")];
                    let mut chosen = 0;
                    for (i, m) in models.iter().enumerate() {
                        options.push(m.label.replace(": ", " · "));
                        if current["provider"] == m.provider && current["model"] == m.model {
                            chosen = i + 1;
                        }
                    }
                    // A default naming a model that's gone stays shown, so it's clear why nothing is used.
                    let missing = current["model"].as_str().is_some() && chosen == 0;
                    if missing {
                        options.push(format!("{} (not available)", current["model"].as_str().unwrap_or_default()));
                        chosen = options.len() - 1;
                    }
                    let shown: Vec<&str> = options.iter().map(String::as_str).collect();
                    let before = chosen;
                    ui.push_id((key, scope), |ui| {
                        ui.combo(if scope == "global" { "Global" } else { "This Project" }, &mut chosen, &shown);
                    });
                    if chosen != before && !(missing && chosen == options.len() - 1) {
                        let value = if chosen == 0 { Value::Null } else { models.get(chosen - 1).map(|m| json!({ "provider": m.provider, "model": m.model })).unwrap_or(Value::Null) };
                        if scope == "global" {
                            self.chosen.save_app_field(&self.app, &self.wake, "native-ai", "app-ai-models", key, value);
                        } else if let Some(id) = &project {
                            self.patch_project_ai(id, "models", key, value);
                        }
                    }
                }
            });
        }
    }

    /// Saves the instructions typed once typing pauses, or now.
    pub fn flush_instructions(&mut self, now: bool) {
        self.instructions.flush(now);
    }

    fn instructions_ui(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Sent with each request after the built-in instructions: the shared ones, then those for what is being written. For each, a project that has its own uses them in place of the global ones; one without uses the global ones.");
        self.instructions.ui(ui);
    }
}

/// Narrower than this, a provider's form puts each label above its field, and its limits a model to a few lines.
const FORM_NARROW: f32 = 520.0;
/// The limits table's number columns: seconds to wait, and the most characters sent.
const SECS_W: f32 = 170.0;
const CHARS_W: f32 = 200.0;
/// Limits as the web tab's number fields allow them, and what their steppers step by.
const SECS: (u64, u64, u64) = (10, 3600, 10);
const CHARS: (u64, u64, u64) = (2000, 2_000_000, 1000);

/// A row of a provider's form, as the web tab's `field` is: its `label` in bold in a column on the left, and what `f`
/// draws (its control, then its help) beside it on the right; the label above it where the form is narrow.
fn form_row<R>(ui: &mut Ui, label: &str, f: impl FnOnce(&mut Ui) -> R) -> R {
    let t = ui.theme().clone();
    let w = ui.available_width();
    ui.add_space(t.item_spacing.y);
    if !w.is_finite() || w < FORM_NARROW {
        crate::widgets::strong(ui, label);
        return ui.vertical(f);
    }
    let label_w = (w * 0.25).clamp(140.0, 220.0);
    let gap = t.item_spacing.x * 2.0;
    let start = ui.cursor();
    // (The label centred on a field's row, as it is beside a field on the web)
    let line = ui.layout_text(label, t.text_size, None).size.y;
    let label_top = start.y + ((t.row_height - line) * 0.5).max(0.0);
    let label_bottom = {
        let mut column = ui.child_ui(Rect::from_min_max(vec2(start.x, label_top), vec2(start.x + label_w, label_top + 1e5)), Direction::Vertical);
        crate::widgets::strong(&mut column, label).rect.max.y
    };
    let (r, bottom) = {
        let mut column = ui.child_ui(Rect::from_min_max(vec2(start.x + label_w + gap, start.y), vec2(start.x + w, start.y + 1e5)), Direction::Vertical);
        let r = f(&mut column);
        let used = column.used_rect();
        (r, used.max.y)
    };
    ui.allocate(vec2(w, (bottom.max(label_bottom) - start.y).max(0.0)));
    r
}

/// A form row with a one-line text field and its help under it; whether it was typed in.
fn text_row(ui: &mut Ui, label: &str, text: &mut String, hint: &str, help: &str) -> bool {
    form_row(ui, label, |ui| {
        let r = ui.text_edit(text, hint);
        if let Some(node) = ui.access_get(r.id) {
            node.label = label.to_string();
        }
        ui.wrapped_label(help);
        r.changed()
    })
}

/// A model to choose, on one line as the web tab has it: its checkbox, its name in bold, then what it's for, wrapping
/// under. Whether it was switched.
/// What the services last saw provider `id`'s models run as (`seen`, by model).
fn seen_of(view: &Value, id: &Value) -> Value {
    view["providers"].as_array().and_then(|all| all.iter().find(|p| p["id"] == *id)).map(|p| p["seen"].clone()).unwrap_or(Value::Null)
}

/// The model a typed row is saved as: its value, or its name when it has none.
fn row_model<'a>(shown: &'a str, value: &'a str) -> &'a str {
    if value.trim().is_empty() { shown.trim() } else { value.trim() }
}

/// The exact model `model` ran as, and the day it was seen: "claude-opus-5-5, seen 2026-12-21".
fn seen_line(seen: &Value, model: &str) -> String {
    match seen[model]["ranAs"].as_str().filter(|r| !r.is_empty()) {
        Some(ran_as) => {
            let day = seen[model]["at"].as_str().unwrap_or_default().get(..10).unwrap_or_default().to_string();
            if day.is_empty() { format!("Runs as {ran_as}") } else { format!("Runs as {ran_as}, seen {day}") }
        }
        None => String::from("Not run yet"),
    }
}

fn model_check(ui: &mut Ui, on: &mut bool, name: &str, about: &str) -> bool {
    let t = ui.theme().clone();
    ui.horizontal(|ui| {
        let r = ui.checkbox(on, "");
        if let Some(node) = ui.access_get(r.id) {
            node.label = name.to_string();
        }
        let line = ui.layout_text(name, t.text_size, None).size.y;
        ui.vertical(|ui| {
            ui.add_space(((t.row_height - line) * 0.5).max(0.0));
            ui.rich_label(&fabric_ui::RichText::new().bold(name).text(format!("  {about}")));
        });
        r.changed()
    })
}

/// A limit's number field with steppers (FabricUI's, as the web tab's `<input type="number">`): `text` as typed (empty
/// for the suggestion, `suggested`, shown in it while empty), stepped within `limits` (least, most, step). Whether it
/// changed.
fn number_field(ui: &mut Ui, text: &mut String, suggested: u64, limits: (u64, u64, u64), label: &str) -> bool {
    let (least, most, step) = limits;
    ui.number_field(text, suggested as f64, least as f64..=most as f64, step as f64, label).changed()
}

/// Cells side by side, `widths` wide, `f` drawing each by its column; the row as tall as its tallest.
fn cells(ui: &mut Ui, widths: &[f32], mut f: impl FnMut(usize, &mut Ui)) {
    let gap = ui.theme().item_spacing.x;
    let start = ui.cursor();
    let (mut x, mut bottom) = (start.x, start.y);
    for (i, w) in widths.iter().enumerate() {
        let mut cell = ui.child_ui(Rect::from_min_max(vec2(x, start.y), vec2(x + w, start.y + 1e5)), Direction::Vertical);
        f(i, &mut cell);
        bottom = bottom.max(cell.used_rect().max.y);
        x += w + gap;
    }
    ui.allocate(vec2((x - gap - start.x).max(0.0), bottom - start.y));
}

/// Limits per model as the web tab's table: Model, Seconds to wait and Most characters sent, a row a model with its
/// suggestion under it (its values shown in the fields left empty). Narrow, each model's name goes above its fields.
/// Whether any was changed.
fn limits_table(ui: &mut Ui, view: &Value, models: &[(String, String)], contexts: &Value, limits: &mut BTreeMap<String, (String, String)>) -> bool {
    let gap = ui.theme().item_spacing.x;
    let w = ui.available_width();
    let wide = w.is_finite() && w >= SECS_W + CHARS_W + 120.0 + gap * 2.0;
    let widths = if wide { vec![w - SECS_W - CHARS_W - gap * 2.0, SECS_W, CHARS_W] } else { vec![((w - gap) * 0.5).max(0.0); 2] };
    let heads = ["Model", "Seconds to wait", "Most characters sent"];
    let heads = if wide { &heads[..] } else { &heads[1..] };
    if wide {
        cells(ui, &widths, |i, ui| {
            crate::widgets::strong(ui, heads[i]);
        });
    }
    let mut dirty = false;
    for (id, name) in models {
        let (suggested, secs, chars) = presets::suggested_for(view, id, contexts[id.as_str()].as_u64());
        let set = limits.entry(id.clone()).or_default();
        ui.push_id(("limit", id.as_str()), |ui| {
            if !wide {
                crate::widgets::strong(ui, name);
                cells(ui, &widths, |i, ui| {
                    ui.label(heads[i]);
                });
            }
            let first = usize::from(wide);
            cells(ui, &widths, |i, ui| match i.checked_sub(first) {
                None => {
                    // (On the fields' row, as tall as they are)
                    let t = ui.theme().clone();
                    let line = ui.layout_text(name, t.text_size, None).size.y;
                    ui.add_space(((t.row_height - line) * 0.5).max(0.0));
                    ui.label(name);
                }
                Some(0) => dirty |= number_field(ui, &mut set.0, secs, SECS, &format!("Seconds to wait for {name}")),
                Some(_) => dirty |= number_field(ui, &mut set.1, chars, CHARS, &format!("Most characters sent to {name}")),
            });
            ui.wrapped_label(&format!("Suggested for {suggested}: {secs} seconds, {} characters.", presets::grouped(chars)));
        });
    }
    dirty
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A setup step's problem was kept by the card's place, so once a card before it was removed it showed on the
    /// card after (or a new one), and an answer for a removed card landed on whichever card took its place.
    #[test]
    fn a_steps_problem_stays_with_its_card_when_another_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let mut settings = AiSettings::new(app, Arc::new(|| {}));
        settings.asked = true;
        let card = |id: &str| Card::new(json!({ "id": id, "name": id, "kind": "openAi", "baseUrl": "http://localhost:11434/v1", "command": "", "keySet": false, "models": [], "hidden": [], "limits": {} }), false);
        settings.cards = vec![card("p1"), card("p2")];
        // No project open: the step's problem is said at once
        settings.run_step(1, 0, "Install", "echo hi");
        let gone = settings.cards[0].uid;
        settings.finish(0, false, true);
        assert_eq!(settings.cards[0].provider["id"], "p2");
        assert!(settings.cards[0].step_problems.contains_key(&0), "still on its own card");
        settings.cards.push(card("p3"));
        settings.inbox.lock().unwrap().push(Incoming::StepFailed(gone, 2, String::from("no")));
        settings.take_incoming();
        assert!(settings.cards.iter().all(|c| !c.step_problems.contains_key(&2)), "a removed card's answer lands on no other");
    }

    /// Waits for the work this test started to end, however long it takes.
    async fn landed() {
        let work = taskproxy::app::settle::here();
        while work.going() > 0 {
            tokio::task::yield_now().await;
        }
    }

    /// Two uses turned on before the first one's save landed are both kept, and shown on meanwhile (2026-12-10: the
    /// second was saved from the data without the first, which turned it off again). A model chosen for a project
    /// that's closed before its save goes in says so. The app's saves wait until the test lets them go.
    #[tokio::test(flavor = "multi_thread")]
    async fn uses_turned_on_quickly_are_all_kept_and_a_model_for_a_closed_project_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::commands::from_window(&app, "taskproxy", "get_app_data", Args::default()).await.unwrap();
        let mut settings = AiSettings::new(app.clone(), Arc::new(|| {}));
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        settings.set_integration("git", true);
        settings.set_integration("review", true);
        assert_eq!(settings.chosen.get(&crate::settings::field_key("app-ai-integrations", "git")), Some(json!(true)), "shown on before it lands");
        settings.patch_project_ai("a closed project", "models", "git", json!({ "provider": "p", "model": "m" }));
        drop(release);
        landed().await;
        let on = taskproxy::shell_view::app_value(&app, "app-ai-integrations");
        assert_eq!((on["git"].clone(), on["review"].clone()), (json!(true), json!(true)), "{on}");
        settings.ui_less_take();
        assert!(settings.not_kept.as_deref().is_some_and(|n| n.contains("closed")), "{:?}", settings.not_kept);
    }

    /// Save Providers is on only while the providers differ from those saved: a change typed and taken back isn't
    /// one, and a change stays one when the card's models are read again (2026-12-10: reading them counted the
    /// card's unsaved changes as saved).
    #[test]
    fn only_real_changes_are_changes_even_once_models_are_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let mut settings = AiSettings::new(app, Arc::new(|| {}));
        settings.asked = true;
        let provider = json!({ "id": "p1", "name": "Ollama", "kind": "openAi", "baseUrl": "http://localhost:11434/v1", "command": "", "keySet": false, "models": [{ "id": "llama3", "name": "" }], "hidden": [], "limits": {} });
        let view = json!({ "providers": [provider.clone()] });
        settings.view = Some(view.clone());
        settings.cards = vec![Card::new(provider.clone(), false)];
        assert!(!settings.has_changes());
        settings.cards[0].name = String::from("Mine");
        assert!(settings.has_changes());
        settings.cards[0].name = String::from("Ollama");
        assert!(!settings.has_changes(), "taken back");
        settings.cards[0].name = String::from("Mine");
        settings.cards[0].busy = true;
        let mut listed = provider;
        listed["models"] = json!([{ "id": "llama3", "name": "" }, { "id": "qwen", "name": "" }]);
        settings.inbox.lock().unwrap().push(Incoming::Refreshed(String::from("p1"), Ok(json!({ "providers": [listed] }))));
        settings.take_incoming();
        assert!(settings.cards[0].changed() && settings.has_changes(), "still a change once its models are read again");
        settings.cards.push(Card::new(json!({ "id": "", "kind": "openAi", "baseUrl": "" }), false));
        settings.cards[0].name = String::from("Ollama");
        assert!(settings.has_changes(), "one added");
    }

    /// Use AI For names where each use is found: the AI Guide is a tab of Tools, not the header's (2026-12-09: it
    /// still said "The header's AI Guide" after it moved).
    #[test]
    fn use_ai_for_says_where_the_ai_guide_is() {
        let (_, _, said) = INTEGRATIONS.iter().find(|(id, _, _)| *id == "ai-guide").unwrap();
        assert!(said.contains("in Tools' AI tab") && !said.contains("header"), "{said}");
    }

    #[test]
    fn a_card_reads_back_what_it_was_saved_as_so_it_has_no_changes() {
        // (Claude Code's chats with Task Proxy's tools, read back as saved)
        let steps = Card::new(json!({ "id": "c", "name": "Claude Code", "kind": "command", "command": presets::claude_command(true), "models": [{ "id": "opus", "name": "Claude Opus" }], "chatTools": "taskProxy" }), false);
        assert!(steps.task_proxy_tools);
        assert_eq!(steps.read()["chatTools"], json!("taskProxy"));
        let saved = json!({ "id": "p1", "name": "Ollama", "kind": "openAi", "baseUrl": "http://localhost:11434/v1", "command": "", "keySet": false, "models": [{ "id": "llama3", "name": "" }], "hidden": [], "limits": { "llama3": { "timeoutSecs": 300 } } });
        let card = Card::new(saved, false);
        assert_eq!(card.preset, Some("ollama"));
        assert!(!card.changed());
        assert_eq!(card.read()["limits"], json!({ "llama3": { "timeoutSecs": 300 } }));
        let claude = Card::new(json!({ "id": "c", "name": "Claude Code", "kind": "command", "command": presets::claude_command(false), "models": [{ "id": "opus", "name": "Claude Opus" }] }), false);
        assert!(!claude.reads);
        assert_eq!(claude.claude, [false, true, false]);
        assert!(!claude.changed());
    }

    /// An Another computer provider is saved with the computer and its provider there, and read back as one.
    #[test]
    fn another_computers_provider_saves_the_computer_and_its_provider() {
        let mut card = Card::new(json!({ "id": "", "kind": "openAi", "baseUrl": "" }), false);
        card.preset = Some("computer");
        card.chose_preset(false);
        assert_eq!(card.problem().as_deref(), Some("Choose one of your computers."));
        card.computer = String::from("d1");
        assert_eq!(card.problem().as_deref(), Some("Choose which of its providers to use."));
        card.computer_provider = String::from("p-b");
        card.name = String::from("Studio's Ollama");
        assert_eq!(card.problem(), None);
        let read = card.read();
        assert_eq!((read["kind"].clone(), read["computer"].clone(), read["computerProvider"].clone()), (json!("computer"), json!("d1"), json!("p-b")));
        assert!(read.get("models").is_none(), "its models are listed by that computer");
        let saved = Card::new(json!({ "id": "x", "name": "Studio's Ollama", "kind": "computer", "computer": "d1", "computerProvider": "p-b", "models": [{ "id": "qwen", "name": "" }], "hidden": [] }), false);
        assert_eq!((saved.preset, saved.computer.as_str(), saved.computer_provider.as_str()), (Some("computer"), "d1", "p-b"));
        assert!(!saved.changed());
    }

    #[test]
    fn a_new_choice_starts_with_its_models_and_says_what_stops_it_saving() {
        let mut card = Card::new(json!({ "id": "", "kind": "openAi", "baseUrl": "" }), false);
        assert_eq!(card.preset, None);
        assert_eq!(card.title(), "New Provider");
        card.preset = Some("codex");
        card.chose_preset(false);
        assert_eq!(card.title(), "Codex");
        assert_eq!(card.read()["models"].as_array().unwrap().len(), 3);
        assert_eq!(card.read()["command"], json!(presets::preset("codex").unwrap().command.unwrap()));
        card.rows.clear();
        assert_eq!(card.problem().as_deref(), Some("Add at least one model."));
        let mut bedrock = Card::new(json!({ "id": "", "kind": "bedrock", "baseUrl": "" }), false);
        assert!(bedrock.problem().unwrap().contains("AWS region"));
        bedrock.region = String::from("us-east-1");
        bedrock.key = String::from("secret");
        assert_eq!(bedrock.problem(), None);
        assert_eq!(bedrock.read()["baseUrl"], json!("https://bedrock-runtime.us-east-1.amazonaws.com"));
        assert_eq!(bedrock.read()["apiKey"], json!("secret"));
    }

    /// An Ollama on this computer leads to the Local Models tab, and its models' suggested limits come from their own
    /// context length when it's known.
    #[test]
    fn an_ollama_here_leads_to_local_models_and_its_limits_follow_each_models_context() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let mut settings = AiSettings::new(app, Arc::new(|| {}));
        settings.asked = true;
        settings.view = Some(json!({ "providers": [], "suggestions": [{ "name": "Qwen2.5", "matches": ["qwen2.5"], "timeoutSecs": 300, "maxChars": 32000 }], "fallback": { "name": "Other models", "timeoutSecs": 120, "maxChars": 40000 } }));
        settings.cards = vec![Card::new(json!({ "id": "p1", "name": "Ollama", "kind": "openAi", "baseUrl": "http://localhost:11434/v1", "command": "", "keySet": false, "models": [{ "id": "qwen2.5-coder:7b", "name": "" }, { "id": "qwen2.5:3b", "name": "" }], "hidden": [], "limits": {}, "contexts": { "qwen2.5-coder:7b": 32768 } }), false)];
        let settings = std::rc::Rc::new(std::cell::RefCell::new(settings));
        let drawn = settings.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().card_ui(ui, 0));
        harness.set_size(fabric_ui::vec2(900.0, 1600.0)).step();
        harness.get_label("Suggested for Its own context (32K tokens, on your computer): 300 seconds, 86,016 characters.");
        harness.get_label("Suggested for Qwen2.5: 300 seconds, 32,000 characters.");
        harness.click(fabric_ui::Role::Button, "Manage Ollama and Its Models").step();
        assert!(settings.borrow().open_local_models);
    }

    /// A server provider added and saved lists its models, even when the settings-changed event brings the saved
    /// providers before the save's own answer (it made the new one look saved before, so its models were never asked
    /// for).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_server_lists_its_models_once_saved_whichever_answer_comes_first() {
        taskproxy::shell_view::testing::use_throwaway_key();
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let mut settings = AiSettings::new(app, Arc::new(|| {}));
        settings.asked = true;
        settings.add_provider();
        settings.saving = true;
        settings.saved_from = Vec::new();
        let view = json!({ "providers": [{ "id": "p1", "name": "Ollama", "kind": "openAi", "baseUrl": "http://localhost:11434/v1", "models": [], "hidden": [] }] });
        {
            let mut inbox = settings.inbox.lock().unwrap();
            inbox.push(Incoming::Changed(view.clone()));
            inbox.push(Incoming::Saved(Ok(view), settings.edits));
        }
        let settings = std::rc::Rc::new(std::cell::RefCell::new(settings));
        let drawn = settings.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(fabric_ui::vec2(900.0, 900.0)).step();
        // Asked for: still asking, or answered (here with an error, as nothing is really saved)
        let asked = settings.borrow().cards.iter().find(|c| c.provider["id"] == "p1").map(|c| c.busy || c.status.as_ref().is_some_and(|(s, _)| s.starts_with("Last call failed")));
        assert_eq!(asked, Some(true), "its models were asked for");
    }

    /// A provider can't be removed while the providers are saved: the save's answer is matched to the cards by their
    /// places, so a card removed meanwhile gave each card after it the next one's id (and its key).
    #[test]
    fn a_provider_is_never_removed_while_the_providers_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let mut settings = AiSettings::new(app, Arc::new(|| {}));
        settings.asked = true;
        let provider = |id: &str| json!({ "id": id, "name": id, "kind": "openAi", "baseUrl": "http://localhost:11434/v1", "command": "", "keySet": true, "models": [], "hidden": [] });
        settings.cards = vec![Card::new(provider("p1"), false), Card::new(provider("p2"), false), Card::new(provider("p3"), false)];
        settings.saving = true;
        settings.finish(0, false, true);
        let ids: Vec<Value> = settings.cards.iter().map(|c| c.provider["id"].clone()).collect();
        assert_eq!(ids, vec![json!("p1"), json!("p2"), json!("p3")], "kept while saving");
        settings.saving = false;
        settings.finish(0, false, true);
        let ids: Vec<Value> = settings.cards.iter().map(|c| c.provider["id"].clone()).collect();
        assert_eq!(ids, vec![json!("p2"), json!("p3")], "removed once saved");
    }

    /// Each place AI can be turned on for, Plugins among them, has its built-in instructions and its own tab of
    /// instructions, so its default model, instructions and switch all resolve as the others do.
    #[test]
    fn every_integration_offered_has_its_built_in_instructions_and_an_instructions_tab() {
        for (key, _, _) in INTEGRATIONS {
            assert!(taskproxy::shell_view::ai_built_in(key).is_some(), "{key}");
            assert!(crate::ai_instructions::BLOCKS.iter().any(|block| block.0 == key), "{key}");
        }
        assert!(INTEGRATIONS.iter().any(|(key, label, _)| *key == "plugins" && *label == "Plugins"));
    }

    /// Under each model is the exact model it last ran as, and the day, or that it hasn't run; Claude Code's card
    /// offers Check Versions.
    #[test]
    fn each_model_shows_the_exact_model_it_ran_as() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let mut settings = AiSettings::new(app, Arc::new(|| {}));
        settings.asked = true;
        let claude = json!({ "id": "c", "name": "Claude Code", "kind": "command", "command": presets::claude_command(true), "models": [{ "id": "opus", "name": "Claude Opus" }, { "id": "sonnet", "name": "Claude Sonnet" }], "hidden": [], "limits": {}, "seen": { "opus": { "ranAs": "claude-opus-5-5", "at": "2026-12-21T10:00:00Z" } } });
        settings.view = Some(json!({ "providers": [claude.clone()], "suggestions": [], "fallback": { "name": "Other models", "timeoutSecs": 120, "maxChars": 40000 } }));
        settings.cards = vec![Card::new(claude, false)];
        let settings = std::rc::Rc::new(std::cell::RefCell::new(settings));
        let drawn = settings.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().card_ui(ui, 0));
        harness.set_size(fabric_ui::vec2(900.0, 1600.0)).step();
        harness.get_label("Runs as claude-opus-5-5, seen 2026-12-21");
        assert_eq!(harness.all(fabric_ui::Role::Label).iter().filter(|l| l.label == "Not run yet").count(), 2, "Sonnet and Haiku");
        harness.click(fabric_ui::Role::Button, "Check Versions").step();
        assert!(settings.borrow().cards[0].busy, "asked");
    }

    /// A model typed in shows what it ran as too, by the value it's saved as, or its name without one.
    #[test]
    fn a_typed_model_shows_the_exact_model_it_ran_as() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let mut settings = AiSettings::new(app, Arc::new(|| {}));
        settings.asked = true;
        let command = json!({ "id": "c", "name": "Mine", "kind": "command", "command": "llm -m {model}", "models": [{ "id": "gpt-main", "name": "Main" }, { "id": "small", "name": "" }, { "id": "new", "name": "" }], "hidden": [], "limits": {}, "seen": { "gpt-main": { "ranAs": "gpt-5.5-2026-11-01", "at": "2026-12-21T10:00:00Z" }, "small": { "ranAs": "small-2", "at": "2026-12-20T10:00:00Z" } } });
        settings.view = Some(json!({ "providers": [command.clone()], "suggestions": [], "fallback": { "name": "Other models", "timeoutSecs": 120, "maxChars": 40000 } }));
        settings.cards = vec![Card::new(command, false)];
        let settings = std::rc::Rc::new(std::cell::RefCell::new(settings));
        let mut harness = fabric_ui::Harness::new(move |ui| settings.borrow_mut().card_ui(ui, 0));
        harness.set_size(fabric_ui::vec2(900.0, 1600.0)).step();
        harness.get_label("Runs as gpt-5.5-2026-11-01, seen 2026-12-21");
        harness.get_label("Runs as small-2, seen 2026-12-20");
        harness.get_label("Not run yet");
    }

    #[test]
    fn unchecking_a_listed_model_is_a_change_and_is_sent_hidden() {
        let mut card = Card::new(json!({ "id": "g", "name": "Groq", "kind": "openAi", "baseUrl": "https://api.groq.com/openai/v1", "models": [{ "id": "a" }, { "id": "b" }], "hidden": [] }), false);
        card.hidden.push(String::from("b"));
        assert!(card.changed());
        assert_eq!(card.read()["hidden"], json!(["b"]));
        assert_eq!(card.limit_models(), vec![(String::from("a"), String::from("a"))]);
    }

    /// A limit typed into a model's row of the limits table, or stepped with its buttons, is a change, and is saved
    /// as that model's limit (the other model's left to its suggestion).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_limit_typed_or_stepped_in_a_models_row_is_a_change_saved_for_that_model() {
        taskproxy::shell_view::testing::use_throwaway_key();
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let mut settings = AiSettings::new(app, Arc::new(|| {}));
        settings.asked = true;
        settings.view = Some(json!({ "providers": [], "suggestions": [{ "name": "Llama", "matches": ["llama"], "timeoutSecs": 200, "maxChars": 30000 }], "fallback": { "name": "Other models", "timeoutSecs": 120, "maxChars": 40000 } }));
        settings.cards = vec![Card::new(json!({ "id": "p1", "name": "Ollama", "kind": "openAi", "baseUrl": "http://localhost:11434/v1", "command": "", "keySet": false, "models": [{ "id": "llama3", "name": "" }, { "id": "qwen", "name": "" }], "hidden": [], "limits": {} }), false)];
        let settings = std::rc::Rc::new(std::cell::RefCell::new(settings));
        let drawn = settings.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(fabric_ui::vec2(1000.0, 4000.0)).step();
        assert!(!settings.borrow().dirty);
        harness.click(fabric_ui::Role::SpinButton, "Seconds to wait for llama3").type_text("450");
        assert!(settings.borrow().dirty, "typing a limit is a change");
        assert_eq!(settings.borrow().cards[0].read()["limits"], json!({ "llama3": { "timeoutSecs": 450 } }));
        // (Stepped up from the suggestion, as nothing is typed in it)
        harness.click(fabric_ui::Role::Button, "More: Most characters sent to llama3");
        assert_eq!(settings.borrow().cards[0].read()["limits"], json!({ "llama3": { "timeoutSecs": 450, "maxChars": 31000 } }));
        assert!(settings.borrow().cards[0].changed());
    }

    /// Each remote screen makes its own: dropping it removes its event listener, while the app lives on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_aisettings_stops_listening() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> = {
            let woken = woken.clone();
            std::sync::Arc::new(move || {
                woken.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
        };
        let woken_now = || woken.load(std::sync::atomic::Ordering::SeqCst);
        let shown = crate::ai_settings::AiSettings::new(app.clone(), wake);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "ai-settings-changed", serde_json::json!({}));
        assert!(woken_now() > before, "heard while shown");
        drop(shown);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "ai-settings-changed", serde_json::json!({}));
        assert_eq!(woken_now(), before, "not heard once dropped");
    }
}
