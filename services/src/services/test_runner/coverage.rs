//! Code coverage, from each framework's own standard tool, read from the standard reports they write: lcov (Cargo's
//! `cargo llvm-cov --lcov`, Vitest's `--coverage` with the lcov reporter), Cobertura XML (.NET's XPlat Code Coverage
//! through coverlet, pytest-cov's `--cov-report=xml`) and JaCoCo XML (Pester's CodeCoverage). Playwright measures none
//! itself: a project that already collects it (its config says so) has its own report read.
//!
//! A line is covered when it ran with every branch on it taken, partly covered when it ran but a branch on it didn't,
//! and uncovered when it never ran. Lines a report doesn't name (comments, blank lines) have no state. Each file's
//! lines are kept with the hash of its text then, so one changed since isn't coloured by what no longer fits it.

use super::{Framework, Lister, q, relative_to};
use crate::prelude::*;
use std::collections::BTreeMap;

/// A line's coverage. In this order, so the better of two reports of one line is the larger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineState {
    Uncovered,
    Partial,
    Covered,
}

impl LineState {
    /// The short word a file's lines are sent with.
    pub fn key(self) -> &'static str {
        match self {
            LineState::Covered => "c",
            LineState::Partial => "p",
            LineState::Uncovered => "u",
        }
    }
}

/// What a report says of one line: how often it ran, and how many of its branches were taken of how many.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hit {
    pub hits: u64,
    pub taken: u32,
    pub branches: u32,
}

impl Hit {
    pub fn state(self) -> LineState {
        if self.hits == 0 {
            LineState::Uncovered
        } else if self.taken < self.branches {
            LineState::Partial
        } else {
            LineState::Covered
        }
    }

    /// Both reports of one line together: the most it ran, and the most of its branches taken.
    fn merged(self, other: Hit) -> Hit {
        Hit { hits: self.hits.max(other.hits), taken: self.taken.max(other.taken), branches: self.branches.max(other.branches) }
    }
}

/// One report as read: each file as it names it (with its package, when it has them), and its lines; and the folders
/// its relative names are from, when it says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub files: Vec<(String, BTreeMap<u32, Hit>)>,
    pub sources: Vec<String>,
}

impl Report {
    /// The place in `files` of the file named `name`, added when it's new; `index` each file's place by its name (a
    /// report of thousands of files was looked through for each of its lines).
    fn file_at(&mut self, index: &mut HashMap<String, usize>, name: &str) -> usize {
        if let Some(at) = index.get(name) {
            return *at;
        }
        self.files.push((name.to_string(), BTreeMap::new()));
        index.insert(name.to_string(), self.files.len() - 1);
        self.files.len() - 1
    }

    fn add(&mut self, at: usize, line: u32, hit: Hit) {
        let lines = &mut self.files[at].1;
        let was = lines.get(&line).copied().unwrap_or_default();
        lines.insert(line, if lines.contains_key(&line) { was.merged(hit) } else { hit });
    }
}

/// An lcov tracefile: `SF:` starts a file, `DA:line,hits` a line, `BRDA:line,block,branch,taken` a branch (`-` or 0
/// not taken), `end_of_record` ends it. One file can have several records (generic code built into several crates
/// gives each its own): they're taken together, a line hit in any of them hit, and each branch (by its block and
/// number) taken when any of them took it.
pub fn parse_lcov(text: &str) -> Report {
    // (Each file's lines, by line: the most it ran, and each of its branches by block and number, taken or not)
    type Lines = BTreeMap<u32, (Option<u64>, BTreeMap<(String, String), bool>)>;
    let mut files: Vec<(String, Lines)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut at: Option<usize> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix("SF:") {
            let name = name.trim().to_string();
            at = Some(*index.entry(name.clone()).or_insert_with(|| {
                files.push((name, BTreeMap::new()));
                files.len() - 1
            }));
        } else if let Some(rest) = line.strip_prefix("DA:") {
            let Some(file) = at else { continue };
            let mut parts = rest.split(',');
            let (Some(Ok(n)), Some(hits)) = (parts.next().map(str::parse::<u32>), parts.next()) else { continue };
            // (Counts can be written as floats by some tools)
            let hits = hits.parse::<u64>().ok().or_else(|| hits.parse::<f64>().ok().map(|f| f.max(0.0) as u64)).unwrap_or(0);
            let was = &mut files[file].1.entry(n).or_default().0;
            *was = Some(was.unwrap_or(0).max(hits));
        } else if let Some(rest) = line.strip_prefix("BRDA:") {
            let Some(file) = at else { continue };
            let parts: Vec<&str> = rest.split(',').collect();
            let (Some(Ok(n)), Some(block), Some(branch), Some(taken)) = (parts.first().map(|p| p.parse::<u32>()), parts.get(1), parts.get(2), parts.get(3)) else { continue };
            let taken = *taken != "-" && taken.parse::<f64>().is_ok_and(|t| t > 0.0);
            let was = files[file].1.entry(n).or_default().1.entry((block.to_string(), branch.to_string())).or_default();
            *was |= taken;
        } else if line == "end_of_record" {
            at = None;
        }
    }
    let mut report = Report::default();
    for (name, lines) in files {
        // (A branch with no `DA` line isn't a line of its own)
        let lines: BTreeMap<u32, Hit> = lines.into_iter().filter_map(|(n, (hits, branches))| Some((n, Hit { hits: hits?, taken: branches.values().filter(|t| **t).count() as u32, branches: branches.len() as u32 }))).collect();
        report.files.push((name, lines));
    }
    report
}

/// `condition-coverage="50% (1/2)"`'s branches taken and all.
fn condition(text: &str) -> Option<(u32, u32)> {
    let inside = text.split('(').nth(1)?.split(')').next()?;
    let (taken, all) = inside.split_once('/')?;
    Some((taken.trim().parse().ok()?, all.trim().parse().ok()?))
}

/// A Cobertura report: each `class`'s `filename` and its own `lines` (not its methods', which repeat them), each
/// `line`'s `hits` and `condition-coverage`; `sources` the folders filenames are from.
pub fn parse_cobertura(text: &str) -> Result<Report, String> {
    let root = super::xml::parse(text)?;
    if root.name != "coverage" {
        return Err(String::from("It isn't a Cobertura report."));
    }
    let mut report = Report::default();
    let mut sources = Vec::new();
    root.descendants("source", &mut sources);
    report.sources = sources.iter().map(|s| s.text().trim().to_string()).filter(|s| !s.is_empty()).collect();
    let mut classes = Vec::new();
    root.descendants("class", &mut classes);
    let mut index = HashMap::new();
    for class in classes {
        let Some(name) = class.attr("filename") else { continue };
        let Some(lines) = class.child("lines") else { continue };
        let at = report.file_at(&mut index, name);
        for line in lines.elements().filter(|e| e.name == "line") {
            let Some(n) = line.attr("number").and_then(|n| n.parse::<u32>().ok()) else { continue };
            let hits = line.attr("hits").and_then(|h| h.parse::<f64>().ok()).map_or(0, |h| h.max(0.0) as u64);
            let (taken, branches) = if line.attr("branch") == Some("true") { line.attr("condition-coverage").and_then(condition).unwrap_or_default() } else { (0, 0) };
            report.add(at, n, Hit { hits, taken, branches });
        }
    }
    Ok(report)
}

/// A JaCoCo report: each `package`'s `sourcefile`s (named from the package's folder), each `line`'s instructions
/// and branches covered (`ci`, `cb`) and missed (`mi`, `mb`).
pub fn parse_jacoco(text: &str) -> Result<Report, String> {
    let root = super::xml::parse(text)?;
    if root.name != "report" {
        return Err(String::from("It isn't a JaCoCo report."));
    }
    let mut report = Report::default();
    let count = |e: &super::xml::Element, name: &str| e.attr(name).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let mut packages = Vec::new();
    root.descendants("package", &mut packages);
    let mut index = HashMap::new();
    for package in packages {
        let folder = package.attr("name").unwrap_or_default().replace('\\', "/");
        for file in package.elements().filter(|e| e.name == "sourcefile") {
            let name = file.attr("name").unwrap_or_default().replace('\\', "/");
            let path = if folder.is_empty() || name.contains('/') { name } else { format!("{}/{name}", folder.trim_end_matches('/')) };
            let mut at = None;
            for line in file.elements().filter(|e| e.name == "line") {
                let n = count(line, "nr");
                if n == 0 {
                    continue;
                }
                let (cb, mb) = (count(line, "cb"), count(line, "mb"));
                // (A file is one of the report's once it has a line, as before)
                let at = *at.get_or_insert_with(|| report.file_at(&mut index, &path));
                // (Counts as the report writes them, which can be any number: added, they could pass u32's end)
                report.add(at, n, Hit { hits: count(line, "ci") as u64, taken: cb, branches: cb.saturating_add(mb) });
            }
        }
    }
    Ok(report)
}

/// A report of any of the three, told by what it starts with.
pub fn parse_any(text: &str) -> Result<Report, String> {
    let start = text.trim_start_matches('\u{feff}').trim_start();
    if !start.starts_with('<') {
        return Ok(parse_lcov(text));
    }
    parse_cobertura(text).or_else(|_| parse_jacoco(text)).map_err(|_| String::from("The coverage report isn't lcov, Cobertura or JaCoCo."))
}

/// One file's coverage: its lines in each state (from 1), its branches taken of all, and its text's hash then.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileCoverage {
    /// From the project's root.
    pub path: String,
    /// The project in the repository it's part of: the folder of the manifest nearest it (`.` the root's own).
    pub group: String,
    pub covered: Vec<u32>,
    pub partial: Vec<u32>,
    pub uncovered: Vec<u32>,
    pub branches_hit: u32,
    pub branches: u32,
    /// `explorer::hash_of` its text when the report was read.
    pub hash: String,
}

impl FileCoverage {
    /// The lines that ran, of those the report names: covered or partly.
    pub fn hit(&self) -> usize {
        self.covered.len() + self.partial.len()
    }

    pub fn lines(&self) -> usize {
        self.hit() + self.uncovered.len()
    }

    /// The first line that never ran, else the first partly covered.
    pub fn first_missed(&self) -> Option<u32> {
        self.uncovered.first().or(self.partial.first()).copied()
    }

    /// Each line's state, in line order.
    pub fn states(&self) -> Vec<(u32, LineState)> {
        let mut all: Vec<(u32, LineState)> = self.covered.iter().map(|l| (*l, LineState::Covered)).chain(self.partial.iter().map(|l| (*l, LineState::Partial))).chain(self.uncovered.iter().map(|l| (*l, LineState::Uncovered))).collect();
        all.sort();
        all
    }
}

/// What's percent of `part` of `all` (None of nothing).
pub fn percent(part: usize, all: usize) -> Option<f64> {
    (all > 0).then(|| (part as f64 * 1000.0 / all as f64).round() / 10.0)
}

/// Finds a report's file names in the project at `root`: absolute, from one of its `sources`, from the root, else
/// the one file of the project's whose path ends with it. None for a file outside the project, or none found.
struct Resolver<'a> {
    root: &'a Path,
    files: Option<Vec<String>>,
}

impl Resolver<'_> {
    fn inside(&self, path: &Path) -> Option<String> {
        if !path.is_file() {
            return None;
        }
        let within = |root: &Path, path: &Path| {
            let rel = relative_to(root, &path.to_string_lossy());
            (!Path::new(&rel).is_absolute() && !rel.starts_with("../") && root.join(&rel).is_file()).then_some(rel)
        };
        // (A project opened through a link: the report names the folders it links to)
        within(self.root, path).or_else(|| within(&std::fs::canonicalize(self.root).ok()?, &std::fs::canonicalize(path).ok()?))
    }

    fn resolve(&mut self, name: &str, sources: &[String]) -> Option<String> {
        let name = name.trim().trim_start_matches("file://").replace('\\', "/");
        if Path::new(&name).is_absolute() {
            return self.inside(Path::new(&name));
        }
        for source in sources {
            if let Some(found) = self.inside(&Path::new(source).join(&name)) {
                return Some(found);
            }
        }
        let bare = name.trim_start_matches("./");
        if let Some(found) = self.inside(&self.root.join(bare)) {
            return Some(found);
        }
        let root = self.root;
        let files = self.files.get_or_insert_with(|| {
            ignore::WalkBuilder::new(root).hidden(false).filter_entry(|e| e.file_name() != ".git").build().flatten().filter(|e| e.file_type().is_some_and(|t| t.is_file())).map(|e| relative_to(root, &e.path().to_string_lossy())).collect()
        });
        let tail = format!("/{bare}");
        let mut found = files.iter().filter(|f| f.ends_with(&tail));
        match (found.next(), found.next()) {
            (Some(one), None) => Some(one.clone()),
            _ => None,
        }
    }
}

/// Files whose presence makes a folder a project of its own.
const MANIFESTS: &[&str] = &["Cargo.toml", "package.json", "pyproject.toml", "setup.py"];
const PROJECT_FILES: &[&str] = &["csproj", "fsproj", "vbproj"];

/// The project `path` (from `root`) is part of: the folder of the nearest manifest above it, `.` for the root's.
fn group_of(root: &Path, path: &str, seen: &mut HashMap<String, bool>) -> String {
    let mut dir = Path::new(path).parent();
    while let Some(d) = dir {
        let key = d.to_string_lossy().replace('\\', "/");
        if key.is_empty() {
            break;
        }
        let is_project = *seen.entry(key.clone()).or_insert_with(|| {
            let full = root.join(d);
            MANIFESTS.iter().any(|m| full.join(m).is_file())
                || std::fs::read_dir(&full).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| PROJECT_FILES.contains(&x.to_string_lossy().as_ref())))
        });
        if is_project {
            return key;
        }
        dir = d.parent();
    }
    String::from(".")
}

/// The project's files that `reports` cover, each once (reports of one file together), in path order.
pub fn files_of(root: &Path, reports: &[Report]) -> Vec<FileCoverage> {
    let mut resolver = Resolver { root, files: None };
    let mut by: BTreeMap<String, BTreeMap<u32, Hit>> = BTreeMap::new();
    for report in reports {
        for (name, lines) in &report.files {
            let Some(path) = resolver.resolve(name, &report.sources) else { continue };
            let merged = by.entry(path).or_default();
            for (&n, &hit) in lines {
                let was = merged.get(&n).copied();
                merged.insert(n, was.map_or(hit, |w| w.merged(hit)));
            }
        }
    }
    let mut groups = HashMap::new();
    by.into_iter()
        .map(|(path, lines)| {
            let mut file = FileCoverage { group: group_of(root, &path, &mut groups), hash: std::fs::read(root.join(&path)).map(|b| crate::services::explorer::hash_of(&b)).unwrap_or_default(), path, ..FileCoverage::default() };
            for (n, hit) in lines {
                file.branches = file.branches.saturating_add(hit.branches);
                file.branches_hit = file.branches_hit.saturating_add(hit.taken.min(hit.branches));
                match hit.state() {
                    LineState::Covered => file.covered.push(n),
                    LineState::Partial => file.partial.push(n),
                    LineState::Uncovered => file.uncovered.push(n),
                }
            }
            file
        })
        .collect()
}

// ---- Collecting it ----

/// Whether a framework's coverage can be collected here: ready, a tool or package missing (what, and the command
/// installing it), or not available for it at all (why).
#[derive(Clone, Debug, PartialEq)]
pub enum Tool {
    Ready,
    Missing { what: String, install: String },
    Unavailable(String),
}

/// The configs Playwright reads.
const PLAYWRIGHT_CONFIGS: &[&str] = &["playwright.config.ts", "playwright.config.js", "playwright.config.mts", "playwright.config.mjs", "playwright.config.cjs"];

/// Whether the project at `root` already collects coverage of its Playwright tests: its config says so (Istanbul,
/// monocart-reporter and the like are set up there).
pub fn playwright_collects(root: &Path) -> bool {
    PLAYWRIGHT_CONFIGS.iter().any(|c| std::fs::read_to_string(root.join(c)).is_ok_and(|t| t.to_lowercase().contains("coverage")))
}

/// Python as the project at `root` runs it: its virtual environment's, else the one on the PATH.
fn python(root: &Path) -> String {
    for venv in [".venv", "venv"] {
        for path in ["bin/python", "Scripts/python.exe"] {
            if root.join(venv).join(path).is_file() {
                return format!("./{venv}/{path}");
            }
        }
    }
    String::from("python")
}

/// Whether `framework`'s coverage can be collected in the project `lister` lists in (checking for a program runs
/// a command).
pub fn tool_for(lister: &Lister, framework: Framework) -> Tool {
    let root = lister.root;
    match framework {
        Framework::Cargo => {
            let said = lister.command("if (Get-Command cargo-llvm-cov -ErrorAction SilentlyContinue) { 'ready' } else { 'missing' }");
            match said {
                Ok(out) if out.contains("ready") => Tool::Ready,
                Ok(_) => Tool::Missing { what: String::from("cargo-llvm-cov isn't installed. Cargo's coverage comes from it (with Rust's llvm-tools)."), install: String::from("rustup component add llvm-tools-preview\ncargo install cargo-llvm-cov") },
                Err(err) => Tool::Unavailable(format!("cargo-llvm-cov couldn't be looked for: {err}")),
            }
        }
        Framework::Dotnet => super::dotnet::coverage_tool(lister),
        Framework::Vitest => {
            if super::js::has_package(root, "@vitest/coverage-v8") || super::js::has_package(root, "@vitest/coverage-istanbul") {
                Tool::Ready
            } else {
                Tool::Missing { what: String::from("@vitest/coverage-v8 isn't in the project's packages. Vitest's coverage comes from it."), install: String::from("& npm install --save-dev @vitest/coverage-v8") }
            }
        }
        Framework::Playwright => {
            if playwright_collects(root) {
                Tool::Ready
            } else {
                Tool::Unavailable(String::from("Playwright doesn't measure coverage itself, and this project's config doesn't collect it (as an Istanbul or monocart-reporter set-up would), so its tests have none."))
            }
        }
        Framework::Pytest => {
            let python = python(root);
            let said = lister.command(&format!("& {} -c 'import pytest_cov' 2>$null; if ($LASTEXITCODE -eq 0) {{ 'ready' }} else {{ 'missing' }}", q(&python)));
            match said {
                Ok(out) if out.contains("ready") => Tool::Ready,
                Ok(_) => Tool::Missing { what: String::from("pytest-cov isn't installed for the project's Python. pytest's coverage comes from it."), install: format!("& {} -m pip install pytest-cov", q(&python)) },
                Err(err) => Tool::Unavailable(format!("pytest-cov couldn't be looked for: {err}")),
            }
        }
        // (Pester's own CodeCoverage)
        Framework::Pester => Tool::Ready,
    }
}

/// The report a coverage run of `framework` writes in `dir`, by name (Cargo's, Vitest's folder's, pytest's, Pester's).
pub fn report_name(framework: Framework) -> &'static str {
    match framework {
        Framework::Cargo => "cov-cargo.lcov",
        Framework::Dotnet => "coverage.cobertura.xml",
        Framework::Vitest => "cov-vitest",
        Framework::Playwright => "cov-playwright",
        Framework::Pytest => "cov-pytest.xml",
        Framework::Pester => "cov-pester.xml",
    }
}

/// How a coverage run is made: Cargo's crates built with all their features (each project's choice, kept in its data
/// as `ALL_FEATURES_KEY`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settings {
    pub all_features: bool,
}

/// The project's data key choosing Cargo's coverage runs with all features.
pub const ALL_FEATURES_KEY: &str = "_testsCoverageAllFeatures";

/// What a `dotnet test` adds to collect coverage (Cobertura, by coverlet).
pub const DOTNET_COLLECT: &str = " --collect 'XPlat Code Coverage'";

/// What `vitest run` adds to collect coverage as lcov in `dir`.
pub fn vitest_args(dir: &Path) -> String {
    format!(" --coverage.enabled=true --coverage.reporter=lcov --coverage.reportsDirectory={}", q(&dir.join(report_name(Framework::Vitest)).to_string_lossy()))
}

/// What `pytest` adds to collect coverage, with branches, as Cobertura XML in `dir`.
pub fn pytest_args(dir: &Path) -> String {
    format!(" --cov --cov-branch --cov-report=xml:{}", q(&dir.join(report_name(Framework::Pytest)).to_string_lossy()))
}

/// What Pester's configuration adds to collect coverage of the project at `root`'s scripts as JaCoCo in `dir`.
pub fn pester_lines(root: &Path, dir: &Path) -> Vec<String> {
    vec![
        String::from("$c.CodeCoverage.Enabled = $true"),
        format!("$c.CodeCoverage.Path = @({})", q(&root.to_string_lossy())),
        String::from("$c.CodeCoverage.OutputFormat = 'JaCoCo'"),
        format!("$c.CodeCoverage.OutputPath = {}", q(&dir.join(report_name(Framework::Pester)).to_string_lossy())),
    ]
}

/// `lines` (a whole run of `framework`'s tests in the project at `root`, reports written in `dir`) collecting coverage
/// as well, each framework with its own tool, made as `settings` say (`listed`: the .NET listing's targets).
pub fn with_coverage(root: &Path, framework: Framework, lines: Vec<String>, dir: &Path, settings: Settings, listed: &[String]) -> Vec<String> {
    match framework {
        Framework::Cargo => super::cargo::coverage_lines(root, dir, settings.all_features),
        // (Each test project with its runner's tool: coverlet.collector under VSTest, Microsoft's or coverlet's MTP
        // extension under Microsoft.Testing.Platform)
        Framework::Dotnet => super::dotnet::script(root, None, dir, true, listed),
        Framework::Vitest => lines.into_iter().map(|l| if l.starts_with("& npx vitest run") { l.replacen("& npx vitest run", &format!("& npx vitest run{}", vitest_args(dir)), 1) } else { l }).collect(),
        // (The project collects it itself, as its config says)
        Framework::Playwright => lines,
        Framework::Pytest => lines.into_iter().map(|l| if l.starts_with("& ") && l.contains("--junitxml=") { format!("{l}{}", pytest_args(dir)) } else { l }).collect(),
        Framework::Pester => {
            let mut out = Vec::new();
            for l in lines {
                if l.starts_with("$r = Invoke-Pester") {
                    out.extend(pester_lines(root, dir));
                }
                out.push(l);
            }
            out
        }
    }
}

/// Every Cobertura report .NET's coverage tools write in `dir` and its folders (`coverage.cobertura….xml`).
fn cobertura_in(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        // (A folder of its own, never one a link names: a link to a folder it's in was followed round)
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            cobertura_in(&path, out);
        } else if name.starts_with("coverage.cobertura") && name.ends_with(".xml") {
            out.push(path);
        }
    }
    out.sort();
}

/// The reports a coverage run of `framework` in the project at `root` wrote (in `dir`, or a Playwright project's own
/// written since `since`), read; or why there are none (`solutions`: the .NET ones chosen there).
pub fn reports_of(root: &Path, framework: Framework, dir: &Path, since: std::time::SystemTime, solutions: &[String]) -> Result<Vec<Report>, String> {
    let mut paths = Vec::new();
    match framework {
        // (One for each Cargo project)
        Framework::Cargo => {
            let mut found: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("cov-cargo") && n.to_string_lossy().ends_with(".lcov"))).collect();
            found.sort();
            paths.extend(found);
        }
        Framework::Pytest | Framework::Pester => paths.push(dir.join(report_name(framework))),
        // (Each `dotnet test`'s in a folder of its own under its results folder: coverlet's `coverage.cobertura.xml`,
        // coverlet's MTP extension's `coverage.cobertura.<time>.xml`)
        Framework::Dotnet => cobertura_in(dir, &mut paths),
        Framework::Vitest => paths.push(dir.join(report_name(framework)).join("lcov.info")),
        Framework::Playwright => {
            for name in ["coverage/lcov.info", "coverage/cobertura-coverage.xml", "coverage/cobertura.xml"] {
                let path = root.join(name);
                if std::fs::metadata(&path).and_then(|m| m.modified()).is_ok_and(|at| at >= since) {
                    paths.push(path);
                }
            }
        }
    }
    let reports: Vec<Report> = paths.iter().filter_map(|p| std::fs::read_to_string(p).ok()).filter_map(|t| parse_any(&t).ok()).collect();
    if reports.is_empty() {
        // (Tests whose coverage tool isn't installed run all the same, and write none)
        if framework == Framework::Dotnet
            && super::dotnet::outside::wasnt_installed(dir)
            && let Some(why) = super::dotnet::cant_collect(root, solutions)
        {
            return Err(why);
        }
        return Err(format!("{}'s run wrote no coverage report: see its output in the Tests terminal.", framework.label()));
    }
    Ok(reports)
}

/// What a coverage run of `framework` in the project at `root` measures, in words: which crates, projects or files,
/// and how they're built (`solutions`: the .NET ones chosen there).
pub fn measured(root: &Path, framework: Framework, settings: Settings, solutions: &[String]) -> Vec<String> {
    match framework {
        Framework::Cargo => super::cargo::measured(root, settings.all_features),
        Framework::Dotnet => super::dotnet::measured(root, solutions),
        Framework::Vitest => vec![if super::js::vitest_workspace(root) { String::from("Every project of the Vitest workspace, from the root") } else { String::from("The files the tests load, from the root") }],
        Framework::Playwright => vec![String::from("What the project's own coverage set-up collects")],
        Framework::Pytest => vec![String::from("Every Python file under the root (--cov), with branches")],
        Framework::Pester => vec![String::from("Every script under the root")],
    }
}

// ---- What's kept ----

/// One framework's coverage from the latest run that collected it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameworkCoverage {
    pub at: u64,
    pub files: Vec<FileCoverage>,
    /// What the run measured, in words (`measured`).
    #[serde(default)]
    pub measured: Vec<String>,
    /// Each repository's own latest run that collected it (`""` a project that is one, or holds none): `at` and
    /// `measured` are of coverage kept before these were.
    #[serde(default)]
    pub repos: BTreeMap<String, RepoMeasured>,
}

/// When a repository's coverage was collected, and what the run measured there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoMeasured {
    pub at: u64,
    pub measured: Vec<String>,
}

/// A project's coverage: each framework's latest, and why a framework's last coverage run gave none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageKept {
    #[serde(default)]
    pub frameworks: BTreeMap<Framework, FrameworkCoverage>,
    /// Why a framework's last coverage run gave none, by repository.
    #[serde(default)]
    pub failed: BTreeMap<Framework, BTreeMap<String, String>>,
}

/// A summary of `files`: lines, those hit, each state's count, branches and those taken.
fn summary(name: &str, files: &[&FileCoverage]) -> Value {
    let (mut covered, mut partial, mut uncovered, mut branches, mut taken) = (0, 0, 0, 0u64, 0u64);
    for f in files {
        covered += f.covered.len();
        partial += f.partial.len();
        uncovered += f.uncovered.len();
        branches += f.branches as u64;
        taken += f.branches_hit as u64;
    }
    let lines = covered + partial + uncovered;
    serde_json::json!({
        "name": name,
        "files": files.len(),
        "lines": lines,
        "covered": covered,
        "partial": partial,
        "uncovered": uncovered,
        "linePct": percent(covered + partial, lines),
        "branches": branches,
        "branchesHit": taken,
        // (lcov from cargo-llvm-cov has branches only when asked for, on a nightly compiler: none means none measured,
        // not none missed)
        "branchesMeasured": branches > 0,
        "branchPct": percent(taken as usize, branches as usize),
    })
}

impl CoverageKept {
    /// Each framework's coverage as the Coverage tab shows it: its time, a summary of all and of each project in the
    /// repository, and its files with their counts and first line missed.
    /// Keeps what a run of `framework` in the repository `repo` gave: its files in place of that repository's last
    /// (the others' stay: 2026-12-30, a run of one repository, or one whose neighbour gave no report, lost them), or
    /// why it gave none, its last coverage kept.
    pub fn record(&mut self, framework: Framework, repo: &str, at: u64, found: Result<(Vec<FileCoverage>, Vec<String>), String>) {
        match found {
            Err(err) => {
                self.failed.entry(framework).or_default().insert(repo.to_string(), err);
            }
            Ok((files, measured)) => {
                if let Some(failed) = self.failed.get_mut(&framework) {
                    failed.remove(repo);
                }
                let kept = self.frameworks.entry(framework).or_insert_with(|| FrameworkCoverage { at, ..FrameworkCoverage::default() });
                // (A project that was one repository and holds several now, or the other way: nothing of it stands)
                if repo.is_empty() || kept.repos.contains_key("") {
                    *kept = FrameworkCoverage { at, ..FrameworkCoverage::default() };
                }
                kept.files.retain(|f| super::repos::within(repo, &f.path).is_none());
                kept.files.extend(files);
                kept.repos.insert(repo.to_string(), RepoMeasured { at, measured });
            }
        }
    }

    /// What the Coverage tab shows of the repositories in `scope`.
    pub fn view(&self, scope: &[String]) -> Value {
        let shown = |f: &&FileCoverage| scope.iter().any(|r| super::repos::within(r, &f.path).is_some());
        let named = |repo: &str, text: &str| if repo.is_empty() { text.to_string() } else { format!("{repo}: {text}") };
        let frameworks: Vec<Value> = self
            .frameworks
            .iter()
            .filter_map(|(framework, cov)| {
                let all: Vec<&FileCoverage> = cov.files.iter().filter(shown).collect();
                let runs: Vec<(&String, &RepoMeasured)> = cov.repos.iter().filter(|(r, _)| scope.contains(r)).collect();
                if all.is_empty() && runs.is_empty() {
                    return None;
                }
                let at = runs.iter().map(|(_, r)| r.at).max().unwrap_or(cov.at);
                let measured: Vec<String> = if cov.repos.is_empty() { cov.measured.clone() } else { runs.iter().flat_map(|(repo, r)| r.measured.iter().map(|m| named(repo, m))).collect() };
                let mut names: Vec<&str> = all.iter().map(|f| f.group.as_str()).collect();
                names.sort();
                names.dedup();
                let groups: Vec<Value> = names.iter().map(|g| summary(g, &all.iter().copied().filter(|f| f.group == *g).collect::<Vec<_>>())).collect();
                let files: Vec<Value> = all
                    .iter()
                    .map(|f| {
                        serde_json::json!({
                            "path": f.path,
                            "group": f.group,
                            "covered": f.covered.len(),
                            "partial": f.partial.len(),
                            "uncovered": f.uncovered.len(),
                            "pct": percent(f.hit(), f.lines()),
                            "branchPct": percent(f.branches_hit as usize, f.branches as usize),
                            "firstMissed": f.first_missed(),
                        })
                    })
                    .collect();
                Some(serde_json::json!({ "framework": framework, "label": framework.label(), "at": at, "total": summary(framework.label(), &all), "groups": groups, "files": files, "measured": measured }))
            })
            .collect();
        let errors: Vec<Value> = self
            .failed
            .iter()
            .filter_map(|(f, failed)| {
                let said: Vec<String> = failed.iter().filter(|(r, _)| scope.contains(r)).map(|(r, e)| named(r, e)).collect();
                (!said.is_empty()).then(|| serde_json::json!({ "framework": f, "label": f.label(), "error": said.join("\n") }))
            })
            .collect();
        serde_json::json!({ "frameworks": frameworks, "errors": errors })
    }

    /// The lines of the file at `path` (from the project's root) with coverage from a run of its text as it is now
    /// (`hash`), every framework's together: each line once, at its best state.
    pub fn lines_of(&self, path: &str, hash: &str) -> Vec<(u32, LineState)> {
        let mut by: BTreeMap<u32, LineState> = BTreeMap::new();
        for cov in self.frameworks.values() {
            for file in cov.files.iter().filter(|f| f.path == path && f.hash == hash) {
                for (n, state) in file.states() {
                    let e = by.entry(n).or_insert(state);
                    *e = (*e).max(state);
                }
            }
        }
        by.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LCOV: &str = "TN:\nSF:/repo/src/cart.rs\nFN:3,add\nDA:3,4\nDA:4,4\nBRDA:4,0,0,3\nBRDA:4,0,1,0\nDA:5,0\nDA:7,2\nBRDA:7,0,0,1\nBRDA:7,0,1,-\nBRDA:7,1,0,1\nBRF:4\nBRH:2\nend_of_record\nSF:src/other.rs\nDA:1,1\nend_of_record\n";

    /// lcov: a line hit with a branch not taken (0 or `-`) is partly covered; one hit with none missed is covered;
    /// one never hit is uncovered.
    #[test]
    fn lcov_lines_and_branches_are_read() {
        let report = parse_lcov(LCOV);
        assert_eq!(report.files.len(), 2);
        let (name, lines) = &report.files[0];
        assert_eq!(name, "/repo/src/cart.rs");
        let states: Vec<(u32, LineState)> = lines.iter().map(|(n, h)| (*n, h.state())).collect();
        assert_eq!(states, vec![(3, LineState::Covered), (4, LineState::Partial), (5, LineState::Uncovered), (7, LineState::Partial)]);
        assert_eq!((lines[&7].taken, lines[&7].branches), (2, 3));
        assert_eq!(report.files[1].0, "src/other.rs");
    }

    const COBERTURA: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE coverage SYSTEM "http://cobertura.sourceforge.net/xml/coverage-04.dtd">
<coverage line-rate="0.75" branch-rate="0.5" version="1.9">
  <sources><source>/repo/src</source></sources>
  <packages><package name="Shop">
    <classes><class name="Shop.Cart" filename="Shop/Cart.cs" line-rate="0.75">
      <methods><method name="Add"><lines><line number="10" hits="1" branch="false"/></lines></method></methods>
      <lines>
        <line number="10" hits="1" branch="false"/>
        <line number="11" hits="3" branch="true" condition-coverage="50% (1/2)"/>
        <line number="12" hits="0" branch="false"/>
        <line number="14" hits="2" branch="true" condition-coverage="100% (2/2)"/>
      </lines>
    </class></classes>
  </package></packages>
</coverage>"#;

    /// Several classes of one file, another file's between them, are one file of the report, their lines together.
    #[test]
    fn classes_of_one_file_are_one_file_with_their_lines_together() {
        let text = r#"<coverage><packages><package><classes>
            <class filename="a.cs"><lines><line number="1" hits="0"/></lines></class>
            <class filename="b.cs"><lines><line number="1" hits="1"/></lines></class>
            <class filename="a.cs"><lines><line number="1" hits="2"/><line number="2" hits="0"/></lines></class>
        </classes></package></packages></coverage>"#;
        let report = parse_cobertura(text).unwrap();
        let names: Vec<&str> = report.files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["a.cs", "b.cs"]);
        let hits: Vec<(u32, u64)> = report.files[0].1.iter().map(|(n, h)| (*n, h.hits)).collect();
        assert_eq!(hits, vec![(1, 2), (2, 0)]);
    }

    /// Cobertura: each class's own lines (its methods' repeat them), `condition-coverage` saying its branches.
    #[test]
    fn cobertura_lines_and_branches_are_read() {
        let report = parse_any(COBERTURA).unwrap();
        assert_eq!(report.sources, vec![String::from("/repo/src")]);
        let (name, lines) = &report.files[0];
        assert_eq!(name, "Shop/Cart.cs");
        let states: Vec<(u32, LineState)> = lines.iter().map(|(n, h)| (*n, h.state())).collect();
        assert_eq!(states, vec![(10, LineState::Covered), (11, LineState::Partial), (12, LineState::Uncovered), (14, LineState::Covered)]);
        assert_eq!((lines[&11].taken, lines[&11].branches, lines[&10].hits), (1, 2, 1));
    }

    const JACOCO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no"?>
<!DOCTYPE report PUBLIC "-//JACOCO//DTD Report 1.1//EN" "report.dtd">
<report name="Pester">
  <package name="PowerShell">
    <class name="PowerShell/Build" sourcefilename="Build.ps1"><method name="&lt;script&gt;" line="1"/></class>
    <sourcefile name="Build.ps1">
      <line nr="2" mi="0" ci="3" mb="0" cb="0"/>
      <line nr="3" mi="0" ci="1" mb="1" cb="1"/>
      <line nr="5" mi="2" ci="0" mb="0" cb="0"/>
    </sourcefile>
  </package>
</report>"#;

    /// JaCoCo: a line's instructions covered say it ran, its branches missed that it's partly covered; its file is
    /// named from its package's folder.
    #[test]
    fn jacoco_lines_and_branches_are_read() {
        let report = parse_any(JACOCO).unwrap();
        let (name, lines) = &report.files[0];
        assert_eq!(name, "PowerShell/Build.ps1");
        let states: Vec<(u32, LineState)> = lines.iter().map(|(n, h)| (*n, h.state())).collect();
        assert_eq!(states, vec![(2, LineState::Covered), (3, LineState::Partial), (5, LineState::Uncovered)]);
        assert!(parse_any("<testsuites/>").is_err());
    }

    /// A report's names are found in the project: absolute inside it, from a source folder, from the root, or by the
    /// end of a path; files outside it are left out; reports of one file are taken together at each line's best;
    /// each file is put in the project (manifest folder) it's part of, with its text's hash.
    #[test]
    fn reports_are_placed_in_the_projects_files_and_summed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        for (path, text) in [("Cargo.toml", ""), ("services/Cargo.toml", ""), ("services/src/cart.rs", "a\nb\nc\n"), ("src/Shop/Cart.cs", "x"), ("PowerShell/Build.ps1", "y")] {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            std::fs::write(root.join(path), text).unwrap();
        }
        let base = root.to_string_lossy().replace('\\', "/");
        let lcov = parse_lcov(&format!("SF:{base}/services/src/cart.rs\nDA:1,1\nDA:2,0\nend_of_record\nSF:/elsewhere/lib.rs\nDA:1,1\nend_of_record\n"));
        let again = parse_lcov("SF:services/src/cart.rs\nDA:2,5\nDA:3,0\nend_of_record\n");
        let cobertura = parse_any(&COBERTURA.replace("/repo/src", &format!("{base}/src"))).unwrap();
        let jacoco = parse_any(JACOCO).unwrap();
        let files = files_of(&root, &[lcov, again, cobertura, jacoco]);
        let shown: Vec<(&str, &str, usize, usize, usize)> = files.iter().map(|f| (f.path.as_str(), f.group.as_str(), f.covered.len(), f.partial.len(), f.uncovered.len())).collect();
        assert_eq!(shown, vec![("PowerShell/Build.ps1", ".", 1, 1, 1), ("services/src/cart.rs", "services", 2, 0, 1), ("src/Shop/Cart.cs", ".", 2, 1, 1)]);
        assert_eq!(files[1].hash, crate::services::explorer::hash_of(b"a\nb\nc\n"));
        assert_eq!((files[2].branches_hit, files[2].branches, files[2].first_missed()), (3, 4, Some(12)));
        assert_eq!(files[0].states(), vec![(2, LineState::Covered), (3, LineState::Partial), (5, LineState::Uncovered)]);
    }

    /// A report's branch counts, which can be any number, are added without passing a count's end: a JaCoCo line of
    /// `u32::MAX` branches covered and one missed, or lines whose branches together are past it, panicked (and were
    /// wrong once built for release, where the sum wrapped).
    #[test]
    fn branch_counts_too_large_to_add_saturate() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.ps1"), "x\ny\n").unwrap();
        let max = u32::MAX;
        let jacoco = format!(r#"<report name="r"><package name="src"><sourcefile name="a.ps1"><line nr="1" mi="0" ci="1" mb="1" cb="{max}"/><line nr="2" mi="0" ci="1" mb="0" cb="{max}"/></sourcefile></package></report>"#);
        let report = parse_jacoco(&jacoco).unwrap();
        assert_eq!(report.files[0].1[&1].branches, max);
        let files = files_of(&root, &[report]);
        assert_eq!((files[0].branches, files[0].branches_hit), (max, max));
    }

    /// A results folder holding a link to a folder it's in is read once: the link was followed round to the system's
    /// limit, each report read again at every turn.
    #[cfg(unix)]
    #[test]
    fn a_link_in_the_results_folder_to_a_folder_above_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        std::fs::create_dir_all(out.join("dotnet-0")).unwrap();
        std::fs::write(out.join("dotnet-0/coverage.cobertura.xml"), "<coverage/>").unwrap();
        std::os::unix::fs::symlink(&out, out.join("dotnet-0/loop")).unwrap();
        let mut found = Vec::new();
        cobertura_in(&out, &mut found);
        assert_eq!(found, vec![out.join("dotnet-0/coverage.cobertura.xml")]);
    }

    /// The view sums each framework's files and each project's; a file's lines come only from a run of its text as it
    /// is, every framework's together at each line's best.
    #[test]
    fn coverage_is_summed_and_a_files_lines_come_from_its_text_as_it_is() {
        let file = |path: &str, group: &str, covered: Vec<u32>, partial: Vec<u32>, uncovered: Vec<u32>, hash: &str| FileCoverage { path: path.into(), group: group.into(), covered, partial, uncovered, branches_hit: 1, branches: 4, hash: hash.into() };
        let mut kept = CoverageKept::default();
        kept.frameworks.insert(Framework::Vitest, FrameworkCoverage { at: 5, repos: BTreeMap::new(), measured: Vec::new(), files: vec![file("src/a.ts", ".", vec![1, 2, 3], vec![4], vec![5, 6], "h1"), file("lib/b.ts", "lib", vec![1], vec![], vec![], "h2")] });
        kept.frameworks.insert(Framework::Playwright, FrameworkCoverage { at: 6, repos: BTreeMap::new(), measured: Vec::new(), files: vec![file("src/a.ts", ".", vec![5], vec![], vec![], "h1")] });
        let view = kept.view(&[String::new()]);
        let vitest = &view["frameworks"][0];
        assert_eq!((vitest["label"].as_str(), vitest["total"]["lines"].as_u64(), vitest["total"]["linePct"].as_f64()), (Some("Vitest"), Some(7), Some(71.4)));
        assert_eq!((vitest["total"]["branchPct"].as_f64(), vitest["groups"].as_array().unwrap().len()), (Some(25.0), 2));
        assert_eq!((vitest["files"][0]["path"].as_str(), vitest["files"][0]["firstMissed"].as_u64(), vitest["files"][0]["pct"].as_f64()), (Some("src/a.ts"), Some(5), Some(66.7)));
        let lines = kept.lines_of("src/a.ts", "h1");
        assert_eq!(lines, vec![(1, LineState::Covered), (2, LineState::Covered), (3, LineState::Covered), (4, LineState::Partial), (5, LineState::Covered), (6, LineState::Uncovered)]);
        assert!(kept.lines_of("src/a.ts", "changed since").is_empty(), "a file changed since isn't coloured by what no longer fits it");
        assert_eq!(percent(0, 0), None);
    }

    /// A whole run collects coverage with each framework's own tool, its report written in the run's folder.
    #[test]
    fn each_frameworks_run_collects_coverage_with_its_own_tool() {
        let (root, dir) = (Path::new("/repo"), Path::new("/data/run"));
        let at = |name: &str| q(&dir.join(name).to_string_lossy());
        let none = Settings::default();
        let cargo = with_coverage(root, Framework::Cargo, super::super::cargo::script(root, None), dir, none, &[]);
        assert_eq!(cargo, vec![format!("& cargo llvm-cov --no-fail-fast --lcov --output-path {}", at("cov-cargo-0.lcov"))]);
        let vitest = with_coverage(root, Framework::Vitest, super::super::js::vitest_script(None, dir), dir, none, &[]).join("\n");
        assert!(vitest.contains(&format!("\n& npx vitest run --coverage.enabled=true --coverage.reporter=lcov --coverage.reportsDirectory={} --reporter=default", at("cov-vitest"))), "{vitest}");
        let pytest = with_coverage(root, Framework::Pytest, super::super::pytest::script(root, None, dir), dir, none, &[]).join("\n");
        assert!(pytest.ends_with(&format!(" --cov --cov-branch --cov-report=xml:{}", at("cov-pytest.xml"))), "{pytest}");
        let pester = with_coverage(root, Framework::Pester, super::super::pester::script(root, None, dir), dir, none, &[]);
        let at_invoke = pester.iter().position(|l| l.starts_with("$r = Invoke-Pester")).unwrap();
        assert_eq!(pester[at_invoke - 1], format!("$c.CodeCoverage.OutputPath = {}", at("cov-pester.xml")));
        assert!(pester.contains(&String::from("$c.CodeCoverage.OutputFormat = 'JaCoCo'")));
        // (.NET's from its project: coverlet.collector under VSTest; under MTP Microsoft's, named into the run's folder)
        let project = tempfile::tempdir().unwrap();
        let shop = project.path();
        std::fs::write(shop.join("Shop.sln"), "").unwrap();
        let dotnet = with_coverage(shop, Framework::Dotnet, Vec::new(), dir, none, &[]);
        assert_eq!(dotnet, vec![format!("& dotnet test 'Shop.sln' --logger trx --results-directory {} --collect 'XPlat Code Coverage'", at("dotnet-0"))]);
        std::fs::write(shop.join("global.json"), r#"{ "test": { "runner": "Microsoft.Testing.Platform" } }"#).unwrap();
        std::fs::create_dir_all(shop.join("Shop.Tests")).unwrap();
        std::fs::write(shop.join("Shop.Tests/Shop.Tests.csproj"), r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="xunit.v3" /><PackageReference Include="Microsoft.Testing.Extensions.CodeCoverage" /></ItemGroup></Project>"#).unwrap();
        let dotnet = with_coverage(shop, Framework::Dotnet, Vec::new(), dir, none, &[]);
        let results = dir.join("dotnet-0");
        assert_eq!(dotnet, vec![format!(
            "& dotnet test --project 'Shop.Tests/Shop.Tests.csproj' --results-directory {} --no-ansi --no-progress --output Detailed --report-xunit-trx --coverage --coverage-output-format cobertura --coverage-output {}",
            q(&results.to_string_lossy()),
            q(&results.join("coverage.cobertura.xml").to_string_lossy())
        )]);
        // (A project with neither: the dotnet-coverage tool around its run, which has no coverage option of its own)
        std::fs::write(shop.join("Shop.Tests/Shop.Tests.csproj"), r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="xunit.v3" /><PackageReference Include="coverlet.collector" /></ItemGroup></Project>"#).unwrap();
        let reports = tempfile::tempdir().unwrap();
        let dotnet = with_coverage(shop, Framework::Dotnet, Vec::new(), reports.path(), none, &[]);
        let run = dotnet.last().unwrap();
        assert!(run.starts_with("& $run @with test --project 'Shop.Tests/Shop.Tests.csproj' ") && run.ends_with(" --output Detailed --report-xunit-trx"), "{run}");
        let with = &dotnet[dotnet.len() - 2];
        assert!(with.contains("'-f', 'cobertura', '-o', ") && with.contains("coverage.cobertura.xml', '--', 'dotnet')"), "{with}");
        assert!(std::fs::read_to_string(reports.path().join("dotnet-coverage.xml")).unwrap().contains(r"Shop\.Tests\.(dll|exe)"));
        // (A run without coverage is as it always was)
        assert!(super::super::dotnet::script(shop, None, reports.path(), false, &[])[0].starts_with("& dotnet test --project "));
        let playwright = super::super::js::playwright_script(None, dir);
        assert_eq!(with_coverage(root, Framework::Playwright, playwright.clone(), dir, none, &[]), playwright, "the project collects its own");
    }

    /// Whether coverage can be collected: Cargo's tool looked for, Vitest's package, a .NET test project's coverlet,
    /// Playwright only where the project collects it, Pester always.
    #[test]
    fn each_frameworks_coverage_tool_is_looked_for() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("package.json"), r#"{"devDependencies":{"vitest":"*"}}"#).unwrap();
        std::fs::write(root.join("playwright.config.ts"), "export default {}\n").unwrap();
        std::fs::create_dir_all(root.join("tests/Shop.Tests")).unwrap();
        std::fs::write(root.join("tests/Shop.Tests/Shop.Tests.csproj"), r#"<Project><ItemGroup><PackageReference Include="Microsoft.NET.Test.Sdk" /></ItemGroup></Project>"#).unwrap();
        let played = crate::os::Played::new();
        let installed = Arc::new(AtomicBool::new(false));
        let has = installed.clone();
        played.pwsh(move |mut call| {
            if call.arg_after("-Command").is_some_and(|c| c.contains("Get-Command cargo-llvm-cov") || c.contains("dotnet-coverage")) {
                call.print(if has.load(Ordering::SeqCst) { "ready\n" } else { "missing\n" });
            }
            0
        });
        let lister = Lister { os: &played, root, env: &[], solutions: &[] };
        assert!(matches!(tool_for(&lister, Framework::Cargo), Tool::Missing { install, .. } if install.contains("cargo install cargo-llvm-cov")));
        assert!(matches!(tool_for(&lister, Framework::Dotnet), Tool::Missing { install, what } if install == "& dotnet tool install --global dotnet-coverage" && what.starts_with("tests/Shop.Tests/Shop.Tests.csproj references no coverlet.collector.")));
        installed.store(true, Ordering::SeqCst);
        assert_eq!(tool_for(&lister, Framework::Cargo), Tool::Ready);
        assert_eq!(tool_for(&lister, Framework::Dotnet), Tool::Ready, "dotnet-coverage measures it from outside");
        installed.store(false, Ordering::SeqCst);
        assert!(matches!(tool_for(&lister, Framework::Vitest), Tool::Missing { install, .. } if install.contains("@vitest/coverage-v8")));
        // (Under Microsoft.Testing.Platform coverlet.collector collects nothing)
        std::fs::write(root.join("tests/Shop.Tests/Shop.Tests.csproj"), r#"<Project><ItemGroup><PackageReference Include="Microsoft.NET.Test.Sdk" /><PackageReference Include="coverlet.collector" /></ItemGroup></Project>"#).unwrap();
        assert_eq!(tool_for(&lister, Framework::Dotnet), Tool::Ready);
        std::fs::write(root.join("global.json"), r#"{ "test": { "runner": "Microsoft.Testing.Platform" } }"#).unwrap();
        assert!(matches!(tool_for(&lister, Framework::Dotnet), Tool::Missing { what, .. } if what.contains("Microsoft.Testing.Platform")));
        assert!(matches!(tool_for(&lister, Framework::Playwright), Tool::Unavailable(_)));
        std::fs::write(root.join("playwright.config.ts"), "export default { reporter: [['monocart-reporter', { coverage: {} }]] }\n").unwrap();
        assert_eq!(tool_for(&lister, Framework::Playwright), Tool::Ready);
        assert_eq!(tool_for(&lister, Framework::Pester), Tool::Ready);
    }

    /// One file in several records (generic code built into several crates): taken together, a line hit in any record
    /// hit, and a branch taken in any record taken, so a line whose branches were each taken by some crate's tests is
    /// covered (each record alone said partly).
    #[test]
    fn an_lcov_files_records_are_merged() {
        let lcov = "SF:/repo/src/pick.rs\nDA:1,0\nDA:2,3\nBRDA:2,0,0,1\nBRDA:2,0,1,0\nDA:3,0\nend_of_record\nSF:/repo/src/other.rs\nDA:1,1\nend_of_record\nSF:/repo/src/pick.rs\nDA:1,2\nDA:2,1\nBRDA:2,0,0,0\nBRDA:2,0,1,4\nDA:3,0\nend_of_record\n";
        let report = parse_lcov(lcov);
        assert_eq!(report.files.len(), 2, "one entry for each file");
        let (name, lines) = &report.files[0];
        assert_eq!(name, "/repo/src/pick.rs");
        let states: Vec<(u32, LineState)> = lines.iter().map(|(n, h)| (*n, h.state())).collect();
        assert_eq!(states, vec![(1, LineState::Covered), (2, LineState::Covered), (3, LineState::Uncovered)]);
        assert_eq!((lines[&2].hits, lines[&2].taken, lines[&2].branches), (3, 2, 2));
    }

    /// A workspace's member crates are placed from the repository's root (`FabricFlac/src/lib.rs`), each in its crate's
    /// folder, and the lines sum over every file: hit over instrumented; with no branches in the report, branches
    /// aren't measured (rather than none of them missed).
    #[test]
    fn member_crates_files_are_placed_from_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("media");
        for (path, text) in [("Cargo.toml", "[workspace]\n"), ("src/lib.rs", "a\n"), ("FabricFlac/Cargo.toml", ""), ("FabricFlac/src/lib.rs", "b\n"), ("FabricMp3/Cargo.toml", ""), ("FabricMp3/src/frame.rs", "c\n")] {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            std::fs::write(root.join(path), text).unwrap();
        }
        let base = root.to_string_lossy().replace('\\', "/");
        let report = parse_lcov(&format!("SF:{base}/src/lib.rs\nDA:1,1\nDA:2,0\nend_of_record\nSF:{base}/FabricFlac/src/lib.rs\nDA:1,1\nDA:2,1\nDA:3,1\nend_of_record\nSF:{base}/FabricMp3/src/frame.rs\nDA:4,0\nDA:5,0\nDA:6,3\nend_of_record\n"));
        let files = files_of(&root, &[report]);
        let shown: Vec<(&str, &str, usize)> = files.iter().map(|f| (f.path.as_str(), f.group.as_str(), f.hit())).collect();
        assert_eq!(shown, vec![("FabricFlac/src/lib.rs", "FabricFlac", 3), ("FabricMp3/src/frame.rs", "FabricMp3", 1), ("src/lib.rs", ".", 1)]);
        let mut kept = CoverageKept::default();
        kept.frameworks.insert(Framework::Cargo, FrameworkCoverage { at: 1, files, repos: BTreeMap::new(), measured: vec![String::from("The root: 3 crates")] });
        let view = kept.view(&[String::new()]);
        let total = &view["frameworks"][0]["total"];
        assert_eq!((total["lines"].as_u64(), total["covered"].as_u64(), total["linePct"].as_f64()), (Some(8), Some(5), Some(62.5)));
        assert_eq!(total["branchesMeasured"], false);
        assert_eq!(view["frameworks"][0]["measured"], serde_json::json!(["The root: 3 crates"]));
    }
}
