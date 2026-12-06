//! The user's environment as a new login session would have it now, for every program Task Proxy starts.
//!
//! A program inherits the environment of the one that starts it, and Task Proxy's was fixed when the desktop session
//! began. An installer that adds a folder to PATH, or sets a variable such as DOTNET_ROOT, writes it where the next
//! session reads it: on Linux `~/.config/environment.d` (systemd) or a shell profile, on macOS a shell profile or
//! `/etc/paths.d`, on Windows the registry. So it's read again each time a program starts, and a tool installed by
//! one script is there for the next without restarting Task Proxy or the session.

use crate::common::{host_env, with_user_tool_dirs};
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

/// How long reading the environment may take before the app's own is used instead.
const READ_LIMIT: Duration = Duration::from_secs(5);

/// Variables a shell sets for itself, which mean nothing to a program started elsewhere.
const SHELL_OWN: &[&str] = &[
    "PWD",
    "OLDPWD",
    "SHLVL",
    "_",
    "PS1",
    "PS2",
    "PS3",
    "PS4",
    "PROMPT_COMMAND",
];

/// What a program started now needs over this process's own environment: each variable to set, or to remove (None).
/// The changes that leave an AppImage's own folders out (`host_env`) come first, then the variables a new session
/// would have that differ from this process's, then the user's tool folders at the end of PATH.
pub(crate) fn user_env() -> Vec<(String, Option<String>)> {
    let own: Vec<(String, String)> = std::env::vars().collect();
    let mut base = own.clone();
    for (name, value) in host_env() {
        base.retain(|(n, _)| n != name);
        if let Some(value) = value {
            base.push((name.clone(), value.clone()));
        }
    }
    let fresh = read_session_env(&base).unwrap_or_else(|| base.clone());
    let mut changes: Vec<(String, Option<String>)> = host_env().to_vec();
    for (name, value) in changed(&own, &fresh) {
        changes.retain(|(n, _)| *n != name);
        changes.push((name, Some(value)));
    }
    let path = changes
        .iter()
        .rev()
        .find(|(name, _)| is_path(name))
        .and_then(|(_, value)| value.clone().map(OsString::from))
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_default();
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        && let Some(with_dirs) = with_user_tool_dirs(&path, Path::new(&home))
    {
        changes.retain(|(name, _)| !is_path(name));
        changes.push((
            path_name(&own),
            Some(with_dirs.to_string_lossy().into_owned()),
        ));
    }
    changes
}

/// The PATH a program started now gets.
pub(crate) fn user_path() -> OsString {
    user_env()
        .into_iter()
        .rev()
        .find(|(name, _)| is_path(name))
        .and_then(|(_, value)| value.map(OsString::from))
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_default()
}

/// Applies `user_env` to a command.
pub(crate) fn apply(command: &mut std::process::Command) {
    for (name, value) in user_env() {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
}

/// PATH's name, which Windows writes as it likes (`Path`) and reads in any case.
fn is_path(name: &str) -> bool {
    if cfg!(windows) {
        name.eq_ignore_ascii_case("PATH")
    } else {
        name == "PATH"
    }
}

fn path_name(own: &[(String, String)]) -> String {
    own.iter()
        .find(|(name, _)| is_path(name))
        .map_or_else(|| "PATH".to_string(), |(name, _)| name.clone())
}

/// The variables in `fresh` that `own` doesn't have, or has with another value, leaving out a shell's own. Names are
/// compared without case on Windows, as it does.
fn changed(own: &[(String, String)], fresh: &[(String, String)]) -> Vec<(String, String)> {
    let same_name = |a: &str, b: &str| {
        if cfg!(windows) {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    fresh
        .iter()
        .filter(|(name, _)| !SHELL_OWN.contains(&name.as_str()) && !name.starts_with("BASH_FUNC_"))
        .filter(|(name, value)| !own.iter().any(|(n, v)| same_name(n, name) && v == value))
        .cloned()
        .collect()
}

/// Runs `command` with its output read, ending it when it takes longer than `limit`. Its output, when it ended well.
fn output_within(mut command: std::process::Command, limit: Duration) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    // Read apart from the wait, so a full pipe can't hold the program up
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        stdout.read_to_end(&mut out).map(|_| out)
    });
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = reader.join().ok()?.ok()?;
                return status.success().then_some(out);
            }
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// `KEY=VALUE` lines, as systemd's environment generators print them.
fn parse_lines(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(name, _)| valid_name(name))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

/// `env -0`'s output after `marker`: `KEY=VALUE` entries ended by NULs. What a shell's profiles print before the
/// marker is left out.
fn parse_env0(output: &[u8], marker: &str) -> Option<Vec<(String, String)>> {
    let text = String::from_utf8_lossy(output);
    let (_, after) = text.split_once(marker)?;
    let vars: Vec<(String, String)> = after
        .trim_start_matches(['\r', '\n'])
        .split('\0')
        .filter_map(|entry| entry.split_once('='))
        .filter(|(name, _)| valid_name(name))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    (!vars.is_empty()).then_some(vars)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(char::is_whitespace) && !name.contains('\0')
}

/// `base` with `vars` set over it.
fn with_vars(base: &[(String, String)], vars: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut out = base.to_vec();
    for (name, value) in vars {
        out.retain(|(n, _)| *n != name);
        out.push((name, value));
    }
    out
}

#[cfg(unix)]
fn read_session_env(base: &[(String, String)]) -> Option<Vec<(String, String)>> {
    let after_systemd = with_vars(base, environment_d(base));
    Some(login_shell(&after_systemd).unwrap_or(after_systemd))
}

/// What systemd's `environment.d` files set (`~/.config/environment.d`, `/etc/environment.d`, ...), worked out by
/// systemd's own generator from `base`, as it does when a session starts. Nothing where there's no systemd.
#[cfg(unix)]
fn environment_d(base: &[(String, String)]) -> Vec<(String, String)> {
    let Some(generator) = [
        "/usr/lib/systemd/user-environment-generators/30-systemd-environment-d-generator",
        "/lib/systemd/user-environment-generators/30-systemd-environment-d-generator",
    ]
    .into_iter()
    .map(Path::new)
    .find(|path| path.is_file()) else {
        return Vec::new();
    };
    let mut command = std::process::Command::new(generator);
    command.env_clear().envs(base.iter().map(|(n, v)| (n, v)));
    output_within(command, READ_LIMIT)
        .map(|out| parse_lines(&String::from_utf8_lossy(&out)))
        .unwrap_or_default()
}

/// The environment the user's login shell has, started from `base`: interactive too, so `.bashrc` and `.zshrc` load,
/// where many installers add their folders, and on macOS `/etc/paths` through `path_helper`.
#[cfg(unix)]
fn login_shell(base: &[(String, String)]) -> Option<Vec<(String, String)>> {
    const MARKER: &str = "__TASKPROXY_ENVIRONMENT__";
    let shell = base
        .iter()
        .find(|(name, _)| name == "SHELL")
        .map(|(_, value)| value.clone())
        .filter(|shell| !shell.is_empty())
        .unwrap_or_else(|| {
            if cfg!(target_os = "macos") {
                "/bin/zsh"
            } else {
                "/bin/sh"
            }
            .to_string()
        });
    let mut command = std::process::Command::new(shell);
    command
        .args([
            "-l",
            "-i",
            "-c",
            &format!("printf '\\n%s\\n' {MARKER}; env -0"),
        ])
        .env_clear()
        .envs(base.iter().map(|(n, v)| (n, v)));
    parse_env0(&output_within(command, READ_LIMIT)?, MARKER)
}

#[cfg(windows)]
fn read_session_env(base: &[(String, String)]) -> Option<Vec<(String, String)>> {
    let machine = registry::values(
        registry::Root::LocalMachine,
        "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment",
    );
    let user = registry::values(registry::Root::CurrentUser, "Environment");
    Some(from_registry(base, machine, user))
}

/// A variable as the registry holds it: its name, its value, and whether `%NAME%`s in it are expanded.
#[cfg(any(windows, test))]
struct RegistryVar {
    name: String,
    value: String,
    expand: bool,
}

/// The environment Windows gives a new session, from `base` and the machine's and then the user's variables: the
/// user's win, except PATH, which is the machine's then the user's, then anything else `base` has, in that order.
/// `%NAME%`s are filled from the variables as they are then.
#[cfg(any(windows, test))]
fn from_registry(
    base: &[(String, String)],
    machine: Vec<RegistryVar>,
    user: Vec<RegistryVar>,
) -> Vec<(String, String)> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let mut vars = base.to_vec();
    let mut path_parts: Vec<String> = Vec::new();
    // USERNAME is the session's; the machine's copy says SYSTEM
    let take =
        |scope: Vec<RegistryVar>| scope.into_iter().filter(|var| !same(&var.name, "USERNAME"));
    for var in take(machine).chain(take(user)) {
        let value = if var.expand {
            expand_percent(&var.value, &vars)
        } else {
            var.value.clone()
        };
        if same(&var.name, "PATH") {
            path_parts.push(value);
            continue;
        }
        vars.retain(|(name, _)| !same(name, &var.name));
        vars.push((var.name, value));
    }
    if !path_parts.is_empty() {
        let registry_path = path_parts.join(";");
        let current = vars
            .iter()
            .find(|(name, _)| same(name, "PATH"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let merged = merge_windows_paths(&registry_path, &current);
        let name = vars
            .iter()
            .find(|(name, _)| same(name, "PATH"))
            .map_or_else(|| "Path".to_string(), |(n, _)| n.clone());
        vars.retain(|(name, _)| !same(name, "PATH"));
        vars.push((name, merged));
    }
    vars
}

/// Two `;`-separated PATHs as one, each folder once, in its first place, compared without case.
#[cfg(any(windows, test))]
fn merge_windows_paths(first: &str, second: &str) -> String {
    let mut seen = std::collections::HashSet::new();
    first
        .split(';')
        .chain(second.split(';'))
        .filter(|part| {
            !part.is_empty() && seen.insert(part.trim_end_matches('\\').to_ascii_lowercase())
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// `%NAME%`s in `value` filled from `vars` (any case), and left as they are when there's no such variable.
#[cfg(any(windows, test))]
fn expand_percent(value: &str, vars: &[(String, String)]) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let name = &after[..end];
                match vars
                    .iter()
                    .rev()
                    .find(|(n, _)| !name.is_empty() && n.eq_ignore_ascii_case(name))
                {
                    Some((_, found)) => out.push_str(found),
                    None => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(windows)]
mod registry {
    use super::RegistryVar;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ, REG_SZ, RegCloseKey,
        RegEnumValueW, RegOpenKeyExW,
    };

    pub(super) enum Root {
        LocalMachine,
        CurrentUser,
    }

    /// The text variables under `key`, read now. Nothing when the key can't be opened.
    pub(super) fn values(root: Root, key: &str) -> Vec<RegistryVar> {
        let root = match root {
            Root::LocalMachine => HKEY_LOCAL_MACHINE,
            Root::CurrentUser => HKEY_CURRENT_USER,
        };
        let wide: Vec<u16> = key.encode_utf16().chain([0]).collect();
        let mut handle: HKEY = std::ptr::null_mut();
        // SAFETY: the key name ends with a NUL and the handle is written only on success
        if unsafe { RegOpenKeyExW(root, wide.as_ptr(), 0, KEY_READ, &mut handle) } != ERROR_SUCCESS
        {
            return Vec::new();
        }
        let mut vars = Vec::new();
        let mut index = 0;
        loop {
            // Names are at most 16,383 characters; values are read again larger when they don't fit
            let mut name = vec![0u16; 16_384];
            let mut data = vec![0u8; 8_192];
            let (mut name_len, mut data_len, mut kind) =
                (name.len() as u32, data.len() as u32, 0u32);
            // SAFETY: the buffers are as long as the lengths passed say
            let mut result = unsafe {
                RegEnumValueW(
                    handle,
                    index,
                    name.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null(),
                    &mut kind,
                    data.as_mut_ptr(),
                    &mut data_len,
                )
            };
            if result == windows_sys::Win32::Foundation::ERROR_MORE_DATA {
                data = vec![0u8; data_len as usize];
                name_len = name.len() as u32;
                // SAFETY: as above, with the buffer as large as the value said it needs
                result = unsafe {
                    RegEnumValueW(
                        handle,
                        index,
                        name.as_mut_ptr(),
                        &mut name_len,
                        std::ptr::null(),
                        &mut kind,
                        data.as_mut_ptr(),
                        &mut data_len,
                    )
                };
            }
            if result != ERROR_SUCCESS {
                break;
            }
            index += 1;
            if kind != REG_SZ && kind != REG_EXPAND_SZ {
                continue;
            }
            let units: Vec<u16> = data[..data_len as usize]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .take_while(|unit| *unit != 0)
                .collect();
            vars.push(RegistryVar {
                name: String::from_utf16_lossy(&name[..name_len as usize]),
                value: String::from_utf16_lossy(&units),
                expand: kind == REG_EXPAND_SZ,
            });
        }
        // SAFETY: the handle was opened above
        unsafe { RegCloseKey(handle) };
        vars
    }
}

#[cfg(not(any(unix, windows)))]
fn read_session_env(_base: &[(String, String)]) -> Option<Vec<(String, String)>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn only_variables_that_are_new_or_changed_count_and_a_shells_own_dont() {
        let own = vars(&[("PATH", "/usr/bin"), ("HOME", "/home/a"), ("PWD", "/x")]);
        let fresh = vars(&[
            ("PATH", "/home/a/.dotnet:/usr/bin"),
            ("HOME", "/home/a"),
            ("DOTNET_ROOT", "/home/a/.dotnet"),
            ("PWD", "/home/a"),
            ("SHLVL", "2"),
            ("BASH_FUNC_x%%", "() { :; }"),
        ]);
        assert_eq!(
            changed(&own, &fresh),
            vars(&[
                ("PATH", "/home/a/.dotnet:/usr/bin"),
                ("DOTNET_ROOT", "/home/a/.dotnet")
            ])
        );
    }

    #[test]
    fn a_generators_lines_are_read_and_anything_else_is_left_out() {
        let text = "DOTNET_ROOT=/home/a/.dotnet\nPATH=/home/a/.dotnet:/usr/bin\nnot a variable\n=nothing\nEMPTY=\n";
        assert_eq!(
            parse_lines(text),
            vars(&[
                ("DOTNET_ROOT", "/home/a/.dotnet"),
                ("PATH", "/home/a/.dotnet:/usr/bin"),
                ("EMPTY", "")
            ])
        );
    }

    #[test]
    fn a_shells_environment_is_read_after_its_marker_with_values_holding_lines_and_equals() {
        let output =
            b"Welcome!\nDOTNET_ROOT=printed by a profile\n\n__M__\nA=1\0B=two\nlines\0C=x=y\0";
        assert_eq!(
            parse_env0(output, "__M__"),
            Some(vars(&[("A", "1"), ("B", "two\nlines"), ("C", "x=y")]))
        );
        assert_eq!(
            parse_env0(b"no marker", "__M__"),
            None,
            "a shell that failed before it printed"
        );
    }

    #[test]
    fn variables_set_later_win() {
        let base = vars(&[("A", "1"), ("B", "2")]);
        assert_eq!(
            with_vars(&base, vars(&[("B", "3"), ("C", "4")])),
            vars(&[("A", "1"), ("B", "3"), ("C", "4")])
        );
    }

    #[test]
    fn percent_names_are_filled_in_any_case_and_unknown_ones_are_kept() {
        let vars = vars(&[
            ("USERPROFILE", "C:\\Users\\a"),
            ("SystemRoot", "C:\\Windows"),
        ]);
        assert_eq!(
            expand_percent("%userprofile%\\.dotnet;%SYSTEMROOT%\\system32", &vars),
            "C:\\Users\\a\\.dotnet;C:\\Windows\\system32"
        );
        assert_eq!(expand_percent("%NOPE%\\x;50%", &vars), "%NOPE%\\x;50%");
    }

    #[test]
    fn the_registry_gives_the_machines_then_the_users_path_and_the_users_other_variables() {
        let base = vars(&[
            ("Path", "C:\\Windows;C:\\Old"),
            ("USERPROFILE", "C:\\Users\\a"),
            ("USERNAME", "a"),
        ]);
        let reg = |name: &str, value: &str, expand: bool| RegistryVar {
            name: name.into(),
            value: value.into(),
            expand,
        };
        let machine = vec![
            reg("Path", "C:\\Windows;C:\\Program Files\\dotnet\\", false),
            reg("USERNAME", "SYSTEM", false),
            reg("DOTNET_ROOT", "C:\\Program Files\\dotnet", false),
        ];
        let user = vec![
            reg("PATH", "%USERPROFILE%\\.dotnet\\tools", true),
            reg("DOTNET_ROOT", "%USERPROFILE%\\.dotnet", true),
        ];
        let out = from_registry(&base, machine, user);
        let get = |name: &str| {
            out.iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(
            get("PATH"),
            Some("C:\\Windows;C:\\Program Files\\dotnet\\;C:\\Users\\a\\.dotnet\\tools;C:\\Old")
        );
        assert_eq!(
            get("DOTNET_ROOT"),
            Some("C:\\Users\\a\\.dotnet"),
            "the user's own wins"
        );
        assert_eq!(
            get("USERNAME"),
            Some("a"),
            "the session's name, not the machine's SYSTEM"
        );
        assert_eq!(
            out.iter()
                .filter(|(n, _)| n.eq_ignore_ascii_case("PATH"))
                .count(),
            1
        );
    }

    #[test]
    fn a_program_that_takes_too_long_is_ended() {
        if !cfg!(unix) {
            return;
        }
        let mut slow = std::process::Command::new("sh");
        slow.args(["-c", "sleep 5; echo late"]);
        let start = std::time::Instant::now();
        assert_eq!(output_within(slow, Duration::from_millis(200)), None);
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "it didn't wait for the program"
        );
        let mut quick = std::process::Command::new("sh");
        quick.args(["-c", "echo done"]);
        assert_eq!(output_within(quick, READ_LIMIT), Some(b"done\n".to_vec()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_variable_added_to_environment_d_after_the_app_started_is_given_to_programs() {
        let generator = Path::new(
            "/usr/lib/systemd/user-environment-generators/30-systemd-environment-d-generator",
        );
        if !generator.is_file() {
            eprintln!("No systemd environment generator here, so environment.d was not tried.");
            return;
        }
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
            (
                "XDG_CONFIG_HOME",
                home.path().join(".config").to_str().unwrap(),
            ),
            ("PATH", "/usr/bin:/bin"),
            ("TASKPROXY_TEST_PATH", "/usr/bin:/bin"),
            ("SHELL", "/bin/sh"),
        ]);
        // environment.d alone: a machine's login profile may set PATH outright afterwards (as GitHub's runners'
        // /etc/profile does), which the login shell's own test covers. A list of the test's own is extended in place
        // of PATH, which the machine's files may set outright too (Ubuntu reads /etc/environment as
        // 99-environment.conf, after the test's file).
        let fresh = with_vars(&base, environment_d(&base));
        let get = |name: &str| {
            fresh
                .iter()
                .rev()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("TASKPROXY_TEST_TOOL"), Some("/opt/tool"));
        assert_eq!(
            get("TASKPROXY_TEST_PATH"),
            Some("/opt/tool/bin:/usr/bin:/bin")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_variable_a_login_shell_profile_sets_is_given_to_programs() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join(".profile"), "echo 'a profile that prints'\nexport TASKPROXY_TEST_PROFILE=yes\nexport PATH=\"/opt/profile/bin:$PATH\"\n").unwrap();
        let base = vars(&[
            ("HOME", home.path().to_str().unwrap()),
            (
                "XDG_CONFIG_HOME",
                home.path().join(".config").to_str().unwrap(),
            ),
            ("PATH", "/usr/bin:/bin"),
            ("SHELL", "/bin/sh"),
            ("ENV", ""),
        ]);
        let fresh = login_shell(&base).expect("the shell's environment");
        let get = |name: &str| {
            fresh
                .iter()
                .rev()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("TASKPROXY_TEST_PROFILE"), Some("yes"));
        assert!(
            get("PATH").unwrap().starts_with("/opt/profile/bin:"),
            "{:?}",
            get("PATH")
        );
    }
}
