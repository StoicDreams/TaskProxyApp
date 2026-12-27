//! Setup's **Write Setup Script**: the whole of a project's setup as one script saved in it, for anyone to run on a
//! new computer, with or without Task Proxy: each requirement checked and installed where it's missing or too old (on
//! Windows, macOS or Linux, by the same table Setup's Install buttons use), then the steps that configure the project.
//! It checks before it installs, says what it did, and is safe to run again.
//!
//! It's PowerShell (`PowerShell/Setup.ps1`), or, where the project's scripts are Proxy Terminal's, its translation
//! (`Setup.proxsh`), so it's written only in the PowerShell Proxy Terminal translates.

use super::setup_checks::{self, Requirement};
use super::setup_detect::{self, ConfigureStep, quoted};
use super::setup_install;
use crate::app::AppCtx;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::LazyLock;

/// Where the script is saved, by its format.
pub const PS1_PATH: &str = "PowerShell/Setup.ps1";
pub const PROXSH_PATH: &str = "Setup.proxsh";

/// The systems the script installs on, as its branches test them, each with its install steps' keys.
const BRANCHES: &[(&str, &str, &[&str])] = &[
    // (Not `$IsWindows`: Windows PowerShell doesn't have it, so a computer with only that got no step)
    ("$env:OS -eq 'Windows_NT'", "windows", &["windows", "any"]),
    ("$IsMacOS", "macos", &["macos", "any"]),
    ("(Test-Program 'apt-get')", "linux", &["linux-apt", "linux", "any"]),
    ("(Test-Program 'dnf')", "linux", &["linux-dnf", "linux", "any"]),
    ("(Test-Program 'pacman')", "linux", &["linux-pacman", "linux", "any"]),
    ("(Test-Program 'zypper')", "linux", &["linux-zypper", "linux", "any"]),
];

/// The script's helpers: a printed version's numbers, whether they're in the range wanted, whether a program's there.
const HELPERS: &str = r#"function Get-Found([string]$Printed) {
    if ($Printed -match '\d+\.\d+(\.\d+)?') { return $Matches[0] }
    return '0.0'
}

function Test-Fits([string]$Found, [string]$Min, [string]$Below) {
    if (-not $Found) { return $false }
    if ($Min -and ([version]$Found -lt [version]$Min)) { return $false }
    if ($Below -and ([version]$Found -ge [version]$Below)) { return $false }
    return $true
}

function Test-Program([string]$Name) {
    return [bool](Get-Command $Name -ErrorAction SilentlyContinue)
}
"#;

static PLAIN_ARG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^[A-Za-z0-9._=+:/-]+$").expect("a pattern"));

/// A word of a command line: as it is when plain, else quoted.
fn word(text: &str) -> String {
    if PLAIN_ARG.is_match(text) { text.to_string() } else { quoted(text) }
}

/// A version as `[version]` reads it (two numbers at least: a lone major gets `.0`). Empty when it isn't one.
fn version_text(v: &str) -> String {
    let parts: Vec<&str> = v.trim().split('.').collect();
    if v.trim().is_empty() || parts.len() > 4 || !parts.iter().all(|p| !p.is_empty() && p.len() <= 9 && p.chars().all(|c| c.is_ascii_digit())) {
        return String::new();
    }
    if parts.len() == 1 { format!("{}.0", parts[0]) } else { parts.join(".") }
}

/// The first version past a newest major or minor: a major takes any of its versions, so the next major is the first
/// past it; a major and minor, the next minor.
fn below_text(max: &str) -> String {
    let max = version_text(max);
    if max.is_empty() {
        return max;
    }
    let mut parts: Vec<u64> = max.split('.').filter_map(|p| p.parse().ok()).collect();
    // (A lone major was given `.0`: the major is what's taken)
    let taken = if max.ends_with(".0") && max.matches('.').count() == 1 { 1 } else { parts.len() };
    parts.truncate(taken);
    if let Some(last) = parts.last_mut() {
        *last += 1;
    }
    while parts.len() < 2 {
        parts.push(0);
    }
    parts.iter().map(u64::to_string).collect::<Vec<_>>().join(".")
}

/// `script`'s lines, each indented by `by` spaces.
fn indent(script: &str, by: usize) -> String {
    script.lines().map(|l| if l.trim().is_empty() { String::new() } else { format!("{}{l}", " ".repeat(by)) }).collect::<Vec<_>>().join("\n")
}

/// A requirement's install, branched on the system it runs on: each system's step (a script, or where to install it
/// from), and for a system with none, that it's to be installed by hand.
fn install_branches(r: &Requirement, name: &str) -> String {
    let mut out = String::new();
    let mut first = true;
    let page = setup_install::tool(&r.tool).map(|t| t.page).unwrap_or_default();
    for (test, _, keys) in BRANCHES {
        let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
        let step = setup_checks::step_on(r, &keys).unwrap_or_default();
        let body = if !step.script.is_empty() {
            let admin = if step.admin { "Write-Host '  (needs administrator rights: the system may ask for your password)'\n" } else { "" };
            format!("{admin}{}", step.script)
        } else {
            let from = if step.page.is_empty() { page } else { step.page.as_str() };
            if from.is_empty() { format!("Write-Host {}", quoted(&format!("  Install {name} by hand: Task Proxy has no step for it here."))) } else { format!("Write-Host {}", quoted(&format!("  Install {name} from {from}"))) }
        };
        out.push_str(&format!("{}if ({test}) {{\n{}\n", if first { "" } else { "} else" }, indent(&body, 4)));
        first = false;
    }
    let other = if page.is_empty() { format!("Write-Host {}", quoted(&format!("  Install {name} by hand: Task Proxy has no step for this system."))) } else { format!("Write-Host {}", quoted(&format!("  Install {name} from {page}"))) };
    out.push_str(&format!("}} else {{\n{}\n}}", indent(&other, 4)));
    out
}

/// `text` on one line, for a comment: a name or version with a line end in it would end the comment, and the rest of
/// it be the script's next line.
fn one_line(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
}

/// One requirement's part of the script: checked, and installed when missing or too old.
fn requirement_part(r: &Requirement) -> String {
    let (kind, name, _) = setup_checks::shown(r);
    let said = one_line(&name);
    match kind {
        "variable" => format!(
            "# {said}: a value\nWrite-Host {}",
            quoted(&format!("{}: set its value in Task Proxy's Variables. It's never written in this script.", r.variable))
        ),
        "file" => format!(
            "# {said}: a file that must exist\nif (Test-Path -LiteralPath {path}) {{\n    Write-Host {ready}\n}} else {{\n    Write-Host {missing}\n}}",
            path = quoted(&r.file),
            ready = quoted(&format!("{}: there.", r.file)),
            missing = quoted(&format!("{}: missing. The steps above make it when the project has an example of it; otherwise make it by hand.", r.file))
        ),
        "port" => format!("# {said}\nWrite-Host {}", quoted(&format!("Port {}: must be free while the project runs.", r.port.unwrap_or(0)))),
        "module" => {
            let module = if setup_install::plain_name(&r.module) { r.module.as_str() } else { return String::new() };
            let min = version_text(&r.min);
            let test = if min.is_empty() { format!("Get-Module -ListAvailable -Name {}", quoted(module)) } else { format!("Get-Module -ListAvailable -Name {} | Where-Object {{ $_.Version -ge [version]{} }}", quoted(module), quoted(&min)) };
            let install = setup_install::module_script(module, &r.min).unwrap_or_default();
            format!(
                "# {said}: {needs}\nif ({test}) {{\n    Write-Host {ready}\n}} else {{\n    Write-Host {installing}\n    {install}\n}}",
                needs = one_line(&setup_checks::shown(r).2),
                ready = quoted(&format!("{name}: ready.")),
                installing = quoted(&format!("{name}: installing."))
            )
        }
        _ => {
            let (command, args) = command_of(r);
            // (A program whose name needs quotes is called with `&`: a quoted name alone is a string, not a command)
            let program = if PLAIN_ARG.is_match(&command) { command.clone() } else { format!("& {}", quoted(&command)) };
            let line = format!("{program} {}", args.iter().map(|a| word(a)).collect::<Vec<_>>().join(" "));
            // (PowerShell's own version through the system's shell: Proxy Terminal never starts pwsh but for a script)
            let call = if command.eq_ignore_ascii_case("pwsh") {
                format!("$(if ($env:OS -eq 'Windows_NT') {{ cmd /c {q} }} else {{ sh -c {q} }})", q = quoted(line.trim()))
            } else {
                line
            };
            let (min, below) = (version_text(&r.min), below_text(&r.max));
            format!(
                "# {said}: {needs}\n$found = ''\nif (Test-Program {cmd}) {{ $found = Get-Found (({call} 2>&1) -join ' ') }}\nif (Test-Fits $found {min} {below}) {{\n    Write-Host \"{plain} ($found): ready.\"\n}} else {{\n    Write-Host {installing}\n{branches}\n}}",
                needs = one_line(&setup_checks::shown(r).2),
                cmd = quoted(&command),
                call = call.trim(),
                min = quoted(&min),
                below = quoted(&below),
                // (Every quote PowerShell ends a double-quoted string at, the typographic ones too, taken out)
                plain = name.replace(['"', '`', '$', '\u{201C}', '\u{201D}', '\u{201E}'], ""),
                installing = quoted(&format!("{name}: installing ({}).", setup_checks::shown(r).2)),
                branches = indent(&install_branches(r, &name), 4)
            )
        }
    }
}

/// A tool requirement's command and the arguments printing its version (a ready-made tool's, the project's own over
/// them).
fn command_of(r: &Requirement) -> (String, Vec<String>) {
    let known = setup_install::tool(&r.tool);
    let command = if !r.command.is_empty() { r.command.clone() } else { known.map(|k| k.command.to_string()).unwrap_or_else(|| r.tool.clone()) };
    let args = if !r.args.is_empty() { r.args.clone() } else { known.map(|k| k.args.iter().map(|a| a.to_string()).collect()).unwrap_or_else(|| vec![String::from("--version")]) };
    (command, args)
}

/// The requirements in the order they're installed: a tool after the ready-made tools it's installed with (pnpm after
/// Node.js, Trunk after Rust), the rest as listed.
fn in_order(requirements: &[Requirement]) -> Vec<&Requirement> {
    let depth = |r: &Requirement| -> usize {
        let mut depth = 0;
        let mut at = setup_install::tool(&r.tool);
        while let Some(tool) = at.filter(|_| depth < 4) {
            at = tool.needs.first().and_then(|id| setup_install::tool(id));
            if at.is_some() {
                depth += 1;
            }
        }
        // (Files, variables and ports are checked last, after the steps that make them)
        let last = !r.variable.is_empty() || !r.file.is_empty() || r.port.is_some();
        if last { 100 } else { depth }
    };
    let mut ordered: Vec<&Requirement> = requirements.iter().collect();
    ordered.sort_by_key(|r| depth(r));
    ordered
}

/// The whole setup as one PowerShell script: what's missing installed (each checked first), then the configure
/// steps, then the files, variables and ports checked. `in_folder` is where it's saved in the project (`PowerShell`
/// for `PowerShell/Setup.ps1`, empty for the project's own folder), so it runs from the project's folder wherever
/// it's started.
pub fn whole_script(project: &str, requirements: &[Requirement], steps: &[ConfigureStep], in_folder: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!("# Setup for {}: what it needs on this computer, then the steps that configure it.\n", project.replace(['\n', '\r'], " ")));
    out.push_str("# Written by Task Proxy's Setup page from .taskproxy/setup.json. Safe to run again: each step checks first and\n# says what it did. It runs on Windows, macOS and Linux.\n\n");
    let root = if in_folder.is_empty() { String::from("Set-Location -LiteralPath $PSScriptRoot") } else { String::from("Set-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)") };
    out.push_str(&format!("if ($PSScriptRoot) {{ {root} }}\n\n"));
    out.push_str(HELPERS);
    let ordered = in_order(requirements);
    let (tools, checks): (Vec<&Requirement>, Vec<&Requirement>) = ordered.into_iter().partition(|r| r.variable.is_empty() && r.file.is_empty() && r.port.is_none());
    out.push_str("\nWrite-Host 'Installing what the project needs' -ForegroundColor Cyan\n");
    for r in tools {
        let part = requirement_part(r);
        if !part.is_empty() {
            out.push('\n');
            out.push_str(&part);
            out.push('\n');
        }
    }
    let runnable: Vec<&ConfigureStep> = steps.iter().filter(|s| !s.script.is_empty()).collect();
    if !runnable.is_empty() {
        out.push_str("\nWrite-Host ''\nWrite-Host 'Configuring the project' -ForegroundColor Cyan\n");
        for step in runnable {
            out.push_str(&format!("\n# {}\nWrite-Host {}\n", step.title.replace(['\n', '\r'], " "), quoted(&format!("{}:", step.title))));
            if step.admin {
                out.push_str("Write-Host '  (may need administrator rights)'\n");
            }
            out.push_str(&step.script);
            out.push('\n');
        }
    }
    if !checks.is_empty() {
        out.push_str("\nWrite-Host ''\nWrite-Host 'Checking the rest' -ForegroundColor Cyan\n");
        for r in checks {
            out.push('\n');
            out.push_str(&requirement_part(r));
            out.push('\n');
        }
    }
    out.push_str("\nWrite-Host ''\nWrite-Host 'Setup is done.' -ForegroundColor Green\n");
    out
}

/// The script in a format: PowerShell as it is (`ps1`), or Proxy Terminal's translation of it (`proxsh`).
pub fn in_format(script: &str, format: &str) -> Result<String, String> {
    if format == "proxsh" { super::script_shell::to_proxy(script).map_err(|problems| problems.join("; ")) } else { Ok(script.to_string()) }
}

/// Which format the project's scripts are in: `ps1` when it has PowerShell scripts and no Proxy Terminal ones,
/// `proxsh` the other way round, None when it's unclear (both, or neither), for the window to ask.
pub fn format_of(root: &Path) -> Option<&'static str> {
    let walk = ignore::WalkBuilder::new(root)
        .hidden(false)
        .max_depth(Some(super::setup_suggest::DEPTH))
        .filter_entry(|entry| !(entry.file_type().is_some_and(|t| t.is_dir()) && super::setup_suggest::SKIPPED.contains(&entry.file_name().to_string_lossy().as_ref())))
        .build();
    let (mut ps1, mut prox) = (false, false);
    for entry in walk.flatten().take(20_000) {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        ps1 |= name.ends_with(".ps1");
        prox |= name.ends_with(".proxsh");
    }
    match (ps1, prox) {
        (true, false) => Some("ps1"),
        (false, true) => Some("proxsh"),
        _ => None,
    }
}

/// Writes the open project's setup script: in `format` (`ps1`, `proxsh`; None to take the project's scripts' format).
/// Answers `{ask: true}` when the format is unclear, `{exists: path}` when the file is there and `replace` isn't set,
/// else `{written: path}`. Untrusted projects too: the script is Task Proxy's own, and only written, never run.
pub async fn setup_write_script(app: AppCtx, format: Option<String>, replace: bool) -> Result<Value, String> {
    let root = super::logs::root(&app)?;
    let requirements = setup_checks::setup_list(&app)?.requirements;
    let project = crate::shell_view::open_project(&app).map(|p| p.name).unwrap_or_else(|| String::from("this project"));
    crate::app::spawn_blocking(move || {
        let format = match format.as_deref() {
            Some("ps1") => "ps1",
            Some("proxsh") => "proxsh",
            Some(other) => return Err(format!("{other} isn't a format a setup script is written in.")),
            None => match format_of(&root) {
                Some(found) => found,
                None => return Ok(json!({ "ask": true })),
            },
        };
        let path = if format == "proxsh" { PROXSH_PATH } else { PS1_PATH };
        if !replace && root.join(path).exists() {
            return Ok(json!({ "exists": path, "format": format }));
        }
        let steps = setup_detect::configure_steps(&root, &requirements, &[]);
        let script = whole_script(&project, &requirements, &steps, if format == "proxsh" { "" } else { "PowerShell" });
        let text = in_format(&script, format).map_err(|why| format!("The setup script couldn't be put in Proxy Terminal's language: {why}"))?;
        crate::common::write_in_project(&root, &root.join(path), text.as_bytes()).map_err(|err| format!("{path} couldn't be written: {err}"))?;
        Ok(json!({ "written": path, "format": format }))
    })
    .await
    .map_err(|err| err.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn req(v: Value) -> Requirement {
        serde_json::from_value(v).unwrap()
    }

    fn sample() -> (Vec<Requirement>, Vec<ConfigureStep>) {
        let requirements = vec![
            req(json!({ "variable": "API_TOKEN" })),
            req(json!({ "tool": "pnpm", "min": "9.1.0" })),
            req(json!({ "tool": "node", "min": "22" })),
            req(json!({ "tool": "dotnet", "min": "8", "max": "9" })),
            req(json!({ "tool": "rust", "channel": "stable", "targets": ["wasm32-unknown-unknown"] })),
            req(json!({ "tool": "trunk" })),
            req(json!({ "module": "Pester", "min": "5.5" })),
            req(json!({ "file": ".env" })),
            req(json!({ "port": 5432 })),
            req(json!({ "name": "Terraform", "command": "terraform", "args": ["version"], "install": { "windows": "winget install Hashicorp.Terraform", "linux": "https://developer.hashicorp.com/terraform/install" } })),
        ];
        let steps = vec![
            ConfigureStep { id: String::from("env:.env"), title: String::from("Create .env from .env.example"), script: String::from("if (Test-Path -LiteralPath '.env') {\n    Write-Host '.env is there already.'\n} else {\n    Copy-Item -LiteralPath '.env.example' -Destination '.env'\n}"), ..ConfigureStep::default() },
            ConfigureStep { id: String::from("git:hooks"), title: String::from("Use the project's git hooks"), script: String::from("if ((git config --get core.hooksPath) -ne '.githooks') {\n    git config core.hooksPath .githooks\n}"), own: true, ..ConfigureStep::default() },
            ConfigureStep { id: String::from("variable:API_TOKEN"), title: String::from("Set API_TOKEN in Variables"), link: String::from("variables"), ..ConfigureStep::default() },
        ];
        (requirements, steps)
    }

    /// The written script checks each tool before it installs it, on every system, in the order tools need each
    /// other, then configures, then checks files and variables (never writing a value).
    #[test]
    fn the_setup_script_checks_before_installing_on_every_system() {
        let (requirements, steps) = sample();
        let script = whole_script("Shop", &requirements, &steps, "PowerShell");
        assert!(script.contains("if ($PSScriptRoot) { Set-Location -LiteralPath (Split-Path -Parent $PSScriptRoot) }"));
        let at = |text: &str| script.find(text).unwrap_or_else(|| panic!("{text} isn't in:\n{script}"));
        // Each tool checked, its install only in the branch where it isn't there or fit
        assert!(at("if (Test-Program 'node') { $found = Get-Found ((node --version 2>&1) -join ' ') }") < at("if (Test-Fits $found '22.0' '') {"));
        assert!(at("if (Test-Fits $found '22.0' '') {") < at("fnm install 22"));
        assert!(script.contains("if (Test-Fits $found '8.0' '10.0') {"), "a newest major: below the next major");
        for branch in ["if ($env:OS -eq 'Windows_NT') {", "} elseif ($IsMacOS) {", "} elseif ((Test-Program 'apt-get')) {", "} elseif ((Test-Program 'pacman')) {", "} elseif ((Test-Program 'zypper')) {"] {
            assert!(script.contains(branch), "{branch}\n{script}");
        }
        assert!(script.contains("winget install Microsoft.DotNet.SDK.8") && script.contains("sudo apt-get install -y dotnet-sdk-8.0"));
        assert!(script.contains("rustup toolchain install stable --target wasm32-unknown-unknown"));
        // Installed in the order they need each other: Node.js before pnpm, Rust before Trunk
        assert!(at("# Node.js") < at("# pnpm") && at("# Rust") < at("# Trunk"), "{script}");
        assert!(script.contains("Get-Module -ListAvailable -Name 'Pester' | Where-Object { $_.Version -ge [version]'5.5' }"));
        // The project's own steps, and a page where there's no step
        assert!(script.contains("winget install Hashicorp.Terraform") && script.contains("Install Terraform from https://developer.hashicorp.com/terraform/install"));
        // Then configured, then the rest checked
        assert!(at("Configuring the project") < at("Copy-Item -LiteralPath '.env.example'") && at("Copy-Item") < at("Checking the rest"));
        assert!(at("Checking the rest") < at("if (Test-Path -LiteralPath '.env') {\n    Write-Host '.env: there.'"));
        assert!(script.contains("API_TOKEN: set its value in Task Proxy''s Variables"));
        assert!(script.ends_with("Write-Host 'Setup is done.' -ForegroundColor Green\n"));
    }

    /// The script is written only in the PowerShell Proxy Terminal translates, so Setup.proxsh is its translation.
    #[test]
    fn the_setup_script_translates_with_proxy_terminal() {
        let (requirements, steps) = sample();
        for folder in ["PowerShell", ""] {
            let script = whole_script("Shop's \"app\"", &requirements, &steps, folder);
            let translated = proxsh::translate::powershell(&script).unwrap_or_else(|refused| panic!("{refused}\n{script}"));
            assert!(translated.text.contains("fnm install 22"), "{}", translated.text);
            assert_eq!(in_format(&script, "proxsh").unwrap(), translated.script(), "Setup.proxsh runs with PowerShell's behaviors, as the script does");
        }
        // Every ready-made tool's ways, on every system, translate too
        for tool in setup_install::TOOLS {
            let r = req(json!({ "tool": tool.id, "min": "3.12" }));
            let script = whole_script("x", &[r], &[], "");
            proxsh::translate::powershell(&script).unwrap_or_else(|refused| panic!("{}: {refused}", tool.id));
        }
    }

    /// A requirement's name or version with a line end in it stays in its comment (its next line was the script's
    /// next line), and a program whose name needs quotes is called with `&` (a quoted name alone is only a string).
    #[test]
    fn a_name_with_a_line_end_stays_in_its_comment_and_a_quoted_program_is_called() {
        let requirements = vec![
            req(json!({ "name": "Tool\nRemove-Item ~", "command": "my tool", "min": "1\nRemove-Item ~" })),
            req(json!({ "name": "Key\nRemove-Item ~", "variable": "API_KEY" })),
            req(json!({ "name": "Env\nRemove-Item ~", "file": ".env" })),
            req(json!({ "name": "Db\nRemove-Item ~", "port": 5432 })),
        ];
        let script = whole_script("Shop", &requirements, &[], "PowerShell");
        for comment in ["# Tool Remove-Item ~: 1 Remove-Item ~ or later\n", "# Key Remove-Item ~: a value\n", "# Env Remove-Item ~: a file that must exist\n", "# Db Remove-Item ~\n"] {
            assert!(script.contains(comment), "{comment:?} in {script}");
        }
        assert!(script.contains("if (Test-Program 'my tool') { $found = Get-Found ((& 'my tool' --version 2>&1) -join ' ') }"), "{script}");
    }

    /// A requirement's name with a typographic double quote, which PowerShell ends a double-quoted string at as it does
    /// at `"`, stays inside the string saying it's ready: the rest of the name ran as code.
    #[test]
    fn a_name_with_a_typographic_double_quote_stays_inside_its_string() {
        let requirements = vec![req(json!({ "name": "Tool\u{201D}; Remove-Item ~; \u{201C}", "command": "tool" }))];
        let script = whole_script("Shop", &requirements, &[], "PowerShell");
        let ready = script.lines().find(|l| l.contains("): ready.")).unwrap_or_else(|| panic!("{script}"));
        assert_eq!(ready.trim(), "Write-Host \"Tool; Remove-Item ~;  ($found): ready.\"");
    }

    #[test]
    fn versions_are_read_as_the_script_compares_them() {
        assert_eq!(version_text("22"), "22.0");
        assert_eq!(version_text("8.0.100"), "8.0.100");
        assert_eq!(version_text("8; rm"), "");
        assert_eq!(below_text("9"), "10.0");
        assert_eq!(below_text("9.1"), "9.2");
        assert_eq!(below_text(""), "");
        assert_eq!(word("--version"), "--version");
        assert_eq!(word("it's"), "'it''s'");
    }

    /// Written once in the project's scripts' format, asked when that's unclear, and never replaced without asking.
    #[tokio::test]
    async fn the_setup_script_is_written_once_and_replaced_only_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let root = dir.path().join("shop");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(setup_checks::SETUP_FILE), r#"{ "requirements": [{ "tool": "git" }] }"#).unwrap();
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = root.to_string_lossy().to_string();
        assert_eq!(setup_write_script(app.clone(), None, false).await.unwrap(), json!({ "ask": true }), "no scripts: asked");
        std::fs::write(root.join("build.proxsh"), "print hi\n").unwrap();
        assert_eq!(setup_write_script(app.clone(), None, false).await.unwrap(), json!({ "written": PROXSH_PATH, "format": "proxsh" }));
        let prox = std::fs::read_to_string(root.join(PROXSH_PATH)).unwrap();
        assert!(prox.contains("which") && !prox.contains("Get-Command"), "Proxy Terminal's language: {prox}");
        assert_eq!(setup_write_script(app.clone(), Some(String::from("ps1")), false).await.unwrap(), json!({ "written": PS1_PATH, "format": "ps1" }));
        std::fs::write(root.join(PS1_PATH), "# mine\n").unwrap();
        assert_eq!(setup_write_script(app.clone(), Some(String::from("ps1")), false).await.unwrap(), json!({ "exists": PS1_PATH, "format": "ps1" }));
        assert_eq!(std::fs::read_to_string(root.join(PS1_PATH)).unwrap(), "# mine\n", "not replaced without asking");
        setup_write_script(app.clone(), Some(String::from("ps1")), true).await.unwrap();
        assert!(std::fs::read_to_string(root.join(PS1_PATH)).unwrap().contains("# Git: any version"));
        assert!(setup_write_script(app, Some(String::from("sh")), true).await.is_err());
    }
}
