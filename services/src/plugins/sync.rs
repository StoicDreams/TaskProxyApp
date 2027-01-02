//! Plugins that keep the open project in step with a service (the spec's `sync` contribution), as Task Story's does with
//! its problems, solutions and tasks: when each is asked to sync, and how its last sync went, which the Tasks page shows.
//!
//! A plugin syncs when its project opens, a few seconds after the project's items change (but for changes of its own), every
//! two minutes while the project stays open, and when asked. Never twice at once: one asked for meanwhile runs after it.

use super::commands::{enabled_contributing, open_project_id, run_sync};
use super::manifest::PluginManifest;
use crate::prelude::*;
use serde_json::json;
use std::time::Instant;

/// What the window follows to read how syncing goes again: `{project, plugin, running}`.
pub const CHANGED: &str = "plugin-sync-changed";
const EVERY: Duration = Duration::from_secs(120);
/// How long after an item changes: a few edits in a row sync once.
const SETTLES: Duration = Duration::from_secs(4);
const LOOK: Duration = Duration::from_secs(1);
/// The longest text shown of a sync's result.
const MOST_TEXT: usize = 300;

/// How a sync went: `synced`, `paused` (it will be tried again), `attention` (something needs the user) or `setup` (the
/// user hasn't said yet what to sync with).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct SyncResult {
    pub state: String,
    pub text: String,
    /// A page of the plugin's to open about it.
    pub page: Option<String>,
    pub params: serde_json::Map<String, Value>,
    /// There's more to do than one call takes: it's called again at once.
    #[serde(skip_serializing)]
    pub more: bool,
}

#[derive(Default)]
struct Syncing {
    running: bool,
    /// Asked for while it ran, and whether by the user.
    again: Option<bool>,
    last: Option<(SyncResult, i64)>,
}

/// Each plugin's syncing in each project opened since the app started.
#[derive(Default)]
pub(crate) struct SyncState(Mutex<HashMap<(String, String), Syncing>>);

impl SyncState {
    fn with<T>(&self, project: &str, plugin: &str, work: impl FnOnce(&mut Syncing) -> T) -> T {
        let mut all = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        work(all.entry((project.to_string(), plugin.to_string())).or_default())
    }

    /// Whether to start now; if it's running already, it runs again after.
    fn start(&self, project: &str, plugin: &str, asked: bool) -> bool {
        self.with(project, plugin, |sync| {
            sync.again = sync.running.then(|| asked || sync.again == Some(true));
            !std::mem::replace(&mut sync.running, true)
        })
    }

    /// Keeps how it went. Whether it goes on, having more to do or being asked for again meanwhile, and then whether the
    /// user asked.
    fn end(&self, project: &str, plugin: &str, result: SyncResult) -> Option<bool> {
        self.with(project, plugin, |sync| {
            let again = sync.again.take().or(result.more.then_some(false));
            sync.running = again.is_some();
            sync.last = Some((result, chrono::Utc::now().timestamp_millis()));
            again
        })
    }
}

/// What a plugin answered, as it can be shown: a state it doesn't know is one that needs the user, and a page must be one
/// of the plugin's.
fn read_result(manifest: &PluginManifest, answer: Result<Value, String>) -> SyncResult {
    let mut result = match answer.and_then(|value| serde_json::from_value::<SyncResult>(value).map_err(|err| format!("{} answered with something unexpected: {err}", manifest.name))) {
        Ok(result) => result,
        Err(err) => SyncResult { state: String::from("paused"), text: err, ..Default::default() },
    };
    if !["synced", "paused", "attention", "setup"].contains(&result.state.as_str()) {
        result.state = String::from("attention");
    }
    if result.text.chars().count() > MOST_TEXT {
        result.text = result.text.chars().take(MOST_TEXT - 1).collect::<String>() + "…";
    }
    result.page = result.page.filter(|page| manifest.pages.iter().any(|known| known.id == *page));
    result
}

/// Syncs the open project with one plugin, or has it sync again after the sync under way. `asked`: by the user, so it
/// tries again what was refused before.
async fn sync(app: &AppCtx, project: &str, manifest: &PluginManifest, mut asked: bool) {
    let state = app.state::<SyncState>();
    if !state.start(project, &manifest.id, asked) {
        return;
    }
    let told = |running: bool| json!({ "project": project, "plugin": manifest.id, "running": running });
    loop {
        crate::events::send(app, CHANGED, told(true));
        let answer = run_sync(app, &manifest.id, asked).await;
        let again = state.end(project, &manifest.id, read_result(manifest, answer));
        // (Another project open now: this one syncs when it's opened again)
        let Some(again) = again.filter(|_| open_project_id(app).as_deref() == Some(project)) else {
            state.with(project, &manifest.id, |sync| sync.running = false);
            break;
        };
        asked = again;
    }
    crate::events::send(app, CHANGED, told(false));
}

/// Syncs the open project with every plugin set up for it that syncs.
async fn sync_all(app: &AppCtx) {
    let Some(project) = open_project_id(app) else { return };
    for manifest in enabled_contributing(app, "sync").await {
        if open_project_id(app).as_deref() != Some(&project) {
            return;
        }
        sync(app, &project, &manifest, false).await;
    }
}

/// The plugins that sync the open project, each with how it's going: `[{id, name, icon, running, state, text, page, params,
/// at}]` (no state until it first syncs; `at` in milliseconds since 1970).
pub(crate) async fn plugin_syncs(app: AppCtx) -> Result<Value, String> {
    let Some(project) = open_project_id(&app) else { return Ok(json!([])) };
    let mut list = Vec::new();
    for manifest in enabled_contributing(&app, "sync").await {
        let (running, last) = app.state::<SyncState>().with(&project, &manifest.id, |sync| (sync.running, sync.last.clone()));
        let (result, at) = last.map_or((SyncResult::default(), None), |(result, at)| (result, Some(at)));
        list.push(json!({
            "id": manifest.id, "name": manifest.name, "icon": manifest.icon, "running": running, "at": at,
            "state": result.state, "text": result.text, "page": result.page, "params": result.params,
        }));
    }
    Ok(json!(list))
}

/// Syncs the open project with a plugin now.
pub(crate) async fn plugin_sync_now(app: AppCtx, id: String) -> Result<(), String> {
    let project = open_project_id(&app).ok_or_else(|| String::from("Open a project to sync it."))?;
    let manifest = enabled_contributing(&app, "sync").await.into_iter().find(|manifest| manifest.id == id).ok_or_else(|| format!("{id} isn't set up to sync this project."))?;
    sync(&app, &project, &manifest, true).await;
    Ok(())
}

/// Syncs after a plugin's own action asks to (its result's `sync`), without the action waiting for it.
pub(super) fn after_action(app: &AppCtx, id: &str, result: &Value) {
    if result["sync"] == true {
        let (app, id) = (app.clone(), id.to_string());
        crate::app::spawn(async move {
            if let Err(err) = plugin_sync_now(app, id).await {
                eprintln!("A plugin's action couldn't sync the project: {err}");
            }
        });
    }
}

/// Whether an event is one to sync after: the project's items changed, by anyone but a plugin, or a plugin did (set up
/// for the project, say).
fn asks_to_sync(event: &str, payload: &Value) -> bool {
    (event == crate::services::tasks::CHANGED && payload["scope"] == "project" && payload["by"].is_null()) || event == "plugins-changed"
}

/// When the next sync is due.
struct Due {
    project: Option<String>,
    next: Instant,
}

impl Due {
    /// Whether to sync now: the project just opened, its items settled after a change (`changed`, when the last was),
    /// or it's been two minutes.
    fn now(&mut self, project: Option<String>, changed: &mut Option<Instant>, now: Instant) -> bool {
        if self.project != project {
            self.project = project;
            self.next = now;
        }
        if changed.is_some_and(|at| now.saturating_duration_since(at) >= SETTLES) {
            *changed = None;
            self.next = now;
        }
        if self.project.is_none() || now < self.next {
            return false;
        }
        self.next = now + EVERY;
        true
    }
}

/// Syncs the open project when it's due, for as long as the app runs.
pub(crate) fn watch(app: &AppCtx) {
    let changed: Arc<Mutex<Option<Instant>>> = Arc::default();
    let hears = changed.clone();
    crate::events::listen(app, move |event, payload| {
        if asks_to_sync(event, payload)
            && let Ok(mut changed) = hears.lock()
        {
            *changed = Some(Instant::now());
        }
    });
    let app = app.clone();
    crate::app::spawn(async move {
        let mut due = Due { project: None, next: Instant::now() };
        loop {
            sleep(LOOK).await;
            let project = open_project_id(&app);
            let sync = changed.lock().is_ok_and(|mut changed| due.now(project, &mut changed, Instant::now()));
            if sync {
                sync_all(&app).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> PluginManifest {
        PluginManifest::parse(super::super::runtime::tests::TEST_MANIFEST).unwrap()
    }

    /// One asked for while it runs waits for it, and then runs once however often it was asked.
    #[test]
    fn a_plugin_never_syncs_twice_at_once() {
        let state = SyncState::default();
        assert!(state.start("p", "story", false));
        assert!(!state.start("p", "story", true) && !state.start("p", "story", false));
        assert!(state.start("other", "story", false), "another project's is its own");
        assert_eq!(state.end("p", "story", SyncResult::default()), Some(true), "asked for meanwhile, once by the user");
        assert_eq!(state.end("p", "story", SyncResult { more: true, ..Default::default() }), Some(false), "more to do");
        assert_eq!(state.end("p", "story", SyncResult::default()), None);
        assert!(state.start("p", "story", false));
    }

    #[test]
    fn a_sync_is_due_when_a_project_opens_its_items_settle_and_every_two_minutes() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut due = Due { project: None, next: start };
        let mut changed = None;
        let game = || Some(String::from("game"));
        assert!(!due.now(None, &mut changed, at(0)), "no project open");
        assert!(due.now(game(), &mut changed, at(1)));
        assert!(!due.now(game(), &mut changed, at(2)));
        changed = Some(at(3));
        assert!(!due.now(game(), &mut changed, at(5)), "more edits may come");
        assert!(due.now(game(), &mut changed, at(7)) && changed.is_none());
        assert!(!due.now(game(), &mut changed, at(126)));
        assert!(due.now(game(), &mut changed, at(127)));
        assert!(due.now(Some(String::from("site")), &mut changed, at(128)));
    }

    /// A plugin's own changes don't ask it to sync again, or it would never stop.
    #[test]
    fn only_changes_the_plugin_didnt_make_ask_it_to_sync() {
        let items = crate::services::tasks::CHANGED;
        assert!(asks_to_sync(items, &json!({ "scope": "project", "changed": ["a"] })));
        assert!(!asks_to_sync(items, &json!({ "scope": "project", "changed": ["a"], "by": "story" })));
        assert!(!asks_to_sync(items, &json!({ "scope": "computer", "changed": ["a"] })));
        assert!(asks_to_sync("plugins-changed", &json!({ "id": "story" })));
    }

    #[test]
    fn a_result_is_shown_only_as_it_can_be() {
        let good = read_result(&manifest(), Ok(json!({ "state": "synced", "text": "42 items", "page": "home" })));
        assert_eq!((good.state.as_str(), good.page.as_deref()), ("synced", Some("home")));
        let odd = read_result(&manifest(), Ok(json!({ "state": "great", "text": "é".repeat(900), "page": "nowhere" })));
        assert_eq!((odd.state.as_str(), odd.text.chars().count(), odd.page), ("attention", MOST_TEXT, None));
        let failed = read_result(&manifest(), Err(String::from("Could not reach it.")));
        assert_eq!((failed.state.as_str(), failed.text.as_str()), ("paused", "Could not reach it."));
    }
}
