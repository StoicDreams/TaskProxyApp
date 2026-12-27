//! Proxy Terminal as a console program (see Cargo.toml). Task Proxy starts it as it starts its own program elsewhere:
//! `--proxy-terminal`, then PowerShell's arguments.

/// The argument Task Proxy's own program takes to run Proxy Terminal (`services::script_shell::PROXY_TERMINAL_ARG`).
const PROXY_TERMINAL_ARG: &str = "--proxy-terminal";

/// The arguments as Proxy Terminal takes them, its program's name first.
fn arguments(mut args: Vec<String>) -> Vec<String> {
    if args.get(1).is_some_and(|arg| arg == PROXY_TERMINAL_ARG) {
        args.remove(0);
    }
    args
}

fn main() {
    std::process::exit(proxsh::cli::main_with(arguments(std::env::args().collect())));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Started as Task Proxy starts it, or by hand, the arguments after its name are the script's.
    #[test]
    fn task_proxys_argument_is_taken_as_the_programs_name() {
        let args = |list: &[&str]| arguments(list.iter().map(|a| a.to_string()).collect());
        assert_eq!(args(&["t.exe", PROXY_TERMINAL_ARG, "-File", "a.ps1"])[1..], ["-File", "a.ps1"]);
        assert_eq!(args(&["t.exe", "-File", "a.ps1"])[1..], ["-File", "a.ps1"]);
        assert_eq!(args(&["t.exe"]), ["t.exe"]);
    }
}
