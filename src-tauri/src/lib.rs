use crate::prelude::*;
use background::background_tasks;
use std::sync::{LazyLock, Mutex};
use tauri::{Emitter, Manager, WindowEvent};
use tracing_subscriber::EnvFilter;

pub mod appdata;
pub mod background;
pub mod common;
pub mod datatypes;
pub mod plugins;
pub mod prelude;
pub mod remote;
pub mod services;
pub mod user_env;
mod web_recovery;

const MAIN_WINDOW_LABEL: &str = "taskproxy";
static DID_SAVE_ON_CLOSE: LazyLock<AtomicBool> = LazyLock::new(|| AtomicBool::new(false));

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new("info").add_directive("keyring=off".parse().unwrap()))
        .init();

    // Setup plugins
    let mut builder = tauri::Builder::default()
        .plugin(
            tauri_plugin_updater::Builder::new()
                .header("Accept", "*/*")
                .unwrap()
                .header("User-Agent", "TauriUpdater/1.0")
                .unwrap()
                .build(),
        )
        .plugin(tauri_plugin_window_state::Builder::new().build())
        .plugin(tauri_plugin_positioner::init())
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init());

    // Setup states
    builder = builder
        .manage(Arc::new(Mutex::new(Vec::<Project>::new())))
        .manage(Arc::new(Mutex::new(TaskProxyData::new())))
        .manage(Arc::new(Mutex::new(ProjectData::new())))
        .manage(Arc::new(Mutex::new(crate::services::EmojiState::default())))
        .manage(crate::services::terminal_controller::TerminalManager::default())
        .manage(crate::services::runs::Runs::default())
        .manage(crate::services::commit_queue::CommitQueue::default())
        .manage(crate::services::shared_data::DataRevs::default())
        .manage(crate::services::task_manager::TaskManagerState::default())
        .manage(crate::remote::Remote::default());

    // Save data on close
    builder = builder.on_window_event(|window, event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            let can_close = DID_SAVE_ON_CLOSE.load(Ordering::SeqCst);
            if can_close {
                return;
            }
            DID_SAVE_ON_CLOSE.store(true, Ordering::SeqCst);
            api.prevent_close();
            let window = window.clone();
            println!("Saving data from window close");
            let app_handle = window.app_handle().clone();
            let _ = window.emit(
                "webui-isclosing",
                "Closing, please wait while we save your data!",
            );
            #[cfg(desktop)]
            {
                use tauri_plugin_window_state::{AppHandleExt, StateFlags};
                let _ = app_handle.save_window_state(StateFlags::all());
            }
            tauri::async_runtime::spawn(async move {
                // The window sends what it has changed and not yet sent, such as a setting changed a moment ago or a
                // draft still being typed, then says it is ready. A window that doesn't answer is waited for only so long.
                let _ = tokio::time::timeout(
                    crate::services::shared_data::CLOSE_WAIT,
                    crate::services::shared_data::CLOSE_READY.notified(),
                )
                .await;
                let app_data = {
                    match app_handle.try_state::<SharedAppData>() {
                        Some(state) => match state.lock() {
                            Ok(data) => Some(data.to_owned()),
                            Err(_) => None,
                        },
                        None => None,
                    }
                };
                let project_data = {
                    match app_handle.try_state::<CurrentProject>() {
                        Some(state) => match state.lock() {
                            Ok(data) => Some(data.to_owned()),
                            Err(_) => None,
                        },
                        None => None,
                    }
                };
                let save_app_data = async {
                    if let Some(app_data) = app_data {
                        let result = save_app_data_to_local_storage(&app_handle, &app_data).await;
                        println!("{:?}", result);
                    }
                };
                let save_project_data = async {
                    if let Some(project_data) = project_data.filter(|data| !data.id.is_empty()) {
                        let result = persist_project_data(project_data, &app_handle).await;
                        println!("{:?}", result);
                    }
                };
                let save_remote_log = crate::remote::save_log(&app_handle);
                let (_save_app_result, _save_project_result, _save_log_result) =
                    join!(save_app_data, save_project_data, save_remote_log);
                println!("Saves complete - Closing window.");
                let _ = window.close();
            });
        }
    });

    // App setup. Tauri keeps only the last setup hook, so all setup belongs here.
    builder = builder.setup(|app| {
        // Where installed language packs are kept, for the editor's language servers.
        crate::services::languages::init(app.handle());
        // Streams project files to the window for previews, so large files such as videos are never sent whole.
        if let Err(err) = crate::services::file_server::start(app.handle().clone()) {
            eprintln!("The file preview server could not start: {}", err);
        }
        // Lets scripts Task Proxy runs open terminals in it, rather than windows of their own.
        if let Err(err) = crate::services::script_api::start(app.handle().clone()) {
            eprintln!("Scripts cannot reach Task Proxy: {}", err);
        }
        // Opt-in, because attaching the inspector during startup can hang the page in WebKitGTK.
        // Devtools can still be opened at any time from the page's context menu.
        #[cfg(debug_assertions)]
        if std::env::var_os("TASKPROXY_DEVTOOLS").is_some()
            && let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL)
        {
            window.open_devtools();
        }
        // A crashed page would leave the window gray for good, so it is loaded again (web_recovery.rs).
        if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
            web_recovery::watch(&window);
        }
        services::terminal_controller::remove_stale_temp_scripts(app.handle());
        // The approved browsers and the log of what they did, for Remote Connections.
        tauri::async_runtime::spawn(crate::remote::load(app.handle().clone()));
        // Spawn background task
        let app_handle = app.handle().clone();
        tauri::async_runtime::spawn(background_tasks(app_handle));
        Ok(())
    });

    // Set commands accessible from JavaScript
    builder
        .invoke_handler(tauri::generate_handler![
            services::shared_data::close_ready,
            plugins::commands::plugin_action,
            plugins::commands::plugin_branch_info,
            plugins::commands::plugin_notifications,
            plugins::commands::plugin_notification_read,
            plugins::commands::plugin_catalog,
            plugins::commands::plugin_host_action,
            plugins::commands::plugin_inspect_folder,
            plugins::commands::plugin_install_catalog,
            plugins::commands::plugin_install_folder,
            plugins::commands::plugin_list,
            plugins::commands::plugin_remove,
            plugins::commands::plugin_render,
            plugins::commands::plugin_save_settings,
            plugins::commands::plugin_use_sign_in,
            plugins::commands::plugin_use_in_project,
            plugins::commands::plugin_settings,
            plugins::commands::plugin_set_enabled,
            appdata::delete_securitykey,
            appdata::get_app_data,
            appdata::has_securitykey,
            appdata::save_app_data,
            appdata::set_securitykey,
            services::emojis::init_emoji_search,
            services::emojis::search_emojis,
            services::git_controller::get_git_changes,
            services::git_controller::get_project_git_status,
            services::git_controller::get_git_repo_status,
            services::ci_status::get_project_ci_status,
            services::ci_status::get_git_repo_ci_status,
            services::git_controller::fetch_project_remotes,
            services::git_controller::get_git_change_stats,
            services::git_controller::get_git_file_diff,
            services::git_controller::get_git_repos,
            services::git_controller::git_pull,
            services::git_controller::git_pull_overwrite,
            services::git_controller::git_push,
            services::git_controller::git_sync,
            services::git_controller::get_git_branches,
            services::git_controller::git_switch_branch,
            services::git_controller::git_create_branch,
            services::git_controller::git_delete_branch,
            services::git_controller::git_merge_branch,
            services::git_controller::get_git_remote_status,
            services::git_controller::git_fetch,
            services::git_controller::git_stash,
            services::git_controller::git_stash_pop,
            services::git_controller::git_delete_file,
            services::git_controller::git_list_gitignores,
            services::git_controller::git_read_gitignore,
            services::git_controller::git_save_gitignore,
            services::git_controller::git_check_ignored,
            services::git_controller::git_restore_file,
            services::git_controller::git_restore_all,
            services::myfi::myfi_account,
            services::myfi::myfi_sign_in_start,
            services::myfi::myfi_sign_in_wait,
            services::myfi::myfi_sign_in_cancel,
            services::myfi::myfi_sign_out,
            remote::service::remote_status,
            remote::service::remote_set_enabled,
            remote::service::remote_browsers,
            remote::service::remote_browser_approve,
            remote::service::remote_browser_remove,
            remote::service::remote_browser_allow,
            remote::service::remote_browser_level,
            remote::service::remote_browser_disconnect,
            remote::service::remote_log,
            remote::service::remote_settings,
            services::projects::greet,
            services::projects::add_project,
            services::projects::add_projects_multi,
            services::projects::get_project_data,
            services::projects::get_project_file,
            services::projects::get_project_file_size,
            services::file_server::get_file_server_base,
            services::browser::open_url,
            services::clipboard::copy_image,
            services::clipboard::copy_text,
            services::clipboard::copy_html,
            services::page_export::export_save,
            services::page_export::export_copy_file,
            services::clipboard::copy_image_url,
            services::projects::get_projects,
            services::project_icons::get_project_icons,
            services::project_icons::get_project_images,
            services::project_icons::set_project_icon,
            services::page_import::import_page_folder,
            services::page_import::plan_page_folder,
            services::page_import::import_page_file,
            services::ai::ai_settings,
            services::ai::ai_save_settings,
            services::ai::ai_models,
            services::ai::ai_test,
            services::ai::ai_write,
            services::ai::ai_review,
            services::ai::ai_cancel,
            services::projects::load_projects,
            services::projects::rename_project,
            services::projects::remove_project,
            services::projects::save_project_data,
            services::projects::clear_current_project,
            services::projects::reload_project_files,
            services::projects::save_project_file,
            services::explorer::explorer_list,
            services::explorer::explorer_read,
            services::explorer::explorer_search,
            services::explorer::explorer_save,
            services::explorer::explorer_create,
            services::explorer::explorer_rename,
            services::explorer::explorer_delete,
            services::explorer::explorer_reveal,
            services::highlight::highlight_open,
            services::highlight::highlight_edit,
            services::highlight::highlight_lines,
            services::highlight::highlight_close,
            services::highlight::highlight_symbols,
            services::languages::language_installed,
            services::languages::language_catalog,
            services::languages::language_install,
            services::languages::language_remove,
            services::lsp::lsp_open,
            services::lsp::lsp_change,
            services::lsp::lsp_close,
            services::lsp::lsp_saved,
            services::lsp::lsp_request,
            services::projects::search_project_files,
            services::script_controller::get_scripts,
            services::runs::run_script,
            services::runs::get_runs,
            services::runs::get_run_output,
            services::runs::stop_run,
            services::runs::kill_all_scripts,
            services::runs::clear_run_output,
            services::runs::remove_run,
            services::runs::remove_finished_page_scripts,
            services::commit_queue::commit_enqueue,
            services::commit_queue::commit_jobs,
            services::commit_queue::commit_cancel,
            services::shared_data::patch_app_data,
            services::shared_data::patch_project_data,
            services::page_scripts::page_script_preview,
            services::page_scripts::run_page_script,
            services::favorites::favorite_candidates,
            services::favorites::favorite_script,
            services::favorites::run_favorite,
            services::performance::script_performance_info,
            services::terminal_controller::write_terminal_input,
            services::terminal_controller::resize_terminal,
            services::task_manager::list_processes,
            services::task_manager::stop_process,
            services::task_manager::close_task_manager,
            services::terminal_controller::get_powershell_status,
            services::terminal_controller::auto_install_powershell,
            services::updates::get_version,
            services::updates::check_update,
            services::updates::install_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                // Exiting skips destructors, which would leave scripts and temp files behind.
                let manager = app_handle
                    .state::<services::terminal_controller::TerminalManager>()
                    .processes
                    .clone();
                tauri::async_runtime::block_on(services::terminal_controller::shutdown(manager));
                tauri::async_runtime::block_on(services::lsp::stop_all());
            }
        });
}
