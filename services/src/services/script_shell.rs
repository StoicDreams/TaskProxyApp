//! Which shell runs a PowerShell script or page block: PowerShell (`pwsh`), or Proxy Terminal (the `proxsh`
//! crate, built into Task Proxy's own program and started as it with `--proxy-terminal`), which runs the PowerShell
//! it can translate. The choice is app data (`app-script-shell`, set in Settings): Automatic (PowerShell when it's
//! installed, else Proxy Terminal), Proxy Terminal (which says what it can't translate and runs that with PowerShell), or
//! PowerShell.

use crate::prelude::*;
use std::collections::HashSet;

/// The app data key holding the choice.
pub(crate) const SETTINGS_KEY: &str = "app-script-shell";

/// The argument that makes Task Proxy's own program run Proxy Terminal (`native/src/main.rs`).
pub const PROXY_TERMINAL_ARG: &str = "--proxy-terminal";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Choice {
    #[default]
    Auto,
    Proxy,
    Pwsh,
}

impl Choice {
    /// The choice in an app data value: "proxy", "pwsh", or anything else for Automatic.
    pub(crate) fn from_value(value: &Value) -> Self {
        match value.as_str() {
            Some("proxy") => Choice::Proxy,
            Some("pwsh") => Choice::Pwsh,
            _ => Choice::Auto,
        }
    }
}

/// What runs a script: its program, and the name Terminals shows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Runner {
    Pwsh(String),
    Proxy(String),
}

impl Runner {
    pub(crate) fn program(&self) -> &str {
        match self {
            Runner::Pwsh(program) | Runner::Proxy(program) => program,
        }
    }

    /// The name Terminals shows for it (`RunInfo::shell`).
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Runner::Pwsh(_) => "PowerShell",
            Runner::Proxy(_) => "Proxy Terminal",
        }
    }

    /// The arguments before the script's own: PowerShell's switches and `-File`, which Proxy Terminal takes as
    /// PowerShell does, after the argument that makes Task Proxy's program run it.
    pub(crate) fn args(&self, switches: &[&str], script: &Path, args: &[String]) -> Vec<String> {
        let mut all = Vec::new();
        if matches!(self, Runner::Proxy(_)) {
            all.push(PROXY_TERMINAL_ARG.to_string());
        }
        all.extend(switches.iter().map(|s| s.to_string()));
        all.push("-File".into());
        all.push(script.to_string_lossy().into_owned());
        all.extend(args.iter().cloned());
        all
    }
}

/// Which runs a script, by the choice, whether PowerShell is installed (its program), Task Proxy's own program
/// (Proxy Terminal's), and whether Proxy Terminal can translate the script (asked only when it would run it).
pub(crate) fn choose(choice: Choice, pwsh: Option<String>, own: Option<String>, translates: impl FnOnce() -> Result<(), String>) -> Result<Runner, String> {
    let proxy = |own: Option<String>, translates: Result<(), String>| match (own, translates) {
        (Some(own), Ok(())) => Ok(Runner::Proxy(own)),
        (None, _) => Err(String::from("Task Proxy can't find its own program to run Proxy Terminal with")),
        (Some(_), Err(why)) => Err(why),
    };
    match (choice, pwsh) {
        (Choice::Pwsh, Some(pwsh)) | (Choice::Auto, Some(pwsh)) => Ok(Runner::Pwsh(pwsh)),
        (Choice::Pwsh, None) => Err("PowerShell is not installed on this system, and Settings says to run scripts with it.".into()),
        // (Proxy Terminal runs what it can't translate with PowerShell itself, saying in the terminal what it can't:
        // 2026-12-15, PowerShell ran it with nothing said)
        (Choice::Proxy, Some(pwsh)) => Ok(own.map_or(Runner::Pwsh(pwsh), Runner::Proxy)),
        (Choice::Auto | Choice::Proxy, None) => proxy(own, translates())
            .map_err(|why| format!("PowerShell isn't installed, and Proxy Terminal can't run this script: {why}")),
    }
}

/// What runs a script written in Proxy Terminal's own language: Proxy Terminal, whatever Settings chose, as Task
/// Proxy's own program (`own`).
pub(crate) fn proxy_terminal(own: Option<String>) -> Result<Runner, String> {
    own.map(Runner::Proxy).ok_or_else(|| String::from("Task Proxy can't find its own program to run Proxy Terminal with"))
}

/// A PowerShell script in Proxy Terminal's own language (Convert to Proxy Terminal, in pages and Files, and Setup's
/// `Setup.proxsh`), marked to run with PowerShell's behaviors as the script it came from did
/// (`proxsh::translate::POWERSHELL_MARK`), or each thing in it that can't be translated, with its line.
pub fn to_proxy(text: &str) -> Result<String, Vec<String>> {
    proxsh::translate::powershell(text).map(|translated| translated.script()).map_err(|refused| {
        refused.problems.into_iter().map(|p| if p.line > 0 { format!("Line {}: {}", p.line, p.what) } else { p.what }).collect()
    })
}

/// How many scripts deep the ones a script runs are checked.
const MOST_DEPTH: usize = 8;

/// Whether Proxy Terminal can translate a script and the scripts it runs by path (found from `project`, the folder it
/// runs in, or the script's own folder), or what it can't.
pub(crate) fn translates(text: &str, script_dir: Option<&Path>, project: &Path) -> Result<(), String> {
    let mut seen = HashSet::new();
    check(text, None, script_dir, project, &mut seen, 0)
}

fn check(text: &str, name: Option<&str>, script_dir: Option<&Path>, project: &Path, seen: &mut HashSet<PathBuf>, depth: usize) -> Result<(), String> {
    let translated = proxsh::translate::powershell(text).map_err(|refused| match name {
        Some(name) => format!("{name}: {refused}"),
        None => refused.to_string(),
    })?;
    if depth >= MOST_DEPTH {
        return Ok(());
    }
    for script in translated.scripts {
        let relative = Path::new(&script);
        let found = [Some(project), script_dir]
            .into_iter()
            .flatten()
            .map(|dir| dir.join(relative))
            .find(|path| path.is_file());
        // (A script not found isn't checked: it fails as it would in PowerShell)
        let Some(path) = found else { continue };
        if !seen.insert(path.clone()) {
            continue;
        }
        let Ok(inner) = fs::read_to_string(&path) else { continue };
        check(&inner, Some(&script), path.parent(), project, seen, depth + 1)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok() -> Result<(), String> {
        Ok(())
    }

    fn untranslatable() -> Result<(), String> {
        Err(String::from("line 1: the cmdlet Get-AzVM isn't translated"))
    }

    /// Converting a script gives its translation, marked to run with PowerShell's behaviors (2026-12-11: a converted
    /// script ran without them, so it could print and exit differently from its .ps1), or every problem with its line.
    #[test]
    fn a_script_converts_to_proxy_terminal_or_says_what_it_cant_with_its_line() {
        let proxy = to_proxy("$Name = 'demo'\nWrite-Host \"Hi $Name\"").unwrap();
        assert!(proxy.contains("let name = \"demo\""), "{proxy}");
        assert!(proxy.starts_with(&format!("{}\n", proxsh::translate::POWERSHELL_MARK)), "{proxy}");
        assert!(proxsh::translate::marks_powershell(&proxy));
        assert_eq!(to_proxy("Write-Host 'a'\nGet-AzVM").unwrap_err(), ["Line 2: the cmdlet Get-AzVM isn't translated"]);
    }

    #[test]
    fn automatic_runs_powershell_when_installed_else_proxy_terminal() {
        let pwsh = || Some(String::from("/usr/bin/pwsh"));
        let own = || Some(String::from("/opt/taskproxy"));
        assert_eq!(choose(Choice::Auto, pwsh(), own(), || panic!("not asked")), Ok(Runner::Pwsh("/usr/bin/pwsh".into())));
        assert_eq!(choose(Choice::Auto, None, own(), ok), Ok(Runner::Proxy("/opt/taskproxy".into())));
        let refused = choose(Choice::Auto, None, own(), untranslatable).unwrap_err();
        assert_eq!(refused, "PowerShell isn't installed, and Proxy Terminal can't run this script: line 1: the cmdlet Get-AzVM isn't translated");
    }

    /// With PowerShell installed, Proxy Terminal is started whether or not it can translate the script: it says what it
    /// can't and runs the script with PowerShell itself.
    #[test]
    fn proxy_terminal_first_falls_back_to_powershell_for_what_it_cant_translate() {
        let pwsh = || Some(String::from("pwsh"));
        assert_eq!(choose(Choice::Proxy, pwsh(), Some("tp".into()), || panic!("Proxy Terminal checks it")), Ok(Runner::Proxy("tp".into())));
        assert_eq!(choose(Choice::Proxy, pwsh(), None, ok), Ok(Runner::Pwsh("pwsh".into())));
        assert!(choose(Choice::Proxy, None, Some("tp".into()), untranslatable).unwrap_err().contains("Get-AzVM"));
        assert!(choose(Choice::Proxy, None, None, ok).unwrap_err().contains("its own program"));
    }

    #[test]
    fn powershell_chosen_is_never_replaced() {
        assert_eq!(choose(Choice::Pwsh, Some("pwsh".into()), Some("tp".into()), || panic!("not asked")), Ok(Runner::Pwsh("pwsh".into())));
        assert!(choose(Choice::Pwsh, None, Some("tp".into()), ok).unwrap_err().contains("Settings says"));
    }

    #[test]
    fn the_choice_is_read_from_app_data() {
        assert_eq!(Choice::from_value(&serde_json::json!("proxy")), Choice::Proxy);
        assert_eq!(Choice::from_value(&serde_json::json!("pwsh")), Choice::Pwsh);
        assert_eq!(Choice::from_value(&Value::Null), Choice::Auto);
    }

    #[test]
    fn proxy_terminal_is_given_powershells_arguments_after_its_own() {
        let proxy = Runner::Proxy("tp".into());
        assert_eq!(
            proxy.args(&["-NoProfile"], Path::new("/s.ps1"), &["-Fast".into()]),
            ["--proxy-terminal", "-NoProfile", "-File", "/s.ps1", "-Fast"]
        );
        assert_eq!(Runner::Pwsh("pwsh".into()).args(&[], Path::new("/s.ps1"), &[]), ["-File", "/s.ps1"]);
        assert_eq!((proxy.name(), Runner::Pwsh(String::new()).name()), ("Proxy Terminal", "PowerShell"));
    }

    #[test]
    fn the_scripts_a_script_runs_are_checked_too() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path();
        fs::create_dir_all(project.join("PowerShell")).unwrap();
        fs::write(project.join("PowerShell/Build.ps1"), "Write-Host 'building'\n./Inner.ps1").unwrap();
        fs::write(project.join("PowerShell/Inner.ps1"), "Get-Counter").unwrap();
        fs::write(project.join("PowerShell/Fine.ps1"), "Write-Host 'fine'").unwrap();
        assert_eq!(translates("./PowerShell/Fine.ps1 -Fast", None, project), Ok(()));
        let refused = translates("./PowerShell/Build.ps1", None, project).unwrap_err();
        assert_eq!(refused, "./Inner.ps1: line 1: the cmdlet Get-Counter isn't translated");
        // A script that isn't there fails when it runs, as in PowerShell
        assert_eq!(translates("./PowerShell/Missing.ps1", None, project), Ok(()));
        // One that runs itself is checked once
        fs::write(project.join("Loop.ps1"), "./Loop.ps1").unwrap();
        assert_eq!(translates("./Loop.ps1", None, project), Ok(()));
    }
}
