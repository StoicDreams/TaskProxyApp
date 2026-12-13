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
#[cfg(unix)]
use std::time::Duration;

/// How long reading the environment may take before the app's own is used instead.
#[cfg(unix)]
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

/// Runs a program for what it prints, as reading the environment does: its output, when it ended well within
/// `READ_LIMIT`.
pub(crate) type Runner<'a> = &'a dyn Fn(&crate::os::Spec) -> Option<Vec<u8>>;

/// `Runner` on this computer.
#[cfg(unix)]
fn run_here(spec: &crate::os::Spec) -> Option<Vec<u8>> {
    use crate::os::Os;
    crate::os::ThisComputer::default()
        .run(spec, Some(READ_LIMIT))
        .ok()
        .filter(|ran| ran.success())
        .map(|ran| ran.stdout)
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
    session_env(base, &run_here, &|path| path.is_file())
}

/// The environment a new session would have, from `base`: systemd's `environment.d`, then the login shell.
#[cfg(unix)]
pub(crate) fn session_env(
    base: &[(String, String)],
    run: Runner<'_>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<Vec<(String, String)>> {
    let after_systemd = with_vars(base, environment_d(base, run, is_file));
    Some(login_shell(&after_systemd, run).unwrap_or(after_systemd))
}

/// Where systemd's environment generator is.
#[cfg(unix)]
pub(crate) const GENERATORS: [&str; 2] = [
    "/usr/lib/systemd/user-environment-generators/30-systemd-environment-d-generator",
    "/lib/systemd/user-environment-generators/30-systemd-environment-d-generator",
];

/// What systemd's `environment.d` files set (`~/.config/environment.d`, `/etc/environment.d`, ...), worked out by
/// systemd's own generator from `base`, as it does when a session starts. Nothing where there's no systemd.
#[cfg(unix)]
pub(crate) fn environment_d(
    base: &[(String, String)],
    run: Runner<'_>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Vec<(String, String)> {
    let Some(generator) = GENERATORS.into_iter().find(|path| is_file(Path::new(path))) else {
        return Vec::new();
    };
    let spec = crate::os::Spec::new(generator)
        .start_env(crate::os::StartEnv::Empty)
        .envs(base.iter().map(|(n, v)| (n.clone(), Some(v.clone()))));
    run(&spec)
        .map(|out| parse_lines(&String::from_utf8_lossy(&out)))
        .unwrap_or_default()
}

/// The marker a login shell prints before its environment.
#[cfg(unix)]
const MARKER: &str = "__TASKPROXY_ENVIRONMENT__";

/// The environment the user's login shell has, started from `base`: interactive too, so `.bashrc` and `.zshrc` load,
/// where many installers add their folders, and on macOS `/etc/paths` through `path_helper`.
#[cfg(unix)]
pub(crate) fn login_shell(base: &[(String, String)], run: Runner<'_>) -> Option<Vec<(String, String)>> {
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
    let spec = crate::os::Spec::new(shell)
        .args([
            "-l".to_string(),
            "-i".to_string(),
            "-c".to_string(),
            format!("printf '\\n%s\\n' {MARKER}; env -0"),
        ])
        .start_env(crate::os::StartEnv::Empty)
        .envs(base.iter().map(|(n, v)| (n.clone(), Some(v.clone()))));
    parse_env0(&run(&spec)?, MARKER)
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
    use super::{EnumStep, RegistryVar, enum_step};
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
            match enum_step(result) {
                EnumStep::Read => {}
                EnumStep::End => break,
                // (One value that couldn't be read, such as one that grew between the two reads: the rest are still
                // read, where every value after it, PATH perhaps, was dropped)
                EnumStep::Skip => {
                    index += 1;
                    continue;
                }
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

/// What reading a registry key's values does after one answer (`RegEnumValueW`'s): reads that value, stops at the end
/// (`ERROR_NO_MORE_ITEMS`) or at a key it can't read, else skips the value it couldn't read.
#[cfg(any(windows, test))]
#[derive(Debug, PartialEq)]
enum EnumStep {
    Read,
    Skip,
    End,
}

#[cfg(any(windows, test))]
fn enum_step(code: u32) -> EnumStep {
    // (ERROR_SUCCESS, ERROR_MORE_DATA and ERROR_NO_MORE_ITEMS)
    match code {
        0 => EnumStep::Read,
        234 => EnumStep::Skip,
        _ => EnumStep::End,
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

    /// A registry value that couldn't be read (it grew between the two reads) is passed over, and the values after it
    /// still read: every value after it was dropped, PATH among them perhaps.
    #[test]
    fn a_registry_value_that_cant_be_read_is_skipped_not_the_rest() {
        assert_eq!(enum_step(0), EnumStep::Read);
        assert_eq!(enum_step(234), EnumStep::Skip);
        assert_eq!(enum_step(259), EnumStep::End);
        assert_eq!(enum_step(5), EnumStep::End, "access denied: the key can't be read");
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

    /// What a played runner was asked to run.
    #[cfg(unix)]
    type Asked = std::sync::Arc<std::sync::Mutex<Vec<crate::os::Spec>>>;

    /// A runner standing in for the programs: what each prints, by program, recording what it was started with.
    #[cfg(unix)]
    fn played(
        answers: Vec<(&'static str, &'static [u8])>,
    ) -> (impl Fn(&crate::os::Spec) -> Option<Vec<u8>>, Asked) {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = seen.clone();
        let run = move |spec: &crate::os::Spec| {
            kept.lock().unwrap().push(spec.clone());
            answers
                .iter()
                .find(|(program, _)| *program == spec.program)
                .map(|(_, out)| out.to_vec())
        };
        (run, seen)
    }

    #[cfg(unix)]
    #[test]
    fn systemds_generator_is_run_with_the_base_environment_alone_and_its_lines_read() {
        let generator = GENERATORS[0];
        let (run, seen) = played(vec![(
            generator,
            b"TASKPROXY_TEST_TOOL=/opt/tool\nTASKPROXY_TEST_PATH=/opt/tool/bin:/usr/bin\n",
        )]);
        let base = vars(&[("HOME", "/home/a"), ("TASKPROXY_TEST_PATH", "/usr/bin")]);
        let found = environment_d(&base, &run, &|path| path == Path::new(generator));
        assert_eq!(
            found,
            vars(&[
                ("TASKPROXY_TEST_TOOL", "/opt/tool"),
                ("TASKPROXY_TEST_PATH", "/opt/tool/bin:/usr/bin")
            ])
        );
        let spec = seen.lock().unwrap()[0].clone();
        assert_eq!(spec.start_env, crate::os::StartEnv::Empty, "nothing of Task Proxy's own");
        assert_eq!(
            spec.env,
            base.iter()
                .map(|(n, v)| (n.clone(), Some(v.clone())))
                .collect::<Vec<_>>()
        );
        // Without systemd there's nothing to run
        let (run, seen) = played(Vec::new());
        assert!(environment_d(&base, &run, &|_| false).is_empty());
        assert!(seen.lock().unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn the_users_login_shell_is_asked_interactively_and_what_its_profiles_print_is_left_out() {
        let (run, seen) = played(vec![(
            "/usr/bin/zsh",
            b"a profile that prints\n\n__TASKPROXY_ENVIRONMENT__\nTASKPROXY_TEST_PROFILE=yes\0PATH=/opt/profile/bin:/usr/bin\0",
        )]);
        let base = vars(&[("SHELL", "/usr/bin/zsh"), ("PATH", "/usr/bin")]);
        let fresh = login_shell(&base, &run).expect("the shell's environment");
        assert_eq!(
            fresh,
            vars(&[
                ("TASKPROXY_TEST_PROFILE", "yes"),
                ("PATH", "/opt/profile/bin:/usr/bin")
            ])
        );
        let spec = seen.lock().unwrap()[0].clone();
        assert_eq!(&spec.args[..3], ["-l", "-i", "-c"]);
        assert!(spec.args[3].contains(MARKER) && spec.args[3].ends_with("env -0"));
        assert_eq!(spec.start_env, crate::os::StartEnv::Empty);
        // A shell that fails, or isn't there, leaves the environment as systemd's left it
        let (run, _) = played(Vec::new());
        let generator = GENERATORS[1];
        let (with_generator, _) = played(vec![(generator, b"A=1\n")]);
        assert_eq!(login_shell(&base, &run), None);
        let both = |spec: &crate::os::Spec| with_generator(spec).or_else(|| run(spec));
        assert_eq!(
            session_env(&base, &both, &|path| path == Path::new(generator)),
            Some(with_vars(&base, vars(&[("A", "1")])))
        );
    }
}
