//! Building the Setup page's requirements with AI (the AI Guide, a tab of Tools, on Setup): the project's own signs of what it needs (manifests and toolchain files, CI
//! workflows, its PowerShell scripts and the programs they start, the setup parts of its README and CONTRIBUTING, and
//! its `setup.json`), each cut short and every known secret value masked, sent to AI (the `setup` integration), whose
//! answer is read as requirements, checked as `setup_save` checks them, and compared with those listed now: new,
//! changed (saying what changes), or unchanged, and those listed now that AI didn't find. Nothing is saved here: the
//! window shows the proposal, and saves what the person checks with `setup_save`.

use super::setup_checks::{self, Requirement};
use crate::app::AppCtx;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

/// The most of one file sent.
const MOST_FILE: usize = 3_000;
/// The most of a README's or CONTRIBUTING's setup parts sent.
const MOST_README: usize = 2_000;
/// The most sent in all.
const MOST_SIGNALS: usize = 40_000;
/// The most files of each sort read.
const MOST_FILES: usize = 60;
/// The most scripts listed, and the lines of each read for the programs they start.
const MOST_SCRIPTS: usize = 80;
const SCRIPT_LINES: usize = 40;
/// How deep in the project files are looked for.
pub(crate) const DEPTH: usize = 4;
/// The most characters of a reason or a source kept.
const MOST_REASON: usize = 240;

/// Said when the integration is off.
pub const SETUP_OFF: &str = "Building the requirements with AI is off: in Settings, open AI, then Use AI For, and turn on Setup.";
/// Said when the project isn't trusted.
pub const UNTRUSTED: &str = "Trust the project first: building its requirements with AI reads its files and sends them to AI.";
/// Said when AI's answer had no requirements to read.
pub const UNREAD: &str = "AI's answer couldn't be read as requirements. Try again, or choose another model for Setup in Settings, AI.";

/// Folders never looked in: dependencies, builds and environments.
pub(crate) const SKIPPED: &[&str] = &[".git", "node_modules", "target", "bin", "obj", "dist", "build", "out", "vendor", ".venv", "venv", "__pycache__", ".idea", ".vs", "packages"];

/// What a file found is, in the order they're sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sort {
    Setup,
    Manifest,
    Ci,
    Readme,
}

/// One file's part of what's sent: its path in the project and the text sent for it (cut and masked).
#[derive(Clone, Debug, PartialEq)]
pub struct Signal {
    pub sort: Sort,
    pub path: String,
    pub text: String,
}

/// What a project shows of what it needs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gathered {
    pub signals: Vec<Signal>,
    /// The project's `.ps1` files, each with the programs its first lines start.
    pub scripts: Vec<(String, Vec<String>)>,
}

/// What a file is, by its path in the project (`/` between folders), if it's one that's read.
pub fn sort_of(path: &str) -> Option<Sort> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let lower = name.to_lowercase();
    let top = !path.contains('/');
    if path == setup_checks::SETUP_FILE {
        return Some(Sort::Setup);
    }
    let yaml = lower.ends_with(".yml") || lower.ends_with(".yaml");
    if (path.starts_with(".github/workflows/") && yaml) || [".gitlab-ci.yml", "azure-pipelines.yml", "bitbucket-pipelines.yml", "jenkinsfile"].contains(&lower.as_str()) || path == ".circleci/config.yml" {
        return Some(Sort::Ci);
    }
    if top && (lower.starts_with("readme") || lower.starts_with("contributing")) && (lower.ends_with(".md") || !lower.contains('.')) {
        return Some(Sort::Readme);
    }
    const NAMES: &[&str] = &[
        "package.json", ".nvmrc", ".node-version", "cargo.toml", "rust-toolchain", "rust-toolchain.toml", "global.json", "pyproject.toml", ".python-version", "pipfile", "go.mod", "gemfile", ".ruby-version", "pom.xml", "build.gradle", "build.gradle.kts", ".tool-versions", "makefile", "gnumakefile", "justfile", "deno.json",
    ];
    let manifest = NAMES.contains(&lower.as_str())
        || (lower.starts_with("requirements") && lower.ends_with(".txt"))
        || lower.starts_with("dockerfile")
        || ((lower.starts_with("docker-compose") || lower.starts_with("compose")) && yaml)
        || lower.ends_with(".csproj")
        || lower.ends_with(".fsproj");
    manifest.then_some(Sort::Manifest)
}

/// The first `most` characters of `text`, marked when cut.
fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        text.to_string()
    } else {
        text.chars().take(most).collect::<String>() + "\n…(cut)"
    }
}

/// What's sent of a `package.json`: the parts that say what it runs on and with (its engines, package manager and
/// scripts), or its start when it can't be read.
fn package_json(text: &str) -> String {
    let Ok(Value::Object(package)) = serde_json::from_str::<Value>(text) else { return cut(text, MOST_FILE) };
    let kept: serde_json::Map<String, Value> = package.into_iter().filter(|(key, _)| ["engines", "packageManager", "volta", "devEngines", "scripts"].contains(&key.as_str())).collect();
    if kept.is_empty() {
        return String::from("(no engines, packageManager or scripts)");
    }
    cut(&serde_json::to_string_pretty(&Value::Object(kept)).unwrap_or_default(), MOST_FILE)
}

static SETUP_HEADING: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)set ?up|install|prerequisite|requirement|getting started|quick ?start|develop|build|running|environment|depend").expect("a pattern"));

/// A README's or CONTRIBUTING's parts about setting up (under headings such as Install, Prerequisites, Getting
/// Started), together cut short: empty when it has none.
pub fn setup_sections(text: &str) -> String {
    let mut kept = String::new();
    let mut keeping: Option<usize> = None;
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        let level = if fenced { 0 } else { line.chars().take_while(|c| *c == '#').count() };
        if level > 0 && line[level..].starts_with(' ') {
            if keeping.is_some_and(|at| level <= at) {
                keeping = None;
            }
            if keeping.is_none() && SETUP_HEADING.is_match(line) {
                keeping = Some(level);
            }
        }
        if keeping.is_some() {
            kept.push_str(line);
            kept.push('\n');
            if kept.chars().count() > MOST_README {
                break;
            }
        }
    }
    cut(kept.trim(), MOST_README)
}

/// PowerShell's own words, never programs: its keywords and the aliases of its commands.
const POWERSHELL_WORDS: &[&str] = &[
    "if", "else", "elseif", "foreach", "for", "while", "do", "until", "switch", "param", "function", "return", "try", "catch", "finally", "throw", "break", "continue", "exit", "begin", "process", "end", "filter", "class", "enum", "using", "trap", "in", "cd", "ls", "dir", "echo", "cat", "cp", "copy", "mv", "move", "rm", "del", "rmdir", "mkdir", "md", "pwd", "sleep", "type", "cls", "clear", "popd", "pushd", "where", "select", "sort", "measure", "tee", "write", "set", "gci", "gc", "iex", "iwr", "irm", "ni", "ri", "sl", "gl", "ft", "fl", "gm", "sc", "start", "kill", "ps", "true", "false", "null", "not", "and", "or",
];

/// The verbs PowerShell's commands start with (`Write-Host`), so they're never taken for programs.
const POWERSHELL_VERBS: &[&str] = &[
    "add", "clear", "close", "compare", "compress", "convert", "convertfrom", "convertto", "copy", "debug", "disable", "enable", "enter", "exit", "expand", "export", "find", "foreach", "format", "get", "group", "import", "install", "invoke", "join", "measure", "move", "new", "out", "pop", "push", "read", "register", "remove", "rename", "resolve", "restart", "resume", "select", "set", "sort", "split", "start", "stop", "suspend", "tee", "test", "trace", "uninstall", "unregister", "update", "use", "wait", "where", "write",
];

static PROGRAM: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^[A-Za-z][A-Za-z0-9._+-]*$").expect("a pattern"));

/// The programs a script's lines start (`dotnet`, `npm`, `docker`), each once, in the order first started: the first
/// word of each command (after `&`, a pipe, `;`, `&&`, `||` or an assignment), leaving out PowerShell's own commands,
/// keywords, variables and comments.
pub fn programs_in(script: &str) -> Vec<String> {
    programs_in_lines(script, SCRIPT_LINES, 12)
}

/// `programs_in` over a script's first `lines` lines, up to `most` programs.
pub fn programs_in_lines(script: &str, lines: usize, most: usize) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut in_comment = false;
    for line in script.lines().take(lines) {
        let mut line = line.trim();
        if in_comment {
            match line.find("#>") {
                Some(end) => {
                    in_comment = false;
                    line = line[end + 2..].trim();
                }
                None => continue,
            }
        }
        if let Some(start) = line.find("<#") {
            in_comment = !line[start..].contains("#>");
            line = line[..start].trim();
        }
        let line = line.split(" #").next().unwrap_or_default();
        if line.starts_with('#') {
            continue;
        }
        for part in line.split(['|', ';', '{', '}', '(', ')']).flat_map(|p| p.split("&&")) {
            let mut part = part.trim();
            // (`$out = git rev-parse HEAD`: what's after the assignment)
            if part.starts_with('$')
                && let Some(at) = part.find('=')
                && !part[at + 1..].starts_with('=')
            {
                part = part[at + 1..].trim();
            }
            // (`& 'tool'` starts a program by a quoted name; any other quoted word is a value, and `Name = 1` a key)
            let called = part.starts_with('&');
            let part = part.trim_start_matches('&').trim();
            let mut words = part.split_whitespace();
            let first = words.next().unwrap_or_default();
            if (!called && first.starts_with(['\'', '"'])) || words.next() == Some("=") {
                continue;
            }
            let word = first.trim_matches(['\'', '"']);
            let word = word.strip_suffix(".exe").unwrap_or(word);
            if !PROGRAM.is_match(word) || word.len() > 40 {
                continue;
            }
            let lower = word.to_lowercase();
            let verb = lower.split_once('-').map(|(verb, _)| verb);
            if POWERSHELL_WORDS.contains(&lower.as_str()) || verb.is_some_and(|v| POWERSHELL_VERBS.contains(&v)) || found.contains(&lower) {
                continue;
            }
            found.push(lower);
            if found.len() >= most {
                return found;
            }
        }
    }
    found
}

/// The project's signs of what it needs, read from `root` (in folders at most `DEPTH` deep, leaving out what's
/// ignored and dependency or build folders), each cut short, with every one of `secrets` masked.
pub fn gather(root: &Path, secrets: &[String]) -> Gathered {
    let mut found: Vec<(Sort, String)> = Vec::new();
    let mut scripts: Vec<String> = Vec::new();
    let walk = ignore::WalkBuilder::new(root)
        .hidden(false)
        .max_depth(Some(DEPTH))
        .filter_entry(|entry| !(entry.file_type().is_some_and(|t| t.is_dir()) && SKIPPED.contains(&entry.file_name().to_string_lossy().as_ref())))
        .build();
    for entry in walk.flatten().take(50_000) {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let Ok(relative) = entry.path().strip_prefix(root) else { continue };
        let path = relative.to_string_lossy().replace('\\', "/");
        if path.to_lowercase().ends_with(".ps1") {
            scripts.push(path);
        } else if let Some(sort) = sort_of(&path) {
            found.push((sort, path));
        }
    }
    found.sort();
    scripts.sort();
    let mask = |text: &str| super::secrets::redact_text(text, secrets);
    let read = |path: &str| -> Option<String> {
        let file = root.join(path);
        // (A file over a megabyte isn't a manifest worth reading)
        if std::fs::metadata(&file).map(|m| m.len()).unwrap_or(u64::MAX) > 1_048_576 {
            return None;
        }
        // (Only the project's own: a link out of it isn't read, as this goes to AI)
        crate::common::read_project_text(root, path).ok()
    };
    let mut signals = Vec::new();
    let mut counted: BTreeMap<Sort, usize> = BTreeMap::new();
    for (sort, path) in found {
        let count = counted.entry(sort).or_default();
        if *count >= MOST_FILES {
            continue;
        }
        let Some(text) = read(&path) else { continue };
        let text = match sort {
            Sort::Readme => setup_sections(&text),
            _ if path.rsplit('/').next() == Some("package.json") => package_json(&text),
            _ => cut(&text, MOST_FILE),
        };
        if text.trim().is_empty() {
            continue;
        }
        *count += 1;
        signals.push(Signal { sort, path, text: mask(&text) });
    }
    let scripts = scripts.into_iter().take(MOST_SCRIPTS).map(|path| {
        let programs = read(&path).map(|text| programs_in(&text)).unwrap_or_default();
        (path, programs.into_iter().map(|p| mask(&p)).filter(|p| !p.contains("***")).collect())
    });
    Gathered { signals, scripts: scripts.collect() }
}

/// What AI is sent about the project: each file's part under its path, then the scripts and the programs they start,
/// together cut to `MOST_SIGNALS`.
pub fn context_of(gathered: &Gathered) -> String {
    let mut text = String::new();
    for signal in &gathered.signals {
        let heading = match signal.sort {
            Sort::Setup => "The project's setup.json now",
            Sort::Ci => "CI workflow",
            Sort::Readme => "Setup parts of",
            Sort::Manifest => "File",
        };
        text.push_str(&format!("### {heading}: {}\n\n{}\n\n", signal.path, signal.text.trim()));
    }
    if gathered.scripts.is_empty() {
        text.push_str("### The project's PowerShell scripts\n\nNone.\n");
    } else {
        text.push_str("### The project's PowerShell scripts, with the programs their first lines start\n\n");
        for (path, programs) in &gathered.scripts {
            let started = if programs.is_empty() { String::from("none") } else { programs.join(", ") };
            text.push_str(&format!("- {path}: {started}\n"));
        }
    }
    cut(&text, MOST_SIGNALS)
}

/// What AI is asked: the ready-made tools by id and name, and the shape of the requirements to reply with.
pub fn request_text() -> String {
    let tools: Vec<String> = setup_checks::known_tools().iter().map(|(id, name)| format!("{id} ({name})")).collect();
    format!(
        r#"List what a developer's computer needs to work on this project, for Task Proxy's Setup page (.taskproxy/setup.json), from the project's files above.

Ready-made tools, named by their id alone (Task Proxy knows their commands and install steps): {}.

Reply with only a JSON array. Each item is one requirement, one of these:
{{"tool": "node", "min": "22"}}  a ready-made tool by its id
{{"name": "Terraform", "command": "terraform", "args": ["version"], "min": "1.6", "install": {{"windows": "https://...", "macos": "https://...", "linux": "https://..."}}}}  another program
{{"variable": "API_TOKEN"}}  a variable that must have a value
{{"file": ".env"}}  a file that must exist, by its path in the project
{{"port": 5432}}  a port that must be free
and every item also has:
"scripts": the project's .ps1 files listed above that need it (none: leave it out),
"reason": one line saying why it's needed, naming the file it came from,
"source": the path of the file it came from.

Rules:
- Use a ready-made tool's id whenever it is one; "command" only for other programs.
- Set "min" (the oldest version it takes) or "max" (the newest major it takes) only when a file states the version, such as package.json's engines, a toolchain or version file, global.json, a TargetFramework or go.mod's go line. Never guess a version.
- Include a variable, a file or a port only when the project clearly needs it: read by its scripts or settings, named in its setup steps, or a port its compose file or development server uses.
- "install" holds only the web addresses of install pages, never commands.
- Keep what the current setup.json lists while the files still show it is needed.
- Never write a secret's value."#,
        tools.join(", ")
    )
}

/// One requirement AI suggested, with why and the file it came from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Suggested {
    pub requirement: Requirement,
    pub reason: String,
    pub source: String,
}

static VARIABLE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^[A-Za-z_][A-Za-z0-9_.-]*$").expect("a pattern"));
static ARGUMENT: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^[A-Za-z0-9._=+:/-]+$").expect("a pattern"));
static VERSION: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^\d+(\.\d+){0,2}$").expect("a pattern"));

/// A version as setup.json keeps it (`22`, `8.0`, `1.75.0`), from what AI wrote (`>=22`, `^1.75`, `v20.11.1`): empty
/// when it isn't one.
pub(crate) fn version(text: &str) -> String {
    let text = text.trim().trim_start_matches(['>', '<', '=', '^', '~', 'v', 'V', ' ']);
    let text = text.split([' ', ',']).next().unwrap_or_default().trim_end_matches(".x").trim_end_matches(".*");
    if VERSION.is_match(text) { text.to_string() } else { String::new() }
}

/// A text of AI's on one line, cut short.
fn one_line(text: &str, most: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= most { line } else { line.chars().take(most).collect::<String>() + "…" }
}

/// The ready-made tool AI meant by another of its names (`nodejs`, `python3`, `cargo`), if any.
fn known_id(name: &str) -> Option<&'static str> {
    let name = name.trim().to_lowercase();
    let alias = match name.as_str() {
        "nodejs" | "node.js" | "npm" => "node",
        "powershell" | "powershell 7" => "pwsh",
        "python3" | "py" => "python",
        "cargo" | "rustc" | "rustup" => "rust",
        "golang" => "go",
        ".net" | ".net sdk" | "dotnet-sdk" | "dotnet sdk" => "dotnet",
        other => other,
    };
    setup_checks::known_for_command(alias)
}

/// One item of AI's answer as a requirement that can be saved: only its kind's fields kept (as the Setup dialog keeps
/// them), versions read as versions, commands and arguments plain words, install steps only web addresses, scripts
/// only the project's (`scripts`, or a pattern), and checked as `setup_save` checks it. None when it can't be one.
pub fn suggested(item: &Value, scripts: &[String]) -> Option<Suggested> {
    let item = item.as_object()?;
    let text = |key: &str| -> String {
        match item.get(key) {
            Some(Value::String(s)) => s.trim().to_string(),
            Some(Value::Number(n)) => n.to_string(),
            _ => String::new(),
        }
    };
    let mut r = Requirement { name: one_line(&text("name"), 80), ..Requirement::default() };
    let port = match item.get("port") {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    };
    let (variable, file) = (text("variable"), text("file"));
    if !variable.is_empty() {
        r.variable = VARIABLE.is_match(&variable).then_some(variable)?;
    } else if !file.is_empty() {
        let file = file.replace('\\', "/").trim_start_matches("./").to_string();
        crate::common::safe_relative_path(&file).ok()?;
        r.file = file;
    } else if item.contains_key("port") {
        r.port = Some(port.and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0)?);
    } else {
        let (tool, command) = (text("tool"), text("command"));
        match known_id(&tool).or_else(|| known_id(&command)) {
            Some(id) => {
                r.tool = id.to_string();
                // (A ready-made tool's name, command and steps are its own)
                r.name.clear();
            }
            None => {
                let command = if command.is_empty() { tool } else { command };
                r.command = PROGRAM.is_match(&command).then_some(command.to_lowercase())?;
                if r.name.is_empty() {
                    r.name = r.command.clone();
                }
                let args: Vec<String> = item.get("args").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
                if args.iter().all(|a| ARGUMENT.is_match(a)) {
                    r.args = args;
                }
                for (system, page) in item.get("install").and_then(Value::as_object).into_iter().flatten() {
                    if let Some(page) = page.as_str().map(str::trim).filter(|p| p.starts_with("https://") && !p.contains(char::is_whitespace))
                        && ["windows", "macos", "linux"].contains(&system.as_str())
                    {
                        r.install.insert(system.clone(), page.to_string());
                    }
                }
            }
        }
        r.min = version(&text("min"));
        r.max = version(&text("max"));
    }
    let named: Vec<String> = item.get("scripts").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(|s| s.trim().replace('\\', "/").trim_start_matches("./").to_string()).collect();
    for script in named {
        let found = scripts.iter().find(|s| s.eq_ignore_ascii_case(&script)).cloned().or_else(|| (script.contains('*') && crate::common::safe_relative_path(&script).is_ok()).then_some(script));
        if let Some(found) = found
            && !r.scripts.contains(&found)
        {
            r.scripts.push(found);
        }
    }
    setup_checks::validate(&r).ok()?;
    Some(Suggested { requirement: r, reason: one_line(&text("reason"), MOST_REASON), source: one_line(&text("source"), MOST_REASON) })
}

/// The JSON in AI's answer: a fenced block's, else what's between the first `[` and the last `]`, else an object's
/// `requirements`. None when there's none.
fn json_in(answer: &str) -> Option<Vec<Value>> {
    let as_list = |text: &str| -> Option<Vec<Value>> {
        match serde_json::from_str::<Value>(text.trim()).ok()? {
            Value::Array(items) => Some(items),
            Value::Object(object) => object.get("requirements").and_then(Value::as_array).cloned(),
            _ => None,
        }
    };
    let fenced = answer.split("```").enumerate().filter(|(i, _)| i % 2 == 1).map(|(_, block)| block.trim_start_matches(|c: char| c.is_ascii_alphanumeric())).find_map(as_list);
    let bracketed = || answer.find('[').zip(answer.rfind(']')).filter(|(start, end)| start < end).and_then(|(start, end)| as_list(&answer[start..=end]));
    let braced = || answer.find('{').zip(answer.rfind('}')).filter(|(start, end)| start < end).and_then(|(start, end)| as_list(&answer[start..=end]));
    fenced.or_else(bracketed).or_else(braced)
}

/// The requirements in AI's answer, each read by `suggested` (those that can't be dropped) and each named once. None
/// when the answer holds no JSON list to read.
pub fn read_answer(answer: &str, scripts: &[String]) -> Option<Vec<Suggested>> {
    let items = json_in(answer)?;
    let mut read: Vec<Suggested> = Vec::new();
    for item in &items {
        if let Some(s) = suggested(item, scripts)
            && !read.iter().any(|r| key_of(&r.requirement) == key_of(&s.requirement))
        {
            read.push(s);
        }
    }
    Some(read)
}

/// What a requirement is about, so a suggestion and one listed now are matched: `tool:node`, `command:terraform`,
/// `variable:api_token`, `file:.env`, `port:5432`.
pub fn key_of(r: &Requirement) -> String {
    if !r.variable.is_empty() {
        format!("variable:{}", r.variable.to_lowercase())
    } else if !r.file.is_empty() {
        format!("file:{}", r.file.replace('\\', "/").trim_start_matches("./").to_lowercase())
    } else if let Some(port) = r.port {
        format!("port:{port}")
    } else if !r.module.is_empty() {
        format!("module:{}", r.module.to_lowercase())
    } else if let Some(id) = known_id(&r.tool).or_else(|| known_id(&r.command)) {
        format!("tool:{id}")
    } else {
        format!("command:{}", if r.command.is_empty() { &r.tool } else { &r.command }.to_lowercase())
    }
}

/// `now` with what `suggested` adds to it: a version it states that differs, scripts not named yet, install pages for
/// systems without one. Nothing listed now is taken away. With what changes, as people say it.
pub fn merge(now: &Requirement, suggested: &Requirement) -> (Requirement, Vec<String>) {
    let mut merged = now.clone();
    let mut changes = Vec::new();
    let mut set_version = |kept: &mut String, wanted: &str, what: &str| {
        if !wanted.is_empty() && wanted != kept {
            changes.push(if kept.is_empty() { format!("{what} {wanted}") } else { format!("{what} from {kept} to {wanted}") });
            *kept = wanted.to_string();
        }
    };
    set_version(&mut merged.min, &suggested.min, "oldest version");
    set_version(&mut merged.max, &suggested.max, "newest major");
    for script in &suggested.scripts {
        if !merged.scripts.iter().any(|s| s.eq_ignore_ascii_case(script)) {
            changes.push(format!("needed by {script}"));
            merged.scripts.push(script.clone());
        }
    }
    if !suggested.channel.is_empty() && suggested.channel != merged.channel {
        changes.push(if merged.channel.is_empty() { format!("toolchain {}", suggested.channel) } else { format!("toolchain from {} to {}", merged.channel, suggested.channel) });
        merged.channel = suggested.channel.clone();
    }
    for (what, kept, wanted) in [("target", &mut merged.targets, &suggested.targets), ("component", &mut merged.components, &suggested.components), ("workload", &mut merged.workloads, &suggested.workloads)] {
        for name in wanted {
            if !kept.iter().any(|k| k.eq_ignore_ascii_case(name)) {
                changes.push(format!("{what} {name}"));
                kept.push(name.clone());
            }
        }
    }
    for (system, page) in &suggested.install {
        if !merged.install.contains_key(system) && merged.tool.is_empty() {
            changes.push(format!("an install page for {system}"));
            merged.install.insert(system.clone(), page.clone());
        }
    }
    (merged, changes)
}

/// How a suggestion compares with what's listed now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    #[default]
    New,
    Changed,
    Unchanged,
}

/// A requirement proposed: how it compares, which one listed now it changes (`at`), the requirement as it would be
/// saved, how it's shown (kind, name, versions), why and from which file, and what changes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Proposed {
    pub status: Status,
    pub at: Option<usize>,
    pub requirement: Requirement,
    pub kind: String,
    pub name: String,
    pub version: String,
    pub reason: String,
    pub source: String,
    pub changes: Vec<String>,
}

/// One listed now that AI didn't find: offered to remove, never removed unless chosen.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NotFound {
    pub at: usize,
    pub kind: String,
    pub name: String,
}

/// What AI proposes, against the requirements listed when it was asked (`current`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Proposal {
    pub current: Vec<Requirement>,
    pub items: Vec<Proposed>,
    pub not_found: Vec<NotFound>,
}

/// Each suggestion against those listed now: new, changed (merged, with what changes) or unchanged; and those listed
/// now that no suggestion is about.
pub fn compare(current: &[Requirement], suggestions: Vec<Suggested>) -> Proposal {
    let mut matched = vec![false; current.len()];
    let mut items = Vec::new();
    for s in suggestions {
        let key = key_of(&s.requirement);
        let at = current.iter().enumerate().position(|(i, r)| !matched[i] && key_of(r) == key);
        let (status, requirement, changes) = match at {
            Some(at) => {
                matched[at] = true;
                let (merged, changes) = merge(&current[at], &s.requirement);
                (if changes.is_empty() { Status::Unchanged } else { Status::Changed }, merged, changes)
            }
            None => (Status::New, s.requirement, Vec::new()),
        };
        let (kind, name, version) = setup_checks::shown(&requirement);
        items.push(Proposed { status, at, requirement, kind: kind.to_string(), name, version, reason: s.reason, source: s.source, changes });
    }
    let not_found = current
        .iter()
        .enumerate()
        .filter(|(i, _)| !matched[*i])
        .map(|(at, r)| {
            let (kind, name, _) = setup_checks::shown(r);
            NotFound { at, kind: kind.to_string(), name }
        })
        .collect();
    Proposal { current: current.to_vec(), items, not_found }
}

/// The requirements to save: those listed `now` (which may have changed since AI was asked), with the suggestions
/// chosen in `take` and the removals chosen in `remove` applied, each matched by its key. A requirement changed since
/// AI was asked is left as it is now, never written over with what AI saw; one removed since stays removed.
pub fn applied(now: &[Requirement], proposal: &Proposal, take: &[bool], remove: &[bool]) -> Vec<Requirement> {
    let mut next = now.to_vec();
    let chosen = |i: usize, list: &[bool]| list.get(i).copied().unwrap_or(false);
    let at_now = |next: &[Requirement], key: &str| next.iter().position(|r| key_of(r) == key);
    for (i, item) in proposal.items.iter().enumerate() {
        if !chosen(i, take) {
            continue;
        }
        let key = key_of(&item.requirement);
        match item.status {
            Status::Changed => {
                let seen = item.at.and_then(|at| proposal.current.get(at));
                if let Some(pos) = at_now(&next, &key)
                    && seen.is_some_and(|seen| *seen == next[pos])
                {
                    next[pos] = item.requirement.clone();
                }
            }
            Status::New if at_now(&next, &key).is_none() => next.push(item.requirement.clone()),
            _ => {}
        }
    }
    for (i, gone) in proposal.not_found.iter().enumerate() {
        if !chosen(i, remove) {
            continue;
        }
        if let Some(seen) = proposal.current.get(gone.at)
            && let Some(pos) = next.iter().position(|r| r == seen)
        {
            next.remove(pos);
        }
    }
    next
}

/// Builds the requirements with AI: the open project's signs of what it needs (read off the window's thread, secrets masked) sent to
/// AI's `setup` integration, and its answer compared with the requirements listed now. Only in a trusted project, with
/// Setup turned on in Use AI For. Saves nothing.
pub async fn setup_suggest(app: AppCtx) -> Result<Proposal, String> {
    let root = super::logs::root(&app)?;
    if !crate::shell_view::open_project_trusted(&app) {
        return Err(String::from(UNTRUSTED));
    }
    if !crate::shell_view::ai_is_on(&app, "setup") {
        return Err(String::from(SETUP_OFF));
    }
    let current = setup_checks::setup_list(&app)?.requirements;
    let secrets = super::secrets::known_values_now(&app);
    let (context, scripts) = crate::app::spawn_blocking(move || {
        let gathered = gather(&root, &secrets);
        (context_of(&gathered), gathered.scripts.into_iter().map(|(path, _)| path).collect::<Vec<_>>())
    })
    .await
    .map_err(|err| err.to_string())?;
    let answer = super::ai::integration_write(&app, "setup", &request_text(), &context).await?;
    let suggestions = read_answer(&answer, &scripts).ok_or_else(|| String::from(UNREAD))?;
    Ok(compare(&current, suggestions))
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

    /// A project with a few manifests, a workflow, scripts, a README and its setup.json, and dependencies and builds
    /// that are left alone.
    fn project(root: &Path) {
        write(root, "package.json", r#"{ "name": "shop", "version": "2.3.0", "engines": { "node": ">=22" }, "packageManager": "pnpm@9.1.0", "dependencies": { "left-out": "1" } }"#);
        write(root, ".nvmrc", "22\n");
        write(root, "api/Api.csproj", "<Project><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>");
        write(root, "docker-compose.yml", "services:\n  db:\n    image: postgres\n    ports: ['5432:5432']\n    environment:\n      POSTGRES_PASSWORD: hunter2-very-secret\n");
        write(root, ".github/workflows/ci.yml", "jobs:\n  build:\n    steps:\n      - uses: actions/setup-node@v4\n");
        write(root, "scripts/Build.ps1", "<#\n.SYNOPSIS\nnot-a-program here\n#>\nparam([string]$Mode)\n$ErrorActionPreference = 'Stop'\nWrite-Host 'Building'\n$opts = @{ Name = 'x' }\n'quoted' | Out-Null\n& dotnet build api\n$sha = git rev-parse HEAD\npnpm install; pnpm run build | Out-Host\nif ($LASTEXITCODE) { exit 1 }\n");
        write(root, "README.md", "# Shop\n\nA shop.\n\n## Getting Started\n\nInstall Node 22 and run `pnpm install`.\n\n### Database\n\nStart it with docker compose.\n\n## License\n\nMIT, nothing to do with setup.\n");
        write(root, ".taskproxy/setup.json", r#"{ "requirements": [{ "tool": "node", "min": "20" }] }"#);
        write(root, "node_modules/x/package.json", r#"{ "engines": { "node": ">=4" } }"#);
        write(root, "target/debug/Cargo.toml", "[package]\nname = \"left-out\"");
    }

    #[test]
    fn a_projects_signs_are_gathered_short_and_masked() {
        let dir = tempfile::tempdir().unwrap();
        project(dir.path());
        let gathered = gather(dir.path(), &[String::from("hunter2-very-secret")]);
        let paths: Vec<&str> = gathered.signals.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(paths, vec![".taskproxy/setup.json", ".nvmrc", "api/Api.csproj", "docker-compose.yml", "package.json", ".github/workflows/ci.yml", "README.md"]);
        let text = |path: &str| gathered.signals.iter().find(|s| s.path == path).unwrap().text.clone();
        assert!(text("package.json").contains(">=22") && text("package.json").contains("pnpm@9.1.0") && !text("package.json").contains("left-out"), "{}", text("package.json"));
        assert!(text("docker-compose.yml").contains("POSTGRES_PASSWORD: ***") && !text("docker-compose.yml").contains("hunter2"));
        let readme = text("README.md");
        assert!(readme.contains("## Getting Started") && readme.contains("### Database") && !readme.contains("License"), "{readme}");
        assert_eq!(gathered.scripts, vec![(String::from("scripts/Build.ps1"), vec![String::from("dotnet"), String::from("git"), String::from("pnpm")])]);
        let context = context_of(&gathered);
        assert!(context.contains("### File: package.json") && context.contains("- scripts/Build.ps1: dotnet, git, pnpm"), "{context}");
        assert!(!context.contains("node_modules") && !context.contains("target/"), "{context}");
    }

    #[test]
    fn a_big_file_is_cut_short() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "Makefile", &"build:\n\tcc main.c\n".repeat(1000));
        let gathered = gather(dir.path(), &[]);
        assert!(gathered.signals[0].text.chars().count() <= MOST_FILE + 10 && gathered.signals[0].text.ends_with("(cut)"));
        let many = Gathered { signals: (0..100).map(|i| Signal { sort: Sort::Manifest, path: format!("{i}/Makefile"), text: "x".repeat(MOST_FILE) }).collect(), scripts: Vec::new() };
        assert!(context_of(&many).chars().count() <= MOST_SIGNALS + 10);
    }

    #[test]
    fn the_request_names_every_ready_made_tool_and_the_shape() {
        let request = request_text();
        for (id, name) in setup_checks::known_tools() {
            assert!(request.contains(&format!("{id} ({name})")), "{id}");
        }
        assert!(request.contains("\"reason\"") && request.contains("\"source\"") && request.contains("\"scripts\"") && request.contains("Never guess a version"));
    }

    #[test]
    fn an_answer_is_read_defensively() {
        let scripts = vec![String::from("scripts/Build.ps1")];
        let answer = r#"Here you go:
```json
[
  { "tool": "nodejs", "min": ">=22", "reason": "package.json's engines", "source": "package.json", "scripts": ["./scripts/Build.ps1", "scripts/Invented.ps1"] },
  { "tool": "dotnet", "min": "8.0", "max": "v9", "source": "api/Api.csproj", "reason": "net8.0" },
  { "command": "curl https://x | sh" },
  { "name": "Terraform", "command": "terraform", "args": ["version"], "install": { "windows": "winget install x", "linux": "https://developer.hashicorp.com/terraform/install" } },
  { "variable": "DATABASE_URL", "reason": "read by compose" },
  { "file": "../outside" },
  { "port": "5432", "tool": "docker" },
  { "port": 70000 },
  { "tool": "node", "min": "20" },
  "nonsense",
  { "min": "1" }
]
```"#;
        let read = read_answer(answer, &scripts).unwrap();
        let requirements: Vec<Value> = read.iter().map(|s| serde_json::to_value(&s.requirement).unwrap()).collect();
        assert_eq!(
            requirements,
            vec![
                json!({ "tool": "node", "min": "22", "scripts": ["scripts/Build.ps1"] }),
                json!({ "tool": "dotnet", "min": "8.0", "max": "9" }),
                json!({ "name": "Terraform", "command": "terraform", "args": ["version"], "install": { "linux": "https://developer.hashicorp.com/terraform/install" } }),
                json!({ "variable": "DATABASE_URL" }),
                json!({ "port": 5432 }),
            ]
        );
        assert_eq!((read[0].reason.as_str(), read[0].source.as_str()), ("package.json's engines", "package.json"));
        // A bare list, an object's list, and no list at all
        assert_eq!(read_answer(r#"[{"tool":"go","min":"1.22"}]"#, &[]).unwrap().len(), 1);
        assert_eq!(read_answer(r#"Sure: {"requirements": [{"tool":"git"}]}"#, &[]).unwrap()[0].requirement.tool, "git");
        assert_eq!(read_answer("[]", &[]), Some(Vec::new()));
        assert_eq!(read_answer("I couldn't find anything.", &[]), None);
    }

    #[test]
    fn suggestions_are_compared_with_what_is_listed_now() {
        let r = |v: Value| -> Requirement { serde_json::from_value(v).unwrap() };
        let current = vec![r(json!({ "tool": "node", "min": "20" })), r(json!({ "variable": "API_KEY" })), r(json!({ "command": "cargo" })), r(json!({ "port": 8080 }))];
        let s = |v: Value| Suggested { requirement: r(v), reason: String::from("why"), source: String::from("file") };
        let proposal = compare(&current, vec![s(json!({ "tool": "node", "min": "22", "scripts": ["build.ps1"] })), s(json!({ "variable": "api_key" })), s(json!({ "tool": "rust" })), s(json!({ "tool": "dotnet", "min": "8" }))]);
        let summary: Vec<(Status, Option<usize>, &str)> = proposal.items.iter().map(|p| (p.status, p.at, p.name.as_str())).collect();
        assert_eq!(summary, vec![(Status::Changed, Some(0), "Node.js"), (Status::Unchanged, Some(1), "API_KEY"), (Status::Unchanged, Some(2), "cargo"), (Status::New, None, ".NET SDK")]);
        assert_eq!(proposal.items[0].changes, vec!["oldest version from 20 to 22", "needed by build.ps1"]);
        assert_eq!(proposal.items[0].requirement, r(json!({ "tool": "node", "min": "22", "scripts": ["build.ps1"] })));
        assert_eq!((proposal.items[3].kind.as_str(), proposal.items[3].version.as_str()), ("tool", "8 or later"));
        assert_eq!(proposal.not_found, vec![NotFound { at: 3, kind: String::from("port"), name: String::from("Port 8080 free") }]);
        // A version left out isn't a change: what's listed is kept
        assert!(merge(&current[0], &r(json!({ "tool": "node" }))).1.is_empty());
        // Applied: the changed one in its place, the new one after, the one not found kept unless chosen
        let all = vec![true; proposal.items.len()];
        let kept = applied(&current, &proposal, &all, &[false]);
        assert_eq!(kept, vec![r(json!({ "tool": "node", "min": "22", "scripts": ["build.ps1"] })), current[1].clone(), current[2].clone(), current[3].clone(), r(json!({ "tool": "dotnet", "min": "8" }))]);
        let some = applied(&current, &proposal, &[false, false, false, true], &[true]);
        assert_eq!(some, vec![current[0].clone(), current[1].clone(), current[2].clone(), r(json!({ "tool": "dotnet", "min": "8" }))]);
        // Changed in the meantime (2026-12-08: Apply wrote over it with what AI saw): kept as it is now, and a removal
        // chosen still goes, by what it was
        let mut now = current.clone();
        now[0] = r(json!({ "tool": "node", "min": "24" }));
        now.insert(0, r(json!({ "command": "just" })));
        let later = applied(&now, &proposal, &all, &[true]);
        assert_eq!(later[1], r(json!({ "tool": "node", "min": "24" })), "edited since: left as it is");
        assert_eq!(later[0], r(json!({ "command": "just" })), "added since: kept");
        assert!(!later.contains(&current[3]), "the removal chosen still goes");
        assert!(later.contains(&r(json!({ "tool": "dotnet", "min": "8" }))));
    }

    /// The command: refused untrusted or with Setup off; otherwise the project's files (masked) go to the model chosen
    /// for Setup, and its answer comes back compared with setup.json, which isn't changed.
    #[tokio::test]
    async fn the_project_is_sent_to_ai_and_its_answer_proposed_without_saving() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let root = dir.path().join("shop");
        project(&root);
        let path = root.to_string_lossy().replace('\\', "/");
        {
            let mut open = app.state::<crate::datatypes::CurrentProject>().lock().unwrap();
            open.id = String::from("p1");
            open.path = path.clone();
            open.data.insert(String::from("DB_PASSWORD"), json!("hunter2-very-secret"));
            open.variables = vec![String::from("DB_PASSWORD|secret|")];
        }
        assert_eq!(setup_suggest(app.clone()).await.unwrap_err(), UNTRUSTED);
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([path]));
        assert_eq!(setup_suggest(app.clone()).await.unwrap_err(), SETUP_OFF);
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.insert(String::from("app-ai-integrations"), json!({ "setup": true }));
        let sent = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let seen = sent.clone();
        crate::os::play(&app).pwsh(move |mut call| {
            *seen.lock().unwrap() = call.read_input();
            call.print(r#"```json
[{ "tool": "node", "min": ">=22", "reason": "package.json's engines say >=22", "source": "package.json", "scripts": ["scripts/Build.ps1"] },
 { "tool": "dotnet", "min": "8", "reason": "net8.0", "source": "api/Api.csproj" },
 { "port": 5432, "reason": "the database's port", "source": "docker-compose.yml" }]
```"#);
            0
        });
        let update = super::super::ai::SettingsUpdate {
            providers: vec![super::super::ai::ProviderUpdate { name: "Played".into(), kind: super::super::ai::ProviderKind::Command, command: "llm".into(), models: Some(vec![super::super::ai::AiModel { id: "opus".into(), name: String::new() }]), ..Default::default() }],
        };
        super::super::ai::ai_save_settings(app.clone(), update).await.unwrap();
        let proposal = setup_suggest(app.clone()).await.unwrap();
        let prompt = sent.lock().unwrap().clone();
        assert!(prompt.contains("for Task Proxy's Setup page") && prompt.contains("### File: package.json") && prompt.contains("- scripts/Build.ps1: dotnet, git, pnpm"), "{prompt}");
        assert!(!prompt.contains("hunter2"), "the secret's value is masked");
        let summary: Vec<(Status, &str)> = proposal.items.iter().map(|p| (p.status, p.name.as_str())).collect();
        assert_eq!(summary, vec![(Status::Changed, "Node.js"), (Status::New, ".NET SDK"), (Status::New, "Port 5432 free")]);
        assert_eq!(proposal.items[0].changes, vec!["oldest version from 20 to 22", "needed by scripts/Build.ps1"]);
        assert_eq!(std::fs::read_to_string(root.join(setup_checks::SETUP_FILE)).unwrap(), r#"{ "requirements": [{ "tool": "node", "min": "20" }] }"#, "nothing saved");
    }
}
