//! What the end-to-end tests (`e2e/`, the `taskproxy-e2e` crate) check on the real computer, which this crate's own
//! tests only play (`os::Played`): real programs, pseudo-terminals and process groups, the user's login shell and
//! systemd's environment, PowerShell running the `TaskProxy` module, the process list and script limits, network
//! addresses, and CI servers. Built only with the `e2e` feature, which only that crate turns on; never in the app.
//!
//! The rest they reach through the public `os` module (`ThisComputer`, the `Os` trait).

use crate::os::Os;
use std::net::IpAddr;
use std::path::Path;

pub use crate::services::script_api::HeardTerminal;

/// Where systemd's environment generator may be.
#[cfg(unix)]
pub fn environment_generators() -> [&'static str; 2] {
    crate::user_env::GENERATORS
}

/// What systemd's generator on this computer makes of `base`.
#[cfg(unix)]
pub fn environment_d(base: &[(String, String)]) -> Vec<(String, String)> {
    crate::user_env::environment_d(base, &run_here, &|path| path.is_file())
}

/// The environment the login shell `base` names has, started from `base`.
#[cfg(unix)]
pub fn login_shell(base: &[(String, String)]) -> Option<Vec<(String, String)>> {
    crate::user_env::login_shell(base, &run_here)
}

#[cfg(unix)]
fn run_here(spec: &crate::os::Spec) -> Option<Vec<u8>> {
    crate::os::ThisComputer::default()
        .run(spec, Some(std::time::Duration::from_secs(5)))
        .ok()
        .filter(|ran| ran.success())
        .map(|ran| ran.stdout)
}

/// Whether a language pack's need is met on this computer: `command` found, `check` run with it ending well, and a
/// line of what it printed matching `expect`.
pub fn need_met(command: &str, check: &[&str], expect: Option<&str>) -> bool {
    crate::services::languages::need_met_for_e2e(command, check, expect)
}

/// A program by its name, on the PATH a program started now gets, or at one of `paths`.
pub fn find_program(command: &str, paths: &[&str]) -> Option<std::path::PathBuf> {
    let paths: Vec<String> = paths.iter().map(|path| path.to_string()).collect();
    crate::services::languages::find_program(&crate::os::ThisComputer::default(), command, &paths)
}

/// The `TaskProxy` PowerShell module scripts get.
pub fn script_module() -> &'static str {
    crate::services::script_api::MODULE
}

/// `PSModulePath` with `modules` first.
pub fn module_path(modules: &Path, existing: Option<&str>) -> String {
    crate::services::script_api::module_path(modules, existing)
}

/// The script API's listener, answering only the key `good` and refusing a terminal named `busy`: its address, and
/// each request it let in.
pub fn script_api_listener() -> std::io::Result<(String, std::sync::mpsc::Receiver<HeardTerminal>)> {
    crate::services::script_api::listen_for_e2e()
}

/// Runs an AI command provider's `command` in PowerShell on this computer with `prompt` on its input, as Task Proxy
/// does, and gives its reply.
pub async fn run_ai_command(command: &str, model: &str, prompt: &str) -> Result<String, String> {
    crate::services::ai::run_command_for_e2e(command, model, prompt).await
}

/// The Task Manager's list of this computer's processes, as the window gets it.
pub async fn task_manager_list(ports: bool) -> Result<serde_json::Value, String> {
    crate::services::task_manager::list_for_e2e(ports).await
}

/// Stops a process from the Task Manager, as the window asks.
pub async fn task_manager_stop(pid: u32, started: u64, children: bool, force: bool) -> Result<String, String> {
    crate::services::task_manager::stop_for_e2e(pid, started, children, force).await
}

/// Limits a process on this computer as a script is limited: `lowest` priority or not, to its first `threads` CPU
/// threads (0 for all).
pub fn limit_process(pid: u32, lowest: bool, threads: usize) -> Result<(), String> {
    use crate::services::performance::{Priority, ScriptPerformance};
    let priority = if lowest { Priority::Lowest } else { Priority::Normal };
    crate::services::performance::apply(pid, ScriptPerformance { priority, threads })
}

/// The CPU threads scripts are limited to the first of.
pub fn allowed_cpus() -> Vec<usize> {
    crate::os::ThisComputer::default().cpus()
}

/// This computer's own addresses, as Remote Connections offers them.
pub fn local_addresses() -> Vec<IpAddr> {
    crate::remote::webrtc::local_addresses()
}

/// What GitHub says of the commit the repo at `root` last pushed: its server and commit, and the state found.
pub async fn github_ci_of(root: &Path) -> Result<(String, Option<String>), String> {
    crate::services::ci_status::pushed_ci_for_e2e(root).await
}

/// What gitlab.com says of the newest commit on a public project's default branch.
pub async fn gitlab_ci_of_a_public_project() -> Result<Option<String>, String> {
    crate::services::ci_status::public_gitlab_for_e2e().await
}
