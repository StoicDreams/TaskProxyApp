//! The native favorite scripts (the Hybrid Native UI Plan's Phase 3), as the web bar (`wc/favorites.js`) has them:
//! the open project's favorites as buttons in the header, each running its script (asking first to trust a
//! project not trusted yet) and opening Terminals on its run, and a Favorites panel to add one from the page shown
//! or the project's script files, and to name, set up, order and remove them. They're the app's data
//! (`app-favorite-scripts`), shared with the web bar, and Rust reads, fills and runs their scripts.

use std::collections::HashMap;
use fabric_ui::{Ui, Variant};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

pub const KEY: &str = "app-favorite-scripts";

/// A path as favorites compare them: forward slashes, lower case only where paths ignore it (Windows, macOS).
pub fn normalize(path: &str) -> String {
    taskproxy::common::path_key(path)
}

/// Whether a favorite shows in the project open: one for every project, or one listing it.
pub fn is_shown(favorite: &Value, open: &str) -> bool {
    let projects = favorite["projects"].as_array().cloned().unwrap_or_default();
    projects.is_empty()
        || projects
            .iter()
            .any(|p| p.as_str().is_some_and(|p| normalize(p) == normalize(open)))
}

/// A new favorite (`id`, named `name`) of block `at` of a page's script blocks (`blocks`, as `favorite_candidates`
/// lists them) on page `page` of the project at `project`, shown in that project, its parameters from data.
pub fn page_favorite(id: &str, name: &str, project: &str, page: &str, at: usize, blocks: &[Value]) -> Value {
    let chosen = blocks.get(at).cloned().unwrap_or(Value::Null);
    let text = chosen["text"].as_str().unwrap_or_default();
    let label = chosen["label"].as_str().filter(|l| !l.is_empty()).map(String::from).unwrap_or_else(|| format!("Script {}", at + 1));
    let found: Vec<(String, bool)> = page_params(text).into_iter().map(|n| (n, false)).collect();
    let preview = text.lines().find(|l| !l.trim().is_empty() && !l.trim().starts_with('#')).unwrap_or_default().trim().to_string();
    json!({
        "id": id, "name": name, "icon": null, "project": project,
        "source": { "kind": "page", "page": page, "index": at, "text": text, "count": blocks.len(), "label": label },
        "params": params_for(&[], &found),
        "scopes": { "page": true, "project": true, "global": true }, "projects": [project], "preview": preview,
    })
}

/// The favorite in `list` that runs block `at` (with `text`) of page `page` of the project at `project`: one at that
/// place with that text, else the only one with that text on that page.
pub fn for_block<'a>(list: &'a [Value], project: &str, page: &str, at: usize, text: &str) -> Option<&'a Value> {
    let on_page: Vec<&Value> = list
        .iter()
        .filter(|f| f["source"]["kind"] == "page" && f["source"]["page"] == page && normalize(f["project"].as_str().unwrap_or_default()) == normalize(project))
        .filter(|f| taskproxy::services::triggers::same_script(f["source"]["text"].as_str().unwrap_or_default(), text))
        .collect();
    on_page.iter().find(|f| f["source"]["index"].as_u64() == Some(at as u64)).copied().or_else(|| (on_page.len() == 1).then(|| on_page[0]))
}

/// Whether one of `list` runs a block with `text` on page `page` of the project at `project` (the page's star filled).
pub fn has_block(list: &[Value], project: &str, page: &str, text: &str) -> bool {
    list.iter().any(|f| {
        f["source"]["kind"] == "page"
            && f["source"]["page"] == page
            && normalize(f["project"].as_str().unwrap_or_default()) == normalize(project)
            && taskproxy::services::triggers::same_script(f["source"]["text"].as_str().unwrap_or_default(), text)
    })
}

/// A page script's parameters: the variables it sets (`$name =` in PowerShell, `let name =` or `global name =` in
/// Proxy Terminal's language), the app's own left out (`pageScriptParams`).
pub fn page_params(script: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let b = script.as_bytes();
    let mut i = 0;
    while i < b.len() {
        // (Proxy Terminal's `let name` or `global name`, at the start of a word: the name after it)
        let keyword = ["let", "global"].into_iter().find(|k| {
            b[i..].starts_with(k.as_bytes())
                && b.get(i + k.len()).is_some_and(|c| *c == b' ' || *c == b'\t')
                && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_' || b[i - 1] == b'$'))
        });
        let name_at = match keyword {
            Some(k) => {
                let mut at = i + k.len();
                while at < b.len() && (b[at] == b' ' || b[at] == b'\t') {
                    at += 1;
                }
                Some(at)
            }
            None => (b[i] == b'$').then_some(i + 1),
        };
        if let Some(start) = name_at
            && b.get(start)
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        {
            let mut end = start;
            while end < b.len() && (b[end].is_ascii_alphanumeric() || b[end] == b'_') {
                end += 1;
            }
            let mut after = end;
            while after < b.len() && b[after].is_ascii_whitespace() {
                after += 1;
            }
            let name = &script[start..end];
            let assigned = b.get(after) == Some(&b'=') && b.get(after + 1) != Some(&b'=');
            let lower = name.to_lowercase();
            // (As kebab case, `app-...`, `session-...` or `page-...`: appKey, app_key, App)
            let app_own = ["app", "session", "page"].iter().any(|p| {
                lower.starts_with(p)
                    && name[p.len()..]
                        .chars()
                        .next()
                        .is_none_or(|c| c.is_ascii_uppercase() || c == '_' || c == '-')
            });
            let reserved = ["null", "true", "false", "_"].contains(&lower.as_str());
            if assigned && !app_own && !reserved && !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
            i = end;
            continue;
        }
        i += 1;
    }
    names
}

/// A favorite's parameters: those saved, kept, and new ones added as the web bar adds them (from data, a switch
/// fixed off).
pub fn params_for(saved: &[Value], found: &[(String, bool)]) -> Vec<Value> {
    found
        .iter()
        .map(|(name, switch)| {
            saved
                .iter()
                .find(|p| p["name"] == name.as_str())
                .cloned()
                .unwrap_or_else(|| json!({ "name": name, "fromData": !switch, "value": if *switch { json!(false) } else { json!("") }, "key": "", "switch": switch }))
        })
        .collect()
}

/// What a favorite's filled script was asked with: its run, then the project's and the global values.
type Asked = (Value, HashMap<String, Value>, HashMap<String, Value>);

/// What a favorite's run is asked with. `page` is the values of the page shown that its script uses.
fn run_json(favorite: &Value, page: Map<String, Value>) -> Value {
    json!({
        "id": favorite["id"], "name": favorite["name"], "project": favorite["project"], "source": favorite["source"],
        "params": favorite["params"], "scopes": favorite["scopes"], "pageValues": page,
    })
}

/// A script's first line that does something, for its button's tooltip.
fn first_line(script: &str) -> &str {
    script.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or_default()
}

enum Incoming {
    /// A page favorite's script as it would run, filled.
    Preview(String, Box<Asked>, Result<String, String>),
    /// A favorite's script, to run or show.
    Script {
        id: String,
        result: Result<String, String>,
        run: bool,
    },
    Ran(Result<Value, String>),
    /// Refused until asked: the protected environment(s) named, and the computer it was sent to (None for this one).
    Protected(Value, Option<crate::run_on::Match>, String),
    /// A favorite started on another computer.
    RanThere(Result<crate::run_on::RemoteRun, String>),
    Candidates(Result<Value, String>),
    /// Change `save` of the list saved, or why not.
    Saved(u64, Result<Value, String>),
    /// A project's images that could be a favorite's icon.
    Images(String, Result<Value, String>),
    /// A favorite's image read: its project and path, and the picture.
    Image(String, String, Option<Picture>),
}

/// Choosing a favorite's project image: its id, the images (once read), and the one chosen.
pub type ImagePick = (String, Option<Result<Vec<String>, String>>, String);

/// A favorite's image, as read: a picture decoded, or an SVG drawn as an icon.
pub enum Picture {
    Decoded(fabric_ui::images::DecodedImage),
    Shown(fabric_ui::TextureId),
}

pub struct Favorites {
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// The favorite chosen in the panel.
    pub chosen: Option<String>,
    /// Adding: the scripts that can be added (the page's and the project's files).
    pub candidates: Option<Result<Value, String>>,
    /// Scripts read, by favorite id, to show.
    pub scripts: Map<String, Value>,
    /// Page favorites' scripts as they would run now, filled, by favorite id: what each was asked with, and the script
    /// once answered.
    previews: HashMap<String, (Asked, Option<String>)>,
    /// The values of the page shown, for a run's page scope.
    page: Vec<(String, String)>,
    /// A favorite waiting for its project to be trusted.
    pub trust: Option<String>,
    pub removing: Option<String>,
    pub note: Option<(String, Variant)>,
    /// The project open when `note`, `confirm`, `trust` and `removing` were set: another one's are let go.
    shown_for: Option<String>,
    /// A run that started, for the window to show in Terminals: its id and project.
    pub started: Option<(String, String)>,
    /// A run that started on another computer, for Terminals to follow.
    pub started_remote: Option<crate::run_on::RemoteRun>,
    /// A favorite waiting for the protected environment's question, and the computer it runs on (None for this one).
    pub confirm: crate::protect::Confirm<(Value, Option<crate::run_on::Match>)>,
    /// Where the open project's favorites run: this computer, or another with the project too.
    pub run_on: crate::run_on::RunOn,
    /// Choosing a favorite's icon or emoji with the icon search: the favorite's id.
    pub icon_pick: Option<(String, crate::icon_search::IconSearch)>,
    /// Choosing one of its project's images: the favorite's id, the images, and the one chosen.
    pub image_pick: Option<ImagePick>,
    /// Images read, by project and path (None while reading, or when they can't be drawn).
    images: HashMap<(String, String), Option<Picture>>,
    /// The list as changed here, while its changes are saved: the last change's number, and the list.
    pending: Option<(u64, Vec<Value>)>,
    saves: u64,
}

/// The favorites as kept in app data.
fn kept_list(app: &AppCtx) -> Vec<Value> {
    taskproxy::shell_view::app_value(app, KEY).as_array().cloned().unwrap_or_default()
}

impl Favorites {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Favorites {
        Favorites {
            run_on: crate::run_on::RunOn::new(app.clone(), wake.clone()),
            started_remote: None,
            confirm: crate::protect::Confirm::default(),
            app,
            inbox: Arc::default(),
            wake,
            chosen: None,
            candidates: None,
            scripts: Map::new(),
            previews: HashMap::new(),
            page: Vec::new(),
            trust: None,
            removing: None,
            note: None,
            shown_for: None,
            started: None,
            icon_pick: None,
            image_pick: None,
            images: HashMap::new(),
            pending: None,
            saves: 0,
        }
    }

    fn call(
        &self,
        name: &str,
        args: Value,
        then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static,
    ) {
        let (app, inbox, wake, name) = (
            self.app.clone(),
            self.inbox.clone(),
            self.wake.clone(),
            name.to_string(),
        );
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => {
                    taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await
                }
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    /// Every favorite, in order: as changed here while those changes are saved, else as kept.
    pub fn all(&self) -> Vec<Value> {
        if let Some((_, list)) = &self.pending {
            return list.clone();
        }
        kept_list(&self.app)
    }

    /// The favorites the open project shows.
    pub fn shown(&self) -> Vec<Value> {
        let Some(open) = taskproxy::shell_view::open_project(&self.app) else {
            return Vec::new();
        };
        self.all()
            .into_iter()
            .filter(|f| is_shown(f, &open.path))
            .collect()
    }

    /// Changes the list: shown changed at once, and saved in its turn, made to the list as kept once the changes sent
    /// before it have landed (2026-12-10: the whole list as the frame saw it was sent, so a change made before the
    /// last had landed put that one back, and a name typed into lost the letters typed while its save was on its way).
    fn change(&mut self, change: impl Fn(&mut Vec<Value>) + Send + Sync + 'static) {
        let mut shown = self.all();
        change(&mut shown);
        self.saves += 1;
        let save = self.saves;
        self.pending = Some((save, shown));
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let mut list = kept_list(&app);
            change(&mut list);
            let saved = match Args::new(json!({ "patch": { "set": { KEY: list } }, "screen": "native-favorites" })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Saved(save, saved));
            }
            wake();
        });
    }

    /// Changes one favorite, by id.
    fn update(&mut self, id: &str, change: impl Fn(&mut Value) + Send + Sync + 'static) {
        let id = id.to_string();
        self.change(move |list| {
            if let Some(favorite) = list.iter_mut().find(|f| f["id"] == id.as_str()) {
                change(favorite);
            }
        });
    }

    /// Runs a favorite: its script read first, to ask about trusting its project.
    pub fn run(&mut self, id: &str) {
        let Some(favorite) = self.all().into_iter().find(|f| f["id"] == id) else {
            return;
        };
        let id = id.to_string();
        self.call(
            "favorite_script",
            json!({ "project": favorite["project"], "source": favorite["source"] }),
            move |result| Incoming::Script {
                id,
                result: result.map(|s| s.as_str().unwrap_or_default().to_string()),
                run: true,
            },
        );
    }

    /// Asks for a page favorite's script as it would run now, unless it's already asked with these same values.
    fn ask_preview(&mut self, favorite: &Value) {
        if favorite["source"]["kind"] == "file" {
            return;
        }
        let page = if favorite["scopes"]["page"] == false { Map::new() } else { self.page.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect() };
        let run = run_json(favorite, page);
        let (project, global) = taskproxy::shell_view::variable_values(&self.app);
        let id = favorite["id"].as_str().unwrap_or_default().to_string();
        let asked = (run.clone(), project, global);
        let shown = match self.previews.remove(&id) {
            Some(same) if same.0 == asked => {
                self.previews.insert(id, same);
                return;
            }
            // (The one before stays shown until the answer)
            Some((_, shown)) => shown,
            None => None,
        };
        self.previews.insert(id.clone(), (asked.clone(), shown));
        self.call("favorite_preview", json!({ "favorite": run }), move |result| {
            Incoming::Preview(id, Box::new(asked), result.map(|s| s.as_str().unwrap_or_default().to_string()))
        });
    }

    /// A favorite's script as it would run now, once answered.
    pub fn filled(&self, id: &str) -> Option<&str> {
        self.previews.get(id).and_then(|(_, shown)| shown.as_deref())
    }

    fn project_trusted(&self, project: &str) -> bool {
        taskproxy::shell_view::app_value(&self.app, "app-trusted-projects")
            .as_array()
            .is_some_and(|list| {
                list.iter().any(|p| {
                    p.as_str()
                        .is_some_and(|p| normalize(p) == normalize(project))
                })
            })
    }

    /// Runs a favorite whose script was read, with the page's values for its page scope.
    fn start(&mut self, id: &str, script: &str, page: &[(String, String)]) {
        let Some(favorite) = self.all().into_iter().find(|f| f["id"] == id) else {
            return;
        };
        let project = favorite["project"].as_str().unwrap_or_default().to_string();
        let open = taskproxy::shell_view::open_project(&self.app)
            .map(|p| p.path)
            .unwrap_or_default();
        if normalize(&project) == normalize(&open) && !self.project_trusted(&project) {
            self.trust = Some(id.to_string());
            return;
        }
        let mut page_values = Map::new();
        if favorite["scopes"]["page"] != false {
            let wanted: Vec<String> = page_params(script)
                .into_iter()
                .chain(
                    favorite["params"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| {
                            p["key"]
                                .as_str()
                                .filter(|k| !k.is_empty())
                                .or(p["name"].as_str())
                                .map(String::from)
                        }),
                )
                .collect();
            for (key, value) in page {
                // (Names ignore case: a block converted to Proxy Terminal has its names in lower case)
                if wanted.iter().any(|w| w.eq_ignore_ascii_case(key)) || script.contains(&format!("${key}")) {
                    page_values.insert(key.clone(), Value::String(value.clone()));
                }
            }
        }
        let run = run_json(&favorite, page_values);
        // The open project's favorite can run on another computer that has the project, from its own copy
        if let Some(target) = self.run_on.target().filter(|_| normalize(&project) == normalize(&open)) {
            self.run_there(run, target, false);
            return;
        }
        // The open project's, in a protected environment: asked first (another project's is asked once Rust says so)
        let run = if normalize(&project) == normalize(&open) {
            match self.confirm.check(&self.app, (run, None)) {
                Some((run, _)) => run,
                None => return,
            }
        } else {
            run
        };
        let sent = run.clone();
        self.call("run_favorite", json!({ "favorite": run }), move |result| match result {
            Err(err) if crate::protect::refused_env(&err).is_some() => Incoming::Protected(sent, None, crate::protect::refused_env(&err).unwrap_or_default()),
            result => Incoming::Ran(result),
        });
    }

    /// Runs `run` on the computer `target`, from its own copy of the project. That computer refuses one in a protected
    /// environment of its own until it's confirmed, so it's asked here, naming the environment and the computer, and
    /// sent again `confirmed` after Yes.
    fn run_there(&self, run: Value, target: crate::run_on::Match, confirmed: bool) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let ran = crate::run_on::run_favorite(&app, &target, &run, confirmed).await;
            let refused = ran.as_ref().err().and_then(|err| crate::run_on::refused_there(err, &target)).filter(|_| !confirmed);
            let item = match refused {
                Some(env) => Incoming::Protected(run, Some(target), env),
                None => Incoming::RanThere(ran),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(item);
            }
            wake();
        });
    }

    /// Trusts the project the favorite waiting for it runs in, then runs it.
    /// The favorite `id`'s name and its project's, for the question before trusting it.
    fn trust_names(&self, id: &str) -> (String, String) {
        let favorite = self.all().into_iter().find(|f| f["id"] == id).unwrap_or_default();
        let path = normalize(favorite["project"].as_str().unwrap_or_default());
        let project = taskproxy::shell_view::projects(&self.app).into_iter().find(|p| normalize(&p.path) == path).map(|p| p.name).filter(|n| !n.is_empty()).unwrap_or(path);
        (favorite["name"].as_str().unwrap_or_default().to_string(), project)
    }

    fn trust_and_run(&mut self, id: &str, page: &[(String, String)]) {
        let Some(favorite) = self.all().into_iter().find(|f| f["id"] == id) else {
            return;
        };
        let (app, inbox, wake, id) = (
            self.app.clone(),
            self.inbox.clone(),
            self.wake.clone(),
            id.to_string(),
        );
        let _ = page;
        taskproxy::app::spawn_ordered(app.turns(), async move {
            // (Added to the list by the services, not sent whole as seen here: a trust from another screen not landed
            // yet was dropped, 2026-12-09. One that failed says why, rather than running into the refusal)
            let trusted = match Args::new(json!({ "path": favorite["project"], "screen": "native-favorites" })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "trust_project", args).await,
                Err(err) => Err(err),
            };
            if let Err(err) = trusted {
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Incoming::Script { id, result: Err(format!("The project couldn't be trusted: {err}")), run: true });
                }
                wake();
                return;
            }
            // (Read again, now trusted, to run)
            let result = match Args::new(
                json!({ "project": favorite["project"], "source": favorite["source"] }),
            ) {
                Ok(args) => {
                    taskproxy::commands::from_window(
                        &app,
                        crate::host::WINDOW,
                        "favorite_script",
                        args,
                    )
                    .await
                }
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Script {
                    id,
                    result: result.map(|s| s.as_str().unwrap_or_default().to_string()),
                    run: true,
                });
            }
            wake();
        });
    }

    /// Takes what the services answered. `page` is the values the page shown has, for a run's page scope.
    pub fn receive(&mut self, page: &[(String, String)]) {
        self.page = page.to_vec();
        // Another project opened: what was said and asked about here was the one before's (2026-12-20: alerts stayed
        // with the screen, not the project they were for)
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project != self.shown_for {
            self.shown_for = project;
            (self.note, self.trust, self.removing) = (None, None, None);
            self.confirm = crate::protect::Confirm::default();
        }
        let items = self
            .inbox
            .lock()
            .map(|mut inbox| std::mem::take(&mut *inbox))
            .unwrap_or_default();
        for item in items {
            match item {
                Incoming::Script {
                    id,
                    result: Ok(script),
                    run,
                } => {
                    self.scripts
                        .insert(id.clone(), Value::String(script.clone()));
                    if run {
                        self.start(&id, &script, page);
                    }
                }
                Incoming::Script {
                    result: Err(err), ..
                } => self.note = Some((err, Variant::Warning)),
                // (One that can't be read: its script's own read says why)
                // (Nor the answer to an earlier ask, which can come after the newest's)
                Incoming::Preview(id, asked, result) => {
                    if let Some(preview) = self.previews.get_mut(&id).filter(|preview| preview.0 == *asked) {
                        preview.1 = result.ok();
                    }
                }
                Incoming::Ran(Ok(run)) => {
                    self.started = Some((
                        run["id"].as_str().unwrap_or_default().to_string(),
                        run["projectId"].as_str().unwrap_or_default().to_string(),
                    ));
                }
                Incoming::RanThere(Ok(run)) => self.started_remote = Some(run),
                Incoming::Protected(run, there, env) => self.confirm.ask((run, there), env, false),
                Incoming::Ran(Err(err)) | Incoming::RanThere(Err(err)) => {
                    self.note = Some((err, Variant::Warning))
                }
                Incoming::Candidates(result) => self.candidates = Some(result),
                Incoming::Saved(save, result) => {
                    // (The last change landed: the list is read as kept again. One that failed says why, and the list
                    // shows as kept)
                    if self.pending.as_ref().is_some_and(|(last, _)| *last == save) || result.is_err() {
                        self.pending = None;
                    }
                    if let Err(err) = result {
                        self.note = Some((err, Variant::Warning));
                    }
                }
                Incoming::Images(id, result) => {
                    if let Some(pick) = self.image_pick.as_mut().filter(|p| p.0 == id) {
                        pick.1 = Some(result.map(|found| found["images"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect()));
                    }
                }
                Incoming::Image(project, path, picture) => {
                    self.images.insert((project, path), picture);
                }
            }
        }
    }

    /// A favorite's image, read once (off the window's thread) and kept.
    fn picture(&mut self, ui: &mut Ui, project: &str, path: &str) -> Option<&Picture> {
        let key = (project.to_string(), path.to_string());
        if !self.images.contains_key(&key) {
            self.images.insert(key.clone(), None);
            let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
            let (project, path) = key.clone();
            taskproxy::app::spawn_blocking(move || {
                // (An SVG in its own colours, as the web bar's `<img>` shows it)
                let picture = taskproxy::shell_view::saved_project_image(&app, &project, &path).ok().and_then(|bytes| crate::widgets::decode_picture(&bytes)).map(Picture::Decoded);
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Incoming::Image(project, path, picture));
                }
                wake();
            });
        }
        if let Some(Some(Picture::Decoded(_))) = self.images.get(&key)
            && let Some(Some(Picture::Decoded(image))) = self.images.remove(&key)
        {
            let shown = ui.ctx().load_image(image.width, image.height, image.rgba).map(Picture::Shown);
            self.images.insert(key.clone(), shown);
        }
        self.images.get(&key).and_then(Option::as_ref)
    }

    /// A button showing a favorite's image (or its icon until it's read), `size` square.
    fn image_button(&mut self, ui: &mut Ui, project: &str, path: &str, size: f32, label: &str, tip: &str) -> fabric_ui::Response {
        let rect = ui.allocate(fabric_ui::vec2(size, size));
        let id = ui.make_id(("fav-image", project, path, label));
        let r = ui.interact(rect, id, fabric_ui::Sense::CLICK);
        let theme = ui.theme().clone();
        if r.hovered {
            ui.paint_rect(rect, theme.text.alpha(0.08), theme.radius);
        }
        let inner = rect.expand(-5.0);
        match self.picture(ui, project, path) {
            Some(Picture::Shown(texture)) => {
                let texture = *texture;
                ui.paint_image(texture, inner, fabric_ui::Color::WHITE);
            }
            _ => crate::icons::paint(ui, crate::shell::FAVORITE_ICON, inner, theme.text),
        }
        ui.access(&r, fabric_ui::Role::Button, label);
        ui.tooltip(&r, tip);
        r
    }

    /// The favorites bar, as the web one is: the pencil (true when it's clicked, to manage them), then an icon for
    /// each favorite the open project shows, its name and script's first line as its tooltip, or a hint when there
    /// are none.
    pub fn bar_ui(&mut self, ui: &mut Ui) -> bool {
        match self.confirm.ui(ui, "run this favorite") {
            Some((run, Some(target))) => self.run_there(run, target, true),
            Some((run, None)) => self.call("run_favorite", json!({ "favorite": run, "confirmed": true }), Incoming::Ran),
            None => {}
        }
        let manage = crate::icons::button(ui, "pencil", 34.0, "Manage favorite scripts").clicked();
        ui.add_space(6.0);
        self.run_on.ui(ui, "Run favorites on");
        let shown = self.shown();
        if shown.is_empty() {
            let room = ui.available_width();
            let hint = "Favorite scripts show here. Add one with the pencil.";
            // (Wider than its room it ran over the pencil and the page's title, 2026-12-15)
            let (galley, cut) = ui.layout_text_fitted(hint, ui.theme().text_size, room);
            let rect = ui.allocate(fabric_ui::vec2(room, 34.0));
            let color = ui.theme().weak_text;
            ui.paint_galley(fabric_ui::vec2(rect.center().x - galley.size.x / 2.0, rect.center().y - galley.size.y / 2.0), &galley, color);
            let id = ui.next_id();
            let r = ui.interact(rect, id, fabric_ui::Sense::HOVER);
            ui.access(&r, fabric_ui::Role::Label, hint);
            if cut {
                ui.tooltip(&r, hint);
            }
        }
        for favorite in shown {
            let name = favorite["name"].as_str().unwrap_or("Favorite").to_string();
            let id = favorite["id"].as_str().unwrap_or_default().to_string();
            // (As it would run: the page's own text may say `$DryRun = $true` where the project's value makes it false)
            let preview = self.filled(&id).map(first_line).unwrap_or_default().to_string();
            let tip = if preview.is_empty() { name.clone() } else { format!("{name}: {preview}") };
            let icon = favorite["icon"]["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(crate::shell::FAVORITE_ICON).to_string();
            let r = match favorite["icon"]["image"].as_str().filter(|i| !i.is_empty()) {
                Some(image) => {
                    let project = favorite["project"].as_str().unwrap_or_default().to_string();
                    self.image_button(ui, &project, image, 34.0, &name, &tip)
                }
                None => crate::icons::button_tip(ui, &icon, 34.0, &name, &tip),
            };
            if r.hovered() {
                self.ask_preview(&favorite);
            }
            if r.clicked() {
                self.run(&id);
            }
        }
        manage
    }

    /// The icon search and the project image chooser, as the web favorites' dialogs.
    fn pickers_ui(&mut self, ui: &mut Ui, favorite: &Value) {
        let id = favorite["id"].as_str().unwrap_or_default().to_string();
        if let Some((for_id, mut search)) = self.icon_pick.take() {
            let mut open = true;
            let mut chosen = None;
            ui.dialog(&mut open, "Choose an Icon or Emoji", |ui| {
                ui.scroll_area("fav-icon-search", 460.0, |ui| search.ui(ui));
                let use_it = crate::widgets::Action::new("Use This Icon", "primary").enabled(search.piped().is_some());
                let (cancel, used) = crate::widgets::action_row(ui, |ui| crate::widgets::button(ui, "Cancel", "secondary"), &[use_it]);
                if cancel.clicked() {
                    ui.close_dialog();
                }
                if used[0].clicked() {
                    chosen = search.piped();
                    ui.close_dialog();
                }
            });
            if let Some(name) = chosen {
                self.update(&for_id, move |f| f["icon"] = json!({ "name": name }));
            } else if open {
                self.icon_pick = Some((for_id, search));
            }
        }
        if let Some((for_id, images, mut chosen)) = self.image_pick.take() {
            let mut open = true;
            let mut used = false;
            let project = favorite["project"].as_str().unwrap_or_default().to_string();
            ui.dialog(&mut open, "Choose a Project Image", |ui| {
                match &images {
                    None => {
                        ui.weak("Reading the project's images…");
                    }
                    Some(Err(err)) => {
                        crate::widgets::alert(ui, err, "warning", false);
                    }
                    Some(Ok(list)) if list.is_empty() => {
                        ui.wrapped_label("This project has no images small enough to use as an icon.");
                    }
                    Some(Ok(list)) => {
                        ui.horizontal_wrapped(|ui| {
                            for path in list {
                                let r = self.image_button(ui, &project, path, 56.0, path, path);
                                if chosen == *path {
                                    let accent = ui.theme().accent;
                                    let radius = ui.theme().radius;
                                    ui.paint_stroke(r.rect, accent, radius, 2.0);
                                }
                                if r.clicked() {
                                    chosen = path.clone();
                                }
                            }
                        });
                    }
                }
                let use_it = crate::widgets::Action::new("Use This Image", "primary").enabled(!chosen.is_empty());
                let (cancel, use_r) = crate::widgets::action_row(ui, |ui| crate::widgets::button(ui, "Cancel", "secondary"), &[use_it]);
                if cancel.clicked() {
                    ui.close_dialog();
                }
                if use_r[0].clicked() {
                    used = true;
                    ui.close_dialog();
                }
            });
            if used {
                let image = chosen.clone();
                self.update(&for_id, move |f| f["icon"] = json!({ "image": image }));
            } else if open && for_id == id {
                self.image_pick = Some((for_id, images, chosen));
            }
        }
    }

    /// Asks for what can be added: the page shown's scripts (a project page's id), and the project's files.
    pub fn ask_candidates(&mut self, page_path: &str) {
        let page = page_path.trim_start_matches('/');
        let page = (!page.is_empty() && !page.contains('/')).then(|| page.to_string());
        self.candidates = None;
        self.call(
            "favorite_candidates",
            json!({ "page": page }),
            Incoming::Candidates,
        );
    }

    /// Adds a favorite: a script on the page (`block` of `blocks`), or a script file.
    pub fn add(&mut self, candidates: &Value, block: Option<usize>, file: Option<&str>) {
        let project = candidates["project"].as_str().unwrap_or_default();
        let id = format!(
            "fav-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        );
        let favorite = if let Some(at) = block {
            let blocks = candidates["blocks"].as_array().cloned().unwrap_or_default();
            let Some(chosen) = blocks.get(at) else { return };
            let label = chosen["label"]
                .as_str()
                .filter(|l| !l.is_empty())
                .map(String::from)
                .unwrap_or_else(|| format!("Script {}", at + 1));
            page_favorite(&id, &label, project, candidates["page"].as_str().unwrap_or_default(), at, &blocks)
        } else if let Some(path) = file {
            let name = path
                .rsplit('/')
                .next()
                .unwrap_or(path)
                .trim_end_matches(".ps1")
                .to_string();
            json!({
                "id": id, "name": name, "icon": null, "project": project, "source": { "kind": "file", "path": path }, "params": [],
                "scopes": { "page": true, "project": true, "global": true }, "projects": [project], "preview": "",
            })
        } else {
            return;
        };
        let name = favorite["name"].as_str().unwrap_or_default().to_string();
        let added = favorite.clone();
        self.change(move |list| list.push(added.clone()));
        self.chosen = Some(id.clone());
        self.candidates = None;
        self.note = Some((format!("Added {name} to your favorites."), Variant::Success));
        // A file's parameters come from its param block, once it's read
        self.read_script(&favorite);
    }

    fn load_script(&mut self, id: &str) {
        self.previews.remove(id);
        if let Some(favorite) = self.all().into_iter().find(|f| f["id"] == id) {
            self.read_script(&favorite);
        }
    }

    fn read_script(&mut self, favorite: &Value) {
        let id = favorite["id"].as_str().unwrap_or_default().to_string();
        self.call(
            "favorite_script",
            json!({ "project": favorite["project"], "source": favorite["source"] }),
            move |result| Incoming::Script {
                id,
                result: result.map(|s| s.as_str().unwrap_or_default().to_string()),
                run: false,
            },
        );
    }

    /// Moves a favorite up or down the list.
    pub fn reorder(&mut self, id: &str, up: bool) {
        let id = id.to_string();
        self.change(move |list| {
            let Some(at) = list.iter().position(|f| f["id"] == id.as_str()) else {
                return;
            };
            let to = if up { at.checked_sub(1) } else { Some(at + 1).filter(|t| *t < list.len()) };
            if let Some(to) = to {
                list.swap(at, to);
            }
        });
    }

    /// The Favorites panel: the list, adding one, and the one chosen set up.
    pub fn panel_ui(&mut self, ui: &mut Ui, page_path: &str, page: &[(String, String)]) {
        use crate::widgets::Action;
        let pressed = crate::layout::screen_header(ui, "Favorite Scripts", Some("Scripts you run often, on the bar at the bottom of the window."), &[Action::icon("Add Script", "plus", "success")]);
        if pressed[0].clicked() {
            self.ask_candidates(page_path);
        }
        if let Some((note, variant)) = self.note.clone() {
            let variant = match variant {
                Variant::Success => "success",
                Variant::Error => "danger",
                Variant::Warning => "warning",
                _ => "info",
            };
            if crate::widgets::alert(ui, &note, variant, true) {
                self.note = None;
            }
        }
        if let Some(id) = self.trust.clone() {
            // Asked in a dialog: Cancel at the left, the action at the right
            let (name, project) = self.trust_names(&id);
            let mut open = true;
            let answer = crate::layout::DialogForm::new("Trust This Project?", &[Action::new("Trust Project & Run", "primary")]).width(520.0).show(ui, &mut open, |ui| {
                ui.wrapped_label(&format!("{name}'s script comes from {project}, which isn't trusted yet, and can do anything your user account can do. Only continue if you trust {project}."));
            });
            if answer.cancelled {
                self.trust = None;
            }
            if answer.pressed == Some(0) {
                self.trust = None;
                self.trust_and_run(&id, page);
            }
        }
        self.add_ui(ui);
        let all = self.all();
        if all.is_empty() && crate::layout::empty_state(ui, "No favorites yet", "A favorite is a script from one of the project's pages or files, run from the bar at the bottom of the window with its parameters filled in.", Some(Action::icon("Add Script", "plus", "success"))) {
            self.ask_candidates(page_path);
        }
        let projects = taskproxy::shell_view::projects(&self.app);
        let project_name = |path: &str| {
            projects
                .iter()
                .find(|p| normalize(&p.path) == normalize(path))
                .map(|p| p.name.clone())
                .unwrap_or_else(|| path.to_string())
        };
        for favorite in &all {
            let id = favorite["id"].as_str().unwrap_or_default().to_string();
            let name = favorite["name"].as_str().unwrap_or_default();
            let shown_in = match favorite["projects"].as_array().filter(|l| !l.is_empty()) {
                Some(list) => format!(
                    "In {}",
                    list.iter()
                        .filter_map(|p| p.as_str())
                        .map(project_name)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                None => String::from("In every project"),
            };
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable(self.chosen.as_deref() == Some(id.as_str()), name)
                    .clicked()
                {
                    self.chosen = Some(id.clone());
                    self.load_script(&id);
                }
                ui.weak(&shown_in);
                let side = ui.theme().row_height;
                if crate::icons::button(ui, "arrow|rotate:270", side, &format!("Move {name} up")).clicked() {
                    self.reorder(&id, true);
                }
                if crate::icons::button(ui, "arrow|rotate:90", side, &format!("Move {name} down")).clicked() {
                    self.reorder(&id, false);
                }
            });
        }
        if let Some(favorite) = self
            .chosen
            .clone()
            .and_then(|id| all.iter().find(|f| f["id"] == id.as_str()).cloned())
        {
            self.editor_ui(ui, &favorite);
        }
    }

    /// Add Script's dialog: the scripts on the page shown and the project's script files, each added with a click.
    fn add_ui(&mut self, ui: &mut Ui) {
        let Some(candidates) = self.candidates.clone() else {
            return;
        };
        let mut chosen: (Option<usize>, Option<String>) = (None, None);
        let mut open = true;
        let answer = crate::layout::DialogForm::new("Add a Favorite", &[]).width(560.0).cancel("Close").show(ui, &mut open, |ui| {
            let candidates = match &candidates {
                Ok(c) => c,
                Err(err) => {
                    crate::widgets::alert(ui, err, "danger", false);
                    return;
                }
            };
            let blocks = candidates["blocks"].as_array().cloned().unwrap_or_default();
            crate::layout::section(ui, "On this page", None, |ui| {
                if candidates["page"].is_null() {
                    ui.weak("Open one of the project's pages to add its scripts.");
                } else if blocks.is_empty() {
                    ui.weak("This page has no PowerShell scripts.");
                }
                for (at, block) in blocks.iter().enumerate() {
                    let label = block["label"].as_str().filter(|l| !l.is_empty()).map(String::from).unwrap_or_else(|| format!("Script {}", at + 1));
                    if crate::widgets::icon_button(ui, "plus", &format!("Add {label}"), "secondary").clicked() {
                        chosen.0 = Some(at);
                    }
                }
            });
            let files = candidates["files"].as_array().cloned().unwrap_or_default();
            crate::layout::section(ui, "Script files", None, |ui| {
                if files.is_empty() {
                    ui.weak("This project has no .ps1 files.");
                }
                for file in files.iter().filter_map(Value::as_str) {
                    if crate::widgets::icon_button(ui, "plus", &format!("Add {file}"), "secondary").clicked() {
                        chosen.1 = Some(file.to_string());
                    }
                }
            });
        });
        if answer.cancelled {
            self.candidates = None;
        }
        if let (Ok(candidates), true) = (&candidates, chosen.0.is_some() || chosen.1.is_some()) {
            self.candidates = None;
            self.add(candidates, chosen.0, chosen.1.as_deref());
        }
    }

    /// The favorite chosen: its name, what it runs, its parameters, its scopes, where it shows, Run and Remove.
    fn editor_ui(&mut self, ui: &mut Ui, favorite: &Value) {
        let id = favorite["id"].as_str().unwrap_or_default().to_string();
        // Its name as the pane's title, Run at the right
        let title = favorite["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("Favorite").to_string();
        if crate::layout::section_header(ui, &title, &[crate::widgets::Action::icon("Run", "play", "primary")])[0].clicked() {
            self.run(&id);
        }
        let mut name = favorite["name"].as_str().unwrap_or_default().to_string();
        if crate::widgets::text_field_above(ui, "Name", &mut name, "Name", false).changed() && !name.trim().is_empty() {
            self.update(&id, move |f| f["name"] = Value::String(name.clone()));
        }
        // Its icon: a Web UI icon or emoji, or one of its project's images
        ui.horizontal_wrapped(|ui| {
            ui.label("Icon");
            let project = favorite["project"].as_str().unwrap_or_default().to_string();
            match favorite["icon"]["image"].as_str().filter(|i| !i.is_empty()) {
                Some(image) => {
                    let image = image.to_string();
                    self.image_button(ui, &project, &image, 30.0, "Icon", &image);
                }
                None => {
                    let icon = favorite["icon"]["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(crate::shell::FAVORITE_ICON).to_string();
                    crate::icons::button_tip(ui, &icon, 30.0, "Icon", &icon);
                }
            }
            if crate::widgets::button(ui, "Choose an Icon or Emoji", "secondary").clicked() {
                let mut search = crate::icon_search::IconSearch::new(self.app.clone(), self.wake.clone());
                if let Some(name) = favorite["icon"]["name"].as_str().filter(|n| !n.is_empty()) {
                    search.set(name);
                }
                self.icon_pick = Some((id.clone(), search));
            }
            if crate::widgets::button(ui, "Choose a Project Image", "secondary").clicked() {
                let chosen = favorite["icon"]["image"].as_str().unwrap_or_default().to_string();
                self.image_pick = Some((id.clone(), None, chosen));
                let asked = id.clone();
                self.call("get_project_images", json!({ "project": project }), move |r| Incoming::Images(asked, r));
            }
        });
        self.pickers_ui(ui, favorite);
        let source = &favorite["source"];
        ui.weak(&match source["kind"].as_str() {
            Some("file") => format!("Runs {}", source["path"].as_str().unwrap_or_default()),
            _ => format!(
                "Runs a script on a page: {}",
                source["label"].as_str().unwrap_or_default()
            ),
        });
        let script = self
            .scripts
            .get(&id)
            .and_then(Value::as_str)
            .unwrap_or("Loading...")
            .to_string();
        // Shown as it would run: a page's script filled with the values it gets
        self.ask_preview(favorite);
        let filled = self.filled(&id).unwrap_or(&script);
        ui.rich_label(
            &fabric_ui::widgets::RichText::new()
                .code(filled.lines().take(12).collect::<Vec<_>>().join("\n")),
        );
        // Parameters: a file's from its param block, a page script's from what it sets
        let found: Vec<(String, bool)> = if source["kind"] == "file" {
            crate::script::params(&script)
                .into_iter()
                .map(|p| (p.name, p.switch))
                .collect()
        } else {
            page_params(&script)
                .into_iter()
                .map(|n| (n, false))
                .collect()
        };
        let saved = favorite["params"].as_array().cloned().unwrap_or_default();
        let mut params = params_for(&saved, &found);
        if params.is_empty() {
            ui.weak("This script takes no parameters.");
        }
        let mut changed = params != saved && script != "Loading...";
        let keys = taskproxy::shell_view::variable_names(&self.app);
        for param in params.iter_mut() {
            let pname = param["name"].as_str().unwrap_or_default().to_string();
            ui.horizontal_wrapped(|ui| {
                ui.label(&format!("${pname}"));
                let mut from = usize::from(!param["fromData"].as_bool().unwrap_or(false));
                if ui.segmented(&mut from, &["From data", "Fixed"]).changed() {
                    param["fromData"] = Value::Bool(from == 0);
                    changed = true;
                }
                if from == 0 {
                    // The variable it's read from: chosen from the project's and global ones, another typed
                    let mut key = param["key"].as_str().unwrap_or_default().to_string();
                    let picked = crate::pickers::choose(ui, &format!("Variable for {pname}"), &format!("{pname} (its own name)"), &keys, &mut key);
                    if picked
                        || ui
                            .text_edit(&mut key, &format!("{pname} (or another key)"))
                            .changed()
                    {
                        param["key"] = Value::String(key);
                        changed = true;
                    }
                } else if param["switch"].as_bool().unwrap_or(false) {
                    let mut on = param["value"].as_bool().unwrap_or(false);
                    if ui.checkbox(&mut on, &format!("Value of {pname}")).changed() {
                        param["value"] = Value::Bool(on);
                        changed = true;
                    }
                } else {
                    let mut value = param["value"].as_str().unwrap_or_default().to_string();
                    if ui
                        .text_edit(&mut value, &format!("Value of {pname}"))
                        .changed()
                    {
                        param["value"] = Value::String(value);
                        changed = true;
                    }
                }
            });
        }
        if changed {
            self.update(&id, move |f| f["params"] = json!(params));
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Data may come from");
            for scope in ["page", "project", "global"] {
                let mut on = favorite["scopes"][scope] != false;
                let label = format!("{}{}", scope[..1].to_uppercase(), &scope[1..]);
                if ui.checkbox(&mut on, &label).changed() {
                    self.update(&id, move |f| {
                        if !f["scopes"].is_object() {
                            f["scopes"] = json!({ "page": true, "project": true, "global": true });
                        }
                        f["scopes"][scope] = Value::Bool(on);
                    });
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            let every = favorite["projects"].as_array().is_none_or(Vec::is_empty);
            let mut at = usize::from(!every);
            if ui
                .segmented(&mut at, &["Every project", "Only these projects"])
                .changed()
            {
                let only = if at == 0 {
                    json!([])
                } else {
                    json!([favorite["project"]])
                };
                self.update(&id, move |f| f["projects"] = only.clone());
            }
        });
        if favorite["projects"]
            .as_array()
            .is_some_and(|l| !l.is_empty())
        {
            let listed: Vec<String> = favorite["projects"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p.as_str().map(normalize))
                .collect();
            ui.horizontal_wrapped(|ui| {
                for project in taskproxy::shell_view::projects(&self.app) {
                    let mut on = listed.contains(&normalize(&project.path));
                    // (The last one can't be left out)
                    let last = on && listed.len() == 1;
                    if ui
                        .add_enabled(!last, |ui| ui.checkbox(&mut on, &project.name))
                        .changed()
                    {
                        let path = project.path.clone();
                        self.update(&id, move |f| {
                            let list = f["projects"].as_array_mut();
                            if let Some(list) = list {
                                if on {
                                    list.push(Value::String(path.clone()));
                                } else {
                                    list.retain(|p| {
                                        p.as_str().is_none_or(|p| normalize(p) != normalize(&path))
                                    });
                                }
                            }
                        });
                    }
                }
            });
        }
        // Remove Favorite, last and small, asked first in a dialog
        ui.add_space(crate::layout::SECTION_GAP);
        if crate::widgets::small(ui, |ui| crate::widgets::icon_button(ui, "trash", "Remove Favorite", "danger")).clicked() {
            self.removing = Some(id.clone());
        }
        if self.removing.as_deref() == Some(id.as_str()) {
            let mut open = true;
            let answer = crate::layout::DialogForm::new("Remove Favorite?", &[crate::widgets::Action::new("Remove", "danger")]).width(480.0).show(ui, &mut open, |ui| {
                ui.wrapped_label(&format!("Remove {} from your favorites? The script itself stays as it is.", favorite["name"].as_str().unwrap_or_default()));
            });
            if answer.cancelled {
                self.removing = None;
            }
            if answer.pressed == Some(0) {
                self.removing = None;
                let gone = id.clone();
                self.change(move |list| list.retain(|f| f["id"] != gone.as_str()));
                self.chosen = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use std::time::{Duration, Instant};

    /// A ` ```proxsh ` block's parameters are the names it sets with `let` or `global`, as a PowerShell block's are its
    /// `$name =`: not those it only reads, changes with `+=` or compares, nor the app's own.
    #[test]
    fn a_proxy_blocks_parameters_are_what_it_sets_with_let() {
        let script = "let target = 'debug'\nglobal  who = ''\nlet count += 1\nlet appName = 'x'\nif $target == 'x' { echo $other }\noutlet = 1\nlet target = 'again'";
        assert_eq!(page_params(script), ["target", "who"]);
    }

    /// Two changes made before the first is saved both show at once and are both kept: each sent the whole list as
    /// the frame saw it, so the second put back what the first changed (a name typed in lost its letters).
    #[tokio::test(flavor = "multi_thread")]
    async fn changes_made_before_the_last_is_saved_show_and_are_all_kept() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let list = json!([{ "id": "a", "name": "Build", "params": [] }, { "id": "b", "name": "Test", "params": [] }]);
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", Args::new(json!({ "patch": { "set": { KEY: list } }, "screen": "test" })).unwrap()).await.unwrap();
        let mut f = Favorites::new(app.clone(), Arc::new(|| {}));
        // (The saves wait behind this until it's let go)
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        f.update("a", |fav| fav["name"] = json!("Build all"));
        f.update("a", |fav| fav["params"] = json!([{ "name": "Fast" }]));
        f.reorder("b", true);
        let names = |list: &[Value]| list.iter().map(|fav| fav["name"].as_str().unwrap_or_default().to_string()).collect::<Vec<_>>();
        assert_eq!(names(&f.all()), ["Test", "Build all"], "shown as changed before they're saved");
        release.send(()).unwrap();
        let started = Instant::now();
        while f.pending.is_some() {
            assert!(started.elapsed() < Duration::from_secs(60), "the saves never landed");
            f.receive(&[]);
            tokio::task::yield_now().await;
        }
        let kept = kept_list(&app);
        assert_eq!(names(&kept), ["Test", "Build all"], "the rename kept");
        assert_eq!(kept[1]["params"], json!([{ "name": "Fast" }]), "the parameters kept with it");
    }

    #[test]
    fn favorites_show_by_project_and_page_scripts_parameters_are_what_they_set() {
        assert!(is_shown(&json!({ "projects": [] }), "/a"));
        assert!(is_shown(&json!({ "projects": ["C:\\Code\\A"] }), "C:/Code/A"));
        // (Case counts only where paths ignore it: on Linux `/w/Shop` is another project)
        assert_eq!(is_shown(&json!({ "projects": ["C:\\Code\\A"] }), "c:/code/a"), taskproxy::common::PATHS_IGNORE_CASE);
        assert_eq!(is_shown(&json!({ "projects": ["/w/Shop"] }), "/w/shop"), taskproxy::common::PATHS_IGNORE_CASE);
        assert!(!is_shown(&json!({ "projects": ["/b"] }), "/a"));
        assert_eq!(
            page_params(
                "$name = 'x'\nif ($a -eq $b) {}\n$appKey = 1\n$true = 2\n$count=3\n$name = 4\n$x == 1"
            ),
            vec!["name", "count"]
        );
        let saved = vec![json!({ "name": "Name", "fromData": false, "value": "Pat" })];
        let params = params_for(&saved, &[("Name".into(), false), ("Loud".into(), true)]);
        assert_eq!(params[0]["value"], "Pat");
        assert_eq!(
            params[1],
            json!({ "name": "Loud", "fromData": false, "value": false, "key": "", "switch": true })
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_script_file_is_added_set_up_and_run_once_its_project_is_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("hello.ps1"),
            "param([string]$Name)\nSet-Content -Path ran.txt -Value \"Hi $Name\"\n",
        )
        .unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(
            Ok(dir.path().join("data")),
            crate::host::TestHost::default(),
        );
        // (PowerShell played: the script file, run in its project's folder with its values)
        let runs = crate::testing::play_pwsh(&app, |_, _| 0);
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(
            &app,
            "taskproxy",
            "get_project_data",
            Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap(),
        )
        .await
        .unwrap();
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &path);
        let mut f = Favorites::new(app.clone(), Arc::new(|| {}));
        // (A minute, as every test waits: 2000 tries of 5ms gave a slow computer ten seconds)
        let wait = |f: &mut Favorites, done: &dyn Fn(&Favorites) -> bool| {
            let started = Instant::now();
            while !done(f) && started.elapsed() < Duration::from_secs(60) {
                f.receive(&[]);
                std::thread::yield_now();
            }
            assert!(
                done(f),
                "the services answered: {:?} {:?} {:?}",
                f.candidates,
                f.note,
                f.trust
            );
        };
        f.ask_candidates("/files");
        wait(&mut f, &|f| f.candidates.is_some());
        let candidates = f.candidates.clone().unwrap().unwrap();
        assert_eq!(candidates["files"], json!(["hello.ps1"]));
        f.add(&candidates, None, Some("hello.ps1"));
        wait(&mut f, &|f| f.shown().len() == 1 && f.scripts.len() == 1);
        let id = f.shown()[0]["id"].as_str().unwrap().to_string();
        f.update(&id, |fav| {
            fav["params"] = json!([{ "name": "Name", "fromData": false, "value": "Pat" }])
        });
        wait(&mut f, &|f| f.shown()[0]["params"][0]["value"] == "Pat");
        // Not trusted yet: asked first
        f.run(&id);
        wait(&mut f, &|f| f.trust.is_some());
        f.trust_and_run(&id, &[]);
        f.trust = None;
        wait(&mut f, &|f| f.started.is_some());
        let started = tokio::time::Instant::now();
        while runs.lock().unwrap().is_empty() {
            assert!(started.elapsed() < Duration::from_secs(60), "the script never ran");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let ran = runs.lock().unwrap().first().cloned().expect("the script ran");
        assert!(ran.script.contains("Set-Content -Path ran.txt"), "{ran:?}");
        assert_eq!((ran.param("Name"), ran.cwd.as_path()), (Some("Pat"), root.as_path()));
    }

    /// A favorite run on another computer whose environment there is protected is asked about here, naming the
    /// environment and the computer, and sent there again confirmed after Yes (2026-12-10: that computer refused it,
    /// and it could never be confirmed from here).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_favorite_refused_in_a_protected_environment_on_another_computer_asks_here_then_runs_there() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        let command = |name: &'static str, args: Value| taskproxy::commands::from_window(&app, crate::host::WINDOW, name, Args::new(args).unwrap());
        command("get_project_data", json!({ "project": { "name": "Repo", "path": path } })).await.unwrap();
        command("trust_project", json!({ "path": path, "screen": "test" })).await.unwrap();
        let list = json!([{ "id": "f1", "name": "Deploy", "project": path, "source": { "kind": "file", "path": "deploy.ps1" }, "params": [] }]);
        command("patch_app_data", json!({ "patch": { "set": { KEY: list } }, "screen": "test" })).await.unwrap();
        let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
        let kept = sent.clone();
        taskproxy::shell_view::testing::play_peer(&app, "d1", "Studio", "work", move |cmd, args| {
            if cmd != "run_favorite" {
                return Ok(Value::Null);
            }
            kept.lock().unwrap().push(args.clone());
            if args["confirmed"] == true { Ok(json!({ "id": "f1", "projectId": "p-there" })) } else { Err(format!("{}staging. Running here asks first.", taskproxy::shell_view::PROTECTED)) }
        })
        .unwrap();
        command("peer_connect", json!({ "desktopId": "d1" })).await.unwrap();
        let f = std::rc::Rc::new(std::cell::RefCell::new(Favorites::new(app.clone(), Arc::new(|| {}))));
        f.borrow_mut().run_on.set_matches(vec![crate::run_on::Match { peer: "d1".into(), name: "Studio".into(), project_name: "Repo".into(), project_path: "/work/repo".into(), open: true }]);
        f.borrow_mut().run_on.chosen = 1;
        let drawn = f.clone();
        let mut h = Harness::new(move |ui| {
            let mut f = drawn.borrow_mut();
            f.receive(&[]);
            f.bar_ui(ui);
        });
        h.set_size(vec2(1200.0, 800.0));
        f.borrow_mut().start("f1", "Write-Host deploy", &[]);
        crate::ui::settle(&mut h);
        h.get(Role::AlertDialog, "Use staging on Studio?");
        assert!(f.borrow().started_remote.is_none(), "nothing ran there yet");
        h.click(Role::Button, "Yes, in staging on Studio");
        crate::ui::settle(&mut h);
        assert_eq!(f.borrow().started_remote.as_ref().map(|r| r.name.as_str()), Some("Studio"));
        let confirmed: Vec<Value> = sent.lock().unwrap().iter().map(|a| a["confirmed"].clone()).collect();
        assert_eq!(confirmed, [json!(false), json!(true)], "refused, then sent confirmed");
    }

    /// With no favorites, the bar's hint is cut short where its room is too narrow for it, its whole text as its
    /// tooltip, and is whole, with no tooltip, where it fits. (2026-12-15: it ran over the pencil and the page's title.)
    #[test]
    fn the_bars_hint_is_cut_short_where_it_does_not_fit() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        for (width, cut) in [(200.0, true), (1200.0, false)] {
            let mut favorites = Favorites::new(app.clone(), Arc::new(|| {}));
            let mut h = Harness::new(move |ui| {
                ui.horizontal(|ui| favorites.bar_ui(ui));
            });
            h.set_size(vec2(width, 200.0));
            h.steps(2);
            let hint = "Favorite scripts show here. Add one with the pencil.";
            // (A tooltip is its widget's description)
            assert_eq!(h.get(Role::Label, hint).description.as_deref(), cut.then_some(hint), "{width} wide");
        }
    }

    /// Add Script lists the page's scripts and the project's files in a dialog, one added with a click; removing the
    /// favorite chosen asks first in a dialog, Cancel keeping it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_favorite_is_added_from_a_dialog_and_removed_only_once_asked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("hello.ps1"), "Write-Host hi\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &path);
        let f = std::rc::Rc::new(std::cell::RefCell::new(Favorites::new(app.clone(), Arc::new(|| {}))));
        let drawn = f.clone();
        let mut h = Harness::new(move |ui| {
            drawn.borrow_mut().receive(&[]);
            drawn.borrow_mut().panel_ui(ui, "/files", &[]);
        });
        h.set_size(vec2(1000.0, 1200.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        h.get_label("No favorites yet");
        h.click(Role::Button, "Add Script").step();
        until(&mut h, "the dialog", &|h| h.query(Role::Button, "Add hello.ps1").is_some());
        h.steps(2);
        h.get(Role::Dialog, "Add a Favorite");
        h.click(Role::Button, "Add hello.ps1").step();
        until(&mut h, "added", &|_| f.borrow().all().len() == 1);
        until(&mut h, "closed", &|h| h.query(Role::Dialog, "Add a Favorite").is_none());
        let id = f.borrow().all()[0]["id"].as_str().unwrap().to_string();
        f.borrow_mut().chosen = Some(id);
        h.steps(2);
        h.click(Role::Button, "Remove Favorite").steps(2);
        h.get(Role::Dialog, "Remove Favorite?");
        h.click(Role::Button, "Cancel").steps(2);
        assert_eq!(f.borrow().all().len(), 1, "kept");
        h.click(Role::Button, "Remove Favorite").steps(2);
        h.click(Role::Button, "Remove").step();
        until(&mut h, "removed", &|_| f.borrow().all().is_empty());
    }

    /// A parameter read from data takes its variable from a list of the project's and global ones, not typed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_parameters_variable_is_chosen_from_the_projects() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("hello.ps1"), "param([string]$Name)\nWrite-Host $Name\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &path);
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", Args::new(json!({ "id": id, "patch": { "set": { "GREETED": "Pat" } }, "screen": "test" })).unwrap()).await.unwrap();
        let f = std::rc::Rc::new(std::cell::RefCell::new(Favorites::new(app.clone(), Arc::new(|| {}))));
        f.borrow_mut().ask_candidates("/files");
        let started = Instant::now();
        while f.borrow().candidates.is_none() {
            assert!(started.elapsed() < Duration::from_secs(60));
            f.borrow_mut().receive(&[]);
            std::thread::sleep(Duration::from_millis(5));
        }
        let candidates = f.borrow().candidates.clone().unwrap().unwrap();
        f.borrow_mut().add(&candidates, None, Some("hello.ps1"));
        let drawn = f.clone();
        let mut h = Harness::new(move |ui| {
            drawn.borrow_mut().receive(&[]);
            let shown = drawn.borrow().shown();
            if let Some(fav) = shown.first() {
                drawn.borrow_mut().editor_ui(ui, fav);
            }
        });
        h.set_size(vec2(1000.0, 1200.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "its parameter", &|h| h.query(Role::ComboBox, "Variable for Name").is_some());
        h.click(Role::ComboBox, "Variable for Name").steps(2);
        h.click(Role::ListBoxOption, "GREETED").step();
        until(&mut h, "kept", &|_| f.borrow().shown().first().is_some_and(|fav| fav["params"][0]["key"] == "GREETED"));
    }
}
