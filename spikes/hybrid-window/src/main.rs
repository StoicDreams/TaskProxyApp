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

/// The backend and whether to run the checks, from the command line.
fn choose(args: &[String], linux: bool) -> (String, bool) {
    let check = args.iter().any(|arg| arg == "--check");
    let backend = args.iter().position(|arg| arg == "--backend").and_then(|at| args.get(at + 1)).cloned();
    (backend.unwrap_or_else(|| if linux { "gtk".into() } else { "winit".into() }), check)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (backend, check) = choose(&args, cfg!(target_os = "linux"));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn linux_uses_gtk_and_other_systems_winit_unless_one_is_named() {
        assert_eq!(choose(&args(&["spike"]), true), ("gtk".into(), false));
        assert_eq!(choose(&args(&["spike"]), false), ("winit".into(), false));
        assert_eq!(choose(&args(&["spike", "--backend", "winit", "--check"]), true), ("winit".into(), true));
        // --backend with nothing after it is the default
        assert_eq!(choose(&args(&["spike", "--backend"]), true).0, "gtk");
    }

    #[test]
    fn the_page_is_built_in() {
        assert!(PAGE.contains("window.hybrid") && PAGE.contains("postMessage"));
    }
}
