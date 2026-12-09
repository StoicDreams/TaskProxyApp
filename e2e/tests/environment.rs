//! The user's environment as a new session would have it, read from the real login shell and systemd.
#![cfg(unix)]

use taskproxy_e2e::this_computer;

fn vars(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
}

fn get<'a>(vars: &'a [(String, String)], name: &str) -> Option<&'a str> {
    vars.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

#[cfg(target_os = "linux")]
#[test]
fn a_variable_added_to_environment_d_after_the_app_started_is_read() {
    this_computer();
    assert!(
        taskproxy::e2e::environment_generators().iter().any(|path| std::path::Path::new(path).is_file()),
        "systemd's environment generator isn't on this computer"
    );
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".config/environment.d");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("50-tool.conf"),
        "TASKPROXY_TEST_TOOL=/opt/tool\nTASKPROXY_TEST_PATH=/opt/tool/bin:${TASKPROXY_TEST_PATH}\n",
    )
    .unwrap();
    let base = vars(&[
        ("HOME", home.path().to_str().unwrap()),
        ("XDG_CONFIG_HOME", home.path().join(".config").to_str().unwrap()),
        ("PATH", "/usr/bin:/bin"),
        ("TASKPROXY_TEST_PATH", "/usr/bin:/bin"),
        ("SHELL", "/bin/sh"),
    ]);
    // A list of the test's own is extended in place of PATH, which the machine's files may set outright.
    let fresh = taskproxy::e2e::environment_d(&base);
    assert_eq!(get(&fresh, "TASKPROXY_TEST_TOOL"), Some("/opt/tool"));
    assert_eq!(get(&fresh, "TASKPROXY_TEST_PATH"), Some("/opt/tool/bin:/usr/bin:/bin"));
}

#[test]
fn a_variable_a_login_shell_profile_sets_is_read() {
    this_computer();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        home.path().join(".profile"),
        "echo 'a profile that prints'\nexport TASKPROXY_TEST_PROFILE=yes\nexport PATH=\"/opt/profile/bin:$PATH\"\n",
    )
    .unwrap();
    let base = vars(&[
        ("HOME", home.path().to_str().unwrap()),
        ("XDG_CONFIG_HOME", home.path().join(".config").to_str().unwrap()),
        ("PATH", "/usr/bin:/bin"),
        ("SHELL", "/bin/sh"),
        ("ENV", ""),
    ]);
    let fresh = taskproxy::e2e::login_shell(&base).expect("the shell's environment");
    assert_eq!(get(&fresh, "TASKPROXY_TEST_PROFILE"), Some("yes"));
    assert!(get(&fresh, "PATH").unwrap().starts_with("/opt/profile/bin:"), "{:?}", get(&fresh, "PATH"));
}

/// This Linux says what it is (`/etc/os-release`), so Setup offers its package manager's install steps.
#[cfg(target_os = "linux")]
#[test]
fn this_linux_says_what_it_is() {
    use taskproxy::os::Os;
    let release = this_computer().os_release().expect("/etc/os-release isn't on this computer");
    assert!(release.lines().any(|l| l.starts_with("ID=")), "{release}");
}
