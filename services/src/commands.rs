//! Every command the app's screens send, in one list: who may send each, and how it runs.
//!
//! The app's window sends these with `from_window`, and remote browsers through `remote::dispatch`, which checks
//! their level first (as it does for a browser's screen run on this computer, `remote::screens`). Each command reads the camelCase
//! arguments the window sends. Where a browser gets less than the desktop, the command says so with `from`:
//! - what it returns has secrets replaced by the marker (`secrets.rs`)
//! - scripts and commit scripts run only in trusted projects, and trusting a project is for the desktop alone
//! - a change can't make a secret variable readable, or trust a project
//! - the `remote_browser*` commands mark the browser asking

use crate::prelude::*;
use crate::remote::browsers::Level;
use crate::remote::dispatch::{
    Caller, check_app_patch, check_host_action, check_project_patch, current_project,
    global_definitions, require_page_block, require_request_block, require_script_file, require_trusted, screen,
};
use crate::services::secrets::{self, redact_app_data, redact_project_data};
use crate::services::shared_data::DataPatch;
use crate::services::{
    across_repos, across_search, beside, ai, ai_chat, ci_status, clipboard, commit_queue, emojis, explorer, favorites, file_server,
    git_controller, git_history, git_maintenance, highlight, languages, theme_packages, log_reports, logs, lsp, parts, servers, setup_checks, setup_detect, setup_script, setup_suggest, ai_guide, project_services, triggers, dependencies, runbooks, doc_staleness, team_notify, agents, myfi, ollama, page_export, page_format, page_import, page_requests, databases,
    page_scripts, performance, project_icons, projects, runs, script_controller, shared_data, test_runner,
    task_manager, tasks, terminal_controller, updates, whole_files,
};
use serde_json::Map;

/// Who may send a command.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Access {
    /// The desktop's window, and browsers at this level or above.
    Browser(Level),
    /// Only the desktop's own window: commands that change security, install things, turn Remote Connections on or
    /// change what a browser may do, sign in, or need the desktop's screen, such as choosing a folder.
    Desktop,
    /// Only browsers, which the window has no use for.
    BrowserOnly,
    /// Only another of the account's computers approved for sync here (`remote::variable_sync`), whatever its level.
    /// Never a browser, and never the window.
    Sync,
}

/// Who sent a command.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Sender {
    /// The desktop window with this label.
    Window(String),
    /// A remote browser.
    Browser(Caller),
}

impl Sender {
    pub(crate) fn browser(&self) -> Option<&Caller> {
        match self {
            Sender::Browser(caller) => Some(caller),
            Sender::Window(_) => None,
        }
    }

    pub(crate) fn window(&self) -> Option<&str> {
        match self {
            Sender::Window(label) => Some(label),
            Sender::Browser(_) => None,
        }
    }

    pub(crate) fn is_browser(&self) -> bool {
        self.browser().is_some()
    }

    /// The highlighting documents this sender owns, so one can't change, close, or push out another's.
    fn owner(&self) -> String {
        match self {
            Sender::Window(label) => highlight::window_owner(label),
            Sender::Browser(caller) => highlight::browser_owner(&caller.key),
        }
    }
}

/// The app's highlighting documents (`highlight::HighlightDocs`).
fn docs(app: &AppCtx) -> highlight::HighlightDocs {
    app.state::<highlight::HighlightDocs>().clone()
}

/// A command's arguments, as the window sends them: an object with camelCase names, or raw bytes with headers,
/// as for an image or a file to save.
#[derive(Default)]
pub struct Args {
    values: Map<String, Value>,
    raw: Option<Vec<u8>>,
    headers: HashMap<String, String>,
}

impl Args {
    pub fn new(value: Value) -> Result<Self, String> {
        match value {
            Value::Null => Ok(Self::default()),
            Value::Object(values) => Ok(Self {
                values,
                ..Self::default()
            }),
            _ => Err(String::from("A command's arguments must be an object.")),
        }
    }

    /// Raw bytes sent in place of arguments, with the request's headers, named in lowercase.
    pub fn raw(bytes: Vec<u8>, headers: HashMap<String, String>) -> Self {
        Self {
            raw: Some(bytes),
            headers,
            ..Self::default()
        }
    }

    /// An argument. One that is missing reads as null, so an optional one is None.
    pub(crate) fn get<T: DeserializeOwned>(&self, name: &str) -> Result<T, String> {
        let value = self.values.get(name).cloned().unwrap_or(Value::Null);
        serde_json::from_value(value)
            .map_err(|err| format!("The argument '{}' is not right: {}", name, err))
    }

    fn bytes(&self) -> Option<Vec<u8>> {
        self.raw.clone()
    }
}

/// A page script's `language` argument: `proxsh` for a ` ```proxsh ` block, else (or left out) PowerShell.
fn language_of(a: &Args) -> Result<page_scripts::ScriptLanguage, String> {
    Ok(page_scripts::ScriptLanguage::from_arg(a.get::<Option<String>>("language")?.as_deref()))
}

/// A whole project file's save's `base` (the hash its read answered with) and `force` (written over a newer file, once
/// the person chose Save Anyway): `whole_files`.
fn base_of(a: &Args) -> Result<whole_files::Base, String> {
    Ok(whole_files::Base::new(a.get::<String>("base")?, a.get::<Option<bool>>("force")?.unwrap_or(false)))
}

fn reply<T: Serialize>(result: Result<T, String>) -> Result<Value, String> {
    result.and_then(|value| serde_json::to_value(value).map_err(|err| err.to_string()))
}

macro_rules! access {
    (View) => {
        Access::Browser(Level::View)
    };
    (Work) => {
        Access::Browser(Level::Work)
    };
    (Commit) => {
        Access::Browser(Level::Commit)
    };
    (Desktop) => {
        Access::Desktop
    };
    (BrowserOnly) => {
        Access::BrowserOnly
    };
    (Sync) => {
        Access::Sync
    };
}

macro_rules! commands {
    (|$app:ident, $from:ident, $a:ident| $($access:ident $name:ident => $body:expr;)*) => {
        /// Every command, and who may send it.
        pub(crate) const COMMANDS: &[(&str, Access)] = &[$((stringify!($name), access!($access))),*];

        /// Runs a command, once its sender was allowed to send it.
        async fn run($app: &AppCtx, $from: &Sender, name: &str, $a: &Args) -> Result<Value, String> {
            match name {
                $(stringify!($name) => reply($body),)*
                _ => Err(format!("Task Proxy has no command '{}'.", name)),
            }
        }
    };
}

commands! {
    |app, from, a|
    // View: look, without changing anything.
    View get_app_data => crate::appdata::get_app_data(app.clone(), app.state()).await.inspect(|_| {
        crate::remote::variable_sync::opened(app);
    }).map(|data| {
        if from.is_browser() { redact_app_data(&data) } else { data }
    });
    View get_projects => projects::get_projects(app.state());
    View get_project_icons => project_icons::get_project_icons(app.state()).await;
    // The open project's variables passed to its programs as environment variables (names only)
    View get_env_variables => crate::services::project_env::get_env_variables(app.state());
    View get_project_images => project_icons::get_project_images(app.state(), app.state(), a.get("project")?).await;
    View load_projects => projects::load_projects(app.state(), app.clone()).await;
    // A browser opens another saved project at Work; every window hears it and follows (`PROJECT_SWITCHED`).
    View get_project_data => match from {
        Sender::Browser(caller) => {
            let project = a.get::<Project>("project")?;
            crate::remote::dispatch::open_saved_project(app, caller, &project).await?;
            current_project(app, project)
        }
        Sender::Window(_) => projects::open_project(app, a.get("project")?).await,
    };
    View reload_project_files => match projects::reload_project_files(app).await {
        Ok(project) if from.is_browser() => Ok(redact_project_data(&project, &global_definitions(app)?)),
        other => other,
    };
    View get_project_file => projects::get_project_file(app.state(), a.get("filePath")?).await;
    View get_project_file_size => projects::get_project_file_size(app.state(), a.get("filePath")?).await;
    View import_page_file => page_import::import_page_file(app.state(), a.get("file")?).await;
    View ai_settings => ai::ai_settings(app.clone()).await.map(|shown| {
        if from.is_browser() { ai::for_browser(shown) } else { shown }
    });
    View plan_page_folder => page_import::plan_page_folder(app.state(), a.get("folder")?).await;
    View search_project_files => projects::search_project_files(app.state(), a.get("filter")?, a.get("display")?).await;
    View logs_settings => logs::log_settings_read(app);
    Work logs_save_settings => logs::save_log_settings_from(app, a.get("settings")?, &base_of(a)?, from.is_browser());
    Work logs_follow => logs::logs_follow(app, a.get("source")?);
    // The logs set-up plugins read from their services, to choose one as a source (the spec's `logSources`)
    View logs_plugin_sources => crate::plugins::commands::plugin_log_sources(app.clone()).await;
    Work logs_stop => logs::logs_stop(app, a.get("source")?);
    View logs_lines => logs::logs_lines(app, a.get("source")?, a.get("since")?).map(|mut got| {
        // (A browser gets every known secret value in the lines as ***, as with a run's output)
        if from.is_browser() {
            let secrets = secrets::known_values_now(app);
            for line in got["lines"].as_array_mut().into_iter().flatten() {
                if let Some(text) = line["text"].as_str() {
                    line["text"] = Value::String(secrets::redact_text(text, &secrets));
                }
            }
        }
        got
    });
    View logs_formats => log_reports::logs_formats(app);
    Work logs_save_formats => log_reports::logs_save_formats(app, a.get("formats")?, &base_of(a)?);
    View logs_reports => log_reports::logs_reports(app);
    Work logs_save_reports => log_reports::logs_save_reports(app, a.get("reports")?, &base_of(a)?);
    Work logs_index => log_reports::logs_index(app, a.get("offset")?);
    View logs_query => { let (app2, query) = (app.clone(), a.get("query")?); log_reports::off_thread(move || log_reports::logs_query(&app2, query)).await }.map(|mut got| {
        // (A browser gets every known secret value in the entries as ***, as with a log's lines)
        if from.is_browser() {
            let secrets = secrets::known_values_now(app);
            for entry in got["entries"].as_array_mut().into_iter().flatten() {
                if let Some(text) = entry["text"].as_str() {
                    entry["text"] = Value::String(secrets::redact_text(text, &secrets));
                }
                for pair in entry["fields"].as_array_mut().into_iter().flatten() {
                    if let Some(value) = pair[1].as_str() {
                        pair[1] = Value::String(secrets::redact_text(value, &secrets));
                    }
                }
            }
            for group in got["groups"].as_array_mut().into_iter().flatten() {
                if let Some(key) = group["key"].as_str() {
                    group["key"] = Value::String(secrets::redact_text(key, &secrets));
                }
            }
            for series in got["series"].as_array_mut().into_iter().flatten() {
                if let Some(name) = series.as_str() {
                    *series = Value::String(secrets::redact_text(name, &secrets));
                }
            }
        }
        got
    });
    View logs_query_csv => { let (app2, query, columns) = (app.clone(), a.get("query")?, a.get::<Option<Vec<String>>>("columns")?.unwrap_or_default()); log_reports::off_thread(move || log_reports::logs_query_csv(&app2, query, columns)).await }.map(|csv| {
        if from.is_browser() { secrets::redact_text(&csv, &secrets::known_values_now(app)) } else { csv }
    });
    View logs_find_file => { let (app2, path) = (app.clone(), a.get("path")?); log_reports::off_thread(move || log_reports::logs_find_file(&app2, path)).await };
    // A project's agents (files of the project) and their jobs; running one in a trusted project, answering what it
    // asks before changing something, and stopping it
    View agents_list => agents::agents_list(app);
    // An agent made or changed (a file of the project), or moved to the trash
    Work agents_save => agents::agents_save(app, a.get("agent")?, a.get("id")?, &base_of(a)?);
    Work agents_delete => agents::agents_delete(app, a.get("id")?);
    Work agent_run => agents::agent_run(app.clone(), a.get("id")?, agents::providers());
    // With the question as it was shown (`waiting`): refused once the job asks something else
    Work agent_approve => agents::agent_approve(app, a.get("job")?, a.get("approved")?, a.get("waiting")?);
    Work agent_stop => agents::agent_stop(app, a.get("job")?).await;
    // A test message to the team's webhook, with the open project's settings on this computer
    Desktop team_notify_test => team_notify::team_notify_test(app.clone()).await;
    // A watched log pattern found, from the Logs page: sent to the team where the project's set to
    Desktop team_notify_log_alert => team_notify::log_alert(app.clone(), a.get("text")?).await;
    // A runbook step's message to the project's channel, as written
    Work team_notify_send => team_notify::team_notify_send(app.clone(), a.get("text")?).await;
    // The project's pages naming files changed in git since they were
    View docs_stale => doc_staleness::docs_stale(app.clone()).await;
    View docs_stale_changes => doc_staleness::docs_stale_changes(app.clone(), a.get("page")?).await;
    // A project's runbooks (pages marked so) with their last runs, and keeping a run's record with the project
    View runbooks_list => runbooks::runbooks_list(app);
    Work runbook_record => runbooks::runbook_record(app, a.get("record")?).await;
    // A project's dependencies looked up in their registries and OSV, and one updated with its manager's command
    // (A browser that may only view checks without keeping the results: they're a file of the project)
    View dependencies_list => dependencies::dependencies_list(app.clone(), from.browser().is_none_or(|b| b.level >= Level::Work)).await;
    View dependencies_saved => dependencies::dependencies_saved(app.clone()).await;
    Work dependency_update => dependencies::dependency_update(app.clone(), a.get("file")?, a.get("name")?, a.get("version")?, a.get::<Option<bool>>("confirmed")?.unwrap_or(false), a.get::<Option<bool>>("branch")?.unwrap_or(false), a.get::<Option<bool>>("test")?.unwrap_or(false)).await;
    View dependency_notes => dependencies::dependency_notes(app.clone(), a.get("manager")?, a.get("name")?, a.get::<Option<String>>("from")?.unwrap_or_default(), a.get("to")?).await;
    // A project's triggers (a file of the project), which are on here, and running one now
    View triggers_status => triggers::triggers_status(app);
    Work triggers_save => triggers::triggers_save(app, a.get("triggers")?, &base_of(a)?);
    // The team's ticket format (a file of the project), read with its hash and saved against it
    View tickets_format => whole_files::ticket_format(app);
    Work tickets_format_save => whole_files::ticket_format_save(app, a.get("format")?, &base_of(a)?);
    Work trigger_run => triggers::trigger_run(app.clone(), a.get("id")?, a.get::<Option<bool>>("confirmed")?.unwrap_or(false)).await;
    // The Tests tool: the open project's tests and their runs (failure messages masked for a browser), finding them
    // again with each framework's list command, running some in the Tests terminal, and one test's history
    View tests_list => test_runner::tests_list(app).map(|mut listed| {
        if from.is_browser() {
            let secrets = secrets::known_values_now(app);
            for test in listed["tests"].as_array_mut().into_iter().flatten() {
                if let Some(name) = test["name"].as_str() {
                    test["name"] = Value::String(secrets::redact_text(name, &secrets));
                }
            }
            for error in listed["errors"].as_array_mut().into_iter().flatten() {
                if let Some(text) = error["error"].as_str() {
                    error["error"] = Value::String(secrets::redact_text(text, &secrets));
                }
            }
        }
        listed
    });
    View tests_history => test_runner::tests_history(app, &a.get::<String>("id")?).map(|mut history| {
        if from.is_browser() {
            let secrets = secrets::known_values_now(app);
            for run in history["runs"].as_array_mut().into_iter().flatten() {
                if let Some(text) = run["message"].as_str() {
                    run["message"] = Value::String(secrets::redact_text(text, &secrets));
                }
            }
        }
        history
    });
    Work tests_refresh => test_runner::tests_refresh(app);
    Work tests_run => test_runner::tests_run(app.clone(), a.get("pick")?).await;
    // Every part of the open project's run stopped
    Work tests_stop => test_runner::tests_stop(app);
    // Code coverage: each framework's from its latest run with it (files and line numbers), one file's lines, and
    // whether each framework's coverage tool is installed (looking runs PowerShell in the project)
    View tests_coverage => test_runner::tests_coverage(app);
    View tests_coverage_file => test_runner::tests_coverage_file(app, &a.get::<String>("path")?);
    Work tests_coverage_tools => test_runner::tests_coverage_tools(app).await;
    // A project's services (a file of the project): their states, and starting and stopping them as its scripts run
    View project_services => project_services::services_status(app);
    Work project_services_save => project_services::services_save(app, a.get("services")?, &base_of(a)?);
    Work project_services_start => {
        // (In a protected environment only once asked)
        page_scripts::require_confirmed_in(app, &[None], a.get::<Option<bool>>("confirmed")?.unwrap_or(false)).await?;
        project_services::services_start(app.clone(), a.get("ids")?).await
    };
    Work project_services_stop => project_services::services_stop(app.clone(), a.get("ids")?, a.get("project")?).await;
    // What a project needs on a computer (a file of the project), and checking it here
    View setup_list => setup_checks::setup_read(app);
    Work setup_save => setup_checks::setup_save(app, a.get("setup")?, &base_of(a)?);
    // (Work: it runs each tool to ask its version, and a trusted project's own check commands)
    Work setup_check => setup_checks::setup_check(app.clone()).await;
    // Setup's requirements built with AI: the project's files (secrets masked) sent to AI, its answer proposed, nothing saved
    Work setup_suggest => setup_suggest::setup_suggest(app.clone()).await;
    // Setup's requirements found from the project's own files without AI (read only, nothing sent), nothing saved
    Work setup_detect => setup_detect::setup_detect(app.clone()).await;
    // The whole setup written as one script in the project (asked first before one there is replaced)
    Work setup_write_script => setup_script::setup_write_script(app.clone(), a.get("format")?, a.get::<Option<bool>>("replace")?.unwrap_or(false)).await;
    // The AI Guide (the header's, beside Search): a question with where it's asked, and the guided actions' proposals
    // from the project's files (secrets masked), nothing saved
    Work ai_guide_ask => ai_guide::ai_guide_ask(app.clone(), a.get("ask")?).await;
    Work project_services_guide => project_services::services_guide(app.clone()).await;
    Work parts_guide => parts::parts_guide(app.clone()).await;
    Work triggers_guide => triggers::triggers_guide(app.clone()).await;
    Work agents_guide => agents::agents_guide(app.clone()).await;
    Work logs_guide => logs::logs_guide(app.clone()).await;
    // A project's saved servers (a file of the project), and running one of their saved commands in Terminals.
    View servers_list => servers::servers_read(app);
    Work servers_save => servers::servers_save(app, a.get("servers")?, &base_of(a)?);
    Work server_run => {
        // (In a protected environment only once asked)
        page_scripts::require_confirmed_in(app, &[None], a.get::<Option<bool>>("confirmed")?.unwrap_or(false)).await?;
        servers::server_run(app.clone(), a.get("server")?, a.get("action")?).await
    };
    // The Tasks page's items: the open project's, or this computer's (`scope`), read at View and changed at Work.
    // Only a person at the computer sets one Done (`tasks::check_done`).
    View tasks_list => tasks::tasks_list(app, task_scope(a)?, a.get::<Option<tasks::FilterArg>>("filter")?.unwrap_or_default());
    View tasks_get => tasks::tasks_get(app, task_scope(a)?, &a.get::<String>("id")?);
    Work tasks_save => tasks::tasks_save(app, task_scope(a)?, a.get("item")?, a.get("base")?, from.is_browser()).await;
    Work tasks_new => tasks::tasks_new(app, task_scope(a)?, &a.get::<String>("kind")?, &a.get::<String>("name")?, a.get::<Option<tasks::FilterArg>>("filter")?.unwrap_or_default(), from.is_browser()).await;
    Work tasks_choose_solution => tasks::tasks_choose_solution(app, task_scope(a)?, &a.get::<String>("id")?).await;
    Work tasks_delete => tasks::tasks_delete(app, task_scope(a)?, &a.get::<String>("id")?).await;
    Work tasks_move => tasks::tasks_move(app, task_scope(a)?, &a.get::<String>("id")?, a.get("above")?, a.get("below")?).await;
    Work tasks_tag => tasks::tasks_tag(app, task_scope(a)?, &a.get::<String>("id")?, &a.get::<String>("tag")?, a.get("on")?, from.is_browser()).await;
    View tasks_quick_tags => tasks::tasks_quick_tags(app, task_scope(a)?);
    Work tasks_set_quick_tags => tasks::tasks_set_quick_tags(app, task_scope(a)?, a.get("tags")?).await;
    View tasks_story_preview => tasks::tasks_story_preview(app, task_scope(a)?, &a.get::<String>("id")?);
    Work tasks_publish => tasks::tasks_publish(app, task_scope(a)?, &a.get::<String>("id")?).await;
    View tasks_stories => tasks::tasks_stories(app, task_scope(a)?, &a.get::<Option<String>>("search")?.unwrap_or_default());
    View tasks_all_projects => tasks::tasks_all_projects(app, a.get::<Option<tasks::FilterArg>>("filter")?.unwrap_or_default()).await;
    Work tasks_make_private => tasks::tasks_make_private(app).await;
    Work tasks_take => tasks::tasks_take(app, &a.get::<String>("from")?).await;
    Work tasks_import_preview => tasks::tasks_import_preview(app, a.get::<Option<tasks::ImportPages>>("pages")?.unwrap_or_default()).await;
    Work tasks_import => tasks::tasks_import(app, a.get("items")?, from.is_browser()).await;
    View parts_list => parts::parts_read(app);
    Work parts_save => parts::parts_save(app, a.get("parts")?, &base_of(a)?);
    View parts_commits => { let (app2, id, limit) = (app.clone(), a.get("id")?, a.get("limit")?); log_reports::off_thread(move || parts::parts_commits(&app2, id, limit)).await };
    View project_paths => { let (app2, query) = (app.clone(), a.get("query")?); log_reports::off_thread(move || crate::services::project_paths::project_paths(&app2, query)).await };
    View parts_suggest => { let (app2, folder) = (app.clone(), a.get("folder")?); log_reports::off_thread(move || parts::parts_suggest(&app2, folder)).await };
    View explorer_list => explorer::explorer_list(app.state(), a.get("dir")?).await;
    View explorer_read => explorer::explorer_read(app.state(), a.get("path")?).await;
    // The header's Search: pages, files and pending changes of the open project at once, secrets never found
    View project_search => crate::services::project_search::project_search(app.clone(), a.get("ask")?).await;
    View explorer_search => explorer::explorer_search(
        app.state(), a.get("query")?, a.get("caseSensitive")?, a.get("regex")?, a.get("wholeWord")?,
    ).await;
    // Highlighting only reads back the text the sender itself sent, and each sender's documents are its own.
    View highlight_open => highlight::open(docs(app), from.owner(), a.get("docId")?, a.get("path")?, a.get("text")?).await;
    View highlight_edit => highlight::edit(
        docs(app), from.owner(), a.get("docId")?, a.get("fromLine")?, a.get("toLine")?, a.get("lines")?,
    ).await;
    View highlight_lines => highlight::lines(docs(app), from.owner(), a.get("docId")?, a.get("from")?, a.get("to")?).await;
    View highlight_close => highlight::close(docs(app), from.owner(), a.get("docId")?).await;
    View highlight_symbols => highlight::symbols(docs(app), from.owner(), a.get("docId")?).await;
    View get_scripts => script_controller::get_scripts(app.state()).await;
    // What scripts printed, and what they ran with, never show a secret value to a browser.
    View get_runs => runs::get_runs(app.state()).map(|list| {
        if !from.is_browser() {
            return list;
        }
        let secrets = secrets::known_values_now(app);
        list.iter().map(|info| runs::info_for_devices(info, &secrets)).collect::<Vec<_>>()
    });
    View get_run_output => runs::get_run_output(
        app.state(), app.state(), a.get("terminalId")?, a.get("projectId")?, a.get("run")?, a.get("since")?,
    ).map(|output| output.map(|mut output| {
        if from.is_browser() {
            output.data = secrets::redact_text(&output.data, &secrets::known_values_now(app));
        }
        output
    }));
    View commit_jobs => commit_queue::commit_jobs(app.state());
    // (A browser sees none of a secret in a preview, not even the ends this computer's screen shows)
    View page_request_preview => page_requests::page_request_preview(app, a.get("request")?, a.get("pageValues")?).map(|text| if from.is_browser() { secrets::redact_text(&text, &secrets::known_values_now(app)) } else { text });
    // A request block of a page, sent from this computer (from a browser, only one saved on a page)
    Work page_request => {
        let request: String = a.get("request")?;
        if from.is_browser() {
            require_request_block(app, &request).await?;
        }
        page_scripts::require_confirmed(app.state(), a.get::<Option<bool>>("confirmed")?.unwrap_or(false))?;
        page_requests::page_request(app, request, a.get("pageValues")?, from.is_browser()).await
    };
    // Database queries in pages: the project's connections, a query block run (from a browser, only one saved on a
    // page; a change only when asked, and in a protected environment confirmed), a connection's tables, what ran
    View databases_list => databases::databases_read(app);
    Work databases_save => databases::databases_save(app, a.get("databases")?, &base_of(a)?);
    Work db_query => {
        let query: String = a.get("query")?;
        if from.is_browser() {
            crate::remote::dispatch::require_query_block(app, &query).await?;
        }
        let changes = a.get::<Option<bool>>("changes")?.unwrap_or(false);
        let confirmed = a.get::<Option<bool>>("confirmed")?.unwrap_or(false);
        databases::db_query_with(app, query, a.get("page")?, a.get("pageValues")?, a.get("fields")?, changes, confirmed, from.is_browser()).await
    };
    Work db_schema => databases::db_schema(app, a.get("connection")?).await;
    View db_query_log => databases::db_query_log(app, a.get("page")?);
    View database_files => databases::database_files(app);
    // Logins kept for websites in pages (only this window's: a browser shows no website and is never given one)
    Desktop site_logins => site_logins::site_logins(app, &a.get::<String>("url")?);
    Desktop site_login_save => site_logins::site_login_save(app, a.get("login")?);
    Desktop site_login_delete => site_logins::site_login_delete(app, &a.get::<String>("id")?);
    Desktop site_login_fill => site_logins::site_login_fill(app, &a.get::<String>("id")?, &a.get::<String>("url")?);
    // A project's VPN (only the desktop's: a browser can't connect, import or change it): its status, the profile
    // imported through the file dialog or removed, its settings, connecting and disconnecting
    Desktop vpn_status => crate::services::vpn::vpn_status(app).await;
    Desktop vpn_import => crate::services::vpn::vpn_import(app).await;
    Desktop vpn_remove_profile => crate::services::vpn::vpn_remove_profile(app).await;
    Desktop vpn_save => crate::services::vpn::vpn_save(app, a.get("settings")?).await;
    Desktop vpn_connect => crate::services::vpn::vpn_connect(app, a.get("password")?, a.get("code")?).await;
    Desktop vpn_disconnect => crate::services::vpn::vpn_disconnect(app).await;
    // Trusting a project to run its own scripts is the desktop's alone, as a patch naming the trusted list is
    Desktop trust_project => page_scripts::trust_project(app, &a.get::<String>("path")?, &screen(from, a)?, from.window());
    View page_script_preview => page_scripts::page_script_preview(app.state(), app.state(), a.get("script")?, a.get("pageValues")?, language_of(a)?).map(|text| if from.is_browser() { secrets::redact_text(&text, &secrets::known_values_now(app)) } else { text });
    View read_page_file => page_format::read_page_file(app.state(), a.get("filePath")?, a.get::<Option<bool>>("withHash")?.unwrap_or(false)).await;
    View get_git_changes => git_controller::get_git_changes(a.get("path")?, a.get("project")?, app.state(), app.state()).await;
    View get_project_git_status => git_controller::get_project_git_status(a.get("currentRepo")?, app.clone(), app.state(), app.state()).await;
    View get_git_repo_status => git_controller::get_git_repo_status(app.state()).await;
    View get_project_ci_status => ci_status::get_project_ci_status(a.get("currentRepo")?, app.clone(), app.state(), app.state()).await;
    View get_git_repo_ci_status => ci_status::get_git_repo_ci_status(app.clone(), app.state()).await;
    View fetch_project_remotes => git_controller::fetch_project_remotes(app.clone(), app.state(), app.state()).await;
    View get_git_change_stats => git_controller::get_git_change_stats(a.get("repo")?, a.get("project")?, app.state(), app.state()).await;
    View get_git_file_diff => git_controller::get_git_file_diff(a.get("repo")?, a.get("file")?, a.get("project")?, app.state(), app.state()).await;
    // Git Across Repos: each chosen saved project's repo status (sent as each is read), and what each commits with.
    View repos_status => across_repos::repos_status(app.clone(), a.get("projects")?).await;
    View repos_branches => across_repos::repos_branches(app.clone(), a.get("projects")?).await;
    View repos_details => across_repos::repos_details(app.clone(), a.get("projects")?).await;
    // Search across the chosen projects' files, and a replacement's preview (secret values masked before searching)
    View repos_search => across_search::repos_search(app.clone(), a.get("projects")?, a.get("find")?).await;
    View repos_replace_preview => across_search::repos_replace_preview(app.clone(), a.get("projects")?, a.get("find")?, a.get("with")?).await;
    View git_history => git_history::git_history(app.clone(), a.get("repo")?, a.get::<Option<String>>("find")?.unwrap_or_default(), a.get("take")?).await;
    View git_commit_changes => git_history::git_commit_changes(app.clone(), a.get("repo")?, a.get("commit")?, a.get("base")?).await;
    View git_commit_file => git_history::git_commit_file(app.clone(), a.get("repo")?, a.get("commit")?, a.get("base")?, a.get("file")?, a.get("from")?).await;
    View get_git_repos => git_controller::get_git_repos(app.state()).await;
    View get_git_branches => git_controller::get_git_branches(a.get("repo")?, app.state()).await;
    View get_git_remote_status => git_controller::get_git_remote_status(a.get("repo")?, app.state()).await;
    View git_fetch => git_controller::git_fetch(a.get("repo")?, app.state(), app.clone()).await;
    // (A browser sees each command line with every secret known masked, as a run's output: a script's own program
    // started with a token on its line, such as curl with a header, would show it)
    View list_processes => task_manager::list_processes(crate::os::of(app), app.state(), app.state(), a.get("ports")?).await.and_then(|list| {
        let mut listed = serde_json::to_value(list).map_err(|err| err.to_string())?;
        if from.is_browser() {
            secrets::redact_strings(&mut listed, &secrets::known_values_now(app));
        }
        Ok(listed)
    });
    View close_processes => task_manager::close_processes(app.state());
    View plugin_list => crate::plugins::commands::plugin_list(app.clone()).await;
    View plugin_catalog => crate::plugins::commands::plugin_catalog(app.clone()).await;
    View language_installed => languages::language_installed(app.clone()).await;
    View language_catalog => languages::language_catalog(app.clone()).await;
    View theme_installed => theme_packages::theme_installed(app.clone()).await;
    View theme_catalog => theme_packages::theme_catalog(app.clone()).await;
    // Ollama on this computer: whether it runs, its models, and what fits, with no variable values.
    View ollama_status => ollama::ollama_status(app.clone()).await;
    View ollama_models => ollama::ollama_models(app.clone()).await;
    View ollama_loaded => ollama::ollama_loaded(app.clone()).await;
    View ollama_catalog => ollama::ollama_catalog(app.clone()).await;
    View ollama_pulls => ollama::ollama_pulls(app.clone());
    View plugin_render => crate::plugins::commands::plugin_render(app.clone(), a.get("id")?, a.get("page")?, a.get("params")?).await;
    View plugin_branch_info => crate::plugins::commands::plugin_branch_info(app.clone()).await;
    View plugin_file_notes => crate::plugins::commands::plugin_file_notes(app.clone(), a.get("repo")?, a.get("path")?).await;
    View plugin_notifications => crate::plugins::commands::plugin_notifications(app.clone()).await;
    View plugin_syncs => crate::plugins::sync::plugin_syncs(app.clone()).await;
    View plugin_settings => crate::plugins::commands::plugin_settings(app.clone(), a.get("id")?).await;
    View myfi_account => myfi::myfi_account().await;
    // The app asks both as it starts, and neither says more than a version number or that a key exists.
    View get_version => Ok::<_, String>(updates::get_version(app, from.window()));
    View has_securitykey => Ok::<_, String>(crate::appdata::has_securitykey().await);
    // Approving browsers, which every approved browser may do: this is how a new phone is added away from home.
    // Each saved project's name, folder and git remotes (without user names or passwords), for another computer to
    // find the project it has too.
    View remote_projects => crate::remote::peers::remote_projects(app);
    View remote_browsers => crate::remote::service::browser_lists(app, from.browser().map(|by| by.key.as_str()));
    View remote_browser_approve => crate::remote::service::approve_browser(app, &a.get::<String>("key")?, from.browser()).await;
    View remote_browser_remove => crate::remote::service::remove_browser(app, &a.get::<String>("key")?, from.browser()).await;
    View init_emoji_search => emojis::init_emoji_search(app.clone(), a.get("supportedEmojis")?, app.state()).await;
    View search_emojis => emojis::search_emojis(app.clone(), a.get("query")?, app.state()).await;
    View favorite_candidates => favorites::favorite_candidates(app.state(), a.get("page")?).await;
    View favorite_script => favorites::favorite_script(app.state(), a.get("project")?, a.get("source")?).await;
    // (Filled, so a browser's has every secret known masked, as a page script's preview has)
    View favorite_preview => favorites::favorite_preview(app, a.get("favorite")?).await.map(|text| if from.is_browser() { secrets::redact_text(&text, &secrets::known_values_now(app)) } else { text });
    View script_performance_info => Ok::<_, String>(performance::script_performance_info(app));

    // Work: edit, set variables, run trusted scripts, type into and stop what runs.
    Work patch_app_data => {
        let patch: DataPatch = a.get("patch")?;
        if from.is_browser() {
            check_app_patch(app, &patch)?;
        }
        // (Synced values changed are compared before anything from another computer is applied)
        let screen = screen(from, a)?;
        crate::remote::variable_sync::edit(
            app, &patch, shared_data::apply_app_patch(app.clone(), app.state(), app.state(), patch.clone(), screen, from.window()),
        ).await
    };
    Work patch_project_data => {
        let patch: DataPatch = a.get("patch")?;
        if from.is_browser() {
            check_project_patch(app, &patch)?;
        }
        let screen = screen(from, a)?;
        crate::remote::variable_sync::edit(
            app, &patch, shared_data::apply_project_patch(app.clone(), app.state(), app.state(), a.get("id")?, patch.clone(), screen, from.window()),
        ).await
    };
    // Another project's database connections, and the passwords of one copied into the open project (never given to a
    // screen)
    Desktop databases_others => databases::databases_others(app).await;
    Desktop databases_copy_passwords => {
        let id: String = a.get("id")?;
        let patch = databases::password_patch(app, &id, &a.get::<String>("from")?, &a.get::<Vec<String>>("names")?, a.get("everywhere")?).await?;
        let screen = screen(from, a)?;
        crate::remote::variable_sync::edit(
            app, &patch, shared_data::apply_project_patch(app.clone(), app.state(), app.state(), id, patch.clone(), screen, from.window()),
        ).await
    };
    // Another project's Git token used in the open one (its value never given to a screen)
    Desktop git_project_tokens => { let r: Result<_, String> = Ok(git_controller::git_project_tokens(app).await); r };
    Desktop git_use_project_token => {
        let patch = git_controller::token_patch_from(app, &a.get::<String>("from")?).await?;
        let screen = screen(from, a)?;
        crate::remote::variable_sync::edit(
            app, &patch, shared_data::apply_project_patch(app.clone(), app.state(), app.state(), a.get("id")?, patch.clone(), screen, from.window()),
        ).await
    };
    Work set_env_variable => crate::services::project_env::set_env_variable(app, &a.get::<String>("name")?, a.get("on")?);
    Work set_project_icon => project_icons::set_project_icon(app.state(), app.state(), a.get("project")?, a.get("icon")?).await;
    // Never over a file changed since it was read (`base`: its hash, or `whole_files::NO_FILE` for a new file) unless
    // `force`
    Work save_project_file => projects::save_project_file(app.state(), a.get("filePath")?, a.get("contents")?, a.get("base")?, a.get::<Option<bool>>("force")?.unwrap_or(false)).await;
    // Only a page (a .md file in .taskproxy/pages), never over a page changed since it was read (`base`, the hash
    // `read_page_file` gave, or `whole_files::NO_FILE` for a new page) unless `force`
    Work save_page_file => page_format::save_page_file(app.state(), a.get("filePath")?, a.get("contents")?, a.get("base")?, a.get::<Option<bool>>("force")?.unwrap_or(false)).await;
    // With `project` (the id or root of the project it was asked in), refused once another is open
    Work explorer_save => explorer::explorer_save(
        app.state(), a.get("path")?, a.get("contents")?, a.get("baseHash")?, a.get("force")?, a.get("project")?,
    ).await;
    Work explorer_create => explorer::explorer_create(app.state(), a.get("path")?, a.get("dir")?, a.get("project")?).await;
    Work explorer_rename => explorer::explorer_rename(app.state(), a.get("from")?, a.get("to")?, a.get("project")?).await;
    Work explorer_to_proxy => explorer::explorer_to_proxy(app.state(), a.get("path")?, a.get::<Option<bool>>("overwrite")?.unwrap_or(false), a.get("project")?).await;
    // AI drafts read the project and send it to the provider set up on the computer. A command provider runs a program
    // in the project's folder, which can do anything a script there can, so these stay at Work level.
    Work ai_write => ai::ai_write(app.clone(), app.state(), a.get("request")?).await;
    Work ai_review => ai::ai_review(app.clone(), app.state(), a.get("request")?).await;
    Work ai_cancel => ai::ai_cancel(a.get("requestId")?).await;
    // Each provider's name and models, never its key, address or command: what another computer's "Another computer"
    // provider chooses from, and writes with through ai_write.
    Work ai_models_for_peers => ai::ai_models_for_peers(app.clone()).await;
    Work import_page_folder => page_import::import_page_folder(
        app.state(), a.get("folder")?, a.get("parent")?, a.get("navigation")?, a.get("overrides")?,
    ).await;
    Work rename_project => projects::rename_project(
        app.clone(), app.state(), &a.get::<String>("path")?, &a.get::<String>("newName")?,
    ).await;
    // A browser runs only the project's own scripts, never text it sends: a script file of the project, which
    // runs from disk, or a block on one of its pages.
    Work run_script => {
        let project: Option<String> = a.get("project")?;
        let terminal_id: String = a.get("terminalId")?;
        let browser = from.is_browser();
        if browser {
            require_trusted(app, project.as_deref())?;
            require_script_file(app, project.as_deref(), &terminal_id)?;
        }
        // One of a project's own script files, in a protected environment: only once asked
        if !a.get::<Option<bool>>("confirmed")?.unwrap_or(false) {
            let root = match &project {
                Some(path) => std::path::PathBuf::from(path),
                None => std::path::PathBuf::from(app.state::<CurrentProject>().lock().map_err(|e| e.to_string())?.path.clone()),
            };
            if runs::is_project_file(&root, &terminal_id) {
                page_scripts::require_confirmed_in(app, &[project.as_deref()], false).await?;
            }
        }
        runs::run_script(
            app.clone(), app.state(), app.state(), app.state(),
            terminal_id,
            if browser { String::new() } else { a.get::<Option<String>>("scriptContent")?.unwrap_or_default() },
            a.get::<Option<Vec<String>>>("args")?.unwrap_or_default(),
            !browser && a.get::<Option<bool>>("inSeparateWindow")?.unwrap_or(false),
            a.get("cols")?, a.get("rows")?, project, a.get("queue")?,
            if browser { Some(false) } else { a.get("isPageScript")? },
            if browser { None } else { a.get("displayScript")? },
        ).await
    };
    Work run_page_script => {
        let script: String = a.get("script")?;
        let language = language_of(a)?;
        if from.is_browser() {
            require_page_block(app, &script, language).await?;
        }
        // (In a protected environment only once asked)
        page_scripts::require_confirmed(app.state(), a.get::<Option<bool>>("confirmed")?.unwrap_or(false))?;
        page_scripts::run_page_script(
            app.clone(), app.state(), app.state(), app.state(), a.get("terminalId")?, script, a.get("pageValues")?, language,
        ).await
    };
    // A script in each chosen project, in a terminal of its own there: only in trusted projects, and from a browser
    // only one of each project's own script files, never a command it typed.
    Work repos_script => {
        let script: across_repos::Script = a.get("script")?;
        if from.is_browser() && matches!(script, across_repos::Script::Command(_)) {
            return Err(String::from("Only the projects' own script files can run from here."));
        }
        // (In protected environments only once asked, naming each)
        let projects: Vec<String> = a.get("projects")?;
        let each: Vec<Option<&str>> = projects.iter().map(|p| Some(p.as_str())).collect();
        page_scripts::require_confirmed_in(app, &each, a.get::<Option<bool>>("confirmed")?.unwrap_or(false)).await?;
        across_repos::repos_script(app.clone(), a.get("batch")?, projects, script).await
    };
    // A replacement in the files chosen from its preview, each project's, a file changed since refused
    Work repos_replace => across_search::repos_replace(app.clone(), a.get("batch")?, a.get("find")?, a.get("with")?, a.get("files")?).await;
    Work repos_cancel => across_repos::repos_cancel(app.clone(), a.get("batch")?);
    Work run_favorite => {
        let favorite: favorites::FavoriteRun = a.get("favorite")?;
        // A favorite in a protected environment, the open project's or another's: only once asked
        page_scripts::require_confirmed_in(app, &[Some(favorite.project.as_str())], a.get::<Option<bool>>("confirmed")?.unwrap_or(false)).await?;
        favorites::run_favorite(app.clone(), app.state(), app.state(), app.state(), favorite).await
    };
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
        crate::os::of(app), app.state(), a.get("pid")?, a.get("started")?, a.get("children")?, a.get("force")?,
    ).await;
    // Language servers read the project and can run its code, so they start only in trusted projects, as scripts do.
    Work lsp_open => lsp::lsp_open(app.clone(), app.state(), a.get("path")?, a.get("text")?).await;
    Work lsp_change => lsp::lsp_change(app, app.state(), a.get("path")?, a.get("fromLine")?, a.get("toLine")?, a.get("lines")?).await;
    Work lsp_close => lsp::lsp_close(app, app.state(), a.get("path")?).await;
    Work lsp_saved => lsp::lsp_saved(app, app.state(), a.get("path")?).await;
    Work lsp_request => lsp::lsp_request(app, app.state(), a.get("path")?, a.get("kind")?, a.get("line")?, a.get("ch")?, a.get("extra")?).await;
    Work plugin_action => crate::plugins::commands::plugin_action(app.clone(), a.get("id")?, a.get("request")?).await;
    Work plugin_host_action => {
        let action: Value = a.get("action")?;
        if let Some(caller) = from.browser() {
            check_host_action(caller, &action)?;
        }
        crate::plugins::commands::plugin_host_action(app.clone(), a.get("id")?, action).await
    };
    Work plugin_sync_now => crate::plugins::sync::plugin_sync_now(app.clone(), a.get("id")?).await;
    Work plugin_notification_read => crate::plugins::commands::plugin_notification_read(
        app.clone(), a.get("id")?, a.get("notification")?,
    ).await;
    Work plugin_save_settings => {
        let (id, values): (String, HashMap<String, String>) = (a.get("id")?, a.get("values")?);
        // (A plugin's server setting says where its sign-in goes: desktop only)
        if from.is_browser() {
            crate::plugins::commands::check_browser_settings(app, &id, &values)?;
        }
        crate::plugins::commands::plugin_save_settings(app.clone(), id, values).await
    };
    Work plugin_use_sign_in => crate::plugins::commands::plugin_use_sign_in(app.clone(), a.get("id")?, a.get("signIn")?).await;
    Work plugin_use_in_project => crate::plugins::commands::plugin_use_in_project(app.clone(), a.get("id")?, a.get("used")?).await;

    // Commit: change git, the repository's files, and branches.
    Commit commit_enqueue => {
        let project: Option<String> = a.get("project")?;
        let script: Option<commit_queue::JobScript> = a.get("script")?;
        check_commit_script(app, from, project.as_deref(), script.as_ref())?;
        // Run Before Commit in a protected environment: only once asked
        if script.as_ref().is_some_and(|s| !s.content.trim().is_empty()) {
            page_scripts::require_confirmed_in(app, &[project.as_deref()], a.get::<Option<bool>>("confirmed")?.unwrap_or(false)).await?;
        }
        commit_queue::commit_enqueue(
            app.clone(), app.state(), app.state(), app.state(), project, a.get("repo")?, a.get("message")?,
            a.get("files")?, a.get::<Option<Vec<String>>>("excluded")?.unwrap_or_default(),
            a.get::<Option<Vec<String>>>("ignored")?.unwrap_or_default(),
            a.get::<Option<bool>>("syncAfter")?.unwrap_or(false), script, a.get::<Option<bool>>("queue")?.unwrap_or(false),
            a.get::<Option<Vec<commit_queue::TicketRef>>>("tickets")?.unwrap_or_default(),
        )
    };
    // The tickets set-up plugins list for linking a commit to (the spec's `tickets`), from the plugins' services
    Work tickets_list => crate::plugins::commands::plugin_tickets(app.clone(), a.get::<Option<String>>("search")?.unwrap_or_default(), a.get::<Option<bool>>("everyone")?.unwrap_or(false)).await;
    // The project's OpenAPI and Swagger files, and one's operations as page segments of request blocks
    View openapi_files => crate::services::openapi::openapi_files(app.clone()).await;
    View openapi_import => crate::services::openapi::openapi_import(app.clone(), a.get("file")?).await;
    // Where a ticket can be moved once its commit is pushed, through its plugin (the spec's `ticket_moves`)
    Work ticket_moves => crate::plugins::commands::ticket_moves_in(app, &a.get::<String>("plugin")?, &a.get::<String>("key")?).await;
    // Time spent on a ticket, from the header's timer, logged through its plugin (the spec's `ticket_time`)
    Work ticket_log_time => {
        // (The remaining estimate lowered by the time, unless the user turned it off, as the spec's `ticket_time` says)
        let lower = crate::shell_view::app_value(app, crate::plugins::commands::LOWER_REMAINING_KEY) != false;
        let input = serde_json::json!({ "key": a.get::<String>("key")?, "seconds": a.get::<u64>("seconds")?, "started": a.get::<u64>("started")?, "comment": a.get::<Option<String>>("comment")?.unwrap_or_default(), "lowerRemaining": lower });
        crate::plugins::commands::ticket_time_in(app, &a.get::<String>("plugin")?, input).await
    };
    // Git Across Repos: pull, push, check out a branch and commit in each chosen project, four at a time, each one's
    // result sent as it ends. Commits go through the commit queue, each project's Run Before Commit checked as above.
    Commit repos_pull => across_repos::repos_pull(app.clone(), a.get("batch")?, a.get("projects")?).await;
    Commit repos_push => across_repos::repos_push(app.clone(), a.get("batch")?, a.get("projects")?).await;
    Commit repos_pull_requests => across_repos::repos_pull_requests(app.clone(), a.get("batch")?, a.get("projects")?, a.get("ask")?).await;
    Commit repos_branch => across_repos::repos_branch(app.clone(), a.get("batch")?, a.get("projects")?, a.get("branch")?).await;
    Commit repos_commit => {
        let items: Vec<across_repos::CommitItem> = a.get("items")?;
        for item in &items {
            check_commit_script(app, from, Some(&item.project), item.script.as_ref())?;
        }
        // Run Before Commit in protected environments: only once asked, naming each
        let scripted: Vec<Option<&str>> = items.iter().filter(|i| i.script.as_ref().is_some_and(|s| !s.content.trim().is_empty())).map(|i| Some(i.project.as_str())).collect();
        page_scripts::require_confirmed_in(app, &scripted, a.get::<Option<bool>>("confirmed")?.unwrap_or(false)).await?;
        across_repos::repos_commit(app.clone(), a.get("batch")?, a.get("message")?, items, a.get::<Option<bool>>("sync")?.unwrap_or(false)).await
    };
    // The Git Controller's Release tab: notes drafted from the commits since the last tag, rewritten by AI, saved to
    // CHANGELOG.md with a tag made (and pushed) as asked, or published through a plugin contributing `releases`
    View release_draft => crate::services::release_notes::release_draft(app.clone(), a.get("repo")?).await;
    Work release_write => crate::services::release_notes::release_write(app.clone(), a.get("repo")?, a.get("notes")?, a.get::<Option<String>>("requestId")?.unwrap_or_default()).await;
    Commit release_save => crate::services::release_notes::release_save(app.clone(), a.get("repo")?, a.get("ask")?).await;
    Commit release_publish => crate::services::release_notes::release_publish(app.clone(), a.get("repo")?, a.get("plugin")?, a.get("ask")?).await;
    Commit commit_cancel => commit_queue::commit_cancel(app.clone(), app.state(), a.get("id")?);
    View git_big_files => git_maintenance::git_big_files(app.clone(), a.get("repo")?).await;
    Desktop git_remove_from_history => git_maintenance::git_remove_from_history(app.clone(), a.get("repo")?, a.get("paths")?).await;
    Desktop git_squash_history => git_maintenance::git_squash_history(app.clone(), a.get("repo")?, a.get::<Option<String>>("message")?.unwrap_or_default()).await;
    Desktop git_compact => git_maintenance::git_compact(app.clone(), a.get("repo")?).await;
    // The Secrets tab: what a commit would take checked for secrets, each dealt with (a variable used for it, its file
    // ignored, or marked as not secret), and the branch's history checked, a value replaced in every commit on request.
    // Values never leave this computer: findings carry them masked, and fixes find them again here.
    View secrets_check => crate::services::secret_scan::secrets_check(app.clone(), a.get("repo")?, a.get("files")?).await;
    View secrets_history => crate::services::secret_scan::secrets_history(app.clone(), a.get("repo")?).await;
    Work secrets_draft => crate::services::secret_scan::secrets_draft(app.clone(), a.get("repo")?, a.get("file")?, a.get("line")?, a.get("hash")?, a.get("way")?, a.get("name")?).await;
    Work secrets_fix => crate::services::secret_scan::secrets_fix(app.clone(), a.get("repo")?, a.get("file")?, a.get("line")?, a.get("hash")?, a.get("way")?, a.get("name")?, a.get::<Option<bool>>("keep")?.unwrap_or(false)).await;
    Work secrets_not_secret => crate::services::secret_scan::secrets_not_secret(app.clone(), a.get("repo")?, a.get("file")?, a.get("hash")?, a.get::<Option<String>>("what")?.unwrap_or_default()).await;
    Desktop secrets_ignore => crate::services::secret_scan::secrets_ignore(app.clone(), a.get("repo")?, a.get("file")?).await;
    Desktop secrets_remove_from_history => crate::services::secret_scan::secrets_remove_from_history(app.clone(), a.get("repo")?, a.get("hashes")?).await;
    // The open project, a file of it or one of its repositories opened in VS Code or GitKraken, on this computer
    Desktop open_in_tool => beside::open_in_tool(app, a.get("tool")?, a.get("file")?, a.get("line")?, a.get("repo")?).await;
    Desktop git_force_push => git_maintenance::git_force_push(app.clone(), a.get("repo")?).await;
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
    Commit explorer_delete => explorer::explorer_delete(app, a.get("path")?, a.get("project")?).await;
    Commit git_restore_all => git_controller::git_restore_all(a.get("repo")?, a.get("kept")?, app.state()).await;

    // The app's own screens, run here for the browser and shown there (remote/screens.rs).
    BrowserOnly remote_screen_open => crate::remote::screens::open(app, from, a.get("width")?, a.get("height")?, a.get("pixelsPerPoint")?);
    BrowserOnly remote_screen_input => crate::remote::screens::input(app, from, a.get("id")?, a.get("input")?);
    BrowserOnly remote_screen_frame => crate::remote::screens::frame(app, from, a.get("id")?, a.get("since")?, a.get::<Option<bool>>("packed")?.unwrap_or(false)).await;
    BrowserOnly remote_screen_close => crate::remote::screens::close(app, from, a.get("id")?);

    // The desktop's window only.
    Desktop set_securitykey => crate::appdata::set_securitykey(app.clone(), app.state(), &a.get::<String>("securityKey")?).await;
    Desktop delete_securitykey => crate::appdata::delete_securitykey().await;
    Desktop save_app_data => crate::appdata::save_app_data(app.clone(), app.state(), a.get("data")?).await;
    Desktop save_project_data => projects::save_project_data(a.get("data")?, app.clone()).await;
    // Opening and closing projects stay on the desktop until its window can follow a project changed elsewhere.
    Desktop add_project => projects::add_project(app.clone(), app.state(), &a.get::<String>("name")?).await;
    Desktop add_projects_multi => projects::add_projects_multi(app.clone(), app.state()).await;
    Desktop convert_all_pages => crate::services::page_format::convert_all_pages(app.state()).await;
    Desktop remove_project => projects::remove_project(app.clone(), app.state(), &a.get::<String>("path")?).await;
    Work clear_current_project => projects::clear_current_project(app.clone(), app.state()).await;
    Desktop greet => Ok::<_, String>(projects::greet(&a.get::<String>("name")?));
    // The desktop window says it has sent its changes, as it closes.
    Desktop close_ready => {
        shared_data::close_ready();
        Ok::<_, String>(())
    };
    // Previews stream from 127.0.0.1, which a browser elsewhere can't reach.
    Desktop get_file_server_base => file_server::get_file_server_base();
    // Opens the desktop's own file manager.
    Desktop explorer_reveal => explorer::explorer_reveal(app.clone(), app.state(), a.get("path")?).await;
    // The file itself on the desktop's clipboard.
    Desktop explorer_copy => explorer::explorer_copy(app, app.state(), a.get("path")?).await;
    // Opens a page in the desktop's browser. A remote browser opens links itself.
    Desktop open_url => crate::services::browser::open_url(app, a.get("url")?).await;
    // The desktop's own clipboard.
    Desktop copy_image => clipboard::copy_image(app, a.bytes()).await;
    Desktop copy_text => clipboard::copy_text(app, a.get("text")?).await;
    Desktop copy_html => clipboard::copy_html(app, a.get("html")?, a.get("text")?).await;
    Desktop copy_image_url => clipboard::copy_image_url(app, a.get("url")?).await;
    Desktop read_clipboard_text => clipboard::read_text(app).await;
    // Pictures and files put into a page: pasted from the desktop's clipboard, or dropped from its file manager (with
    // `context`, into another markdown field: a task's, a part's).
    Desktop page_media_paste => crate::services::page_media::page_media_paste(app).await;
    Desktop page_media_import => crate::services::page_media::page_media_import(app.state(), a.get("files")?, a.get("context")?).await;
    // Saves to a file chosen in the desktop's own save dialog. A remote browser saves exports itself.
    Desktop export_save => page_export::export_save(app.clone(), a.bytes(), &a.headers).await;
    Desktop export_copy_file => page_export::export_copy_file(app.clone(), a.bytes(), &a.headers).await;
    Desktop check_update => updates::check_update(app.clone()).await;
    Desktop install_update => updates::install_update(app.clone()).await;
    Desktop send_feedback => myfi::send_feedback(a.get("message")?).await;
    Desktop myfi_sign_in_start => myfi::myfi_sign_in_start().await;
    Desktop myfi_sign_in_wait => myfi::myfi_sign_in_wait().await;
    Desktop myfi_sign_in_cancel => myfi::myfi_sign_in_cancel().await;
    Desktop myfi_sign_out => myfi::myfi_sign_out(app.clone()).await;
    // Turning Remote Connections on and off, and changing what a browser may do. Approving and removing browsers
    // are for browsers too, since an approved browser may do both.
    Desktop remote_status => crate::remote::service::remote_status(app.clone()).await;
    Desktop remote_set_enabled => crate::remote::service::remote_set_enabled(app.clone(), a.get("enabled")?, a.get("name")?).await;
    Desktop remote_browser_allow => crate::remote::service::remote_browser_allow(app.clone(), a.get("key")?).await;
    Desktop remote_browser_level => crate::remote::service::remote_browser_level(app.clone(), a.get("key")?, a.get("level")?).await;
    Desktop remote_browser_disconnect => crate::remote::service::remote_browser_disconnect(app.clone(), a.get("key")?).await;
    Desktop remote_log => crate::remote::service::remote_log(app.clone()).await;
    Desktop remote_settings => crate::remote::service::remote_settings(app.clone(), a.get("settings")?).await;
    // The account's other computers this one connects to, and commands sent on to them (at the level each gave this
    // one there): the desktop's alone, so a browser can't reach past this computer.
    // Variables synced between your computers: the window's switches and lists, and the exchange another computer
    // approved for sync asks for.
    Desktop sync_status => crate::remote::variable_sync::sync_status(app.clone()).await;
    Desktop sync_set => crate::remote::variable_sync::sync_set(app.clone(), a.get("scope")?, a.get("name")?, a.get("on")?).await;
    Desktop sync_computer => crate::remote::variable_sync::sync_computer(app.clone(), a.get("key")?, a.get("on")?).await;
    Desktop sync_resolve => crate::remote::variable_sync::sync_resolve(
        app.clone(), a.get("scope")?, a.get::<Option<String>>("env")?.unwrap_or_default(), a.get("name")?, a.get("choice")?,
    ).await;
    Desktop sync_link => crate::remote::variable_sync::sync_link(app.clone(), a.get("syncId")?).await;
    Desktop sync_now => crate::remote::variable_sync::sync_now(app.clone()).await;
    Sync sync_exchange => match from.browser() {
        Some(caller) => crate::remote::variable_sync::sync_exchange(app, caller, serde_json::from_value(Value::Object(a.values.clone())).map_err(|err| err.to_string())?).await,
        None => Err(String::from("Only your other computers sync this way.")),
    };
    Desktop peer_list => crate::remote::peers::peer_list(app.clone()).await;
    Desktop peer_connect => crate::remote::peers::peer_connect(app.clone(), a.get("desktopId")?).await;
    Desktop peer_disconnect => crate::remote::peers::peer_disconnect(app.clone(), a.get("desktopId")?).await;
    Desktop peer_forget => crate::remote::peers::peer_forget(app.clone(), a.get("desktopId")?).await;
    Desktop peer_allow => crate::remote::peers::peer_allow(app.clone(), a.get("desktopId")?, a.get("on")?, a.get("code")?).await;
    Desktop peer_sync => crate::remote::peers::peer_sync(app.clone(), a.get("desktopId")?).await;
    Desktop peer_trust_key => crate::remote::peers::peer_trust_key(app.clone(), a.get("desktopId")?, a.get("code")?).await;
    Desktop peer_matches => crate::remote::peers::peer_matches(app.clone()).await;
    Desktop peer_request => crate::remote::peers::peer_request(
        app, &a.get::<String>("peer")?, &a.get::<String>("cmd")?, a.get::<Option<Value>>("args")?.unwrap_or(Value::Null),
    ).await;
    Desktop plugin_install_catalog => crate::plugins::commands::plugin_install_catalog(app.clone(), a.get("id")?).await;
    Desktop plugin_install_folder => crate::plugins::commands::plugin_install_folder(app.clone(), a.get("folder")?, a.get("manifest")?).await;
    Desktop plugin_inspect_folder => crate::plugins::commands::plugin_inspect_folder(a.get("folder")?).await;
    Desktop plugin_remove => crate::plugins::commands::plugin_remove(app.clone(), a.get("id")?).await;
    Desktop plugin_set_enabled => crate::plugins::commands::plugin_set_enabled(app.clone(), a.get("id")?, a.get("enabled")?).await;
    // Language packs name programs to run, so only the desktop installs or removes them.
    Desktop language_install => languages::language_install(app.clone(), a.get("id")?).await;
    Desktop language_remove => languages::language_remove(app.clone(), a.get("id")?).await;
    // Theme packages are the app's, for every project: installed or removed from the desktop only.
    Desktop theme_install => theme_packages::theme_install(app.clone(), a.get("id")?).await;
    Desktop theme_remove => theme_packages::theme_remove(app.clone(), a.get("id")?).await;
    // Ollama's programs and models are this computer's: started, pulled, deleted and unloaded from the desktop only.
    Desktop ollama_start => ollama::ollama_start(app.clone()).await;
    Desktop ollama_pull => ollama::ollama_pull(app.clone(), a.get("model")?);
    Desktop ollama_pull_cancel => ollama::ollama_pull_cancel(app.clone(), a.get("model")?);
    Desktop ollama_delete => ollama::ollama_delete(app.clone(), a.get("model")?).await;
    Desktop ollama_unload => ollama::ollama_unload(app.clone(), a.get("model")?).await;
    Desktop ollama_keep_alive => ollama::ollama_keep_alive(app.clone(), a.get("value")?).await;
    // Where AI drafts send a project's text, and the keys to do it, are set on the computer only. Testing a provider
    // and refreshing its models are part of setting it up.
    Desktop ai_save_settings => ai::ai_save_settings(app.clone(), a.get("settings")?).await;
    Desktop ai_models => ai::ai_models(app.clone(), a.get("providerId")?).await;
    Desktop ai_test => ai::ai_test(app.clone(), a.get("model")?).await;
    // What each of Claude Code's models runs as now, from its handshake, which asks no model
    Desktop ai_model_versions => ai::ai_model_versions(app.clone(), a.get("providerId")?).await;
    // Tools' AI chats: on the computer only, since a chat's model may change the project's files and run commands
    Desktop ai_chats => ai_chat::ai_chats(app, a.get("project")?);
    Desktop ai_chat_get => ai_chat::ai_chat_get(app, a.get("project")?, a.get("chat")?);
    Desktop ai_chat_new => ai_chat::ai_chat_new(app, a.get("name")?, a.get("model")?, a.get("project")?, a.get("message")?, a.get::<Option<Vec<ai_chat::Attachment>>>("attachments")?.unwrap_or_default(), a.get::<Option<bool>>("auto")?.unwrap_or_default()).await;
    Desktop ai_chat_rename => ai_chat::ai_chat_rename(app, a.get("project")?, a.get("chat")?, a.get("name")?);
    Desktop ai_chat_delete => ai_chat::ai_chat_delete(app, a.get("project")?, a.get("chat")?).await;
    Desktop ai_chat_send => ai_chat::ai_chat_send(app, a.get("project")?, a.get("chat")?, a.get("text")?, a.get::<Option<Vec<ai_chat::Attachment>>>("attachments")?.unwrap_or_default()).await;
    Desktop ai_chat_model => ai_chat::ai_chat_model(app, a.get("project")?, a.get("chat")?, a.get("model")?).await;
    Desktop ai_claude_login => ai::claude_login::ai_claude_login(app).await;
    Desktop ai_plan_usages => ai::plan_usage::ai_plan_usages(app).await;
    Desktop ai_plan_usage => ai::plan_usage::ai_plan_usage(app, &a.get::<String>("provider")?, &a.get::<String>("model")?).await;
    Desktop ai_chat_auto => ai_chat::ai_chat_auto(app, a.get("project")?, a.get("chat")?, a.get("auto")?);
    Desktop ai_chat_stop => ai_chat::ai_chat_stop(app, a.get("chat")?).await;
    Desktop ai_chat_approve => ai_chat::ai_chat_approve(app, a.get("chat")?, a.get("approved")?, a.get("waiting")?);
    // The Git Controller's .gitignore files, which are read and changed on the computer only.
    Desktop git_list_gitignores => git_controller::git_list_gitignores(a.get("repo")?, app.state()).await;
    Desktop git_read_gitignore => git_controller::git_read_gitignore(a.get("repo")?, a.get("file")?, app.state()).await;
    Desktop git_save_gitignore => git_controller::git_save_gitignore(a.get("repo")?, a.get("file")?, a.get("contents")?, app.state()).await;
    Desktop git_check_ignored => git_controller::git_check_ignored(a.get("repo")?, a.get("path")?, app.state()).await;
}

/// Refuses a commit's Run Before Commit script that a browser may not run: anything but the Git Controller's call of
/// the project's own script file, with its parameters, in a trusted project. The desktop's are checked as they're
/// queued (`commit_queue::commit_enqueue`).
fn check_commit_script(
    app: &AppCtx,
    from: &Sender,
    project: Option<&str>,
    script: Option<&commit_queue::JobScript>,
) -> Result<(), String> {
    let Some(job) = script.filter(|script| !script.content.trim().is_empty()) else {
        return Ok(());
    };
    if !from.is_browser() {
        return Ok(());
    }
    require_trusted(app, project)?;
    // Only the Git Controller's call of the project's own script file, with its parameters, runs from here,
    // never other text the browser sent.
    require_script_file(app, project, &job.path)?;
    if !commit_queue::is_script_call(&job.content, &job.path) {
        return Err(String::from("Only the project's own Run Before Commit script can run from here."));
    }
    Ok(())
}

/// Which items a Tasks command is about: `scope` "computer", else the open project's.
fn task_scope(a: &Args) -> Result<tasks::Scope, String> {
    Ok(tasks::Scope::named(a.get::<Option<String>>("scope")?.as_deref()))
}

/// Who may send `name`.
pub(crate) fn access(name: &str) -> Option<Access> {
    COMMANDS
        .iter()
        .find(|(command, _)| *command == name)
        .map(|(_, access)| *access)
}

/// Runs a command from the desktop's own window, or from a remote browser's screen run on this computer (an app
/// context made with `AppCtx::for_browser`), which is the browser's own command.
pub async fn from_window(
    app: &AppCtx,
    window: &str,
    name: &str,
    args: Args,
) -> Result<Value, String> {
    if app.browser_key().is_some() {
        return crate::remote::screens::command(app, name, args).await;
    }
    match access(name) {
        None => Err(format!("Task Proxy has no command '{}'.", name)),
        Some(Access::BrowserOnly) => Err(format!("'{}' is only for remote browsers.", name)),
        Some(Access::Sync) => Err(format!("'{}' is only for your other computers approved for sync.", name)),
        // (Boxed: `run` holds a state for every command, far too big for a thread's stack in a debug build, which
        // overflowed a test's 2 MB, 2026-12-08)
        Some(_) => Box::pin(run(app, &Sender::Window(window.to_string()), name, &args)).await,
    }
}

/// Runs a browser's command, which `remote::dispatch` allowed.
pub(crate) async fn from_browser(
    app: &AppCtx,
    caller: &Caller,
    name: &str,
    args: Args,
) -> Result<Value, String> {
    Box::pin(run(app, &Sender::Browser(caller.clone()), name, &args)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn each_command_is_listed_once() {
        assert!(COMMANDS.len() > 150, "found {} commands", COMMANDS.len());
        let names: HashSet<&str> = COMMANDS.iter().map(|(name, _)| *name).collect();
        assert_eq!(names.len(), COMMANDS.len(), "a command is listed twice");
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
        let raw = Args::raw(vec![1, 2], HashMap::from([("x-kind".into(), "pdf".into())]));
        assert_eq!(raw.bytes(), Some(vec![1, 2]));
        assert_eq!(raw.headers["x-kind"], "pdf");
    }

    #[tokio::test]
    async fn the_window_runs_commands_by_name_but_not_a_browsers_own() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let greeting = from_window(
            &app,
            "taskproxy",
            "greet",
            Args::new(serde_json::json!({ "name": "Pat" })).unwrap(),
        )
        .await
        .unwrap();
        assert!(greeting.as_str().unwrap().contains("Pat"), "{greeting}");
        assert_eq!(
            from_window(&app, "taskproxy", "get_version", Args::default()).await,
            Ok(Value::String(String::from("2.0.0")))
        );
        assert!(
            from_window(
                &app,
                "taskproxy",
                "remote_screen_close",
                Args::new(serde_json::json!({ "id": 1 })).unwrap()
            )
            .await
            .unwrap_err()
            .contains("only for remote browsers")
        );
        assert!(
            from_window(&app, "taskproxy", "no_such_command", Args::default())
                .await
                .unwrap_err()
                .contains("no command")
        );
    }
}
