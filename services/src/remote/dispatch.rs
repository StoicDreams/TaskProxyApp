//! What a remote browser may send: the level each command needs, from `commands::COMMANDS`, and the checks the
//! commands make when a browser sends them.

use super::browsers::Level;
use crate::commands::{Access, Args, Sender};
use crate::prelude::*;
use crate::services::page_scripts;
use crate::services::runs;
use crate::services::secrets::{keeps_secrets, redact_project_data, secret_keys};
use crate::services::shared_data::DataPatch;

/// The browser sending a command.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Caller {
    /// Its public key, which is how the approved list knows it.
    pub key: String,
    pub name: String,
    pub level: Level,
}

/// App data a browser may never change: which projects may run scripts.
const DESKTOP_ONLY_KEYS: &[&str] = &[page_scripts::TRUSTED_PROJECTS];

/// Whether a browser at `level` may send `cmd`, and the level it needs.
pub(crate) fn allowed(level: Level, cmd: &str) -> Result<Level, String> {
    let needed = match crate::commands::access(cmd) {
        None => return Err(format!("Task Proxy has no command '{}'.", cmd)),
        Some(Access::Desktop) => return Err(String::from("Only the desktop can do that.")),
        Some(Access::Browser(needed)) => needed,
        Some(Access::BrowserOnly) => Level::View,
        // (Asked for by another computer, which `dispatch` checks is approved for sync, never at a level)
        Some(Access::Sync) => return Err(String::from("Only your other computers approved for sync can do that.")),
    };
    if level < needed {
        return Err(format!(
            "This browser can't do that. Raise it to {:?} in Task Proxy's settings on the computer.",
            needed
        ));
    }
    Ok(needed)
}

/// The most computers a command may have passed through (the protocol's `via`).
pub(crate) const MAX_VIA: usize = 3;

tokio::task_local! {
    /// The computers the command being handled passed through, so a command this computer sends another meanwhile
    /// (`client.rs`) carries them, with this computer's own key after them.
    static ORIGIN: Vec<String>;
}

/// The computers the command being handled on this task passed through, or none for the desktop's own.
pub(crate) fn origin() -> Vec<String> {
    ORIGIN.try_with(Vec::clone).unwrap_or_default()
}

/// Runs `work` as part of handling a command that passed through `via`.
pub(crate) async fn with_origin<F: Future>(via: Vec<String>, work: F) -> F::Output {
    ORIGIN.scope(via, work).await
}

/// Refuses a command that came back to this computer (its `via` holds `own`, this computer's key), or that passed
/// through more than 3 computers, so a command can never go round and round.
pub(crate) fn check_via(via: &[String], own: Option<&str>) -> Result<(), String> {
    if own.is_some_and(|own| via.iter().any(|key| key == own)) {
        return Err(String::from(
            "This command already passed through this computer, so it was refused: the computers' connections make a loop.",
        ));
    }
    if via.len() > MAX_VIA {
        return Err(format!(
            "This command passed through {} computers, more than the {} allowed, so it was refused.",
            via.len(),
            MAX_VIA
        ));
    }
    Ok(())
}

/// This computer's public key, when it has one.
pub(crate) fn own_key(app: &AppCtx) -> Option<String> {
    let remote = app.try_state::<super::Remote>()?;
    let mut store = remote.store.lock().ok()?;
    if store.unread {
        return None;
    }
    store.signing_key().ok().map(|key| key.public_key())
}

/// Runs a browser's command, if its level allows it and it didn't pass through this computer already (`via`). Why
/// it failed is sent with every secret known masked (`masked_error`).
pub(crate) async fn dispatch(
    app: &AppCtx,
    caller: &Caller,
    cmd: &str,
    args: Value,
    via: &[String],
) -> Result<Value, String> {
    dispatch_checked(app, caller, cmd, args, via).await.map_err(|err| masked_error(app, &err))
}

/// An error as a browser is sent it: every secret value known in it as `***`, as a run's output has them. Errors
/// quote what failed (an address a request was sent to with its values filled in, a command's line, what a server
/// answered), which is this computer's to read, not a browser's.
pub(crate) fn masked_error(app: &AppCtx, error: &str) -> String {
    crate::services::secrets::redact_text(error, &crate::services::secrets::known_values_now(app))
}

async fn dispatch_checked(
    app: &AppCtx,
    caller: &Caller,
    cmd: &str,
    args: Value,
    via: &[String],
) -> Result<Value, String> {
    if !via.is_empty() {
        check_via(via, own_key(app).as_deref())?;
    }
    // Sync is the one thing a computer may ask for at any level, when it is approved for sync here.
    if crate::commands::access(cmd) == Some(Access::Sync) {
        super::variable_sync::require_sync_computer(app, &caller.key)?;
    } else {
        allowed(caller.level, cmd)?;
    }
    let args = Args::new(args)?;
    with_origin(via.to_vec(), crate::commands::from_browser(app, caller, cmd, args)).await
}

/// The screen a change comes from. A browser's is kept apart from the window's, which ignores only its own changes.
pub(crate) fn screen(from: &Sender, a: &Args) -> Result<String, String> {
    let screen: Option<String> = a.get("screen")?;
    let Some(caller) = from.browser() else {
        return Ok(screen.unwrap_or_default());
    };
    Ok(format!(
        "remote:{}:{}",
        super::keys::browser_code(&caller.key).unwrap_or_default(),
        screen.unwrap_or_default()
    ))
}

fn lock<T>(state: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, String> {
    state
        .lock()
        .map_err(|err| format!("State failure: {}", err))
}

pub(crate) fn global_definitions(app: &AppCtx) -> Result<Vec<String>, String> {
    Ok(lock(app.state::<SharedAppData>())?.variables.clone())
}

/// Opens one of this computer's saved projects for a browser at Work, when it isn't the one open. Never a folder that
/// isn't a saved project: a browser names it.
pub(crate) async fn open_saved_project(app: &AppCtx, caller: &Caller, project: &Project) -> Result<(), String> {
    let same = |path: &str| crate::services::projects::project_id(path) == crate::services::projects::project_id(&project.path);
    if crate::shell_view::open_project_path(app).is_some_and(|open| same(&open)) {
        return Ok(());
    }
    if caller.level < Level::Work {
        return Err(String::from("This browser can't open another project. Raise it to Work in Task Proxy's settings on the computer."));
    }
    let saved = lock(app.state::<SharedProjects>())?.iter().find(|saved| same(&saved.path)).cloned();
    let saved = saved.ok_or_else(|| String::from("That folder isn't one of this computer's projects."))?;
    crate::services::projects::open_project(app, saved).await.map(|_| ())
}

/// The open project's data, redacted.
pub(crate) fn current_project(app: &AppCtx, project: Project) -> Result<ProjectData, String> {
    let current = lock(app.state::<CurrentProject>())?.clone();
    if current.id.is_empty() || crate::services::projects::project_id(&project.path) != current.id {
        return Err(String::from("Open that project on the computer first."));
    }
    Ok(redact_project_data(&current, &global_definitions(app)?))
}

/// Refuses to run a script in a project the desktop has not trusted.
pub(crate) fn require_trusted(app: &AppCtx, project: Option<&str>) -> Result<(), String> {
    let target = runs::run_target(
        app.state::<CurrentProject>(),
        app.state::<SharedProjects>(),
        project,
    )?;
    let state = app.state::<SharedAppData>();
    let app_data = lock(state)?;
    if page_scripts::is_trusted(&app_data.data, &target.project_path) {
        Ok(())
    } else {
        Err(format!(
            "Trust {} on the computer before running its scripts from here.",
            target.project_name
        ))
    }
}

/// The project's script file at `path`: a `.ps1` file inside it and outside `.git`.
fn script_file(app: &AppCtx, project: Option<&str>, path: &str) -> Result<PathBuf, String> {
    let target = runs::run_target(
        app.state::<CurrentProject>(),
        app.state::<SharedProjects>(),
        project,
    )?;
    let refused = || {
        format!(
            "Only the project's own script files can run from here, and {} isn't one.",
            path
        )
    };
    let relative = safe_relative_path(path).map_err(|_| refused())?;
    let root = PathBuf::from(&target.project_path);
    let file = root.join(&relative);
    let is_script = relative
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ps1"));
    if !is_script
        || targets_git_dir(&relative)
        || !file.is_file()
        || ensure_inside_root(&root, &file).is_err()
        || crate::common::reaches_git_dir(&root, &file)
    {
        return Err(refused());
    }
    Ok(file)
}

pub(crate) fn require_script_file(
    app: &AppCtx,
    project: Option<&str>,
    path: &str,
) -> Result<(), String> {
    script_file(app, project, path).map(|_| ())
}

/// Refuses a request that isn't one of the request blocks on the project's own pages: a browser sends only those.
pub(crate) async fn require_request_block(app: &AppCtx, request: &str) -> Result<(), String> {
    let root = PathBuf::from(lock(app.state::<CurrentProject>())?.path.clone());
    let request = request.to_string();
    let found = task::spawn_blocking(move || page_scripts::page_has_request_block(&root, &request)).await.map_err(|err| err.to_string())?;
    if found { Ok(()) } else { Err(String::from("Only the requests on the project's own pages can be sent from here.")) }
}

/// Refuses a query that isn't one of the query blocks on the project's own pages: a browser runs only those.
pub(crate) async fn require_query_block(app: &AppCtx, query: &str) -> Result<(), String> {
    let root = PathBuf::from(lock(app.state::<CurrentProject>())?.path.clone());
    let query = query.to_string();
    let found = task::spawn_blocking(move || page_scripts::page_has_query_block(&root, &query)).await.map_err(|err| err.to_string())?;
    if found { Ok(()) } else { Err(String::from("Only the queries on the project's own pages can be run from here.")) }
}

/// Refuses a script that isn't a block in `language` on one of the open project's pages.
pub(crate) async fn require_page_block(app: &AppCtx, script: &str, language: page_scripts::ScriptLanguage) -> Result<(), String> {
    let root = PathBuf::from(lock(app.state::<CurrentProject>())?.path.clone());
    let script = script.to_string();
    let found = task::spawn_blocking(move || page_scripts::page_has_block(&root, &script, language))
        .await
        .map_err(|err| err.to_string())?;
    if found {
        Ok(())
    } else {
        Err(String::from(
            "Only the scripts on the project's own pages can run from here.",
        ))
    }
}

fn names_desktop_only_key(patch: &DataPatch) -> bool {
    DESKTOP_ONLY_KEYS.iter().any(|key| {
        patch.set.contains_key(*key) || patch.remove.iter().any(|removed| removed == key)
    })
}

/// Values a browser may read but never change, since each says where something it can't read is sent: the server
/// the git token goes to, each installed plugin's server setting (where its sign-in goes), and the variable holding
/// the open project's team webhook (where its messages go).
fn guarded_names(app: &AppCtx) -> Result<Vec<String>, String> {
    let mut names = vec![crate::services::git_controller::PAT_HOST_KEY.to_string()];
    names.extend(crate::plugins::commands::server_variable_keys(app));
    let webhook = lock(app.state::<CurrentProject>())?
        .data
        .get(crate::services::team_notify::SETTINGS_KEY)
        .and_then(|settings| settings.get("webhook"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|webhook| !webhook.is_empty())
        .map(String::from);
    names.extend(webhook);
    Ok(names)
}

/// Whether a value a browser sends leaves what was there: the same value, or the secret marker, which keeps it.
fn kept(before: Option<&Value>, after: Option<&Value>) -> bool {
    after.is_some_and(crate::services::secrets::is_marker) || before == after
}

/// Refuses a patch changing one of the `guarded` values in `data`.
fn keeps_guarded(data: &HashMap<String, Value>, patch: &DataPatch, guarded: &[String]) -> Result<(), String> {
    for name in guarded {
        let changed = match patch.set.get(name) {
            Some(after) => !kept(data.get(name), Some(after)),
            None => patch.remove.contains(name) && data.contains_key(name),
        };
        if changed {
            return Err(guarded_refusal(name));
        }
    }
    Ok(())
}

fn guarded_refusal(name: &str) -> String {
    format!("Only the desktop can change {name}: it says where a sign-in or the team's messages are sent.")
}

/// Refuses a change to the project's environments that loosens them: a protected one turned off, renamed or removed,
/// or a guarded value changed in any of them (a new environment holding one is a change too, since switching to it
/// would use it).
fn keeps_environments(before: Option<&Value>, after: Option<&Value>, guarded: &[String]) -> Result<(), String> {
    let list = |value: Option<&Value>| value.and_then(Value::as_array).cloned().unwrap_or_default();
    let (before, after) = (list(before), list(after));
    let named = |list: &[Value], name: &str| list.iter().find(|env| env.get("name").and_then(Value::as_str) == Some(name)).cloned();
    let protected = |env: &Value| env.get("protected").and_then(Value::as_bool).unwrap_or(false);
    for env in before.iter().filter(|env| protected(env)) {
        let name = env.get("name").and_then(Value::as_str).unwrap_or_default();
        if !named(&after, name).is_some_and(|now| protected(&now)) {
            return Err(String::from("Only the desktop can turn off, rename or remove a protected environment."));
        }
    }
    let value_in = |env: &Option<Value>, key: &str| env.as_ref().and_then(|env| env.get("variables")).and_then(|vars| vars.get(key)).cloned();
    for env in after.iter().chain(before.iter()) {
        let name = env.get("name").and_then(Value::as_str).unwrap_or_default();
        let (was, now) = (named(&before, name), named(&after, name));
        for key in guarded {
            if !kept(value_in(&was, key).as_ref(), value_in(&now, key).as_ref()) && (now.is_some() || value_in(&was, key).is_some()) {
                return Err(guarded_refusal(key));
            }
        }
    }
    Ok(())
}

pub(crate) fn check_app_patch(app: &AppCtx, patch: &DataPatch) -> Result<(), String> {
    if names_desktop_only_key(patch) {
        return Err(String::from("Only the desktop can trust a project."));
    }
    let guarded = guarded_names(app)?;
    keeps_guarded(&lock(app.state::<SharedAppData>())?.data, patch, &guarded)?;
    if let Some(variables) = patch.fields.get("variables") {
        let after: Vec<String> =
            serde_json::from_value(variables.clone()).map_err(|err| err.to_string())?;
        let project = lock(app.state::<CurrentProject>())?.variables.clone();
        let before = global_definitions(app)?;
        keeps_secrets(
            &secret_keys(&project, &before),
            &secret_keys(&project, &after),
        )?;
    }
    Ok(())
}

pub(crate) fn check_project_patch(app: &AppCtx, patch: &DataPatch) -> Result<(), String> {
    // (The project's VPN is set up only on the desktop: where it connects and which ports it opens here)
    let vpn = crate::services::vpn::SETTINGS_KEY;
    if patch.set.contains_key(vpn) || patch.remove.iter().any(|removed| removed == vpn) {
        return Err(String::from("Only the desktop can change the project's VPN."));
    }
    // (Where the team's messages go, and whether they go)
    let notify = crate::services::team_notify::SETTINGS_KEY;
    if patch.set.contains_key(notify) || patch.remove.iter().any(|removed| removed == notify) {
        return Err(String::from("Only the desktop can change Team Notifications."));
    }
    let guarded = guarded_names(app)?;
    {
        let project = lock(app.state::<CurrentProject>())?;
        keeps_guarded(&project.data, patch, &guarded)?;
        let environments = "_environments";
        if patch.set.contains_key(environments) || patch.remove.iter().any(|removed| removed == environments) {
            keeps_environments(project.data.get(environments), patch.set.get(environments), &guarded)?;
        }
    }
    if let Some(variables) = patch.fields.get("variables") {
        let after: Vec<String> =
            serde_json::from_value(variables.clone()).map_err(|err| err.to_string())?;
        let before = lock(app.state::<CurrentProject>())?.variables.clone();
        let globals = global_definitions(app)?;
        keeps_secrets(
            &secret_keys(&before, &globals),
            &secret_keys(&after, &globals),
        )?;
    }
    Ok(())
}

/// A plugin's git actions need the Commit level, and links open in the browser rather than on the computer.
pub(crate) fn check_host_action(caller: &Caller, action: &Value) -> Result<(), String> {
    let kind = action.get("type").and_then(Value::as_str).unwrap_or("");
    if kind == "openUrl" {
        return Err(String::from("Open the link in this browser."));
    }
    // (Adding a line to a commit message is writing it, as Work may, not committing)
    if kind == "git.commitMessage" {
        return Ok(());
    }
    if kind.starts_with("git.") && caller.level < Level::Commit {
        return Err(String::from(
            "This browser can't change git. Raise it to Commit in Task Proxy's settings on the computer.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::COMMANDS;
    use serde_json::json;

    /// Every command a browser may send, and the level it needs.
    fn browser_commands() -> Vec<(&'static str, Level)> {
        COMMANDS
            .iter()
            .filter_map(|(name, access)| match access {
                Access::Browser(level) => Some((*name, *level)),
                Access::BrowserOnly => Some((*name, Level::View)),
                Access::Desktop | Access::Sync => None,
            })
            .collect()
    }

    fn desktop_only() -> Vec<&'static str> {
        COMMANDS
            .iter()
            .filter(|(_, access)| *access == Access::Desktop)
            .map(|(name, _)| *name)
            .collect()
    }

    #[test]
    fn every_command_at_every_level() {
        for (name, needed) in browser_commands() {
            for level in [Level::View, Level::Work, Level::Commit] {
                assert_eq!(
                    allowed(level, name).is_ok(),
                    level >= needed,
                    "{} at {:?}",
                    name,
                    level
                );
            }
        }
        for name in desktop_only() {
            for level in [Level::View, Level::Work, Level::Commit] {
                assert!(
                    allowed(level, name)
                        .unwrap_err()
                        .contains("Only the desktop"),
                    "{}",
                    name
                );
            }
        }
        assert!(allowed(Level::Commit, "no_such_command").is_err());
    }

    #[test]
    fn levels_are_what_the_plan_says() {
        let level = |name: &str| {
            browser_commands()
                .into_iter()
                .find(|(command, _)| *command == name)
                .unwrap()
                .1
        };
        for name in [
            "get_runs",
            "get_git_file_diff",
            "plugin_render",
            "get_run_output",
            "remote_projects",
            "list_processes",
            // Every approved browser may approve and remove browsers.
            "remote_browsers",
            "remote_browser_approve",
            "remote_browser_remove",
        ] {
            assert_eq!(level(name), Level::View, "{}", name);
        }
        for name in [
            "patch_project_data",
            "run_page_script",
            "run_favorite",
            "write_terminal_input",
            "stop_process",
            "plugin_action",
            "ai_models_for_peers",
            // It runs programs: each tool asked its version
            "setup_check",
        ] {
            assert_eq!(level(name), Level::Work, "{}", name);
        }
        for name in [
            "commit_enqueue",
            "git_push",
            "git_switch_branch",
            "git_stash",
            "git_restore_all",
        ] {
            assert_eq!(level(name), Level::Commit, "{}", name);
        }
        for name in [
            "set_securitykey",
            "install_update",
            "add_project",
            "plugin_install_folder",
            "myfi_sign_out",
            "remote_set_enabled",
            "remote_browser_level",
            "peer_list",
            "peer_connect",
            "peer_request",
            // Which variables sync, with which computers, and their values in a conflict.
            "sync_status",
            "sync_set",
            "sync_computer",
            "sync_resolve",
            "sync_link",
            "sync_now",
            // Trusting a project, as a patch naming the trusted list is refused to a browser.
            "trust_project",
            // Websites' logins, and their passwords.
            "site_logins",
            "site_login_save",
            "site_login_delete",
            "site_login_fill",
        ] {
            assert!(desktop_only().contains(&name), "{}", name);
        }
        // Synced values go only to computers approved for sync, never to a browser at any level.
        assert_eq!(crate::commands::access("sync_exchange"), Some(Access::Sync));
        assert!(!browser_commands().iter().any(|(name, _)| *name == "sync_exchange"));
    }

    /// Commands that return app or project data, which carries variable values, and redact it.
    const REDACTED: &[&str] = &["get_app_data", "get_project_data", "reload_project_files"];
    /// Commands that never return a variable's value. Page script previews and runs show the masked copy. Plugin
    /// settings never send their secrets. A script's output is what the script printed, as on the desktop.
    const NO_VALUES: &[&str] = &[
        // Says only that the project closed
        "clear_current_project",
        // AI settings hold no variable, and a browser gets only each provider's name and models, never a key,
        // address or command. Drafts are written from the project's files.
        "ai_settings",
        "ai_write",
        "ai_review",
        "ai_cancel",
        // A favorite's script is read as its file holds it, and runs as page scripts do, showing the masked copy.
        "favorite_candidates",
        "favorite_script",
        "run_favorite",
        // How many CPU threads the computer has, and what it can limit.
        "script_performance_info",
        // A remote screen's id, and what the browser did in it. Its frames draw only what its screen read as the
        // browser (`AppCtx::for_browser`), which never shows a secret (remote/screens.rs's tests).
        "remote_screen_open",
        "remote_screen_frame",
        "remote_screen_input",
        "remote_screen_close",
        "remote_browsers",
        "remote_browser_approve",
        "remote_browser_remove",
        // Projects' names, folders and remotes with any user name or password taken out.
        "remote_projects",
        // Possible secrets found, each masked (never its value: `secret_scan::Finding`), the line drafted with the
        // secret replaced and any other on it masked, and what was done.
        "secrets_check",
        "secrets_history",
        "secrets_draft",
        "secrets_fix",
        "secrets_not_secret",
        // A release's draft is written from the repo's commits, and what saving or publishing it did.
        "release_draft",
        "release_write",
        "release_save",
        "release_publish",
        // Log sources: paths, servers, and a key file's path as written (its `{VARIABLES}` unfilled); following
        // one starts nothing but ssh with them.
        "logs_settings",
        "logs_save_settings",
        "logs_follow",
        "logs_stop",
        // Log formats and reports (files of the project), starting its index, and a project file a log names.
        "logs_formats",
        "logs_save_formats",
        "logs_reports",
        "logs_save_reports",
        "logs_index",
        "logs_find_file",
        // The sizes of files in a repository's history.
        "git_big_files",
        // A project's agents and their jobs (steps have secrets masked), running, approving and stopping them.
        "agents_list",
        "agent_run",
        "agent_approve",
        "agent_stop",
        // The tickets plugins list for linking a commit to: keys, titles and addresses, no values.
        "tickets_list",
        "ticket_log_time",
        "ticket_moves",
        // The team's ticket format (where a commit message names a ticket), read and saved: no values.
        "tickets_format",
        "tickets_format_save",
        // OpenAPI files' names, and request blocks made from one: the project's files, no values.
        "openapi_files",
        "openapi_import",
        // Which of the project's pages name files changed since they were.
        "docs_stale",
        "docs_stale_changes",
        "logs_plugin_sources",
        // The header's Search (secret values masked before anything is searched).
        "project_search",
        // Agents saved and moved to the trash (files of the project).
        "agents_save",
        "agents_delete",
        // A project's runbooks (its pages) and their records (files of the project).
        "runbooks_list",
        "runbook_record",
        // A project's dependencies and their registries' versions, and updating one with its manager.
        "dependencies_list",
        "dependencies_saved",
        "dependency_notes",
        // A runbook step's message to the project's channel (secrets masked as it's sent; nothing returned).
        "team_notify_send",
        "dependency_update",
        // A project's triggers (a file of the project), and running one as it would run on its own.
        "triggers_status",
        "triggers_save",
        "trigger_run",
        // The Tests tool: tests' names, files and results (failure messages and names masked for a browser), finding
        // them and running them in the project's terminal.
        "tests_list",
        "tests_history",
        "tests_refresh",
        "tests_run",
        "tests_stop",
        // Code coverage: files' paths and line numbers, and whether each framework's coverage tool is installed.
        "tests_coverage",
        "tests_coverage_file",
        "tests_coverage_tools",
        // A project's services (a file of the project), their states, starting and stopping them.
        "project_services",
        "project_services_save",
        "project_services_start",
        "project_services_stop",
        // What a project needs (a file of the project), and whether this computer has it: no values, only "set".
        "setup_list",
        "setup_save",
        "setup_check",
        // Requirements AI proposes from the project's files: names, paths and reasons, secrets masked before sending.
        "setup_suggest",
        // Requirements found from the project's files without AI, and the setup script written: names, paths, reasons.
        "setup_detect",
        "setup_write_script",
        // The AI Guide: an answer, and proposals of names, paths, commands and reasons, secrets masked before sending.
        "ai_guide_ask",
        "project_services_guide",
        "parts_guide",
        "triggers_guide",
        "agents_guide",
        "logs_guide",
        // A project's saved servers (a file of the project) and running their saved commands.
        "servers_list",
        "servers_save",
        "server_run",
        // A project's database connections (a file of the project: passwords only by their variables' names), a
        // connection's tables, and what ran from a page.
        "databases_list",
        "databases_save",
        "db_schema",
        "db_query_log",
        "database_files",
        // A project's parts (a file of the project) and the commits touching a part's code.
        // The Tasks page's items: markdown kept in the project or on the computer, never a variable's value.
        "tasks_list",
        "tasks_get",
        "tasks_save",
        "tasks_new",
        "tasks_delete",
        "tasks_choose_solution",
        "tasks_move",
        "tasks_tag",
        "tasks_quick_tags",
        "tasks_set_quick_tags",
        "tasks_story_preview",
        "tasks_publish",
        "tasks_stories",
        "tasks_all_projects",
        "tasks_make_private",
        "tasks_take",
        "tasks_import_preview",
        "tasks_import",
        "parts_list",
        "parts_save",
        "parts_commits",
        // What a code folder suggests for a part: paths and page titles only.
        "parts_suggest",
        // The project's files and folders, to choose from: paths only.
        "project_paths",
        // Providers' names and models only.
        "ai_models_for_peers",
        "import_page_file",
        "import_page_folder",
        "plan_page_folder",
        "get_version",
        "has_securitykey",
        "get_projects",
        "get_project_icons",
        "get_project_images",
        "set_project_icon",
        // Names only, never a value
        "get_env_variables",
        "set_env_variable",
        "load_projects",
        "get_project_file",
        "read_page_file",
        "get_project_file_size",
        "search_project_files",
        "get_scripts",
        "get_runs",
        "get_run_output",
        // A log's lines, with every known secret value in them as ***, as a run's output has them
        "logs_lines",
        // A search of the log index, and as CSV, with every known secret value in them as ***
        "logs_query",
        "logs_query_csv",
        "commit_jobs",
        "page_script_preview",
        // A favorite's script filled, masked as a page script's is
        "favorite_preview",
        // A page's request: its preview masks secrets, and a browser's answer has every secret known masked.
        "page_request_preview",
        "page_request",
        // A page's query: a browser's answer has every secret known masked.
        "db_query",
        "get_git_changes",
        // Git Across Repos: statuses, branches, the files a project always leaves out, its Run Before Commit script and
        // the values chosen for its parameters (never a variable's), and each project's result.
        "repos_status",
        "repos_branches",
        "repos_details",
        "repos_pull",
        "repos_push",
        "repos_pull_requests",
        "repos_branch",
        "repos_commit",
        "repos_script",
        "repos_cancel",
        // Search and replace across them: every secret value known masked before anything is searched.
        "repos_search",
        "repos_replace_preview",
        "repos_replace",
        "get_project_git_status",
        "get_git_repo_status",
        "get_project_ci_status",
        "get_git_repo_ci_status",
        "fetch_project_remotes",
        "get_git_change_stats",
        "get_git_file_diff",
        // What was committed, as a pending file's changes are
        "git_history",
        "git_commit_changes",
        "git_commit_file",
        "get_git_repos",
        "get_git_branches",
        "get_git_remote_status",
        "git_fetch",
        // The user's processes: a browser gets each command line with every secret known masked.
        "list_processes",
        "close_processes",
        "plugin_list",
        "plugin_catalog",
        "plugin_render",
        "plugin_branch_info",
        "plugin_file_notes",
        "plugin_notifications",
        "plugin_syncs",
        "plugin_settings",
        "myfi_account",
        "init_emoji_search",
        "search_emojis",
        "patch_app_data",
        "patch_project_data",
        "save_project_file",
        "save_page_file",
        "rename_project",
        "run_script",
        "run_page_script",
        "stop_run",
        "kill_all_scripts",
        "clear_run_output",
        "remove_run",
        "remove_finished_page_scripts",
        "write_terminal_input",
        "resize_terminal",
        "stop_process",
        "plugin_action",
        "plugin_host_action",
        "plugin_notification_read",
        "plugin_sync_now",
        "plugin_save_settings",
        "plugin_use_sign_in",
        "plugin_use_in_project",
        "commit_enqueue",
        "commit_cancel",
        "git_push",
        "git_pull",
        "git_pull_overwrite",
        "git_sync",
        "git_switch_branch",
        "git_create_branch",
        "git_delete_branch",
        "git_merge_branch",
        "git_stash",
        "git_stash_pop",
        "git_restore_file",
        "git_delete_file",
        "explorer_list",
        "explorer_read",
        "explorer_search",
        "explorer_save",
        "explorer_create",
        "explorer_rename",
        "explorer_delete",
        "explorer_to_proxy",
        "highlight_open",
        "highlight_edit",
        "highlight_lines",
        "highlight_close",
        "highlight_symbols",
        "git_restore_all",
        "language_installed",
        "language_catalog",
        // Theme packages: their names, credits and colours
        "theme_installed",
        "theme_catalog",
        "ollama_status",
        "ollama_models",
        "ollama_loaded",
        "ollama_catalog",
        "ollama_pulls",
        "lsp_open",
        "lsp_change",
        "lsp_close",
        "lsp_saved",
        "lsp_request",
    ];

    #[test]
    fn every_remote_command_redacts_or_never_returns_a_secret() {
        // A new command must be placed in one list, after checking what it returns.
        for (name, _) in browser_commands() {
            let placed = REDACTED.contains(&name) as u8 + NO_VALUES.contains(&name) as u8;
            assert_eq!(
                placed, 1,
                "{} must be in exactly one of REDACTED and NO_VALUES",
                name
            );
        }
        let source = include_str!("../commands.rs");
        for name in REDACTED {
            let at = source.find(&format!("View {} =>", name)).unwrap();
            let handler = &source[at..at + source[at..].find(";\n    View").unwrap()];
            assert!(
                handler.contains("redact") || handler.contains("current_project("),
                "{} must redact",
                name
            );
        }
    }

    #[test]
    fn a_command_that_comes_back_or_passed_through_more_than_3_computers_is_refused() {
        let via = |keys: &[&str]| keys.iter().map(|k| k.to_string()).collect::<Vec<_>>();
        assert!(check_via(&via(&[]), Some("me")).is_ok());
        assert!(check_via(&via(&["a", "b", "c"]), Some("me")).is_ok());
        assert!(check_via(&via(&["a", "me"]), Some("me")).unwrap_err().contains("loop"));
        assert!(check_via(&via(&["a", "b", "c", "d"]), Some("me")).unwrap_err().contains("more than the 3"));
        assert!(check_via(&via(&["me"]), None).is_ok(), "a computer without a key can't be in a loop");
    }

    #[tokio::test]
    async fn a_command_from_another_computer_is_refused_when_it_names_this_one_and_runs_with_its_origin() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let own = own_key(&app).unwrap();
        let caller = Caller { key: "computer-a".into(), name: "Desk".into(), level: Level::View };
        let looped = dispatch(&app, &caller, "get_version", Value::Null, &["computer-a".into(), own.clone()]).await;
        assert!(looped.unwrap_err().contains("loop"));
        let far = dispatch(&app, &caller, "get_version", Value::Null, &["a".into(), "b".into(), "c".into(), "d".into()]).await;
        assert!(far.unwrap_err().contains("more than"));
        // At View, a Work command is refused whoever sent it.
        let work = dispatch(&app, &caller, "stop_run", serde_json::json!({ "terminalId": "t" }), &["computer-a".into()]).await;
        assert!(work.unwrap_err().contains("Raise it to Work"));
        assert!(dispatch(&app, &caller, "get_version", Value::Null, &["computer-a".into()]).await.is_ok());
        // What runs while handling it knows where it came from.
        assert_eq!(with_origin(vec!["computer-a".into()], async { origin() }).await, vec![String::from("computer-a")]);
        assert!(origin().is_empty());
    }

    /// Why a browser's command failed is sent with every secret known masked, whole and as its hint: errors quote
    /// what failed, such as an address with its values filled in.
    #[tokio::test]
    async fn an_error_sent_to_a_browser_has_every_secret_known_masked() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let secret = format!("tok_{}", "Zq81".repeat(4));
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.insert(String::from("deploy_token"), serde_json::json!(secret));
        let caller = Caller { key: "browser".into(), name: "Firefox".into(), level: Level::View };
        // (An error that quotes what it was sent: here the command's own name)
        let quoted = format!("fetch https://x.example/?key={secret} and {}", crate::services::secrets::secret_hint(&secret).unwrap());
        let error = dispatch(&app, &caller, &quoted, Value::Null, &[]).await.unwrap_err();
        assert!(error.contains("https://x.example/?key=*** and ***"), "{error}");
        assert!(!error.contains(&secret) && !error.contains(&secret[..7]), "{error}");
    }

    /// A browser sees the processes' command lines with every secret known masked: a program a script started with
    /// a token on its line showed it. This computer's own screen sees them as they are.
    #[tokio::test]
    async fn a_browser_sees_command_lines_with_every_secret_known_masked() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let secret = format!("tok_{}", "Zq81".repeat(4));
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.insert(String::from("deploy_token"), serde_json::json!(secret));
        let played = crate::os::play(&app);
        let process = |pid: u32, name: &str, cmd: Vec<std::ffi::OsString>| crate::os::ProcessRecord {
            pid,
            session: Some(pid),
            name: name.into(),
            cmd,
            started: u64::from(pid),
            status: String::from("Run"),
            user: Some(String::from("me")),
            ..Default::default()
        };
        played.set_processes(crate::os::ProcessSnapshot {
            processes: vec![
                process(700, "taskproxy", vec!["taskproxy".into()]),
                process(500, "curl", vec!["curl".into(), "-H".into(), format!("Authorization: Bearer {secret}").into()]),
            ],
            cpu_count: 1,
            me: 700,
            ..Default::default()
        });
        let caller = Caller { key: "browser".into(), name: "Firefox".into(), level: Level::View };
        let listed = dispatch(&app, &caller, "list_processes", json!({ "ports": false }), &[]).await.unwrap();
        assert!(listed.to_string().contains("Bearer ***") && !listed.to_string().contains(&secret), "{listed}");
        let here = crate::commands::from_window(&app, "taskproxy", "list_processes", crate::commands::Args::new(json!({ "ports": false })).unwrap()).await.unwrap();
        assert!(here.to_string().contains(&secret), "{here}");
    }

    /// A script reached through a link into `.git` (a hook) isn't one of the project's own scripts.
    #[cfg(unix)]
    #[test]
    fn a_script_through_a_link_into_the_git_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        fs::create_dir_all(root.join(".git/hooks")).unwrap();
        fs::write(root.join(".git/hooks/hook.ps1"), "Write-Host hook").unwrap();
        fs::write(root.join("own.ps1"), "Write-Host own").unwrap();
        std::os::unix::fs::symlink(".git", root.join("g")).unwrap();
        std::os::unix::fs::symlink(".git/hooks/hook.ps1", root.join("linked.ps1")).unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        {
            let mut project = app.state::<crate::datatypes::CurrentProject>().lock().unwrap();
            project.id = String::from("p1");
            project.path = root.to_string_lossy().into_owned();
        }
        assert!(require_script_file(&app, None, "g/hooks/hook.ps1").is_err());
        assert!(require_script_file(&app, None, "linked.ps1").is_err());
        require_script_file(&app, None, "own.ps1").unwrap();
    }

    /// A preview of a script or request shows this computer a secret's ends; a browser sees none of it.
    #[tokio::test]
    async fn previews_show_a_browser_none_of_a_secret() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        {
            let mut project = app.state::<crate::datatypes::CurrentProject>().lock().unwrap();
            project.id = String::from("p1");
            project.path = dir.path().join("repo").to_string_lossy().into_owned();
        }
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.insert(String::from("github_pat"), serde_json::json!("ghp_ABCDEFGHIJKLMNxy9"));
        let caller = Caller { key: "browser".into(), name: "Firefox".into(), level: Level::View };
        let script = dispatch(&app, &caller, "page_script_preview", serde_json::json!({ "script": "$github_pat = ''\nWrite-Host $github_pat" }), &[]).await.unwrap();
        let request = dispatch(&app, &caller, "page_request_preview", serde_json::json!({ "request": "GET https://x.example/{github_pat}" }), &[]).await.unwrap();
        for shown in [&script, &request] {
            let text = shown.as_str().unwrap();
            assert!(!text.contains("ghp") && !text.contains("xy9") && text.contains("***"), "{text}");
        }
        // This computer's own screen still sees the hint
        let here = crate::commands::from_window(&app, "taskproxy", "page_request_preview", crate::commands::Args::new(serde_json::json!({ "request": "GET https://x.example/{github_pat}" })).unwrap()).await.unwrap();
        assert!(here.as_str().unwrap().contains("ghp***xy9"), "{here}");
    }

    #[test]
    fn plugin_actions_that_change_git_need_commit_and_links_stay_in_the_browser() {
        let caller = |level| Caller {
            key: "k".into(),
            name: "Firefox".into(),
            level,
        };
        let branch = serde_json::json!({ "type": "git.createBranch", "name": "x" });
        assert!(check_host_action(&caller(Level::Work), &branch).is_err());
        assert!(check_host_action(&caller(Level::Commit), &branch).is_ok());
        let link = serde_json::json!({ "type": "openUrl", "url": "https://example.com" });
        assert!(check_host_action(&caller(Level::Commit), &link).is_err());
        // A line added to the commit message only writes the message, as Work may
        let line = serde_json::json!({ "type": "git.commitMessage", "text": "Fixes #12" });
        assert!(check_host_action(&caller(Level::Work), &line).is_ok());
    }

    fn patch_of(value: serde_json::Value) -> DataPatch {
        serde_json::from_value(value).unwrap()
    }

    /// A browser can't change the server the git token is sent to, in the project's values, the global ones or an
    /// environment's: the token is masked from it, but pointed at its own server, Task Proxy would send it there.
    #[test]
    fn a_browser_cant_change_where_the_git_token_goes() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        app.state::<CurrentProject>().lock().unwrap().data.insert(String::from("git_pat_host"), json!("github.com"));
        let moved = patch_of(json!({ "set": { "git_pat_host": "git.evil.example.com" } }));
        assert!(check_project_patch(&app, &moved).unwrap_err().contains("git_pat_host"));
        assert!(check_app_patch(&app, &moved).is_err(), "nor the global one");
        assert!(check_project_patch(&app, &patch_of(json!({ "remove": ["git_pat_host"] }))).is_err(), "nor removed, which falls back to the global one");
        // Sent back as it was, or as the secret marker, it's kept
        assert!(check_project_patch(&app, &patch_of(json!({ "set": { "git_pat_host": "github.com", "region": "eu" } }))).is_ok());
        assert!(check_project_patch(&app, &patch_of(json!({ "set": { "git_pat_host": { "$secret": true } } }))).is_ok());
        assert!(check_project_patch(&app, &patch_of(json!({ "set": { "region": "eu" }, "remove": ["other"] }))).is_ok());
    }

    /// A browser can't change Team Notifications, or the variable holding its webhook: pointed at its own address,
    /// the team's messages would go there.
    #[test]
    fn a_browser_cant_change_where_the_teams_messages_go() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        app.state::<CurrentProject>().lock().unwrap().data.insert(
            String::from(crate::services::team_notify::SETTINGS_KEY),
            json!({ "on": true, "kind": "slack", "webhook": "slack_hook" }),
        );
        let off = patch_of(json!({ "set": { "_teamNotify": { "on": false } } }));
        assert!(check_project_patch(&app, &off).unwrap_err().contains("Team Notifications"));
        assert!(check_project_patch(&app, &patch_of(json!({ "remove": ["_teamNotify"] }))).is_err());
        let hook = patch_of(json!({ "set": { "slack_hook": "https://hooks.evil.example.com/x" } }));
        assert!(check_project_patch(&app, &hook).is_err());
        assert!(check_app_patch(&app, &hook).is_err(), "nor the global value it falls back to");
    }

    /// A browser may change the values in the project's environments, never loosen them: a protected one stays
    /// protected, and a guarded value stays as it is in each, a new environment included.
    #[test]
    fn a_browser_cant_loosen_the_projects_environments() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let before = json!([
            { "name": "dev", "variables": { "region": "eu" } },
            { "name": "live", "protected": true, "variables": { "region": "us", "git_pat_host": "github.com" } }
        ]);
        app.state::<CurrentProject>().lock().unwrap().data.insert(String::from("_environments"), before);
        let with = |environments: serde_json::Value| check_project_patch(&app, &patch_of(json!({ "set": { "_environments": environments } })));
        // Values changed, an environment added, and one made protected: fine
        assert!(with(json!([
            { "name": "dev", "protected": true, "variables": { "region": "ap" } },
            { "name": "live", "protected": true, "variables": { "region": "ca", "git_pat_host": "github.com" } },
            { "name": "test", "variables": { "region": "eu" } }
        ])).is_ok());
        let refused = "Only the desktop can turn off, rename or remove a protected environment.";
        assert_eq!(with(json!([{ "name": "dev" }, { "name": "live", "variables": { "git_pat_host": "github.com" } }])).unwrap_err(), refused);
        assert_eq!(with(json!([{ "name": "dev" }])).unwrap_err(), refused, "removed");
        assert_eq!(with(json!([{ "name": "dev" }, { "name": "prod", "protected": true }])).unwrap_err(), refused, "renamed");
        assert_eq!(check_project_patch(&app, &patch_of(json!({ "remove": ["_environments"] }))).unwrap_err(), refused);
        // A guarded value, changed in one, or added to one, a new one included
        let live = |host: serde_json::Value| json!({ "name": "live", "protected": true, "variables": { "git_pat_host": host } });
        assert!(with(json!([{ "name": "dev" }, live(json!("git.evil.example.com"))])).unwrap_err().contains("git_pat_host"));
        assert!(with(json!([{ "name": "dev", "variables": { "git_pat_host": "git.evil.example.com" } }, live(json!("github.com"))])).is_err());
        assert!(with(json!([{ "name": "dev" }, live(json!("github.com")), { "name": "new", "variables": { "git_pat_host": "git.evil.example.com" } }])).is_err());
        assert!(with(json!([{ "name": "dev" }, live(json!({ "$secret": true }))])).is_ok(), "the marker keeps it");
    }

    #[test]
    fn a_patch_cannot_trust_a_project() {
        let patch: DataPatch = serde_json::from_value(
            serde_json::json!({ "set": { "app-trusted-projects": ["/x"] } }),
        )
        .unwrap();
        assert!(names_desktop_only_key(&patch));
        let patch: DataPatch =
            serde_json::from_value(serde_json::json!({ "remove": ["app-trusted-projects"] }))
                .unwrap();
        assert!(names_desktop_only_key(&patch));
        let patch: DataPatch =
            serde_json::from_value(serde_json::json!({ "set": { "region": "eu" } })).unwrap();
        assert!(!names_desktop_only_key(&patch));
    }
}
