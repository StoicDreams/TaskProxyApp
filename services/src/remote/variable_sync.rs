//! Variables synced between your computers (the Tasks page's "Variables and secrets synced between your
//! computers"): which variables are synced here, the computers approved for sync, the entries kept to pass on, and
//! the exchanges with the other computers. How two copies merge is `sync.rs`.
//!
//! - **Opting in:** each global and project variable has a Sync switch, off by default, and a scope can be switched
//!   on whole with single variables left out (`ScopeSync`, per scope here: `global`, or the open project's id).
//! - **Which computers:** only those approved for sync here, by their Remote Connections key (`Computer`). Approving
//!   one for sync is apart from what it may do as a connected computer (its level): sync is the one thing a computer
//!   may ask for at any level, and only when it is on this list (`commands::Access::Sync`, checked in
//!   `dispatch::dispatch`). Browsers never can. A computer removed here is removed on the others when they next
//!   meet (`sync::Removal`), so it gets no more changes from any of them; it keeps what it has.
//! - **Projects:** a project is synced by its git remote (`peers::remote_key` of its root repository's `origin`), not
//!   its folder. One with no remote gets an id of its own when first synced, and a project can be linked by hand to
//!   one another computer syncs (`links`).
//! - **Changes:** a computer connected to another (`peers.rs`) sends it every entry it keeps (`sync_exchange`), and
//!   gets back the ones it lacks, so both end with the same. Afterwards each passes what changed on to the other
//!   computers it is connected to: by an exchange with each one it connected to, and by `sync-available` to each
//!   connected to it, which then asks for an exchange itself. A computer that was off catches up from any computer
//!   that has the changes, since each keeps every entry it was sent.
//! - **Values** go only between computers, over the connection Remote Connections made. They are kept here encrypted
//!   in `variable-sync.enc`, never logged, and never sent to a browser (a remote screen reads them redacted, as it
//!   reads every value).

use super::sync::{self, Computer, Entry, Key, LocalValue, Me, Mode, Removal, ScopeSync, Version, GLOBAL};
use crate::prelude::*;
use crate::services::secrets::{TOKEN_KEYS, is_app_key};
use crate::services::shared_data::DataPatch;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

const FILE: &str = "variable-sync.enc";
/// What the window follows to show the sync state again.
pub(crate) const CHANGED: &str = "sync-changed";
/// Sent to a computer approved for sync that is connected to this one, when there's something new to exchange.
pub(crate) const AVAILABLE: &str = "sync-available";
/// What a project with no git remote is synced as, before its id.
const OWN_PROJECT: &str = "project:";
/// The scope of the app's own settings that sync when switched on, each kept as its JSON text.
pub(crate) const APP_SETTINGS: &str = "app";
/// The app's settings that may sync: only these are ever read or applied, whatever another computer sends.
pub(crate) const SYNCABLE_SETTINGS: [&str; 1] = ["app-keymap"];
/// The scope of the computer's task items (`services::tasks`, in no project), each kept as its file's text by file
/// name, when switched on whole.
pub(crate) const TASKS: &str = "tasks";

/// A map keyed by `Key`, kept as a list of pairs (a JSON object's keys must be text).
mod pairs {
    use super::*;

    pub fn serialize<S: Serializer, V: Serialize>(map: &BTreeMap<Key, V>, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(map.iter())
    }

    pub fn deserialize<'de, D: Deserializer<'de>, V: Deserialize<'de>>(deserializer: D) -> Result<BTreeMap<Key, V>, D::Error> {
        let list: Vec<(Key, V)> = Vec::deserialize(deserializer)?;
        Ok(list.into_iter().collect())
    }
}

/// Each synced value's value when it was last applied or changed here, by key.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Applied(#[serde(with = "pairs")] pub BTreeMap<Key, Option<String>>);

/// What is kept on this computer for sync.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SyncStore {
    /// This computer's id in clocks, made the first time.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub computers: Vec<Computer>,
    #[serde(default)]
    pub removed: Vec<Removal>,
    #[serde(default, with = "pairs")]
    pub entries: BTreeMap<Key, Entry>,
    /// By the scope here: `global`, or a project's id on this computer.
    #[serde(default)]
    pub applied: BTreeMap<String, Applied>,
    #[serde(default)]
    pub settings: BTreeMap<String, ScopeSync>,
    /// Projects linked by hand, or given an id of their own: their sync id, by their id here.
    #[serde(default)]
    pub links: BTreeMap<String, String>,
    /// The names projects are synced under, by sync id, to offer one to link to.
    #[serde(default)]
    pub projects: BTreeMap<String, String>,
    /// Whether it was read (or found new). Until then nothing is synced or saved, so a blank store never replaces
    /// the saved one.
    #[serde(skip)]
    pub loaded: bool,
}

impl SyncStore {
    fn in_use(&self) -> bool {
        self.settings.values().any(|scope| !scope.is_empty())
    }

    fn approved(&self, key: &str) -> bool {
        self.computers.iter().any(|computer| computer.key == key)
    }

    fn own_id(&mut self) -> String {
        if self.id.is_empty() {
            self.id = Uuid::new_v4().to_string();
        }
        self.id.clone()
    }
}

/// Sync's state: the store, and a lock held while values are compared and applied, so two of those never interleave.
#[derive(Default)]
pub(crate) struct VariableSync {
    pub store: Mutex<SyncStore>,
    working: tokio::sync::Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, String> {
    mutex.lock().map_err(|err| err.to_string())
}

fn state(app: &AppCtx) -> &VariableSync {
    app.state::<VariableSync>()
}

fn now() -> u64 {
    super::now_ms()
}

/// What is sent both ways in an exchange: everything the sender keeps, then what the other lacks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Exchange {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub entries: Vec<Entry>,
    #[serde(default)]
    pub removed: Vec<Removal>,
    #[serde(default)]
    pub projects: BTreeMap<String, String>,
}

// ----- Reading and applying this computer's values -----

/// A definition's type (`key|type|default`), when `definitions` define `name`.
fn kind_of(definitions: &[String], name: &str) -> Option<String> {
    definitions.iter().find_map(|definition| {
        let mut parts = definition.split('|');
        (parts.next()?.trim() == name).then(|| parts.next().unwrap_or("text").trim().to_string())
    })
}

fn names_defined(definitions: &[String]) -> Vec<&str> {
    definitions
        .iter()
        .map(|definition| definition.split('|').next().unwrap_or_default().trim())
        .filter(|name| !name.is_empty())
        .collect()
}

/// A value as text, an empty one counting as none.
fn text(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).filter(|value| !value.is_empty()).map(String::from)
}

/// The global variables synced here, with their values.
pub(crate) fn global_locals(data: &TaskProxyData, scope: &ScopeSync, kept: &BTreeMap<Key, Entry>) -> Vec<LocalValue> {
    let defined = names_defined(&data.variables);
    let kept_names: Vec<&str> = kept.keys().filter(|key| key.scope == GLOBAL).map(|key| key.name.as_str()).collect();
    scope
        .names(defined, kept_names)
        .into_iter()
        // (The app's own keys are never variables, and a value that isn't text isn't a variable's)
        .filter(|name| !is_app_key(name) && data.data.get(name).is_none_or(Value::is_string))
        .map(|name| {
            let kind = kind_of(&data.variables, &name);
            LocalValue {
                key: Key::new(GLOBAL, "", &name),
                value: text(data.data.get(&name)),
                defined: kind.is_some(),
                kind: kind.unwrap_or_else(|| String::from("secret")),
            }
        })
        .collect()
}

/// The app's settings synced here (`SYNCABLE_SETTINGS` switched on), as JSON text.
pub(crate) fn settings_locals(data: &TaskProxyData, scope: &ScopeSync) -> Vec<LocalValue> {
    SYNCABLE_SETTINGS
        .iter()
        .filter(|name| scope.synced(name))
        .map(|name| LocalValue {
            key: Key::new(APP_SETTINGS, "", name),
            value: data.data.get(*name).filter(|value| !value.is_null()).map(Value::to_string),
            kind: String::from("json"),
            defined: true,
        })
        .collect()
}

/// The change to app data that applies settings from other computers: only `SYNCABLE_SETTINGS`, each read back from
/// its JSON text (text that isn't JSON is left alone).
pub(crate) fn settings_patch(apply: &[(Key, Version)]) -> DataPatch {
    let mut patch = DataPatch::default();
    for (key, version) in apply {
        if key.scope != APP_SETTINGS || !SYNCABLE_SETTINGS.contains(&key.name.as_str()) {
            continue;
        }
        match &version.value {
            Some(text) => {
                if let Ok(value) = serde_json::from_str::<Value>(text) {
                    patch.set.insert(key.name.clone(), value);
                }
            }
            None => patch.remove.push(key.name.clone()),
        }
    }
    patch
}

/// The computer's task item files synced (every item's and the quick tags'), with their texts: one kept here whose
/// file is gone reads as deleted, so its removal syncs.
pub(crate) fn tasks_locals(files: &BTreeMap<String, String>, kept: &BTreeMap<Key, Entry>) -> Vec<LocalValue> {
    let mut names: BTreeSet<String> = files.keys().filter(|name| crate::services::tasks::syncs(name)).cloned().collect();
    names.extend(kept.keys().filter(|key| key.scope == TASKS).map(|key| key.name.clone()));
    names
        .into_iter()
        .map(|name| LocalValue {
            key: Key::new(TASKS, "", &name),
            value: files.get(&name).cloned(),
            kind: String::from("task"),
            defined: files.contains_key(&name),
        })
        .collect()
}

/// A project's environments as the Variables tool keeps them (at least one), the one chosen, and whether they were
/// saved at all.
pub(crate) fn environments(data: &HashMap<String, Value>) -> (Vec<Value>, String, bool) {
    let saved = data.get("_environments").and_then(Value::as_array).cloned().unwrap_or_default();
    let existed = !saved.is_empty();
    let mut list = saved;
    if list.is_empty() {
        list.push(json!({ "name": "dev", "variables": {} }));
    }
    let names: Vec<&str> = list.iter().filter_map(|env| env["name"].as_str()).collect();
    let active = data.get("_activeEnvironment").and_then(Value::as_str).unwrap_or("dev");
    let active = if names.contains(&active) { active } else { names.first().copied().unwrap_or("dev") }.to_string();
    (list, active, existed)
}

fn is_token(name: &str) -> bool {
    TOKEN_KEYS.contains(&name)
}

/// The open project's synced variables, with their values: one for each environment (the git tokens belong to none).
pub(crate) fn project_locals(project: &ProjectData, sync_id: &str, scope: &ScopeSync, kept: &BTreeMap<Key, Entry>) -> Vec<LocalValue> {
    let (envs, active, _) = environments(&project.data);
    let env_names: Vec<String> = envs.iter().filter_map(|env| env["name"].as_str().map(String::from)).collect();
    let defined = names_defined(&project.variables);
    let kept_names: Vec<&str> = kept.keys().filter(|key| key.scope == sync_id).map(|key| key.name.as_str()).collect();
    let mut out = Vec::new();
    for name in scope.names(defined, kept_names) {
        if name.starts_with('_') {
            continue;
        }
        let kind = kind_of(&project.variables, &name);
        let local = |env: &str, value| LocalValue {
            key: Key::new(sync_id, env, &name),
            value,
            kind: kind.clone().unwrap_or_else(|| String::from("text")),
            defined: kind.is_some(),
        };
        if is_token(&name) {
            out.push(local("", text(project.data.get(&name))));
            continue;
        }
        let mut names: BTreeSet<String> = env_names.iter().cloned().collect();
        names.extend(kept.keys().filter(|key| key.scope == sync_id && key.name == name && !key.env.is_empty()).map(|key| key.env.clone()));
        for env in names {
            let in_env = envs.iter().find(|e| e["name"] == env.as_str()).and_then(|e| text(e["variables"].get(&name)));
            let value = if env == active { text(project.data.get(&name)).or(in_env) } else { in_env };
            out.push(local(&env, value));
        }
    }
    out
}

/// Definitions sorted as the Variables tool sorts them.
fn sorted(mut definitions: Vec<String>) -> Vec<String> {
    definitions.sort_by_key(|definition| definition.to_lowercase());
    definitions
}

/// The change to app data that applies global values from other computers: a variable this computer doesn't define
/// is defined with the type it has there, and one deleted there is deleted here.
pub(crate) fn global_patch(data: &TaskProxyData, apply: &[(Key, Version)]) -> DataPatch {
    let mut patch = DataPatch::default();
    let mut definitions = data.variables.clone();
    let mut defined = false;
    for (key, version) in apply {
        let has = kind_of(&definitions, &key.name).is_some();
        match &version.value {
            Some(value) => {
                patch.set.insert(key.name.clone(), Value::String(value.clone()));
                if !has {
                    let kind = if version.kind.is_empty() { "secret" } else { version.kind.as_str() };
                    definitions.push(format!("{}|{}|", key.name, kind));
                    defined = true;
                }
            }
            None => {
                patch.remove.push(key.name.clone());
                if version.deleted && has {
                    definitions.retain(|definition| definition.split('|').next().map(str::trim) != Some(key.name.as_str()));
                    defined = true;
                }
            }
        }
    }
    if defined {
        patch.fields.insert(String::from("variables"), json!(sorted(definitions)));
    }
    patch
}

/// The change to the open project's data that applies values from other computers, in their environments (made when
/// this computer has no such environment yet). Definitions are the project's files', which git keeps.
pub(crate) fn project_patch(project: &ProjectData, apply: &[(Key, Version)]) -> DataPatch {
    let mut patch = DataPatch::default();
    let (mut envs, active, existed) = environments(&project.data);
    let mut envs_changed = false;
    for (key, version) in apply {
        let in_data = key.env.is_empty() || is_token(&key.name) || key.env == active;
        if in_data {
            match &version.value {
                Some(value) => {
                    patch.set.insert(key.name.clone(), Value::String(value.clone()));
                }
                None => patch.remove.push(key.name.clone()),
            }
        }
        if key.env.is_empty() || is_token(&key.name) {
            continue;
        }
        let at = match envs.iter().position(|env| env["name"] == key.env.as_str()) {
            Some(at) => at,
            None => {
                envs.push(json!({ "name": key.env, "variables": {} }));
                envs.len() - 1
            }
        };
        if !envs[at]["variables"].is_object() {
            envs[at]["variables"] = json!({});
        }
        if let Some(variables) = envs[at]["variables"].as_object_mut() {
            match &version.value {
                Some(value) => {
                    variables.insert(key.name.clone(), Value::String(value.clone()));
                }
                None => {
                    variables.remove(&key.name);
                }
            }
        }
        envs_changed = true;
    }
    if envs_changed {
        patch.set.insert(String::from("_environments"), Value::Array(envs));
        if !existed {
            patch.set.insert(String::from("_activeEnvironment"), Value::String(active));
        }
    }
    patch
}

/// A project's root repository's remote (its `origin`, else its first), as projects are matched by.
pub(crate) fn root_remote(path: &str) -> Option<String> {
    let repository = git2::Repository::open(path).ok()?;
    let names = repository.remotes().ok()?;
    let name = names.iter().flatten().flatten().find(|name| *name == "origin").or_else(|| names.iter().flatten().flatten().next())?.to_string();
    let remote = repository.find_remote(&name).ok()?;
    Some(super::peers::remote_key(remote.url().ok()?))
}

/// How a project is matched: its sync id, and whether by its git remote, a link made by hand, or an id of its own.
fn project_sync_id(store: &SyncStore, id: &str, path: &str) -> Option<(String, &'static str)> {
    if let Some(link) = store.links.get(id) {
        return Some((link.clone(), if link.starts_with(OWN_PROJECT) { "own" } else { "link" }));
    }
    root_remote(path).map(|remote| (remote, "remote"))
}

/// A saved project's name, else its folder's.
fn project_name(app: &AppCtx, path: &str) -> String {
    let saved = app.state::<SharedProjects>().lock().ok().and_then(|projects| {
        projects.iter().find(|project| project.path.replace('\\', "/") == path).map(|project| project.name.clone())
    });
    saved.unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path).to_string())
}

/// Compares the values here with what's kept (`mode`), and applies what came from other computers. Returns whether
/// any entry changed here, to pass on.
async fn reconcile(app: &AppCtx, mode: Mode) -> Result<bool, String> {
    let _working = state(app).working.lock().await;
    reconcile_held(app, mode).await
}

async fn reconcile_held(app: &AppCtx, mode: Mode) -> Result<bool, String> {
    let mut changed = false;
    // Global variables, once app data was read (before, every value would read as missing).
    let global = {
        let data = lock(app.state::<SharedAppData>())?;
        let mut store = lock(&state(app).store)?;
        if !store.loaded {
            return Ok(false);
        }
        if !data.is_saved {
            None
        } else {
        let me = Me { id: store.own_id(), name: super::service::this_computer_name(app) };
        let scope = store.settings.get(GLOBAL).cloned().unwrap_or_default();
        let locals = global_locals(&data, &scope, &store.entries);
        let SyncStore { entries, applied, .. } = &mut *store;
        let applied = &mut applied.entry(GLOBAL.into()).or_default().0;
        let found = sync::reconcile(entries, applied, &locals, mode, &me, now());
        changed |= !found.changed.is_empty();
        (!found.apply.is_empty()).then(|| global_patch(&data, &found.apply))
        }
    };
    if let Some(patch) = global {
        crate::services::shared_data::apply_app_patch(app.clone(), app.state(), app.state(), patch, String::from("sync"), None).await?;
    }
    // The app's settings switched on, such as the keymap.
    let settings = {
        let data = lock(app.state::<SharedAppData>())?;
        let mut store = lock(&state(app).store)?;
        let scope = store.settings.get(APP_SETTINGS).cloned().unwrap_or_default();
        if !data.is_saved || scope.is_empty() {
            None
        } else {
            let me = Me { id: store.own_id(), name: super::service::this_computer_name(app) };
            let locals = settings_locals(&data, &scope);
            let SyncStore { entries, applied, .. } = &mut *store;
            let applied = &mut applied.entry(APP_SETTINGS.into()).or_default().0;
            let found = sync::reconcile(entries, applied, &locals, mode, &me, now());
            changed |= !found.changed.is_empty();
            let patch = settings_patch(&found.apply);
            (!patch.set.is_empty() || !patch.remove.is_empty()).then_some(patch)
        }
    };
    if let Some(patch) = settings {
        crate::services::shared_data::apply_app_patch(app.clone(), app.state(), app.state(), patch, String::from("sync"), None).await?;
    }
    // The computer's task items, when switched on.
    let tasks_on = lock(&state(app).store)?.settings.get(TASKS).is_some_and(|scope| !scope.is_empty());
    let task_files = if tasks_on { crate::services::tasks::computer_files(app).map_err(|err| eprintln!("Task items can't sync: {err}")).ok() } else { None };
    if let Some(files) = task_files {
        let apply = {
            let mut store = lock(&state(app).store)?;
            let me = Me { id: store.own_id(), name: super::service::this_computer_name(app) };
            let locals = tasks_locals(&files.snapshot(), &store.entries);
            let SyncStore { entries, applied, .. } = &mut *store;
            let applied = &mut applied.entry(TASKS.into()).or_default().0;
            let found = sync::reconcile(entries, applied, &locals, mode, &me, now());
            changed |= !found.changed.is_empty();
            found.apply.into_iter().map(|(key, version)| (key.name, version.value)).collect::<Vec<_>>()
        };
        crate::services::tasks::apply_synced(app, &files, &apply)?;
    }
    // The open project's.
    let (id, path) = {
        let project = lock(app.state::<CurrentProject>())?;
        (project.id.clone(), project.path.clone())
    };
    if id.is_empty() {
        return Ok(changed);
    }
    let Some(scope) = lock(&state(app).store)?.settings.get(&id).cloned().filter(|scope| !scope.is_empty()) else {
        return Ok(changed);
    };
    let found = lock(&state(app).store).map(|store| project_sync_id(&store, &id, &path))?;
    let sync_id = match found {
        Some((sync_id, _)) => sync_id,
        None => {
            // No remote: an id of its own, which another computer can link its copy to.
            let sync_id = format!("{OWN_PROJECT}{}", Uuid::new_v4());
            lock(&state(app).store)?.links.insert(id.clone(), sync_id.clone());
            sync_id
        }
    };
    let name = project_name(app, &path);
    let project = {
        let project = lock(app.state::<CurrentProject>())?;
        // (Another project opened meanwhile: it is reconciled when it opens)
        if project.id != id {
            return Ok(changed);
        }
        let mut store = lock(&state(app).store)?;
        store.projects.insert(sync_id.clone(), name);
        let me = Me { id: store.own_id(), name: super::service::this_computer_name(app) };
        let locals = project_locals(&project, &sync_id, &scope, &store.entries);
        let SyncStore { entries, applied, .. } = &mut *store;
        let applied = &mut applied.entry(id.clone()).or_default().0;
        let found = sync::reconcile(entries, applied, &locals, mode, &me, now());
        changed |= !found.changed.is_empty();
        (!found.apply.is_empty()).then(|| project_patch(&project, &found.apply))
    };
    if let Some(patch) = project {
        crate::services::shared_data::apply_project_patch(app.clone(), app.state(), app.state(), id, patch, String::from("sync"), None).await?;
    }
    Ok(changed)
}

// ----- Keeping the store -----

/// Reads what was kept, at startup. A file that can't be read leaves sync off until Task Proxy starts again, so the
/// entries kept to pass on are never replaced by a blank store.
pub(crate) async fn load(app: &AppCtx) {
    let read = async {
        let bytes = get_data_from_local_storage(app, FILE).await?;
        if bytes.is_empty() {
            return Ok(SyncStore::default());
        }
        parse_or_preserve::<SyncStore>(&app_data_dir(app)?.join(FILE), &bytes)
    };
    let store = match read.await {
        Ok(store) => store,
        Err(err) if err.starts_with(PRESERVED) => SyncStore::default(),
        Err(err) => {
            eprintln!("Synced variables couldn't be read, so nothing syncs until Task Proxy starts again: {err}");
            return;
        }
    };
    if let Ok(mut current) = state(app).store.lock() {
        *current = SyncStore { loaded: true, ..store };
    }
    opened(app);
}

/// Saves what's kept as it is now, once every save of it begun before has been written, so an older copy never lands
/// after a newer one (which brought back a computer just removed from sync at the next start).
async fn save(app: &AppCtx) -> Result<(), String> {
    crate::appdata::in_save_order(app, FILE, async {
        let json = {
            let mut store = lock(&state(app).store)?;
            if !store.loaded {
                return Err(String::from("Synced variables weren't read, so nothing was changed. Restart Task Proxy to try again."));
            }
            store.own_id();
            serde_json::to_string(&*store).map_err(|err| err.to_string())?
        };
        save_json_to_local_storage("Synced variables", app, json, FILE).await.map(|_| ())
    })
    .await
}

fn changed_event(app: &AppCtx) {
    crate::events::send(app, CHANGED, json!({}));
}

// ----- Between computers -----

/// The key of the computer `desktop_id` this one connects to, when it is approved for sync here.
fn sync_key_of_peer(app: &AppCtx, desktop_id: &str) -> Option<String> {
    let key = app.state::<super::Remote>().store.lock().ok()?.peer(desktop_id)?.key.clone();
    lock(&state(app).store).ok()?.approved(&key).then_some(key)
}

/// What this computer sends: everything it keeps.
fn outgoing(app: &AppCtx) -> Result<Exchange, String> {
    let store = lock(&state(app).store)?;
    Ok(Exchange {
        name: super::service::this_computer_name(app),
        entries: store.entries.values().cloned().collect(),
        removed: store.removed.clone(),
        projects: store.projects.clone(),
    })
}

/// Takes in what another computer (`key`) sent. Returns whether anything changed here.
fn take_in(app: &AppCtx, key: &str, incoming: &Exchange) -> Result<bool, String> {
    let mut store = lock(&state(app).store)?;
    let SyncStore { computers, removed, entries, projects, .. } = &mut *store;
    let mut changed = sync::apply_removals(computers, removed, &incoming.removed, now());
    changed |= !sync::merge_all(entries, &incoming.entries).is_empty();
    for (id, name) in &incoming.projects {
        projects.entry(id.clone()).or_insert_with(|| name.clone());
    }
    if let Some(computer) = computers.iter_mut().find(|computer| computer.key == key) {
        computer.last_synced = Some(now());
        if !incoming.name.trim().is_empty() {
            computer.name = incoming.name.trim().to_string();
        }
    }
    Ok(changed)
}

/// Exchanges entries with the connected computer `desktop_id`, when it is approved for sync here. Returns whether it
/// was.
pub(crate) async fn sync_with(app: &AppCtx, desktop_id: &str) -> Result<bool, String> {
    if !lock(&state(app).store)?.loaded {
        return Ok(false);
    }
    let Some(key) = sync_key_of_peer(app, desktop_id) else {
        return Ok(false);
    };
    let request = outgoing(app)?;
    let reply = super::peers::peer_request(app, desktop_id, "sync_exchange", serde_json::to_value(&request).map_err(|err| err.to_string())?).await?;
    let reply: Exchange = serde_json::from_value(reply).map_err(|err| format!("The other computer's sync couldn't be read: {err}"))?;
    let (changed, changed_here) = {
        let _working = state(app).working.lock().await;
        let changed = take_in(app, &key, &reply)?;
        // (A change made here meanwhile, which the other computer hasn't had)
        let changed_here = reconcile_held(app, Mode::Apply).await?;
        save(app).await?;
        (changed, changed_here)
    };
    if changed_here {
        pass_on(app, None);
    } else if changed {
        pass_on(app, Some(&key));
    }
    changed_event(app);
    Ok(true)
}

/// Answers another computer's exchange (`sync_exchange`): takes in what it sent, and sends back what it lacks. Only a
/// computer approved for sync here may ask.
pub(crate) async fn sync_exchange(app: &AppCtx, caller: &super::dispatch::Caller, incoming: Exchange) -> Result<Exchange, String> {
    require_sync_computer(app, &caller.key)?;
    let (changed, changed_here, reply) = {
        let _working = state(app).working.lock().await;
        let changed = take_in(app, &caller.key, &incoming)?;
        let reply = {
            let store = lock(&state(app).store)?;
            Exchange {
                name: super::service::this_computer_name(app),
                entries: sync::missing_from(&store.entries, &incoming.entries),
                removed: store.removed.clone(),
                projects: store.projects.clone(),
            }
        };
        let changed_here = reconcile_held(app, Mode::Apply).await?;
        save(app).await?;
        (changed, changed_here, reply)
    };
    if changed_here {
        pass_on(app, None);
    } else if changed {
        pass_on(app, Some(&caller.key));
    }
    changed_event(app);
    Ok(reply)
}

/// Refuses a computer that isn't approved for sync here (or one removed since).
pub(crate) fn require_sync_computer(app: &AppCtx, key: &str) -> Result<(), String> {
    let store = lock(&state(app).store)?;
    let is_computer = app
        .state::<super::Remote>()
        .store
        .lock()
        .ok()
        .and_then(|remote| remote.find(key).map(|approved| approved.kind == super::browsers::Kind::Computer))
        .unwrap_or(false);
    if store.loaded && store.approved(key) && is_computer {
        Ok(())
    } else {
        Err(String::from("This computer doesn't sync variables with yours. Turn on Allow for it there, in Tools, Account, Remote Connections, Your Computers."))
    }
}

/// Passes what changed here on to every other connected computer approved for sync (not `except`, which sent it).
fn pass_on(app: &AppCtx, except: Option<&str>) {
    let keys: Vec<String> = match lock(&state(app).store) {
        Ok(store) => store.computers.iter().map(|computer| computer.key.clone()).filter(|key| Some(key.as_str()) != except).collect(),
        Err(_) => return,
    };
    if keys.is_empty() {
        return;
    }
    // The computers this one connected to exchange with it now.
    for (desktop_id, _) in super::peers::connected(app) {
        if sync_key_of_peer(app, &desktop_id).is_some_and(|key| keys.contains(&key)) {
            let app = app.clone();
            crate::app::spawn(async move {
                if let Err(err) = sync_with(&app, &desktop_id).await {
                    eprintln!("Variables couldn't sync with another computer: {err}");
                }
            });
        }
    }
    // The ones connected to this one are told to ask.
    app.state::<super::Remote>().send_event_to(&keys, AVAILABLE, &json!({}));
}

/// Syncs with a computer this one just connected to, or that said it has something new.
pub(crate) fn peer_ready(app: &AppCtx, desktop_id: &str) {
    let (app, desktop_id) = (app.clone(), desktop_id.to_string());
    crate::app::spawn(async move {
        if let Err(err) = sync_with(&app, &desktop_id).await {
            eprintln!("Variables couldn't sync with another computer: {err}");
        }
    });
}

/// Applies a patch a screen sent (`apply`), and compares the synced values right after it, before anything from
/// another computer can be applied in between (which would take the value the patch replaced for the newer one).
/// What changed is passed on.
pub(crate) async fn edit<T>(app: &AppCtx, patch: &DataPatch, apply: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    let touches = |key: &str| SYNCABLE_SETTINGS.contains(&key) || (!is_app_key(key) && (!key.starts_with('_') || key == "_environments" || key == "_activeEnvironment"));
    let relevant = patch.set.keys().any(|key| touches(key)) || patch.remove.iter().any(|key| touches(key)) || patch.fields.contains_key("variables");
    if !relevant || !lock(&state(app).store).is_ok_and(|store| store.loaded && store.in_use()) {
        return apply.await;
    }
    let working = state(app).working.lock().await;
    let result = apply.await;
    if result.is_ok() {
        let changed = reconcile_held(app, Mode::Edited).await;
        drop(working);
        finish(app, changed);
    }
    result
}

/// Held while the values are compared or changed: nothing from another computer is applied meanwhile.
pub(crate) type Working<'a> = tokio::sync::MutexGuard<'a, ()>;

/// Waits for any comparison going on, and holds off the next until let go.
pub(crate) async fn hold(app: &AppCtx) -> Working<'_> {
    state(app).working.lock().await
}

/// The computer's task items changed here, `working` held since before they did (so an exchange can't take the change
/// back): compared with what's kept, and what changed passed on.
pub(crate) async fn tasks_edited(app: &AppCtx, working: Working<'_>) {
    let on = lock(&state(app).store).is_ok_and(|store| store.loaded && store.settings.get(TASKS).is_some_and(|scope| !scope.is_empty()));
    if !on {
        return;
    }
    let changed = reconcile_held(app, Mode::Edited).await;
    drop(working);
    finish(app, changed);
}

/// App data or a project was read: what's kept is applied to it.
pub(crate) fn opened(app: &AppCtx) {
    if lock(&state(app).store).is_ok_and(|store| store.loaded && store.in_use()) {
        run(app, Mode::Apply);
    }
}

fn run(app: &AppCtx, mode: Mode) {
    let app = app.clone();
    crate::app::spawn(async move {
        let changed = reconcile(&app, mode).await;
        finish(&app, changed);
    });
}

/// Saves and passes on what a comparison changed, in the background.
fn finish(app: &AppCtx, changed: Result<bool, String>) {
    let app = app.clone();
    crate::app::spawn(async move {
        match changed {
            // (Nothing kept changed: the values applied reach the screens as data-changed)
            Ok(false) => {}
            Ok(true) => {
                if let Err(err) = save(&app).await {
                    eprintln!("{err}");
                }
                pass_on(&app, None);
                changed_event(&app);
            }
            Err(err) => eprintln!("Synced variables couldn't be compared: {err}"),
        }
    });
}

// ----- The window's commands -----

/// The scope here a Sync switch is for: `global`, or the open project's id.
fn scope_id(app: &AppCtx, scope: &str) -> Result<String, String> {
    match scope {
        "global" => Ok(String::from(GLOBAL)),
        "app" => Ok(String::from(APP_SETTINGS)),
        "tasks" => Ok(String::from(TASKS)),
        "project" => {
            let id = lock(app.state::<CurrentProject>())?.id.clone();
            if id.is_empty() { Err(String::from("Open a project first.")) } else { Ok(id) }
        }
        _ => Err(format!("There's no scope '{scope}' to sync.")),
    }
}

/// The sync id of the open project, when it has one.
fn open_sync_id(app: &AppCtx) -> Result<Option<(String, String, &'static str)>, String> {
    let (id, path) = {
        let project = lock(app.state::<CurrentProject>())?;
        (project.id.clone(), project.path.clone())
    };
    if id.is_empty() {
        return Ok(None);
    }
    let store = lock(&state(app).store)?;
    Ok(project_sync_id(&store, &id, &path).map(|(sync_id, by)| (id, sync_id, by)))
}

/// Each variable's sync state in a scope: `[{name, synced, defined, last: {at, by}?, conflicts: [{env, choices:
/// [{value, at, by, deleted}]}]}]`, the first choice being the value used here.
fn variables_status(store: &SyncStore, me: &str, scope_name: &str, sync_id: Option<&str>, defined: &[&str]) -> Vec<Value> {
    let scope = store.settings.get(scope_name).cloned().unwrap_or_default();
    let kept: Vec<&Entry> = sync_id.map(|id| store.entries.values().filter(|entry| entry.key.scope == id).collect()).unwrap_or_default();
    let mut names: BTreeSet<&str> = defined.iter().copied().collect();
    names.extend(kept.iter().map(|entry| entry.key.name.as_str()));
    names.extend(scope.on.iter().map(String::as_str));
    names
        .into_iter()
        .filter(|name| !is_app_key(name) && !name.starts_with('_'))
        .map(|name| {
            let entries: Vec<&&Entry> = kept.iter().filter(|entry| entry.key.name == name).collect();
            let last = entries
                .iter()
                .map(|entry| &entry.current)
                .filter(|version| version.by != me)
                .max_by_key(|version| version.at)
                .map(|version| json!({ "at": version.at, "by": version.by_name }));
            let conflicts: Vec<Value> = entries
                .iter()
                .filter(|entry| !entry.others.is_empty())
                .map(|entry| {
                    let choices: Vec<Value> = std::iter::once(&entry.current)
                        .chain(entry.others.iter())
                        .map(|version| json!({ "value": version.value, "at": version.at, "by": version.by_name, "deleted": version.deleted }))
                        .collect();
                    json!({ "env": entry.key.env, "choices": choices })
                })
                .collect();
            json!({ "name": name, "synced": scope.synced(name), "defined": defined.contains(&name), "last": last, "conflicts": conflicts })
        })
        .collect()
}

/// The computer's task items' sync: `{on, last: {at, by}?, conflicts: [{file, choices: [{name, at, by, deleted}]}]}`,
/// each conflict's first choice the one used here. A choice's `name` is its item's, read from its text.
fn tasks_status(store: &SyncStore, me: &str) -> Value {
    let on = store.settings.get(TASKS).is_some_and(|scope| !scope.is_empty());
    let kept: Vec<&Entry> = store.entries.values().filter(|entry| entry.key.scope == TASKS).collect();
    let last = kept
        .iter()
        .map(|entry| &entry.current)
        .filter(|version| version.by != me)
        .max_by_key(|version| version.at)
        .map(|version| json!({ "at": version.at, "by": version.by_name }));
    let name_in = |file: &str, text: &Option<String>| {
        text.as_deref().and_then(|text| taskproxy_items::Item::parse(text, Some(file)).ok()).map(|item| item.name).unwrap_or_default()
    };
    let conflicts: Vec<Value> = kept
        .iter()
        .filter(|entry| !entry.others.is_empty())
        .map(|entry| {
            let choices: Vec<Value> = std::iter::once(&entry.current)
                .chain(entry.others.iter())
                .map(|version| json!({ "name": name_in(&entry.key.name, &version.value), "at": version.at, "by": version.by_name, "deleted": version.value.is_none() }))
                .collect();
            json!({ "file": entry.key.name, "choices": choices })
        })
        .collect();
    json!({ "on": on, "last": last, "conflicts": conflicts })
}

/// A computer's key and name.
type Named = (String, String);

/// Everything the Sync parts of Settings and Variables show: `{ready, computers: [{key, name, code, added, lastSynced,
/// connected}], candidates: [{key, name, code}], global: {all, variables}, project: {id, name, syncId, matchedBy,
/// matched, all, variables, linkOptions: [{syncId, name}]}?, settings: {name: synced}}`.
pub(crate) async fn sync_status(app: AppCtx) -> Result<Value, String> {
    let open = open_sync_id(&app)?;
    let routes = app.state::<super::Remote>().routes();
    let peer_keys: Vec<String> = {
        let remote = lock(&app.state::<super::Remote>().store)?;
        super::peers::connected(&app).iter().filter_map(|(id, _)| remote.peer(id).map(|peer| peer.key.clone())).collect()
    };
    let (approved, known): (Vec<Named>, Vec<Named>) = {
        let remote = lock(&app.state::<super::Remote>().store)?;
        (
            remote.approved.iter().filter(|a| a.kind == super::browsers::Kind::Computer).map(|a| (a.key.clone(), a.name.clone())).collect(),
            remote.peers.iter().map(|peer| (peer.key.clone(), peer.name.clone())).collect(),
        )
    };
    let (global_defined, project_vars, project_path, project_id) = {
        let data = lock(app.state::<SharedAppData>())?;
        let project = lock(app.state::<CurrentProject>())?;
        (data.variables.clone(), project.variables.clone(), project.path.clone(), project.id.clone())
    };
    let open_name = project_name(&app, &project_path);
    let mut store = lock(&app.state::<VariableSync>().store)?;
    let me = store.own_id();
    let code = |key: &str| super::keys::browser_code(key).unwrap_or_default();
    let computers: Vec<Value> = store
        .computers
        .iter()
        .map(|c| json!({ "key": c.key, "name": c.name, "code": code(&c.key), "added": c.added, "lastSynced": c.last_synced, "connected": routes.contains_key(&c.key) || peer_keys.contains(&c.key) }))
        .collect();
    let mut candidates: Vec<Value> = Vec::new();
    for (key, name) in approved.iter().chain(known.iter()) {
        if !store.approved(key) && !candidates.iter().any(|c| c["key"] == key.as_str()) {
            candidates.push(json!({ "key": key, "name": name, "code": code(key) }));
        }
    }
    let global_scope = store.settings.get(GLOBAL).cloned().unwrap_or_default();
    let global = json!({
        "all": global_scope.all,
        "variables": variables_status(&store, &me, GLOBAL, Some(GLOBAL), &names_defined(&global_defined)),
    });
    let project = match &open {
        Some((id, sync_id, by)) => {
            let scope = store.settings.get(id).cloned().unwrap_or_default();
            let matched = store.entries.values().any(|entry| entry.key.scope == *sync_id && entry.clock.keys().any(|computer| *computer != me));
            let options: Vec<Value> = store
                .projects
                .iter()
                .filter(|(other, _)| *other != sync_id)
                .map(|(other, name)| json!({ "syncId": other, "name": name }))
                .collect();
            json!({
                "id": id, "name": open_name, "syncId": sync_id, "matchedBy": by, "matched": matched,
                "all": scope.all, "variables": variables_status(&store, &me, id, Some(sync_id), &names_defined(&project_vars)),
                "linkOptions": options,
            })
        }
        None if !project_id.is_empty() => {
            let id = project_id.clone();
            let scope = store.settings.get(&id).cloned().unwrap_or_default();
            let options: Vec<Value> = store.projects.iter().map(|(other, name)| json!({ "syncId": other, "name": name })).collect();
            json!({
                "id": id, "name": open_name, "syncId": Value::Null, "matchedBy": Value::Null, "matched": false,
                "all": scope.all, "variables": variables_status(&store, &me, &id, None, &names_defined(&project_vars)),
                "linkOptions": options,
            })
        }
        None => Value::Null,
    };
    let app_scope = store.settings.get(APP_SETTINGS).cloned().unwrap_or_default();
    let settings: serde_json::Map<String, Value> = SYNCABLE_SETTINGS.iter().map(|name| (name.to_string(), json!(app_scope.synced(name)))).collect();
    let tasks = tasks_status(&store, &me);
    Ok(json!({ "ready": store.loaded, "computers": computers, "candidates": candidates, "global": global, "project": project, "settings": settings, "tasks": tasks }))
}

/// Switches a variable's sync on or off (`name`), or a whole scope's (no `name`). A variable switched off keeps its
/// value and stops syncing; switched on again it is compared afresh.
pub(crate) async fn sync_set(app: AppCtx, scope: String, name: Option<String>, on: bool) -> Result<Value, String> {
    let id = scope_id(&app, &scope)?;
    if id == APP_SETTINGS && !name.as_deref().is_some_and(|name| SYNCABLE_SETTINGS.contains(&name)) {
        return Err(String::from("Only the keymap of the app's settings can sync."));
    }
    {
        let mut store = lock(&state(&app).store)?;
        if !store.loaded {
            return Err(String::from("Synced variables weren't read, so nothing was changed. Restart Task Proxy to try again."));
        }
        let settings = store.settings.entry(id.clone()).or_default();
        match &name {
            Some(name) => settings.set(name, on),
            None => settings.set_all(on),
        }
        let settings = settings.clone();
        // What's off is compared afresh when it's switched on again.
        if let Some(applied) = store.applied.get_mut(&id) {
            applied.0.retain(|key, _| settings.synced(&key.name));
        }
    }
    save(&app).await?;
    after_change(&app).await
}

/// Compares and applies after a change to what syncs, then passes on what changed.
async fn after_change(app: &AppCtx) -> Result<Value, String> {
    let changed = reconcile(app, Mode::Apply).await?;
    save(app).await?;
    if changed {
        pass_on(app, None);
    }
    changed_event(app);
    sync_status(app.clone()).await
}

/// When variables last synced with the computer `key` (milliseconds since 1970), if it is approved for sync here:
/// `Some(None)` when they never have.
pub(crate) fn last_synced(app: &AppCtx, key: &str) -> Option<Option<u64>> {
    let store = lock(&state(app).store).ok()?;
    store.computers.iter().find(|computer| computer.key == key).map(|computer| computer.last_synced)
}

/// Approves a computer for sync (`on`) or removes it. Removing it is passed on, so the others stop syncing with it
/// too; it keeps what it has.
pub(crate) async fn sync_computer(app: AppCtx, key: String, on: bool) -> Result<Value, String> {
    let known = {
        let remote = lock(&app.state::<super::Remote>().store)?;
        remote
            .approved
            .iter()
            .filter(|approved| approved.kind == super::browsers::Kind::Computer)
            .map(|approved| (approved.key.clone(), approved.name.clone()))
            .chain(remote.peers.iter().map(|peer| (peer.key.clone(), peer.name.clone())))
            .find(|(known, _)| *known == key)
    };
    {
        let mut store = lock(&state(&app).store)?;
        if !store.loaded {
            return Err(String::from("Synced variables weren't read, so nothing was changed. Restart Task Proxy to try again."));
        }
        if on {
            let Some((key, name)) = known else {
                return Err(String::from("Only your computers connected with Remote Connections can be approved for sync."));
            };
            if !store.approved(&key) {
                // (After any removal known, even one dated ahead by another computer's clock, so it isn't removed
                // again by that removal; one dated further ahead than any clock could be, kept before such were left
                // out, is dropped, as it could never be overtaken)
                let at = now();
                store.removed.retain(|removal| sync::dated_possibly(removal, at));
                let removed = store.removed.iter().filter(|removal| removal.key == key).map(|removal| removal.at.saturating_add(1)).max();
                let added = removed.unwrap_or(0).max(now());
                store.computers.push(Computer { key, name, added, last_synced: None });
            }
        } else {
            store.computers.retain(|computer| computer.key != key);
            let at = now();
            match store.removed.iter_mut().find(|removal| removal.key == key) {
                Some(removal) => removal.at = at,
                None => store.removed.push(Removal { key: key.clone(), at }),
            }
        }
    }
    save(&app).await?;
    pass_on(&app, None);
    changed_event(&app);
    sync_status(app).await
}

/// Keeps one of a conflict's values (`choice`: 0 is the one used here now), on every computer it reaches.
pub(crate) async fn sync_resolve(app: AppCtx, scope: String, env: String, name: String, choice: usize) -> Result<Value, String> {
    let sync_id = match scope.as_str() {
        "global" => String::from(GLOBAL),
        "tasks" => String::from(TASKS),
        _ => open_sync_id(&app)?.map(|(_, sync_id, _)| sync_id).ok_or_else(|| String::from("Open the project first."))?,
    };
    {
        let mut store = lock(&state(&app).store)?;
        let me = Me { id: store.own_id(), name: super::service::this_computer_name(&app) };
        let key = Key::new(&sync_id, &env, &name);
        let entry = store.entries.get(&key).ok_or_else(|| format!("{name} has nothing to choose between."))?;
        let chosen = sync::resolve(entry, choice, &me, now()).ok_or_else(|| String::from("That value is no longer one of the choices."))?;
        store.entries.insert(key, chosen);
    }
    save(&app).await?;
    let status = after_change(&app).await;
    pass_on(&app, None);
    status
}

/// Links the open project to a project another computer syncs (`sync_id`), or undoes the link (None), so it is
/// matched by its git remote again.
pub(crate) async fn sync_link(app: AppCtx, sync_id: Option<String>) -> Result<Value, String> {
    let id = scope_id(&app, "project")?;
    {
        let mut store = lock(&state(&app).store)?;
        match sync_id {
            Some(sync_id) if !sync_id.trim().is_empty() => {
                store.links.insert(id.clone(), sync_id);
            }
            _ => {
                store.links.remove(&id);
            }
        }
        // Compared afresh with the project it's linked to now.
        store.applied.remove(&id);
    }
    save(&app).await?;
    after_change(&app).await
}

/// Syncs now with every connected computer approved for sync. Returns how many were.
pub(crate) async fn sync_now(app: AppCtx) -> Result<Value, String> {
    let mut synced = 0;
    for (desktop_id, _) in super::peers::connected(&app) {
        if sync_with(&app, &desktop_id).await? {
            synced += 1;
        }
    }
    pass_on(&app, None);
    Ok(json!({ "synced": synced }))
}

#[cfg(feature = "test-support")]
/// Shows a computer named `name` approved for sync, which syncs nothing (no key of Remote Connections' reaches it):
/// for recordings. Its key.
pub(crate) fn play_computer(app: &AppCtx, name: &str) -> Result<String, String> {
    let key = super::keys::SigningKey::generate()?.public_key();
    let mut store = lock(&state(app).store)?;
    store.loaded = true;
    store.computers.push(Computer { key: key.clone(), name: name.into(), added: now(), last_synced: Some(now()) });
    drop(store);
    changed_event(app);
    Ok(key)
}

#[cfg(any(test, feature = "test-support"))]
/// Plays a change to the global variable `name` made on the computer `by` (`value`, None to clear it), taken in as
/// one sent from there: for recordings and tests.
/// With `at_once`, it was made without seeing this computer's value, so the two conflict.
pub(crate) async fn play_global_change(app: &AppCtx, by: &str, name: &str, value: Option<&str>, at_once: bool) -> Result<(), String> {
    {
        let mut store = lock(&state(app).store)?;
        store.loaded = true;
        let key = Key::new(GLOBAL, "", name);
        let them = Me { id: format!("played:{by}"), name: by.into() };
        // (At once: it saw everything but this computer's last change)
        let own = store.own_id();
        let mut seen = store.entries.get(&key).cloned();
        if at_once && let Some(count) = seen.as_mut().and_then(|seen| seen.clock.get_mut(&own)) {
            *count = count.saturating_sub(1);
        }
        let entry = sync::local_change(seen.as_ref(), &key, value.map(String::from), "secret", false, &them, now());
        sync::merge_all(&mut store.entries, &[entry]);
    }
    reconcile(app, Mode::Apply).await?;
    save(app).await?;
    changed_event(app);
    Ok(())
}

#[cfg(test)]
mod tests;
