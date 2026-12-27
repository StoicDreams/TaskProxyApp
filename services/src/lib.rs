pub mod app;
pub mod appdata;
pub mod background;
pub mod clock;
pub mod commands;
pub mod common;
pub mod datatypes;
#[cfg(feature = "e2e")]
pub mod e2e;
pub mod events;
pub mod lifecycle;
pub mod memory;
pub mod os;
pub mod plugins;
pub mod prelude;
pub mod remote;
pub mod services;
pub mod shell_view;
pub mod user_env;

/// Proxy Terminal, which Task Proxy runs PowerShell scripts with where PowerShell isn't installed.
pub use proxsh;

/// Runs Proxy Terminal as a program when Task Proxy's was started for it (`--proxy-terminal` first), giving its exit
/// code: only for a script in a terminal window of its own. Every other runs inside Task Proxy (`os::proxy`).
pub fn run_proxy_terminal(args: &[String]) -> Option<i32> {
    if args.get(1).map(String::as_str) != Some(services::script_shell::PROXY_TERMINAL_ARG) {
        return None;
    }
    // (Task Proxy is a window program on Windows, given no console: it opens its own)
    #[cfg(windows)]
    // SAFETY: takes nothing, and only fails when there's a console already.
    unsafe {
        windows_sys::Win32::System::Console::AllocConsole();
    }
    let code = proxsh::cli::main_with(args[1..].to_vec());
    if stays_open(&args[1..]) {
        println!("\nEnded with exit code {code}. Press Enter to close.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    Some(code)
}

/// Whether the window stays open for its output to be read, as PowerShell's does with `-NoExit` (before the script:
/// what follows it is the script's own).
fn stays_open(args: &[String]) -> bool {
    args.iter().take_while(|arg| !arg.eq_ignore_ascii_case("-File")).any(|arg| arg.eq_ignore_ascii_case("-NoExit"))
}

#[cfg(test)]
mod run_proxy_terminal_tests {
    use super::*;

    /// A script's own window stays open for its output to be read; `-NoExit` after the script is the script's own.
    #[test]
    fn a_scripts_window_stays_open_when_asked() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        assert!(stays_open(&args(&["--proxy-terminal", "-NoExit", "-File", "a.ps1"])));
        assert!(!stays_open(&args(&["--proxy-terminal", "-File", "a.ps1", "-NoExit"])));
        assert_eq!(run_proxy_terminal(&args(&["taskproxy", "-File"])), None);
    }
}
