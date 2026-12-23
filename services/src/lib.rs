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

/// Runs Proxy Terminal when Task Proxy's program was started for it (`--proxy-terminal` first, as Task Proxy starts
/// its own program to run a PowerShell script without PowerShell, `services::script_shell`), giving its exit code.
pub fn run_proxy_terminal(args: &[String]) -> Option<i32> {
    (args.get(1).map(String::as_str) == Some(services::script_shell::PROXY_TERMINAL_ARG))
        .then(|| proxsh::cli::main_with(args[1..].to_vec()))
}
