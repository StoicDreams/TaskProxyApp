//! What the native app's shell (its nav and header) shows, read from the services' state. The shell changes things
//! by sending commands (`commands::from_window`) or through the webview, never by changing this state itself.

pub use crate::services::projects::PROJECT_SWITCHED;
use crate::prelude::*;

/// A saved project, as the project picker lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectEntry {
    pub name: String,
    pub path: String,
}

/// A link in the open project's navigation.
#[derive(Clone, Debug, PartialEq)]
pub struct NavLink {
    pub name: String,
    pub icon: String,
    /// The page's route, or None for a folder of links.
    pub url: Option<String>,
    pub children: Vec<NavLink>,
}

/// The project open in the app.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenProject {
    /// The id the services know it by, as runs name their project.
    pub id: String,
    pub name: String,
    pub path: String,
    pub navigation: Vec<NavLink>,
}

/// The emoji an icon named `emoji-{shortcode}` shows (`red_circle`), as Web UI's `webui-emoji` draws it.
pub fn emoji(shortcode: &str) -> Option<&'static str> {
    ::emojis::get_by_shortcode(shortcode).map(|e| e.as_str())
}

/// A new page's id: a random UUID (version 4), as the web app makes one.
pub fn new_page_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// This year, on this computer's clock (for the copyright).
pub fn current_year() -> i32 {
    use chrono::Datelike;
    crate::clock::now().year()
}

/// A new security key, as Settings generates one: five groups of four characters, each drawn at random by the
/// system, of letters, digits and symbols. Fails when the system can't give randomness, rather than make a key of
/// zeros.
pub fn new_security_key() -> Result<String, String> {
    use ring::rand::SecureRandom;
    let random = ring::rand::SystemRandom::new();
    security_key_from(|bytes| random.fill(bytes).is_ok())
}

/// A security key from `fill`, which fills its bytes at random and says whether it could.
fn security_key_from(mut fill: impl FnMut(&mut [u8]) -> bool) -> Result<String, String> {
    const CHARSET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789!@#$%^&*-_=+?~";
    let mut groups = Vec::new();
    for _ in 0..5 {
        let mut bytes = [0u8; 16];
        if !fill(&mut bytes) {
            return Err(String::from("This computer couldn't give a random key. Type one instead."));
        }
        let group: String = bytes
            .chunks(4)
            .map(|chunk| CHARSET[(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as usize) % CHARSET.len()] as char)
            .collect();
        groups.push(group);
    }
    Ok(groups.join(" "))
}

/// The saved projects, sorted by name as the app keeps them.
pub fn projects(app: &AppCtx) -> Vec<ProjectEntry> {
    app.try_state::<SharedProjects>()
        .and_then(|projects| projects.lock().ok().map(|list| list.clone()))
        .unwrap_or_default()
        .into_iter()
        .map(|project| ProjectEntry {
            name: project.name,
            path: project.path,
        })
        .collect()
}

fn links(items: &[ProjectNavItem]) -> Vec<NavLink> {
    items
        .iter()
        .map(|item| NavLink {
            name: item.name.clone(),
            icon: item.icon.clone(),
            url: item.url.clone().filter(|url| !url.trim().is_empty()),
            children: links(item.children.as_deref().unwrap_or_default()),
        })
        .collect()
}

/// The open project's folder, as `open_project` gives it, without reading its navigation or the saved projects: for
/// what looks every frame.
pub fn open_project_path(app: &AppCtx) -> Option<String> {
    let project = app.try_state::<CurrentProject>()?.lock().ok()?;
    (!project.id.is_empty() && !project.path.is_empty()).then(|| project.path.clone())
}

/// The open project, or None when none is.
pub fn open_project(app: &AppCtx) -> Option<OpenProject> {
    let (id, path, navigation) = {
        let project = app.try_state::<CurrentProject>()?.lock().ok()?;
        if project.id.is_empty() || project.path.is_empty() {
            return None;
        }
        (
            project.id.clone(),
            project.path.clone(),
            links(&project.navigation),
        )
    };
    let name = projects(app)
        .into_iter()
        .find(|entry| entry.path.replace('\\', "/") == path.replace('\\', "/"))
        .map(|entry| entry.name)
        .unwrap_or_else(|| {
            Path::new(&path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone())
        });
    Some(OpenProject {
        id,
        name,
        path,
        navigation,
    })
}

/// What a save made for one project says when another is open by then.
pub const ANOTHER_PROJECT: &str = "Another project was opened first, so the change wasn't saved. Open the project again to make it there.";

/// Refuses a change a remote browser's screen (`AppCtx::for_browser`) makes here directly, not as a command, unless
/// its browser is approved now and may edit (the Work level, as `patch_project_data` needs to change the navigation),
/// and logs it as that browser's. This computer's own screens pass. `what` names the change in the log.
fn require_browser_may_edit(app: &AppCtx, what: &str) -> Result<(), String> {
    use crate::remote::browsers::Level;
    let Some(key) = app.browser_key() else {
        return Ok(());
    };
    let Some(caller) = crate::remote::screens::approved_caller(app, key) else {
        return Err(String::from("This browser is no longer approved, or Remote Connections is off."));
    };
    let allowed = if caller.level >= Level::Work {
        Ok(())
    } else {
        Err(format!("This browser can't do that. Raise it to {:?} in Task Proxy's settings on the computer.", Level::Work))
    };
    app.state::<crate::remote::Remote>().record(&caller.key, &caller.name, what, allowed.clone());
    allowed
}

/// Saves project `expected`'s navigation, as the Navigation Manager's Save does: kept as the project's, and written to
/// its `.taskproxy/Navigation.json` (refused, as the web save is, when the file changed underneath). Refused
/// (`ANOTHER_PROJECT`) when another project is open by then, checked under the project's lock, so a change made in one
/// never lands in another (2026-12-09). From a remote browser's screen, only a browser that may edit.
pub async fn save_navigation(app: &AppCtx, expected: &str, navigation: &[NavLink]) -> Result<String, String> {
    fn item(link: &NavLink) -> crate::datatypes::ProjectNavItem {
        crate::datatypes::ProjectNavItem {
            name: link.name.clone(),
            icon: link.icon.clone(),
            url: link.url.clone(),
            children: if link.url.is_some() { None } else { Some(link.children.iter().map(item).collect()) },
        }
    }
    save_navigation_items(app, expected, navigation.iter().map(item).collect()).await
}

/// Makes `items` project `expected`'s navigation and saves the project, once every save of it begun before has been
/// written (so an older copy of the project never lands after this one).
async fn save_navigation_items(app: &AppCtx, expected: &str, items: Vec<crate::datatypes::ProjectNavItem>) -> Result<String, String> {
    require_browser_may_edit(app, "save_navigation")?;
    crate::appdata::in_project_save_order(app, expected, async {
        let data = {
            let state = app.try_state::<CurrentProject>().ok_or_else(|| String::from("No project is open."))?;
            let mut project = state.lock().map_err(|err| err.to_string())?;
            if project.id.is_empty() {
                return Err(String::from("No project is open."));
            }
            if project.id != expected {
                return Err(String::from(ANOTHER_PROJECT));
            }
            project.navigation = items;
            project.clone()
        };
        crate::services::projects::persist_project_data(data, app).await
    })
    .await
}

/// The open project's markdown files (what Settings' Import offers), by their paths in it.
pub fn project_docs(app: &AppCtx) -> Vec<String> {
    app.try_state::<CurrentProject>()
        .and_then(|p| p.lock().ok().map(|p| p.docs.clone()))
        .unwrap_or_default()
        .into_iter()
        .map(|d| d.replace('\\', "/"))
        .collect()
}

/// Saves project `expected`'s navigation as an import gave it (JSON, as the web app keeps it), refused as
/// `save_navigation` is when another project is open by then, or from a browser that may not edit.
pub async fn save_navigation_value(app: &AppCtx, expected: &str, navigation: Value) -> Result<String, String> {
    let items: Vec<crate::datatypes::ProjectNavItem> = serde_json::from_value(navigation).map_err(|err| err.to_string())?;
    save_navigation_items(app, expected, items).await
}

/// The open project's navigation as the web app keeps it (JSON), for an import to add to.
pub fn navigation_value(app: &AppCtx) -> Value {
    app.try_state::<CurrentProject>()
        .and_then(|p| p.lock().ok().map(|p| serde_json::to_value(&p.navigation).unwrap_or(Value::Null)))
        .unwrap_or(Value::Null)
}

/// What a refusal to run in a protected environment starts with: a screen asks, then sends it again confirmed.
pub const PROTECTED: &str = crate::services::page_scripts::PROTECTED;

/// The language of a page's script block, and the variables a block in it uses, as the services fill them.
pub use crate::services::page_scripts::{ScriptLanguage, script_variables};

/// A PowerShell script translated to Proxy Terminal's language, or each problem with its line.
pub use crate::services::ai::CLAUDE_SIGNED_OUT;
pub use crate::services::script_shell::to_proxy;

/// What would run a PowerShell script in the open project, as `RunInfo::shell` names what ran one: "PowerShell",
/// "Windows PowerShell" or "Proxy Terminal", by Settings and what's installed. `file` is a saved script's path. Looks
/// for PowerShell, which starts programs: call it off the window's thread.
pub fn script_shell(app: &AppCtx, text: &str, file: Option<&str>) -> &'static str {
    use crate::services::script_shell::{Choice, SETTINGS_KEY, would_run};
    let project = open_project_path(app).unwrap_or_default();
    would_run(crate::os::of(app).as_ref(), Choice::from_value(&app_value(app, SETTINGS_KEY)), text, file, Path::new(&project))
}

/// The open project's active environment when it's marked protected (running a script or request there asks
/// first): its name.
pub fn protected_environment(app: &AppCtx) -> Option<String> {
    let project = app.try_state::<CurrentProject>()?.lock().ok()?;
    crate::services::page_scripts::protected_environment(&project.data)
}

/// The open project's folder and the branch checked out in its selected repo (else its first). Reads git: call it
/// off the window's thread.
pub fn checked_out_branch(app: &AppCtx) -> Option<(String, String)> {
    crate::plugins::commands::checked_out_branch(app)
}

/// The terminal a commit's Run Before Commit script runs in.
pub const BEFORE_COMMIT_TERMINAL: &str = crate::services::commit_queue::BEFORE_COMMIT_TERMINAL;

/// App data saying whether time logged to a ticket lowers its remaining estimate (true when not set).
pub const LOWER_REMAINING_KEY: &str = crate::plugins::commands::LOWER_REMAINING_KEY;

/// Whether the open project is trusted to run its own scripts (in `app-trusted-projects`).
pub fn open_project_trusted(app: &AppCtx) -> bool {
    // (Only its folder: screens ask every frame, and the whole project's navigation and the saved list aren't needed)
    let Some(path) = open_project_path(app) else {
        return false;
    };
    // (As running a script judges it, read in place rather than the list copied)
    app.try_state::<SharedAppData>()
        .and_then(|data| data.lock().ok().map(|data| crate::services::page_scripts::is_trusted(&data.data, &path)))
        .unwrap_or(false)
}

/// A value kept in the open project's data, such as Files' open tabs (`_explorer`) or drafts (`_fileDrafts`), with
/// the project's id. None when no project is open.
pub fn project_value(app: &AppCtx, key: &str) -> Option<(String, Value)> {
    let project = app.try_state::<CurrentProject>()?.lock().ok()?;
    if project.id.is_empty() {
        return None;
    }
    let value = project.data.get(key).cloned().unwrap_or(Value::Null);
    let value = match app.browser_key() {
        Some(_) => browser_project_values(app, &project, [(key.to_string(), value)].into()).remove(key).unwrap_or(Value::Null),
        None => value,
    };
    Some((project.id.clone(), value))
}

/// Project values as a remote browser is sent them: its secret variables (and global ones, and the tokens) hidden,
/// in its values and its environments'.
fn browser_project_values(app: &AppCtx, project: &ProjectData, values: HashMap<String, Value>) -> HashMap<String, Value> {
    let mut only = project.clone();
    only.data = values;
    crate::services::secrets::redact_project_data(&only, &app_variables(app)).data
}

/// App data's values as a remote browser is sent them: every global variable's hidden.
fn browser_app_values(data: &TaskProxyData) -> HashMap<String, Value> {
    crate::services::secrets::redact_app_data(data).data
}

/// A value kept in the app's data, such as which projects are trusted (`app-trusted-projects`). A remote browser's
/// screen (`AppCtx::for_browser`) reads a global variable's as hidden, as a browser is sent it.
pub fn app_value(app: &AppCtx, key: &str) -> Value {
    app.try_state::<SharedAppData>()
        .and_then(|data| {
            data.lock().ok().and_then(|data| {
                let value = data.data.get(key).cloned()?;
                match app.browser_key() {
                    Some(_) if !crate::services::secrets::is_app_key(key) => Some(crate::services::secrets::marker()),
                    _ => Some(value),
                }
            })
        })
        .unwrap_or(Value::Null)
}

/// The instructions Task Proxy always sends for an AI instruction block, before anything typed: `shared`, what Task
/// Proxy is, and each integration's own (`git`, `review`, `pages`, `scripts`, `files`, `markdown`). None for another.
pub fn ai_built_in(block: &str) -> Option<&'static str> {
    if block == "shared" {
        return Some(crate::services::ai::TASK_PROXY_CONTEXT);
    }
    crate::services::ai::INTEGRATIONS.iter().find(|(name, _)| *name == block).map(|(_, text)| *text)
}

fn has_text(text: &Value) -> bool {
    text.as_str().is_some_and(|text| !text.trim().is_empty())
}

fn project_ai(app: &AppCtx) -> Value {
    project_value(app, "_ai").map(|(_, ai)| ai).unwrap_or(Value::Null)
}

/// Whether an AI integration (`git`, `pages`, `plugins`, ...) is turned on in Settings' Use AI For
/// (`app-ai-integrations`).
pub fn ai_is_on(app: &AppCtx, integration: &str) -> bool {
    app_value(app, "app-ai-integrations")[integration].as_bool().unwrap_or(false)
}

/// The instructions sent after the built-in ones: the shared ones, then the integration's. For each, the project's own
/// (`_ai.instructions`) are used when it has any, in place of the global ones (`app-ai-instructions`).
pub fn ai_instructions_for(app: &AppCtx, integration: &str) -> Vec<String> {
    let global = app_value(app, "app-ai-instructions");
    let project = project_ai(app)["instructions"].clone();
    ["shared", integration]
        .iter()
        .filter_map(|block| {
            let text = if has_text(&project[block]) { &project[block] } else { &global[block] };
            has_text(text).then(|| text.as_str().unwrap_or_default().to_string())
        })
        .collect()
}

/// The model an integration starts on, as `{provider, model}`: the project's for it, the project's default, then the
/// same globally (`_ai.models`, `app-ai-models`).
pub fn ai_default_model(app: &AppCtx, integration: &str) -> Option<Value> {
    let global = app_value(app, "app-ai-models");
    let project = project_ai(app)["models"].clone();
    [&project[integration], &project["default"], &global[integration], &global["default"]]
        .into_iter()
        .find(|model| has_text(&model["provider"]) && has_text(&model["model"]))
        .cloned()
}

/// The values of the open project's variables and of the global ones, as `variable_names::find` looks a variable up in
/// them: each scope's only while it's switched on, the global ones always with the scopes' switches (so the page's
/// switch is still seen with global variables switched off).
pub fn variable_values(app: &AppCtx) -> (HashMap<String, Value>, HashMap<String, Value>) {
    use crate::services::variable_names::{GLOBAL_ON, PROJECT_ON, SCOPE_SWITCHES, scope_on};
    let browser = app.browser_key().is_some();
    let all = app.try_state::<SharedAppData>().and_then(|d| d.lock().ok().map(|d| if browser { browser_app_values(&d) } else { d.data.clone() })).unwrap_or_default();
    let project = scope_on(&all, PROJECT_ON)
        .then(|| {
            app.try_state::<CurrentProject>().and_then(|p| {
                p.lock().ok().filter(|p| !p.id.is_empty()).map(|p| if browser { browser_project_values(app, &p, p.data.clone()) } else { p.data.clone() })
            })
        })
        .flatten()
        .unwrap_or_default();
    let global = if scope_on(&all, GLOBAL_ON) { all } else { all.into_iter().filter(|(k, _)| SCOPE_SWITCHES.contains(&k.as_str())).collect() };
    (project, global)
}

/// The names of the open project's variables and of the global ones that a setting can name (each once, sorted; not
/// the app's own keys or the project's `_` settings), for a picker.
pub fn variable_names(app: &AppCtx) -> Vec<String> {
    let (project, global) = variable_values(app);
    let mut names: Vec<String> = project.keys().chain(global.keys()).filter(|k| !k.starts_with('_') && !crate::services::secrets::is_app_key(k)).cloned().collect();
    names.sort();
    names.dedup();
    names
}

/// The page the open project was last left on (its `currentPage`).
pub fn project_page(app: &AppCtx) -> Option<String> {
    let project = app.try_state::<CurrentProject>()?.lock().ok()?;
    (!project.id.is_empty()).then(|| project.current_page.clone())
}

/// Where the local file server answers (with its token), for a native screen's preview of a project's file.
pub fn file_server_base() -> Option<String> {
    crate::services::file_server::get_file_server_base().ok()
}

/// Whether the app's data has been read (or begun anew), so what it holds is the user's, not the defaults.
pub fn app_data_loaded(app: &AppCtx) -> bool {
    app.try_state::<SharedAppData>().and_then(|d| d.lock().ok().map(|d| d.is_saved)).unwrap_or(false)
}

/// The open project's variable definitions (`key|type|default`, as `.taskproxy/Variables.json` keeps them), with
/// the project's id. None when no project is open.
pub fn project_variables(app: &AppCtx) -> Option<(String, Vec<String>)> {
    let project = app.try_state::<CurrentProject>()?.lock().ok()?;
    if project.id.is_empty() {
        return None;
    }
    Some((project.id.clone(), project.variables.clone()))
}

/// The global variable definitions (`key|type|default`).
pub fn app_variables(app: &AppCtx) -> Vec<String> {
    app.try_state::<SharedAppData>()
        .and_then(|data| data.lock().ok().map(|data| data.variables.clone()))
        .unwrap_or_default()
}

/// One of a saved project's images that could be its icon (`project` its path), as bytes: for a favorite's image,
/// checked as the file server checks one (`project_icons::is_icon_image`: inside the project, an image, small).
pub fn saved_project_image(app: &AppCtx, project: &str, path: &str) -> Result<Vec<u8>, String> {
    let root = projects(app)
        .into_iter()
        .find(|p| p.path == project)
        .map(|p| std::path::PathBuf::from(p.path))
        .ok_or_else(|| String::from("That project isn't saved."))?;
    if !crate::services::project_icons::is_icon_image(&root, path) {
        return Err(format!("'{path}' isn't an image of the project that can be its icon."));
    }
    std::fs::read(root.join(path)).map_err(|err| err.to_string())
}

/// A file of the open project's size and last change, to see whether it changed since it was read. Checked as
/// `project_file_bytes` is.
pub fn project_file_stamp(app: &AppCtx, path: &str) -> Result<(u64, Option<std::time::SystemTime>), String> {
    let root = {
        let project = app
            .try_state::<CurrentProject>()
            .ok_or_else(|| String::from("No project is open."))?
            .lock()
            .map_err(|err| format!("State failure: {err}"))?;
        if project.path.is_empty() {
            return Err(String::from("No project is open."));
        }
        PathBuf::from(&project.path)
    };
    crate::services::explorer::stamp(&root, path)
}

/// Says which of the project's files the Files screen with event listener `screen` has open, so it's told
/// (`open-files-changed`) when one changes. None: the screen has gone.
pub fn watch_open_files(app: &AppCtx, screen: u64, files: Vec<String>) {
    crate::services::project_watch::set_open_files(app, screen, files);
}

/// Says which of the open project's repos the Git Controller with event listener `screen` shows, so it's told
/// (`git-head-changed`) when another branch or commit is checked out there, by anything. None: the screen has gone.
pub fn watch_shown_repo(app: &AppCtx, screen: u64, repo: Option<&str>) {
    let shown = repo.and_then(|repo| {
        let project = app.try_state::<CurrentProject>()?;
        let folder = crate::services::git_controller::get_repo_path(&project, repo).ok()?;
        Some((folder, repo.to_string()))
    });
    crate::services::project_watch::set_shown_repo(app, screen, shown);
}

/// Where the open project's file or folder at `path` is on this computer, for dragging it into another app. Checked as
/// Files' commands are: inside the project, never through a link out of it.
pub fn project_file_path(app: &AppCtx, path: &str) -> Option<PathBuf> {
    let root = PathBuf::from(open_project_path(app)?);
    crate::services::explorer::entry_at(&root, path).ok()
}

/// A file of the open project whole, as bytes, when it's no larger than `most`: for a native screen's preview of an
/// image. Checked as Files' commands are: a path inside the project, never through a link out of it.
pub fn project_file_bytes(app: &AppCtx, path: &str, most: u64) -> Result<Vec<u8>, String> {
    let root = {
        let project = app
            .try_state::<CurrentProject>()
            .ok_or_else(|| String::from("No project is open."))?
            .lock()
            .map_err(|err| format!("State failure: {err}"))?;
        if project.path.is_empty() {
            return Err(String::from("No project is open."));
        }
        PathBuf::from(&project.path)
    };
    crate::services::explorer::read_bytes(&root, path, most)
}

/// The open project's file at `path`, open to read whatever its size, checked as `project_file_bytes` is.
pub fn project_file_open(app: &AppCtx, path: &str) -> Result<std::fs::File, String> {
    let root = {
        let project = app
            .try_state::<CurrentProject>()
            .ok_or_else(|| String::from("No project is open."))?
            .lock()
            .map_err(|err| format!("State failure: {err}"))?;
        if project.path.is_empty() {
            return Err(String::from("No project is open."));
        }
        PathBuf::from(&project.path)
    };
    crate::services::explorer::open_to_read(&root, path)
}

/// What another crate's tests set up in the app's state, without saving it (saving reads the OS keychain, which
/// tests never touch).
#[cfg(feature = "test-support")]
pub mod testing {
    /// The local file server's address, made up when it wasn't started, so a test sees what's shown from it.
    pub fn play_file_server() -> String {
        crate::services::file_server::play_base()
    }

    /// Sends `event` as the services send it, to every listener (a native screen's, a browser's), for a test.
    pub fn send_event(app: &crate::app::AppCtx, event: &str, payload: serde_json::Value) {
        crate::events::send(app, event, payload);
    }

    use super::*;

    /// Gives `app` a new played computer (`os::Played`: no programs, environment or network until given some) and
    /// returns it to script. An app in a test build already starts with one of its own; this is for a test that plays
    /// programs, downloads, the clipboard, the trash and the rest (see `os.rs`).
    pub fn play_computer(app: &AppCtx) -> crate::os::Played {
        crate::os::play(app)
    }

    /// Uses `key` as the security key for the whole process, so nothing it does reads or writes the OS keychain, and
    /// what it saves is encrypted with that key: for a process working only in a data folder of its own (the native
    /// app's recordings and snapshots), never the app.
    ///
    /// Every caller gets the same key, since it is the whole process's: tests that each set their own would change it
    /// under one another while they run at the same time.
    pub fn use_throwaway_key() {
        crate::appdata::use_memory_passphrase(crate::appdata::THROWAWAY_KEY);
    }

    /// Leaves the process with no security key, as on a first run, without the OS keychain being read (and never
    /// read again by this process): for a recording of the first run.
    pub fn forget_key() {
        crate::appdata::forget_memory_passphrase();
    }

    /// Starts a run of `terminal_id` in the open project that runs nothing (`script` shown as what it ran), for its
    /// output to be played with `play_output` and `play_end`: the native app's recordings, as the web capture plays a
    /// script's. Its project and run.
    pub fn play_run(app: &AppCtx, terminal_id: &str, script: &str) -> Result<(String, u64), String> {
        crate::services::runs::play(app, terminal_id, script)
    }

    /// A batch of a played run's output, sent to every screen as a script's is.
    pub fn play_output(app: &AppCtx, project_id: &str, terminal_id: &str, run: u64, data: &str) {
        crate::services::runs::output(app, project_id, terminal_id, run, data.to_string());
    }

    /// A played run ends with `code`.
    pub fn play_end(app: &AppCtx, project_id: &str, terminal_id: &str, run: u64, code: i32) {
        crate::services::runs::finished(app, project_id, terminal_id, run, Some(code));
    }

    /// Shows `list` (`list_processes`' form: `processes`, `cpuCount`, `cpu`, `memoryTotal`, `memoryUsed`, `portsRead`)
    /// in `app`'s Task Manager in place of the computer's processes, which `stop_process` then stops in it: for the
    /// native app's recordings, which must never show or stop the computer's.
    pub fn show_processes(app: &AppCtx, list: serde_json::Value) -> Result<(), String> {
        crate::services::task_manager::show_processes(app.state(), list)
    }

    /// Gives `results` (CI results by project path, and by `repo:<path>` for the open project's repos: `{ state:
    /// "success" | "running" | "failure", service, url }`) as
    /// every project's CI in `app`, in place of asking GitHub or GitLab: for the native app's recordings, which must
    /// never reach an outside service.
    pub fn show_ci(app: &AppCtx, results: serde_json::Value) -> Result<(), String> {
        crate::services::ci_status::show_ci(app.state(), results)
    }

    /// Lists `models` (their ids) for every AI provider in `app`, in place of asking its server (Ollama's on this
    /// computer included): for the native app's recordings.
    pub fn show_models(app: &AppCtx, models: &[&str]) -> Result<(), String> {
        crate::services::ai::show_models(app.state(), models)
    }

    /// Shows `shown` as Ollama and this computer in `app` from now on, in place of asking either: whether it's
    /// `installed` and `running`, its `version`, `models` (`ollama_models`' form), `loaded` (`ollama_loaded`'s) and
    /// `computer` (`{ memory, gpus: [{ name, memory, kind }] }`). Pulls then play their progress, and deletes and
    /// unloads change only what's shown: for the native app's recordings, which must never reach Ollama or show this
    /// computer.
    pub fn show_ollama(app: &AppCtx, shown: serde_json::Value) -> Result<(), String> {
        crate::services::ollama::show_as(app.state(), shown)
    }

    /// Plays MyFi (api.myfi.ws) for the whole process from now on, signed in as `name` or signed out: the account
    /// shown, a sign-in that shows its code and waits for `approve_myfi`, and Remote Connections turning on without
    /// registering. For the native app's recordings, which must never reach it.
    pub fn play_myfi(name: Option<&str>) {
        crate::services::myfi::play(name.map(|name| crate::services::myfi::MyFiAccount { id: 1, display_name: name.to_string() }));
    }

    /// Approves the played sign-in waiting, as `name`.
    pub fn approve_myfi(name: &str) {
        crate::services::myfi::approve_played(crate::services::myfi::MyFiAccount { id: 1, display_name: name.to_string() });
    }

    /// Names this computer `name` in Remote Connections, so a recording never shows the computer's own name.
    pub fn play_computer_name(app: &AppCtx, name: &str) -> Result<(), String> {
        crate::remote::service::play_name(app, name)
    }

    /// A browser named `name` asks this computer to connect, waiting for approval, as one would through MyFi.
    pub fn play_browser_asking(app: &AppCtx, name: &str) -> Result<(), String> {
        crate::remote::service::play_browser_asking(app, name)
    }

    /// Shows `manifests` (plugin.json files) as plugins installed and set up for every project, drawing `render(id,
    /// page, params)` and answering `action(id, request)` in place of running them, with `branch_cards(app)` for the
    /// Git Controller's branch now and `catalog` for the Plugins tab: for the native app's recordings, which never run a plugin or reach
    /// what it calls.
    pub fn show_plugins(
        app: &AppCtx,
        manifests: Vec<serde_json::Value>,
        render: impl Fn(&str, &str, &serde_json::Value) -> serde_json::Value + Send + Sync + 'static,
        action: impl Fn(&str, &serde_json::Value) -> serde_json::Value + Send + Sync + 'static,
        branch_cards: impl Fn(&AppCtx) -> Vec<serde_json::Value> + Send + Sync + 'static,
        catalog: serde_json::Value,
    ) -> Result<(), String> {
        crate::plugins::commands::show_plugins(app, manifests, Box::new(render), Box::new(action), Box::new(branch_cards), catalog)
    }

    /// Plays another of the account's computers, `name` (id `desktop_id`), in Remote Connections' Your Computers: it
    /// connects at once at `level` (`view`, `work` or `commit`), and `answer(cmd, args)` answers each command sent
    /// to it. Nothing reaches api.myfi.ws, the network, or the OS keychain: for tests and recordings.
    pub fn play_peer(
        app: &AppCtx,
        desktop_id: &str,
        name: &str,
        level: &str,
        answer: impl Fn(&str, &serde_json::Value) -> Result<serde_json::Value, String> + Send + Sync + 'static,
    ) -> Result<(), String> {
        let level = serde_json::from_value(serde_json::json!(level)).map_err(|err| err.to_string())?;
        crate::remote::peers::play(app, desktop_id, name, level, Arc::new(answer))
    }

    /// One of a played computer's events (such as `run-changed` or `terminal-data`), as its connection passes it on.
    pub fn play_peer_event(app: &AppCtx, desktop_id: &str, event: &str, payload: serde_json::Value) {
        crate::remote::peers::play_event(app, desktop_id, event, payload);
    }

    /// Shows a computer named `name` approved for sync in Settings, which syncs nothing: for recordings. Its key.
    /// Shows Remote Connections on, without registering this computer anywhere.
    pub fn play_remote_on(app: &AppCtx) -> Result<(), String> {
        crate::remote::service::play_on(app)
    }

    /// Reads Remote Connections' lists and the synced variables, as the app does at start.
    pub async fn load_remote(app: &AppCtx) {
        crate::remote::load(app.clone()).await;
    }

    pub fn play_sync_computer(app: &AppCtx, name: &str) -> Result<String, String> {
        crate::remote::variable_sync::play_computer(app, name)
    }

    /// Plays a change to the global variable `name` made on the computer `by` (`value`, or None to clear it), taken
    /// in as if sent from there. With `at_once` it was made without seeing this computer's value, so the two
    /// conflict and Variables asks which to keep. For recordings and tests; nothing reaches another computer.
    pub async fn play_sync_change(app: &AppCtx, by: &str, name: &str, value: Option<&str>, at_once: bool) -> Result<(), String> {
        crate::remote::variable_sync::play_global_change(app, by, name, value, at_once).await
    }

    /// Adds a project to the saved list, in memory only.
    pub fn remember_project(app: &AppCtx, name: &str, path: &str) {
        if let Ok(mut projects) = app.state::<SharedProjects>().lock() {
            projects.push(Project::new(name, path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A navigation saved for one project is refused when another is open by then, and changes nothing there
    /// (2026-12-09: a save made in one project landed in whichever was open when it ran).
    #[tokio::test]
    async fn a_navigation_saved_for_another_project_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = String::from("open-one");
            project.path = dir.path().join("repo").to_string_lossy().to_string();
        }
        let link = NavLink { name: String::from("Notes"), icon: String::from("file"), url: Some(String::from("/notes")), children: Vec::new() };
        let refused = save_navigation(&app, "made-in-another", std::slice::from_ref(&link)).await.unwrap_err();
        assert_eq!(refused, ANOTHER_PROJECT);
        let refused = save_navigation_value(&app, "made-in-another", serde_json::json!([{ "name": "Notes", "icon": "file", "url": "/notes" }])).await.unwrap_err();
        assert_eq!(refused, ANOTHER_PROJECT);
        assert!(app.state::<CurrentProject>().lock().unwrap().navigation.is_empty(), "the open project's navigation is as it was");
    }

    /// A remote browser's screen saves the navigation only when its browser may edit (the Work level), as a command
    /// changing it needs: at View it changed the project's navigation and its file, with no command to refuse.
    #[tokio::test]
    async fn a_browsers_screen_saves_the_navigation_only_when_its_browser_may_edit() {
        use crate::remote::browsers::Level;
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = String::from("open-one");
            project.path = repo.to_string_lossy().to_string();
            let mut store = app.state::<crate::remote::Remote>().store.lock().unwrap();
            store.enabled = true;
            store.approve("phone", "Firefox on Android", 1);
        }
        let screen = app.for_browser("phone");
        let link = NavLink { name: String::from("Notes"), icon: String::from("file"), url: Some(String::from("/notes")), children: Vec::new() };
        let value = serde_json::json!([{ "name": "Notes", "icon": "file", "url": "/notes" }]);
        let refused = save_navigation(&screen, "open-one", std::slice::from_ref(&link)).await.unwrap_err();
        assert!(refused.contains("Raise it to Work"), "{refused}");
        assert!(save_navigation_value(&screen, "open-one", value.clone()).await.unwrap_err().contains("Raise it to Work"));
        assert!(app.state::<CurrentProject>().lock().unwrap().navigation.is_empty(), "nothing changed");
        assert!(!repo.join(".taskproxy").exists(), "nothing written");
        let logged = app.state::<crate::remote::Remote>().log.lock().unwrap().latest();
        assert_eq!((logged[0].cmd.as_str(), logged[0].ok), ("save_navigation", false));
        // Raised to Work, it saves; removed, it can't
        app.state::<crate::remote::Remote>().store.lock().unwrap().set_level("phone", Level::Work).unwrap();
        save_navigation(&screen, "open-one", std::slice::from_ref(&link)).await.unwrap();
        assert_eq!(app.state::<CurrentProject>().lock().unwrap().navigation.len(), 1);
        app.state::<crate::remote::Remote>().store.lock().unwrap().remove("phone");
        assert!(save_navigation_value(&screen, "open-one", value).await.unwrap_err().contains("no longer approved"));
        // This computer's own screen is never asked
        save_navigation(&app, "open-one", &[]).await.unwrap();
    }

    #[test]
    fn a_saved_projects_image_is_read_only_when_it_could_be_its_icon() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join("img")).unwrap();
        std::fs::write(repo.join("img/logo.png"), b"\x89PNG\r\n\x1a\npixels").unwrap();
        std::fs::write(repo.join("notes.md"), "# private").unwrap();
        let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
        let path = repo.to_string_lossy().replace('\\', "/");
        assert!(saved_project_image(&app, &path, "img/logo.png").is_err(), "not a saved project yet");
        app.state::<SharedProjects>().lock().unwrap().push(Project::new("Repo", &path));
        assert_eq!(saved_project_image(&app, &path, "img/logo.png").unwrap(), b"\x89PNG\r\n\x1a\npixels");
        assert!(saved_project_image(&app, &path, "notes.md").is_err(), "not an image");
        assert!(saved_project_image(&app, &path, "../repo/img/logo.png").is_err(), "outside the project");
    }

    #[test]
    fn every_ai_block_has_its_built_in_instructions_and_nothing_else_does() {
        assert!(ai_built_in("shared").is_some_and(|text| text.contains("Task Proxy")));
        for block in ["git", "review", "pages", "scripts", "files", "markdown"] {
            assert!(ai_built_in(block).is_some_and(|text| !text.is_empty()), "{block}");
        }
        assert_eq!(ai_built_in("other"), None);
    }

    #[test]
    fn emoji_icons_are_found_by_their_shortcode() {
        assert_eq!(emoji("red_circle"), Some("🔴"));
        assert_eq!(emoji("no_such_emoji"), None);
    }

    #[test]
    fn a_new_security_key_is_five_groups_of_four_and_differs_each_time() {
        let key = new_security_key().unwrap();
        let groups: Vec<&str> = key.split(' ').collect();
        assert_eq!(groups.len(), 5);
        assert!(groups.iter().all(|g| g.chars().count() == 4));
        assert_ne!(key, new_security_key().unwrap());
    }

    /// Randomness that fails makes no key, never one of zeros.
    #[test]
    fn a_security_key_is_refused_when_randomness_fails() {
        let mut asked = 0;
        let made = security_key_from(|_| {
            asked += 1;
            asked < 3
        });
        assert!(made.is_err(), "{made:?}");
    }

    fn item(
        name: &str,
        url: Option<&str>,
        children: Option<Vec<ProjectNavItem>>,
    ) -> ProjectNavItem {
        ProjectNavItem {
            name: name.into(),
            icon: "page".into(),
            url: url.map(String::from),
            children,
        }
    }

    #[test]
    fn variable_definitions_are_read_for_the_open_project_and_globally() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        assert_eq!(project_variables(&app), None);
        app.state::<SharedAppData>().lock().unwrap().variables = vec!["token|secret|".into()];
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = "1".into();
            project.variables = vec!["name|text|Pat".into()];
        }
        assert_eq!(
            project_variables(&app),
            Some(("1".into(), vec!["name|text|Pat".into()]))
        );
        assert_eq!(app_variables(&app), vec!["token|secret|"]);
    }

    #[test]
    fn the_open_project_is_named_from_the_saved_list_with_its_navigation_nested() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        assert_eq!(open_project(&app), None);
        app.state::<SharedProjects>()
            .lock()
            .unwrap()
            .push(Project::new("Repo", "C:\\code\\repo"));
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = "1".into();
            project.path = "C:/code/repo".into();
            project.navigation = vec![
                item("Start", Some("/a"), None),
                item(
                    "Docs",
                    Some(" "),
                    Some(vec![item("Setup", Some("/b"), None)]),
                ),
            ];
        }
        assert_eq!(
            projects(&app),
            vec![ProjectEntry {
                name: "Repo".into(),
                path: "C:\\code\\repo".into()
            }]
        );
        let open = open_project(&app).unwrap();
        assert_eq!(
            (open.name.as_str(), open.path.as_str()),
            ("Repo", "C:/code/repo")
        );
        assert_eq!(open.navigation[0].url.as_deref(), Some("/a"));
        assert_eq!(open.navigation[1].url, None);
        assert_eq!(open.navigation[1].children[0].name, "Setup");
    }

    #[test]
    fn a_value_of_the_open_projects_data_is_read_with_its_id() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        assert_eq!(project_value(&app, "_explorer"), None);
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = "1".into();
            project
                .data
                .insert("_explorer".into(), serde_json::json!({ "active": "a.rs" }));
        }
        assert_eq!(
            project_value(&app, "_explorer"),
            Some((String::from("1"), serde_json::json!({ "active": "a.rs" })))
        );
        assert_eq!(
            project_value(&app, "_fileDrafts"),
            Some((String::from("1"), Value::Null))
        );
    }

    #[test]
    fn a_value_of_the_apps_data_is_read_or_null() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        assert_eq!(app_value(&app, "app-trusted-projects"), Value::Null);
        app.state::<SharedAppData>()
            .lock()
            .unwrap()
            .data
            .insert("app-trusted-projects".into(), serde_json::json!(["/repo"]));
        assert_eq!(
            app_value(&app, "app-trusted-projects"),
            serde_json::json!(["/repo"])
        );
    }

    #[test]
    fn a_project_missing_from_the_saved_list_is_named_by_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = "1".into();
            project.path = "/home/me/tools".into();
        }
        assert_eq!(open_project(&app).unwrap().name, "tools");
    }
}
