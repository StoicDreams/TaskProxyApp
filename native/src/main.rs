//! Task Proxy: the services (`taskproxy`) in a window drawn by Fabric UI, whose screens also show in remote browsers
//! (remote_screens.rs).
// A window app on Windows: without this, a release build opened a console window beside it, where a click starting a
// selection stopped the app at its next line of output. Debug builds keep the console for their output.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// The app's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

mod account;
mod crash_log;
mod ai;
mod ai_instructions;
mod ai_presets;
mod ai_settings;
mod kept_tab;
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
mod local_models;
mod look;
mod nav_manager;
mod page_manage;
mod page_media;
mod notifications;
mod pages;
mod run_on;
mod saver_art;
mod screen_saver;
mod peer_screen;
mod plugin_page;
mod plugins;
mod process_filters;
mod project_picker;
mod remote;
mod remote_screens;
mod repos;
mod script;
mod settings;
mod shell;
mod single;
mod site_view;
#[cfg(feature = "snapshot")]
mod snapshot;
#[cfg(any(test, feature = "record"))]
mod demo;
#[cfg(feature = "record")]
mod record;
mod task_manager;
mod terminals;
mod tray;
mod ui;
mod sync;
mod variables;
mod webui_md;
#[cfg(any(test, windows))]
mod win_resources;
mod widgets;
mod window_state;
mod winit_window;

use taskproxy::app::AppCtx;

/// The app-local data folder the Tauri app keeps its files in, which the native app shares: it replaces that app.
fn data_dir() -> Result<std::path::PathBuf, String> {
    const IDENTIFIER: &str = "com.stoic-dreams.task-proxy";
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .map(|home| std::path::PathBuf::from(home).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|dir| !dir.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(|home| std::path::PathBuf::from(home).join(".local/share"))
            })
    };
    base.map(|base| base.join(IDENTIFIER))
        .ok_or_else(|| String::from("Could not find the app's data folder."))
}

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
    #[cfg(feature = "snapshot")]
    {
        let args: Vec<String> = std::env::args().collect();
        if snapshot::asked(&args) {
            std::process::exit(snapshot::run(&args));
        }
        #[cfg(feature = "record")]
        if record::asked(&args) {
            std::process::exit(record::run(&args));
        }
    }
    windows_app_id();
    let dir = data_dir();
    if let Ok(dir) = &dir
        && std::fs::create_dir_all(dir).is_ok()
    {
        crash_log::install(dir);
    }
    // One copy at a time: a copy started while one runs shows that one's window instead.
    let listener = match dir.as_deref().map(single::claim) {
        Ok(single::Claim::Other) => return,
        Ok(single::Claim::First(listener)) => listener,
        Err(_) => None,
    };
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
    drop(runtime);
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    #[test]
    fn linux_uses_gtk_unless_winit_is_asked_for_and_other_systems_winit() {
        let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        assert_eq!(super::use_gtk(&args(&["app"])), cfg!(target_os = "linux"));
        assert!(!super::use_gtk(&args(&["app", "--backend", "winit"])));
    }

    #[test]
    fn the_data_folder_is_the_tauri_apps() {
        let dir = super::data_dir().unwrap();
        assert!(
            dir.ends_with("com.stoic-dreams.task-proxy"),
            "{}",
            dir.display()
        );
    }
}
