//! .NET's tests under Microsoft.Testing.Platform (MTP), chosen in `global.json`: `dotnet test --solution`/`--project`
//! lists them (`--list-tests`, as JSON where the SDK writes it, else as text) and runs each test project on its own
//! with its framework's filter (xUnit.net v3's `--filter-method`, MSTest's and NUnit's VSTest-style `--filter`, TUnit's
//! `--treenode-filter`) and its TRX report, or reads the run's console output where it writes none.

use super::super::{Filter, Framework, Outcome, TestCase, Verdict, q, relative_to};
use super::projects::{Kind, Project};
use regex::Regex;
use serde_json::Value;
use std::path::Path;
use std::sync::LazyLock;

/// `Discovered 3 tests in assembly - /x/bin/Debug/net9.0/Shop.Tests.dll (net9.0|x64)`.
static DISCOVERED_IN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Discovered (\d+) tests in assembly - (.+?\.(?:dll|exe))(?: \(.*\))?$").unwrap());
/// `Discovered 3 tests.` or `Discovered 5 tests in 2 assemblies.`: what the listing found in all.
static DISCOVERED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Discovered (\d+) tests(?: in \d+ assemblies)?\.$").unwrap());
/// A listed test's trailing place, where the SDK writes it: `Adds [/x/CartTests.cs:12]`.
static LISTED_AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.*) \[(.+\.[A-Za-z]+)(?::(\d+))?\]$").unwrap());
/// A test's result in a run's console output (`--output Detailed`): `passed Shop.Tests.CartTests.Adds (12ms)`.
static RESULT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(passed|failed|skipped|failed \(canceled\)) (.+) \(((?:\d+[dhms]+ ?)+)\)$").unwrap());
/// A stack frame's place in console output: `at Shop.Tests.CartTests.Totals() in /x/CartTests.cs:42`.
static CONSOLE_PLACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" in (.+?):(?:line )?(\d+)\s*$").unwrap());

/// The PowerShell listing the tests of `target` (a solution or project from the root): as JSON where the SDK writes it
/// (`dotnet --version` from the major that added `--list-tests json`), else as text.
pub fn list_command(target: &str) -> String {
    let base = format!("& dotnet test {} {}", target_flag(target), q(target));
    format!("$v = & dotnet --version\nif ([int](\"$v\".Trim() -split '\\.')[0] -ge 11) {{ {base} --list-tests json --no-ansi --no-progress }} else {{ {base} --list-tests --no-ansi --no-progress }}")
}

/// `--solution` for a solution, `--project` for a project.
fn target_flag(target: &str) -> &'static str {
    let lower = target.to_lowercase();
    if lower.ends_with(".sln") || lower.ends_with(".slnx") || lower.ends_with(".slnf") { "--solution" } else { "--project" }
}

/// A test's class and name from what MTP shows it as, and its method's full name (what it's run by): the class is
/// what's before its method, where the name has one (`Ns.Class.Method(x: 1)`); a name with none (MSTest's `Adds`)
/// has no class.
fn from_display(display: &str) -> (Option<String>, String, String) {
    // (Trimmed first, so the class found in it is at its start: cut by the class's length, a name with spaces before
    // it was cut inside a letter, and panicked)
    let display = display.trim();
    let base = super::without_arguments(display).trim();
    match base.rsplit_once('.') {
        Some((class, _)) => (Some(class.to_string()), display[class.len() + 1..].to_string(), base.to_string()),
        None => (None, display.to_string(), base.to_string()),
    }
}

/// The test project an assembly was built from (`path`, as the listing names it): the one whose folder it's in, else
/// the one building an assembly of its name.
fn project_of<'a>(root: &Path, path: &str, projects: &'a [Project]) -> Option<&'a Project> {
    let rel = relative_to(root, path);
    let stem = Path::new(&rel.replace('\\', "/")).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    projects
        .iter()
        .filter(|p| p.path.rsplit_once('/').is_some_and(|(dir, _)| rel.starts_with(&format!("{dir}/"))))
        .max_by_key(|p| p.path.len())
        .or_else(|| projects.iter().find(|p| p.assembly.eq_ignore_ascii_case(&stem)))
}

/// One test as listed: its unit (assembly), the project it's run through, class, name, place and full name.
#[allow(clippy::too_many_arguments)]
fn case(root: &Path, assembly: &str, target: &str, projects: &[Project], class: Option<String>, name: String, run: String, file: Option<&str>, line: Option<u32>) -> TestCase {
    let unit = Path::new(&assembly.replace('\\', "/")).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let through = project_of(root, assembly, projects).map(|p| p.path.clone()).unwrap_or_else(|| target.to_string());
    let suite = class.into_iter().filter(|c| !c.is_empty()).collect();
    // (Run through its project, and listed through `target`, its solution, which a whole run runs)
    let targets = if through == target { vec![through] } else { vec![through, target.to_string()] };
    TestCase::new(Framework::Dotnet, &unit, &unit, suite, &name, file.filter(|f| !f.is_empty()).map(|f| relative_to(root, f)), line.filter(|l| *l > 0), &run, targets)
}

/// The JSON document `dotnet test --list-tests json` wrote in `listed` (after the build's output), when there is one.
fn json_in(listed: &str) -> Option<Value> {
    let mut from = 0;
    while let Some(at) = listed[from..].find('{') {
        let start = from + at;
        if let Some(Ok(value)) = serde_json::Deserializer::from_str(&listed[start..]).into_iter::<Value>().next()
            && value["testContainers"].is_array()
        {
            return Some(value);
        }
        from = start + 1;
    }
    None
}

/// The tests MTP's `--list-tests` listed in `listed` for `target` (in the project at `root`, whose test projects are
/// `projects`), or why what it said can't be read.
pub fn parse_list(root: &Path, listed: &str, target: &str, projects: &[Project]) -> Result<Vec<TestCase>, String> {
    let listed = super::super::strip_ansi(listed);
    let mut tests: Vec<TestCase> = Vec::new();
    let mut said = 0usize;
    if let Some(doc) = json_in(&listed) {
        for container in doc["testContainers"].as_array().into_iter().flatten() {
            let assembly = container["assemblyPath"].as_str().unwrap_or_default();
            for test in container["tests"].as_array().into_iter().flatten() {
                said += 1;
                let display = test["displayName"].as_str().or_else(|| test["uid"].as_str()).unwrap_or_default();
                let (from_name, mut name, mut run) = from_display(display);
                let type_name = test["typeName"].as_str().filter(|t| !t.is_empty());
                let class = match type_name {
                    Some(t) => Some(test["namespace"].as_str().filter(|n| !n.is_empty()).map(|n| format!("{n}.{t}")).unwrap_or_else(|| t.to_string())),
                    None => from_name,
                };
                if let (Some(class), Some(method)) = (&class, test["methodName"].as_str().filter(|m| !m.is_empty())) {
                    run = format!("{class}.{method}");
                    name = display.strip_prefix(&format!("{class}.")).unwrap_or(display).to_string();
                }
                let line = test["lineNumber"].as_u64().and_then(|l| u32::try_from(l).ok());
                tests.push(case(root, assembly, target, projects, class, name, run, test["filePath"].as_str(), line));
            }
        }
    } else {
        let mut assembly: Option<String> = None;
        for line in listed.lines() {
            let trimmed = line.trim_end();
            if let Some(caps) = DISCOVERED_IN.captures(trimmed.trim()) {
                assembly = Some(caps[2].to_string());
                continue;
            }
            if let Some(caps) = DISCOVERED.captures(trimmed.trim()) {
                said = said.max(caps[1].parse().unwrap_or(0));
                assembly = None;
                continue;
            }
            let Some(assembly) = &assembly else { continue };
            if trimmed.is_empty() || !trimmed.starts_with("  ") {
                continue;
            }
            let entry = trimmed.trim();
            let (display, file, at) = match LISTED_AT.captures(entry) {
                Some(caps) => (caps.get(1).map_or("", |m| m.as_str()).to_string(), caps.get(2).map(|m| m.as_str().to_string()), caps.get(3).and_then(|m| m.as_str().parse().ok())),
                None => (entry.to_string(), None, None),
            };
            let (class, name, run) = from_display(&display);
            tests.push(case(root, assembly, target, projects, class, name, run, file.as_deref(), at));
        }
    }
    // (A test built for two frameworks is listed for each)
    let mut seen = std::collections::HashSet::new();
    tests.retain(|t| seen.insert(t.id.clone()));
    if tests.is_empty() && said > 0 {
        return Err(format!("dotnet test listed {said} tests in a form that couldn't be read."));
    }
    Ok(tests)
}

/// A value in a VSTest-style `--filter` with what the filter reads specially escaped.
fn filter_value(text: &str) -> String {
    super::filter_value(text)
}

/// A name in a `--treenode-filter` path with what the filter reads specially escaped.
fn tree_value(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\/*()|&[]=!".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// What part of a project's tests runs: all of them, or these classes and methods (each a class, or None for a test
/// listed without one, and the method's full name).
pub struct Chosen {
    pub classes: Vec<String>,
    pub methods: Vec<(Option<String>, String)>,
}

impl Chosen {
    /// What `filters` (of one project) choose: None when one of them is the whole of it.
    pub fn of(filters: &[&Filter], whole_unit: bool) -> Option<Chosen> {
        let mut chosen = Chosen { classes: Vec::new(), methods: Vec::new() };
        let add_method = |chosen: &mut Chosen, t: &TestCase| {
            let method = (t.suite.last().cloned(), t.run.clone());
            if !chosen.methods.contains(&method) {
                chosen.methods.push(method);
            }
        };
        for filter in filters {
            match filter {
                // (A project's unit is its assembly: all of it is the whole project)
                Filter::Unit(_) if whole_unit => return None,
                Filter::Unit(tests) => {
                    for t in tests {
                        match t.suite.last() {
                            Some(class) if !chosen.classes.contains(class) => chosen.classes.push(class.clone()),
                            Some(_) => {}
                            None => add_method(&mut chosen, t),
                        }
                    }
                }
                Filter::Prefix(_, suite) => {
                    let class = suite.join(".");
                    if !chosen.classes.contains(&class) {
                        chosen.classes.push(class);
                    }
                }
                Filter::Test(t) => add_method(&mut chosen, t),
            }
        }
        chosen.methods.retain(|(class, _)| !class.as_ref().is_some_and(|c| chosen.classes.contains(c)));
        Some(chosen)
    }
}

/// The filter options choosing `chosen` of a project running `kind`'s tests: one set for each `dotnet test` it takes
/// (TUnit's tree filter takes a path, so a run of several classes is one for each).
pub fn filter_options(kind: Kind, chosen: &Chosen) -> Vec<String> {
    match kind {
        Kind::XunitV3 => {
            // (Simple filters of one kind are or'd; a class is its methods: `Ns.Class.*` doesn't match `Ns.ClassB.M`)
            let mut values: Vec<String> = chosen.classes.iter().map(|c| format!("{c}.*")).collect();
            values.extend(chosen.methods.iter().map(|(class, run)| if class.is_some() { run.clone() } else { format!("*.{run}") }));
            vec![format!(" --filter-method {}", values.iter().map(|v| q(v)).collect::<Vec<_>>().join(" "))]
        }
        Kind::TUnit => {
            let mut runs: Vec<String> = Vec::new();
            let path = |class: Option<&str>, methods: &[&str]| {
                let (namespace, type_name) = match class.and_then(|c| c.rsplit_once('.')) {
                    Some((n, t)) => (tree_value(n), tree_value(t)),
                    None => (String::from("*"), class.map(tree_value).unwrap_or_else(|| String::from("*"))),
                };
                let methods = match methods {
                    [] => String::from("*"),
                    [one] => tree_value(one),
                    many => many.iter().map(|m| format!("({})", tree_value(m))).collect::<Vec<_>>().join("|"),
                };
                format!(" --treenode-filter {}", q(&format!("/*/{namespace}/{type_name}/{methods}")))
            };
            for class in &chosen.classes {
                runs.push(path(Some(class), &[]));
            }
            let mut classes: Vec<Option<&str>> = Vec::new();
            for (class, _) in &chosen.methods {
                if !classes.contains(&class.as_deref()) {
                    classes.push(class.as_deref());
                }
            }
            for class in classes {
                let methods: Vec<&str> = chosen.methods.iter().filter(|(c, _)| c.as_deref() == class).map(|(_, run)| run.rsplit('.').next().unwrap_or(run)).collect();
                runs.push(path(class, &methods));
            }
            runs
        }
        // (MSTest, NUnit and others on MTP take VSTest's filter: a class by its name and a dot, so `Cart.` doesn't run
        // `CartTotals`' tests; a test listed without a class by its name)
        _ => {
            let mut terms: Vec<String> = chosen.classes.iter().map(|c| format!("FullyQualifiedName~{}.", filter_value(c))).collect();
            terms.extend(chosen.methods.iter().map(|(class, run)| if class.is_some() { format!("FullyQualifiedName={}", filter_value(run)) } else { format!("Name={}", filter_value(run)) }));
            vec![format!(" --filter {}", q(&terms.join("|")))]
        }
    }
}

/// The `dotnet test` lines running `chosen` (None: all) of the test project `project` (or the solution or project
/// `target` when it isn't a known test project) under MTP, each writing its reports in a folder of its own made by
/// `folder`, collecting coverage into it too when `coverage`.
pub fn lines(target: &str, project: Option<&Project>, chosen: Option<&Chosen>, folder: &mut dyn FnMut() -> std::path::PathBuf, coverage: bool) -> Vec<String> {
    let kind = project.map_or(Kind::Other, |p| p.kind);
    let filters = match chosen {
        Some(chosen) => filter_options(kind, chosen),
        None => vec![String::new()],
    };
    filters
        .iter()
        .enumerate()
        .map(|(n, filter)| {
            let results = folder();
            let mut line = format!("& dotnet test {} {} --results-directory {} --no-ansi --no-progress --output Detailed", target_flag(target), q(target), q(&results.to_string_lossy()));
            // (A class after the first in one run is built already)
            if n > 0 {
                line.push_str(" --no-build");
            }
            if let Some(trx) = project.and_then(Project::trx_option) {
                line.push(' ');
                line.push_str(trx);
            }
            if coverage && let Some(collect) = project.and_then(|p| p.mtp_coverage(&results.join("coverage.cobertura.xml"))) {
                line.push_str(&collect);
            }
            line.push_str(filter);
            line
        })
        .collect()
}

/// A console duration (`1m 02s 003ms`) in milliseconds.
fn console_ms(text: &str) -> Option<u64> {
    let mut total = 0u64;
    for part in text.split_whitespace() {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        let n: u64 = digits.parse().ok()?;
        let each: u64 = match &part[digits.len()..] {
            "d" => 86_400_000,
            "h" => 3_600_000,
            "m" => 60_000,
            "s" => 1000,
            "ms" => 1,
            _ => return None,
        };
        // (A time too long to count is none: the output is the tests' own)
        total = total.checked_add(n.checked_mul(each)?)?;
    }
    Some(total)
}

/// What a run's console `output` says of `tests` (MTP's `--output Detailed` lines, each test's result with what's
/// indented under it), for the tests no report named (`reported`).
pub fn console_outcomes(root: &Path, tests: &super::Named<'_>, output: &str, reported: &std::collections::HashSet<String>) -> Vec<Outcome> {
    let output = super::super::strip_ansi(output);
    let lines: Vec<&str> = output.lines().map(|l| l.trim_end_matches('\r')).collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let Some(caps) = RESULT.captures(lines[at]) else {
            at += 1;
            continue;
        };
        let mut detail: Vec<&str> = Vec::new();
        at += 1;
        while at < lines.len() && (lines[at].starts_with(' ') || lines[at].trim().is_empty()) && !RESULT.is_match(lines[at]) {
            if !lines[at].trim().is_empty() {
                detail.push(lines[at].trim());
            }
            at += 1;
        }
        let Some(test) = tests.find(&caps[2], None) else { continue };
        if reported.contains(&test.id) {
            continue;
        }
        let verdict = match &caps[1] {
            "passed" => Verdict::Passed,
            "skipped" => Verdict::Skipped,
            _ => Verdict::Failed,
        };
        let place = detail.iter().find_map(|l| CONSOLE_PLACE.captures(l)).map(|c| (relative_to(root, c[1].trim()), c[2].parse().ok()));
        let message = (verdict == Verdict::Failed && !detail.is_empty()).then(|| super::super::cut(&super::of_row(test, &caps[2], detail.join("\n"))));
        found.push(Outcome { id: test.id.clone(), verdict, ms: console_ms(&caps[3]), message, file: place.as_ref().map(|p| p.0.clone()), line: place.and_then(|p| p.1) });
    }
    found
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A name the listing gives with spaces before it is read as the name it is, its class from its start: cut by
    /// the class's length from the untrimmed name, it was cut inside a letter and panicked.
    #[test]
    fn a_listed_name_with_spaces_before_it_is_read_from_its_start() {
        assert_eq!(from_display("  \u{e9}t\u{e9}.Adds"), (Some(String::from("\u{e9}t\u{e9}")), String::from("Adds"), String::from("\u{e9}t\u{e9}.Adds")));
        assert_eq!(from_display(" Ns.Cart.Adds(x: 1) "), (Some(String::from("Ns.Cart")), String::from("Adds(x: 1)"), String::from("Ns.Cart.Adds")));
        assert_eq!(from_display(" Adds "), (None, String::from("Adds"), String::from("Adds")));
    }

    /// A console time too long to count is no time, never an overflow.
    #[test]
    fn a_console_time_too_long_to_count_is_none() {
        assert_eq!(console_ms("1m 02s 003ms"), Some(62_003));
        assert_eq!(console_ms("18446744073709551615d"), None);
        assert_eq!(console_ms("18446744073709551615ms 1ms"), None);
    }

    /// The SDK's text listing (as it writes it before JSON): each assembly's tests under it, a place after a name
    /// where it knows one.
    pub const LISTED_TEXT: &str = "Restore complete (0.4s)\n  Shop.Tests succeeded (1.2s) → tests/Shop.Tests/bin/Debug/net9.0/Shop.Tests.dll\n\nDiscovered 3 tests in assembly - /repo/tests/Shop.Tests/bin/Debug/net9.0/Shop.Tests.dll (net9.0|x64)\n  Shop.Tests.CartTests.Adds\n  Shop.Tests.CartTests.Totals(count: 2) [/repo/tests/Shop.Tests/CartTests.cs:12]\n  Shop.Tests.PriceTests.Rounds\n\nDiscovered 3 tests.\n";

    /// A listed test as checked: its unit, classes, name, full name, file and line.
    type Placed<'a> = (&'a str, Vec<String>, &'a str, &'a str, Option<&'a str>, Option<u32>);
    /// A result as checked: its test, verdict, time, file and line.
    type Read<'a> = (&'a str, Verdict, Option<u64>, Option<&'a str>, Option<u32>);

    fn projects() -> Vec<Project> {
        vec![Project { path: String::from("tests/Shop.Tests/Shop.Tests.csproj"), assembly: String::from("Shop.Tests"), packages: vec![String::from("xunit.v3")], sdks: Vec::new(), is_test: true, kind: Kind::XunitV3 }]
    }

    /// MTP's text listing: each assembly's tests, by class, run through the test project the assembly is built from,
    /// with the place the SDK names; tests listed twice (two target frameworks) once.
    #[test]
    fn mtps_text_listing_is_read_by_class_and_project() {
        let root = Path::new("/repo");
        let twice = format!("{LISTED_TEXT}Discovered 1 tests in assembly - /repo/tests/Shop.Tests/bin/Debug/net8.0/Shop.Tests.dll (net8.0|x64)\n  Shop.Tests.CartTests.Adds\n");
        let tests = parse_list(root, &twice, "Shop.slnx", &projects()).unwrap();
        let shown: Vec<Placed> = tests.iter().map(|t| (t.unit.as_str(), t.suite.clone(), t.name.as_str(), t.run.as_str(), t.file.as_deref(), t.line)).collect();
        let cart = vec![String::from("Shop.Tests.CartTests")];
        assert_eq!(shown, vec![
            ("Shop.Tests", cart.clone(), "Adds", "Shop.Tests.CartTests.Adds", None, None),
            ("Shop.Tests", cart.clone(), "Totals(count: 2)", "Shop.Tests.CartTests.Totals", Some("tests/Shop.Tests/CartTests.cs"), Some(12)),
            ("Shop.Tests", vec![String::from("Shop.Tests.PriceTests")], "Rounds", "Shop.Tests.PriceTests.Rounds", None, None),
        ]);
        assert_eq!(tests[0].target, vec![String::from("tests/Shop.Tests/Shop.Tests.csproj"), String::from("Shop.slnx")], "run through its project, listed through its solution");
        // (MSTest names a test by its method only: it has no class)
        let mstest = "Discovered 1 tests in assembly - /repo/Ms/bin/Ms.dll (net9.0|x64)\n  Adds (1,2)\n\nDiscovered 1 tests.\n";
        let tests = parse_list(root, mstest, "Shop.slnx", &[]).unwrap();
        assert_eq!((tests[0].suite.clone(), tests[0].name.as_str(), tests[0].run.as_str(), tests[0].target.clone()), (Vec::<String>::new(), "Adds (1,2)", "Adds", vec![String::from("Shop.slnx")]));
        // (What it found but couldn't be read is said, not an empty list)
        assert!(parse_list(root, "Discovered 4 tests.\n", "Shop.slnx", &[]).is_err());
        assert_eq!(parse_list(root, "Build succeeded.\n", "Shop.slnx", &[]), Ok(Vec::new()));
    }

    /// The JSON listing (`--list-tests json`, after the build's output): class from namespace and type, run by the
    /// method's full name, a theory's case by its display name.
    #[test]
    fn mtps_json_listing_is_read_by_namespace_type_and_method() {
        let listed = r#"  Shop.Tests succeeded (1.2s)
{
  "version": "1.0",
  "testContainers": [
    {
      "assemblyPath": "/repo/tests/Shop.Tests/bin/Debug/net9.0/Shop.Tests.dll",
      "targetFramework": "net9.0",
      "architecture": "x64",
      "tests": [
        { "uid": "a1", "displayName": "Shop.Tests.CartTests.Totals(count: 2)", "namespace": "Shop.Tests", "typeName": "CartTests", "methodName": "Totals", "parameterTypeFullNames": ["System.Int32"], "traits": [], "filePath": "/repo/tests/Shop.Tests/CartTests.cs", "lineNumber": 12 },
        { "uid": "a2", "displayName": "Adds", "namespace": "Shop.Tests", "typeName": "CartTests", "methodName": "Adds", "parameterTypeFullNames": [], "traits": [], "filePath": null, "lineNumber": null }
      ]
    }
  ]
}
"#;
        let tests = parse_list(Path::new("/repo"), listed, "Shop.slnx", &projects()).unwrap();
        let shown: Vec<Placed> = tests.iter().map(|t| (t.unit.as_str(), t.suite.clone(), t.name.as_str(), t.run.as_str(), t.file.as_deref(), t.line)).collect();
        let cart = vec![String::from("Shop.Tests.CartTests")];
        assert_eq!(shown, vec![
            ("Shop.Tests", cart.clone(), "Totals(count: 2)", "Shop.Tests.CartTests.Totals", Some("tests/Shop.Tests/CartTests.cs"), Some(12)),
            ("Shop.Tests", cart.clone(), "Adds", "Shop.Tests.CartTests.Adds", None, None),
        ]);
    }

    fn listed(class: Option<&str>, name: &str, run: &str) -> TestCase {
        TestCase::new(Framework::Dotnet, "Shop.Tests", "Shop.Tests", class.map(|c| vec![c.to_string()]).unwrap_or_default(), name, None, None, run, vec![String::from("tests/Shop.Tests/Shop.Tests.csproj")])
    }

    /// Each framework's own filter, exact: xUnit.net v3's methods (a class as `Class.*`), MSTest's and NUnit's VSTest
    /// filter, TUnit's tree path (one run for each class).
    #[test]
    fn each_mtp_framework_gets_its_own_exact_filter() {
        let adds = listed(Some("Shop.Tests.CartTests"), "Adds", "Shop.Tests.CartTests.Adds");
        let rounds = listed(Some("Shop.Tests.PriceTests"), "Rounds", "Shop.Tests.PriceTests.Rounds");
        let floors = listed(Some("Shop.Tests.PriceTests"), "Floors", "Shop.Tests.PriceTests.Floors");
        let bare = listed(None, "Empties", "Empties");
        let filters = [Filter::Test(adds.clone()), Filter::Prefix(vec![rounds.clone(), floors.clone()], vec![String::from("Shop.Tests.PriceTests")]), Filter::Test(bare.clone())];
        let refs: Vec<&Filter> = filters.iter().collect();
        let chosen = Chosen::of(&refs, true).unwrap();
        assert_eq!(filter_options(Kind::XunitV3, &chosen), vec![String::from(" --filter-method 'Shop.Tests.PriceTests.*' 'Shop.Tests.CartTests.Adds' '*.Empties'")]);
        assert_eq!(filter_options(Kind::MsTest, &chosen), vec![String::from(" --filter 'FullyQualifiedName~Shop.Tests.PriceTests.|FullyQualifiedName=Shop.Tests.CartTests.Adds|Name=Empties'")]);
        assert_eq!(filter_options(Kind::NUnit, &chosen), filter_options(Kind::MsTest, &chosen));
        assert_eq!(filter_options(Kind::TUnit, &chosen), vec![
            String::from(" --treenode-filter '/*/Shop.Tests/PriceTests/*'"),
            String::from(" --treenode-filter '/*/Shop.Tests/CartTests/Adds'"),
            String::from(" --treenode-filter '/*/*/*/Empties'"),
        ]);
        let two = Chosen { classes: Vec::new(), methods: vec![(Some(String::from("Ns.C")), String::from("Ns.C.A")), (Some(String::from("Ns.C")), String::from("Ns.C.B(x)"))] };
        assert_eq!(filter_options(Kind::TUnit, &two), vec![String::from(" --treenode-filter '/*/Ns/C/(A)|(B\\(x\\))'")]);
        // (All of a project's assembly is the whole project: no filter)
        assert!(Chosen::of(&[&Filter::Unit(vec![adds.clone()])], true).is_none());
        // Each run of a project: its own results folder, its TRX, the classes after the first not built again
        let project = Project { path: String::from("tests/Shop.Tests/Shop.Tests.csproj"), assembly: String::from("Shop.Tests"), packages: vec![String::from("tunit")], sdks: Vec::new(), is_test: true, kind: Kind::TUnit };
        let mut n = 0;
        let mut folder = || {
            n += 1;
            std::path::PathBuf::from(format!("/out/dotnet-{n}"))
        };
        let made = lines(&project.path, Some(&project), Some(&chosen), &mut folder, false);
        assert_eq!(made[0], "& dotnet test --project 'tests/Shop.Tests/Shop.Tests.csproj' --results-directory '/out/dotnet-1' --no-ansi --no-progress --output Detailed --report-trx --treenode-filter '/*/Shop.Tests/PriceTests/*'");
        assert!(made[1].contains("--results-directory '/out/dotnet-2' --no-ansi --no-progress --output Detailed --no-build --report-trx"), "{}", made[1]);
    }

    /// Without a TRX report, each test's result, time and failure come from the console output.
    #[test]
    fn mtps_console_output_gives_results_where_no_report_does() {
        let adds = listed(Some("Shop.Tests.CartTests"), "Adds", "Shop.Tests.CartTests.Adds");
        let totals = listed(Some("Shop.Tests.CartTests"), "Totals(count: 2)", "Shop.Tests.CartTests.Totals");
        let skipped = listed(None, "Later", "Later");
        let output = "\u{1b}[32mpassed\u{1b}[m Shop.Tests.CartTests.Adds \u{1b}[90m(12ms)\u{1b}[m\nfailed Shop.Tests.CartTests.Totals(count: 2) (1s 050ms)\n  Assert.Equal() Failure: Values differ\n  Expected: 2\n    at Shop.Tests.CartTests.Totals(Int32 count) in /repo/tests/CartTests.cs:42\n\nskipped Later (0ms)\nTest run summary: Failed!\n";
        let all = super::super::Named::new(&[&adds, &totals, &skipped]);
        let found = console_outcomes(Path::new("/repo"), &all, output, &Default::default());
        let shown: Vec<Read> = found.iter().map(|o| (o.id.as_str(), o.verdict, o.ms, o.file.as_deref(), o.line)).collect();
        assert_eq!(shown, vec![
            (adds.id.as_str(), Verdict::Passed, Some(12), None, None),
            (totals.id.as_str(), Verdict::Failed, Some(1050), Some("tests/CartTests.cs"), Some(42)),
            (skipped.id.as_str(), Verdict::Skipped, Some(0), None, None),
        ]);
        assert!(found[1].message.as_deref().unwrap().starts_with("Assert.Equal() Failure: Values differ\nExpected: 2"));
        let reported = [adds.id.clone()].into_iter().collect();
        assert_eq!(console_outcomes(Path::new("/repo"), &all, output, &reported).len(), 2, "a report's result stands");
        assert_eq!(list_command("Shop.slnx"), "$v = & dotnet --version\nif ([int](\"$v\".Trim() -split '\\.')[0] -ge 11) { & dotnet test --solution 'Shop.slnx' --list-tests json --no-ansi --no-progress } else { & dotnet test --solution 'Shop.slnx' --list-tests --no-ansi --no-progress }");
    }
}
