//! Phase 0 of the Hybrid Native UI Plan: does a FabricUI window with a webview inside it work on every platform?
//!
//! `cargo run` opens the window for this platform: winit on Windows and macOS, GTK on Linux (X11 and Wayland).
//! `--backend winit` or `--backend gtk` chooses one, and `--check` runs the automatic checks and exits with how
//! they went. `cargo test` drives the native UI headless.

mod gpu;
mod probe;
mod shell;
#[cfg(target_os = "linux")]
mod gtk_shell;
mod winit_shell;

/// The page the webview shows.
pub const PAGE: &str = include_str!("page.html");

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let check = args.iter().any(|arg| arg == "--check");
    let backend = args.iter().position(|arg| arg == "--backend").and_then(|at| args.get(at + 1)).cloned();
    let backend = backend.unwrap_or_else(|| if cfg!(target_os = "linux") { "gtk".into() } else { "winit".into() });
    let code = match backend.as_str() {
        #[cfg(target_os = "linux")]
        "gtk" => gtk_shell::run(check),
        "winit" => winit_shell::run(check),
        other => {
            eprintln!("No backend named {other}: use winit, or gtk on Linux.");
            2
        }
    };
    std::process::exit(code);
}
