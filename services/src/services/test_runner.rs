//! The Tests tool: a project's tests, found from its test frameworks (Cargo, .NET, Vitest, Playwright, Pester and
//! pytest; .NET under VSTest or Microsoft.Testing.Platform), each listed with the framework's own list command, and run in the `Tests` terminal (`runs.rs`) as a whole,
//! a group (a file, a target, a module or block), one test, the tests related to what changed since the last commit,
//! or last run's failures. Each run's results are read from the framework's own report (or Cargo's output) and kept
//! per project on this computer, encrypted, with each test's history across runs: a test that passed and failed with
//! the project's files the same (same commit, same changes) is flaky. With Run on Save on (`_testsOnSave` in the
//! project's data), the tests related to a file saved run again.
//!
//! A whole framework's run can collect code coverage too (`coverage.rs`), each framework with its own tool, kept per
//! project on this computer beside the runs: the Coverage tab's summaries and files, and Files' lines coloured by it.
//!
//! Listing builds and runs project code (Cargo builds, Pester's discovery, npm packages), so both listing and running
//! need a trusted project. Every program goes through `os.rs`'s `Os` as a PowerShell command, so the tests play them.

mod cargo;
pub mod coverage;
mod dotnet;
/// The .NET project data key of the solutions chosen on the Tests page.
pub use dotnet::SOLUTIONS_KEY;
mod js;
mod pester;
mod pytest;
pub mod repos;
pub mod xml;

use crate::os::Os;
use crate::prelude::*;
use crate::services::runs::{self, RunRequest, Runs};
use regex::Regex;
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

/// The terminal runs show in.
pub const TERMINAL: &str = "Tests";
/// How many parts of a run may run at once (app data, for this computer): `DEFAULT_AT_ONCE` until set, 1 to
/// `MOST_AT_ONCE`.
pub const AT_ONCE_KEY: &str = "app-tests-at-once";
pub const DEFAULT_AT_ONCE: usize = 4;
pub const MOST_AT_ONCE: usize = 8;
/// The event saying the tests, their results or what's going changed.
pub const CHANGED: &str = "tests-changed";
/// The project's data key turning Run on Save on.
pub const ON_SAVE_KEY: &str = "_testsOnSave";
/// How long a list command may take (a first build included).
const LIST_LIMIT: Duration = Duration::from_secs(30 * 60);
/// How many runs of each test are kept.
const MOST_RUNS: usize = 12;
/// The most of a failure's message kept.
const MOST_MESSAGE: usize = 4000;
/// How often Run on Save looks for files saved.
const EVERY: Duration = Duration::from_secs(1);
/// Folders whose files never start a run on save: builds, packages, results, git's.
const NOT_WATCHED: &[&str] = &[".git", "target", "node_modules", "bin", "obj", ".taskproxy", "__pycache__", ".venv", "venv", "test-results", "playwright-report", "coverage", "dist"];

static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)").unwrap());

// ---- What a test is, and what a run said of it ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Framework {
    Cargo,
    Dotnet,
    Vitest,
    Playwright,
    Pester,
    Pytest,
}

impl Framework {
    pub const ALL: [Framework; 6] = [Framework::Cargo, Framework::Dotnet, Framework::Vitest, Framework::Playwright, Framework::Pester, Framework::Pytest];

    /// Its name as people know it.
    pub fn label(self) -> &'static str {
        match self {
            Framework::Cargo => "Cargo",
            Framework::Dotnet => ".NET",
            Framework::Vitest => "Vitest",
            Framework::Playwright => "Playwright",
            Framework::Pester => "Pester",
            Framework::Pytest => "pytest",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Framework::Cargo => "cargo",
            Framework::Dotnet => "dotnet",
            Framework::Vitest => "vitest",
            Framework::Playwright => "playwright",
            Framework::Pester => "pester",
            Framework::Pytest => "pytest",
        }
    }

    /// Whether the project at `root` uses it.
    pub fn found_in(self, root: &Path) -> bool {
        match self {
            Framework::Cargo => cargo::found(root),
            Framework::Dotnet => dotnet::found(root),
            Framework::Vitest => js::vitest_found(root),
            Framework::Playwright => js::playwright_found(root),
            Framework::Pester => pester::found(root),
            Framework::Pytest => pytest::found(root),
        }
    }
}

/// A test as its framework listed it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestCase {
    /// Its framework, unit and full name: the same each time it's listed or run.
    pub id: String,
    pub framework: Framework,
    /// What it's built or found in, as its framework's results name it: a file, or a Cargo binary (`crate src/lib.rs`),
    /// or a .NET assembly.
    pub unit: String,
    /// What it's shown under: its file, or a Cargo package and target, or a .NET assembly.
    pub group: String,
    /// The modules, blocks or classes it's in, outermost first.
    pub suite: Vec<String>,
    pub name: String,
    /// The file it's in, from the project's root, and its line (from 1), where known.
    pub file: Option<String>,
    pub line: Option<u32>,
    /// What its framework runs it by: a Rust path, a full name, a node id, `file:line`.
    pub run: String,
    /// What its framework is pointed at to run it: Cargo's package and target flags, .NET's solution or project.
    pub target: Vec<String>,
    /// The repository it's in, by its folder from the project's root, when the project holds several (`repos`): it's
    /// found and run from there, and named from the project's root.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repo: String,
}

impl TestCase {
    #[allow(clippy::too_many_arguments)]
    pub fn new(framework: Framework, unit: &str, group: &str, suite: Vec<String>, name: &str, file: Option<String>, line: Option<u32>, run: &str, target: Vec<String>) -> TestCase {
        TestCase { id: TestCase::id_of(framework, unit, &suite, name), framework, unit: unit.to_string(), group: group.to_string(), suite, name: name.to_string(), file, line, run: run.to_string(), target, repo: String::new() }
    }

    pub fn id_of(framework: Framework, unit: &str, suite: &[String], name: &str) -> String {
        let full: Vec<&str> = suite.iter().map(String::as_str).chain(std::iter::once(name)).collect();
        format!("{}|{unit}|{}", framework.key(), full.join(" > "))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Passed,
    Failed,
    Skipped,
}

/// What a run said of one test.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub id: String,
    pub verdict: Verdict,
    pub ms: Option<u64>,
    /// A failure's message (and its trace), cut to `MOST_MESSAGE`.
    pub message: Option<String>,
    /// Where it failed, from the project's root.
    pub file: Option<String>,
    pub line: Option<u32>,
}

/// Part of one framework's tests to run.
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    /// Every test of one unit: its tests.
    Unit(Vec<TestCase>),
    /// The tests of one unit under a path of its modules or blocks: those tests, and the path.
    Prefix(Vec<TestCase>, Vec<String>),
    Test(TestCase),
}

impl Filter {
    /// A test it runs, for what they share (their unit and target).
    pub fn first(&self) -> &TestCase {
        match self {
            Filter::Unit(tests) | Filter::Prefix(tests, _) => &tests[0],
            Filter::Test(t) => t,
        }
    }

    pub fn tests(&self) -> Vec<&TestCase> {
        match self {
            Filter::Unit(tests) | Filter::Prefix(tests, _) => tests.iter().collect(),
            Filter::Test(t) => vec![t],
        }
    }
}

/// Runs list commands in a project's root, as `script_shell::command` does.
pub struct Lister<'a> {
    pub os: &'a dyn Os,
    pub root: &'a Path,
    /// The project's variables passed to its programs (`project_env`).
    pub env: &'a [(String, String)],
    /// The .NET solutions chosen to list, by name at `root` (none: the one holding the most test projects).
    pub solutions: &'a [String],
}

impl Lister<'_> {
    /// What `script` printed, or why it failed (the end of what it printed).
    pub fn command(&self, script: &str) -> Result<String, String> {
        let spec = super::script_shell::command(self.os, script)?.cwd(self.root).project_vars(self.env);
        let ran = self.os.run(&spec, Some(LIST_LIMIT)).map_err(|err| format!("The command couldn't start: {err}"))?;
        let out = String::from_utf8_lossy(&ran.stdout).to_string();
        if ran.success() {
            return Ok(out);
        }
        if ran.exit.is_none() {
            return Err(String::from("listing took too long, so it was stopped."));
        }
        let said = strip_ansi(&format!("{out}\n{}", String::from_utf8_lossy(&ran.stderr)));
        let lines: Vec<&str> = said.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).collect();
        Err(lines[lines.len().saturating_sub(12)..].join("\n"))
    }
}

// ---- Shared helpers for the frameworks ----

pub(crate) fn q(text: &str) -> String {
    crate::common::powershell_quoted(text)
}

/// `text` without terminal colours and titles.
pub(crate) fn strip_ansi(text: &str) -> String {
    ANSI.replace_all(text, "").into_owned()
}

/// `path` from the project at `root`, with forward slashes (as it is when it's outside it, or already relative).
pub(crate) fn relative_to(root: &Path, path: &str) -> String {
    let path = path.trim().trim_start_matches("file://").replace('\\', "/");
    let base = root.to_string_lossy().replace('\\', "/");
    let base = base.trim_end_matches('/');
    let relative = if crate::common::PATHS_IGNORE_CASE {
        path.to_lowercase().starts_with(&format!("{}/", base.to_lowercase())).then(|| path.get(base.len() + 1..).map(String::from)).flatten()
    } else {
        path.strip_prefix(&format!("{base}/")).map(String::from)
    };
    relative.unwrap_or_else(|| path.trim_start_matches("./").to_string())
}

/// `text` cut to `MOST_MESSAGE` characters.
pub(crate) fn cut(text: &str) -> String {
    match text.char_indices().nth(MOST_MESSAGE) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

/// The text of each file in `dir` named `prefix…suffix`, in name order.
pub(crate) fn files_in(dir: &Path, prefix: &str, suffix: &str) -> Vec<String> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().map(|n| n.to_string_lossy().to_string()).is_some_and(|n| n.starts_with(prefix) && n.ends_with(suffix)))
        .collect();
    names.sort();
    names.iter().filter_map(|p| std::fs::read_to_string(p).ok()).collect()
}

// ---- Choosing what runs ----

/// The filters running `chosen` (ids) of `all` (one framework's tests), as few as cover them: None when they're every
/// one; a unit wholly chosen as itself; else the shortest path of modules or blocks wholly chosen, else each test.
pub fn cover(all: &[TestCase], chosen: &HashSet<String>) -> Option<Vec<Filter>> {
    if all.iter().all(|t| chosen.contains(&t.id)) {
        return None;
    }
    let mut units: Vec<&str> = Vec::new();
    for t in all {
        if !units.contains(&t.unit.as_str()) {
            units.push(&t.unit);
        }
    }
    let mut filters = Vec::new();
    for unit in units {
        let tests: Vec<&TestCase> = all.iter().filter(|t| t.unit == unit).collect();
        let picked: Vec<&TestCase> = tests.iter().copied().filter(|t| chosen.contains(&t.id)).collect();
        if picked.is_empty() {
            continue;
        }
        if picked.len() == tests.len() {
            filters.push(Filter::Unit(tests.into_iter().cloned().collect()));
            continue;
        }
        let mut done: HashSet<&str> = HashSet::new();
        for t in picked {
            if done.contains(t.id.as_str()) {
                continue;
            }
            let mut placed = false;
            for k in 1..=t.suite.len() {
                let prefix = &t.suite[..k];
                let under: Vec<&TestCase> = tests.iter().copied().filter(|u| u.suite.starts_with(prefix)).collect();
                if under.iter().all(|u| chosen.contains(&u.id)) {
                    if under.len() > 1 {
                        done.extend(under.iter().map(|u| u.id.as_str()));
                        filters.push(Filter::Prefix(under.into_iter().cloned().collect(), prefix.to_vec()));
                        placed = true;
                    }
                    break;
                }
            }
            if !placed {
                done.insert(&t.id);
                filters.push(Filter::Test(t.clone()));
            }
        }
    }
    Some(filters)
}

/// The PowerShell lines running `filters` of `framework`'s tests (None: all of them) in the project at `root`,
/// writing their reports in `dir`, collecting coverage too, made as it says, when `coverage` (a whole run's only).
/// `listed`: the .NET listing's targets (each test's first), what a whole .NET run runs.
fn lines_for(root: &Path, framework: Framework, filters: Option<&[Filter]>, dir: &Path, coverage: Option<coverage::Settings>, listed: &[String]) -> Vec<String> {
    let lines = lines_without_coverage(root, framework, filters, dir, listed);
    match coverage {
        Some(settings) if filters.is_none() => coverage::with_coverage(root, framework, lines, dir, settings, listed),
        _ => lines,
    }
}

fn lines_without_coverage(root: &Path, framework: Framework, filters: Option<&[Filter]>, dir: &Path, listed: &[String]) -> Vec<String> {
    match framework {
        Framework::Cargo => cargo::script(root, filters),
        Framework::Dotnet => dotnet::script(root, filters, dir, false, listed),
        Framework::Vitest => js::vitest_script(filters, dir),
        Framework::Playwright => js::playwright_script(filters, dir),
        Framework::Pester => pester::script(root, filters, dir),
        Framework::Pytest => pytest::script(root, filters, dir),
    }
}

/// Part of a run: one framework's tests (Cargo's, of one Cargo project, which builds apart from the others), run in
/// a terminal of its own at the same time as the other parts.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// What it's called: the framework's name (`Cargo`), with a Cargo project's folder (`Cargo (e2e)`).
    pub name: String,
    pub framework: Framework,
    /// Its PowerShell lines.
    pub lines: Vec<String>,
    /// The folder its reports are written in, and read from: the run's, or for a part of Pester's (which reads every
    /// report in its folder) one of its own.
    pub dir: PathBuf,
    /// The folder it runs in: the project's root, or its repository's (`repos`).
    pub root: PathBuf,
    /// Its repository, by its folder from the project's root (`""` the root's own).
    pub repo: String,
}

impl Part {
    /// The terminal it runs in: `Tests: Cargo`.
    pub fn terminal(&self) -> String {
        format!("{TERMINAL}: {}", self.name)
    }

    /// Its script: the run's label and its own name, then its lines, failing when any of its commands fails.
    pub fn script(&self, label: &str) -> String {
        let mut script = vec![String::from("$failed = 0"), format!("Write-Host {}", q(label)), format!("Write-Host {}", q(&format!("== {} ==", self.name)))];
        // (A repository's, from its own folder, as its tools expect)
        if !self.repo.is_empty() {
            script.push(format!("Set-Location -LiteralPath {}", q(&self.root.to_string_lossy())));
        }
        for line in &self.lines {
            let ends = line.starts_with("& ") || line.starts_with("$global:LASTEXITCODE");
            script.push(line.clone());
            if ends {
                script.push(String::from("if ($LASTEXITCODE -ne 0) { $failed = 1 }"));
            }
        }
        script.push(String::from("exit $failed"));
        script.join("\n")
    }
}

/// The parts of a run of `plans` in the project at `root` (reports written in `dir`, collecting coverage as `coverage`
/// says): one for each framework, and Cargo's one for each Cargo project, each of which builds in a target folder of
/// its own. .NET's test projects stay one part, since they can share the projects they test and build them into the
/// same folders; Vitest and Playwright run their own workers already. Pester's tests (one at a time within a run of
/// Pester) are shared out by file, each file's in line order, into parts of about the same number of tests, as many as
/// `at_once` runs together, each in a PowerShell of its own running its tests by their lines (a file not in `tests`,
/// the project's listed tests, runs whole as a part of its own); one part when collecting coverage, whose report is
/// one for all of them.
pub fn parts_for(root: &Path, plans: &[(Framework, Option<Vec<Filter>>)], tests: &[TestCase], at_once: usize, dir: &Path, coverage: Option<coverage::Settings>) -> Vec<Part> {
    let mut parts = Vec::new();
    for (framework, filters) in plans {
        if *framework == Framework::Pester && coverage.is_none() {
            // (Each part writes its results in a folder of its own, so it reads only its own)
            let at = |parts: &Vec<Part>| dir.join(format!("pester-part-{}", parts.len()));
            let Some(filters) = filters else {
                // A whole run: as many parts as run at once (or as there are tests listed, when fewer), each finding the
                // tests itself as it starts and running its share, so files changed since the list are run as they are
                let places: std::collections::HashSet<(&str, Option<u32>)> = tests.iter().filter(|t| t.framework == Framework::Pester).map(|t| (t.unit.as_str(), t.line)).collect();
                let count = at_once.max(1).min(places.len().max(1));
                for n in 0..count {
                    let dir = at(&parts);
                    let name = if count == 1 { framework.label().to_string() } else { format!("{} ({} of {count})", framework.label(), n + 1) };
                    parts.push(Part { name, framework: *framework, root: root.to_path_buf(), repo: String::new(), lines: pester::part_script(root, n, count, &dir), dir });
                }
                continue;
            };
            // Chosen tests, by their listed lines: by file in the order found, each file's by line, shared out into
            // parts of about the same number, as many as run at once
            let mut files: Vec<(String, Vec<&TestCase>)> = Vec::new();
            for test in filters.iter().flat_map(Filter::tests) {
                match files.iter_mut().find(|(f, _)| *f == test.unit) {
                    Some((_, mine)) => mine.push(test),
                    None => files.push((test.unit.clone(), vec![test])),
                }
            }
            let total: usize = files.iter().map(|(_, t)| t.len()).sum();
            let each = total.div_ceil(at_once.max(1)).max(1);
            for (file, mut mine) in files {
                mine.sort_by_key(|t| t.line.unwrap_or(0));
                // (A -ForEach test's cases share a line, which runs them all: they stay in one part)
                let mut chunks: Vec<Vec<Filter>> = Vec::new();
                for (n, test) in mine.iter().enumerate() {
                    let same_line = n > 0 && mine[n - 1].line == test.line;
                    match chunks.last_mut() {
                        Some(chunk) if chunk.len() < each || same_line => chunk.push(Filter::Test((*test).clone())),
                        _ => chunks.push(vec![Filter::Test((*test).clone())]),
                    }
                }
                let count = chunks.len();
                for (n, chunk) in chunks.into_iter().enumerate() {
                    let name = if count == 1 { format!("{} ({file})", framework.label()) } else { format!("{} ({file}, {} of {count})", framework.label(), n + 1) };
                    let dir = at(&parts);
                    parts.push(Part { name, framework: *framework, root: root.to_path_buf(), repo: String::new(), lines: pester::script(root, Some(&chunk), &dir), dir });
                }
            }
            continue;
        }
        let mut listed: Vec<String> = Vec::new();
        // (What each test was listed through: its solution, after the project it's run through)
        for target in tests.iter().filter(|t| t.framework == Framework::Dotnet).filter_map(|t| t.target.last()) {
            if !listed.contains(target) {
                listed.push(target.clone());
            }
        }
        let lines = lines_for(root, *framework, filters.as_deref(), dir, coverage, &listed);
        if *framework != Framework::Cargo {
            parts.push(Part { name: framework.label().to_string(), framework: *framework, root: root.to_path_buf(), repo: String::new(), lines, dir: dir.to_path_buf() });
            continue;
        }
        // (Each project's commands follow the line naming it, which stays with them: its output names the project)
        let mut projects: Vec<(String, Vec<String>)> = Vec::new();
        for line in lines {
            match cargo::project_named(&line) {
                Some(project) => projects.push((project, vec![line])),
                None => match projects.last_mut() {
                    Some((_, mine)) => mine.push(line),
                    None => projects.push((String::from("."), vec![line])),
                },
            }
        }
        for (project, lines) in projects {
            let name = if project == "." { framework.label().to_string() } else { format!("{} ({project})", framework.label()) };
            parts.push(Part { name, framework: *framework, root: root.to_path_buf(), repo: String::new(), lines, dir: dir.to_path_buf() });
        }
    }
    parts
}

/// How many parts of a run may run at once, as Settings has it (`AT_ONCE_KEY`), else `DEFAULT_AT_ONCE`.
pub fn at_once(app: &AppCtx) -> usize {
    crate::shell_view::app_value(app, AT_ONCE_KEY).as_u64().map(|n| (n as usize).clamp(1, MOST_AT_ONCE)).unwrap_or(DEFAULT_AT_ONCE)
}

/// Stops every part of the open project's run: those running (Ctrl+C, then forced), and those waiting their turn,
/// which then don't start.
pub fn tests_stop(app: &AppCtx) -> Result<(), String> {
    let root = open_root(app)?;
    let target = runs::run_target(app.state(), app.state(), None)?;
    let key = path_key(&root.to_string_lossy());
    let going: Vec<(String, u64)> = {
        let mut live = live(app)?;
        if !live.running.contains_key(&key) {
            return Err(String::from("No tests are running."));
        }
        live.stopping.insert(key.clone());
        live.part_runs.get(&key).cloned().unwrap_or_default()
    };
    // (Its own runs only, not one started since in a terminal whose part has ended)
    for (terminal, run) in going {
        runs::stop_this_run(app, &target.project_id, &terminal, run)?;
    }
    Ok(())
}

/// What a run of `framework` said of `tests`, from its reports in `dir` and the run's `output`.
fn outcomes_of(root: &Path, framework: Framework, tests: &[TestCase], dir: &Path, output: &str) -> Vec<Outcome> {
    match framework {
        Framework::Cargo => cargo::outcomes(root, tests, output),
        Framework::Dotnet => dotnet::outcomes(root, tests, dir, output),
        Framework::Vitest => js::vitest_outcomes(root, tests, dir),
        Framework::Playwright => js::playwright_outcomes(root, dir),
        Framework::Pester => pester::outcomes(root, dir),
        Framework::Pytest => pytest::outcomes(root, tests, dir),
    }
}

/// What a file's name is about, for the tests of it: `Cart` of `Cart.cs` and `CartTests`, `math` of `math.ts` and
/// `math.test.ts`, `build` of `build.py` and `test_build.py`, lower case.
fn subject(name: &str) -> String {
    let name = name.rsplit('/').next().unwrap_or(name).to_lowercase();
    let name = name.strip_prefix("test_").unwrap_or(&name);
    let stem = name.split('.').next().unwrap_or(name);
    let stem = stem.strip_suffix("_test").unwrap_or(stem);
    let stem = stem.strip_suffix("tests").or_else(|| stem.strip_suffix("test")).filter(|s| !s.is_empty()).unwrap_or(stem);
    stem.to_string()
}

/// Whether `test` is about the file at `path` (from the project's root): it's in it, or named for it.
pub fn related(path: &str, test: &TestCase) -> bool {
    if test.file.as_deref() == Some(path) || test.unit == path {
        return true;
    }
    let wanted = subject(path);
    if wanted.is_empty() {
        return false;
    }
    match (&test.file, test.framework) {
        (_, Framework::Dotnet) => test.suite.last().is_some_and(|class| subject(class.rsplit('.').next().unwrap_or(class)) == wanted),
        // (A Rust test is in the file it tests)
        (_, Framework::Cargo) => false,
        (Some(file), _) => subject(file) == wanted,
        (None, _) => false,
    }
}

// ---- What's kept ----

/// One run of a test, as kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ran {
    /// When the run ended, in milliseconds since the Unix epoch.
    pub at: u64,
    pub verdict: Verdict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
    /// The project's files then (`tree_state`): empty when it isn't a git repository.
    #[serde(default)]
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

/// A run's counts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastRun {
    pub at: u64,
    pub label: String,
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    /// Why it couldn't run or be read, when it couldn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Each part of it, as it ended.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<PartState>,
}

/// How a part of a run goes: `waiting` its turn, `running`, then `passed`, `failed` (a test failed), `error` (it
/// ended badly with no result read: a build failed, a tool is missing) or `stopped`; with its counts once it ends.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartState {
    pub name: String,
    pub terminal: String,
    pub state: String,
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A project's tests as last listed, why a framework couldn't be listed, and each test's runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    pub tests: Vec<TestCase>,
    #[serde(default)]
    pub listed_at: Option<u64>,
    #[serde(default)]
    pub errors: BTreeMap<Framework, String>,
    #[serde(default)]
    pub history: BTreeMap<String, Vec<Ran>>,
    #[serde(default)]
    pub last_run: Option<LastRun>,
}

/// Whether `runs` passed and failed with the project's files the same.
pub fn flaky(runs: &[Ran]) -> bool {
    let mut seen: HashMap<&str, (bool, bool)> = HashMap::new();
    for ran in runs.iter().filter(|r| !r.state.is_empty()) {
        let e = seen.entry(&ran.state).or_default();
        match ran.verdict {
            Verdict::Passed => e.0 = true,
            Verdict::Failed => e.1 = true,
            Verdict::Skipped => {}
        }
    }
    seen.values().any(|(passed, failed)| *passed && *failed)
}

impl Kept {
    /// Adds a run's `outcomes`, at `at` with the files as `state`, keeping each test's newest `MOST_RUNS` runs: its counts.
    pub fn record(&mut self, outcomes: Vec<Outcome>, at: u64, state: &str, label: &str) -> LastRun {
        let mut last = LastRun { at, label: label.to_string(), ..LastRun::default() };
        for o in outcomes {
            match o.verdict {
                Verdict::Passed => last.passed += 1,
                Verdict::Failed => last.failed += 1,
                Verdict::Skipped => last.skipped += 1,
            }
            let runs = self.history.entry(o.id).or_default();
            runs.push(Ran { at, verdict: o.verdict, ms: o.ms, state: state.to_string(), message: o.message, file: o.file, line: o.line });
            if runs.len() > MOST_RUNS {
                runs.drain(..runs.len() - MOST_RUNS);
            }
        }
        self.last_run = Some(last.clone());
        last
    }

    /// The ids of the tests whose last run failed.
    pub fn failed(&self) -> HashSet<String> {
        self.tests.iter().filter(|t| self.history.get(&t.id).and_then(|h| h.last()).is_some_and(|r| r.verdict == Verdict::Failed)).map(|t| t.id.clone()).collect()
    }
}

fn kept_path(app: &AppCtx, root: &Path) -> Result<PathBuf, String> {
    Ok(app_data_dir(app)?.join("test-history").join(format!("{}.enc", get_hash_code(&path_key(&root.to_string_lossy())))))
}

fn read_kept(app: &AppCtx, root: &Path) -> Kept {
    kept_path(app, root).ok().and_then(|p| read_encrypted_now(&p).ok().flatten()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_kept(app: &AppCtx, root: &Path, kept: &Kept) -> Result<(), String> {
    let path = kept_path(app, root)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    write_encrypted_now(&path, &serde_json::to_vec(kept).map_err(|e| e.to_string())?)
}

fn coverage_path(app: &AppCtx, root: &Path) -> Result<PathBuf, String> {
    Ok(app_data_dir(app)?.join("test-coverage").join(format!("{}.enc", get_hash_code(&path_key(&root.to_string_lossy())))))
}

/// The project's coverage as kept on this computer: in memory once read, else from its file in the data folder.
fn coverage_of(app: &AppCtx, root: &Path) -> Result<coverage::CoverageKept, String> {
    let key = path_key(&root.to_string_lossy());
    if let Some(kept) = live(app)?.coverage.get(&key) {
        return Ok(kept.clone());
    }
    let kept: coverage::CoverageKept = coverage_path(app, root).ok().and_then(|p| read_encrypted_now(&p).ok().flatten()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    live(app)?.coverage.entry(key).or_insert(kept.clone());
    Ok(kept)
}

/// Changes the project's kept coverage with `change`, then saves it.
fn change_coverage(app: &AppCtx, root: &Path, change: impl FnOnce(&mut coverage::CoverageKept)) -> Result<(), String> {
    coverage_of(app, root)?;
    let key = path_key(&root.to_string_lossy());
    let kept = {
        let mut live = live(app)?;
        let kept = live.coverage.entry(key).or_default();
        change(kept);
        kept.clone()
    };
    let path = coverage_path(app, root)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    write_encrypted_now(&path, &serde_json::to_vec(&kept).map_err(|e| e.to_string())?)
}

// ---- State ----

#[derive(Default)]
struct Live {
    /// Each project's kept tests, by its path key, once read.
    kept: HashMap<String, Kept>,
    /// Each project's kept coverage, by its path key, once read.
    coverage: HashMap<String, coverage::CoverageKept>,
    /// The projects being listed now.
    listing: HashSet<String>,
    /// What runs now in each project, by its path key.
    running: HashMap<String, String>,
    /// The parts of what runs now in each project, as they go.
    parts: HashMap<String, Vec<PartState>>,
    /// The terminal and run of each part running now, by its project's path key.
    part_runs: HashMap<String, Vec<(String, u64)>>,
    /// The projects whose run was asked to stop: its parts waiting don't start.
    stopping: HashSet<String>,
    /// Run on Save: the folder watched (its path key), and the files saved there not yet run for.
    watching: Option<(String, Box<dyn crate::os::FileWatch>)>,
    saved: Vec<String>,
    /// The folder that couldn't be watched, and when that was tried: tried again only after a while.
    unwatched: Option<(String, std::time::Instant)>,
}

/// How long until a folder that couldn't be watched is tried again.
const WATCH_AGAIN: std::time::Duration = std::time::Duration::from_secs(300);

/// The Tests tool's state: what's kept, and what's going.
#[derive(Default)]
pub struct TestsState(Mutex<Live>);

fn live(app: &AppCtx) -> Result<std::sync::MutexGuard<'_, Live>, String> {
    app.state::<TestsState>().0.lock().map_err(|_| String::from("The tests' state can't be read."))
}

/// The open project's kept tests (read from disk the first time).
fn kept_of(app: &AppCtx, root: &Path) -> Result<Kept, String> {
    let key = path_key(&root.to_string_lossy());
    if let Some(kept) = live(app)?.kept.get(&key) {
        return Ok(kept.clone());
    }
    let kept = read_kept(app, root);
    live(app)?.kept.entry(key).or_insert(kept.clone());
    Ok(kept)
}

/// Changes the open project's kept tests with `change`, then saves them.
fn change_kept<R>(app: &AppCtx, root: &Path, change: impl FnOnce(&mut Kept) -> R) -> Result<R, String> {
    kept_of(app, root)?;
    let key = path_key(&root.to_string_lossy());
    let (answer, kept) = {
        let mut live = live(app)?;
        let kept = live.kept.entry(key).or_default();
        (change(kept), kept.clone())
    };
    write_kept(app, root, &kept)?;
    Ok(answer)
}

fn open_root(app: &AppCtx) -> Result<PathBuf, String> {
    crate::shell_view::open_project_path(app).map(PathBuf::from).ok_or_else(|| String::from("Open a project to see its tests."))
}

/// The repositories the open project at `root`'s tests are found and run in (`repos::scope`): those chosen on the
/// Tests page, or its root when it has none to choose by.
fn scope_of(app: &AppCtx, root: &Path) -> Vec<String> {
    repos::chosen(app, root)
}

/// `kept` with only the tests of the repositories in `scope`.
fn in_scope(mut kept: Kept, scope: &[String]) -> Kept {
    kept.tests.retain(|t| scope.contains(&t.repo));
    kept
}

/// The frameworks found in the repositories in `scope` of the project at `root`.
fn frameworks_in(root: &Path, scope: &[String]) -> Vec<Framework> {
    Framework::ALL.into_iter().filter(|f| scope.iter().any(|r| f.found_in(&repos::folder(root, r)))).collect()
}

/// The files changed since the last commit in each repository in `scope` of the project at `root`, from its root.
fn changed_in(root: &Path, scope: &[String]) -> Vec<String> {
    scope.iter().flat_map(|r| changed_files(&repos::folder(root, r)).into_iter().map(move |f| repos::path(r, &f))).collect()
}

/// The state of the files of the repositories in `scope` of the project at `root` (`tree_state`, each's in turn).
fn state_in(root: &Path, scope: &[String]) -> String {
    scope.iter().map(|r| tree_state(&repos::folder(root, r))).collect::<Vec<_>>().join(",")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn changed(app: &AppCtx, root: &Path) {
    crate::events::send(app, CHANGED, json!({ "project": root.to_string_lossy().replace('\\', "/") }));
}

/// The project's files now, for telling a flaky test: HEAD and a hash of every change since it (untracked files
/// included). Empty when it isn't a git repository.
pub fn tree_state(root: &Path) -> String {
    let Ok(repo) = crate::common::open_repo(root) else { return String::new() };
    let head = repo.head().ok().and_then(|h| h.target()).map(|o| o.to_string()).unwrap_or_default();
    let tree = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
    let mut options = git2::DiffOptions::new();
    options.include_untracked(true).recurse_untracked_dirs(true).show_untracked_content(true);
    let mut hasher = Sha256::new();
    hasher.update(head.as_bytes());
    if let Ok(diff) = repo.diff_tree_to_workdir_with_index(tree.as_ref(), Some(&mut options)) {
        let _ = diff.print(git2::DiffFormat::Patch, |_, _, line| {
            hasher.update([line.origin() as u8]);
            hasher.update(line.content());
            true
        });
    }
    hex::encode(&hasher.finalize()[..8])
}

/// The files changed since the last commit in the project at `root` (staged, not staged, and new), from its root.
pub fn changed_files(root: &Path) -> Vec<String> {
    let Ok(repo) = crate::common::open_repo(root) else { return Vec::new() };
    let mut options = git2::StatusOptions::new();
    options.include_untracked(true).recurse_untracked_dirs(true).include_ignored(false);
    let Ok(statuses) = repo.statuses(Some(&mut options)) else { return Vec::new() };
    statuses.iter().filter(|s| !s.status().is_ignored()).filter_map(|s| s.path().ok().map(String::from)).collect()
}

// ---- Commands ----

/// The open project's tests, each with its last run and whether it's flaky, the frameworks found, why any couldn't be
/// listed, what's going and Run on Save.
pub fn tests_list(app: &AppCtx) -> Result<Value, String> {
    let root = open_root(app)?;
    let all_repos = repos::of(&root);
    let scope = scope_of(app, &root);
    let kept = in_scope(kept_of(app, &root)?, &scope);
    let key = path_key(&root.to_string_lossy());
    let (listing, running, parts) = {
        let live = live(app)?;
        (live.listing.contains(&key), live.running.get(&key).cloned(), live.parts.get(&key).cloned().unwrap_or_default())
    };
    let tests: Vec<Value> = kept
        .tests
        .iter()
        .map(|t| {
            let runs = kept.history.get(&t.id).map(Vec::as_slice).unwrap_or_default();
            let mut v = serde_json::to_value(t).unwrap_or_default();
            v["last"] = runs.last().map(|r| json!({ "verdict": r.verdict, "at": r.at, "ms": r.ms })).unwrap_or(Value::Null);
            v["flaky"] = json!(flaky(runs));
            v
        })
        .collect();
    let errors: Vec<Value> = kept.errors.iter().map(|(f, e)| json!({ "framework": f, "label": f.label(), "error": e })).collect();
    let frameworks: Vec<Value> = frameworks_in(&root, &scope).iter().map(|f| json!({ "framework": f, "label": f.label() })).collect();
    // (A project holding several repositories: each, and whether its tests are found and run)
    let repos: Vec<Value> = all_repos.iter().map(|r| json!({ "repo": r, "chosen": scope.contains(r) })).collect();
    let on_save = crate::shell_view::project_value(app, ON_SAVE_KEY).is_some_and(|(_, v)| v == true);
    let all_features = crate::shell_view::project_value(app, coverage::ALL_FEATURES_KEY).is_some_and(|(_, v)| v == true);
    let setup: Vec<Value> = scope
        .iter()
        .flat_map(|r| {
            let folder = repos::folder(&root, r);
            setup_of(&folder).into_iter().map(move |(f, name, why, install)| {
                // (Added from the repository's folder, where its path is from)
                let install = if r.is_empty() { install } else { format!("Set-Location -LiteralPath {}; {install}", q(&folder.to_string_lossy())) };
                json!({ "framework": f, "label": f.label(), "name": repos::path(r, &name), "why": why, "install": install })
            })
        })
        .collect();
    let solutions = solutions_in(app, &root, &scope);
    Ok(json!({ "repos": repos, "solutions": solutions, "tests": tests, "frameworks": frameworks, "errors": errors, "setup": setup, "listing": listing, "running": running, "parts": parts, "atOnce": at_once(app), "listedAt": kept.listed_at, "lastRun": kept.last_run, "onSave": on_save, "allFeatures": all_features }))
}

/// What the project at `root`'s frameworks need added for their results to be read fully: each framework, what needs
/// it, why, and the command adding it (a .NET test project's TRX report under Microsoft.Testing.Platform).
pub fn setup_of(root: &Path) -> Vec<(Framework, String, String, String)> {
    if !Framework::Dotnet.found_in(root) {
        return Vec::new();
    }
    dotnet::setup(root).into_iter().map(|(name, why, install)| (Framework::Dotnet, name, why, install)).collect()
}

/// One test's runs, newest first, and whether it's flaky.
pub fn tests_history(app: &AppCtx, id: &str) -> Result<Value, String> {
    let root = open_root(app)?;
    let kept = kept_of(app, &root)?;
    let runs = kept.history.get(id).cloned().unwrap_or_default();
    let flaky = flaky(&runs);
    Ok(json!({ "runs": runs.into_iter().rev().collect::<Vec<_>>(), "flaky": flaky }))
}

/// The open project's coverage in the repositories chosen, each framework's from the latest run that collected it: summaries of all and each
/// project in the repository, its files with their counts, and why a framework's last coverage run gave none.
pub fn tests_coverage(app: &AppCtx) -> Result<Value, String> {
    let root = open_root(app)?;
    Ok(coverage_of(app, &root)?.view(&scope_of(app, &root)))
}

/// The lines of the open project's file at `path` (from its root) with coverage, as `[line, "c"|"p"|"u"]` (from 1),
/// from runs of its text as it is on disk now, and where a test failing in its latest run failed as `"f"` (in place of
/// its coverage), and that text's hash (`explorer`'s), so the screen showing it colours
/// only the text it read.
pub fn tests_coverage_file(app: &AppCtx, path: &str) -> Result<Value, String> {
    let root = open_root(app)?;
    let path = safe_relative_path(path)?;
    let full = root.join(&path);
    let Ok(bytes) = std::fs::read(&full) else { return Ok(json!({ "lines": [], "hash": Value::Null })) };
    let hash = crate::services::explorer::hash_of(&bytes);
    let rel = path.to_string_lossy().replace('\\', "/");
    let kept = coverage_of(app, &root)?;
    let mut by: BTreeMap<u32, &str> = kept.lines_of(&rel, &hash).into_iter().map(|(n, state)| (n, state.key())).collect();
    // (Where a failing test failed wins over coverage)
    for n in failed_lines(&root, &kept_of(app, &root)?, &rel) {
        by.insert(n, FAILED_KEY);
    }
    let lines: Vec<Value> = by.into_iter().map(|(n, key)| json!([n, key])).collect();
    Ok(json!({ "lines": lines, "hash": hash }))
}

/// The word a line where a failing test failed is sent with, beside coverage's (`LineState::key`).
pub const FAILED_KEY: &str = "f";

/// A place a failure's message names: a file and a line, as Rust (`src/x.rs:12:5`), .NET (`in x.cs:line 12`),
/// Python (`x.py:12:`), JavaScript (`x.ts:12:5`) and PowerShell (`x.ps1: line 12`) write them.
static PLACE_IN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"((?:[A-Za-z]:)?[^\s'"`():,]+\.[A-Za-z0-9]+)(?::line |: line |:)(\d+)"#).unwrap());

/// The places in `message` that are in the project at `root`'s own files (not a package's, or the language's own):
/// each file from the root, and its line.
pub fn places_in(root: &Path, message: &str) -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = Vec::new();
    for c in PLACE_IN.captures_iter(message) {
        let rel = relative_to(root, &c[1]);
        let Ok(line) = c[2].parse::<u32>() else { continue };
        let own = !Path::new(&rel).is_absolute() && !rel.starts_with("../") && !rel.split('/').any(|p| p == "node_modules") && root.join(&rel).is_file();
        if own && line > 0 && !out.contains(&(rel.clone(), line)) {
            out.push((rel, line));
        }
    }
    out
}

/// The lines of the file at `path` (from the project at `root`'s root) where a test failing in its latest run failed:
/// the test's own line, the place its framework said it failed, and every place in its message in that file. A test
/// that passes since has none.
pub fn failed_lines(root: &Path, kept: &Kept, path: &str) -> Vec<u32> {
    let mut lines: Vec<u32> = Vec::new();
    for test in &kept.tests {
        let Some(last) = kept.history.get(&test.id).and_then(|runs| runs.last()) else { continue };
        if last.verdict != Verdict::Failed {
            continue;
        }
        if test.file.as_deref() == Some(path) {
            lines.extend(test.line);
        }
        if last.file.as_deref() == Some(path) {
            lines.extend(last.line);
        }
        lines.extend(last.message.as_deref().map(|m| places_in(root, m)).unwrap_or_default().into_iter().filter(|(f, _)| f == path).map(|(_, l)| l));
    }
    lines.sort();
    lines.dedup();
    lines
}

/// Whether each framework the open project uses can collect coverage here: `ready`, `missing` (what's missing and
/// the command installing it, for Terminals), `partly` (missing in some of its repositories only) or `unavailable`
/// (why). Looking runs commands, so it needs a trusted project.
pub async fn tests_coverage_tools(app: &AppCtx) -> Result<Value, String> {
    let root = open_root(app)?;
    trusted_target(app)?;
    let scope = scope_of(app, &root);
    let solutions = chosen_solutions(app);
    let os = crate::os::of(app);
    let env = super::project_env::for_project(app, &root).await;
    crate::app::spawn_blocking(move || {
        frameworks_in(&root, &scope)
            .into_iter()
            .map(|f| {
                // (In each repository, from its own folder, as its tests are run: 2026-12-30, looked for in the folder
                // holding them, a repository's missing tool wasn't said, and its coverage run gave no report)
                let found = scope.iter().map(|repo| (repo, repos::folder(&root, repo))).filter(|(_, folder)| f.found_in(folder)).map(|(repo, folder)| {
                    let mine: Vec<String> = solutions.iter().filter_map(|s| repos::within(repo, s)).collect();
                    let lister = Lister { os: os.as_ref(), root: &folder, env: &env, solutions: &mine };
                    (repo.clone(), coverage::tool_for(&lister, f))
                });
                tool_view(&root, f, found.collect())
            })
            .collect::<Vec<_>>()
    })
    .await
    .map(|tools| json!({ "tools": tools }))
    .map_err(|_| String::from("The coverage tools couldn't be looked for."))
}

/// `tests_coverage_tools`' answer for one framework, from what was found in each repository using it.
fn tool_view(root: &Path, framework: Framework, found: Vec<(String, coverage::Tool)>) -> Value {
    let ready = found.iter().any(|(_, tool)| *tool == coverage::Tool::Ready);
    let (mut why, mut install, mut installs) = (Vec::new(), Vec::<String>::new(), false);
    for (repo, tool) in found {
        let named = |text: String| if repo.is_empty() { text } else { format!("{repo}: {text}") };
        match tool {
            coverage::Tool::Ready => {}
            coverage::Tool::Unavailable(text) => why.push(named(text)),
            coverage::Tool::Missing { what, install: command } => {
                installs = true;
                why.push(named(what));
                if !repo.is_empty() {
                    install.push(format!("Set-Location -LiteralPath {}", q(&repos::folder(root, &repo).to_string_lossy())));
                }
                install.push(command);
            }
        }
    }
    let state = match (why.is_empty(), ready, installs) {
        (true, ..) => "ready",
        (_, true, _) => "partly",
        (_, _, true) => "missing",
        _ => "unavailable",
    };
    json!({ "framework": framework, "label": framework.label(), "state": state, "why": why.join("\n"), "install": install.join("\n") })
}

/// Refuses until the open project is trusted: listing and running build and run its code.
fn trusted_target(app: &AppCtx) -> Result<runs::RunTarget, String> {
    let target = runs::run_target(app.state(), app.state(), None)?;
    runs::require_trusted(app, &target)?;
    Ok(target)
}

/// Lists the open project's tests again with each of its frameworks' own list commands, in the background: the tests
/// listed are kept, with why a framework couldn't be listed (`tests-changed` once done).
pub fn tests_refresh(app: &AppCtx) -> Result<Value, String> {
    let root = open_root(app)?;
    trusted_target(app)?;
    let scope = scope_of(app, &root);
    let key = path_key(&root.to_string_lossy());
    if !live(app)?.listing.insert(key.clone()) {
        return Err(String::from("The tests are being found already."));
    }
    changed(app, &root);
    let app = app.clone();
    crate::app::spawn(async move {
        let os = crate::os::of(&app);
        let env = super::project_env::for_project(&app, &root).await;
        let found = {
            let root = root.clone();
            let solutions = chosen_solutions(&app);
            crate::app::spawn_blocking(move || list_scoped(os.as_ref(), &root, &scope, &env, &solutions)).await.unwrap_or_else(|_| (Vec::new(), BTreeMap::new()))
        };
        let (tests, errors) = found;
        let _ = change_kept(&app, &root, |kept| {
            kept.tests = tests;
            kept.errors = errors;
            kept.listed_at = Some(now_ms());
            // (Runs of tests no longer listed go)
            let ids: HashSet<&str> = kept.tests.iter().map(|t| t.id.as_str()).collect();
            kept.history.retain(|id, _| ids.contains(id.as_str()));
        });
        if let Ok(mut live) = live(&app) {
            live.listing.remove(&key);
        }
        changed(&app, &root);
    });
    Ok(json!({ "listing": true }))
}

/// The .NET solutions chosen on the Tests page (`dotnet::SOLUTIONS_KEY`), by their paths from the project's root.
fn chosen_solutions(app: &AppCtx) -> Vec<String> {
    crate::shell_view::project_value(app, dotnet::SOLUTIONS_KEY).and_then(|(_, v)| v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())).unwrap_or_default()
}

/// Each repository in `scope`'s .NET solutions (the project's root's own when it holds no repositories), by their
/// paths from the project's root, and whether each is listed and run: those chosen, or with none of a repository's
/// chosen, the one listed by default.
fn solutions_in(app: &AppCtx, root: &Path, scope: &[String]) -> Vec<Value> {
    let chosen = chosen_solutions(app);
    scope
        .iter()
        .flat_map(|repo| {
            let folder = repos::folder(root, repo);
            let all = dotnet::solutions(&folder);
            let mine: Vec<String> = all.iter().filter(|s| chosen.contains(&repos::path(repo, s))).cloned().collect();
            let on = if mine.is_empty() { dotnet::default_solutions(&folder) } else { mine };
            all.into_iter().map(|s| json!({ "solution": repos::path(repo, &s), "chosen": on.contains(&s) })).collect::<Vec<_>>()
        })
        .collect()
}

/// The tests found, and why each framework that couldn't be listed couldn't.
pub type Listed = (Vec<TestCase>, BTreeMap<Framework, String>);

/// Every framework's tests in each repository in `scope` of the project at `root` (`repos`), each repository's found
/// from its own folder at the same time as the others', named from the project's root, and why any couldn't be listed
/// (each repository's why after its name).
pub fn list_scoped(os: &dyn Os, root: &Path, scope: &[String], env: &[(String, String)], solutions: &[String]) -> Listed {
    let found: Vec<(String, Listed)> = std::thread::scope(|threads| {
        let started: Vec<_> = scope
            .iter()
            .map(|repo| {
                // (Each repository's own solutions chosen, by their names in its folder)
                let mine: Vec<String> = solutions.iter().filter_map(|s| repos::within(repo, s)).collect();
                (repo.clone(), threads.spawn(move || list_all(os, &repos::folder(root, repo), env, &mine)))
            })
            .collect();
        started.into_iter().map(|(repo, listing)| (repo, listing.join().unwrap_or_default())).collect()
    });
    let (mut tests, mut errors) = (Vec::new(), BTreeMap::new());
    for (repo, (listed, failed)) in found {
        tests.extend(listed.into_iter().map(|t| repos::named(t, &repo)));
        for (framework, err) in failed {
            let err = if repo.is_empty() { err } else { format!("{repo}: {err}") };
            errors.entry(framework).and_modify(|e: &mut String| {
                e.push_str("\n\n");
                e.push_str(&err);
            }).or_insert(err);
        }
    }
    (tests, errors)
}

/// Every framework's tests in the project at `root`, and why any couldn't be listed.
pub fn list_all(os: &dyn Os, root: &Path, env: &[(String, String)], solutions: &[String]) -> (Vec<TestCase>, BTreeMap<Framework, String>) {
    let (mut tests, mut errors) = (Vec::new(), BTreeMap::new());
    let found: Vec<Framework> = Framework::ALL.into_iter().filter(|f| f.found_in(root)).collect();
    if found.is_empty() {
        return (tests, errors);
    }
    let lister = Lister { os, root, env, solutions };
    for framework in found {
        let listed = match framework {
            Framework::Cargo => cargo::list(&lister),
            Framework::Dotnet => dotnet::list(&lister),
            Framework::Vitest => js::list_vitest(&lister),
            Framework::Playwright => js::list_playwright(&lister),
            Framework::Pester => pester::list(&lister),
            Framework::Pytest => pytest::list(&lister),
        };
        match listed {
            Ok(found) => tests.extend(found),
            Err(err) => {
                errors.insert(framework, err);
            }
        }
    }
    (tests, errors)
}

/// What to run: `scope` is `all`, `failed` (last run's failures), `changed` (the tests of what changed since the last
/// commit) or `tests` (`ids`, a group's or one test's), said as `label` when given.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pick {
    pub scope: String,
    #[serde(default)]
    pub ids: Vec<String>,
    #[serde(default)]
    pub label: Option<String>,
    /// Collect coverage too: every test of `framework` (or of every framework) runs.
    #[serde(default)]
    pub coverage: bool,
    /// With `all`, only this framework's tests.
    #[serde(default)]
    pub framework: Option<Framework>,
}

/// The tests `pick` runs of `kept` in the project at `root`, and what the run is called.
fn chosen(kept: &Kept, root: &Path, scope: &[String], pick: &Pick) -> Result<(HashSet<String>, String), String> {
    let (ids, label): (HashSet<String>, String) = match pick.scope.as_str() {
        "all" => match pick.framework {
            Some(f) => (kept.tests.iter().filter(|t| t.framework == f).map(|t| t.id.clone()).collect(), format!("Every {} test", f.label())),
            None => (kept.tests.iter().map(|t| t.id.clone()).collect(), String::from("Every test")),
        },
        "failed" => (kept.failed(), String::from("Last run's failures")),
        "changed" => {
            let files = changed_in(root, scope);
            (kept.tests.iter().filter(|t| files.iter().any(|f| related(f, t))).map(|t| t.id.clone()).collect(), String::from("Tests of what changed since the last commit"))
        }
        "tests" => {
            let listed: HashSet<&str> = kept.tests.iter().map(|t| t.id.as_str()).collect();
            let ids: HashSet<String> = pick.ids.iter().filter(|id| listed.contains(id.as_str())).cloned().collect();
            let label = if ids.len() == 1 { String::from("One test") } else { format!("{} tests", ids.len()) };
            (ids, label)
        }
        other => return Err(format!("{other} isn't a set of tests to run.")),
    };
    if pick.coverage && pick.scope != "all" {
        return Err(String::from("Coverage is collected by running every test of a framework."));
    }
    if ids.is_empty() {
        return Err(match pick.scope.as_str() {
            "failed" => String::from("No test failed last time."),
            "changed" => String::from("No listed test is about the files changed since the last commit."),
            _ if kept.tests.is_empty() => String::from("No tests are listed yet: find them first."),
            "all" => format!("No {} tests are listed yet: find them first.", pick.framework.map_or("", |f| f.label())),
            _ => String::from("None of those tests are listed now."),
        });
    }
    let label = if pick.coverage { format!("{label}, with coverage") } else { label };
    Ok((ids, pick.label.clone().filter(|l| !l.trim().is_empty()).unwrap_or(label)))
}

/// Each framework's part of running `ids` of `tests`.
pub fn plans(tests: &[TestCase], ids: &HashSet<String>) -> Vec<(Framework, Option<Vec<Filter>>)> {
    Framework::ALL
        .into_iter()
        .filter_map(|f| {
            let mine: Vec<TestCase> = tests.iter().filter(|t| t.framework == f).cloned().collect();
            mine.iter().any(|t| ids.contains(&t.id)).then(|| (f, cover(&mine, ids)))
        })
        .collect()
}

/// Runs `pick` of the open project's tests in the `Tests` terminal, then keeps what its frameworks' reports say of
/// each (`tests-changed` once done). Answers once it's started: the terminal and how many tests.
pub async fn tests_run(app: AppCtx, pick: Pick) -> Result<Value, String> {
    let root = open_root(&app)?;
    let target = trusted_target(&app)?;
    let scope = scope_of(&app, &root);
    let kept = in_scope(kept_of(&app, &root)?, &scope);
    let (ids, label) = chosen(&kept, &root, &scope, &pick)?;
    let key = path_key(&root.to_string_lossy());
    {
        let mut live = live(&app)?;
        if live.running.contains_key(&key) {
            return Err(String::from("Tests are running already: stop them, or wait for them to end."));
        }
        live.running.insert(key.clone(), label.clone());
        live.parts.remove(&key);
        live.stopping.remove(&key);
    }
    changed(&app, &root);
    let count = ids.len();
    let answer = json!({ "count": count, "label": label });
    let started = app.clone();
    // (Cargo's crates built with all their features when the project chose it)
    let all_features = crate::shell_view::project_value(&app, coverage::ALL_FEATURES_KEY).is_some_and(|(_, v)| v == true);
    let with_coverage = pick.coverage.then_some(coverage::Settings { all_features });
    crate::app::spawn(async move {
        let app = started;
        let last = run_now(&app, &root, &scope, &target, &kept, &ids, &label, with_coverage).await;
        let parts = live(&app).ok().and_then(|mut live| live.parts.remove(&key)).unwrap_or_default();
        let error = last.as_ref().err().cloned();
        let recorded = match last {
            Ok(ran) => {
                let at = now_ms();
                // (Each framework's coverage from this run, or why it gave none, in place of its last)
                let covered = if ran.coverage.is_empty() {
                    Ok(())
                } else {
                    change_coverage(&app, &root, |c| {
                        for (framework, repo, found) in ran.coverage {
                            c.record(framework, &repo, at, found);
                        }
                    })
                };
                change_kept(&app, &root, |k| {
                    k.record(ran.outcomes, at, &ran.state, &label);
                    if let Some(last) = k.last_run.as_mut() {
                        last.parts = parts.clone();
                    }
                })
                .and(covered)
            }
            Err(err) => change_kept(&app, &root, |k| k.last_run = Some(LastRun { at: now_ms(), label: label.clone(), error: Some(err), parts: parts.clone(), ..LastRun::default() })),
        };
        if let Ok(mut live) = live(&app) {
            live.running.remove(&key);
            live.stopping.remove(&key);
        }
        let mut payload = json!({ "project": root.to_string_lossy().replace('\\', "/"), "ran": label });
        if let Some(err) = error.or(recorded.err()) {
            payload["error"] = json!(err);
        }
        crate::events::send(&app, CHANGED, payload);
    });
    Ok(answer)
}

/// A framework's coverage from a run: its files, and what it measured in words.
type Covered = (Vec<coverage::FileCoverage>, Vec<String>);

/// A repository's share of a run: its folder, its tests as its tools name them, their names from the project's root
/// by theirs, what runs, and where its reports are written.
struct RepoRun {
    repo: String,
    folder: PathBuf,
    local: Vec<TestCase>,
    names: HashMap<String, String>,
    plans: Vec<(Framework, Option<Vec<Filter>>)>,
    dir: PathBuf,
}

/// What a run gave: each test's outcome, the project's files then, and each framework's coverage when asked for.
struct RunResult {
    outcomes: Vec<Outcome>,
    state: String,
    coverage: Vec<(Framework, String, Result<Covered, String>)>,
}

/// The outcomes of `found` that are of tests that ran: a test not chosen (`ids`) that a report calls skipped was left
/// out by the run's filter (Vitest's JSON report names every test of a file it ran a few of, the others skipped),
/// so it isn't one; one not chosen that passed or failed did run.
pub fn ran_only(found: Vec<Outcome>, ids: &HashSet<String>) -> Vec<Outcome> {
    found.into_iter().filter(|o| o.verdict != Verdict::Skipped || ids.contains(&o.id)).collect()
}

/// Runs `ids` of `kept`'s tests and reads their outcomes, with the project's files as they were when it started, and
/// with `with_coverage` each framework's coverage. Each part (`parts_for`) runs in its own terminal, as many at once as
/// `at_once` says, the others waiting their turn; one that fails doesn't stop the others, and each part's outcomes
/// are read from its own output and reports.
#[allow(clippy::too_many_arguments)]
async fn run_now(app: &AppCtx, root: &Path, scope: &[String], target: &runs::RunTarget, kept: &Kept, ids: &HashSet<String>, label: &str, with_coverage: Option<coverage::Settings>) -> Result<RunResult, String> {
    let dir = app_data_dir(app)?.join("test-results").join(Uuid::new_v4().simple().to_string());
    std::fs::create_dir_all(&dir).map_err(|e| format!("The results' folder can't be made: {e}"))?;
    let state = {
        let (root, scope) = (root.to_path_buf(), scope.to_vec());
        crate::app::spawn_blocking(move || state_in(&root, &scope)).await.unwrap_or_default()
    };
    // Each repository's parts, run from its folder with its tests as its tools name them (`repos::local`), all at once
    let several = scope.iter().any(|r| !r.is_empty());
    let mut groups: Vec<RepoRun> = Vec::new();
    let mut parts: Vec<Part> = Vec::new();
    let mut group_of: Vec<usize> = Vec::new();
    for repo in scope {
        let mine: Vec<&TestCase> = kept.tests.iter().filter(|t| t.repo == *repo).collect();
        let local: Vec<TestCase> = mine.iter().map(|t| repos::local(t)).collect();
        let chosen: HashSet<String> = mine.iter().zip(&local).filter(|(t, _)| ids.contains(&t.id)).map(|(_, l)| l.id.clone()).collect();
        if chosen.is_empty() {
            continue;
        }
        let names: HashMap<String, String> = mine.iter().zip(&local).map(|(t, l)| (l.id.clone(), t.id.clone())).collect();
        let folder = repos::folder(root, repo);
        let repo_dir = if several { dir.join(format!("repo-{}", groups.len())) } else { dir.clone() };
        let _ = std::fs::create_dir_all(&repo_dir);
        let plans = plans(&local, &chosen);
        for mut part in parts_for(&folder, &plans, &local, at_once(app), &repo_dir, with_coverage) {
            part.repo = repo.clone();
            if several {
                part.name = format!("{repo}: {}", part.name);
            }
            parts.push(part);
            group_of.push(groups.len());
        }
        groups.push(RepoRun { repo: repo.clone(), folder, local, names, plans, dir: repo_dir });
    }
    let key = path_key(&root.to_string_lossy());
    let set_part = |at: usize, change: &dyn Fn(&mut PartState)| {
        if let Ok(mut live) = live(app)
            && let Some(part) = live.parts.get_mut(&key).and_then(|parts| parts.get_mut(at))
        {
            change(part);
        }
        changed(app, root);
    };
    if let Ok(mut live) = live(app) {
        live.parts.insert(key.clone(), parts.iter().map(|p| PartState { name: p.name.clone(), terminal: p.terminal(), state: String::from("waiting"), ..PartState::default() }).collect());
    }
    changed(app, root);
    let since = std::time::SystemTime::now();
    // (The project's variables, for what to do when a part failed for want of them)
    let env = super::project_env::for_project(app, root).await;
    let turns = Arc::new(tokio::sync::Semaphore::new(at_once(app)));
    let stopping = || live(app).is_ok_and(|live| live.stopping.contains(&key));
    let ran_parts = parts.iter().enumerate().map(|(at, part)| {
        let (turns, set_part, stopping, env, groups, group_of) = (turns.clone(), &set_part, &stopping, &env, &groups, &group_of);
        let key = &key;
        async move {
            let _turn = turns.acquire().await;
            if stopping() {
                set_part(at, &|p| p.state = String::from("stopped"));
                return Vec::new();
            }
            set_part(at, &|p| p.state = String::from("running"));
            let _ = std::fs::create_dir_all(&part.dir);
            let terminal = part.terminal();
            let request = RunRequest {
                terminal_id: terminal.clone(),
                script_content: part.script(label),
                args: Vec::new(),
                in_separate_window: false,
                is_page_script: false,
                display_script: None,
                cols: None,
                rows: None,
                content_only: true,
                language: Default::default(),
            };
            let ran = runs::run_and_wait_as(app, target, &request, |info| {
                if let Ok(mut live) = live(app) {
                    live.part_runs.entry(key.clone()).or_default().push((info.id.clone(), info.run));
                }
                // (Stopped just before its run was known)
                if stopping() {
                    let _ = runs::stop_this_run(app, &info.project_id, &info.id, info.run);
                }
            })
            .await;
            if let Ok(mut live) = live(app)
                && let Some(going) = live.part_runs.get_mut(key)
            {
                going.retain(|(t, _)| *t != terminal);
            }
            let (outcomes, ended, error) = match ran {
                Ok(info) => {
                    let output = app.state::<Runs>().lock().ok().and_then(|runs| runs.output(&target.project_id, &terminal, Some(info.run), None)).map(|o| o.data).unwrap_or_default();
                    // (Read in its repository, named from the project's root)
                    let group = &groups[group_of[at]];
                    let read = outcomes_of(&part.root, part.framework, &group.local, &part.dir, &output);
                    let read = read.into_iter().map(|o| match group.names.get(&o.id) {
                        Some(id) => Outcome { id: id.clone(), file: o.file.map(|f| repos::path(&group.repo, &f)), ..o },
                        None => repos::outcome(o, &group.repo),
                    });
                    let outcomes = ran_only(read.collect(), ids);
                    let failed = outcomes.iter().any(|o| o.verdict == Verdict::Failed);
                    // (One that ended badly with no result read couldn't run its tests: a build failed, a tool is missing)
                    let (ended, error) = if info.stopped || stopping() {
                        ("stopped", None)
                    } else if outcomes.is_empty() && info.exit_code.is_some_and(|c| c != 0) {
                        // (With what to do first when GitHub Packages refused .NET's restore)
                        let help = (part.framework == Framework::Dotnet).then(|| dotnet::feeds::explain(&part.root, env, &strip_ansi(&output))).flatten();
                        ("error", Some(format!("it ended with an error before any test's result: {}see its output in the {terminal} terminal.", help.map(|h| format!("{h} ")).unwrap_or_default())))
                    } else if failed {
                        ("failed", None)
                    } else {
                        ("passed", None)
                    };
                    (outcomes, ended, error)
                }
                Err(err) => (Vec::new(), "error", Some(err)),
            };
            let count = |v: Verdict| outcomes.iter().filter(|o| o.verdict == v).count();
            let (passed, failed, skipped) = (count(Verdict::Passed), count(Verdict::Failed), count(Verdict::Skipped));
            set_part(at, &|p| {
                p.state = ended.to_string();
                p.error = error.clone();
                (p.passed, p.failed, p.skipped) = (passed, failed, skipped);
            });
            outcomes
        }
    });
    let outcomes: Vec<Outcome> = futures_util::future::join_all(ran_parts).await.into_iter().flatten().collect();
    let errors: Vec<String> = live(app).ok().and_then(|live| live.parts.get(&key).cloned()).unwrap_or_default().into_iter().filter_map(|p| p.error.map(|e| format!("{}: {e}", p.name))).collect();
    let result = if outcomes.is_empty() && !errors.is_empty() {
        Err(errors.join(" "))
    } else {
        let coverage = match with_coverage {
            // (Each repository's own, its files named from the project's root)
            Some(settings) => {
                let solutions = chosen_solutions(app);
                let mut found = Vec::new();
                for group in &groups {
                    let mine: Vec<String> = solutions.iter().filter_map(|s| repos::within(&group.repo, s)).collect();
                    for (f, _) in group.plans.iter().filter(|(_, filters)| filters.is_none()) {
                        let covered = coverage::reports_of(&group.folder, *f, &group.dir, since, &mine).map(|r| {
                            let named = |c: &str| if c == "." && !group.repo.is_empty() { group.repo.clone() } else { repos::path(&group.repo, c) };
                            let files = coverage::files_of(&group.folder, &r).into_iter().map(|c| coverage::FileCoverage { path: repos::path(&group.repo, &c.path), group: named(&c.group), ..c }).collect::<Vec<_>>();
                            (files, coverage::measured(&group.folder, *f, settings, &mine))
                        });
                        found.push((*f, group.repo.clone(), covered));
                    }
                }
                found
            }
            None => Vec::new(),
        };
        Ok(RunResult { outcomes, state, coverage })
    };
    let _ = std::fs::remove_dir_all(&dir);
    result
}

// ---- Run on Save ----

/// Whether a saved file at `path` (from the project's root) can start a run: not in a build's, package's or results'
/// folder.
fn watched(path: &str) -> bool {
    !path.split('/').any(|part| NOT_WATCHED.contains(&part))
}

/// How many saved files a run on save names.
const MOST_SAVED_NAMED: usize = 3;

/// What a run on save is called: the files saved, the first few by name (a checkout saves thousands at once, and the
/// run's name is shown, kept and written into its script).
fn saved_label(saved: &[String]) -> String {
    let named = saved.iter().take(MOST_SAVED_NAMED).map(String::as_str).collect::<Vec<_>>().join(", ");
    match saved.len().saturating_sub(MOST_SAVED_NAMED) {
        0 => format!("Saved: {named}"),
        more => format!("Saved: {named} and {more} more"),
    }
}

/// Looks once for files saved in the open project with Run on Save on, and runs their tests when nothing runs there.
pub async fn look(app: &AppCtx) {
    let Ok(root) = open_root(app) else { return };
    let on = crate::shell_view::project_value(app, ON_SAVE_KEY).is_some_and(|(_, v)| v == true);
    let key = path_key(&root.to_string_lossy());
    let unwatched = {
        let Ok(mut live) = live(app) else { return };
        if !on {
            live.watching = None;
            live.unwatched = None;
            live.saved.clear();
            return;
        }
        live.watching.as_ref().is_none_or(|(k, _)| *k != key) && live.unwatched.as_ref().is_none_or(|(k, when)| *k != key || when.elapsed() >= WATCH_AGAIN)
    };
    // (Watched from a thread that may wait, with nothing held: the system is told of every folder of the project)
    if unwatched {
        let (os, folder) = (crate::os::of(app), root.clone());
        let watch = crate::app::spawn_blocking(move || os.watch_files(&folder)).await.ok().flatten();
        let Ok(mut live) = live(app) else { return };
        live.saved.clear();
        live.unwatched = watch.is_none().then(|| (key.clone(), std::time::Instant::now()));
        live.watching = watch.map(|w| (key.clone(), w));
    }
    let saved = {
        let Ok(mut live) = live(app) else { return };
        if let Some((_, watch)) = live.watching.as_mut()
            && let crate::os::FileChanges::Paths(paths) = watch.take()
            && !paths.is_empty()
        {
            // (Each file once, found by its name: looked for among all those saved, a checkout's thousands of files
            // took their number squared, with the tests' state held)
            let mut known: HashSet<String> = live.saved.iter().cloned().collect();
            for path in paths {
                let path = relative_to(&root, &path.to_string_lossy());
                if watched(&path) && known.insert(path.clone()) {
                    live.saved.push(path);
                }
            }
        }
        if live.saved.is_empty() || live.running.contains_key(&key) {
            return;
        }
        std::mem::take(&mut live.saved)
    };
    if trusted_target(app).is_err() {
        return;
    }
    let Ok(kept) = kept_of(app, &root) else { return };
    let kept = in_scope(kept, &scope_of(app, &root));
    let ids: Vec<String> = kept.tests.iter().filter(|t| saved.iter().any(|f| related(f, t))).map(|t| t.id.clone()).collect();
    if ids.is_empty() {
        return;
    }
    let label = saved_label(&saved);
    if let Err(err) = tests_run(app.clone(), Pick { scope: String::from("tests"), ids, label: Some(label), ..Pick::default() }).await {
        crate::events::send(app, CHANGED, json!({ "project": root.to_string_lossy().replace('\\', "/"), "error": err }));
    }
}

/// Looks for files saved every `EVERY` while the app runs (`look`).
pub fn watch(app: &AppCtx) {
    let app = app.clone();
    crate::app::spawn(async move {
        loop {
            look(&app).await;
            tokio::time::sleep(EVERY).await;
        }
    });
}

#[cfg(test)]
mod tests;
