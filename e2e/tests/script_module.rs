//! The `TaskProxy` PowerShell module, run in real PowerShell against the script API's listener.

use std::process::Command;
use taskproxy_e2e::{Os, this_computer};

/// Runs `script` in PowerShell as Task Proxy would, with the module on the module path and the given key.
fn run_script(address: &str, key: Option<&str>, script: &str) -> std::process::Output {
    let pwsh = this_computer().find_pwsh().expect("pwsh isn't installed");
    let modules = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(modules.path().join("TaskProxy")).unwrap();
    std::fs::write(modules.path().join("TaskProxy/TaskProxy.psm1"), taskproxy::e2e::script_module()).unwrap();
    let mut command = Command::new(pwsh);
    command
        // Errors are written plainly, since PowerShell colors and wraps the ones it shows.
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!("try {{ {} }} catch {{ Write-Output \"ERROR: $($_.Exception.Message)\"; exit 1 }}", script),
        ])
        .env(
            "PSModulePath",
            taskproxy::e2e::module_path(modules.path(), std::env::var("PSModulePath").ok().as_deref()),
        )
        .env("TASKPROXY_URL", address)
        .env_remove("TASKPROXY_RUN");
    if let Some(key) = key {
        command.env("TASKPROXY_RUN", key);
    }
    command.output().unwrap()
}

#[test]
fn the_module_opens_a_terminal_from_a_script() {
    let (address, received) = taskproxy::e2e::script_api_listener().unwrap();
    let output = run_script(
        &address,
        Some("good"),
        "if (Get-Command Start-TaskProxyTerminal -ErrorAction SilentlyContinue) { Set-Location ([IO.Path]::GetTempPath()); $r = Start-TaskProxyTerminal -Name iris -Command \"& 'x.ps1'\" -Replace; Write-Output \"opened $($r.terminal) $($r.run)\" } else { Write-Output 'not found' }",
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("opened iris 9"), "{}{}", stdout, String::from_utf8_lossy(&output.stderr));
    let request = received.try_recv().unwrap();
    assert_eq!((request.name.as_str(), request.command.as_str(), request.replace), ("iris", "& 'x.ps1'", true));
    assert!(request.working_directory.is_some_and(|folder| !folder.is_empty()));
}

#[test]
fn the_module_says_why_task_proxy_refused() {
    let (address, received) = taskproxy::e2e::script_api_listener().unwrap();
    let output = run_script(&address, Some("good"), "Start-TaskProxyTerminal -Name busy -Command 'x'");
    assert!(!output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("ERROR: Task Proxy could not open the terminal 'busy'"), "{}", stdout);
    assert!(stdout.contains("still running"), "{}", stdout);
    assert_eq!(received.try_recv().unwrap().name, "busy");
}

#[test]
fn outside_task_proxy_the_module_says_so_and_sends_nothing() {
    let (address, received) = taskproxy::e2e::script_api_listener().unwrap();
    let output = run_script(
        &address,
        None,
        "Write-Output (Test-TaskProxy); Start-TaskProxyTerminal -Name iris -Command 'x'",
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("False"));
    assert!(String::from_utf8_lossy(&output.stdout).contains("only works in scripts Task Proxy runs"));
    assert!(received.try_recv().is_err());
    // A wrong key is refused by the listener.
    let output = run_script(&address, Some("wrong"), "Start-TaskProxyTerminal -Name iris -Command 'x'");
    assert!(String::from_utf8_lossy(&output.stdout).contains("only answers scripts Task Proxy is running"));
    assert!(received.try_recv().is_err());
}
