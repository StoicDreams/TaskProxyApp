//! .NET's tests through `dotnet test`, for the solution or project at the project's root (else each test project),
//! with the runner its `global.json` chooses (`projects.rs`):
//!
//! - VSTest: listed with `--list-tests`, run with a `--filter` of fully qualified names, results read from the TRX
//!   files its built-in `trx` logger writes, coverage by coverlet.collector (`--collect 'XPlat Code Coverage'`).
//! - Microsoft.Testing.Platform (`mtp.rs`): listed with `--solution`/`--project` and `--list-tests`, each test project
//!   run on its own with its framework's filter and TRX report (or its console output read), coverage by Microsoft's
//!   code coverage or coverlet's MTP extension.
//!
//! Where a test project references none of its runner's coverage packages, the `dotnet-coverage` tool measures its run
//! from outside, with the project left as it is (`outside`).

pub mod feeds;
mod mtp;
pub mod outside;
pub mod projects;

use super::coverage::{DOTNET_COLLECT, Tool};
use super::{Filter, Framework, Lister, Outcome, TestCase, Verdict, q};
use projects::{Project, Runner, runner_for, test_projects};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// `Test run for /x/bin/Debug/net9.0/Foo.Tests.dll (.NETCoreApp,Version=v9.0)`.
static TEST_RUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Test run for (.+?\.dll)").unwrap());
/// A place in a .NET stack trace: `in /x/Foo.cs:line 42`.
static PLACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"in (.+?):line (\d+)").unwrap());

const AT_ROOT: &[&str] = &["sln", "slnx", "csproj", "fsproj", "vbproj"];
/// What VSTest's `--list-tests` writes before the tests.
const VSTEST_LISTED: &str = "The following Tests are available:";

/// The projects a solution (`.sln` or `.slnx`) at `root` holds, by their paths from the root.
fn solution_projects(root: &Path, solution: &str) -> Vec<String> {
    static SLNX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<Project\s+[^>]*Path="([^"]+)""#).unwrap());
    static SLN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^Project\("[^"]*"\)\s*=\s*"[^"]*",\s*"([^"]+)""#).unwrap());
    let Ok(text) = std::fs::read_to_string(root.join(solution)) else { return Vec::new() };
    let found = if solution.to_lowercase().ends_with(".slnx") { &*SLNX } else { &*SLN };
    found.captures_iter(&text).map(|c| c[1].replace('\\', "/").trim_start_matches("./").to_string()).collect()
}

/// The project's data key holding the solutions chosen on the Tests page, by their paths from the project's root
/// (`opyn-ui/opyn-ui-all.slnx`): a repository holding several lists and runs only those chosen of its own.
pub const SOLUTIONS_KEY: &str = "_testSolutions";

/// The project files and solutions at `root` itself, by name, sorted.
fn at_root(root: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| Path::new(n).extension().is_some_and(|x| AT_ROOT.contains(&x.to_string_lossy().to_lowercase().as_str())))
        .collect();
    found.sort();
    found
}

/// The solutions at `root` (`.sln`, `.slnx`), by name.
pub fn solutions(root: &Path) -> Vec<String> {
    at_root(root).into_iter().filter(|n| n.to_lowercase().contains(".sln")).collect()
}

/// Of several solutions at `root`, the one holding the most test projects (the first by name of those holding as
/// many), and the test projects it doesn't hold.
fn best_solution(root: &Path, solutions: &[String]) -> Option<(String, Vec<String>)> {
    let mut left: Vec<String> = test_projects(root).into_iter().map(|p| p.path).collect();
    let holds = |projects: &[String], t: &String| projects.iter().any(|p| p.eq_ignore_ascii_case(t));
    let (_, std::cmp::Reverse(solution), projects) = solutions
        .iter()
        .map(|s| (s, solution_projects(root, s)))
        .map(|(s, projects)| (left.iter().filter(|t| holds(&projects, t)).count(), std::cmp::Reverse(s.clone()), projects))
        .max_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)))?;
    left.retain(|t| !holds(&projects, t));
    Some((solution, left))
}

/// The solutions at `root` listed and run when none is chosen: its one, or of several the one holding the most test
/// projects.
pub fn default_solutions(root: &Path) -> Vec<String> {
    let all = solutions(root);
    if all.len() <= 1 {
        return all;
    }
    best_solution(root, &all).map(|(s, _)| vec![s]).unwrap_or_default()
}

/// What `dotnet test` is pointed at to list the tests of the project at `root` (paths from the root): the solutions
/// `chosen` there (on the Tests page), each whole; with none chosen, its solution, or of several the one holding the
/// most test projects, with each test project it doesn't hold on its own (opyn-ui's five solutions each hold some of
/// its tests: the first by name alone listed 8 of 15 projects, 2026-12-11); else its test project at the root, else
/// each test project under it.
pub fn targets(root: &Path, chosen: &[String]) -> Vec<String> {
    let at_root = at_root(root);
    let solutions: Vec<String> = at_root.iter().filter(|n| n.to_lowercase().contains(".sln")).cloned().collect();
    let picked: Vec<String> = solutions.iter().filter(|s| chosen.contains(s)).cloned().collect();
    if !picked.is_empty() {
        return picked;
    }
    match solutions.len() {
        0 => {}
        1 => return solutions,
        _ => {
            // (The test projects it doesn't hold each on their own, not through another solution, which would list
            // and run the tests both hold twice)
            let Some((solution, left)) = best_solution(root, &solutions) else { return solutions[..1].to_vec() };
            let mut out = vec![solution];
            out.extend(left);
            return out;
        }
    }
    let is_test = |p: &Path| Project::read(root, p).is_some_and(|p| p.is_test);
    // (A project at the root that isn't a test project has none of the tests: those in the folders under it are run,
    // where `dotnet test` of the root's project ran none)
    if let Some(first) = at_root.into_iter().find(|n| is_test(&root.join(n))) {
        return vec![first];
    }
    test_projects(root).into_iter().map(|p| p.path).collect()
}

pub fn found(root: &Path) -> bool {
    !targets(root, &[]).is_empty()
}

/// What a whole run of the project at `root`'s tests points `dotnet test` at, from what was listed (`listed`, the
/// listing's targets; none: `targets` with none chosen), and for each the project whose options it's run with: under
/// VSTest each target; under MTP a solution whose test projects all take the same options as one, which builds once
/// and runs its projects side by side (one at a time, a solution of 15 took a quarter of an hour, 2026-12-11), else
/// each of its test projects on its own (frameworks take different options, which one `--solution` can't give each).
fn run_targets(root: &Path, projects: &[Project], listed: &[String], coverage: bool) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    let mut push = |target: String, options: Option<String>| {
        if !out.iter().any(|(t, _)| *t == target) {
            out.push((target, options));
        }
    };
    let targets = if listed.is_empty() { targets(root, &[]) } else { listed.to_vec() };
    for target in targets {
        let is_project = projects.iter().any(|p| p.path == target);
        if is_project || runner_for(root, &target) != Runner::Mtp {
            push(target.clone(), is_project.then_some(target));
            continue;
        }
        let held = solution_projects(root, &target);
        let mine: Vec<&Project> = projects.iter().filter(|p| runner_for(root, &p.path) == Runner::Mtp && (held.is_empty() || held.iter().any(|h| h.eq_ignore_ascii_case(&p.path)))).collect();
        let options = |p: &Project| (p.trx_option(), coverage.then(|| p.mtp_coverage(Path::new("coverage.xml"))));
        let same = mine.first().is_some_and(|first| mine.iter().all(|p| options(p) == options(first)));
        if same && !held.is_empty() {
            push(target.clone(), mine.first().map(|p| p.path.clone()));
        } else {
            for p in mine {
                push(p.path.clone(), Some(p.path.clone()));
            }
        }
    }
    out
}

/// A test's name without its arguments' list: `Ns.Class.Method(x: 1)` is `Ns.Class.Method`.
fn without_arguments(name: &str) -> &str {
    name.split('(').next().unwrap_or(name)
}

/// The tests VSTest's `dotnet test --list-tests` listed in `listed`, run through `target`.
pub fn parse_list(listed: &str, target: &str) -> Vec<TestCase> {
    let mut tests = Vec::new();
    let (mut unit, mut listing) = (String::new(), false);
    for line in super::strip_ansi(listed).lines() {
        if let Some(caps) = TEST_RUN.captures(line.trim()) {
            unit = Path::new(&caps[1].replace('\\', "/")).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            listing = false;
        } else if line.trim() == VSTEST_LISTED {
            listing = true;
        } else if listing && line.starts_with("    ") && !line.trim().is_empty() {
            let full = line.trim();
            let base = without_arguments(full);
            let (class, method) = base.rsplit_once('.').unwrap_or(("", base));
            let name = format!("{method}{}", &full[base.len()..]);
            let suite = if class.is_empty() { Vec::new() } else { vec![class.to_string()] };
            tests.push(TestCase::new(Framework::Dotnet, &unit, &unit, suite, &name, None, None, full, vec![target.to_string()]));
        } else if listing && !line.starts_with(' ') {
            listing = false;
        }
    }
    tests
}

/// Whether VSTest's listing named tests (lines after its heading) that `parse_list` couldn't read.
fn listed_unread(listed: &str) -> bool {
    let text = super::strip_ansi(listed);
    text.split_once(VSTEST_LISTED).is_some_and(|(_, after)| after.lines().skip(1).take_while(|l| !l.trim().is_empty()).next().is_some())
}

pub fn list(lister: &Lister) -> Result<Vec<TestCase>, String> {
    let root = lister.root;
    let projects = test_projects(root);
    // (What to do first when GitHub Packages refused the restore, which .NET doesn't say)
    let said = |err: String| match feeds::explain(root, lister.env, &err) {
        Some(help) => format!("{help}\n\n{err}"),
        None => err,
    };
    let mut tests = Vec::new();
    for target in targets(root, lister.solutions) {
        match runner_for(root, &target) {
            Runner::Mtp => tests.extend(mtp::parse_list(root, &lister.command(&mtp::list_command(&target)).map_err(said)?, &target, &projects)?),
            Runner::VsTest => {
                let listed = lister.command(&format!("& dotnet test {} --list-tests", q(&target))).map_err(said)?;
                let found = parse_list(&listed, &target);
                // (Never an empty list where dotnet listed tests)
                if found.is_empty() && listed_unread(&listed) {
                    return Err(String::from("dotnet test listed tests in a form that couldn't be read."));
                }
                tests.extend(found);
            }
        }
    }
    Ok(tests)
}

/// A value in a `--filter` with what the filter reads specially escaped.
fn filter_value(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\()&|=!~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// VSTest's `--filter` terms running `filters` (all of one target's).
fn vstest_terms(filters: &[&Filter]) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut add = |term: String| {
        if !terms.contains(&term) {
            terms.push(term);
        }
    };
    for filter in filters {
        match filter {
            Filter::Test(t) => add(format!("FullyQualifiedName={}", filter_value(without_arguments(&t.run)))),
            // (A class's tests by their names: `~` matches anywhere in a name, so `Cart.` would run `ShopCart.`'s too)
            Filter::Prefix(tests, _) => {
                for t in tests {
                    add(format!("FullyQualifiedName={}", filter_value(without_arguments(&t.run))));
                }
            }
            Filter::Unit(tests) => {
                for t in tests {
                    add(format!("FullyQualifiedName~{}.", filter_value(&t.suite.join("."))));
                }
            }
        }
    }
    terms
}

/// The PowerShell that runs `filters` of the project at `root`'s .NET tests (None: all), writing results in `dir`: one
/// `dotnet test` for each solution or project they're in (a few for one TUnit project), collecting coverage too
/// when `coverage` (a whole run's).
pub fn script(root: &Path, filters: Option<&[Filter]>, dir: &Path, coverage: bool, listed: &[String]) -> Vec<String> {
    let projects = test_projects(root);
    let mut n = 0;
    let mut folder = || {
        let path = dir.join(format!("dotnet-{n}"));
        n += 1;
        path
    };
    // (Each target, the project whose options it's run with, and the tests chosen of it)
    type Planned<'f> = (String, Option<String>, Option<Vec<&'f Filter>>);
    let mut plan: Vec<Planned> = Vec::new();
    match filters {
        None => plan.extend(run_targets(root, &projects, listed, coverage).into_iter().map(|(t, o)| (t, o, None))),
        Some(filters) => {
            for filter in filters {
                let target = filter.first().target.first().cloned().unwrap_or_default();
                match plan.iter_mut().find(|(t, _, _)| *t == target) {
                    Some((_, _, Some(chosen))) => chosen.push(filter),
                    _ => plan.push((target.clone(), Some(target), Some(vec![filter]))),
                }
            }
        }
    }
    let mut lines = Vec::new();
    // (A target holding a test project that can't collect its own coverage is measured from outside)
    let outside: Vec<bool> = plan.iter().map(|(target, _, _)| coverage && held_by(root, &projects, target).iter().any(|p| !collects(root, p))).collect();
    if outside.contains(&true) {
        lines.extend(outside::prepare(root, &projects, dir));
    }
    for ((target, options, chosen), outside) in plan.into_iter().zip(outside) {
        let at = lines.len();
        let coverage = coverage && !outside;
        match runner_for(root, &target) {
            Runner::Mtp => {
                let project = options.as_ref().and_then(|o| projects.iter().find(|p| p.path == *o));
                let chosen = chosen.and_then(|fs| mtp::Chosen::of(&fs, project.is_some()));
                lines.extend(mtp::lines(&target, project, chosen.as_ref(), &mut folder, coverage));
            }
            Runner::VsTest => {
                let filter = chosen.map(|fs| format!(" --filter {}", q(&vstest_terms(&fs).join("|")))).unwrap_or_default();
                let collect = if coverage { DOTNET_COLLECT } else { "" };
                lines.push(format!("& dotnet test {}{filter} --logger trx --results-directory {}{collect}", q(&target), q(&folder().to_string_lossy())));
            }
        }
        if outside {
            let plain = lines.split_off(at);
            for line in plain {
                lines.extend(outside::around(&line, &dir.join(format!("dotnet-outside-{}", lines.len()))));
            }
        }
    }
    lines
}

/// What a whole coverage run of the project at `root` measures: each solution (of those `chosen`, `targets`) or
/// project run.
pub fn measured(root: &Path, solutions: &[String]) -> Vec<String> {
    run_targets(root, &test_projects(root), &targets(root, solutions), true).into_iter().map(|(t, _)| format!("{t}, built in its Debug configuration")).collect()
}

/// The test projects of `projects` that a run of `target` (a solution or project, from `root`) runs.
fn held_by<'p>(root: &Path, projects: &'p [Project], target: &str) -> Vec<&'p Project> {
    let held = if target.to_lowercase().contains(".sln") { solution_projects(root, target) } else { vec![target.to_string()] };
    projects.iter().filter(|p| held.is_empty() || held.iter().any(|h| h.eq_ignore_ascii_case(&p.path))).collect()
}

/// Whether `project` collects coverage itself: by coverlet.collector under VSTest, by Microsoft's code coverage or
/// coverlet's MTP extension under MTP (coverlet.collector works only with VSTest).
fn collects(root: &Path, project: &Project) -> bool {
    match runner_for(root, &project.path) {
        Runner::Mtp => project.mtp_coverage(Path::new("coverage.xml")).is_some(),
        Runner::VsTest => project.has(projects::COVERLET_COLLECTOR),
    }
}

/// Whether every test project run in the project `lister` lists in (`targets`, of its solutions chosen) can have its
/// coverage collected: by itself, or else by `dotnet-coverage` when it's installed.
pub fn coverage_tool(lister: &Lister) -> Tool {
    let Some(what) = cant_collect(lister.root, lister.solutions) else { return Tool::Ready };
    match lister.command(outside::LOOK) {
        Ok(said) if said.contains("ready") => Tool::Ready,
        Ok(_) => Tool::Missing { what, install: String::from(outside::INSTALL) },
        Err(err) => Tool::Unavailable(format!("dotnet-coverage couldn't be looked for: {err}")),
    }
}

/// Why the test projects run in the project at `root` need `dotnet-coverage`: those that can't collect their own
/// coverage. None when each can.
pub fn cant_collect(root: &Path, solutions: &[String]) -> Option<String> {
    // (Only the projects a run would run: one in a solution not chosen isn't asked for)
    let projects = test_projects(root);
    let mut left: Vec<&str> = targets(root, solutions).iter().flat_map(|t| held_by(root, &projects, t)).filter(|p| !collects(root, p)).map(|p| p.path.as_str()).collect();
    left.sort();
    left.dedup();
    // (Said once for all of them: a solution of 15 test projects said it 15 times)
    let named = match left.as_slice() {
        [] => return None,
        [one] => format!("{one} references"),
        [first, ..] => format!("{} test projects ({first} and {} more) reference", left.len(), left.len() - 1),
    };
    let package = if runner_for(root, left[0]) == Runner::Mtp { "no coverage package that works under Microsoft.Testing.Platform (coverlet.collector doesn't)" } else { "no coverlet.collector" };
    Some(format!("{named} {package}. dotnet-coverage collects their coverage without changing them, but isn't installed."))
}

/// What the project at `root`'s test projects need for their results to be read fully: under MTP, a TRX report where
/// the framework writes none of its own (without one, results are read from the run's output). Each is the test
/// project, why, and the command adding it.
pub fn setup(root: &Path) -> Vec<(String, String, String)> {
    test_projects(root)
        .into_iter()
        .filter(|p| p.trx_option().is_none() && runner_for(root, &p.path) == Runner::Mtp)
        .map(|p| {
            let why = format!("{} writes no TRX report under Microsoft.Testing.Platform, so its results are read from the run's output. {} adds the report.", p.path, projects::TRX_PACKAGE);
            let install = format!("& dotnet add {} package {}", q(&p.path), projects::TRX_PACKAGE);
            (p.path, why, install)
        })
        .collect()
}

/// Every `.trx` file in `dir` and its folders.
fn trx_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        // (A folder of its own, never one a link names: a link to a folder it's in was followed round)
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            out.extend(trx_files(&path));
        } else if path.extension().is_some_and(|x| x == "trx") {
            out.push(path);
        }
    }
    out.sort();
    out
}

/// `hh:mm:ss.fffffff` in milliseconds.
fn millis(duration: &str) -> Option<u64> {
    let mut parts = duration.split(':');
    let (h, m, s) = (parts.next()?.parse::<f64>().ok()?, parts.next()?.parse::<f64>().ok()?, parts.next()?.parse::<f64>().ok()?);
    Some(((h * 3600.0 + m * 60.0 + s) * 1000.0).round() as u64)
}

/// Tests by the names a report or the console gives them, each name's first test: every test was looked through, its
/// names put together again, for each result (thousands of tests took their number squared).
pub struct Named<'a> {
    in_class: HashMap<(String, String), &'a TestCase>,
    by_full: HashMap<String, &'a TestCase>,
    by_run: HashMap<&'a str, &'a TestCase>,
}

impl<'a> Named<'a> {
    pub fn new(tests: &[&'a TestCase]) -> Self {
        let mut named = Named { in_class: HashMap::new(), by_full: HashMap::new(), by_run: HashMap::new() };
        for &t in tests {
            let class = t.suite.join(".");
            let full = if t.suite.is_empty() { t.name.clone() } else { format!("{class}.{}", t.name) };
            named.in_class.entry((class.clone(), t.name.clone())).or_insert(t);
            named.in_class.entry((class, full.clone())).or_insert(t);
            named.by_full.entry(full).or_insert(t);
            named.by_run.entry(t.run.as_str()).or_insert(t);
        }
        named
    }

    /// The test a report or the console names `display` (in `class`, where it says): by its class and name (MTP's
    /// frameworks name a test by its method only, or by its full name), else by its full name, else by what it's run
    /// by (VSTest's full name), else the theory listed as one test that it's a row of.
    pub fn find(&self, display: &str, class: Option<&str>) -> Option<&'a TestCase> {
        self.listed_as(display, class).or_else(|| self.by_run.get(display).copied()).or_else(|| self.theory_of(display, class))
    }

    /// The test listed as `display` (in `class`, where it's said).
    fn listed_as(&self, display: &str, class: Option<&str>) -> Option<&'a TestCase> {
        class.and_then(|class| self.in_class.get(&(class.to_string(), display.to_string())).copied()).or_else(|| self.by_full.get(display).copied())
    }

    /// The theory `display` is a row of, where the theory was listed as one test: xUnit.net lists one so when its rows
    /// hold values it can't write down, and reports each row by its values. (Never by what runs it: a theory listed row
    /// by row is run by one name, and a row not listed isn't its first.)
    fn theory_of(&self, display: &str, class: Option<&str>) -> Option<&'a TestCase> {
        let theory = without_arguments(display);
        if theory == display { None } else { self.listed_as(theory, class) }
    }
}

/// A failure's `message`, saying first which row of `test` failed when `display` is a row of a theory listed as one test.
fn of_row(test: &TestCase, display: &str, message: String) -> String {
    if display.contains('(') && !test.name.contains('(') { format!("{display}\n{message}") } else { message }
}

/// `found` with one result for each test, in the order they were first found: a theory listed as one test has one for
/// each row, so it failed when any row did (each failure's message kept), and took as long as they all did.
fn one_each(found: Vec<Outcome>) -> Vec<Outcome> {
    let rank = |v: Verdict| match v {
        Verdict::Skipped => 0,
        Verdict::Passed => 1,
        Verdict::Failed => 2,
    };
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut each: Vec<Outcome> = Vec::new();
    for o in found {
        let Some(&i) = at.get(&o.id) else {
            at.insert(o.id.clone(), each.len());
            each.push(o);
            continue;
        };
        let kept = &mut each[i];
        if rank(o.verdict) > rank(kept.verdict) {
            kept.verdict = o.verdict;
        }
        kept.ms = match (kept.ms, o.ms) {
            (Some(a), Some(b)) => Some(a.saturating_add(b)),
            (a, b) => a.or(b),
        };
        kept.message = match (kept.message.take(), o.message) {
            (Some(a), Some(b)) => Some(super::cut(&format!("{a}\n\n{b}"))),
            (a, b) => a.or(b),
        };
        // (A place is its file and line together, the first failure's)
        if kept.file.is_none() {
            (kept.file, kept.line) = (o.file, o.line);
        }
    }
    each
}

/// What the TRX files in `dir` and the run's console `output` say of `tests` (the project at `root`'s): each result
/// found by its test's class and name; the console's where no report named a test (an MTP project writing no TRX).
pub fn outcomes(root: &Path, tests: &[TestCase], dir: &Path, output: &str) -> Vec<Outcome> {
    let mine: Vec<&TestCase> = tests.iter().filter(|t| t.framework == Framework::Dotnet).collect();
    let named = Named::new(&mine);
    let mut found = Vec::new();
    for file in trx_files(dir) {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        let Ok(run) = super::xml::parse(&text) else { continue };
        // (Each test's class, from its definition)
        let mut definitions = Vec::new();
        run.descendants("UnitTest", &mut definitions);
        let classes: HashMap<&str, &str> = definitions
            .iter()
            .filter_map(|d| Some((d.attr("id")?, d.child("TestMethod")?.attr("className")?.split(',').next()?.trim())))
            .collect();
        let mut results = Vec::new();
        run.descendants("UnitTestResult", &mut results);
        for result in results {
            let class = result.attr("testId").and_then(|id| classes.get(id)).copied();
            let Some(display) = result.attr("testName") else { continue };
            let Some(test) = named.find(display, class) else { continue };
            let verdict = match result.attr("outcome") {
                Some("Passed") => Verdict::Passed,
                Some("Failed") | Some("Error") | Some("Timeout") | Some("Aborted") => Verdict::Failed,
                _ => Verdict::Skipped,
            };
            let error = result.child("Output").and_then(|o| o.child("ErrorInfo"));
            let message = error.and_then(|e| e.child("Message")).map(|m| m.text());
            let trace = error.and_then(|e| e.child("StackTrace")).map(|m| m.text()).unwrap_or_default();
            let place = PLACE.captures(&trace).map(|c| (super::relative_to(root, c[1].trim()), c[2].parse().ok()));
            found.push(Outcome {
                id: test.id.clone(),
                verdict,
                ms: result.attr("duration").and_then(millis),
                message: message.filter(|_| verdict == Verdict::Failed).map(|m| super::cut(&of_row(test, display, format!("{}\n\n{}", m.trim(), trace.trim())))),
                file: place.as_ref().map(|p| p.0.clone()),
                line: place.and_then(|p| p.1),
            });
        }
    }
    let reported: HashSet<String> = found.iter().map(|o| o.id.clone()).collect();
    found.extend(mtp::console_outcomes(root, &named, output, &reported));
    one_each(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    const LISTED: &str = "  Determining projects to restore...\nTest run for /repo/tests/Shop.Tests/bin/Debug/net9.0/Shop.Tests.dll (.NETCoreApp,Version=v9.0)\nThe following Tests are available:\n    Shop.Tests.CartTests.Adds\n    Shop.Tests.CartTests.Totals(count: 2)\nBuild succeeded.\n";

    /// A result is found by its class and name (or full name), then by its full name, then by what runs it; a name in
    /// another class, or with no class said, isn't it.
    #[test]
    fn a_result_is_found_by_its_class_and_name_then_its_full_name_then_what_runs_it() {
        let tests = parse_list(LISTED, "Shop.sln");
        let all: Vec<&TestCase> = tests.iter().collect();
        let named = Named::new(&all);
        let found = |display: &str, class: Option<&str>| named.find(display, class).map(|t| t.id.as_str());
        let (adds, totals) = (Some(tests[0].id.as_str()), Some(tests[1].id.as_str()));
        assert_eq!(found("Adds", Some("Shop.Tests.CartTests")), adds);
        assert_eq!(found("Shop.Tests.CartTests.Adds", Some("Shop.Tests.CartTests")), adds);
        assert_eq!(found("Shop.Tests.CartTests.Totals(count: 2)", None), totals);
        assert_eq!(found("Shop.Tests.CartTests.Adds", Some("Another.Class")), adds, "by its full name");
        assert_eq!((found("Adds", Some("Another.Class")), found("Adds", None)), (None, None));
    }

    /// Several solutions at the root: the one holding the most test projects is listed, and each test project it
    /// doesn't hold on its own, so none is missed and none listed twice.
    #[test]
    fn several_solutions_list_every_test_project_between_them() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let test_project = r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><IsTestProject>true</IsTestProject></PropertyGroup></Project>"#;
        for name in ["A.Test", "B.Test", "C.Test", "D.Test"] {
            std::fs::create_dir_all(root.join("tests").join(name)).unwrap();
            std::fs::write(root.join("tests").join(name).join(format!("{name}.csproj")), test_project).unwrap();
        }
        let slnx = |projects: &[&str]| format!("<Solution>{}</Solution>", projects.iter().map(|p| format!(r#"<Project Path="tests/{p}/{p}.csproj" />"#)).collect::<String>());
        std::fs::write(root.join("a-admin.slnx"), slnx(&["A.Test"])).unwrap();
        std::fs::write(root.join("b-most.slnx"), slnx(&["A.Test", "B.Test"])).unwrap();
        std::fs::write(root.join("c-other.slnx"), slnx(&["C.Test"])).unwrap();
        std::fs::write(root.join("docs.sln"), "Project(\"{FAE}\") = \"Docs\", \"docs\\Docs.csproj\", \"{1}\"\n").unwrap();
        assert_eq!(targets(root, &[]), vec!["b-most.slnx", "tests/C.Test/C.Test.csproj", "tests/D.Test/D.Test.csproj"]);
        assert_eq!(default_solutions(root), vec!["b-most.slnx"]);
        // (Those chosen are listed, each whole)
        assert_eq!(targets(root, &[String::from("a-admin.slnx"), String::from("c-other.slnx"), String::from("gone.slnx")]), vec!["a-admin.slnx", "c-other.slnx"]);
        assert_eq!(solution_projects(root, "docs.sln"), vec!["docs/Docs.csproj"]);
        // (One solution is the one listed, as before)
        for s in ["a-admin.slnx", "c-other.slnx", "docs.sln"] {
            std::fs::remove_file(root.join(s)).unwrap();
        }
        assert_eq!(targets(root, &[]), vec!["b-most.slnx"]);
    }

    #[test]
    fn a_solution_at_the_root_is_listed_by_class_and_run_by_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Shop.csproj"), "").unwrap();
        std::fs::write(dir.path().join("Shop.sln"), "").unwrap();
        assert_eq!(targets(dir.path(), &[]), vec![String::from("Shop.sln")]);
        let tests = parse_list(LISTED, "Shop.sln");
        let shown: Vec<(&str, Vec<String>, &str)> = tests.iter().map(|t| (t.group.as_str(), t.suite.clone(), t.name.as_str())).collect();
        let class = vec![String::from("Shop.Tests.CartTests")];
        assert_eq!(shown, vec![("Shop.Tests", class.clone(), "Adds"), ("Shop.Tests", class.clone(), "Totals(count: 2)")]);
        let out = dir.path().join("out");
        let lines = script(dir.path(), Some(&[Filter::Test(tests[1].clone()), Filter::Prefix(vec![tests[0].clone()], class)]), &out, false, &[]);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("& dotnet test 'Shop.sln' --filter 'FullyQualifiedName=Shop.Tests.CartTests.Totals|FullyQualifiedName=Shop.Tests.CartTests.Adds' --logger trx --results-directory "), "{}", lines[0]);
        assert_eq!(filter_value("A(b)=c"), "A\\(b\\)\\=c");
    }

    #[test]
    fn test_projects_are_found_below_the_root_when_none_is_there() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src/App")).unwrap();
        std::fs::create_dir_all(dir.path().join("tests/App.Tests")).unwrap();
        std::fs::write(dir.path().join("src/App/App.csproj"), "<Project />").unwrap();
        std::fs::write(dir.path().join("tests/App.Tests/App.Tests.csproj"), "<Project><ItemGroup><PackageReference Include=\"Microsoft.NET.Test.Sdk\" /></ItemGroup></Project>").unwrap();
        assert_eq!(targets(dir.path(), &[]), vec![String::from("tests/App.Tests/App.Tests.csproj")]);
        assert!(!found(&dir.path().join("src")));
    }

    #[test]
    fn trx_results_give_each_tests_result_time_and_failing_line() {
        let dir = tempfile::tempdir().unwrap();
        let tests = parse_list(LISTED, "Shop.sln");
        let out = dir.path().join("out/dotnet-0");
        std::fs::create_dir_all(&out).unwrap();
        let file = dir.path().join("tests/CartTests.cs").to_string_lossy().to_string();
        std::fs::write(out.join("r.trx"), format!(r#"<?xml version="1.0" encoding="utf-8"?><TestRun xmlns="http://microsoft.com/schemas/VisualStudio/TeamTest/2010"><Results>
<UnitTestResult testName="Shop.Tests.CartTests.Adds" outcome="Passed" duration="00:00:00.0420000" />
<UnitTestResult testName="Shop.Tests.CartTests.Totals(count: 2)" outcome="Failed" duration="00:00:01.5000000"><Output><ErrorInfo><Message>Assert.Equal() Failure</Message><StackTrace>   at Shop.Tests.CartTests.Totals(Int32 count) in {file}:line 42</StackTrace></ErrorInfo></Output></UnitTestResult>
</Results></TestRun>"#)).unwrap();
        let found = outcomes(dir.path(), &tests, &dir.path().join("out"), "");
        assert_eq!((found[0].id.as_str(), found[0].verdict, found[0].ms), (tests[0].id.as_str(), Verdict::Passed, Some(42)));
        assert_eq!((found[1].verdict, found[1].ms, found[1].file.as_deref(), found[1].line), (Verdict::Failed, Some(1500), Some("tests/CartTests.cs"), Some(42)));
        assert!(found[1].message.as_deref().unwrap().starts_with("Assert.Equal() Failure"));
    }

    /// A results folder holding a link to a folder it's in is read once: the link was followed round to the system's
    /// limit, each report read again at every turn.
    #[cfg(unix)]
    #[test]
    fn a_link_in_the_results_folder_to_a_folder_above_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        std::fs::create_dir_all(out.join("dotnet-0")).unwrap();
        std::fs::write(out.join("dotnet-0/r.trx"), "<TestRun/>").unwrap();
        std::os::unix::fs::symlink(&out, out.join("dotnet-0/loop")).unwrap();
        assert_eq!(trx_files(&out), vec![out.join("dotnet-0/r.trx")]);
    }

    /// What the played PowerShell was asked to run (`-Command`), and a lister in `root` answering as `answer` says.
    fn played(answer: impl Fn(&str) -> (String, i32) + Send + Sync + 'static) -> (crate::os::Played, Arc<Mutex<Vec<String>>>) {
        let played = crate::os::Played::new();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        played.pwsh(move |mut call| {
            let command = call.arg_after("-Command").unwrap_or_default().to_string();
            seen.lock().unwrap().push(command.clone());
            let (out, code) = answer(&command);
            if code == 0 { call.print(&out) } else { call.eprint(&out) }
            code
        });
        (played, asked)
    }

    /// A solution whose global.json chooses Microsoft.Testing.Platform is listed with `--solution` (`dotnet test X.slnx`
    /// fails at once there) and MTP's listing read; without it, as VSTest lists.
    #[test]
    fn a_solution_on_mtp_is_listed_with_solution_and_its_listing_read() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("Shop.slnx"), "<Solution />").unwrap();
        std::fs::write(root.join("global.json"), r#"{ "test": { "runner": "Microsoft.Testing.Platform" } }"#).unwrap();
        std::fs::create_dir_all(root.join("tests/Shop.Tests")).unwrap();
        std::fs::write(root.join("tests/Shop.Tests/Shop.Tests.csproj"), r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="xunit.v3" /></ItemGroup></Project>"#).unwrap();
        let listing = mtp::tests::LISTED_TEXT.replace("/repo", &root.to_string_lossy().replace('\\', "/"));
        let (os, asked) = played(move |command| {
            if command.contains("& dotnet test 'Shop.slnx'") {
                (String::from("Specifying a solution for 'dotnet test' should be via '--solution'."), 1)
            } else if command.contains("& dotnet test --solution 'Shop.slnx' --list-tests") {
                (listing.clone(), 0)
            } else {
                (String::new(), 1)
            }
        });
        let lister = Lister { os: &os, root, env: &[], solutions: &[] };
        let tests = list(&lister).unwrap();
        assert_eq!(tests.iter().map(|t| t.run.as_str()).collect::<Vec<_>>(), vec!["Shop.Tests.CartTests.Adds", "Shop.Tests.CartTests.Totals", "Shop.Tests.PriceTests.Rounds"]);
        assert!(asked.lock().unwrap()[0].contains("--solution 'Shop.slnx' --list-tests json"), "{:?}", asked.lock().unwrap());
        // A run: each test project on its own, xUnit.net v3's TRX and method filter
        let lines = script(root, Some(&[Filter::Test(tests[0].clone())]), Path::new("/out"), false, &[]);
        assert_eq!(lines, vec![String::from("& dotnet test --project 'tests/Shop.Tests/Shop.Tests.csproj' --results-directory '/out/dotnet-0' --no-ansi --no-progress --output Detailed --report-xunit-trx --filter-method 'Shop.Tests.CartTests.Adds'")]);
        assert_eq!(script(root, None, Path::new("/out"), false, &[]), vec![String::from("& dotnet test --project 'tests/Shop.Tests/Shop.Tests.csproj' --results-directory '/out/dotnet-0' --no-ansi --no-progress --output Detailed --report-xunit-trx")]);
        // (Without its global.json, VSTest's command)
        std::fs::remove_file(root.join("global.json")).unwrap();
        let (os, asked) = played(|_| (String::new(), 0));
        let lister = Lister { os: &os, root, env: &[], solutions: &[] };
        assert_eq!(list(&lister), Ok(Vec::new()));
        assert_eq!(asked.lock().unwrap().clone(), vec![String::from("& dotnet test 'Shop.slnx' --list-tests")]);
    }

    /// A whole run of an MTP solution whose test projects take the same options is one `dotnet test --solution`, which
    /// builds once and runs them side by side; one holding projects that take different options runs each on its own.
    #[test]
    fn a_whole_mtp_solution_of_one_kind_runs_as_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("global.json"), r#"{ "test": { "runner": "Microsoft.Testing.Platform" } }"#).unwrap();
        let project = |name: &str, package: &str| {
            std::fs::create_dir_all(root.join("tests").join(name)).unwrap();
            std::fs::write(root.join("tests").join(name).join(format!("{name}.csproj")), format!(r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="{package}" /></ItemGroup></Project>"#)).unwrap();
        };
        project("A.Tests", "xunit.v3");
        project("B.Tests", "xunit.v3");
        std::fs::write(root.join("Shop.slnx"), r#"<Solution><Project Path="tests/A.Tests/A.Tests.csproj" /><Project Path="tests/B.Tests/B.Tests.csproj" /></Solution>"#).unwrap();
        let listed = [String::from("Shop.slnx")];
        assert_eq!(script(root, None, Path::new("/out"), false, &listed), vec![String::from("& dotnet test --solution 'Shop.slnx' --results-directory '/out/dotnet-0' --no-ansi --no-progress --output Detailed --report-xunit-trx")]);
        // (A project of another framework, which takes other options: each on its own)
        project("C.Tests", "MSTest");
        std::fs::write(root.join("Shop.slnx"), r#"<Solution><Project Path="tests/A.Tests/A.Tests.csproj" /><Project Path="tests/B.Tests/B.Tests.csproj" /><Project Path="tests/C.Tests/C.Tests.csproj" /></Solution>"#).unwrap();
        let lines = script(root, None, Path::new("/out"), false, &listed);
        assert_eq!(lines.len(), 3, "{lines:#?}");
        assert!(lines.iter().all(|l| l.contains("--project")), "{lines:#?}");
    }

    /// A listing that failed is its error, and one that named tests that couldn't be read is said, never an empty list.
    #[test]
    fn a_failed_or_unread_listing_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("Shop.sln"), "").unwrap();
        let (os, _) = played(|_| (String::from("Shop.Tests.csproj(3,5): error CS1002: ; expected"), 1));
        let lister = Lister { os: &os, root, env: &[], solutions: &[] };
        assert_eq!(list(&lister), Err(String::from("Shop.Tests.csproj(3,5): error CS1002: ; expected")));
        let (os, _) = played(|_| (String::from("The following Tests are available:\n\tShop.Tests.CartTests.Adds\n"), 0));
        let lister = Lister { os: &os, root, env: &[], solutions: &[] };
        assert!(list(&lister).is_err());
    }

    /// A listing GitHub Packages refused to restore says first what to do about the token, then .NET's own error.
    #[test]
    fn a_listing_github_packages_refused_says_what_to_do_first() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("Shop.sln"), "").unwrap();
        let refused = "error NU1301: Failed to retrieve information about 'Opyn.Core' from remote source 'https://nuget.pkg.github.com/opynhealth/download/opyn.core/index.json'.\nerror NU1301:   Response status code does not indicate success: 403 (Forbidden).";
        let (os, _) = played(move |_| (String::from(refused), 1));
        let lister = Lister { os: &os, root, env: &[], solutions: &[] };
        let err = list(&lister).unwrap_err();
        assert!(err.starts_with("GitHub Packages took the token, but it may not read the package Opyn.Core of opynhealth."), "{err}");
        assert!(err.ends_with("403 (Forbidden)."), "{err}");
    }

    /// A theory whose rows can't be told apart when it's listed (xUnit.net's, with values it can't write down) is listed
    /// as one test and reported row by row: the test has one result, failed when any row did, saying which.
    #[test]
    fn a_theory_listed_as_one_test_gets_its_rows_results_as_one() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| TestCase::new(Framework::Dotnet, "Shop.Tests", "Shop.Tests", vec![String::from("Shop.Tests.CartTests")], name, None, None, &format!("Shop.Tests.CartTests.{}", without_arguments(name)), vec![String::from("Shop.Tests/Shop.Tests.csproj")]);
        let tests = vec![at("Shows"), at("Breaks"), at("Totals(count: 2)")];
        let out = dir.path().join("out/dotnet-0");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("r.trx"), r#"<?xml version="1.0" encoding="utf-8"?><TestRun xmlns="http://microsoft.com/schemas/VisualStudio/TeamTest/2010"><Results>
<UnitTestResult testName="Shop.Tests.CartTests.Shows(value: 42)" outcome="Passed" duration="00:00:00.0100000" />
<UnitTestResult testName="Shop.Tests.CartTests.Shows(value: Object { })" outcome="Passed" duration="00:00:00.0200000" />
<UnitTestResult testName="Shop.Tests.CartTests.Breaks(value: 1)" outcome="Failed" duration="00:00:00.0100000"><Output><ErrorInfo><Message>Expected 1</Message></ErrorInfo></Output></UnitTestResult>
<UnitTestResult testName="Shop.Tests.CartTests.Breaks(value: 2)" outcome="Passed" duration="00:00:00.0100000" />
<UnitTestResult testName="Shop.Tests.CartTests.Totals(count: 3)" outcome="Passed" duration="00:00:00.0100000" />
</Results></TestRun>"#).unwrap();
        let shown = |found: &[Outcome]| found.iter().map(|o| (o.id.clone(), o.verdict, o.ms)).collect::<Vec<_>>();
        let wanted = vec![(tests[0].id.clone(), Verdict::Passed, Some(30)), (tests[1].id.clone(), Verdict::Failed, Some(20))];
        let found = outcomes(dir.path(), &tests, &dir.path().join("out"), "");
        assert_eq!(shown(&found), wanted, "a row of a theory listed row by row isn't another row's");
        assert!(found[1].message.as_deref().unwrap().starts_with("Shop.Tests.CartTests.Breaks(value: 1)\nExpected 1"), "{:?}", found[1].message);
        // (And from the console, where there's no report)
        let output = "passed Shop.Tests.CartTests.Shows(value: 42) (10ms)\npassed Shop.Tests.CartTests.Shows(value: Object { }) (20ms)\nfailed Shop.Tests.CartTests.Breaks(value: 1) (10ms)\n  Expected 1\npassed Shop.Tests.CartTests.Breaks(value: 2) (10ms)\n";
        let found = outcomes(dir.path(), &tests, &dir.path().join("none"), output);
        assert_eq!(shown(&found), wanted);
        assert_eq!(found[1].message.as_deref(), Some("Shop.Tests.CartTests.Breaks(value: 1)\nExpected 1"));
    }

    /// MTP's TRX (Microsoft's and xUnit.net v3's) names a test by its display name, MSTest's by its method only: each
    /// is found by its definition's class.
    #[test]
    fn an_mtp_trx_finds_each_test_by_its_class_and_name() {
        let dir = tempfile::tempdir().unwrap();
        let class = vec![String::from("Shop.Tests.CartTests")];
        let at = |name: &str, run: &str| TestCase::new(Framework::Dotnet, "Shop.Tests", "Shop.Tests", class.clone(), name, None, None, run, vec![String::from("Shop.Tests/Shop.Tests.csproj")]);
        let tests = vec![at("Adds", "Shop.Tests.CartTests.Adds"), at("Totals(count: 2)", "Shop.Tests.CartTests.Totals"), at("Totals(count: 3)", "Shop.Tests.CartTests.Totals")];
        let out = dir.path().join("out/dotnet-0");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("Shop.Tests_net9.0_x64.trx"), r#"<?xml version="1.0" encoding="utf-8"?><TestRun xmlns="http://microsoft.com/schemas/VisualStudio/TeamTest/2010">
<TestDefinitions><UnitTest name="Adds" id="d1"><TestMethod className="Shop.Tests.CartTests" name="Adds" /></UnitTest><UnitTest name="Totals(count: 3)" id="d2"><TestMethod className="Shop.Tests.CartTests" name="Totals" /></UnitTest></TestDefinitions>
<Results><UnitTestResult testId="d1" testName="Adds" outcome="Passed" duration="00:00:00.0100000" /><UnitTestResult testId="d2" testName="Shop.Tests.CartTests.Totals(count: 3)" outcome="Failed" duration="00:00:00.0200000"><Output><ErrorInfo><Message>Expected 3</Message></ErrorInfo></Output></UnitTestResult></Results></TestRun>"#).unwrap();
        // (The console's word on a test the report named doesn't count twice)
        let output = "passed Shop.Tests.CartTests.Adds (10ms)\npassed Shop.Tests.CartTests.Totals(count: 2) (5ms)\n";
        let found = outcomes(dir.path(), &tests, &dir.path().join("out"), output);
        let shown: Vec<(&str, Verdict, Option<u64>)> = found.iter().map(|o| (o.id.as_str(), o.verdict, o.ms)).collect();
        assert_eq!(shown, vec![(tests[0].id.as_str(), Verdict::Passed, Some(10)), (tests[2].id.as_str(), Verdict::Failed, Some(20)), (tests[1].id.as_str(), Verdict::Passed, Some(5))]);
    }
}
