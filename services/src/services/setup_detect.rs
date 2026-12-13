//! Setup's requirements found from the project's own files, without AI (nothing is sent anywhere): its toolchain and
//! manifest files (`Cargo.toml`, `rust-toolchain.toml`, `global.json`, `*.csproj`, `package.json`, `.nvmrc`,
//! `pyproject.toml`, `.python-version`, `requirements.txt`, `go.mod`, compose files), its PowerShell scripts (whether
//! Proxy Terminal can run them, and the modules they require), the programs its scripts start (`.ps1`, `.proxsh` and
//! `package.json` scripts, matched against the tools Setup knows), and `.env.example`. Each requirement says why and
//! from which file, and is compared with those listed now (`setup_suggest::compare`), for the window's dialog to apply
//! only what's checked.
//!
//! Also the steps that configure the project once its tools are installed (`configure_steps`): `.env` made from
//! `.env.example`, Rust's targets and components, .NET's workloads and development certificate, restoring packages,
//! the git hooks folder, and the variables to set in Variables. Each is a script shown to be read before it runs.

use super::setup_checks::{self, Requirement};
use super::setup_install;
use super::setup_suggest::{self, Proposal, Suggested};
use crate::app::AppCtx;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::sync::LazyLock;

/// The most files looked at.
const MOST_FILES: usize = 20_000;
/// The most scripts read for the programs they start, and whether Proxy Terminal runs them.
const MOST_SCRIPTS: usize = 120;
/// A file over this isn't a manifest or a script worth reading.
const MOST_BYTES: u64 = 1_048_576;

/// The names `.env`'s example goes by.
const ENV_EXAMPLES: &[&str] = &[".env.example", ".env.sample", ".env.template", ".env.dist"];

/// The project's files, by their paths in it (`/` between folders), leaving out dependency and build folders.
fn files_in(root: &Path) -> Vec<String> {
    let walk = ignore::WalkBuilder::new(root)
        .hidden(false)
        .max_depth(Some(setup_suggest::DEPTH))
        .filter_entry(|entry| !(entry.file_type().is_some_and(|t| t.is_dir()) && setup_suggest::SKIPPED.contains(&entry.file_name().to_string_lossy().as_ref())))
        .build();
    let mut found: Vec<String> = walk
        .flatten()
        .take(MOST_FILES)
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter_map(|e| e.path().strip_prefix(root).ok().map(|p| p.to_string_lossy().replace('\\', "/")))
        .collect();
    found.sort();
    found
}

/// A project file's text (None when it's too big, or a link out of the project: what's read here is shown and sent to
/// AI).
fn read(root: &Path, path: &str) -> Option<String> {
    let file = root.join(path);
    if std::fs::metadata(&file).map(|m| m.len()).unwrap_or(u64::MAX) > MOST_BYTES {
        return None;
    }
    crate::common::read_project_text(root, path).ok()
}

fn name_of(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_lowercase()
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("")
}

/// Whether version `a` is newer than `b`, number by number (a missing number is 0).
fn newer(a: &str, b: &str) -> bool {
    let n = |v: &str| -> Vec<u64> { v.split('.').filter_map(|p| p.parse().ok()).collect() };
    let (a, b) = (n(a), n(b));
    (0..a.len().max(b.len())).map(|i| (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0))).find(|(x, y)| x != y).is_some_and(|(x, y)| x > y)
}

/// What's found, each requirement once: a second finding of one adds to it (the newer oldest version, its scripts,
/// targets, components and workloads, and its reason).
#[derive(Default)]
struct Found {
    items: Vec<Suggested>,
}

impl Found {
    fn add(&mut self, requirement: Requirement, reason: String, source: &str) {
        let key = setup_suggest::key_of(&requirement);
        let Some(at) = self.items.iter().position(|s| setup_suggest::key_of(&s.requirement) == key) else {
            self.items.push(Suggested { requirement, reason, source: source.to_string() });
            return;
        };
        let kept = &mut self.items[at];
        let r = &mut kept.requirement;
        if !requirement.min.is_empty() && (r.min.is_empty() || newer(&requirement.min, &r.min)) {
            r.min = requirement.min;
            // (The version's reason first: it's what the version came from)
            kept.reason = format!("{reason}; {}", kept.reason);
            kept.source = source.to_string();
        } else if !kept.reason.contains(&reason) && kept.reason.len() < 200 {
            kept.reason = format!("{}; {reason}", kept.reason);
        }
        if r.channel.is_empty() {
            r.channel = requirement.channel;
        }
        for (into, from) in [(&mut r.scripts, requirement.scripts), (&mut r.targets, requirement.targets), (&mut r.components, requirement.components), (&mut r.workloads, requirement.workloads)] {
            for item in from {
                if !into.contains(&item) {
                    into.push(item);
                }
            }
        }
    }

    fn tool(&mut self, id: &str, min: &str, reason: String, source: &str) {
        self.add(Requirement { tool: id.to_string(), min: min.to_string(), ..Requirement::default() }, reason, source);
    }
}

static TARGET_FRAMEWORK: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)<TargetFrameworks?>([^<]+)</TargetFrameworks?>").expect("a pattern"));
static NET_MAJOR: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^net(\d+)\.\d+(?:-([a-z]+))?").expect("a pattern"));
static SDK: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"(?i)<Project\s+Sdk\s*=\s*"([^"]+)""#).expect("a pattern"));
static REQUIRES_MODULES: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?im)^\s*#requires\s+-modules?\s+(.+)$").expect("a pattern"));
static MODULE_SPEC: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"(?i)ModuleName\s*=\s*['"]([^'"]+)['"](?:[^}]*ModuleVersion\s*=\s*['"]([^'"]+)['"])?"#).expect("a pattern"));
static CARGO_SUBCOMMAND: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\bcargo\s+(llvm-cov|xwin|nextest|binstall)\b").expect("a pattern"));
static GO_LINE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?m)^go\s+(\d+\.\d+(?:\.\d+)?)\s*$").expect("a pattern"));
static ENV_KEY: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=").expect("a pattern"));

/// Rust's oldest version for an edition.
fn edition_min(edition: &str) -> Option<&'static str> {
    match edition.trim() {
        "2024" => Some("1.85"),
        "2021" => Some("1.56"),
        "2018" => Some("1.31"),
        _ => None,
    }
}

fn rust_files(found: &mut Found, path: &str, text: &str) {
    let name = name_of(path);
    if name == "cargo.toml" {
        let Ok(toml) = text.parse::<toml::Table>() else { return };
        let package = |key: &str| -> Option<String> {
            let from = |table: Option<&toml::Value>| table.and_then(|t| t.get(key)).and_then(toml::Value::as_str).map(str::to_string);
            from(toml.get("package")).or_else(|| from(toml.get("workspace").and_then(|w| w.get("package"))))
        };
        match (package("rust-version"), package("edition")) {
            (Some(version), _) if !setup_suggest::version(&version).is_empty() => found.tool("rust", &setup_suggest::version(&version), format!("{path}'s rust-version is {version}"), path),
            (_, Some(edition)) if edition_min(&edition).is_some() => found.tool("rust", edition_min(&edition).unwrap_or_default(), format!("{path}'s edition {edition} needs Rust {} or later", edition_min(&edition).unwrap_or_default()), path),
            _ => found.tool("rust", "", format!("{path} is a Rust project"), path),
        }
    } else if name == "rust-toolchain.toml" || name == "rust-toolchain" {
        let mut r = Requirement { tool: String::from("rust"), ..Requirement::default() };
        let names = |value: Option<&toml::Value>| -> Vec<String> { value.and_then(toml::Value::as_array).into_iter().flatten().filter_map(toml::Value::as_str).filter(|n| setup_install::plain_name(n)).map(str::to_string).collect() };
        if let Ok(toml) = text.parse::<toml::Table>()
            && let Some(chain) = toml.get("toolchain")
        {
            r.channel = chain.get("channel").and_then(toml::Value::as_str).unwrap_or_default().to_string();
            r.targets = names(chain.get("targets"));
            r.components = names(chain.get("components"));
        } else if !text.trim().contains(['[', '=']) {
            r.channel = text.trim().to_string();
        }
        if !setup_install::plain_name(&r.channel) {
            r.channel.clear();
        }
        // (A channel that's a version is the oldest version it takes too)
        if r.channel.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            r.min = setup_suggest::version(&r.channel);
        }
        let mut said = vec![if r.channel.is_empty() { String::from("names a toolchain") } else { format!("names the {} toolchain", r.channel) }];
        if !r.targets.is_empty() {
            said.push(format!("targets {}", r.targets.join(", ")));
        }
        if !r.components.is_empty() {
            said.push(format!("components {}", r.components.join(", ")));
        }
        found.add(r, format!("{path} {}", said.join(", with ")), path);
    } else if name == "trunk.toml" {
        found.tool("trunk", "", format!("{path} is Trunk's build file"), path);
    }
}

fn dotnet_files(found: &mut Found, path: &str, text: &str) {
    let name = name_of(path);
    if name == "global.json" {
        let Ok(json) = serde_json::from_str::<Value>(text) else { return };
        if let Some(version) = json["sdk"]["version"].as_str() {
            let v = setup_suggest::version(version);
            found.tool("dotnet", &v, format!("{path} sets the .NET SDK to {version}"), path);
        }
        return;
    }
    if !(name.ends_with(".csproj") || name.ends_with(".fsproj") || name.ends_with(".vbproj")) {
        return;
    }
    let mut majors: Vec<u64> = Vec::new();
    let mut workloads: Vec<String> = Vec::new();
    for tf in TARGET_FRAMEWORK.captures_iter(text).flat_map(|c| c[1].split(';').map(|s| s.trim().to_lowercase()).collect::<Vec<_>>()) {
        if let Some(m) = NET_MAJOR.captures(&tf) {
            if let Ok(major) = m[1].parse::<u64>()
                && major >= 5
            {
                majors.push(major);
            }
            if let Some(platform) = m.get(2).map(|p| p.as_str()) {
                let workload = match platform {
                    "android" => "android",
                    "ios" => "ios",
                    "maccatalyst" => "maccatalyst",
                    "tvos" => "tvos",
                    "browser" => "wasm-tools",
                    _ => "",
                };
                if !workload.is_empty() && !workloads.iter().any(|w| w == workload) {
                    workloads.push(workload.to_string());
                }
            }
        }
    }
    let sdk = SDK.captures(text).map(|c| c[1].to_string()).unwrap_or_default();
    let lower = text.to_lowercase();
    if sdk.eq_ignore_ascii_case("Microsoft.NET.Sdk.BlazorWebAssembly") || lower.contains("<runaotcompilation>true") || lower.contains("<wasmbuildnative>true") {
        workloads.push(String::from("wasm-tools"));
    }
    if lower.contains("<usemaui>true") {
        workloads.push(String::from("maui"));
    }
    workloads.dedup();
    let major = majors.iter().max().map(u64::to_string).unwrap_or_default();
    let reason = if major.is_empty() { format!("{path} is a .NET project") } else { format!("{path} targets .NET {major}") };
    let reason = if workloads.is_empty() { reason } else { format!("{reason}, with the {} workload{}", workloads.join(", "), if workloads.len() > 1 { "s" } else { "" }) };
    found.add(Requirement { tool: String::from("dotnet"), min: major, workloads, ..Requirement::default() }, reason, path);
}

fn node_files(found: &mut Found, path: &str, text: &str) {
    let name = name_of(path);
    match name.as_str() {
        ".nvmrc" | ".node-version" => {
            let v = setup_suggest::version(text.lines().next().unwrap_or_default());
            found.tool("node", &v, if v.is_empty() { format!("{path} names Node.js") } else { format!("{path} names Node.js {v}") }, path);
        }
        "pnpm-lock.yaml" => found.tool("pnpm", "", format!("{path} is pnpm's lock file"), path),
        "yarn.lock" => found.tool("yarn", "", format!("{path} is Yarn's lock file"), path),
        "package.json" => {
            let Ok(json) = serde_json::from_str::<Value>(text) else { return };
            match json["engines"]["node"].as_str() {
                Some(engines) => {
                    let v = setup_suggest::version(engines);
                    found.tool("node", &v, format!("{path}'s engines take Node.js {engines}"), path);
                }
                None => found.tool("node", "", format!("{path} is a Node.js project"), path),
            }
            if let Some(manager) = json["packageManager"].as_str()
                && let Some((tool, version)) = manager.split_once('@')
                && (tool == "pnpm" || tool == "yarn")
            {
                let v = setup_suggest::version(version.split('+').next().unwrap_or_default());
                found.tool(tool, &v, format!("{path}'s packageManager is {}", manager.split('+').next().unwrap_or(manager)), path);
            }
            for tool in ["pnpm", "yarn"] {
                if let Some(engines) = json["engines"][tool].as_str() {
                    found.tool(tool, &setup_suggest::version(engines), format!("{path}'s engines take {tool} {engines}"), path);
                }
            }
        }
        _ => {}
    }
}

fn python_files(found: &mut Found, path: &str, text: &str) {
    let name = name_of(path);
    if name == ".python-version" {
        let v = setup_suggest::version(text.lines().next().unwrap_or_default());
        found.tool("python", &v, format!("{path} names Python {}", if v.is_empty() { text.trim() } else { &v }), path);
    } else if name == "pyproject.toml" {
        let Ok(toml) = text.parse::<toml::Table>() else { return };
        let requires = toml.get("project").and_then(|p| p.get("requires-python")).and_then(toml::Value::as_str).or_else(|| toml.get("tool").and_then(|t| t.get("poetry")).and_then(|p| p.get("dependencies")).and_then(|d| d.get("python")).and_then(toml::Value::as_str));
        match requires {
            Some(requires) => found.tool("python", &setup_suggest::version(requires), format!("{path} requires Python {requires}"), path),
            None => found.tool("python", "", format!("{path} is a Python project"), path),
        }
        if toml.get("tool").and_then(|t| t.get("poetry")).is_some() {
            found.tool("poetry", "", format!("{path} is built with Poetry"), path);
        }
    } else if name == "uv.lock" {
        found.tool("uv", "", format!("{path} is uv's lock file"), path);
    } else if name.starts_with("requirements") && name.ends_with(".txt") {
        found.tool("python", "", format!("{path} lists Python packages"), path);
    }
}

fn other_files(found: &mut Found, path: &str, text: &str) {
    let name = name_of(path);
    let yaml = name.ends_with(".yml") || name.ends_with(".yaml");
    if name == "go.mod" {
        let v = GO_LINE.captures(text).map(|c| c[1].to_string()).unwrap_or_default();
        found.tool("go", &v, if v.is_empty() { format!("{path} is a Go module") } else { format!("{path} needs Go {v}") }, path);
    } else if yaml && (name.starts_with("docker-compose") || name.starts_with("compose")) {
        found.tool("docker", "", format!("{path} runs the project's services with Docker Compose"), path);
    } else if ENV_EXAMPLES.contains(&name.as_str()) {
        let folder = folder_of(path);
        let env = if folder.is_empty() { String::from(".env") } else { format!("{folder}/.env") };
        found.add(Requirement { file: env.clone(), ..Requirement::default() }, format!("{path} is the example of the {env} the project reads"), path);
    }
}

/// The modules a script's `#Requires -Modules` names, each with its version when it says one.
pub fn required_modules(script: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in REQUIRES_MODULES.captures_iter(script) {
        let list = line[1].trim();
        if list.contains("ModuleName") {
            // (Plain names only, as the other form's: a name with spaces or `;` is never put in a script, and a
            // requirement naming one can't be saved)
            for spec in MODULE_SPEC.captures_iter(list).filter(|spec| setup_install::plain_name(spec[1].trim())) {
                out.push((spec[1].trim().to_string(), spec.get(2).map(|v| setup_suggest::version(v.as_str())).unwrap_or_default()));
            }
        } else {
            for name in list.split(',').map(|n| n.trim().trim_matches(['\'', '"'])) {
                if setup_install::plain_name(name) {
                    out.push((name.to_string(), String::new()));
                }
            }
        }
    }
    out
}

/// The programs a `package.json`'s scripts start: each command's first word, past variables set before it and
/// `npx`, `cross-env`, `pnpm exec` and the like.
pub fn package_script_programs(text: &str) -> Vec<String> {
    let Ok(json) = serde_json::from_str::<Value>(text) else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    for command in json["scripts"].as_object().into_iter().flatten().filter_map(|(_, v)| v.as_str()) {
        for part in command.split("&&").flat_map(|p| p.split("||")).flat_map(|p| p.split([';', '|'])) {
            let words = part.split_whitespace().skip_while(|w| w.contains('=') || ["npx", "cross-env", "exec", "dlx", "run-s", "run-p"].contains(w));
            let mut words = words.peekable();
            // (`pnpm exec trunk`, `yarn dlx wasm-pack`)
            if words.peek().is_some_and(|w| ["pnpm", "yarn", "npm"].contains(w)) {
                let mut rest = words.clone();
                rest.next();
                if rest.peek().is_some_and(|w| ["exec", "dlx", "x"].contains(w)) {
                    rest.next();
                    words = rest;
                }
            }
            if let Some(word) = words.next() {
                let word = word.to_lowercase();
                if !out.contains(&word) {
                    out.push(word);
                }
            }
        }
    }
    out
}

/// The ready-made tools a script's programs are, each with the programs it was found by (`cargo llvm-cov` is
/// cargo-llvm-cov, `npm` is Node.js).
fn tools_started(programs: &[String], text: &str) -> Vec<(&'static str, String)> {
    let mut out: Vec<(&'static str, String)> = Vec::new();
    for program in programs {
        if let Some(tool) = setup_install::tool_for_command(program)
            && !out.iter().any(|(id, _)| *id == tool.id)
        {
            out.push((tool.id, program.clone()));
        }
    }
    for sub in CARGO_SUBCOMMAND.captures_iter(text) {
        let id = match &sub[1] {
            "llvm-cov" => "cargo-llvm-cov",
            "xwin" => "cargo-xwin",
            "nextest" => "cargo-nextest",
            _ => continue,
        };
        if !out.iter().any(|(t, _)| *t == id) {
            out.push((id, format!("cargo {}", &sub[1])));
        }
    }
    out
}

/// What the project's files say it needs, each with why and from which file. Reads only; runs nothing.
pub fn detect(root: &Path) -> Vec<Suggested> {
    let mut found = Found::default();
    if root.join(".git").exists() {
        found.tool("git", "", String::from(".git: the project is a Git repository"), ".git");
    }
    let files = files_in(root);
    let mut scripts = 0;
    let mut pwsh_reasons: Vec<(String, String)> = Vec::new();
    for path in &files {
        let name = name_of(path);
        let script = name.ends_with(".ps1") || name.ends_with(".psm1") || name.ends_with(".proxsh");
        let wanted = script
            || [
                "cargo.toml", "rust-toolchain.toml", "rust-toolchain", "trunk.toml", "global.json", "package.json", ".nvmrc", ".node-version", "pnpm-lock.yaml", "yarn.lock", ".python-version", "pyproject.toml", "uv.lock", "go.mod",
            ]
            .contains(&name.as_str())
            || name.ends_with(".csproj")
            || name.ends_with(".fsproj")
            || name.ends_with(".vbproj")
            || (name.starts_with("requirements") && name.ends_with(".txt"))
            || ((name.starts_with("docker-compose") || name.starts_with("compose")) && (name.ends_with(".yml") || name.ends_with(".yaml")))
            || ENV_EXAMPLES.contains(&name.as_str());
        if !wanted {
            continue;
        }
        // (Lock files are named, never read)
        let text = if name.ends_with(".lock") || name == "pnpm-lock.yaml" { String::new() } else { read(root, path).unwrap_or_default() };
        if script {
            scripts += 1;
            if scripts > MOST_SCRIPTS {
                continue;
            }
            let programs = setup_suggest::programs_in_lines(&text, usize::MAX, 40);
            for (id, by) in tools_started(&programs, &text) {
                // (PowerShell's own name in a PowerShell script is it calling itself: needed only as below)
                if id == "pwsh" && !name.ends_with(".proxsh") {
                    continue;
                }
                found.add(Requirement { tool: id.to_string(), scripts: vec![path.clone()], ..Requirement::default() }, format!("{path} runs {by}"), path);
            }
            if !name.ends_with(".proxsh") {
                for (module, version) in required_modules(&text) {
                    found.add(Requirement { module: module.clone(), min: version, scripts: vec![path.clone()], ..Requirement::default() }, format!("{path} requires the {module} module"), path);
                    pwsh_reasons.push((path.clone(), format!("{path} requires the {module} module, which only PowerShell loads")));
                }
                if name.ends_with(".tests.ps1") && !text.to_lowercase().contains("#requires -modules") {
                    found.add(Requirement { module: String::from("Pester"), ..Requirement::default() }, format!("{path} is a Pester test"), path);
                    pwsh_reasons.push((path.clone(), format!("{path} is a Pester test, which only PowerShell runs")));
                } else if let Err(problems) = super::script_shell::to_proxy(&text) {
                    let first = problems.first().cloned().unwrap_or_default();
                    pwsh_reasons.push((path.clone(), format!("{path} uses PowerShell that Proxy Terminal can't run ({first})")));
                }
            }
            continue;
        }
        rust_files(&mut found, path, &text);
        dotnet_files(&mut found, path, &text);
        node_files(&mut found, path, &text);
        python_files(&mut found, path, &text);
        other_files(&mut found, path, &text);
        if name == "package.json" {
            for (id, by) in tools_started(&package_script_programs(&text), &text) {
                found.add(Requirement { tool: id.to_string(), ..Requirement::default() }, format!("{path}'s scripts run {by}"), path);
            }
        }
    }
    // PowerShell: needed only when Proxy Terminal can't run a script of the project's
    if let Some((path, reason)) = pwsh_reasons.first() {
        let mut r = Requirement { tool: String::from("pwsh"), ..Requirement::default() };
        r.scripts = pwsh_reasons.iter().map(|(p, _)| p.clone()).filter(|p| !p.ends_with(".psm1")).collect();
        r.scripts.dedup();
        found.add(r, reason.clone(), path);
    }
    found.items
}

/// Finds the open project's requirements from its files, compared with those listed now. Reads only; nothing is
/// sent anywhere or saved, whether or not the project is trusted.
pub async fn setup_detect(app: AppCtx) -> Result<Proposal, String> {
    let root = super::logs::root(&app)?;
    let current = setup_checks::setup_list(&app)?.requirements;
    let found = crate::app::spawn_blocking(move || detect(&root)).await.map_err(|err| err.to_string())?;
    Ok(setup_suggest::compare(&current, found))
}

/// A step that configures the project once its tools are installed: a script shown to be read before it runs (empty
/// for one done in Task Proxy, `link` naming where), whether it needs administrator rights, whether it runs the
/// project's own code (so only once the project is trusted), and the file it comes from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConfigureStep {
    pub id: String,
    pub title: String,
    pub about: String,
    pub script: String,
    pub admin: bool,
    pub own: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub link: String,
    pub source: String,
}

/// `text` as a PowerShell string in single quotes: every quote PowerShell ends such a string at doubled, the
/// typographic ones too (a folder named with one ended the string, and the rest of its name ran as code).
pub fn quoted(text: &str) -> String {
    crate::common::powershell_quoted(text)
}

/// Whether a key in an env file names a secret (a token, a key, a password).
fn secret_like(key: &str) -> bool {
    let key = key.to_uppercase();
    ["SECRET", "TOKEN", "PASSWORD", "PASSWD", "PWD", "KEY", "CREDENTIAL", "PRIVATE", "CONNECTION"].iter().any(|w| key.contains(w))
}

/// Whether a manifest at `path` sits inside a folder that already has one of `name` (a workspace's member).
fn nested(path: &str, name: &str, files: &[String]) -> bool {
    let mut folder = folder_of(path);
    while !folder.is_empty() {
        folder = folder_of(folder);
        let above = if folder.is_empty() { name.to_string() } else { format!("{folder}/{name}") };
        if files.iter().any(|f| f.eq_ignore_ascii_case(&above)) {
            return true;
        }
    }
    false
}

/// The steps that configure the project at `root` once what it needs is installed, from its files and its
/// requirements (`missing` the variables Setup found without a value). Each script is PowerShell; none writes a
/// secret's value.
pub fn configure_steps(root: &Path, requirements: &[Requirement], missing: &[String]) -> Vec<ConfigureStep> {
    let files = files_in(root);
    let mut steps: Vec<ConfigureStep> = Vec::new();
    let has = |name: &str| files.iter().any(|f| name_of(f) == name);
    // .env from its example, then where its secrets go
    for example in files.iter().filter(|f| ENV_EXAMPLES.contains(&name_of(f).as_str())) {
        let folder = folder_of(example);
        let env = if folder.is_empty() { String::from(".env") } else { format!("{folder}/.env") };
        if root.join(&env).exists() {
            continue;
        }
        let keys: Vec<String> = read(root, example).unwrap_or_default().lines().filter_map(|l| ENV_KEY.captures(l).map(|c| c[1].to_string())).collect();
        let secrets: Vec<&String> = keys.iter().filter(|k| secret_like(k)).collect();
        let about = if secrets.is_empty() {
            format!("Copies {example} to {env}, which the project reads. Fill in its values after.")
        } else {
            format!("Copies {example} to {env}, which the project reads. Keep its secrets ({}) in Variables rather than in the file.", secrets.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "))
        };
        let script = format!(
            "if (Test-Path -LiteralPath {e}) {{\n    Write-Host {there}\n}} else {{\n    Copy-Item -LiteralPath {x} -Destination {e}\n    Write-Host {made}\n}}",
            e = quoted(&env),
            x = quoted(example),
            there = quoted(&format!("{env} is there already.")),
            made = quoted(&format!("Made {env} from {example}: fill in its values."))
        );
        steps.push(ConfigureStep { id: format!("env:{env}"), title: format!("Create {env} from {example}"), about, script, link: if secrets.is_empty() { String::new() } else { String::from("variables") }, source: example.clone(), ..ConfigureStep::default() });
    }
    // Rust's targets and components
    for r in requirements.iter().filter(|r| r.tool == "rust") {
        let chain = if setup_install::plain_name(&r.channel) { format!(" --toolchain {}", r.channel) } else { String::new() };
        let targets: Vec<&str> = r.targets.iter().map(String::as_str).filter(|t| setup_install::plain_name(t)).collect();
        let components: Vec<&str> = r.components.iter().map(String::as_str).filter(|c| setup_install::plain_name(c)).collect();
        if !targets.is_empty() {
            steps.push(ConfigureStep { id: String::from("rust:targets"), title: String::from("Add Rust's targets"), about: format!("The targets the project builds for: {}.", targets.join(", ")), script: format!("rustup target add {}{chain}", targets.join(" ")), source: String::from("rust-toolchain.toml"), ..ConfigureStep::default() });
        }
        if !components.is_empty() {
            steps.push(ConfigureStep { id: String::from("rust:components"), title: String::from("Add Rust's components"), about: format!("The components the project uses: {}.", components.join(", ")), script: format!("rustup component add {}{chain}", components.join(" ")), source: String::from("rust-toolchain.toml"), ..ConfigureStep::default() });
        }
    }
    // .NET's workloads and development certificate
    let workloads: Vec<&str> = requirements.iter().filter(|r| r.tool == "dotnet").flat_map(|r| r.workloads.iter().map(String::as_str)).filter(|w| setup_install::plain_name(w)).collect();
    if !workloads.is_empty() {
        steps.push(ConfigureStep { id: String::from("dotnet:workloads"), title: String::from("Install .NET's workloads"), about: format!("The workloads the project builds with: {}. With .NET installed for all users this needs administrator rights.", workloads.join(", ")), script: format!("dotnet workload install {}", workloads.join(" ")), admin: true, source: String::from("*.csproj"), ..ConfigureStep::default() });
    }
    let web = files.iter().filter(|f| name_of(f).ends_with(".csproj")).find(|f| read(root, f).is_some_and(|t| SDK.captures(&t).is_some_and(|c| c[1].eq_ignore_ascii_case("Microsoft.NET.Sdk.Web") || c[1].eq_ignore_ascii_case("Microsoft.NET.Sdk.BlazorWebAssembly"))));
    if let Some(web) = web {
        steps.push(ConfigureStep { id: String::from("dotnet:dev-certs"), title: String::from("Trust .NET's development certificate"), about: format!("{web} serves HTTPS while it's developed. The system asks to trust the certificate (on Linux, only some distributions can)."), script: String::from("dotnet dev-certs https --trust"), admin: true, source: web.clone(), ..ConfigureStep::default() });
    }
    // Restoring packages: each top-most project, never a workspace's members on their own
    let mut restore: Vec<(String, String, String)> = Vec::new();
    if let Some(sln) = files.iter().find(|f| !f.contains('/') && (f.ends_with(".sln") || f.ends_with(".slnx"))) {
        restore.push((sln.clone(), String::from("dotnet restore"), format!("dotnet restore {}", quoted(sln))));
    } else if let Some(project) = files.iter().find(|f| name_of(f).ends_with(".csproj") || name_of(f).ends_with(".fsproj")) {
        restore.push((project.clone(), String::from("dotnet restore"), format!("dotnet restore {}", quoted(project))));
    }
    for manifest in files.iter().filter(|f| name_of(f) == "package.json" && f.matches('/').count() <= 1 && !nested(f, "package.json", &files)) {
        let folder = folder_of(manifest);
        let at = |file: &str| if folder.is_empty() { file.to_string() } else { format!("{folder}/{file}") };
        let lock = |file: &str| files.iter().any(|f| *f == at(file));
        let (what, command) = if lock("pnpm-lock.yaml") {
            ("pnpm install", String::from("pnpm install --frozen-lockfile"))
        } else if lock("yarn.lock") {
            ("yarn install", String::from("yarn install"))
        } else if lock("package-lock.json") {
            ("npm ci", String::from("npm ci"))
        } else {
            ("npm install", String::from("npm install"))
        };
        let script = if folder.is_empty() { command } else { format!("Push-Location -LiteralPath {}\n{command}\nPop-Location", quoted(folder)) };
        restore.push((manifest.clone(), what.to_string(), script.clone()));
        let text = read(root, manifest).unwrap_or_default();
        if text.contains("\"@playwright/test\"") || text.contains("\"playwright\"") {
            let install = if folder.is_empty() { String::from("npx playwright install") } else { format!("Push-Location -LiteralPath {}\nnpx playwright install\nPop-Location", quoted(folder)) };
            steps.push(ConfigureStep { id: format!("playwright:{manifest}"), title: String::from("Install Playwright's browsers"), about: format!("{manifest} tests with Playwright, which drives browsers of its own."), script: install, own: true, source: manifest.clone(), ..ConfigureStep::default() });
        }
    }
    if let Some(cargo) = files.iter().find(|f| name_of(f) == "cargo.toml" && !nested(f, "Cargo.toml", &files) && f.matches('/').count() <= 1) {
        let script = if cargo.contains('/') { format!("cargo fetch --manifest-path {}", quoted(cargo)) } else { String::from("cargo fetch") };
        restore.push((cargo.clone(), String::from("cargo fetch"), script));
    }
    let python = if cfg!(windows) { "python" } else { "python3" };
    if has("uv.lock") {
        restore.push((String::from("uv.lock"), String::from("uv sync"), String::from("uv sync")));
    } else if files.iter().any(|f| name_of(f) == "pyproject.toml" && read(root, f).is_some_and(|t| t.contains("[tool.poetry"))) {
        restore.push((String::from("pyproject.toml"), String::from("poetry install"), String::from("poetry install")));
    } else if let Some(requirements_txt) = files.iter().find(|f| name_of(f) == "requirements.txt") {
        restore.push((requirements_txt.clone(), String::from("pip install"), format!("{python} -m pip install --user -r {}", quoted(requirements_txt))));
    }
    if let Some(go) = files.iter().find(|f| name_of(f) == "go.mod" && f.matches('/').count() <= 1) {
        let folder = folder_of(go);
        let script = if folder.is_empty() { String::from("go mod download") } else { format!("Push-Location -LiteralPath {}\ngo mod download\nPop-Location", quoted(folder)) };
        restore.push((go.clone(), String::from("go mod download"), script));
    }
    for (source, what, script) in restore {
        steps.push(ConfigureStep { id: format!("restore:{source}"), title: format!("Restore packages ({what})"), about: format!("Fetches what {source} depends on. It runs the project's own install steps, so the project must be trusted."), script, own: true, source, ..ConfigureStep::default() });
    }
    // The git hooks the project keeps in its own folder
    if root.join(".githooks").is_dir() {
        let script = String::from("if ((git config --get core.hooksPath) -ne '.githooks') {\n    git config core.hooksPath .githooks\n    Write-Host 'Git now runs the hooks in .githooks.'\n} else {\n    Write-Host 'Git runs the hooks in .githooks already.'\n}");
        steps.push(ConfigureStep { id: String::from("git:hooks"), title: String::from("Use the project's git hooks"), about: String::from("Points git at .githooks, so the project's hooks run on commit. They're the project's own code, so the project must be trusted."), script, own: true, source: String::from(".githooks"), ..ConfigureStep::default() });
    }
    // The variables Setup found without a value: set in Variables, never written here
    for name in missing {
        steps.push(ConfigureStep { id: format!("variable:{name}"), title: format!("Set {name} in Variables"), about: format!("The project needs {name} to have a value. Its value stays in Task Proxy's Variables (secrets encrypted), never in a file."), link: String::from("variables"), source: String::from(setup_checks::SETUP_FILE), ..ConfigureStep::default() });
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write(root: &Path, path: &str, text: &str) {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn found(root: &Path) -> Vec<Value> {
        detect(root).iter().map(|s| serde_json::to_value(&s.requirement).unwrap()).collect()
    }

    fn reason_of(root: &Path, key: &str) -> (String, String) {
        let s = detect(root).into_iter().find(|s| setup_suggest::key_of(&s.requirement) == key).unwrap_or_else(|| panic!("{key} not found"));
        (s.reason, s.source)
    }

    #[test]
    fn a_rust_project_needs_its_edition_toolchain_targets_and_tools() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "Cargo.toml", "[workspace]\nmembers = [\"app\"]\n[workspace.package]\nedition = \"2024\"\n");
        write(root, "app/Cargo.toml", "[package]\nname = \"app\"\nrust-version = \"1.86\"\n");
        write(root, "rust-toolchain.toml", "[toolchain]\nchannel = \"stable\"\ntargets = [\"wasm32-unknown-unknown\"]\ncomponents = [\"clippy\", \"rustfmt\"]\n");
        write(root, "Trunk.toml", "[build]\n");
        write(root, "PowerShell/Coverage.ps1", "cargo llvm-cov --workspace --lcov\ncargo xwin build --target x86_64-pc-windows-msvc\nwasm-pack build\n");
        write(root, "target/debug/Cargo.toml", "[package]\nrust-version = \"1.20\"\n");
        let all = found(root);
        assert_eq!(all[0], json!({ "tool": "rust", "min": "1.86", "scripts": ["PowerShell/Coverage.ps1"], "channel": "stable", "targets": ["wasm32-unknown-unknown"], "components": ["clippy", "rustfmt"] }));
        let (reason, source) = reason_of(root, "tool:rust");
        assert!(reason.starts_with("app/Cargo.toml's rust-version is 1.86") && reason.contains("edition 2024"), "{reason}");
        assert_eq!(source, "app/Cargo.toml");
        let ids: Vec<&str> = all.iter().filter_map(|r| r["tool"].as_str()).collect();
        for id in ["trunk", "cargo-llvm-cov", "cargo-xwin", "wasm-pack"] {
            assert!(ids.contains(&id), "{id}: {ids:?}");
        }
        assert_eq!(reason_of(root, "tool:cargo-llvm-cov").0, "PowerShell/Coverage.ps1 runs cargo llvm-cov");
        assert!(!ids.contains(&"pwsh"), "Proxy Terminal runs the script: {ids:?}");
    }

    #[test]
    fn a_dotnet_project_needs_its_sdk_and_workloads() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "src/Web/Web.csproj", "<Project Sdk=\"Microsoft.NET.Sdk.BlazorWebAssembly\"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>");
        write(root, "src/Lib/Lib.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><TargetFrameworks>net9.0;net9.0-android;net48</TargetFrameworks></PropertyGroup></Project>");
        assert_eq!(found(root), vec![json!({ "tool": "dotnet", "min": "9", "workloads": ["android", "wasm-tools"] })]);
        assert!(reason_of(root, "tool:dotnet").0.contains("src/Lib/Lib.csproj targets .NET 9, with the android workload"));
        // global.json's SDK is what's taken
        write(root, "global.json", r#"{ "sdk": { "version": "9.0.100", "rollForward": "latestFeature" } }"#);
        assert_eq!(found(root)[0]["min"], "9.0.100");
        assert_eq!(reason_of(root, "tool:dotnet").1, "global.json");
    }

    #[test]
    fn a_node_project_needs_its_engines_and_package_manager() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "package.json", r#"{ "engines": { "node": ">=22.1 <25" }, "packageManager": "pnpm@9.15.0+sha512.abc", "scripts": { "build": "cross-env MODE=prod trunk build && pnpm exec wasm-pack build", "test": "playwright test" }, "devDependencies": { "@playwright/test": "1" } }"#);
        write(root, ".nvmrc", "v20.11.1\n");
        write(root, "node_modules/x/package.json", r#"{ "engines": { "node": ">=4" } }"#);
        let all = found(root);
        assert!(all.contains(&json!({ "tool": "node", "min": "22.1" })), "the newer of engines and .nvmrc: {all:?}");
        assert!(all.contains(&json!({ "tool": "pnpm", "min": "9.15.0" })), "{all:?}");
        assert!(all.contains(&json!({ "tool": "trunk" })) && all.contains(&json!({ "tool": "wasm-pack" })), "{all:?}");
        assert_eq!(reason_of(root, "tool:pnpm").0, "package.json's packageManager is pnpm@9.15.0");
        assert_eq!(package_script_programs(r#"{ "scripts": { "a": "FOO=1 npx vite", "b": "yarn dlx serve | tee x" } }"#), vec!["vite", "serve", "tee"]);
    }

    #[test]
    fn python_go_docker_and_env_projects() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "pyproject.toml", "[project]\nname = \"x\"\nrequires-python = \">=3.11\"\n[tool.poetry]\nname = \"x\"\n");
        write(root, ".python-version", "3.12.4\n");
        write(root, "requirements.txt", "flask\n");
        write(root, "svc/go.mod", "module example.com/svc\n\ngo 1.22.3\n\ntoolchain go1.23.0\n");
        write(root, "compose.yaml", "services:\n  db:\n    image: postgres\n");
        write(root, "api/.env.example", "DB_URL=\nAPI_TOKEN=\n");
        let all = found(root);
        assert!(all.contains(&json!({ "tool": "python", "min": "3.12.4" })), "{all:?}");
        assert!(all.contains(&json!({ "tool": "poetry" })) && all.contains(&json!({ "tool": "go", "min": "1.22.3" })) && all.contains(&json!({ "tool": "docker" })), "{all:?}");
        assert!(all.contains(&json!({ "file": "api/.env" })), "{all:?}");
        assert_eq!(reason_of(root, "file:api/.env"), (String::from("api/.env.example is the example of the api/.env the project reads"), String::from("api/.env.example")));
    }

    /// PowerShell is needed only for scripts Proxy Terminal can't run, and for the modules scripts require.
    #[test]
    fn powershell_is_needed_only_where_proxy_terminal_cant_run_the_scripts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "build.ps1", "Write-Host 'Building'\ndotnet build\n");
        let all = found(root);
        assert!(!all.iter().any(|r| r["tool"] == "pwsh"), "{all:?}");
        assert_eq!(all, vec![json!({ "tool": "dotnet", "scripts": ["build.ps1"] })]);
        write(root, "tests/Build.Tests.ps1", "#Requires -Modules @{ ModuleName = 'Pester'; ModuleVersion = '5.5.0' }\nDescribe 'x' { It 'y' { 1 | Should -Be 1 } }\n");
        let all = found(root);
        assert!(all.contains(&json!({ "module": "Pester", "min": "5.5.0", "scripts": ["tests/Build.Tests.ps1"] })), "{all:?}");
        assert!(all.contains(&json!({ "tool": "pwsh", "scripts": ["tests/Build.Tests.ps1"] })), "{all:?}");
        assert_eq!(required_modules("#requires -Modules Pester, 'PSScriptAnalyzer'\n"), vec![(String::from("Pester"), String::new()), (String::from("PSScriptAnalyzer"), String::new())]);
    }

    /// A module named in `@{ ModuleName = ... }` form is found only when its name is plain, as in the list form: one
    /// with `;` or spaces was proposed, and its requirement then couldn't be saved.
    #[test]
    fn a_module_spec_with_a_name_that_isnt_plain_is_not_found() {
        let found = required_modules("#Requires -Modules @{ ModuleName = 'x; calc'; ModuleVersion = '1.0' }, @{ ModuleName = 'Pester'; ModuleVersion = '5.5.0' }\n");
        assert_eq!(found, vec![(String::from("Pester"), String::from("5.5.0"))]);
        for (module, _) in &found {
            assert!(setup_checks::validate(&Requirement { module: module.clone(), ..Requirement::default() }).is_ok());
        }
    }

    /// Detection only reads: an untrusted project's scripts are read, never run, and the proposal compares with
    /// what's listed (new and changed ones, and those no longer found).
    #[tokio::test]
    async fn detection_compares_with_what_is_listed_and_saves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let root = dir.path().join("shop");
        write(&root, "package.json", r#"{ "engines": { "node": ">=22" } }"#);
        write(&root, setup_checks::SETUP_FILE, r#"{ "requirements": [{ "tool": "node", "min": "20" }, { "tool": "go" }] }"#);
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = root.to_string_lossy().to_string();
        let played = crate::os::play(&app);
        let proposal = setup_detect(app.clone()).await.unwrap();
        assert_eq!(proposal.items.len(), 1);
        assert_eq!((proposal.items[0].status, proposal.items[0].changes.clone()), (setup_suggest::Status::Changed, vec![String::from("oldest version from 20 to 22")]));
        assert_eq!(proposal.not_found.len(), 1);
        assert_eq!(proposal.not_found[0].name, "Go");
        assert!(played.calls().is_empty(), "nothing run");
        assert_eq!(std::fs::read_to_string(root.join(setup_checks::SETUP_FILE)).unwrap(), r#"{ "requirements": [{ "tool": "node", "min": "20" }, { "tool": "go" }] }"#);
    }

    #[test]
    fn configure_steps_follow_the_project_and_its_requirements() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, ".env.example", "# The database\nDB_HOST=localhost\nAPI_TOKEN=\nexport STRIPE_SECRET_KEY=\n");
        write(root, "web/package.json", r#"{ "devDependencies": { "@playwright/test": "1" } }"#);
        write(root, "web/package-lock.json", "{}");
        write(root, "Cargo.toml", "[workspace]\n");
        write(root, "crates/a/Cargo.toml", "[package]\n");
        write(root, "Shop.sln", "");
        write(root, "src/Shop.csproj", "<Project Sdk=\"Microsoft.NET.Sdk.Web\"></Project>");
        write(root, "requirements.txt", "flask\n");
        std::fs::create_dir_all(root.join(".githooks")).unwrap();
        let rust: Requirement = serde_json::from_value(json!({ "tool": "rust", "channel": "nightly", "targets": ["wasm32-unknown-unknown"], "components": ["clippy"] })).unwrap();
        let dotnet: Requirement = serde_json::from_value(json!({ "tool": "dotnet", "workloads": ["wasm-tools"] })).unwrap();
        let steps = configure_steps(root, &[rust, dotnet], &[String::from("API_TOKEN")]);
        let ids: Vec<&str> = steps.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["env:.env", "rust:targets", "rust:components", "dotnet:workloads", "dotnet:dev-certs", "playwright:web/package.json", "restore:Shop.sln", "restore:web/package.json", "restore:Cargo.toml", "restore:requirements.txt", "git:hooks", "variable:API_TOKEN"]);
        let step = |id: &str| steps.iter().find(|s| s.id == id).unwrap().clone();
        assert!(step("env:.env").script.contains("Copy-Item -LiteralPath '.env.example' -Destination '.env'"));
        assert!(step("env:.env").about.contains("(API_TOKEN, STRIPE_SECRET_KEY)") && step("env:.env").link == "variables");
        assert_eq!(step("rust:targets").script, "rustup target add wasm32-unknown-unknown --toolchain nightly");
        assert_eq!(step("rust:components").script, "rustup component add clippy --toolchain nightly");
        assert_eq!((step("dotnet:workloads").script.as_str(), step("dotnet:workloads").admin), ("dotnet workload install wasm-tools", true));
        assert_eq!(step("dotnet:dev-certs").script, "dotnet dev-certs https --trust");
        assert_eq!(step("restore:web/package.json").script, "Push-Location -LiteralPath 'web'\nnpm ci\nPop-Location");
        assert_eq!(step("restore:Cargo.toml").script, "cargo fetch", "the workspace, not its members");
        assert!(step("restore:requirements.txt").script.ends_with(" -m pip install --user -r 'requirements.txt'"));
        assert!(step("git:hooks").own && step("restore:Shop.sln").own && !step("rust:targets").own);
        let variable = step("variable:API_TOKEN");
        assert!(variable.script.is_empty() && variable.link == "variables");
        // .env made already: no step for it
        write(root, ".env", "");
        assert!(!configure_steps(root, &[], &[]).iter().any(|s| s.id.starts_with("env:")));
    }

    /// A folder named with a typographic quote, which PowerShell ends a single-quoted string at as it does at `'`,
    /// stays inside its quotes in the step made from it: the step copying `.env`'s example is offered before the
    /// project is trusted, and the rest of the folder's name ran as code.
    #[test]
    fn a_folder_named_with_a_typographic_quote_stays_inside_its_quotes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let folder = "a\u{2019}; calc; \u{2018}b";
        write(root, &format!("{folder}/.env.example"), "A=1\n");
        let steps = configure_steps(root, &[], &[]);
        let script = &steps.iter().find(|s| s.id.starts_with("env:")).expect("the step").script;
        assert!(script.contains("Copy-Item -LiteralPath 'a\u{2019}\u{2019}; calc; \u{2018}\u{2018}b/.env.example'"), "{script}");
        let outside = script.replace("\u{2019}\u{2019}", "").replace("\u{2018}\u{2018}", "");
        assert!(!outside.contains(['\u{2018}', '\u{2019}']), "every one doubled: {script}");
    }
}
