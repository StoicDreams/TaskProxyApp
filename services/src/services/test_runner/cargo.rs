//! Rust's tests through Cargo: listed with `cargo test -- --list` (each test binary saying its tests, after Cargo's
//! `Running` line naming it) and `cargo metadata` (which package and target each binary is), run with `cargo test`
//! and a target's flags, and read from libtest's own lines (`test a::b ... ok`, `---- a::b stdout ----`) in the run's
//! output. Doc-tests aren't listed: they're run with the rest when every test runs.

use super::{Filter, Framework, Lister, Outcome, TestCase, Verdict, q, strip_ansi};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

static RUNNING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*Running (?:unittests )?(\S+) \(([^)]+)\)\s*$").unwrap());
/// A result line: a test's path (a doc-test's file, item and line, spaced), and its result.
static RESULT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^test (.+?) \.\.\. (ok|FAILED|ignored)").unwrap());
static SECTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^---- (.+?) std(?:out|err) ----$").unwrap());
/// Cargo's line starting a crate's doc-tests: `Doc-tests shop`.
static DOC_TESTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*Doc-tests (\S+)\s*$").unwrap());
/// libtest's line ending a binary's list: `2 tests, 0 benchmarks`.
static LIST_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+ tests?, \d+ benchmarks?\s*$").unwrap());
/// libtest's line starting a binary's run: `running 2 tests`.
static RUN_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^running \d+ tests?\s*$").unwrap());
/// The longest command line given to one `cargo test` of exact names: longer, they're split into more runs.
const MOST_NAMES: usize = 6000;
static PANICKED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"panicked at ([^\s:]+(?::[\\/][^\s:]+)?):(\d+):\d+").unwrap());

/// A line the script writes before each Cargo project's commands, when a repository has several, so the run's output
/// says which project's tests each binary's are: `Cargo project: tools/x` (`.` the root's).
static PROJECT_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*Cargo project: (.+?)\s*$").unwrap());
/// Folders never looked in for Cargo projects: builds and packages.
const NOT_PROJECTS: &[&str] = &["target", "node_modules", ".git"];

/// A Cargo project in a repository: its folder from the repository's root (empty for the root's own), whether it's a
/// workspace, its crates (package names), and those of its members its `default-members` leave out (crates that need
/// the computer itself, as end-to-end tests do), which are left out of its runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Project {
    pub dir: String,
    pub workspace: bool,
    pub packages: Vec<String>,
    pub left_out: Vec<String>,
}

impl Project {
    /// Its folder as the run's output names it: `.` for the root's.
    pub fn name(&self) -> &str {
        if self.dir.is_empty() { "." } else { &self.dir }
    }

    /// What points Cargo at it from the repository's root: nothing for the root's, else its manifest.
    pub fn manifest_args(&self) -> Vec<String> {
        if self.dir.is_empty() { Vec::new() } else { vec![String::from("--manifest-path"), format!("{}/Cargo.toml", self.dir)] }
    }

    /// The arguments choosing every crate of it that its own tests are run for: its manifest, and for a workspace
    /// every member (`--workspace`: without it, a workspace whose root is a crate runs and covers only that crate)
    /// but those its default members leave out. Each starts with a space.
    pub fn args(&self) -> String {
        let mut args: Vec<String> = self.manifest_args().iter().map(|a| q(a)).collect();
        if self.workspace {
            args.push(String::from("--workspace"));
            for name in &self.left_out {
                args.push(format!("--exclude {}", q(name)));
            }
        }
        args.iter().map(|a| format!(" {a}")).collect()
    }
}

/// `dir` (from the repository's root) and `rel` joined, `.` and `..` worked out.
fn joined(dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in rel.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// Whether the folder `dir` matches one of a workspace at `at`'s member patterns (globs, from its folder).
fn matches_any(at: &str, dir: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|p| {
        let pattern = joined(at, p);
        crate::common::glob_match(&pattern, dir, true, crate::common::PATHS_IGNORE_CASE) && pattern.matches('/').count() == dir.matches('/').count()
    })
}

/// The target a Cargo config (`.cargo/config.toml`, or `.cargo/config`) in the folder `dir` of the repository at
/// `root`, or in a folder above it up to the root, builds for when it can't be run here: its `build.target` with no
/// `target.<triple>.runner` (a wasm crate's, say). Cargo reads only the configs above the folder it runs in, so
/// pointed at such a project's manifest from the root it built for this computer instead (Task Proxy's remote
/// viewer: wgpu has no canvas surface there), and built for its target its tests couldn't run here either.
fn cross_target(root: &Path, dir: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    loop {
        let folder = parts.iter().fold(root.to_path_buf(), |at, p| at.join(p));
        for name in ["config.toml", "config"] {
            let Some(config) = std::fs::read_to_string(folder.join(".cargo").join(name)).ok().and_then(|t| t.parse::<toml::Table>().ok()) else { continue };
            let targets: Vec<String> = match config.get("build").and_then(|b| b.get("target")) {
                Some(toml::Value::String(t)) => vec![t.clone()],
                Some(toml::Value::Array(all)) => all.iter().filter_map(|t| t.as_str().map(String::from)).collect(),
                _ => Vec::new(),
            };
            let runs = |t: &str| config.get("target").and_then(|all| all.get(t)).and_then(|t| t.get("runner")).is_some();
            if let Some(target) = targets.into_iter().find(|t| !runs(t)) {
                return Some(target);
            }
        }
        parts.pop()?;
    }
}

/// The Cargo projects of the repository at `root` that run here (`cross_built` says which don't).
pub fn projects(root: &Path) -> Vec<Project> {
    all_projects(root).into_iter().filter(|p| cross_target(root, &p.dir).is_none()).collect()
}

/// The repository at `root`'s Cargo projects that build for another target, which their tests can't run here, each
/// with that target.
pub fn cross_built(root: &Path) -> Vec<(Project, String)> {
    all_projects(root).into_iter().filter_map(|p| cross_target(root, &p.dir).map(|t| (p, t))).collect()
}

/// The Cargo projects of the repository at `root`: each workspace, and each crate that's in none, root's first. Its
/// manifests are found in its folders (not builds' or ignored ones), down to six deep.
fn all_projects(root: &Path) -> Vec<Project> {
    let mut manifests: Vec<(String, toml::Table)> = ignore::WalkBuilder::new(root)
        .max_depth(Some(6))
        .filter_entry(|e| !NOT_PROJECTS.contains(&e.file_name().to_string_lossy().as_ref()))
        .build()
        .flatten()
        .filter(|e| e.file_name() == "Cargo.toml" && e.file_type().is_some_and(|t| t.is_file()))
        .filter_map(|e| {
            let table: toml::Table = std::fs::read_to_string(e.path()).ok()?.parse().ok()?;
            // (Compared as paths: a root given with a trailing slash is still the root, not a folder named by its whole path)
            let parent = e.path().parent()?;
            Some((if parent == root { String::new() } else { super::relative_to(root, &parent.to_string_lossy()) }, table))
        })
        .collect();
    manifests.sort_by(|a, b| a.0.cmp(&b.0));
    let strings = |v: Option<&toml::Value>| -> Vec<String> { v.and_then(toml::Value::as_array).into_iter().flatten().filter_map(|m| m.as_str().map(String::from)).collect() };
    let package = |t: &toml::Table| t.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str).map(String::from);
    let workspaces: Vec<(&str, &toml::Table)> = manifests.iter().filter_map(|(d, t)| t.get("workspace").and_then(toml::Value::as_table).map(|w| (d.as_str(), w))).collect();
    // The workspace a crate's folder is a member of: the one its manifest names, else the nearest above it listing it
    let workspace_of = |dir: &str, table: &toml::Table| -> Option<String> {
        if table.contains_key("workspace") {
            return Some(dir.to_string());
        }
        if let Some(path) = table.get("package").and_then(|p| p.get("workspace")).and_then(toml::Value::as_str) {
            return Some(joined(dir, path));
        }
        let (at, ws) = workspaces.iter().filter(|(w, _)| w.is_empty() || dir.starts_with(&format!("{w}/"))).max_by_key(|(w, _)| w.len())?;
        let listed = matches_any(at, dir, &strings(ws.get("members"))) && !strings(ws.get("exclude")).iter().any(|e| {
            let e = joined(at, e);
            dir == e || dir.starts_with(&format!("{e}/"))
        });
        listed.then(|| at.to_string())
    };
    let mut projects: Vec<Project> = Vec::new();
    for (dir, table) in &manifests {
        match workspace_of(dir, table) {
            Some(at) if at == *dir && table.contains_key("workspace") => {
                let ws = table["workspace"].as_table().cloned().unwrap_or_default();
                let defaults = ws.contains_key("default-members").then(|| strings(ws.get("default-members")));
                let (mut packages, mut left_out) = (Vec::new(), Vec::new());
                for (member, t) in &manifests {
                    let Some(name) = package(t) else { continue };
                    if workspace_of(member, t).as_deref() != Some(dir.as_str()) {
                        continue;
                    }
                    if defaults.as_ref().is_some_and(|d| !matches_any(dir, member, d)) {
                        left_out.push(name);
                    } else {
                        packages.push(name);
                    }
                }
                projects.push(Project { dir: dir.clone(), workspace: true, packages, left_out });
            }
            Some(_) => {}
            None => {
                if let Some(name) = package(table) {
                    projects.push(Project { dir: dir.clone(), packages: vec![name], ..Project::default() });
                }
            }
        }
    }
    projects
}

/// Whether the repository at `root` has a Cargo project: at its root, or in a folder of its.
pub fn found(root: &Path) -> bool {
    !projects(root).is_empty() || (root.join("Cargo.toml").is_file() && cross_built(root).is_empty())
}

/// A test binary as Cargo's `Running` line names it: its crate's name (from its file, without the hash) and the source
/// it's built from, as `src/lib.rs`.
fn binary_of(line: &str) -> Option<(String, String)> {
    let caps = RUNNING.captures(line.trim_end())?;
    let file = Path::new(caps.get(2)?.as_str()).file_name()?.to_string_lossy().to_string();
    let file = file.strip_suffix(".exe").unwrap_or(&file);
    let krate = file.rsplit_once('-').map_or(file, |(name, _)| name).to_string();
    Some((krate, caps[1].replace('\\', "/")))
}

/// Cargo's output with each binary's `Running` (or `Doc-tests`) line moved to just before that binary's block of
/// libtest's lines: the k-th such line goes with the k-th block. Cargo writes those lines to its error output and the
/// tests' lines to its output, so merged they can land in each other's midst. A block of a list ends with libtest's
/// count (`ends`), of a run starts with `running N tests`. When the lines and blocks don't pair up (a test harness of
/// its own writes no such lines), the output is given as it was.
fn in_order(text: &str, list: bool) -> String {
    let header = |line: &str| binary_of(line).is_some() || DOC_TESTS.is_match(line);
    let headers: Vec<&str> = text.lines().filter(|l| header(l)).collect();
    let rest: Vec<&str> = text.lines().filter(|l| !header(l)).collect();
    let blocks = rest.iter().filter(|l| if list { LIST_END.is_match(l) } else { RUN_START.is_match(l) }).count();
    if headers.len() != blocks || headers.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut next = headers.into_iter();
    // (A list's first block starts the output; each next one starts after the count ending the one before)
    let mut due = list;
    for line in rest {
        if (list && due) || (!list && RUN_START.is_match(line)) {
            if let Some(h) = next.next() {
                out.push_str(h);
                out.push('\n');
            }
            due = false;
        }
        out.push_str(line);
        out.push('\n');
        if list && LIST_END.is_match(line) {
            due = true;
        }
    }
    out
}

/// Where a binary's tests run from: its package, its target's flags (`--lib`, `--bin x`, `--test x`), the label it's
/// shown under, and its source file (absolute), from `cargo metadata`'s answer.
fn target_of(metadata: &Value, krate: &str, shown: &str) -> Option<(Vec<String>, String, String)> {
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let name = package["name"].as_str().unwrap_or_default();
        for target in package["targets"].as_array().into_iter().flatten() {
            let tname = target["name"].as_str().unwrap_or_default();
            let src = target["src_path"].as_str().unwrap_or_default().replace('\\', "/");
            if tname.replace('-', "_") != krate || !src.ends_with(shown) {
                continue;
            }
            let kinds: Vec<&str> = target["kind"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let (flags, label) = if kinds.contains(&"bin") {
                (vec![String::from("--bin"), tname.to_string()], format!("{name} (bin {tname})"))
            } else if kinds.contains(&"test") {
                (vec![String::from("--test"), tname.to_string()], format!("{name} (tests/{tname})"))
            } else if kinds.iter().any(|k| k.contains("lib") || *k == "proc-macro") {
                (vec![String::from("--lib")], name.to_string())
            } else {
                return None;
            };
            let mut args = vec![String::from("-p"), name.to_string()];
            args.extend(flags);
            return Some((args, label, src));
        }
    }
    None
}

/// The files a test may be in, of the project at `root`, deepest first: each module file of its path under its target's
/// source (`a/b.rs` or `a/b/mod.rs`, a `tests.rs` beside them included), then the target's own file.
fn files_of(root: &Path, src: &str, suite: &[String], seen: &mut HashMap<String, Option<String>>) -> Vec<String> {
    let src_path = Path::new(src);
    let dir = src_path.parent().unwrap_or(root);
    let relative = |p: &Path| p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/");
    let mut out = Vec::new();
    for k in (1..=suite.len()).rev() {
        let key = format!("{src}|{}", suite[..k].join("::"));
        let found = seen.entry(key).or_insert_with(|| {
            let base = dir.join(suite[..k].join("/"));
            [base.with_extension("rs"), base.join("mod.rs")].into_iter().find(|p| p.is_file()).map(|p| relative(&p))
        });
        if let Some(found) = found {
            out.push(found.clone());
        }
    }
    out.push(relative(src_path));
    out
}

/// The line `fn name(` is on in `file` of the project at `root` (from 1).
fn line_of(root: &Path, file: &str, name: &str, texts: &mut HashMap<String, Vec<String>>) -> Option<u32> {
    let lines = texts.entry(file.to_string()).or_insert_with(|| std::fs::read_to_string(root.join(file)).map(|t| t.lines().map(String::from).collect()).unwrap_or_default());
    let wanted = format!("fn {name}(");
    let generic = format!("fn {name}<");
    lines.iter().position(|l| l.contains(&wanted) || l.contains(&generic)).map(|at| at as u32 + 1)
}

/// The tests listed in `listed` (`cargo test -- --list`'s output, its error output in order with it) of the project at
/// `root`, placed with `metadata` (`cargo metadata`'s answer).
#[cfg(test)]
pub fn parse_list(root: &Path, listed: &str, metadata: &Value) -> Vec<TestCase> {
    parse_list_of(root, &Project::default(), listed, metadata)
}

/// The unit a binary's tests are in: its crate and source, after its project's folder when that isn't the root.
fn unit_of(project: &str, unit: &str) -> String {
    if project.is_empty() || project == "." { unit.to_string() } else { format!("{project}: {unit}") }
}

/// The tests of `project` (a Cargo project of the repository at `root`) listed in `listed`, placed with `metadata`;
/// a project in a folder has its tests run through its manifest, and their units and groups named after its folder.
pub fn parse_list_of(root: &Path, project: &Project, listed: &str, metadata: &Value) -> Vec<TestCase> {
    let mut tests = Vec::new();
    let mut current: Option<(String, Vec<String>, String, String)> = None;
    let (mut files, mut texts) = (HashMap::new(), HashMap::new());
    for line in in_order(&strip_ansi(listed).replace('\r', ""), true).lines() {
        if line.trim_start().starts_with("Doc-tests ") {
            current = None;
            continue;
        }
        if let Some((krate, shown)) = binary_of(line) {
            current = target_of(metadata, &krate, &shown).map(|(args, label, src)| {
                let mut target = project.manifest_args();
                target.extend(args);
                (unit_of(&project.dir, &format!("{krate} {shown}")), target, unit_of(&project.dir, &label), src)
            });
            continue;
        }
        let Some((unit, args, label, src)) = &current else { continue };
        let Some(path) = line.strip_suffix(": test") else { continue };
        let segments: Vec<String> = path.split("::").map(String::from).collect();
        let Some((name, suite)) = segments.split_last() else { continue };
        // (The deepest of its files that has its function, as a module's inline `mod tests` does)
        let candidates = files_of(root, src, suite, &mut files);
        let (file, line) = candidates.iter().find_map(|f| line_of(root, f, name, &mut texts).map(|l| (f.clone(), Some(l)))).unwrap_or_else(|| (candidates[0].clone(), None));
        tests.push(TestCase::new(Framework::Cargo, unit, label, suite.to_vec(), name, Some(file), line, path, args.clone()));
    }
    tests
}

/// Lists the repository's tests: each Cargo project's targets, then each test binary's tests (which builds them), of
/// every crate its tests are run for.
pub fn list(lister: &Lister) -> Result<Vec<TestCase>, String> {
    let mut tests = Vec::new();
    for project in projects(lister.root) {
        let manifest: String = project.manifest_args().iter().map(|a| format!(" {}", q(a))).collect();
        let metadata = lister.command(&format!("& cargo metadata --no-deps --format-version 1{manifest}"))?;
        let metadata: Value = serde_json::from_str(metadata.trim()).map_err(|_| String::from("cargo metadata's answer couldn't be read."))?;
        let listed = lister.command(&format!("& cargo test{} --no-fail-fast -- --list 2>&1 | ForEach-Object {{ \"$_\" }}", project.args()))?;
        tests.extend(parse_list_of(lister.root, &project, &listed, &metadata));
    }
    Ok(tests)
}

/// The line saying which Cargo project's commands follow (`PROJECT_LINE`).
fn project_line(name: &str) -> String {
    format!("Write-Host {}", q(&format!("Cargo project: {name}")))
}

/// The Cargo project a script's line names (`project_line`), when it's one: where its commands begin.
pub fn project_named(line: &str) -> Option<String> {
    let quoted = line.strip_prefix("Write-Host '")?.strip_suffix('\'')?;
    quoted.replace("''", "'").strip_prefix("Cargo project: ").map(String::from)
}

/// The folder of the project a target (`--manifest-path x/Cargo.toml`, …) is of: `.` for the root's.
fn project_of_target(target: &[String]) -> String {
    target.iter().position(|a| a == "--manifest-path").and_then(|at| target.get(at + 1)).and_then(|m| m.strip_suffix("/Cargo.toml")).unwrap_or(".").to_string()
}

/// The PowerShell that runs `filters` of the repository at `root`'s Rust tests (None: every test of each Cargo
/// project, doc-tests too). With several projects, each one's commands follow a line naming it.
pub fn script(root: &Path, filters: Option<&[Filter]>) -> Vec<String> {
    let Some(filters) = filters else {
        return whole(root, |p| format!("& cargo test{} --no-fail-fast", p.args()));
    };
    // (By target: its prefixes in one run, its tests by exact name in another)
    let mut order: Vec<Vec<String>> = Vec::new();
    let mut by: HashMap<Vec<String>, (bool, Vec<String>)> = HashMap::new();
    for filter in filters {
        let target = filter.first().target.clone();
        if !by.contains_key(&target) {
            order.push(target.clone());
        }
        let entry = by.entry(target).or_default();
        // (A module's tests by their exact names too: libtest's filters match anywhere in a name, so `tests::` would
        // also run every other module's `tests`, and `cart::` a `shopping_cart::`)
        match filter {
            Filter::Unit(_) => entry.0 = true,
            Filter::Prefix(tests, _) => entry.1.extend(tests.iter().map(|t| t.run.clone())),
            Filter::Test(t) => entry.1.push(t.run.clone()),
        }
    }
    let several = order.iter().any(|t| project_of_target(t) != ".");
    let mut lines = Vec::new();
    for target in order {
        if several {
            lines.push(project_line(&project_of_target(&target)));
        }
        let (whole, exact) = &by[&target];
        let flags = target.iter().map(|a| q(a)).collect::<Vec<_>>().join(" ");
        if *whole {
            lines.push(format!("& cargo test {flags} --no-fail-fast"));
            continue;
        }
        let mut names = String::new();
        for name in exact {
            if !names.is_empty() && names.len() + name.len() > MOST_NAMES {
                lines.push(format!("& cargo test {flags} --no-fail-fast -- --exact{names}"));
                names.clear();
            }
            names.push(' ');
            names.push_str(&q(name));
        }
        if !names.is_empty() {
            lines.push(format!("& cargo test {flags} --no-fail-fast -- --exact{names}"));
        }
    }
    lines
}

/// One command for each Cargo project of the repository at `root` (`line` of it), each after a line naming it when
/// there are several. A repository whose projects can't be read is run at its root, as Cargo finds it.
fn whole(root: &Path, line: impl Fn(&Project) -> String) -> Vec<String> {
    let mut projects = projects(root);
    if projects.is_empty() {
        projects.push(Project::default());
    }
    let several = projects.len() > 1;
    projects.iter().flat_map(|p| if several { vec![project_line(p.name()), line(p)] } else { vec![line(p)] }).collect()
}

/// Cargo's run of every test with coverage, through cargo-llvm-cov: each Cargo project of the repository at `root`
/// (every crate of a workspace), its lcov written in `dir` as `cov-cargo-N.lcov`; with `all_features`, each crate
/// built with all its features, so code behind them (`#[cfg(feature = ...)]`) is measured too.
pub fn coverage_lines(root: &Path, dir: &Path, all_features: bool) -> Vec<String> {
    let n = std::cell::Cell::new(0);
    whole(root, |p| {
        let at = n.get();
        n.set(at + 1);
        let features = if all_features { " --all-features" } else { "" };
        format!("& cargo llvm-cov{}{features} --no-fail-fast --lcov --output-path {}", p.args(), q(&dir.join(format!("cov-cargo-{at}.lcov")).to_string_lossy()))
    })
}

/// What a coverage run of the repository at `root` measures, in words: each project's crates, their features, and
/// the members left out.
pub fn measured(root: &Path, all_features: bool) -> Vec<String> {
    let features = if all_features { "all features" } else { "default features" };
    let mut out = Vec::new();
    for p in projects(root) {
        let place = if p.dir.is_empty() { String::from("The root") } else { p.dir.clone() };
        let crates = match p.packages.len() {
            1 => format!("crate {}", p.packages[0]),
            n => format!("{n} crates ({})", p.packages.join(", ")),
        };
        out.push(format!("{place}: {crates}, built with {features}"));
        if !p.left_out.is_empty() {
            out.push(format!("{place}: left out, as its default members leave them out: {}", p.left_out.join(", ")));
        }
    }
    for (p, target) in cross_built(root) {
        let place = if p.dir.is_empty() { String::from("The root") } else { p.dir.clone() };
        out.push(format!("{place}: left out, as its Cargo config builds it for {target}, which can't run here"));
    }
    out
}

/// What the run's `output` says of each test it ran: libtest's result lines (doc-tests' and tests not listed since
/// included: they ran), and each failure's output with the place it panicked (relative to the project at `root`).
/// A listed test keeps its id; one not listed gets the id listing it would give it.
pub fn outcomes(root: &Path, tests: &[TestCase], output: &str) -> Vec<Outcome> {
    let by: HashMap<(&str, &str), &TestCase> = tests.iter().filter(|t| t.framework == Framework::Cargo).map(|t| ((t.unit.as_str(), t.run.as_str()), t)).collect();
    let mut found: Vec<(String, String, Verdict, String)> = Vec::new();
    let mut sections: HashMap<(String, String), String> = HashMap::new();
    let mut unit = String::new();
    // (The project the binaries are of, when the script names it)
    let mut project = String::new();
    let mut in_section: Option<(String, String)> = None;
    let text = in_order(&strip_ansi(output).replace('\r', ""), false);
    for line in text.lines() {
        if let Some(key) = &in_section {
            let ends = SECTION.is_match(line) || line == "failures:" || line.starts_with("test result:") || line.starts_with("note: run with");
            if !ends {
                let section = sections.entry(key.clone()).or_default();
                section.push_str(line);
                section.push('\n');
                continue;
            }
            in_section = None;
        }
        if let Some(caps) = PROJECT_LINE.captures(line) {
            project = caps[1].to_string();
        } else if let Some((krate, shown)) = binary_of(line) {
            unit = unit_of(&project, &format!("{krate} {shown}"));
        } else if let Some(caps) = DOC_TESTS.captures(line) {
            unit = unit_of(&project, &format!("doc-tests {}", &caps[1]));
        } else if let Some(caps) = RESULT.captures(line) {
            let verdict = match &caps[2] {
                "ok" => Verdict::Passed,
                "FAILED" => Verdict::Failed,
                _ => Verdict::Skipped,
            };
            found.push((unit.clone(), caps[1].to_string(), verdict, project.clone()));
        } else if let Some(caps) = SECTION.captures(line) {
            in_section = Some((unit.clone(), caps[1].to_string()));
        }
    }
    found
        .into_iter()
        .map(|(unit, path, verdict, project)| {
            let id = match by.get(&(unit.as_str(), path.as_str())) {
                Some(test) => test.id.clone(),
                None if unit.starts_with("doc-tests ") || unit.contains(": doc-tests ") => TestCase::id_of(Framework::Cargo, &unit, &[], &path),
                None => {
                    let segments: Vec<String> = path.split("::").map(String::from).collect();
                    let (name, suite) = segments.split_last().map_or((path.as_str(), &[][..]), |(n, s)| (n.as_str(), s));
                    TestCase::id_of(Framework::Cargo, &unit, suite, name)
                }
            };
            let section = sections.get(&(unit, path)).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            // (A project in a folder names its files from its own folder)
            let placed = |file: &str| {
                let rel = super::relative_to(root, file);
                let inside = !project.is_empty() && project != "." && !Path::new(&rel).is_absolute() && !root.join(&rel).is_file();
                if inside { format!("{project}/{rel}") } else { rel }
            };
            let place = section.as_deref().and_then(|s| PANICKED.captures(s)).map(|c| (placed(&c[1]), c[2].parse().ok()));
            Outcome {
                id,
                verdict,
                ms: None,
                message: if verdict == Verdict::Failed { section.map(|s| super::cut(&s)) } else { None },
                file: place.as_ref().map(|p| p.0.clone()),
                line: place.and_then(|p| p.1),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn metadata(root: &Path) -> Value {
        let r = root.to_string_lossy().replace('\\', "/");
        json!({ "packages": [
            { "name": "taskproxy", "targets": [{ "name": "taskproxy", "kind": ["lib"], "src_path": format!("{r}/services/src/lib.rs") }] },
            { "name": "taskproxy-native", "targets": [
                { "name": "taskproxy-native", "kind": ["bin"], "src_path": format!("{r}/native/src/main.rs") },
                { "name": "programs", "kind": ["test"], "src_path": format!("{r}/native/tests/programs.rs") }
            ] }
        ] })
    }

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("services/src/services/runs")).unwrap();
        std::fs::write(root.join("services/src/lib.rs"), "pub mod services;\n").unwrap();
        std::fs::write(root.join("services/src/services/runs.rs"), "fn x() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn queues_wait() {}\n}\n").unwrap();
        std::fs::write(root.join("services/src/services/runs/tests.rs"), "#[tokio::test]\nasync fn ends_well() {}\n").unwrap();
        std::fs::create_dir_all(root.join("native/src")).unwrap();
        std::fs::create_dir_all(root.join("native/tests")).unwrap();
        std::fs::write(root.join("native/src/main.rs"), "fn main() {}\n#[test]\nfn starts() {}\n").unwrap();
        std::fs::write(root.join("native/tests/programs.rs"), "\n\n#[test]\nfn a_pty_opens() {}\n").unwrap();
        dir
    }

    const LISTED: &str = "   Compiling taskproxy v2.3.0\n    Finished `test` profile\n     Running unittests src/lib.rs (target/debug/deps/taskproxy-0a1b2c3d)\nservices::runs::tests::queues_wait: test\nservices::runs::tests::ends_well: test\n\n2 tests, 0 benchmarks\n     Running unittests src/main.rs (target/debug/deps/taskproxy_native-99aa)\nstarts: test\n\n1 test, 0 benchmarks\n     Running tests/programs.rs (target/debug/deps/programs-77)\na_pty_opens: test\n\n1 test, 0 benchmarks\n   Doc-tests taskproxy\nsrc/lib.rs - x (line 3): test\n";

    /// Each binary's tests are placed in its package and target, in the file of their module (a `tests.rs` beside
    /// it too) at their function's line; doc-tests aren't listed.
    #[test]
    fn listed_tests_are_placed_in_their_targets_files_and_lines() {
        let dir = project();
        let tests = parse_list(dir.path(), LISTED, &metadata(dir.path()));
        type Shown<'a> = (&'a str, &'a str, Option<&'a str>, Option<u32>, Vec<String>);
        let shown: Vec<Shown> = tests.iter().map(|t| (t.group.as_str(), t.name.as_str(), t.file.as_deref(), t.line, t.target.clone())).collect();
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(shown, vec![
            ("taskproxy", "queues_wait", Some("services/src/services/runs.rs"), Some(5), s(&["-p", "taskproxy", "--lib"])),
            ("taskproxy", "ends_well", Some("services/src/services/runs/tests.rs"), Some(2), s(&["-p", "taskproxy", "--lib"])),
            ("taskproxy-native (bin taskproxy-native)", "starts", Some("native/src/main.rs"), Some(3), s(&["-p", "taskproxy-native", "--bin", "taskproxy-native"])),
            ("taskproxy-native (tests/programs)", "a_pty_opens", Some("native/tests/programs.rs"), Some(4), s(&["-p", "taskproxy-native", "--test", "programs"])),
        ]);
        assert_eq!(tests[0].suite, s(&["services", "runs", "tests"]));
    }

    /// A target whole runs with its flags; a module's tests and single tests by their exact names, in one run per
    /// target. (A module's path as libtest's filter ran every test with that text anywhere in its name: `tests::` ran
    /// every module's tests, so a run of three counted many more.)
    #[test]
    fn runs_name_their_targets_and_exactly_the_tests_chosen() {
        let dir = project();
        let tests = parse_list(dir.path(), LISTED, &metadata(dir.path()));
        assert_eq!(script(dir.path(), None), vec!["& cargo test --no-fail-fast"]);
        let filters = vec![
            Filter::Prefix(vec![tests[0].clone()], vec![String::from("services"), String::from("runs")]),
            Filter::Test(tests[1].clone()),
            Filter::Unit(vec![tests[2].clone()]),
        ];
        assert_eq!(script(dir.path(), Some(&filters)), vec![
            "& cargo test '-p' 'taskproxy' '--lib' --no-fail-fast -- --exact 'services::runs::tests::queues_wait' 'services::runs::tests::ends_well'",
            "& cargo test '-p' 'taskproxy-native' '--bin' 'taskproxy-native' --no-fail-fast",
        ]);
        // (Very many names are split over runs, each command line kept short enough for every system)
        let many: Vec<TestCase> = (0..400).map(|n| { let mut t = tests[0].clone(); t.run = format!("services::runs::tests::a_rather_long_test_name_{n}"); t }).collect();
        let lines = script(dir.path(), Some(&[Filter::Prefix(many, vec![String::from("services")])]));
        assert!(lines.len() > 1 && lines.iter().all(|l| l.len() < MOST_NAMES + 200), "{}", lines.len());
        assert_eq!(lines.iter().map(|l| l.matches("a_rather_long_test_name_").count()).sum::<usize>(), 400);
    }

    /// Cargo's `Running` lines are its error output and the tests' lines its output, so merged they can land in each
    /// other's midst: a binary's `Running` line before the end of the binary before it put the rest of that binary's
    /// tests in the wrong target (proxsh's library tests split between its lib and its bin, the bin's never run). Each
    /// binary's tests are its own block, listed or run, and each block goes with the `Running` line of its turn.
    #[test]
    fn a_running_line_amid_another_binarys_tests_names_the_next_block() {
        let dir = project();
        let listed = "     Running unittests src/lib.rs (target/debug/deps/taskproxy-0a1b2c3d)\nservices::runs::tests::queues_wait: test\n     Running unittests src/main.rs (target/debug/deps/taskproxy_native-99aa)\nservices::runs::tests::ends_well: test\n\n2 tests, 0 benchmarks\nstarts: test\n\n1 test, 0 benchmarks\n";
        let tests = parse_list(dir.path(), listed, &metadata(dir.path()));
        let groups: Vec<(&str, &str)> = tests.iter().map(|t| (t.group.as_str(), t.name.as_str())).collect();
        assert_eq!(groups, vec![
            ("taskproxy", "queues_wait"),
            ("taskproxy", "ends_well"),
            ("taskproxy-native (bin taskproxy-native)", "starts"),
        ]);
        let output = "     Running unittests src/lib.rs (target/debug/deps/taskproxy-0a1b2c3d)\n\nrunning 2 tests\ntest services::runs::tests::queues_wait ... ok\n     Running unittests src/main.rs (target/debug/deps/taskproxy_native-99aa)\ntest services::runs::tests::ends_well ... ok\n\ntest result: ok. 2 passed\n\nrunning 1 test\ntest starts ... ok\n\ntest result: ok. 1 passed\n";
        let found = outcomes(dir.path(), &tests, output);
        let ids: Vec<&str> = found.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, vec![tests[0].id.as_str(), tests[1].id.as_str(), tests[2].id.as_str()]);
    }

    /// libtest's lines give each test's result, by the binary it ran in; a failure keeps its output and where it panicked.
    #[test]
    fn a_runs_output_gives_each_tests_result_and_where_it_failed() {
        let dir = project();
        let tests = parse_list(dir.path(), LISTED, &metadata(dir.path()));
        let output = "\x1b[1m     Running\x1b[0m unittests src/lib.rs (target/debug/deps/taskproxy-0a1b2c3d)\r\n\r\nrunning 2 tests\r\ntest services::runs::tests::queues_wait ... \x1b[32mok\x1b[0m\r\ntest services::runs::tests::ends_well ... \x1b[31mFAILED\x1b[0m\r\n\r\nfailures:\r\n\r\n---- services::runs::tests::ends_well stdout ----\r\n\r\nthread 'services::runs::tests::ends_well' panicked at services/src/services/runs/tests.rs:2:20:\r\nassertion failed: ended\r\n\r\nfailures:\r\n    services::runs::tests::ends_well\r\n\r\ntest result: FAILED. 1 passed; 1 failed\r\n     Running unittests src/main.rs (target/debug/deps/taskproxy_native-99aa)\r\ntest starts ... ignored\r\n";
        let found = outcomes(dir.path(), &tests, output);
        assert_eq!(found.len(), 3);
        assert_eq!(found[1].id, tests[1].id);
        assert_eq!((found[0].id.as_str(), found[0].verdict), (tests[0].id.as_str(), Verdict::Passed));
        assert_eq!(found[1].verdict, Verdict::Failed);
        assert_eq!((found[1].file.as_deref(), found[1].line), (Some("services/src/services/runs/tests.rs"), Some(2)));
        assert!(found[1].message.as_deref().unwrap().contains("assertion failed: ended"));
        assert_eq!((found[2].id.as_str(), found[2].verdict), (tests[2].id.as_str(), Verdict::Skipped));
    }

    /// Every test that ran counts, as libtest's own totals do: one listed, one added since the tests were listed, and a
    /// doc-test, each binary's (before, only listed tests were read, so a run said fewer tests than ran).
    #[test]
    fn every_test_a_run_ran_is_read_listed_or_not() {
        let dir = project();
        let tests = parse_list(dir.path(), LISTED, &metadata(dir.path()));
        let output = "     Running unittests src/lib.rs (target/debug/deps/taskproxy-0a1b2c3d)\n\nrunning 2 tests\ntest services::runs::tests::queues_wait ... ok\ntest services::runs::tests::added_since ... FAILED\n\nfailures:\n\n---- services::runs::tests::added_since stdout ----\nthread 'x' panicked at services/src/services/runs.rs:9:5:\nnew\n\nfailures:\n    services::runs::tests::added_since\n\ntest result: FAILED. 1 passed; 1 failed; 0 ignored\n   Doc-tests taskproxy\n\nrunning 1 test\ntest services/src/lib.rs - x (line 3) ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored\n";
        let found = outcomes(dir.path(), &tests, output);
        let verdicts: Vec<(&str, Verdict)> = found.iter().map(|o| (o.id.as_str(), o.verdict)).collect();
        assert_eq!(verdicts, vec![
            (tests[0].id.as_str(), Verdict::Passed),
            ("cargo|taskproxy src/lib.rs|services > runs > tests > added_since", Verdict::Failed),
            ("cargo|doc-tests taskproxy|services/src/lib.rs - x (line 3)", Verdict::Passed),
        ]);
        assert_eq!((found[1].file.as_deref(), found[1].line), (Some("services/src/services/runs.rs"), Some(9)));
    }

    /// A repository like Fabric Media's: a workspace whose root is a crate, its members in folders (one left out of
    /// its default members), and a crate of its own in another folder; builds' manifests aren't projects.
    fn workspace() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for (path, text) in [
            ("Cargo.toml", "[package]\nname = \"media\"\n\n[workspace]\nmembers = [\".\", \"FabricFlac\", \"codecs/*\", \"e2e\"]\ndefault-members = [\".\", \"FabricFlac\", \"codecs/*\"]\n"),
            ("src/lib.rs", ""),
            ("FabricFlac/Cargo.toml", "[package]\nname = \"fabric_flac\"\n"),
            ("FabricFlac/src/lib.rs", "fn a() {}\n"),
            ("codecs/mp3/Cargo.toml", "[package]\nname = \"fabric_mp3\"\n"),
            ("e2e/Cargo.toml", "[package]\nname = \"media_e2e\"\n"),
            ("tools/sign/Cargo.toml", "[package]\nname = \"sign\"\n"),
            ("tools/sign/src/main.rs", "fn main() {}\n"),
            ("target/package/media-1/Cargo.toml", "[package]\nname = \"media\"\n"),
        ] {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            std::fs::write(root.join(path), text).unwrap();
        }
        dir
    }

    /// Every crate of a workspace is run and covered (`--workspace`: without it a workspace whose root is a crate ran
    /// and covered only that crate), but those its default members leave out; a Cargo project in a folder that's in
    /// no workspace is run and covered too, through its manifest, each project's commands after a line naming it; with
    /// all features chosen, each coverage run builds them all; what's measured is said.
    #[test]
    fn every_crate_of_each_cargo_project_is_run_and_covered() {
        let dir = workspace();
        let root = dir.path();
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(projects(root), vec![
            Project { dir: String::new(), workspace: true, packages: s(&["media", "fabric_flac", "fabric_mp3"]), left_out: s(&["media_e2e"]) },
            Project { dir: String::from("tools/sign"), workspace: false, packages: s(&["sign"]), left_out: Vec::new() },
        ]);
        assert_eq!(script(root, None), s(&[
            "Write-Host 'Cargo project: .'",
            "& cargo test --workspace --exclude 'media_e2e' --no-fail-fast",
            "Write-Host 'Cargo project: tools/sign'",
            "& cargo test '--manifest-path' 'tools/sign/Cargo.toml' --no-fail-fast",
        ]));
        let out = Path::new("/data/run");
        let at = |n: usize| q(&out.join(format!("cov-cargo-{n}.lcov")).to_string_lossy());
        assert_eq!(coverage_lines(root, out, true), vec![
            String::from("Write-Host 'Cargo project: .'"),
            format!("& cargo llvm-cov --workspace --exclude 'media_e2e' --all-features --no-fail-fast --lcov --output-path {}", at(0)),
            String::from("Write-Host 'Cargo project: tools/sign'"),
            format!("& cargo llvm-cov '--manifest-path' 'tools/sign/Cargo.toml' --all-features --no-fail-fast --lcov --output-path {}", at(1)),
        ]);
        assert!(!coverage_lines(root, out, false)[1].contains("--all-features"));
        assert_eq!(measured(root, false), s(&[
            "The root: 3 crates (media, fabric_flac, fabric_mp3), built with default features",
            "The root: left out, as its default members leave them out: media_e2e",
            "tools/sign: crate sign, built with default features",
        ]));
        assert!(measured(root, true)[0].ends_with("built with all features"));
        assert!(found(root));
    }

    /// A crate whose own Cargo config builds it for another target (Task Proxy's remote viewer, wasm32) is left out
    /// of lists, runs and coverage, and coverage says why: run from the root, Cargo never read that config and built it
    /// for this computer, which failed (2026-12-18). A target with a runner still runs, and a repository whose only
    /// crate builds for another target has no Cargo tests.
    #[test]
    fn a_crate_built_for_another_target_is_left_out() {
        let dir = workspace();
        let root = dir.path();
        let write = |path: &str, text: &str| {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            std::fs::write(root.join(path), text).unwrap();
        };
        write("viewer/Cargo.toml", "[package]\nname = \"viewer\"\n\n[workspace]\n");
        write("viewer/.cargo/config.toml", "[patch.crates-io]\nfabric_ui = { path = \"../ui\" }\n\n[build]\ntarget = \"wasm32-unknown-unknown\"\n");
        write("emulated/Cargo.toml", "[package]\nname = \"emulated\"\n\n[workspace]\n");
        write("emulated/.cargo/config", "[build]\ntarget = \"aarch64-unknown-linux-gnu\"\n\n[target.aarch64-unknown-linux-gnu]\nrunner = \"qemu-aarch64\"\n");
        let names: Vec<String> = projects(root).iter().map(|p| p.name().to_string()).collect();
        assert_eq!(names, [".", "emulated", "tools/sign"]);
        assert!(script(root, None).iter().all(|line| !line.contains("viewer")), "{:?}", script(root, None));
        assert!(coverage_lines(root, Path::new("/data/run"), false).iter().all(|line| !line.contains("viewer")));
        assert_eq!(measured(root, false).last().map(String::as_str), Some("viewer: left out, as its Cargo config builds it for wasm32-unknown-unknown, which can't run here"));

        let wasm = tempfile::tempdir().unwrap();
        std::fs::write(wasm.path().join("Cargo.toml"), "[package]\nname = \"viewer\"\n").unwrap();
        std::fs::create_dir_all(wasm.path().join(".cargo")).unwrap();
        std::fs::write(wasm.path().join(".cargo/config.toml"), "[build]\ntarget = [\"wasm32-unknown-unknown\"]\n").unwrap();
        assert!(!found(wasm.path()));
    }

    /// A root given with a trailing slash (as a project's saved folder can be) named its own Cargo project by its whole
    /// path, so the run's part was `Cargo (/home/…/repo)` and its tests' units and groups started with that path.
    #[test]
    fn the_roots_project_is_the_root_however_its_folder_is_written() {
        let dir = workspace();
        let slashed = PathBuf::from(format!("{}/", dir.path().to_string_lossy()));
        let names: Vec<String> = projects(&slashed).iter().map(|p| p.name().to_string()).collect();
        assert_eq!(names, projects(dir.path()).iter().map(|p| p.name().to_string()).collect::<Vec<_>>());
        assert_eq!(names[0], ".");
    }

    /// A project in a folder: its tests are listed with its manifest in their target and its folder in their unit and
    /// group, and a run's results are read by the line naming the project, a panic's place in its folder.
    #[test]
    fn a_cargo_project_in_a_folder_is_listed_and_read_as_its_own() {
        let dir = workspace();
        let root = dir.path();
        let project = projects(root).remove(1);
        let r = root.to_string_lossy().replace('\\', "/");
        let metadata = json!({ "packages": [{ "name": "sign", "targets": [{ "name": "sign", "kind": ["bin"], "src_path": format!("{r}/tools/sign/src/main.rs") }] }] });
        let listed = "     Running unittests src/main.rs (target/debug/deps/sign-11)\nsigns: test\n";
        let tests = parse_list_of(root, &project, listed, &metadata);
        assert_eq!(tests.len(), 1);
        assert_eq!((tests[0].unit.as_str(), tests[0].group.as_str(), tests[0].file.as_deref()), ("tools/sign: sign src/main.rs", "tools/sign: sign (bin sign)", Some("tools/sign/src/main.rs")));
        assert_eq!(tests[0].target, vec!["--manifest-path", "tools/sign/Cargo.toml", "-p", "sign", "--bin", "sign"]);
        assert_eq!(script(root, Some(&[Filter::Test(tests[0].clone())]))[0], "Write-Host 'Cargo project: tools/sign'");
        let output = "Cargo project: tools/sign\n     Running unittests src/main.rs (target/debug/deps/sign-11)\ntest signs ... FAILED\n\nfailures:\n\n---- signs stdout ----\nthread 'signs' panicked at src/main.rs:1:5:\nno key\n\nfailures:\n    signs\n";
        let found = outcomes(root, &tests, output);
        assert_eq!((found[0].id.as_str(), found[0].verdict), (tests[0].id.as_str(), Verdict::Failed));
        assert_eq!((found[0].file.as_deref(), found[0].line), (Some("tools/sign/src/main.rs"), Some(1)));
    }
}
