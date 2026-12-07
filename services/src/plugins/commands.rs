//! The plugin commands the UI calls through `webui.proxy.plugins`.
use super::manifest::PluginManifest;
use super::registry::{InstalledPlugin, Registry};
use super::runtime::{self, AiSend, CallContext, NetworkHttp, PluginStore};
use super::settings::PluginSettings;
use crate::prelude::*;
use crate::services::git_controller::{find_git_repos, selected_repo};
use extism::CompiledPlugin;
use serde_json::{Map, json};
use std::sync::LazyLock;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PluginInfo {
    pub id: String,
    pub version: String,
    pub enabled: bool,
    pub signed: bool,
    /// `None` when the installed files cannot be read, with `error` saying why.
    pub manifest: Option<PluginManifest>,
    pub error: Option<String>,
    /// Whether the open project is set up for the plugin: it has every setting the plugin declares, or, for a plugin
    /// with none, was turned on for it. Only then does the plugin show in the nav or run.
    pub configured: bool,
    /// How many sign-ins the user has entered for it, in any project.
    pub sign_ins: usize,
}

/// What a recording's plugins show in place of running them (set only by `shell_view::testing::show_plugins`): the
/// plugins listed, set up for every project, and their screens, answers, Git Controller cards and catalog, so a
/// recording never runs a plugin or reaches what it calls (Jira) or the catalog's server.
#[derive(Default)]
pub(crate) struct PluginsShown(pub Mutex<Option<Arc<ShownPlugins>>>);

pub(crate) type ShownRender = Box<dyn Fn(&str, &str, &Value) -> Value + Send + Sync>;
pub(crate) type ShownAction = Box<dyn Fn(&str, &Value) -> Value + Send + Sync>;
pub(crate) type ShownCards = Box<dyn Fn(&AppCtx) -> Vec<Value> + Send + Sync>;

pub(crate) struct ShownPlugins {
    pub list: Vec<PluginInfo>,
    /// A plugin's screen: its id, the page and its params.
    pub render: ShownRender,
    /// A plugin's answer to an action: its id and the request. A plugin contributing `gitFileNotes` is also asked
    /// `{ "fileNotes": input }` for its notes about a file (null for none).
    pub action: ShownAction,
    /// The Git Controller's cards, for the branch checked out now.
    pub branch_cards: ShownCards,
    pub catalog: Vec<super::catalog::CatalogEntry>,
}

fn shown(app: &AppCtx) -> Option<Arc<ShownPlugins>> {
    app.try_state::<PluginsShown>().and_then(|s| s.0.lock().ok().and_then(|s| s.clone()))
}

/// Shows `manifests` (plugin.json files) as installed plugins set up for every project, with `render`, `action`,
/// `branch_cards` and `catalog` given in place of running them (see `shell_view::testing::show_plugins`).
#[cfg(feature = "test-support")]
pub(crate) fn show_plugins(app: &AppCtx, manifests: Vec<Value>, render: ShownRender, action: ShownAction, branch_cards: ShownCards, catalog: Value) -> Result<(), String> {
    let mut list = Vec::new();
    for manifest in manifests {
        let manifest: PluginManifest = serde_json::from_value(manifest).map_err(|err| err.to_string())?;
        list.push(PluginInfo { id: manifest.id.clone(), version: manifest.version.clone(), enabled: true, signed: true, manifest: Some(manifest), error: None, configured: true, sign_ins: 1 });
    }
    let catalog = serde_json::from_value(catalog).map_err(|err| err.to_string())?;
    let ids: Vec<String> = list.iter().map(|p| p.id.clone()).collect();
    *app.state::<PluginsShown>().0.lock().map_err(|err| err.to_string())? = Some(Arc::new(ShownPlugins { list, render, action, branch_cards, catalog }));
    // (Every screen lists the plugins again, as when one is installed)
    for id in ids {
        crate::events::send(app, "plugins-changed", json!({ "id": id }));
    }
    Ok(())
}

/// Each installed plugin compiled, by id and version: the copies not in use, and the generation they belong to,
/// raised when the plugin changes. A call takes a copy of its own (`Lease`), compiling another only when every copy is
/// in use, since a copy's engine is what stopping a call that ran too long interrupts: calls sharing one would all
/// be stopped.
type Compiled = HashMap<String, (u64, Vec<Arc<CompiledPlugin>>)>;
static COMPILED: LazyLock<Mutex<Compiled>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Each plugin's storage, read from its encrypted file the first time it is needed.
static STORES: LazyLock<Mutex<HashMap<String, Arc<Mutex<PluginStore>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Saving one plugin's storage at a time keeps an older copy from replacing a newer one.
static STORE_SAVE: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));

fn registry(app: &AppCtx) -> Result<Registry, String> {
    let dir = app
        .data_dir()
        .map_err(|err| format!("Could not find the app data folder: {}", err))?;
    Ok(Registry::new(dir.join("plugins")))
}

fn store_file(id: &str) -> String {
    format!("plugin-{}.enc", id)
}

/// The values the user entered in a plugin's settings, kept apart from its storage, which the plugin can change.
fn settings_file(id: &str) -> String {
    format!("plugin-{}-settings.enc", id)
}

/// The open project's id, which plugin settings are kept by.
fn current_project(app: &AppCtx) -> Option<String> {
    get_state_data::<ProjectData>(app)
        .ok()
        .map(|data| data.id)
        .filter(|id| !id.is_empty())
}

async fn read_settings(app: &AppCtx, id: &str) -> Result<PluginSettings, String> {
    let bytes = get_data_from_local_storage(app, &settings_file(id)).await?;
    let project = current_project(app);
    let settings = PluginSettings::read(&bytes, project.as_deref()).map_err(|err| {
        format!(
            "The settings for the plugin {} could not be read: {}",
            id, err
        )
    })?;
    // Settings from before projects had their own are saved in the new form at once, so they stay with the
    // project that was open when they were first read.
    if !bytes.is_empty() && !String::from_utf8_lossy(&bytes).contains("\"signIns\"") {
        write_settings(app, id, &settings).await?;
    }
    Ok(settings)
}

async fn write_settings(app: &AppCtx, id: &str, settings: &PluginSettings) -> Result<(), String> {
    let json = serde_json::to_string(settings).map_err(|err| err.to_string())?;
    save_json_to_local_storage("plugin settings", app, json, &settings_file(id))
        .await
        .map(|_| ())
}

/// One declared variable, for the settings form. Secret values are never sent to the window.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PluginSetting {
    pub key: String,
    pub label: String,
    pub help: String,
    pub secret: bool,
    pub is_set: bool,
    pub value: Option<String>,
}

fn info(registry: &Registry, installed: InstalledPlugin) -> PluginInfo {
    let manifest = registry.manifest(&installed);
    PluginInfo {
        id: installed.id,
        version: installed.version,
        enabled: installed.enabled,
        signed: installed.signed,
        error: manifest.as_ref().err().cloned(),
        manifest: manifest.ok(),
        configured: false,
        sign_ins: 0,
    }
}

/// A sign-in to choose from, named by its values that are not secret, such as a site and an email.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SignInChoice {
    pub id: String,
    pub label: String,
    /// How many projects use it.
    pub projects: usize,
}

/// A plugin's settings for the open project, and the sign-ins it could use instead.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PluginSettingsView {
    /// Whether a project is open, since settings belong to one.
    pub has_project: bool,
    /// The sign-in the open project uses, if any.
    pub sign_in: Option<String>,
    /// The settings of that sign-in, or empty ones for a new sign-in.
    pub settings: Vec<PluginSetting>,
    pub sign_ins: Vec<SignInChoice>,
    /// For a plugin with no settings, whether it is turned on for the open project.
    pub used: bool,
}

fn sign_in_label(manifest: &PluginManifest, values: &HashMap<String, String>, id: &str) -> String {
    let shown: Vec<String> = manifest
        .permissions
        .variables
        .iter()
        .filter(|variable| !variable.secret)
        .filter_map(|variable| {
            values
                .get(&variable.key)
                .filter(|value| !value.is_empty())
                .cloned()
        })
        .collect();
    if shown.is_empty() {
        id.replace('-', " ")
    } else {
        shown.join(" · ")
    }
}

/// Tells every screen, and approved browsers, that a plugin was installed, updated, removed, or turned on or off,
/// so pages it drew are drawn again by the code now installed.
fn plugins_changed(app_handle: &AppCtx, id: &str) {
    crate::events::send(app_handle, "plugins-changed", json!({ "id": id }));
}

fn forget_compiled(id: &str) {
    if let Ok(mut compiled) = COMPILED.lock() {
        compiled.retain(|key, _| !key.starts_with(&format!("{}@", id)));
    }
}

/// A compiled copy of a plugin used by one call, put back for the next when the call ends, unless the plugin changed
/// meanwhile.
struct Lease {
    key: String,
    generation: u64,
    compiled: Arc<CompiledPlugin>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut all) = COMPILED.lock()
            && let Some((generation, idle)) = all.get_mut(&self.key)
            && *generation == self.generation
        {
            idle.push(self.compiled.clone());
        }
    }
}

/// A copy of `key` (`id@version`) no other call is using, compiled by `compile` when there's none.
fn lease(key: &str, compile: impl FnOnce() -> Result<CompiledPlugin, String>) -> Result<Lease, String> {
    let (generation, idle) = {
        let mut all = COMPILED.lock().map_err(|err| err.to_string())?;
        let entry = all
            .entry(key.to_string())
            .or_insert_with(|| (GENERATION.fetch_add(1, Ordering::SeqCst), Vec::new()));
        (entry.0, entry.1.pop())
    };
    let compiled = match idle {
        Some(compiled) => compiled,
        None => Arc::new(compile()?),
    };
    Ok(Lease { key: key.to_string(), generation, compiled })
}

fn compiled(registry: &Registry, installed: &InstalledPlugin) -> Result<Lease, String> {
    let key = format!("{}@{}", installed.id, installed.version);
    lease(&key, || runtime::compile(&registry.wasm(installed)?))
}

async fn plugin_store(app: &AppCtx, id: &str) -> Result<Arc<Mutex<PluginStore>>, String> {
    if let Some(found) = STORES.lock().map_err(|err| err.to_string())?.get(id) {
        return Ok(found.clone());
    }
    let bytes = get_data_from_local_storage(app, &store_file(id)).await?;
    let values = if bytes.is_empty() {
        HashMap::new()
    } else {
        serde_json::from_slice(&bytes).map_err(|err| {
            format!(
                "The saved data for the plugin {} could not be read: {}",
                id, err
            )
        })?
    };
    let store = Arc::new(Mutex::new(PluginStore {
        values,
        changed: false,
    }));
    let mut stores = STORES.lock().map_err(|err| err.to_string())?;
    Ok(stores.entry(id.to_string()).or_insert(store).clone())
}

async fn save_store(app: &AppCtx, id: &str, store: &Arc<Mutex<PluginStore>>) -> Result<(), String> {
    let _saving = STORE_SAVE.lock().await;
    let json = {
        let mut store = store.lock().map_err(|err| err.to_string())?;
        if !store.changed {
            return Ok(());
        }
        store.changed = false;
        serde_json::to_string(&store.values).map_err(|err| err.to_string())?
    };
    save_json_to_local_storage("plugin data", app, json, &store_file(id))
        .await
        .map(|_| ())
}

fn text_value(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// The declared variables' values: a project variable first, then a global one, then the plugin's own settings.
/// Variables let a project override a setting, such as using another Jira site.
/// The open project's values, which a plugin's declared variables are looked for in first.
fn open_values(app: &AppCtx) -> HashMap<String, Value> {
    get_state_data::<ProjectData>(app)
        .map(|data| data.data)
        .unwrap_or_default()
}

fn declared_variables(
    project: &HashMap<String, Value>,
    manifest: &PluginManifest,
    settings: &HashMap<String, String>,
) -> HashMap<String, String> {
    // Not global variables: those would reach every project, and a plugin only reaches the projects set up for it.
    manifest
        .permissions
        .variables
        .iter()
        .filter_map(|variable| {
            project
                .get(&variable.key)
                .and_then(text_value)
                .or_else(|| {
                    settings
                        .get(&variable.key)
                        .filter(|value| !value.is_empty())
                        .cloned()
                })
                .map(|value| (variable.key.clone(), value))
        })
        .collect()
}

/// Whether a project (`project` its id, `values` its values) is set up for a plugin: it has every declared setting,
/// from its sign-in or its own variables, or, for a plugin with no settings, it was turned on for this project.
fn set_up_for_project(
    values: &HashMap<String, Value>,
    manifest: &PluginManifest,
    settings: &PluginSettings,
    project: Option<&str>,
) -> bool {
    let Some(project) = project else {
        return false;
    };
    let declared = &manifest.permissions.variables;
    if declared.is_empty() {
        return settings.used_in.contains(project);
    }
    let values = declared_variables(values, manifest, &settings.values(Some(project)));
    declared
        .iter()
        .all(|variable| values.contains_key(&variable.key))
}

/// The open project's root, its selected repo, or its first when none is chosen, as the Git Controller does, and
/// that repo's folder relative to the project (`""` for the project's own).
fn project_and_repo(app: &AppCtx) -> (Option<PathBuf>, Option<PathBuf>, Option<String>) {
    let Ok(project) = get_state_data::<ProjectData>(app) else {
        return (None, None, None);
    };
    if project.path.is_empty() {
        return (None, None, None);
    }
    let root = PathBuf::from(project.path.replace('\\', "/"));
    let repos = find_git_repos(&root);
    let chosen = selected_repo(&project.data)
        .filter(|selected| repos.contains(selected))
        .or_else(|| repos.first().cloned());
    let repo = chosen
        .as_deref()
        .and_then(|repo| safe_relative_path(repo).ok())
        .map(|repo| root.join(repo));
    (Some(root), repo, chosen.map(|c| c.replace('\\', "/")))
}

/// Writes for a plugin's `aiWrite` with the model and instructions the user chose for plugins.
struct AppAi(AppCtx);

impl AiSend for AppAi {
    fn write(&self, plugin: &str, instructions: &str, text: &str) -> Result<String, String> {
        let app = self.0.clone();
        let (plugin, instructions, text) = (plugin.to_string(), instructions.to_string(), text.to_string());
        crate::app::block_on(async move {
            crate::services::ai::plugin_write(&app, &plugin, &instructions, &text).await
        })
    }
}

/// A saved project a plugin call runs in when it isn't the open one, as Git Across Repos calls it: its folder, the repo
/// in it the call is about (`""` for the project's own), and its saved values.
#[derive(Clone)]
pub(crate) struct Scope {
    pub root: PathBuf,
    pub repo: String,
    pub values: Arc<HashMap<String, Value>>,
}

impl Scope {
    /// The project's id, which its plugin settings are kept by.
    fn id(&self) -> String {
        get_hash_code(&self.root.to_string_lossy().replace('\\', "/"))
    }
}

/// Calls a plugin export in the open project.
async fn run(app: &AppCtx, id: &str, export: &'static str, input: Value) -> Result<Value, String> {
    run_in(app, id, export, input, None).await
}

/// Calls a plugin export with a fresh context, in the open project or the one `scope` names, then saves its storage if
/// it changed.
async fn run_in(app: &AppCtx, id: &str, export: &'static str, input: Value, scope: Option<Scope>) -> Result<Value, String> {
    let registry = registry(app)?;
    let installed = registry.enabled(id)?;
    let manifest = registry.manifest(&installed)?;
    let store = plugin_store(app, id).await?;
    let settings = read_settings(app, id).await?;
    let (project, values) = match &scope {
        Some(scope) => (Some(scope.id()), scope.values.as_ref().clone()),
        None => (current_project(app), open_values(app)),
    };
    if !set_up_for_project(&values, &manifest, &settings, project.as_deref()) {
        return Err(format!(
            "{} is not set up for this project. Set it up in the Plugins drawer.",
            manifest.name
        ));
    }
    let variables = declared_variables(&values, &manifest, &settings.values(project.as_deref()));
    let app_handle = app.clone();
    let context_store = store.clone();
    // Compiling a plugin the first time it is used takes a while, so it is done on a blocking thread too, not on
    // one of the async workers every other command shares.
    let result = task::spawn_blocking(move || {
        let compiled = compiled(&registry, &installed)?;
        let (project_root, repo_path, selected_repo) = match scope {
            Some(scope) => {
                let repo = if scope.repo.is_empty() {
                    scope.root.clone()
                } else {
                    scope.root.join(safe_relative_path(&scope.repo)?)
                };
                (Some(scope.root), Some(repo), Some(scope.repo))
            }
            None => project_and_repo(&app_handle),
        };
        let context = Arc::new(CallContext {
            manifest,
            variables,
            store: context_store,
            project_root,
            repo_path,
            selected_repo,
            http: Arc::new(NetworkHttp),
            ai: Arc::new(AppAi(app_handle.clone())),
            budget: Arc::default(),
        });
        runtime::call(&compiled.compiled, export, &input, context)
    })
    .await
    .map_err(|err| format!("The plugin call failed: {}", err))?;
    if let Err(err) = save_store(app, id, &store).await {
        eprintln!("Could not save the data for the plugin {}: {}", id, err);
    }
    result
}

pub(crate) async fn plugin_list(app_handle: AppCtx) -> Result<Vec<PluginInfo>, String> {
    if let Some(shown) = shown(&app_handle) {
        return Ok(shown.list.clone());
    }
    let registry = registry(&app_handle)?;
    let project = current_project(&app_handle);
    let mut list = Vec::new();
    for installed in registry.list() {
        let mut plugin = info(&registry, installed);
        if let Some(manifest) = &plugin.manifest
            && let Ok(settings) = read_settings(&app_handle, &plugin.id).await
        {
            plugin.configured =
                set_up_for_project(&open_values(&app_handle), manifest, &settings, project.as_deref());
            plugin.sign_ins = settings.sign_ins.len();
        }
        list.push(plugin);
    }
    Ok(list)
}

/// The plugins Stoic Dreams publishes, for the Plugins page to offer.
pub(crate) async fn plugin_catalog(app_handle: AppCtx) -> Result<Vec<super::catalog::CatalogEntry>, String> {
    if let Some(shown) = shown(&app_handle) {
        return Ok(shown.catalog.clone());
    }
    super::catalog::fetch_catalog(crate::os::of(&app_handle).as_ref()).await
}

/// Installs or updates a plugin from the catalog, after checking its signatures.
pub(crate) async fn plugin_install_catalog(
    app_handle: AppCtx,
    id: String,
) -> Result<PluginInfo, String> {
    let public_key = super::catalog::app_public_key(&app_handle)?;
    let os = crate::os::of(&app_handle);
    let entry = super::catalog::fetch_catalog(os.as_ref())
        .await?
        .into_iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| format!("The plugin catalog has no plugin named {}.", id))?;
    if let Some(reason) = &entry.incompatible {
        return Err(reason.clone());
    }
    let (manifest, wasm) = super::catalog::download_package(os.as_ref(), &entry, &public_key).await?;
    let registry = registry(&app_handle)?;
    let installed = task::spawn_blocking({
        let dir = registry.dir.clone();
        move || Registry::new(dir).install(&manifest, &wasm, true)
    })
    .await
    .map_err(|err| err.to_string())??;
    forget_compiled(&installed.id);
    let installed = registry
        .list()
        .into_iter()
        .find(|plugin| plugin.id == installed.id)
        .ok_or_else(|| String::from("The plugin was not recorded as installed."))?;
    plugins_changed(&app_handle, &installed.id);
    Ok(info(&registry, installed))
}

/// Reads a plugin folder's manifest without installing it, so its permissions can be shown first.
pub(crate) async fn plugin_inspect_folder(folder: String) -> Result<PluginManifest, String> {
    let text = fs::read_to_string(Path::new(&folder).join("plugin.json"))
        .map_err(|_| format!("{} has no plugin.json.", folder))?;
    PluginManifest::parse(&text)
}

pub(crate) async fn plugin_install_folder(
    app_handle: AppCtx,
    folder: String,
) -> Result<PluginInfo, String> {
    let registry = registry(&app_handle)?;
    let manifest = task::spawn_blocking({
        let dir = registry.dir.clone();
        move || Registry::new(dir).install_folder(Path::new(&folder))
    })
    .await
    .map_err(|err| err.to_string())??;
    forget_compiled(&manifest.id);
    let installed = registry
        .list()
        .into_iter()
        .find(|installed| installed.id == manifest.id)
        .ok_or_else(|| String::from("The plugin was not recorded as installed."))?;
    plugins_changed(&app_handle, &installed.id);
    Ok(info(&registry, installed))
}

/// Removes a plugin with its settings and saved data.
pub(crate) async fn plugin_remove(app_handle: AppCtx, id: String) -> Result<(), String> {
    let registry = registry(&app_handle)?;
    if !super::manifest::is_slug(&id) {
        return Err(format!("The plugin {} is not installed.", id));
    }
    forget_compiled(&id);
    registry.remove(&id)?;
    if let Ok(mut stores) = STORES.lock() {
        stores.remove(&id);
    }
    if let Some(data_dir) = registry.dir.parent() {
        for file in [store_file(&id), settings_file(&id)] {
            let _ = fs::remove_file(data_dir.join(file));
        }
    }
    plugins_changed(&app_handle, &id);
    Ok(())
}

pub(crate) async fn plugin_set_enabled(
    app_handle: AppCtx,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    registry(&app_handle)?.set_enabled(&id, enabled)?;
    plugins_changed(&app_handle, &id);
    Ok(())
}

/// An installed plugin's manifest, or a recording's shown one's.
fn manifest_of(app: &AppCtx, id: &str) -> Result<PluginManifest, String> {
    if let Some(manifest) = shown(app).and_then(|shown| shown.list.iter().find(|p| p.id == id).and_then(|p| p.manifest.clone())) {
        return Ok(manifest);
    }
    installed_manifest(&registry(app)?, id)
}

fn installed_manifest(registry: &Registry, id: &str) -> Result<PluginManifest, String> {
    let installed = registry
        .list()
        .into_iter()
        .find(|installed| installed.id == id)
        .ok_or_else(|| format!("The plugin {} is not installed.", id))?;
    registry.manifest(&installed)
}

/// The plugin's settings for the open project, and the sign-ins it could use instead. Secret values never leave.
pub(crate) async fn plugin_settings(
    app_handle: AppCtx,
    id: String,
) -> Result<PluginSettingsView, String> {
    let manifest = manifest_of(&app_handle, &id)?;
    let settings = read_settings(&app_handle, &id).await?;
    let project = current_project(&app_handle);
    let current = settings.for_project(project.as_deref());
    let values = current
        .map(|(_, sign_in)| sign_in.values.clone())
        .unwrap_or_default();
    Ok(PluginSettingsView {
        has_project: project.is_some(),
        used: project
            .as_deref()
            .is_some_and(|project| settings.used_in.contains(project)),
        sign_in: current.map(|(id, _)| id.clone()),
        settings: manifest
            .permissions
            .variables
            .iter()
            .map(|variable| {
                let value = values.get(&variable.key).filter(|value| !value.is_empty());
                PluginSetting {
                    key: variable.key.clone(),
                    label: if variable.label.is_empty() {
                        variable.key.clone()
                    } else {
                        variable.label.clone()
                    },
                    help: variable.help.clone(),
                    secret: variable.secret,
                    is_set: value.is_some(),
                    value: if variable.secret {
                        None
                    } else {
                        value.cloned()
                    },
                }
            })
            .collect(),
        sign_ins: settings
            .sign_ins
            .iter()
            .map(|(id, sign_in)| SignInChoice {
                id: id.clone(),
                label: sign_in_label(&manifest, &sign_in.values, id),
                projects: settings.uses(id),
            })
            .collect(),
    })
}

/// Saves the open project's settings, to its own sign-in, or a new one when it has none. A key left out is kept
/// as it was, and an empty value removes it, so a secret can be kept without the window ever holding it.
pub(crate) async fn plugin_save_settings(
    app_handle: AppCtx,
    id: String,
    values: HashMap<String, String>,
) -> Result<(), String> {
    let manifest = manifest_of(&app_handle, &id)?;
    if let Some(key) = values.keys().find(|key| !manifest.declares_variable(key)) {
        return Err(format!("{} has no setting named {}.", manifest.name, key));
    }
    let project = current_project(&app_handle)
        .ok_or_else(|| format!("Open a project to set up {} for it.", manifest.name))?;
    let mut settings = read_settings(&app_handle, &id).await?;
    settings.save(&project, values);
    write_settings(&app_handle, &id, &settings).await
}

/// Whether the open project is set up for a plugin, for calls made on the app's own behalf, which skip plugins
/// the project does not use.
async fn plugin_set_up(app: &AppCtx, manifest: &PluginManifest) -> bool {
    let Ok(settings) = read_settings(app, &manifest.id).await else {
        return false;
    };
    set_up_for_project(&open_values(app), manifest, &settings, current_project(app).as_deref())
}

/// Turns a plugin with no settings on or off for the open project. A plugin with settings is set up by entering
/// them, or choosing another project's, instead.
pub(crate) async fn plugin_use_in_project(
    app_handle: AppCtx,
    id: String,
    used: bool,
) -> Result<(), String> {
    let manifest = manifest_of(&app_handle, &id)?;
    if !manifest.permissions.variables.is_empty() {
        return Err(format!(
            "{} is set up for a project by entering its settings.",
            manifest.name
        ));
    }
    let project = current_project(&app_handle)
        .ok_or_else(|| format!("Open a project to use {} in it.", manifest.name))?;
    let mut settings = read_settings(&app_handle, &id).await?;
    settings.use_in(&project, used);
    write_settings(&app_handle, &id, &settings).await
}

/// Has the open project use one of the plugin's existing sign-ins, or none.
pub(crate) async fn plugin_use_sign_in(
    app_handle: AppCtx,
    id: String,
    sign_in: Option<String>,
) -> Result<(), String> {
    let manifest = manifest_of(&app_handle, &id)?;
    let project = current_project(&app_handle)
        .ok_or_else(|| format!("Open a project to set up {} for it.", manifest.name))?;
    let mut settings = read_settings(&app_handle, &id).await?;
    settings.link(&project, sign_in.as_deref())?;
    write_settings(&app_handle, &id, &settings).await
}

pub(crate) async fn plugin_render(
    app_handle: AppCtx,
    id: String,
    page: String,
    params: Option<Map<String, Value>>,
) -> Result<Value, String> {
    if let Some(shown) = shown(&app_handle) {
        return Ok((shown.render)(&id, &page, &Value::Object(params.unwrap_or_default())));
    }
    let input = json!({ "page": page, "params": params.unwrap_or_default() });
    run(&app_handle, &id, "render", input).await
}

/// `request` holds the page, its params, the action's id and params, and any form values.
pub(crate) async fn plugin_action(
    app_handle: AppCtx,
    id: String,
    request: Value,
) -> Result<Value, String> {
    if let Some(shown) = shown(&app_handle) {
        return Ok((shown.action)(&id, &request));
    }
    run(&app_handle, &id, "action", request).await
}

/// A card from each enabled plugin that contributes to the Git Controller, about the selected repo's branch.
pub(crate) async fn plugin_branch_info(app_handle: AppCtx) -> Result<Vec<Value>, String> {
    if let Some(shown) = shown(&app_handle) {
        return Ok((shown.branch_cards)(&app_handle));
    }
    let registry = registry(&app_handle)?;
    let handle = app_handle.clone();
    let branch = task::spawn_blocking(move || {
        let (_, repo, _) = project_and_repo(&handle);
        runtime::current_branch(&repo?)
    })
    .await
    .map_err(|err| err.to_string())?;
    let Some(branch) = branch else {
        return Ok(Vec::new());
    };
    let mut cards = Vec::new();
    for installed in registry
        .list()
        .into_iter()
        .filter(|installed| installed.enabled)
    {
        let Ok(manifest) = registry.manifest(&installed) else {
            continue;
        };
        if !manifest.contributes("gitBranchInfo") {
            continue;
        }
        if !plugin_set_up(&app_handle, &manifest).await {
            continue;
        }
        let card = run(
            &app_handle,
            &installed.id,
            "branch_info",
            json!({ "branch": branch }),
        )
        .await;
        match card {
            Ok(Value::Null) => {}
            Ok(card) => {
                cards.push(json!({ "id": manifest.id, "name": manifest.name, "card": card }))
            }
            Err(err) => {
                cards.push(json!({ "id": manifest.id, "name": manifest.name, "error": err }))
            }
        }
    }
    Ok(cards)
}

/// Each set-up plugin's notes about a file shown in the Git Controller (`gitFileNotes`, spec 0.1.4): `repo` as the Git
/// Controller names it (`""` for the project's own) and `path` the file's path in it. Answers the input the plugins
/// were sent, which actions from the notes are sent with as `pageParams`, and `[{ id, name, card }]`, or
/// `{ id, name, error }` for a plugin that failed. A plugin with nothing to say is left out.
pub(crate) async fn plugin_file_notes(app_handle: AppCtx, repo: String, path: String) -> Result<Value, String> {
    let repo = repo.replace('\\', "/");
    let path = path.replace('\\', "/");
    let handle = app_handle.clone();
    let checked = repo.clone();
    let branch = task::spawn_blocking(move || {
        let (root, _, _) = project_and_repo(&handle);
        let root = root.ok_or_else(|| String::from("No project is open."))?;
        let repos: Vec<String> = find_git_repos(&root).into_iter().map(|r| r.replace('\\', "/")).collect();
        if !repos.contains(&checked) {
            return Err(format!("The project has no repo {}.", checked));
        }
        let folder = if checked.is_empty() { root } else { root.join(safe_relative_path(&checked)?) };
        Ok::<_, String>(runtime::current_branch(&folder))
    })
    .await
    .map_err(|err| err.to_string())??;
    let input = json!({ "repo": repo, "branch": branch, "path": path });
    let mut notes = Vec::new();
    if let Some(shown) = shown(&app_handle) {
        // (A recording's plugins answer with what they were given)
        for plugin in &shown.list {
            let Some(manifest) = plugin.manifest.as_ref().filter(|m| m.contributes("gitFileNotes")) else {
                continue;
            };
            let card = (shown.action)(&plugin.id, &json!({ "fileNotes": input }));
            if !card.is_null() {
                notes.push(json!({ "id": manifest.id, "name": manifest.name, "card": card }));
            }
        }
    } else {
        let registry = registry(&app_handle)?;
        for installed in registry.list().into_iter().filter(|installed| installed.enabled) {
            let Ok(manifest) = registry.manifest(&installed) else {
                continue;
            };
            if !manifest.contributes("gitFileNotes") || !plugin_set_up(&app_handle, &manifest).await {
                continue;
            }
            match run(&app_handle, &installed.id, "file_notes", input.clone()).await {
                Ok(Value::Null) => {}
                Ok(card) => notes.push(json!({ "id": manifest.id, "name": manifest.name, "card": card })),
                Err(err) => notes.push(json!({ "id": manifest.id, "name": manifest.name, "error": err })),
            }
        }
    }
    Ok(json!({ "input": input, "notes": notes }))
}

/// Opens a pull request through a plugin that contributes `pullRequests` (spec 0.1.5), from the repo `repo` of the
/// saved project at `root` (its saved values `values`, or None for the open project's), which need not be the one
/// open. `request` is the export's input without `repo`: `{branch, base, title, body, draft}`. Answers the plugin's
/// `{number, title, url, existing}`. A recording's plugins answer `{ "openPull": input, "project": root }`, with an
/// `error` field for a refusal.
pub(crate) async fn open_pull_in(
    app: &AppCtx,
    plugin: &str,
    root: &Path,
    repo: &str,
    values: Option<Arc<HashMap<String, Value>>>,
    request: Value,
) -> Result<Value, String> {
    let repo = repo.replace('\\', "/");
    if !repo.is_empty() {
        safe_relative_path(&repo)?;
    }
    let mut input = request;
    input["repo"] = json!(repo);
    if let Some(shown) = shown(app) {
        let contributes = shown
            .list
            .iter()
            .any(|p| p.id == plugin && p.manifest.as_ref().is_some_and(|m| m.contributes("pullRequests")));
        if !contributes {
            return Err(format!("{} doesn't open pull requests.", plugin));
        }
        let answer = (shown.action)(plugin, &json!({ "openPull": input, "project": root.to_string_lossy() }));
        return match answer.get("error").and_then(Value::as_str) {
            Some(error) => Err(error.to_string()),
            None => Ok(answer),
        };
    }
    let registry = registry(app)?;
    let manifest = registry.manifest(&registry.enabled(plugin)?)?;
    if !manifest.contributes("pullRequests") {
        return Err(format!("{} doesn't open pull requests.", manifest.name));
    }
    let values = match values {
        Some(values) => values,
        None => Arc::new(open_values(app)),
    };
    let scope = Scope { root: root.to_path_buf(), repo, values };
    run_in(app, plugin, "open_pull", input, Some(scope)).await
}

/// `message` with `line` added as its last line, or None when it already has that line.
pub(crate) fn with_line(message: &str, line: &str) -> Option<String> {
    if message.lines().any(|existing| existing.trim() == line) {
        return None;
    }
    let kept = message.trim_end();
    Some(if kept.is_empty() { line.to_string() } else { format!("{kept}\n{line}") })
}

/// Adds `text` as a line of the commit message being written for the open project's selected repo, as the Git
/// Controller keeps it (`_gitCommitMessages`), unless it's already there. Every screen hears it as `data-changed`.
pub(crate) async fn add_commit_line(app: &AppCtx, text: &str) -> Result<String, String> {
    let line = text.trim();
    if line.is_empty() || line.contains(['\n', '\r']) {
        return Err(String::from("A line for the commit message must be one line of text."));
    }
    let handle = app.clone();
    let repo = task::spawn_blocking(move || project_and_repo(&handle).2)
        .await
        .map_err(|err| err.to_string())?
        .ok_or_else(|| String::from("The open project has no git repo."))?;
    let mut added = false;
    crate::services::shared_data::change_project_value(app, "_gitCommitMessages", "plugin", |messages| {
        let mut messages = messages.and_then(Value::as_object).cloned().unwrap_or_default();
        let current = messages.get(&repo).and_then(Value::as_str).unwrap_or_default();
        let next = with_line(current, line)?;
        added = true;
        messages.insert(repo.clone(), Value::String(next));
        Some(Value::Object(messages))
    })?;
    Ok(if added {
        String::from("Added to the commit message.")
    } else {
        String::from("The commit message already has that line.")
    })
}

/// The notifications of each enabled plugin that contributes them, for the Alerts panel, as
/// `[{ id, name, items }]`, or `{ id, name, error }` for a plugin that failed.
pub(crate) async fn plugin_notifications(app_handle: AppCtx) -> Result<Vec<Value>, String> {
    let registry = registry(&app_handle)?;
    let mut lists = Vec::new();
    for installed in registry
        .list()
        .into_iter()
        .filter(|installed| installed.enabled)
    {
        let Ok(manifest) = registry.manifest(&installed) else {
            continue;
        };
        if !manifest.contributes("notifications") {
            continue;
        }
        if !plugin_set_up(&app_handle, &manifest).await {
            continue;
        }
        match run(&app_handle, &installed.id, "notifications", json!({})).await {
            Ok(items) => {
                lists.push(json!({ "id": manifest.id, "name": manifest.name, "items": items }))
            }
            Err(err) => {
                lists.push(json!({ "id": manifest.id, "name": manifest.name, "error": err }))
            }
        }
    }
    Ok(lists)
}

/// The user closed one of a plugin's notifications.
pub(crate) async fn plugin_notification_read(
    app_handle: AppCtx,
    id: String,
    notification: String,
) -> Result<(), String> {
    let registry = registry(&app_handle)?;
    let manifest = registry.manifest(&registry.enabled(&id)?)?;
    if !manifest.contributes("notifications") {
        return Err(format!("{} has no notifications.", manifest.name));
    }
    run(
        &app_handle,
        &id,
        "notification_read",
        json!({ "id": notification }),
    )
    .await
    .map(|_| ())
}

/// Runs something a plugin's button asked Task Proxy to do, after the user clicked it.
pub(crate) async fn plugin_host_action(
    app_handle: AppCtx,
    id: String,
    action: Value,
) -> Result<String, String> {
    let registry = registry(&app_handle)?;
    let manifest = registry.manifest(&registry.enabled(&id)?)?;
    let kind = action.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "git.createBranch" => {
            if !manifest.allows_git("createBranch") {
                return Err(format!("{} did not ask to create branches.", manifest.name));
            }
            let name = action
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !git2::Branch::name_is_valid(&name).unwrap_or(false) {
                return Err(format!("'{}' is not a valid branch name.", name));
            }
            let handle = app_handle.clone();
            task::spawn_blocking(move || {
                let (_, repo, _) = project_and_repo(&handle);
                let repo = repo.ok_or_else(|| String::from("The open project has no git repo."))?;
                let repository = git2::Repository::open(&repo).map_err(|err| err.to_string())?;
                crate::services::git_controller::create_branch(&repository, &name, "")
            })
            .await
            .map_err(|err| err.to_string())?
        }
        "git.commitMessage" => {
            if !manifest.allows_git("commitMessage") {
                return Err(format!("{} did not ask to add to commit messages.", manifest.name));
            }
            add_commit_line(&app_handle, action.get("text").and_then(Value::as_str).unwrap_or("")).await
        }
        "openUrl" => {
            let url = action.get("url").and_then(Value::as_str).unwrap_or("");
            let parsed =
                reqwest::Url::parse(url).map_err(|_| format!("Invalid address: {}", url))?;
            if parsed.scheme() != "https" {
                return Err(String::from("Plugins can only open https addresses."));
            }
            crate::services::browser::open_in_browser(crate::os::of(&app_handle), parsed.as_str())
                .await
                .map_err(|err| format!("Could not open {}: {}", url, err))?;
            Ok(String::new())
        }
        other => Err(format!("Task Proxy does not know how to '{}'.", other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Calls at the same time each get a compiled copy of their own, so stopping one that ran too long can't stop the
    /// other; a copy is used again once its call ends, and never after the plugin changed.
    #[test]
    fn calls_at_the_same_time_run_on_their_own_compiled_copies() {
        let key = "lease-test@2.0.0";
        let compile = || runtime::compile(runtime::tests::TEST_WASM);
        let first = lease(key, compile).unwrap();
        let second = lease(key, compile).unwrap();
        assert!(!Arc::ptr_eq(&first.compiled, &second.compiled));
        let kept = first.compiled.clone();
        drop(first);
        let again = lease(key, || Err(String::from("not compiled again"))).unwrap();
        assert!(Arc::ptr_eq(&again.compiled, &kept));
        // The plugin changed while `second` and `again` ran: neither is used after
        forget_compiled("lease-test");
        drop((second, again));
        assert_eq!(lease(key, || Err(String::from("compiled again"))).err().as_deref(), Some("compiled again"));
    }

    #[test]
    fn a_commit_line_is_added_once_at_the_end() {
        assert_eq!(with_line("", "Fixes #12").as_deref(), Some("Fixes #12"));
        assert_eq!(with_line("Fix the login\n\n", "Fixes #12").as_deref(), Some("Fix the login\nFixes #12"));
        assert_eq!(with_line("Fix the login\n  Fixes #12  \n", "Fixes #12"), None);
    }

    pub(super) async fn open_project(app: &AppCtx, dir: &Path) -> String {
        let path = dir.join("repo");
        git2::Repository::init(&path).unwrap();
        let args = crate::commands::Args::new(json!({ "project": { "name": "Repo", "path": path.to_string_lossy() } })).unwrap();
        crate::commands::from_window(app, "taskproxy", "get_project_data", args).await.unwrap();
        get_state_data::<ProjectData>(app).unwrap().id
    }

    /// `git.commitMessage` adds its line to the selected repo's message, for every screen, and only once.
    #[tokio::test]
    async fn a_plugins_commit_line_reaches_the_message_once() {
        let dir = tempfile::tempdir().unwrap();
        let (app, host) = crate::app::tests::test_app(&dir.path().join("data"));
        let id = open_project(&app, dir.path()).await;
        let args = crate::commands::Args::new(json!({ "id": id, "patch": { "set": { "_gitCommitMessages": { "": "Fix the login" } } }, "screen": "test" })).unwrap();
        crate::commands::from_window(&app, "taskproxy", "patch_project_data", args).await.unwrap();
        assert_eq!(add_commit_line(&app, " Fixes #12 ").await.unwrap(), "Added to the commit message.");
        assert_eq!(add_commit_line(&app, "Fixes #12").await.unwrap(), "The commit message already has that line.");
        assert!(add_commit_line(&app, "two\nlines").await.is_err());
        let data = get_state_data::<ProjectData>(&app).unwrap().data;
        assert_eq!(data["_gitCommitMessages"], json!({ "": "Fix the login\nFixes #12" }));
        let changed: Vec<Value> = host.events.lock().unwrap().iter().filter(|(name, _, _)| name == "data-changed").map(|(_, payload, _)| payload.clone()).collect();
        let last = changed.last().unwrap();
        assert_eq!((last["screen"].as_str(), last["set"]["_gitCommitMessages"][""].as_str()), (Some("plugin"), Some("Fix the login\nFixes #12")));
    }

    /// Notes are asked for a repo of the project, with its branch, and a repo it doesn't have is refused.
    #[tokio::test]
    async fn file_notes_are_asked_with_the_repo_branch_and_path() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
        open_project(&app, dir.path()).await;
        git2::Repository::open(dir.path().join("repo")).unwrap().set_head("refs/heads/feature").unwrap();
        let answer = plugin_file_notes(app.clone(), String::new(), String::from("src\\main.rs")).await.unwrap();
        assert_eq!(answer, json!({ "input": { "repo": "", "branch": "feature", "path": "src/main.rs" }, "notes": [] }));
        assert!(plugin_file_notes(app.clone(), String::from("../other"), String::from("a")).await.is_err());
    }

    /// A call for Git Across Repos runs in the project it names, not the open one: its repo's branch, its own values,
    /// and only when that project is set up for the plugin. A plugin that doesn't contribute `pullRequests` is never
    /// asked to open one.
    #[tokio::test]
    async fn a_plugin_call_in_another_project_sees_that_projects_branch_and_values() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
        open_project(&app, dir.path()).await;
        let other = dir.path().join("other");
        git2::Repository::init(&other).unwrap().set_head("refs/heads/feature-b").unwrap();
        let mut manifest: Value = serde_json::from_str(runtime::tests::TEST_MANIFEST).unwrap();
        manifest["id"] = json!("scoped-test");
        let registry = registry(&app).unwrap();
        registry.install(&manifest.to_string(), runtime::tests::TEST_WASM, false).unwrap();
        let values = Arc::new(HashMap::from([
            (String::from("test_site"), json!("b-site")),
            (String::from("test_token"), json!("b-token")),
        ]));
        let scope = Scope { root: other.clone(), repo: String::new(), values: values.clone() };
        let call = |op: &str| json!({ "page": "home", "pageParams": {}, "action": "call", "params": { "op": op, "key": "test_site" } });
        let shown = |answer: Value| answer["ui"]["text"].as_str().unwrap_or_default().to_string();
        let branch = run_in(&app, "scoped-test", "action", call("branch"), Some(scope.clone())).await.unwrap();
        assert_eq!(shown(branch), "ok: \"feature-b\"");
        let site = run_in(&app, "scoped-test", "action", call("var"), Some(scope.clone())).await.unwrap();
        assert_eq!(shown(site), "ok: \"b-site\"");
        // The open project has no values for it, so it isn't set up there
        assert!(run(&app, "scoped-test", "action", call("branch")).await.unwrap_err().contains("is not set up"));
        let bare = Scope { values: Arc::default(), ..scope };
        assert!(run_in(&app, "scoped-test", "action", call("branch"), Some(bare)).await.unwrap_err().contains("is not set up"));
        let refused = open_pull_in(&app, "scoped-test", &other, "", Some(values), json!({ "branch": "feature-b" })).await;
        assert_eq!(refused.unwrap_err(), "Test Plugin doesn't open pull requests.");
        assert!(open_pull_in(&app, "scoped-test", &other, "../up", None, json!({})).await.is_err());
    }
}

// (Of what recordings use, built with test-support)
#[cfg(all(test, feature = "test-support"))]
mod shown_tests {
    use super::*;

    /// A recording's plugins are listed as set up, and their screens, answers, cards and catalog are what they were
    /// given, without a plugin installed or run.
    #[tokio::test]
    async fn plugins_shown_for_a_recording_are_listed_drawn_and_answered_without_running() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        let manifest: Value = serde_json::from_str(include_str!("../../tests/fixtures/plugins/test/plugin.json")).unwrap();
        show_plugins(
            &app,
            vec![manifest],
            Box::new(|id, page, params| json!({ "drawn": format!("{id}:{page}"), "params": params })),
            Box::new(|id, request| json!({ "answered": id, "action": request["action"] })),
            Box::new(|_| vec![json!({ "title": "PROJ-1" })]),
            json!([{ "id": "test", "name": "Test Plugin", "version": "2.0.0", "permissions": { "hosts": [] }, "manifest": "", "manifestSignature": "", "wasm": "", "wasmSignature": "" }]),
        )
        .unwrap();
        let list = plugin_list(app.clone()).await.unwrap();
        assert_eq!((list.len(), list[0].id.as_str(), list[0].configured), (1, "test", true));
        let params = Map::from_iter([(String::from("key"), json!("PROJ-1"))]);
        assert_eq!(plugin_render(app.clone(), "test".into(), "issue".into(), Some(params)).await.unwrap(), json!({ "drawn": "test:issue", "params": { "key": "PROJ-1" } }));
        assert_eq!(plugin_action(app.clone(), "test".into(), json!({ "action": "open" })).await.unwrap(), json!({ "answered": "test", "action": "open" }));
        assert_eq!(plugin_branch_info(app.clone()).await.unwrap(), vec![json!({ "title": "PROJ-1" })]);
        assert_eq!(plugin_catalog(app.clone()).await.unwrap()[0].version, "2.0.0");
        // Its settings are read with its manifest, though it isn't installed
        assert!(plugin_settings(app.clone(), "test".into()).await.is_ok());
    }

    /// A recording's plugin that contributes `gitFileNotes` gives its notes about a file as its answer to
    /// `{ "fileNotes": input }`, and one that doesn't is never asked: the notes were left out of recordings.
    #[tokio::test]
    async fn plugins_shown_for_a_recording_give_their_notes_about_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
        super::tests::open_project(&app, dir.path()).await;
        git2::Repository::open(dir.path().join("repo")).unwrap().set_head("refs/heads/feature").unwrap();
        let fixture: Value = serde_json::from_str(include_str!("../../tests/fixtures/plugins/test/plugin.json")).unwrap();
        let mut notes = fixture.clone();
        notes["id"] = json!("notes");
        notes["contributes"] = json!(["gitFileNotes"]);
        show_plugins(
            &app,
            vec![notes, fixture.clone()],
            Box::new(|_, _, _| Value::Null),
            Box::new(|id, request| match request["fileNotes"]["path"].as_str() {
                Some(path) => json!({ "type": "text", "text": format!("{id} on {path}") }),
                None => Value::Null,
            }),
            Box::new(|_| Vec::new()),
            json!([]),
        )
        .unwrap();
        let answer = plugin_file_notes(app.clone(), String::new(), String::from("src/main.rs")).await.unwrap();
        assert_eq!(answer["input"], json!({ "repo": "", "branch": "feature", "path": "src/main.rs" }));
        assert_eq!(answer["notes"], json!([{ "id": "notes", "name": fixture["name"], "card": { "type": "text", "text": "notes on src/main.rs" } }]));
    }
}
