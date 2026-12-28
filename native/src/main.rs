//! Task Proxy: the services (`taskproxy`) in a window drawn by Fabric UI, whose screens also show in remote browsers
//! (remote_screens.rs).
// A window app on Windows: without this, a release build opened a console window beside it, where a click starting a
// selection stopped the app at its next line of output. Debug builds keep the console for their output.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// The app's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

mod account;
mod crash_log;
mod clock;
mod data_folder;
mod agents;
mod ai;
mod ai_chat;
mod ai_guide;
mod ai_instructions;
mod ai_presets;
mod ai_settings;
mod kept_tab;
mod layout;
mod keys;
mod app_pages;
mod assets;
mod code_block;
mod core;
mod emulator;
mod favorites;
mod files;
mod git;
mod git_model;
#[cfg(target_os = "linux")]
mod gtk_saver;
#[cfg(target_os = "linux")]
mod gtk_window;
mod home;
mod host;
mod icon_search;
mod icons;
mod idle;
mod languages;
mod theme_packages;
mod local_models;
mod logs;
mod look;
mod media_codecs;
mod nav_manager;
mod page_layouts;
mod page_manage;
mod page_media;
mod notifications;
mod pages;
mod panes;
mod parts;
mod path_picker;
mod run_on;
mod save_conflict;
mod saver_art;
mod screen_saver;
mod peer_screen;
mod plugin_page;
mod pickers;
mod plugins;
mod process_filters;
mod processes;
mod project_picker;
mod project_services;
mod protect;
mod remote;
mod runbooks;
mod servers;
mod databases;
mod vpn;
mod setup;
mod triggers;
mod remote_screens;
mod repos;
mod script;
mod graphics;
mod settings;
mod shell;
mod single;
mod site_logins;
mod site_view;
mod webkit_check;
#[cfg(all(target_os = "linux", feature = "web-view"))]
mod webkit_address;
#[cfg(all(target_os = "linux", any(test, feature = "web-view")))]
mod webkit_webgl;
#[cfg(feature = "snapshot")]
mod snapshot;
#[cfg(any(test, feature = "record"))]
mod demo;
mod dependencies;
#[cfg(feature = "record")]
mod record;
#[cfg(any(test, feature = "record"))]
mod repo_setup;
#[cfg(test)]
mod testing;
mod terminals;
mod tests_page;
mod trust;
mod ticket_timer;
#[cfg(test)]
#[allow(dead_code)]
mod mac_runtime;
mod search;
mod tray;
mod ui;
mod sync;
mod tasks;
mod variables;
mod webui_md;
#[cfg(any(test, windows))]
mod win_resources;
mod widgets;
mod window_state;
mod winit_window;

use taskproxy::app::AppCtx;

use data_folder::data_dir;

/// Whether the window is GTK's: on Linux, unless `--backend winit` asks for winit's (X11 only, to check it there).
fn use_gtk(args: &[String]) -> bool {
    cfg!(target_os = "linux")
        && !args
            .windows(2)
            .any(|pair| pair[0] == "--backend" && pair[1] == "winit")
}

/// The app's id on Windows, which its installer gives its shortcuts (cargo-packager's `ApplicationID::Set` with the
/// bundle identifier): with the same id, the window joins the pinned or Start menu shortcut's taskbar button and shows
/// its icon, rather than a button of its own.
#[cfg(windows)]
fn windows_app_id() {
    let id: Vec<u16> = "com.stoic-dreams.task-proxy".encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: a null-terminated UTF-16 string that outlives the call, which copies it.
    unsafe {
        windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(id.as_ptr());
    }
}

#[cfg(not(windows))]
fn windows_app_id() {}

fn main() {
    // Started to run a PowerShell script with Proxy Terminal (where PowerShell isn't installed): only that, before
    // any of the app (its single copy, data folder or window)
    if let Some(code) = taskproxy::run_proxy_terminal(&std::env::args().collect::<Vec<_>>()) {
        std::process::exit(code);
    }
    #[cfg(feature = "snapshot")]
    {
        let args: Vec<String> = std::env::args().collect();
        if snapshot::asked(&args) {
            taskproxy::lifecycle::end_process(snapshot::run(&args));
        }
        #[cfg(feature = "record")]
        if record::asked(&args) {
            taskproxy::lifecycle::end_process(record::run(&args));
        }
    }
    windows_app_id();
    // An AppImage's websites: GLib loads its TLS module from inside it (what the app starts for a script or a program
    // of the computer's doesn't get this, `common::host_env_changes`)
    #[cfg(target_os = "linux")]
    if let (Some(appdir), Ok(exe)) = (std::env::var_os("APPDIR"), std::env::current_exe())
        && let Some(modules) = webkit_check::tls_modules(std::path::Path::new(&appdir), &exe)
    {
        // SAFETY: the process's one thread so far; nothing else reads the environment yet
        unsafe { std::env::set_var("GIO_MODULE_DIR", modules) };
    }
    let dir = data_dir();
    if let Ok(dir) = &dir
        && std::fs::create_dir_all(dir).is_ok()
    {
        // (Logs, chats and settings are kept here: only this user's to read)
        #[cfg(unix)]
        let _ = std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700));
        crash_log::install(dir);
    }
    // One copy at a time: a copy started while one runs shows that one's window instead.
    // (A copy started by an update's restart waits for the copy it replaces to end)
    let replacing = std::env::var_os(single::REPLACES).is_some();
    if replacing {
        // SAFETY: the process's one thread so far; nothing else reads the environment yet
        unsafe { std::env::remove_var(single::REPLACES) };
    }
    // (Started by RunNative.ps1 with a new build: the copy running closes and opens it. Never by the copy it opens)
    let mut replacing = replacing;
    if !replacing
        && std::env::args().any(|arg| arg == single::REPLACE)
        && let Ok(dir) = &dir
    {
        match single::started_to_replace(dir) {
            Ok(Some(wait)) => replacing = wait,
            Ok(None) => return,
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        }
    }
    let claim = |dir: &std::path::Path| if replacing { single::claim_replacing(dir, std::time::Duration::from_secs(60)) } else { single::claim(dir) };
    // (The lock is held until the process ends)
    let (listener, _instance_lock) = match dir.as_deref().map(claim) {
        Ok(single::Claim::Other) => return,
        Ok(single::Claim::First { listener, lock }) => (listener, lock),
        Err(_) => (None, None),
    };
    taskproxy::os::limit_git_network_waits();
    taskproxy::memory::give_back_unused();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("A runtime for the app's work could not start.");
    taskproxy::app::set_runtime(runtime.handle().clone());
    let host = host::NativeHost::default();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(dir, host.clone());
    {
        let _entered = runtime.enter();
        taskproxy::lifecycle::start(&app);
    }
    // Data files from before the stronger key are written again with it, beside everything else
    if let Ok(dir) = app.data_dir() {
        std::thread::spawn(move || taskproxy::appdata::strengthen_older_files(&dir));
    }
    // Remote browsers see the app's own screens, run here (remote_screens.rs)
    taskproxy::remote::screens::serve(&app, std::sync::Arc::new(remote_screens::NativeScreens::new(app.clone())));
    let code = if use_gtk(&std::env::args().collect::<Vec<_>>()) {
        #[cfg(target_os = "linux")]
        {
            gtk_window::run(app, host, listener)
        }
        #[cfg(not(target_os = "linux"))]
        unreachable!()
    } else {
        winit_window::run(app, host, listener)
    };
    end_runtime(runtime);
    single::open_next();
    taskproxy::lifecycle::end_process(code);
}

/// How long the app, once everything is saved, lets work still running finish before it ends.
const END_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// Ends the app's runtime once everything is saved, waiting for its work no longer than `END_WAIT`: work stuck
/// waiting on the network never holds the close (2026-12-18: dropping it waited for every blocking task, and a git
/// fetch stalled on GitHub froze the app on close for good).
fn end_runtime(runtime: tokio::runtime::Runtime) {
    runtime.shutdown_timeout(END_WAIT);
}

#[cfg(test)]
mod tests {
    /// Work that never ends doesn't keep the app from ending.
    #[test]
    fn the_app_ends_though_work_is_stuck() {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).build().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        runtime.spawn_blocking(move || {
            let _ = rx.recv();
        });
        let start = std::time::Instant::now();
        super::end_runtime(runtime);
        assert!(start.elapsed() < super::END_WAIT * 2, "ended after {:?}", start.elapsed());
        drop(tx);
    }

    #[test]
    fn linux_uses_gtk_unless_winit_is_asked_for_and_other_systems_winit() {
        let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        assert_eq!(super::use_gtk(&args(&["app"])), cfg!(target_os = "linux"));
        assert!(!super::use_gtk(&args(&["app", "--backend", "winit"])));
    }
}
