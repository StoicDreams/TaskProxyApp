//! The commands a remote browser may send, the level each needs, and how each runs.
//!
//! Each entry in `remote_commands!` calls the window's command of the same name with the app's state, reading the
//! camelCase arguments the window would send. Some add what a browser needs and the window does not:
//! - what they return has secrets replaced by the marker (`secrets.rs`)
//! - scripts and commit scripts run only in trusted projects, and trusting a project is for the desktop alone
//! - a change can't make a secret variable readable, or trust a project
//! - the three `remote_browser*` commands, which every approved browser may run, mark the browser asking
//!
//! Every command registered in `lib.rs` is here or in `DESKTOP_ONLY`, which a test checks.

use super::browsers::Level;
use crate::prelude::*;
use crate::services::secrets::{
    self, keeps_secrets, redact_app_data, redact_project_data, secret_keys,
};
use crate::services::shared_data::DataPatch;
use crate::services::{
    ci_status, commit_queue, emojis, favorites, git_controller, myfi, page_scripts, performance,
    projects, runs, script_controller, shared_data, task_manager, terminal_controller,
};
use serde_json::Map;

/// The browser sending a command.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Caller {
    /// Its public key, which is how the approved list knows it.
    pub key: String,
    pub name: String,
    pub level: Level,
}

/// Commands only the desktop's own window may use: they change security, install things, turn Remote Connections
/// on or change what a browser may do, sign in, or need the desktop's screen, such as choosing a folder. Opening
/// and closing projects are here until the desktop's window can follow a project changed elsewhere.
pub(crate) const DESKTOP_ONLY: &[&str] = &[
    "set_securitykey",
    "delete_securitykey",
    "save_app_data",
    "save_project_data",
    "add_project",
    "add_projects_multi",
    "remove_project",
    "clear_current_project",
    "greet",
    // The desktop window says it has sent its changes, as it closes.
    "close_ready",
    // Previews stream from 127.0.0.1, which a browser elsewhere can't reach.
    "get_file_server_base",
    // Opens the desktop's own file manager.
    "explorer_reveal",
    // Opens a page in the desktop's browser. A remote browser opens links itself.
    "open_url",
    // The desktop's own clipboard.
    "copy_image",
    "copy_text",
    "copy_image_url",
    "copy_html",
    // Saves to a file chosen in the desktop's own save dialog. A remote browser saves exports itself.
    "export_save",
    "export_copy_file",
    "auto_install_powershell",
    "check_update",
    "install_update",
    "myfi_sign_in_start",
    "myfi_sign_in_wait",
    // Turning Remote Connections on and off, and changing what a browser may do. Approving and removing browsers
    // are remote commands, since an approved browser may do both.
    "remote_status",
    "remote_set_enabled",
    "remote_browser_allow",
    "remote_browser_level",
    "remote_browser_disconnect",
    "remote_log",
    "remote_settings",
    "myfi_sign_in_cancel",
    "myfi_sign_out",
    "plugin_install_catalog",
    // Language packs name programs to run, so only the desktop installs or removes them.
    "language_install",
    "language_remove",
    "plugin_install_folder",
    "plugin_inspect_folder",
    "plugin_remove",
    "plugin_set_enabled",
    // Where AI drafts send a project's text, and the keys to do it, are set on the computer only. Testing a provider
    // and refreshing its models are part of setting it up.
    "ai_save_settings",
    "ai_models",
    "ai_test",
    // The Git Controller's .gitignore files, which are read and changed on the computer only.
    "git_list_gitignores",
    "git_read_gitignore",
    "git_save_gitignore",
    "git_check_ignored",
];

/// App data a browser may never change: which projects may run scripts.
const DESKTOP_ONLY_KEYS: &[&str] = &[page_scripts::TRUSTED_PROJECTS];

/// A command's arguments, as the window sends them: an object with camelCase names.
pub(crate) struct Args(Map<String, Value>);

impl Args {
    pub(crate) fn new(value: Value) -> Result<Self, String> {
        match value {
            Value::Null => Ok(Self(Map::new())),
            Value::Object(map) => Ok(Self(map)),
            _ => Err(String::from("A command's arguments must be an object.")),
        }
    }

    /// An argument. One that is missing reads as null, so an optional one is None.
    fn get<T: DeserializeOwned>(&self, name: &str) -> Result<T, String> {
        let value = self.0.get(name).cloned().unwrap_or(Value::Null);
        serde_json::from_value(value)
            .map_err(|err| format!("The argument '{}' is not right: {}", name, err))
    }
}

fn reply<T: Serialize>(result: Result<T, String>) -> Result<Value, String> {
    result.and_then(|value| serde_json::to_value(value).map_err(|err| err.to_string()))
}

macro_rules! remote_commands {
    (|$app:ident, $caller:ident, $a:ident| $($level:ident $name:ident => $body:expr;)*) => {
        /// Every command a browser may send, and the level it needs.
        pub(crate) const COMMANDS: &[(&str, Level)] = &[$((stringify!($name), Level::$level)),*];

        /// Runs a command that `allowed` let through.
        #[allow(unused_variables)]
        async fn run($app: &AppHandle, $caller: &Caller, name: &str, $a: &Args) -> Result<Value, String> {
            match name {
                $(stringify!($name) => reply($body),)*
                _ => Err(format!("Task Proxy has no command '{}'.", name)),
            }
        }
    };
}

remote_commands! {
    |app, caller, a|
    // View: look, without changing anything.
    View get_app_data => crate::appdata::get_app_data(app.clone(), app.state()).await.map(|data| redact_app_data(&data));
    View get_projects => projects::get_projects(app.state());
    View get_project_icons => crate::services::project_icons::get_project_icons(app.state()).await;
    View get_project_images => crate::services::project_icons::get_project_images(app.state(), app.state(), a.get("project")?).await;
    View load_projects => projects::load_projects(app.state(), app.clone()).await;
    View get_project_data => current_project(app, a.get::<Project>("project")?);
    View reload_project_files => match projects::reload_project_files(app.state()).await {
        Ok(project) => Ok(redact_project_data(&project, &global_definitions(app)?)),
        Err(err) => Err(err),
    };
    View get_project_file => projects::get_project_file(app.state(), a.get("filePath")?).await;
    View get_project_file_size => projects::get_project_file_size(app.state(), a.get("filePath")?).await;
    View import_page_file => crate::services::page_import::import_page_file(app.state(), a.get("file")?).await;
    View ai_settings => crate::services::ai::ai_settings(app.clone()).await.map(crate::services::ai::for_browser);
    View plan_page_folder => crate::services::page_import::plan_page_folder(app.state(), a.get("folder")?).await;
    View search_project_files => projects::search_project_files(app.state(), a.get("filter")?, a.get("display")?).await;
    View explorer_list => crate::services::explorer::explorer_list(app.state(), a.get("dir")?).await;
    View explorer_read => crate::services::explorer::explorer_read(app.state(), a.get("path")?).await;
    View explorer_search => crate::services::explorer::explorer_search(
        app.state(), a.get("query")?, a.get("caseSensitive")?, a.get("regex")?, a.get("wholeWord")?,
    ).await;
    // Highlighting only reads back the text the browser itself sent.
    // Each browser's documents are its own, so one can't change, close, or push out another's.
    View highlight_open => crate::services::highlight::open(
        crate::services::highlight::browser_owner(&caller.key), a.get("docId")?, a.get("path")?, a.get("text")?,
    ).await;
    View highlight_edit => crate::services::highlight::edit(
        crate::services::highlight::browser_owner(&caller.key), a.get("docId")?, a.get("fromLine")?, a.get("toLine")?, a.get("lines")?,
    ).await;
    View highlight_lines => crate::services::highlight::lines(
        crate::services::highlight::browser_owner(&caller.key), a.get("docId")?, a.get("from")?, a.get("to")?,
    ).await;
    View highlight_close => crate::services::highlight::close(crate::services::highlight::browser_owner(&caller.key), a.get("docId")?).await;
    View highlight_symbols => crate::services::highlight::symbols(crate::services::highlight::browser_owner(&caller.key), a.get("docId")?).await;
    View get_scripts => script_controller::get_scripts(app.state()).await;
    // What scripts printed, and what they ran with, never show a secret value to a browser.
    View get_runs => runs::get_runs(app.state()).map(|list| {
        let secrets = secrets::known_values_now(app);
        list.iter().map(|info| runs::info_for_devices(info, &secrets)).collect::<Vec<_>>()
    });
    View get_run_output => runs::get_run_output(
        app.state(), app.state(), a.get("terminalId")?, a.get("projectId")?, a.get("run")?, a.get("since")?,
    ).map(|output| output.map(|mut output| {
        output.data = secrets::redact_text(&output.data, &secrets::known_values_now(app));
        output
    }));
    View commit_jobs => commit_queue::commit_jobs(app.state());
    View page_script_preview => page_scripts::page_script_preview(app.state(), app.state(), a.get("script")?, a.get("pageValues")?);
    View get_git_changes => git_controller::get_git_changes(a.get("path")?, a.get("project")?, app.state(), app.state()).await;
    View get_project_git_status => git_controller::get_project_git_status(a.get("currentRepo")?, app.clone(), app.state(), app.state()).await;
    View get_git_repo_status => git_controller::get_git_repo_status(app.state()).await;
    View get_project_ci_status => ci_status::get_project_ci_status(a.get("currentRepo")?, app.clone(), app.state(), app.state()).await;
    View get_git_repo_ci_status => ci_status::get_git_repo_ci_status(app.clone(), app.state()).await;
    View fetch_project_remotes => git_controller::fetch_project_remotes(app.clone(), app.state(), app.state()).await;
    View get_git_change_stats => git_controller::get_git_change_stats(a.get("repo")?, app.state()).await;
    View get_git_file_diff => git_controller::get_git_file_diff(a.get("repo")?, a.get("file")?, app.state()).await;
    View get_git_repos => git_controller::get_git_repos(app.state()).await;
    View get_git_branches => git_controller::get_git_branches(a.get("repo")?, app.state()).await;
    View get_git_remote_status => git_controller::get_git_remote_status(a.get("repo")?, app.state()).await;
    View git_fetch => git_controller::git_fetch(a.get("repo")?, app.state(), app.clone()).await;
    View list_processes => task_manager::list_processes(app.state(), app.state(), a.get("ports")?).await;
    View close_task_manager => task_manager::close_task_manager(app.state());
    View plugin_list => crate::plugins::commands::plugin_list(app.clone()).await;
    View plugin_catalog => crate::plugins::commands::plugin_catalog().await;
    View language_installed => crate::services::languages::language_installed(app.clone()).await;
    View language_catalog => crate::services::languages::language_catalog().await;
    // Language servers read the project and can run its code, so they start only in trusted projects, as scripts do.
    Work lsp_open => crate::services::lsp::lsp_open(app.clone(), app.state(), a.get("path")?, a.get("text")?).await;
    Work lsp_change => crate::services::lsp::lsp_change(app.state(), a.get("path")?, a.get("fromLine")?, a.get("toLine")?, a.get("lines")?).await;
    Work lsp_close => crate::services::lsp::lsp_close(app.state(), a.get("path")?).await;
    Work lsp_saved => crate::services::lsp::lsp_saved(app.state(), a.get("path")?).await;
    Work lsp_request => crate::services::lsp::lsp_request(app.state(), a.get("path")?, a.get("kind")?, a.get("line")?, a.get("ch")?, a.get("extra")?).await;
    View plugin_render => crate::plugins::commands::plugin_render(app.clone(), a.get("id")?, a.get("page")?, a.get("params")?).await;
    View plugin_branch_info => crate::plugins::commands::plugin_branch_info(app.clone()).await;
    View plugin_notifications => crate::plugins::commands::plugin_notifications(app.clone()).await;
    View plugin_settings => crate::plugins::commands::plugin_settings(app.clone(), a.get("id")?).await;
    View myfi_account => myfi::myfi_account().await;
    // The app asks both as it starts, and neither says more than a version number or that a key exists.
    View get_version => Ok::<_, String>(app.package_info().version.to_string());
    View has_securitykey => Ok::<_, String>(crate::appdata::has_securitykey().await);
    // Only browsers send this, for the app they run from this computer.
    View remote_app_file => super::app_files::app_file(app, a.get("path")?).await;
    // Approving browsers, which every approved browser may do: this is how a new phone is added away from home.
    View remote_browsers => super::service::browser_lists(app, Some(&caller.key));
    View remote_browser_approve => super::service::approve_browser(app, &a.get::<String>("key")?, Some(caller)).await;
    View remote_browser_remove => super::service::remove_browser(app, &a.get::<String>("key")?, Some(caller)).await;
    View get_powershell_status => terminal_controller::get_powershell_status().await;
    View init_emoji_search => emojis::init_emoji_search(app.clone(), a.get("supportedEmojis")?, app.state()).await;
    View search_emojis => emojis::search_emojis(app.clone(), a.get("query")?, app.state()).await;

    // Work: edit, set variables, run trusted scripts, type into and stop what runs.
    Work patch_app_data => {
        let patch: DataPatch = a.get("patch")?;
        check_app_patch(app, &patch)?;
        shared_data::apply_app_patch(app.clone(), app.state(), app.state(), patch, screen(caller, a)?, None).await
    };
    Work patch_project_data => {
        let patch: DataPatch = a.get("patch")?;
        check_project_patch(app, &patch)?;
        shared_data::apply_project_patch(app.clone(), app.state(), app.state(), a.get("id")?, patch, screen(caller, a)?, None).await
    };
    Work set_project_icon => crate::services::project_icons::set_project_icon(
        app.state(), app.state(), a.get("project")?, a.get("icon")?,
    ).await;
    Work save_project_file => projects::save_project_file(app.state(), a.get("filePath")?, a.get("contents")?).await;
    Work explorer_save => crate::services::explorer::explorer_save(
        app.state(), a.get("path")?, a.get("contents")?, a.get("baseHash")?, a.get("force")?,
    ).await;
    Work explorer_create => crate::services::explorer::explorer_create(app.state(), a.get("path")?, a.get("dir")?).await;
    Work explorer_rename => crate::services::explorer::explorer_rename(app.state(), a.get("from")?, a.get("to")?).await;
    // AI drafts read the project and send it to the provider set up on the computer. A command provider runs a program
    // in the project's folder, which can do anything a script there can, so these stay at Work level.
    Work ai_write => crate::services::ai::ai_write(app.clone(), app.state(), a.get("request")?).await;
    Work ai_review => crate::services::ai::ai_review(app.clone(), app.state(), a.get("request")?).await;
    Work ai_cancel => crate::services::ai::ai_cancel(a.get("requestId")?).await;
    Work import_page_folder => crate::services::page_import::import_page_folder(
        app.state(), a.get("folder")?, a.get("parent")?, a.get("navigation")?, a.get("overrides")?,
    ).await;
    Work rename_project => projects::rename_project(
        app.clone(), app.state(), &a.get::<String>("path")?, &a.get::<String>("newName")?,
    ).await;
    // A browser runs only the project's own scripts, never text it sends: a script file of the project, which
    // runs from disk, or a block on one of its pages.
    Work run_script => {
        let project: Option<String> = a.get("project")?;
        require_trusted(app, project.as_deref())?;
        let terminal_id: String = a.get("terminalId")?;
        require_script_file(app, project.as_deref(), &terminal_id)?;
        runs::run_script(
            app.clone(), app.state(), app.state(), app.state(),
            terminal_id, String::new(), a.get::<Option<Vec<String>>>("args")?.unwrap_or_default(),
            false, a.get("cols")?, a.get("rows")?, project, a.get("queue")?, Some(false), None,
        ).await
    };
    Work run_page_script => {
        let script: String = a.get("script")?;
        require_page_block(app, &script).await?;
        page_scripts::run_page_script(
            app.clone(), app.state(), app.state(), app.state(), a.get("terminalId")?, script, a.get("pageValues")?,
        ).await
    };
    View favorite_candidates => favorites::favorite_candidates(app.state(), a.get("page")?).await;
    View favorite_script => favorites::favorite_script(app.state(), a.get("project")?, a.get("source")?).await;
    Work run_favorite => favorites::run_favorite(app.clone(), app.state(), app.state(), app.state(), a.get("favorite")?).await;
    View script_performance_info => Ok::<_, String>(performance::script_performance_info());
    Work stop_run => runs::stop_run(app.clone(), app.state(), app.state(), app.state(), a.get("terminalId")?, a.get("projectId")?);
    Work kill_all_scripts => runs::kill_all_scripts(app.clone(), app.state(), app.state(), app.state()).await;
    Work clear_run_output => runs::clear_run_output(app.clone(), app.state(), app.state(), a.get("terminalId")?, a.get("projectId")?);
    Work remove_run => runs::remove_run(app.clone(), app.state(), app.state(), a.get("terminalId")?, a.get("projectId")?);
    Work remove_finished_page_scripts => runs::remove_finished_page_scripts(app.clone(), app.state(), app.state());
    Work write_terminal_input => terminal_controller::write_terminal_input(
        app.clone(), a.get("terminalId")?, a.get("data")?, a.get("projectId")?, app.state(), app.state(),
    ).await;
    Work resize_terminal => terminal_controller::resize_terminal(
        a.get("terminalId")?, a.get("cols")?, a.get("rows")?, a.get("projectId")?, app.state(), app.state(),
    ).await;
    Work stop_process => task_manager::stop_process(
        app.state(), a.get("pid")?, a.get("started")?, a.get("children")?, a.get("force")?,
    ).await;
    Work plugin_action => crate::plugins::commands::plugin_action(app.clone(), a.get("id")?, a.get("request")?).await;
    Work plugin_host_action => {
        let action: Value = a.get("action")?;
        check_host_action(caller, &action)?;
        crate::plugins::commands::plugin_host_action(app.clone(), a.get("id")?, action).await
    };
    Work plugin_notification_read => crate::plugins::commands::plugin_notification_read(
        app.clone(), a.get("id")?, a.get("notification")?,
    ).await;
    Work plugin_save_settings => crate::plugins::commands::plugin_save_settings(app.clone(), a.get("id")?, a.get("values")?).await;
    Work plugin_use_sign_in => crate::plugins::commands::plugin_use_sign_in(app.clone(), a.get("id")?, a.get("signIn")?).await;
    Work plugin_use_in_project => crate::plugins::commands::plugin_use_in_project(app.clone(), a.get("id")?, a.get("used")?).await;

    // Commit: change git, the repository's files, and branches.
    Commit commit_enqueue => {
        let project: Option<String> = a.get("project")?;
        let mut script: Option<commit_queue::JobScript> = a.get("script")?;
        if let Some(job) = script.as_mut().filter(|script| !script.content.trim().is_empty()) {
            require_trusted(app, project.as_deref())?;
            // Only the Git Controller's call of the project's own script file, with its parameters, runs from here,
            // never other text the browser sent.
            require_script_file(app, project.as_deref(), &job.path)?;
            if !commit_queue::is_script_call(&job.content, &job.path) {
                return Err(String::from("Only the project's own Run Before Commit script can run from here."));
            }
        }
        commit_queue::commit_enqueue(
            app.clone(), app.state(), app.state(), app.state(), project, a.get("repo")?, a.get("message")?,
            a.get("files")?, a.get::<Option<Vec<String>>>("excluded")?.unwrap_or_default(),
            a.get::<Option<Vec<String>>>("ignored")?.unwrap_or_default(),
            a.get::<Option<bool>>("syncAfter")?.unwrap_or(false), script, a.get::<Option<bool>>("queue")?.unwrap_or(false),
        )
    };
    Commit commit_cancel => commit_queue::commit_cancel(app.clone(), app.state(), app.state(), app.state(), a.get("id")?);
    Commit git_push => git_controller::git_push(a.get("repo")?, a.get("project")?, app.state(), app.state(), app.clone()).await;
    Commit git_pull => git_controller::git_pull(a.get("repo")?, a.get("project")?, app.state(), app.state(), app.clone()).await;
    Commit git_pull_overwrite => git_controller::git_pull_overwrite(a.get("repo")?, app.state(), app.clone()).await;
    Commit git_sync => git_controller::git_sync(a.get("repo")?, a.get("project")?, app.state(), app.state(), app.clone()).await;
    Commit git_switch_branch => git_controller::git_switch_branch(a.get("repo")?, a.get("branch")?, app.state()).await;
    Commit git_create_branch => git_controller::git_create_branch(
        a.get("repo")?, a.get("branch")?, a.get::<Option<String>>("baseBranch")?.unwrap_or_default(), app.state(),
    ).await;
    Commit git_delete_branch => git_controller::git_delete_branch(a.get("repo")?, a.get("branch")?, a.get("force")?, app.state(), app.clone()).await;
    Commit git_merge_branch => git_controller::git_merge_branch(a.get("repo")?, a.get("branch")?, app.state()).await;
    Commit git_stash => git_controller::git_stash(a.get("repo")?, a.get::<Option<String>>("message")?.unwrap_or_default(), app.state()).await;
    Commit git_stash_pop => git_controller::git_stash_pop(a.get("repo")?, app.state()).await;
    Commit git_restore_file => git_controller::git_restore_file(a.get("repo")?, a.get("file")?, app.state()).await;
    Commit git_delete_file => git_controller::git_delete_file(a.get("repo")?, a.get("file")?, app.state()).await;
    Commit explorer_delete => crate::services::explorer::explorer_delete(app.state(), a.get("path")?).await;
    Commit git_restore_all => git_controller::git_restore_all(a.get("repo")?, a.get("kept")?, app.state()).await;
}

/// Whether a browser at `level` may send `cmd`, and the level it needs.
pub(crate) fn allowed(level: Level, cmd: &str) -> Result<Level, String> {
    if DESKTOP_ONLY.contains(&cmd) {
        return Err(String::from("Only the desktop can do that."));
    }
    let needed = COMMANDS
        .iter()
        .find(|(name, _)| *name == cmd)
        .map(|(_, needed)| *needed)
        .ok_or_else(|| format!("Task Proxy has no command '{}'.", cmd))?;
    if level < needed {
        return Err(format!(
            "This browser can't do that. Raise it to {:?} in Task Proxy's settings on the computer.",
            needed
        ));
    }
    Ok(needed)
}

/// Runs a browser's command, if its level allows it.
pub(crate) async fn dispatch(
    app: &AppHandle,
    caller: &Caller,
    cmd: &str,
    args: Value,
) -> Result<Value, String> {
    allowed(caller.level, cmd)?;
    run(app, caller, cmd, &Args::new(args)?).await
}

/// The screen a browser's change comes from, kept apart from the window's, which ignores only its own changes.
fn screen(caller: &Caller, a: &Args) -> Result<String, String> {
    let screen: Option<String> = a.get("screen")?;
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

fn global_definitions(app: &AppHandle) -> Result<Vec<String>, String> {
    Ok(lock(&app.state::<SharedAppData>())?.variables.clone())
}

/// The open project's data, redacted. A browser can't open another project yet: the desktop's window would not
/// know the project changed.
fn current_project(app: &AppHandle, project: Project) -> Result<ProjectData, String> {
    let current = lock(&app.state::<CurrentProject>())?.clone();
    if current.id.is_empty() || get_hash_code(&project.path.replace('\\', "/")) != current.id {
        return Err(String::from("Open that project on the computer first."));
    }
    Ok(redact_project_data(&current, &global_definitions(app)?))
}

/// Refuses to run a script in a project the desktop has not trusted.
fn require_trusted(app: &AppHandle, project: Option<&str>) -> Result<(), String> {
    let target = runs::run_target(
        &app.state::<CurrentProject>(),
        &app.state::<SharedProjects>(),
        project,
    )?;
    let state = app.state::<SharedAppData>();
    let app_data = lock(&state)?;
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
fn script_file(app: &AppHandle, project: Option<&str>, path: &str) -> Result<PathBuf, String> {
    let target = runs::run_target(
        &app.state::<CurrentProject>(),
        &app.state::<SharedProjects>(),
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
    {
        return Err(refused());
    }
    Ok(file)
}

fn require_script_file(app: &AppHandle, project: Option<&str>, path: &str) -> Result<(), String> {
    script_file(app, project, path).map(|_| ())
}

/// Refuses a script that isn't a block on one of the open project's pages.
async fn require_page_block(app: &AppHandle, script: &str) -> Result<(), String> {
    let root = PathBuf::from(lock(&app.state::<CurrentProject>())?.path.clone());
    let script = script.to_string();
    let found = task::spawn_blocking(move || page_scripts::page_has_block(&root, &script))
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

fn check_app_patch(app: &AppHandle, patch: &DataPatch) -> Result<(), String> {
    if names_desktop_only_key(patch) {
        return Err(String::from("Only the desktop can trust a project."));
    }
    if let Some(variables) = patch.fields.get("variables") {
        let after: Vec<String> =
            serde_json::from_value(variables.clone()).map_err(|err| err.to_string())?;
        let project = lock(&app.state::<CurrentProject>())?.variables.clone();
        let before = global_definitions(app)?;
        keeps_secrets(
            &secret_keys(&project, &before),
            &secret_keys(&project, &after),
        )?;
    }
    Ok(())
}

fn check_project_patch(app: &AppHandle, patch: &DataPatch) -> Result<(), String> {
    if let Some(variables) = patch.fields.get("variables") {
        let after: Vec<String> =
            serde_json::from_value(variables.clone()).map_err(|err| err.to_string())?;
        let before = lock(&app.state::<CurrentProject>())?.variables.clone();
        let globals = global_definitions(app)?;
        keeps_secrets(
            &secret_keys(&before, &globals),
            &secret_keys(&after, &globals),
        )?;
    }
    Ok(())
}

/// A plugin's git actions need the Commit level, and links open in the browser rather than on the computer.
fn check_host_action(caller: &Caller, action: &Value) -> Result<(), String> {
    let kind = action.get("type").and_then(Value::as_str).unwrap_or("");
    if kind == "openUrl" {
        return Err(String::from("Open the link in this browser."));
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
    use std::collections::HashSet;

    /// Commands only a browser sends, which the window has no use for, so lib.rs doesn't register them.
    const DEVICE_ONLY: &[&str] = &["remote_app_file"];

    /// The commands `lib.rs` registers for the window.
    fn registered() -> Vec<String> {
        let source = include_str!("../lib.rs");
        let start = source
            .find("generate_handler![")
            .expect("lib.rs registers its commands");
        let list = &source[start..];
        let list = &list[..list.find(']').unwrap()];
        list.split(',')
            .filter_map(|entry| entry.trim().rsplit("::").next())
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.contains('['))
            .map(String::from)
            .collect()
    }

    #[test]
    fn every_command_is_remote_or_desktop_only() {
        let registered = registered();
        assert!(registered.len() > 80, "found {} commands", registered.len());
        let remote: HashSet<&str> = COMMANDS.iter().map(|(name, _)| *name).collect();
        let desktop: HashSet<&str> = DESKTOP_ONLY.iter().copied().collect();
        let unplaced: Vec<_> = registered
            .iter()
            .filter(|name| !remote.contains(name.as_str()) && !desktop.contains(name.as_str()))
            .collect();
        assert!(
            unplaced.is_empty(),
            "add these to remote_commands! or DESKTOP_ONLY: {:?}",
            unplaced
        );
        let unknown: Vec<_> = remote
            .union(&desktop)
            .filter(|name| !DEVICE_ONLY.contains(name))
            .filter(|name| !registered.iter().any(|registered| registered == *name))
            .collect();
        assert!(unknown.is_empty(), "not commands in lib.rs: {:?}", unknown);
        for name in DEVICE_ONLY {
            assert!(remote.contains(name), "{} is a remote command", name);
            assert!(
                !registered.iter().any(|registered| registered == name),
                "{} isn't for the window",
                name
            );
        }
        assert!(remote.is_disjoint(&desktop));
        assert_eq!(remote.len(), COMMANDS.len(), "a command is listed twice");
    }

    #[test]
    fn every_command_at_every_level() {
        for (name, needed) in COMMANDS {
            for level in [Level::View, Level::Work, Level::Commit] {
                assert_eq!(
                    allowed(level, name).is_ok(),
                    level >= *needed,
                    "{} at {:?}",
                    name,
                    level
                );
            }
        }
        for name in DESKTOP_ONLY {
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
            COMMANDS
                .iter()
                .find(|(command, _)| *command == name)
                .unwrap()
                .1
        };
        for name in [
            "get_runs",
            "get_git_file_diff",
            "plugin_render",
            "get_run_output",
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
        ] {
            assert!(DESKTOP_ONLY.contains(&name), "{}", name);
        }
    }

    /// Commands that return app or project data, which carries variable values, and redact it.
    const REDACTED: &[&str] = &["get_app_data", "get_project_data", "reload_project_files"];
    /// Commands that never return a variable's value. Page script previews and runs show the masked copy. Plugin
    /// settings never send their secrets. A script's output is what the script printed, as on the desktop.
    const NO_VALUES: &[&str] = &[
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
        "remote_app_file",
        "remote_browsers",
        "remote_browser_approve",
        "remote_browser_remove",
        "import_page_file",
        "import_page_folder",
        "plan_page_folder",
        "get_version",
        "has_securitykey",
        "get_projects",
        "get_project_icons",
        "get_project_images",
        "set_project_icon",
        "load_projects",
        "get_project_file",
        "get_project_file_size",
        "search_project_files",
        "get_scripts",
        "get_runs",
        "get_run_output",
        "commit_jobs",
        "page_script_preview",
        "get_git_changes",
        "get_project_git_status",
        "get_git_repo_status",
        "get_project_ci_status",
        "get_git_repo_ci_status",
        "fetch_project_remotes",
        "get_git_change_stats",
        "get_git_file_diff",
        "get_git_repos",
        "get_git_branches",
        "get_git_remote_status",
        "git_fetch",
        "list_processes",
        "close_task_manager",
        "plugin_list",
        "plugin_catalog",
        "plugin_render",
        "plugin_branch_info",
        "plugin_notifications",
        "plugin_settings",
        "myfi_account",
        "get_powershell_status",
        "init_emoji_search",
        "search_emojis",
        "patch_app_data",
        "patch_project_data",
        "save_project_file",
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
        "highlight_open",
        "highlight_edit",
        "highlight_lines",
        "highlight_close",
        "highlight_symbols",
        "git_restore_all",
        "language_installed",
        "language_catalog",
        "lsp_open",
        "lsp_change",
        "lsp_close",
        "lsp_saved",
        "lsp_request",
    ];

    #[test]
    fn every_remote_command_redacts_or_never_returns_a_secret() {
        // A new command must be placed in one list, after checking what it returns.
        for (name, _) in COMMANDS {
            let placed = REDACTED.contains(name) as u8 + NO_VALUES.contains(name) as u8;
            assert_eq!(
                placed, 1,
                "{} must be in exactly one of REDACTED and NO_VALUES",
                name
            );
        }
        let source = include_str!("dispatch.rs");
        for name in REDACTED {
            let at = source.find(&format!("View {} =>", name)).unwrap();
            let handler = &source[at..at + source[at..].find(";\n").unwrap()];
            assert!(
                handler.contains("redact") || handler.contains("current_project("),
                "{} must redact",
                name
            );
        }
    }

    #[test]
    fn arguments_are_read_by_name_and_missing_ones_are_none() {
        let args = Args::new(serde_json::json!({ "terminalId": "t", "run": 3 })).unwrap();
        assert_eq!(args.get::<String>("terminalId").unwrap(), "t");
        assert_eq!(args.get::<Option<u64>>("run").unwrap(), Some(3));
        assert_eq!(args.get::<Option<u64>>("since").unwrap(), None);
        assert!(
            args.get::<String>("missing")
                .unwrap_err()
                .contains("missing")
        );
        assert!(Args::new(Value::Null).is_ok());
        assert!(Args::new(serde_json::json!([1])).is_err());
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
