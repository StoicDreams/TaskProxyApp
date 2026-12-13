//! Settings' Local Models tab: Ollama on this computer, with nothing typed in a terminal. Its own tabs (kept with the
//! project, as the AI tab's are):
//! - **Ollama**: whether it's installed and running and its version, the steps that install or update it (each run in
//!   Terminals with its Run button, as language packs' are), Start, how long a model stays loaded after its
//!   last request, the models loaded now with the memory they take and Unload, and a way to AI settings.
//! - **Installed Models**: each model pulled, with its size, family, parameters, quantization and context length,
//!   Pull Again and Delete (asked first), the disk they take, and pulling any model by name, with its progress and
//!   Cancel.
//! - **Choose a Model**: the catalog of models for Task Proxy's jobs (`taskproxy::services::ollama`), each saying
//!   whether it fits this computer's graphics memory, will run on the CPU, or doesn't fit, with Pull.
//!
//! The services do the work (`ollama_*` commands); pulls go on there whatever happens to this screen, and their
//! progress comes back as `ollama-pull` events.

use crate::widgets::{Action, PADDING};
use fabric_ui::{Color, Ui};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::ollama::{DEFAULT_KEEP_ALIVE, KEEP_ALIVE_KEY};

/// The tabs, as kept with the project.
pub const TABS: [&str; 3] = ["Ollama", "Installed Models", "Choose a Model"];

/// How long a model may stay loaded after its last request: what's kept, and how it's said.
pub const KEEP_ALIVE: [(&str, &str); 7] = [
    ("0", "Unload it at once"),
    ("5m", "5 minutes (Ollama's default)"),
    ("15m", "15 minutes"),
    ("30m", "30 minutes"),
    ("1h", "1 hour"),
    ("4h", "4 hours"),
    ("-1", "Until Ollama stops"),
];

/// What Task Proxy's jobs are called, by the catalog's names for them.
fn job_name(job: &str) -> &str {
    match job {
        "commit" => "commit messages",
        "review" => "reviews",
        "pages" => "page drafts",
        other => other,
    }
}

/// Bytes as Ollama shows a model's size: 4.7 GB, 986 MB.
pub fn size_text(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 10.0 {
        format!("{gb:.0} GB")
    } else if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{:.0} MB", (bytes as f64 / 1e6).max(1.0))
    }
}

/// A context length in tokens, as models are described: 32K.
pub fn context_text(tokens: u64) -> String {
    if tokens >= 1024 { format!("{}K", tokens / 1024) } else { tokens.to_string() }
}

/// What a pulled model is, in one line: its family, parameters, quantization, context length and size.
pub fn details_line(model: &Value) -> String {
    let mut parts: Vec<String> = ["family", "parameters", "quantization"].iter().filter_map(|key| model[*key].as_str().filter(|v| !v.is_empty()).map(String::from)).collect();
    if let Some(tokens) = model["contextLength"].as_u64() {
        parts.push(format!("{} tokens of context", context_text(tokens)));
    }
    parts.push(size_text(model["size"].as_u64().unwrap_or_default()));
    parts.join(" · ")
}

/// This computer, as the catalog says it: its memory and its graphics cards.
pub fn computer_line(computer: &Value) -> String {
    let gb = |bytes: u64| format!("{} GB", (bytes as f64 / (1u64 << 30) as f64).round().max(1.0) as u64);
    let memory = gb(computer["memory"].as_u64().unwrap_or_default());
    let cards: Vec<String> = computer["gpus"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|g| g["kind"] != "apple")
        .map(|g| format!("{} with {}", g["name"].as_str().unwrap_or("A graphics card"), gb(g["memory"].as_u64().unwrap_or_default())))
        .collect();
    let apple = computer["gpus"].as_array().into_iter().flatten().any(|g| g["kind"] == "apple");
    if apple {
        format!("This computer has {memory} of unified memory, shared by Apple Silicon's processor and graphics.")
    } else if cards.is_empty() {
        format!("This computer has {memory} of memory, and no graphics card Ollama can run models on was found.")
    } else {
        format!("This computer has {memory} of memory, and {}.", cards.join(", and "))
    }
}

/// When a loaded model is unloaded, from `/api/ps`' `expires_at`, in this computer's time.
pub fn unloads_at(expires: &str) -> Option<String> {
    let at = crate::clock::local(&chrono::DateTime::parse_from_rfc3339(expires).ok()?);
    // (Kept until Ollama stops, it says a time hundreds of years away)
    if at.signed_duration_since(crate::clock::now()).num_days() > 365 {
        return Some(String::from("Stays loaded until Ollama stops"));
    }
    Some(format!("Unloads at {}", at.format("%H:%M")))
}

enum Incoming {
    Status(Result<Value, String>),
    Models(Result<Value, String>),
    Loaded(Result<Value, String>),
    Catalog(Result<Value, String>),
    /// The pulls going, as asked for when `ends` pulls had ended.
    Pulls(u64, Vec<Value>),
    Pull(Value),
    Changed,
    HasProvider(bool),
    Note(&'static str, String, &'static str),
    Started(String),
    /// Start's answer: Ollama's state once it answers, or why it didn't start.
    StartEnded(Result<Value, String>),
}

pub struct LocalModels {
    app: AppCtx,
    /// Its listener for Ollama's events, let go with it (a remote screen's Settings comes and goes).
    listener: u64,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub tab: usize,
    kept_tab: crate::kept_tab::KeptTab,
    asked: bool,
    status: Option<Result<Value, String>>,
    models: Option<Result<Value, String>>,
    loaded: Option<Result<Value, String>>,
    catalog: Option<Result<Value, String>>,
    /// The pulls going, by model.
    pub pulls: BTreeMap<String, Value>,
    has_provider: Option<bool>,
    /// The model name typed to pull.
    pub pull_name: String,
    /// Pull by Name's dialog is open.
    pub pulling_by_name: bool,
    /// A model whose Delete was chosen, asked about.
    pub confirm_delete: Option<String>,
    starting: bool,
    /// Notes by the part they're about, shown by it.
    pub notes: HashMap<&'static str, (String, &'static str)>,
    /// A step just started: its terminal, for Terminals to show.
    pub started: Option<String>,
    /// Open AI Settings was chosen, for Settings to show its AI tab.
    pub open_ai: bool,
    /// How many pulls have ended here, and when each model's last did (by that count): the pulls going, asked for
    /// before one ended, don't bring it back (2026-12-10: a pull done while they were asked for showed as going for
    /// good).
    ends: u64,
    ended: HashMap<String, u64>,
    /// How long a model stays loaded, as chosen until its save lands.
    chosen: crate::settings::Chosen,
}

impl Drop for LocalModels {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl LocalModels {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> LocalModels {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                let item = match event {
                    "ollama-pull" => Incoming::Pull(payload.clone()),
                    "ollama-changed" => Incoming::Changed,
                    "ai-settings-changed" => Incoming::HasProvider(has_ollama(payload)),
                    _ => return,
                };
                if let Ok(mut i) = inbox.lock() {
                    i.push(item);
                }
                wake();
            })
        };
        LocalModels {
            app,
            listener,
            inbox,
            wake,
            tab: 0,
            kept_tab: crate::kept_tab::KeptTab::new("_localModelsTab"),
            asked: false,
            status: None,
            models: None,
            loaded: None,
            catalog: None,
            pulls: BTreeMap::new(),
            has_provider: None,
            pull_name: String::new(),
            pulling_by_name: false,
            confirm_delete: None,
            starting: false,
            notes: HashMap::new(),
            started: None,
            open_ai: false,
            ends: 0,
            ended: HashMap::new(),
            chosen: crate::settings::Chosen::default(),
        }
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

    /// Reads Ollama's state, its models and those loaded again (Check Again), and the catalog the first time.
    pub fn load(&mut self) {
        self.asked = true;
        self.call("ollama_status", json!({}), |r| Some(Incoming::Status(r)));
        self.reload_models();
        if self.catalog.is_none() {
            self.call("ollama_catalog", json!({}), |r| Some(Incoming::Catalog(r)));
        }
        let ends = self.ends;
        self.call("ollama_pulls", json!({}), move |r| Some(Incoming::Pulls(ends, r.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default())));
        self.call("ai_settings", json!({}), |r| r.ok().map(|v| Incoming::HasProvider(has_ollama(&v))));
    }

    fn reload_models(&mut self) {
        self.call("ollama_models", json!({}), |r| Some(Incoming::Models(r)));
        self.call("ollama_loaded", json!({}), |r| Some(Incoming::Loaded(r)));
    }

    pub fn take_incoming(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            self.receive(item);
        }
        if !self.asked {
            self.load();
        }
    }

    fn receive(&mut self, item: Incoming) {
        match item {
            Incoming::Status(r) => self.status = Some(r),
            Incoming::Models(r) => self.models = Some(r),
            Incoming::Loaded(r) => self.loaded = Some(r),
            Incoming::Catalog(r) => self.catalog = Some(r),
            Incoming::HasProvider(has) => self.has_provider = Some(has),
            Incoming::Pulls(asked, list) => {
                for pull in list {
                    if let Some(model) = pull["model"].as_str()
                        && self.ended.get(model).is_none_or(|ended| *ended <= asked)
                    {
                        self.pulls.insert(model.to_string(), pull.clone());
                    }
                }
            }
            Incoming::Pull(progress) => {
                let Some(model) = progress["model"].as_str().map(String::from) else { return };
                if progress["error"].is_string() || progress["cancelled"] == true || progress["done"] == true {
                    self.ends += 1;
                    self.ended.insert(model.clone(), self.ends);
                }
                if let Some(error) = progress["error"].as_str() {
                    self.pulls.remove(&model);
                    self.notes.insert("pull", (format!("{model} wasn't pulled. {error}"), "danger"));
                } else if progress["cancelled"] == true {
                    self.pulls.remove(&model);
                    self.notes.insert("pull", (format!("Pulling {model} was cancelled. Pull it again to carry on from where it stopped."), "info"));
                } else if progress["done"] == true {
                    self.pulls.remove(&model);
                    let offered = if self.has_provider == Some(true) { "It's offered at once wherever you choose a model to write with AI." } else { "Add Ollama as a provider in AI settings to write with it." };
                    self.notes.insert("pull", (format!("{model} is pulled. {offered}"), "success"));
                } else {
                    self.pulls.insert(model, progress);
                }
            }
            Incoming::Changed => {
                self.reload_models();
                self.call("ollama_status", json!({}), |r| Some(Incoming::Status(r)));
            }
            Incoming::Note(part, text, variant) => {
                self.notes.insert(part, (text, variant));
            }
            Incoming::Started(name) => self.started = Some(name),
            Incoming::StartEnded(result) => {
                self.starting = false;
                match result {
                    Ok(status) => {
                        self.status = Some(Ok(status));
                        self.notes.insert("ollama", (String::from("Ollama is running."), "success"));
                        self.reload_models();
                    }
                    Err(err) => {
                        self.notes.insert("ollama", (err, "danger"));
                    }
                }
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.take_incoming();
        crate::layout::screen_header(ui, "Local Models", Some("Run AI drafts on this computer with Ollama: free, and nothing you send leaves it. Install it, choose models that fit this computer, and they're offered wherever you write with AI."), &[]);
        let app = self.app.clone();
        self.kept_tab.tabs(ui, &app, &mut self.tab, &TABS);
        ui.add_space(PADDING);
        match self.tab {
            0 => self.ollama_ui(ui),
            1 => self.models_ui(ui),
            _ => self.catalog_ui(ui),
        }
    }

    fn note_ui(&mut self, ui: &mut Ui, part: &'static str) {
        if let Some((text, variant)) = self.notes.get(part).cloned()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.notes.remove(part);
        }
    }

    fn running(&self) -> bool {
        matches!(&self.status, Some(Ok(status)) if status["running"] == true)
    }

    /// Runs a step's command in Terminals, in the open project.
    fn run_step(&mut self, name: &str, command: &str) {
        if taskproxy::shell_view::open_project(&self.app).is_none() {
            self.notes.insert("ollama", (String::from("Open a project first. Its commands run in Terminals."), "warning"));
            return;
        }
        let terminal = name.to_string();
        self.call("run_script", json!({ "terminalId": name, "scriptContent": command, "args": [], "inSeparateWindow": false, "queue": false, "isPageScript": false }), move |r| Some(match r {
            Ok(_) => Incoming::Started(terminal),
            Err(err) => Incoming::Note("ollama", err, "danger"),
        }));
    }

    /* ---- Ollama ---- */

    fn ollama_ui(&mut self, ui: &mut Ui) {
        let Some(status) = self.status.clone() else {
            ui.label("Looking for Ollama…");
            return;
        };
        let status = match status {
            Ok(status) => status,
            Err(err) => {
                crate::widgets::alert(ui, &format!("Ollama's state couldn't be read. {err}"), "danger", false);
                return;
            }
        };
        let installed = status["installed"].as_str().is_some_and(|p| !p.is_empty());
        let running = status["running"] == true;
        let version = status["version"].as_str().map(|v| format!(" {v}")).unwrap_or_default();
        let (said, theme) = match (installed || running, running) {
            (_, true) => (format!("Ollama{version} is running on this computer."), "success"),
            (true, false) => (format!("Ollama{version} is installed, but not running."), "warning"),
            _ => (String::from("Ollama isn't installed on this computer. Install it with this step, then check again."), "info"),
        };
        crate::widgets::alert(ui, &said, theme, false);
        self.note_ui(ui, "ollama");
        if !installed && !running {
            if let Some(run) = ui.push_id("install", |ui| crate::languages::steps_ui(ui, status["install"].as_array().map(Vec::as_slice).unwrap_or_default())) {
                self.run_step("Install Ollama", &run);
            }
        } else if !running && let Some(start) = status["start"].as_array().filter(|s| !s.is_empty()) {
            ui.wrapped_label("Ollama runs as a service here, so it's started as one:");
            if let Some(run) = ui.push_id("start", |ui| crate::languages::steps_ui(ui, start)) {
                self.run_step("Start Ollama", &run);
            }
        }
        if installed || running {
            let update = status["update"].as_array().cloned().unwrap_or_default();
            let shown = ui.collapsing_with_id("update", "Update Ollama", false, |ui| crate::languages::steps_ui(ui, &update));
            if let Some(Some(run)) = shown.body {
                self.run_step("Update Ollama", &run);
            }
        }
        // Check Again on the left; Start, the primary action, on the right
        let start = installed && !running && status["start"].as_array().is_none_or(Vec::is_empty);
        let mut right = Vec::new();
        if start {
            let mut action = Action::icon(if self.starting { "Starting…" } else { "Start Ollama" }, "play", "primary");
            action.enabled = !self.starting;
            right.push(action);
        }
        let (check, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::icon_button(ui, "refresh", "Check Again", "info").clicked(), &right);
        if check {
            self.load();
        }
        if pressed.first().is_some_and(|r| r.clicked()) {
            self.starting = true;
            self.call("ollama_start", json!({}), |r| Some(Incoming::StartEnded(r)));
        }
        self.keep_alive_ui(ui, &status);
        self.loaded_ui(ui);
        let open_ai = crate::layout::section_header(ui, "Writing with Its Models", &[Action::icon("Open AI Settings", "robot", "")]);
        let said = match self.has_provider {
            Some(true) => "Ollama is a provider in AI settings, so the models pulled here are offered wherever you write with AI, and each one's suggested limits come from its own context length.",
            _ => "Add Ollama as a provider in AI settings, and the models pulled here are offered wherever you write with AI.",
        };
        ui.wrapped_label(said);
        if open_ai[0].clicked() {
            self.open_ai = true;
        }
    }

    fn keep_alive_ui(&mut self, ui: &mut Ui, status: &Value) {
        crate::layout::section_header(ui, "Keep a Model Loaded", &[]);
        ui.wrapped_label("How long a model stays in memory after its last request. Longer answers sooner the next time; shorter frees the memory for other programs. Task Proxy's own requests always ask for this, and Ollama started from here uses it for every program's.");
        let kept = self.chosen.or(KEEP_ALIVE_KEY, || taskproxy::shell_view::app_value(&self.app, KEEP_ALIVE_KEY));
        let kept = kept.as_str().or(status["keepAlive"].as_str()).unwrap_or(DEFAULT_KEEP_ALIVE).to_string();
        let mut at = KEEP_ALIVE.iter().position(|(v, _)| *v == kept).unwrap_or(1);
        let labels: Vec<&str> = KEEP_ALIVE.iter().map(|(_, l)| *l).collect();
        if crate::widgets::select(ui, "Keep a model loaded for", &mut at, &labels).changed() {
            let value = KEEP_ALIVE[at].0;
            self.chosen.save_app(&self.app, &self.wake, "native-local-models", KEEP_ALIVE_KEY, json!(value));
            self.call("ollama_keep_alive", json!({ "value": value }), move |r| {
                Some(match r {
                    Ok(_) => Incoming::Note("keep", String::from("Saved, and applied to the models loaded now."), "success"),
                    Err(err) => Incoming::Note("keep", err, "danger"),
                })
            });
        }
        if let Some(err) = self.chosen.take_failed_for(KEEP_ALIVE_KEY) {
            self.notes.insert("keep", (format!("The choice couldn't be kept: {err}"), "danger"));
        }
        self.note_ui(ui, "keep");
    }

    fn loaded_ui(&mut self, ui: &mut Ui) {
        crate::layout::section_header(ui, "Loaded Now", &[]);
        self.note_ui(ui, "loaded");
        match self.loaded.clone() {
            None => {
                ui.label("Loading…");
            }
            Some(Err(_)) if !self.running() => {
                ui.wrapped_label("None: Ollama isn't running.");
            }
            Some(Err(err)) => {
                crate::widgets::alert(ui, &format!("The models loaded couldn't be read. {err}"), "danger", false);
            }
            Some(Ok(list)) => {
                let list = list.as_array().cloned().unwrap_or_default();
                if list.is_empty() {
                    ui.wrapped_label("None. A model loads when it's asked for, and stays loaded for the time above.");
                }
                for model in list {
                    let name = model["name"].as_str().unwrap_or_default().to_string();
                    ui.push_id(("loaded", &name), |ui| {
                        crate::widgets::bordered(ui, Color::TRANSPARENT, None, |ui| {
                            crate::widgets::strong(ui, &name);
                            let size = model["size"].as_u64().unwrap_or_default();
                            let vram = model["sizeVram"].as_u64().unwrap_or_default();
                            let place = if vram >= size && size > 0 {
                                format!("Uses {} of graphics memory", size_text(size))
                            } else if vram > 0 {
                                format!("Uses {}: {} of it graphics memory, the rest on the CPU", size_text(size), size_text(vram))
                            } else {
                                format!("Uses {} of memory, on the CPU", size_text(size))
                            };
                            ui.wrapped_label(&place);
                            if let Some(at) = model["expiresAt"].as_str().and_then(unloads_at) {
                                ui.weak(&at);
                            }
                            let (_, pressed) = crate::widgets::action_row(ui, |_| (), &[Action::icon("Unload", "stop", "")]);
                            if pressed[0].clicked() {
                                let said = format!("{name} was unloaded.");
                                self.call("ollama_unload", json!({ "model": name }), move |r| {
                                    Some(match r {
                                        Ok(_) => Incoming::Note("loaded", said, "success"),
                                        Err(err) => Incoming::Note("loaded", err, "danger"),
                                    })
                                });
                            }
                        });
                    });
                    ui.add_space(PADDING * 0.5);
                }
            }
        }
    }

    /* ---- Installed models ---- */

    fn pull(&mut self, name: &str) {
        let name = name.trim().to_string();
        if name.is_empty() {
            self.notes.insert("pull", (String::from("Type a model's name first, such as qwen2.5-coder:7b."), "warning"));
            return;
        }
        self.pulls.insert(name.clone(), json!({ "model": name, "phase": "Starting", "completed": 0, "total": 0 }));
        self.call("ollama_pull", json!({ "model": name }), move |r| match r {
            Ok(_) => None,
            Err(err) => Some(Incoming::Pull(json!({ "model": name, "error": err }))),
        });
    }

    /// The pulls going, each with its progress and Cancel.
    fn pulls_ui(&mut self, ui: &mut Ui, only: Option<&str>) {
        let pulls: Vec<(String, Value)> = self.pulls.iter().filter(|(m, _)| only.is_none_or(|o| o == m.as_str())).map(|(m, p)| (m.clone(), p.clone())).collect();
        for (model, progress) in pulls {
            ui.push_id(("pull", &model), |ui| {
                let (done, total) = (progress["completed"].as_u64().unwrap_or_default(), progress["total"].as_u64().unwrap_or_default());
                let phase = progress["phase"].as_str().unwrap_or("Starting");
                let amount = if total > 0 { format!(": {} of {}", size_text(done), size_text(total)) } else { String::new() };
                ui.wrapped_label(&format!("Pulling {model}. {phase}{amount}"));
                crate::widgets::progress_bar(ui, if total > 0 { done as f32 / total as f32 } else { 0.0 }, &format!("Pulling {model}"), "success");
                let (_, pressed) = crate::widgets::action_row(ui, |_| (), &[Action::icon("Cancel", "xmark", "secondary")]);
                if pressed[0].clicked() {
                    self.call("ollama_pull_cancel", json!({ "model": model }), |r| r.err().map(|err| Incoming::Note("pull", err, "danger")));
                }
            });
        }
    }

    fn models_ui(&mut self, ui: &mut Ui) {
        if !self.running() && self.status.is_some() {
            crate::widgets::alert(ui, "Ollama isn't running. Start it on the Ollama tab to see and pull its models.", "warning", false);
        }
        // The installed models, Pull by Name (the primary action) at the right of their title
        let pressed = crate::layout::section_header(ui, "Installed Models", &[Action::icon("Pull by Name", "download", "primary")]);
        if pressed[0].clicked() {
            self.pulling_by_name = true;
        }
        self.pull_dialog_ui(ui);
        self.note_ui(ui, "pull");
        self.pulls_ui(ui, None);
        self.note_ui(ui, "models");
        match self.models.clone() {
            None => {
                ui.label("Loading…");
            }
            Some(Err(_)) if !self.running() => {
                ui.wrapped_label("They're listed while Ollama runs.");
            }
            Some(Err(err)) => {
                crate::widgets::alert(ui, &format!("The models couldn't be listed. {err}"), "danger", false);
            }
            Some(Ok(list)) => {
                let models = list["models"].as_array().cloned().unwrap_or_default();
                if models.is_empty() {
                    if crate::layout::empty_state(ui, "No models yet", "Pulled models are offered wherever you write with AI. Choose one that fits this computer, or pull one by its name.", Some(Action::icon("Choose a Model", "list", "success"))) {
                        self.tab = 2;
                        self.kept_tab.keep(&self.app, TABS[2]);
                    }
                } else {
                    let used = size_text(list["diskUsed"].as_u64().unwrap_or_default());
                    ui.wrapped_label(&format!("{} {} {used} of disk space.", models.len(), if models.len() == 1 { "model uses" } else { "models use" }));
                }
                for model in models {
                    let name = model["name"].as_str().unwrap_or_default().to_string();
                    ui.push_id(("model", &name), |ui| self.model_card(ui, &name, &model));
                    ui.add_space(PADDING * 0.5);
                }
            }
        }
    }

    /// Pull by Name's dialog: any model in Ollama's library or on Hugging Face, by its name.
    fn pull_dialog_ui(&mut self, ui: &mut Ui) {
        if !self.pulling_by_name {
            return;
        }
        let mut open = true;
        let ready = !self.pull_name.trim().is_empty();
        let answer = crate::layout::DialogForm::new("Pull a Model", &[Action::icon("Pull", "download", "primary").enabled(ready)])
            .width(520.0)
            .hint((!ready).then_some("Type a model's name to pull it."))
            .show(ui, &mut open, |ui| {
                ui.wrapped_label("Any model in Ollama's library, by its name, such as qwen2.5-coder:7b, or one on Hugging Face, such as hf.co/user/model. Pulling one already here gets its newest version.");
                crate::widgets::text_field(ui, "Model name", &mut self.pull_name, "qwen2.5-coder:7b", false);
            });
        if answer.pressed == Some(0) {
            self.pulling_by_name = false;
            let name = std::mem::take(&mut self.pull_name);
            self.pull(&name);
        } else if answer.cancelled {
            self.pulling_by_name = false;
        }
    }

    fn model_card(&mut self, ui: &mut Ui, name: &str, model: &Value) {
        crate::widgets::bordered(ui, Color::TRANSPARENT, None, |ui| {
            crate::widgets::strong(ui, name);
            ui.wrapped_label(&details_line(model));
            if self.pulls.contains_key(name) {
                return;
            }
            // Its actions at the right: Pull Again, then Delete (asking first)
            let (_, pressed) = crate::widgets::action_row(ui, |_| {}, &[Action::icon("Pull Again", "download", ""), Action::icon("Delete Model", "trash", "")]);
            ui.tooltip(&pressed[0], "Gets its newest version, when there is one: Ollama downloads only what changed, and nothing when it's up to date.");
            if pressed[1].clicked() {
                self.confirm_delete = Some(name.to_string());
            }
            if pressed[0].clicked() {
                self.pull(name);
            }
        });
        if self.confirm_delete.as_deref() == Some(name) {
            let mut open = true;
            let message = format!("Delete {name}? It frees {} of disk space. Pull it again to have it back.", size_text(model["size"].as_u64().unwrap_or_default()));
            let answer = ui.confirm_dialog(&mut open, "Delete Model", &message, "Delete", "Cancel");
            if answer == Some(true) {
                let said = format!("{name} was deleted.");
                self.call("ollama_delete", json!({ "model": name }), move |r| {
                    Some(match r {
                        Ok(_) => Incoming::Note("models", said, "success"),
                        Err(err) => Incoming::Note("models", err, "danger"),
                    })
                });
            }
            if answer.is_some() || !open {
                self.confirm_delete = None;
            }
        }
        self.pulls_ui(ui, Some(name));
    }

    /* ---- The catalog ---- */

    fn catalog_ui(&mut self, ui: &mut Ui) {
        let Some(catalog) = self.catalog.clone() else {
            ui.label("Loading…");
            return;
        };
        let catalog = match catalog {
            Ok(catalog) => catalog,
            Err(err) => {
                crate::widgets::alert(ui, &format!("The catalog couldn't be read. {err}"), "danger", false);
                return;
            }
        };
        ui.wrapped_label(&computer_line(&catalog["computer"]));
        ui.wrapped_label("Models chosen for Task Proxy's jobs. A model that fits your graphics memory answers quickly; one that runs on the CPU works, but slowly.");
        if let Some(note) = catalog["note"].as_str() {
            crate::widgets::alert(ui, &format!("These are the models built into this version of Task Proxy. {note}"), "info", false);
        }
        if !self.running() && self.status.is_some() {
            crate::widgets::alert(ui, "Ollama isn't running. Start it on the Ollama tab to pull these.", "warning", false);
        }
        self.note_ui(ui, "pull");
        let pulled: Vec<String> = match &self.models {
            Some(Ok(list)) => list["models"].as_array().into_iter().flatten().filter_map(|m| m["name"].as_str().map(String::from)).collect(),
            _ => Vec::new(),
        };
        for model in catalog["models"].as_array().cloned().unwrap_or_default() {
            let name = model["name"].as_str().unwrap_or_default().to_string();
            ui.push_id(("catalog", &name), |ui| self.catalog_card(ui, &name, &model, pulled.contains(&name)));
            ui.add_space(PADDING * 0.5);
        }
    }

    fn catalog_card(&mut self, ui: &mut Ui, name: &str, model: &Value, pulled: bool) {
        let level = model["fit"]["level"].as_str().unwrap_or("none");
        let (theme, icon) = match level {
            "gpu" => ("success", "circle_check"),
            "cpu" => ("warning", "circle_exclamation"),
            _ => ("danger", "circle_xmark"),
        };
        let accent = crate::widgets::color(ui, theme);
        crate::widgets::bordered(ui, Color::TRANSPARENT, accent, |ui| {
            let t = ui.theme().clone();
            crate::widgets::strong_sized(ui, model["title"].as_str().unwrap_or(name), (t.text_size * 1.15).round());
            ui.horizontal_wrapped(|ui| {
                crate::widgets::code_chip(ui, name);
                let context = model["contextLength"].as_u64().map(|c| format!(" · {} tokens of context", context_text(c))).unwrap_or_default();
                ui.weak(&format!("{} download{context}", size_text(model["size"].as_u64().unwrap_or_default())));
            });
            // Whether it fits, with its icon in the fit's colour
            let side = t.text_size * 1.2;
            let at = ui.cursor();
            crate::widgets::inset(ui, side + PADDING * 0.5, 0.0, |ui| ui.wrapped_label(model["fit"]["text"].as_str().unwrap_or_default()));
            crate::icons::paint(ui, icon, fabric_ui::Rect::from_min_size(at, fabric_ui::vec2(side, side)), accent.unwrap_or(t.text));
            let jobs: Vec<&str> = model["jobs"].as_array().into_iter().flatten().filter_map(Value::as_str).map(job_name).collect();
            if !jobs.is_empty() {
                ui.wrapped_label(&format!("Good for {}.", list_words(&jobs)));
            }
            if let Some(about) = model["about"].as_str() {
                ui.wrapped_label(about);
            }
            if self.pulls.contains_key(name) {
                return;
            }
            let action = if pulled { Action::icon("Pull Again", "download", "info") } else { Action::icon("Pull", "download", if level == "none" { "secondary" } else { "primary" }) };
            let (_, pressed) = crate::widgets::action_row(
                ui,
                |ui| {
                    if pulled {
                        ui.weak("Pulled");
                    }
                },
                &[action],
            );
            if pressed[0].clicked() {
                self.pull(name);
            }
        });
        self.pulls_ui(ui, Some(name));
    }
}

/// Words joined as a sentence says them: "a, b and c".
fn list_words(words: &[&str]) -> String {
    match words {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Whether AI settings (`ai_settings`' view) have the Ollama on this computer as a provider.
fn has_ollama(view: &Value) -> bool {
    view["providers"].as_array().into_iter().flatten().any(|p| {
        let base = p["baseUrl"].as_str().unwrap_or_default();
        base.contains(":11434") && (base.contains("localhost") || base.contains("127.0.0.1") || base.contains("[::1]"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};
    use std::cell::RefCell;

    /// Let go (a remote screen's Settings closing), it stops listening for Ollama's events.
    #[test]
    fn local_models_let_go_stop_listening() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let models = LocalModels::new(app.clone(), Arc::new(|| {}));
        let inbox = models.inbox.clone();
        assert_eq!(Arc::strong_count(&inbox), 3, "its own, its listener's and this one");
        drop(models);
        assert_eq!(Arc::strong_count(&inbox), 1, "only this one, the app still running");
        drop(app);
    }
    use std::rc::Rc;

    fn app() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        // (Whatever a screen asks is answered made up: no test reaches this computer's Ollama)
        taskproxy::shell_view::testing::show_ollama(&app, json!({ "installed": true, "running": true, "version": "2.13.1" })).unwrap();
        (app, dir)
    }

    fn screen(app: &AppCtx) -> Rc<RefCell<LocalModels>> {
        let mut screen = LocalModels::new(app.clone(), Arc::new(|| {}));
        // (Nothing asked of the services: what each test shows is set)
        screen.asked = true;
        Rc::new(RefCell::new(screen))
    }

    #[test]
    fn sizes_contexts_details_and_the_computer_read_as_people_say_them() {
        assert_eq!(size_text(4_683_087_332), "4.7 GB");
        assert_eq!(size_text(19_851_000_000), "20 GB");
        assert_eq!(size_text(986_000_000), "986 MB");
        assert_eq!(context_text(32768), "32K");
        let model = json!({ "family": "qwen2", "parameters": "7.6B", "quantization": "Q4_K_M", "contextLength": 32768, "size": 4_683_087_332u64 });
        assert_eq!(details_line(&model), "qwen2 · 7.6B · Q4_K_M · 32K tokens of context · 4.7 GB");
        let computer = json!({ "memory": 34_359_738_368u64, "gpus": [{ "name": "NVIDIA GeForce RTX 3060", "memory": 12_884_901_888u64, "kind": "nvidia" }] });
        assert_eq!(computer_line(&computer), "This computer has 32 GB of memory, and NVIDIA GeForce RTX 3060 with 12 GB.");
        assert!(computer_line(&json!({ "memory": 17_179_869_184u64, "gpus": [] })).contains("no graphics card"));
        assert!(computer_line(&json!({ "memory": 17_179_869_184u64, "gpus": [{ "name": "Apple Silicon", "memory": 1, "kind": "apple" }] })).contains("unified memory"));
        assert_eq!(list_words(&["commit messages", "reviews", "page drafts"]), "commit messages, reviews and page drafts");
        assert_eq!(unloads_at("2999-01-01T00:00:00Z").as_deref(), Some("Stays loaded until Ollama stops"));
        assert!(unloads_at("soon").is_none());
        // In this computer's time zone (here, the one the test sets)
        crate::clock::set_zone(chrono::FixedOffset::east_opt(3 * 3600 + 1800).unwrap());
        let soon = chrono::Utc::now() + chrono::Duration::hours(1);
        let shown = soon.with_timezone(&chrono::FixedOffset::east_opt(3 * 3600 + 1800).unwrap()).format("%H:%M").to_string();
        assert_eq!(unloads_at(&soon.to_rfc3339()), Some(format!("Unloads at {shown}")));
    }

    #[test]
    fn an_ollama_provider_is_one_on_this_computers_port() {
        assert!(has_ollama(&json!({ "providers": [{ "baseUrl": "http://localhost:11434/v1" }] })));
        assert!(!has_ollama(&json!({ "providers": [{ "baseUrl": "http://my-pc.local:11434/v1" }] })));
        assert!(!has_ollama(&json!({ "providers": [] })));
    }

    /// Not installed, it says so and offers the install step with Run; installed and stopped, Start is the primary
    /// action at the right, with Check Again.
    #[test]
    fn ollama_is_installed_with_a_run_step_and_started_with_start() {
        let (app, _dir) = app();
        let screen = screen(&app);
        screen.borrow_mut().status = Some(Ok(json!({ "installed": null, "running": false, "install": [{ "title": "Install Ollama with its install script", "command": "sh -c \"curl -fsSL https://ollama.com/install.sh | sh\"" }], "update": [], "start": [], "keepAlive": "5m" })));
        screen.borrow_mut().loaded = Some(Err(String::from("Ollama isn't running.")));
        let drawn = screen.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ollama_ui(ui));
        harness.step();
        harness.get_label("Ollama isn't installed on this computer. Install it with this step, then check again.");
        harness.get_label("1. Install Ollama with its install script");
        harness.get(Role::Button, "Run");
        assert!(harness.query(Role::Button, "Start Ollama").is_none());
        screen.borrow_mut().status = Some(Ok(json!({ "installed": "/usr/local/bin/ollama", "version": "2.13.1", "running": false, "install": [], "update": [{ "title": "Update", "command": "x" }], "start": [], "keepAlive": "5m" })));
        harness.step();
        harness.get_label("Ollama 2.13.1 is installed, but not running.");
        let start = harness.get(Role::Button, "Start Ollama");
        let check = harness.get(Role::Button, "Check Again");
        assert!(start.rect.min.x > check.rect.max.x, "Start at the right");
        harness.get_label("None: Ollama isn't running.");
        // Started, it says so, and that Ollama runs
        screen.borrow_mut().starting = true;
        screen.borrow_mut().receive(Incoming::StartEnded(Ok(json!({ "installed": "/usr/local/bin/ollama", "version": "2.13.1", "running": true, "update": [], "keepAlive": "5m" }))));
        harness.step();
        harness.get_label("Ollama is running.");
        harness.get_label("Ollama 2.13.1 is running on this computer.");
        assert!(!screen.borrow().starting && harness.query(Role::Button, "Start Ollama").is_none());
    }

    /// Loaded models say the memory they take and where, and each has Unload.
    #[test]
    fn loaded_models_show_their_memory_with_unload() {
        let (app, _dir) = app();
        let screen = screen(&app);
        screen.borrow_mut().status = Some(Ok(json!({ "installed": "/usr/bin/ollama", "version": "2.13.1", "running": true, "update": [], "keepAlive": "5m" })));
        screen.borrow_mut().loaded = Some(Ok(json!([{ "name": "qwen2.5-coder:7b", "size": 6_000_000_000u64, "sizeVram": 4_000_000_000u64, "expiresAt": "2999-01-01T00:00:00Z" }])));
        let drawn = screen.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ollama_ui(ui));
        harness.step();
        harness.get_label("Ollama 2.13.1 is running on this computer.");
        harness.get_label("Uses 6.0 GB: 4.0 GB of it graphics memory, the rest on the CPU");
        harness.get(Role::Button, "Unload");
        harness.get(Role::ComboBox, "Keep a model loaded for");
        harness.click(Role::Button, "Open AI Settings").step();
        assert!(screen.borrow().open_ai);
    }

    /// Installed models show what they are and the disk they take; Delete asks first, Cancel on the left.
    #[test]
    fn installed_models_show_their_details_and_delete_asks_first() {
        let (app, _dir) = app();
        let screen = screen(&app);
        screen.borrow_mut().status = Some(Ok(json!({ "running": true })));
        screen.borrow_mut().models = Some(Ok(json!({ "models": [{ "name": "qwen2.5-coder:7b", "family": "qwen2", "parameters": "7.6B", "quantization": "Q4_K_M", "contextLength": 32768, "size": 4_683_087_332u64 }], "diskUsed": 4_683_087_332u64 })));
        let drawn = screen.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().models_ui(ui));
        harness.step();
        harness.get_label("1 model uses 4.7 GB of disk space.");
        harness.get_label("qwen2 · 7.6B · Q4_K_M · 32K tokens of context · 4.7 GB");
        harness.get(Role::Button, "Pull Again");
        harness.click(Role::Button, "Delete Model").steps(2);
        harness.get(Role::AlertDialog, "Delete Model");
        harness.get_label("Delete qwen2.5-coder:7b? It frees 4.7 GB of disk space. Pull it again to have it back.");
        let cancel = harness.get(Role::Button, "Cancel");
        let delete = harness.get(Role::Button, "Delete");
        assert!(delete.rect.min.x > cancel.rect.max.x, "Delete at the right");
        harness.click(Role::Button, "Cancel").step();
        assert_eq!(screen.borrow().confirm_delete, None);
    }

    /// Pull by Name asks for the model's name in a dialog, Pull disabled until one is typed.
    #[test]
    fn pull_by_name_asks_for_the_name_in_a_dialog() {
        let (app, _dir) = app();
        let screen = screen(&app);
        screen.borrow_mut().status = Some(Ok(json!({ "running": true })));
        screen.borrow_mut().models = Some(Ok(json!({ "models": [], "diskUsed": 0 })));
        let drawn = screen.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().models_ui(ui));
        harness.step();
        assert!(harness.query(Role::TextInput, "Model name").is_none(), "no form on the page");
        harness.get_label("No models yet");
        harness.click(Role::Button, "Pull by Name").steps(2);
        harness.get(Role::Dialog, "Pull a Model");
        assert!(harness.get(Role::Button, "Pull").disabled);
        harness.click(Role::Button, "Cancel").steps(2);
        assert!(!screen.borrow().pulling_by_name);
    }

    /// A pull going shows its progress with Cancel, and its end is said by the field.
    #[test]
    fn a_pull_shows_its_progress_and_its_end() {
        let (app, _dir) = app();
        let screen = screen(&app);
        screen.borrow_mut().status = Some(Ok(json!({ "running": true })));
        screen.borrow_mut().models = Some(Ok(json!({ "models": [], "diskUsed": 0 })));
        screen.borrow_mut().receive(Incoming::Pull(json!({ "model": "llama3.2:3b", "phase": "Downloading", "completed": 1_000_000_000u64, "total": 2_000_000_000u64 })));
        let drawn = screen.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().models_ui(ui));
        harness.step();
        harness.get_label("Pulling llama3.2:3b. Downloading: 1.0 GB of 2.0 GB");
        assert_eq!(harness.get(Role::ProgressIndicator, "Pulling llama3.2:3b").value.as_deref(), Some("50%"));
        harness.get(Role::Button, "Cancel");
        screen.borrow_mut().receive(Incoming::Pull(json!({ "model": "llama3.2:3b", "done": true })));
        harness.step();
        assert!(harness.query(Role::ProgressIndicator, "Pulling llama3.2:3b").is_none());
        harness.get_label("llama3.2:3b is pulled. Add Ollama as a provider in AI settings to write with it.");
        screen.borrow_mut().receive(Incoming::Pull(json!({ "model": "gemma3:4b", "error": "pull model manifest: file does not exist" })));
        harness.step();
        harness.get_label("gemma3:4b wasn't pulled. pull model manifest: file does not exist");
    }

    /// A pull that ended while the pulls going were asked for isn't brought back by their answer (2026-12-10: it
    /// showed as going for good, its Cancel saying there was nothing to cancel).
    #[test]
    fn a_pull_ended_since_the_pulls_were_asked_for_stays_ended() {
        let (app, _dir) = app();
        let screen = screen(&app);
        let mut s = screen.borrow_mut();
        let asked = s.ends;
        s.receive(Incoming::Pull(json!({ "model": "llama3.2:3b", "done": true })));
        s.receive(Incoming::Pulls(asked, vec![json!({ "model": "llama3.2:3b", "phase": "Downloading", "completed": 1, "total": 2 })]));
        assert!(!s.pulls.contains_key("llama3.2:3b"), "ended, as said after it was asked");
        let asked = s.ends;
        s.receive(Incoming::Pulls(asked, vec![json!({ "model": "llama3.2:3b", "phase": "Downloading" })]));
        assert!(s.pulls.contains_key("llama3.2:3b"), "pulled again since, it's going");
    }

    /// The catalog says what this computer has and whether each model fits it, with Pull, or Pull Again once pulled.
    #[test]
    fn the_catalog_marks_each_model_with_whether_it_fits() {
        let (app, _dir) = app();
        let screen = screen(&app);
        screen.borrow_mut().status = Some(Ok(json!({ "running": true })));
        screen.borrow_mut().models = Some(Ok(json!({ "models": [{ "name": "llama3.2:3b" }] })));
        screen.borrow_mut().catalog = Some(Ok(json!({
            "computer": { "memory": 34_359_738_368u64, "gpus": [{ "name": "RTX 3060", "memory": 12_884_901_888u64, "kind": "nvidia" }] },
            "models": [
                { "name": "llama3.2:3b", "title": "Llama 3.2 3B", "size": 2_019_000_000u64, "contextLength": 131072, "jobs": ["commit", "pages"], "about": "Small.", "fit": { "level": "gpu", "text": "Fits in your 12 GB of graphics memory" } },
                { "name": "qwen2.5-coder:32b", "title": "Qwen2.5 Coder 32B", "size": 19_851_000_000u64, "contextLength": 32768, "jobs": ["review"], "about": "Large.", "fit": { "level": "cpu", "text": "Too large for your 12 GB of graphics memory: will run on the CPU, slowly" } }
            ] })));
        let drawn = screen.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().catalog_ui(ui));
        harness.step();
        harness.get_label("This computer has 32 GB of memory, and RTX 3060 with 12 GB.");
        harness.get_label("Fits in your 12 GB of graphics memory");
        harness.get_label("Too large for your 12 GB of graphics memory: will run on the CPU, slowly");
        harness.get_label("Good for commit messages and page drafts.");
        harness.get_label("20 GB download · 32K tokens of context");
        harness.get(Role::Button, "Pull Again");
        harness.get(Role::Button, "Pull");
    }
}
