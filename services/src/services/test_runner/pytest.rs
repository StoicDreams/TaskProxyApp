//! Python's tests through pytest: listed with `pytest --collect-only -q` (a node id each), run by node id, and read
//! from the JUnit XML pytest writes with `--junitxml`. The project's own `.venv` (or `venv`) pytest is used when there
//! is one.

use super::{Filter, Framework, Lister, Outcome, TestCase, Verdict, q};
use regex::Regex;
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

/// A place in a Python traceback as pytest prints it: `tests/test_math.py:12: AssertionError`.
static PLACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^(\S+\.py):(\d+):").unwrap());

/// Whether the project at `root` is set up for pytest.
pub fn found(root: &Path) -> bool {
    let says = |file: &str, what: &str| std::fs::read_to_string(root.join(file)).is_ok_and(|t| t.contains(what));
    root.join("pytest.ini").is_file() || root.join("conftest.py").is_file() || says("pyproject.toml", "[tool.pytest") || says("setup.cfg", "[tool:pytest]") || says("tox.ini", "[pytest]")
}

/// pytest as the project at `root` runs it: its virtual environment's, else the one on the PATH.
pub fn program(root: &Path) -> String {
    for venv in [".venv", "venv"] {
        for path in ["bin/pytest", "Scripts/pytest.exe"] {
            if root.join(venv).join(path).is_file() {
                return format!("./{venv}/{path}");
            }
        }
    }
    String::from("pytest")
}

/// The tests in `listed` (`pytest --collect-only -q`'s answer) of the project at `root`.
pub fn parse_list(root: &Path, listed: &str) -> Vec<TestCase> {
    let mut texts: HashMap<String, Vec<String>> = HashMap::new();
    super::strip_ansi(listed)
        .lines()
        .map(str::trim_end)
        .filter(|l| l.contains("::") && !l.starts_with(' ') && !l.contains(' '))
        .filter_map(|id| {
            let parts: Vec<String> = id.split("::").map(String::from).collect();
            let (name, rest) = parts.split_last()?;
            let (file, suite) = rest.split_first()?;
            let bare = name.split('[').next().unwrap_or(name);
            let lines = texts.entry(file.clone()).or_insert_with(|| std::fs::read_to_string(root.join(file)).map(|t| t.lines().map(String::from).collect()).unwrap_or_default());
            let line = lines.iter().position(|l| l.trim_start().starts_with(&format!("def {bare}(")) || l.trim_start().starts_with(&format!("async def {bare}("))).map(|at| at as u32 + 1);
            Some(TestCase::new(Framework::Pytest, file, file, suite.to_vec(), name, Some(file.clone()), line, id, Vec::new()))
        })
        .collect()
}

pub fn list(lister: &Lister) -> Result<Vec<TestCase>, String> {
    let listed = lister.command(&format!("& {} --collect-only -q", q(&program(lister.root))))?;
    Ok(parse_list(lister.root, &listed))
}

/// The PowerShell that runs `filters` of the project at `root`'s pytest tests (None: all), writing results in `dir`.
pub fn script(root: &Path, filters: Option<&[Filter]>, dir: &Path) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for filter in filters.into_iter().flatten() {
        ids.push(match filter {
            Filter::Unit(tests) => tests[0].unit.clone(),
            Filter::Prefix(tests, suite) => format!("{}::{}", tests[0].unit, suite.join("::")),
            Filter::Test(t) => t.run.clone(),
        });
    }
    let ids: String = ids.iter().map(|i| format!(" {}", q(i))).collect();
    vec![format!("& {}{ids} --junitxml={}", q(&program(root)), q(&dir.join("pytest.xml").to_string_lossy()))]
}

/// JUnit's class name for a pytest test: its file's module path, then its classes.
fn class_name(test: &TestCase) -> String {
    let module = test.unit.strip_suffix(".py").unwrap_or(&test.unit).replace(['/', '\\'], ".");
    std::iter::once(module).chain(test.suite.iter().cloned()).collect::<Vec<_>>().join(".")
}

/// What pytest's JUnit XML in `dir` says of `tests` (the project at `root`'s).
pub fn outcomes(root: &Path, tests: &[TestCase], dir: &Path) -> Vec<Outcome> {
    let by: HashMap<(String, &str), &TestCase> = tests.iter().filter(|t| t.framework == Framework::Pytest).map(|t| ((class_name(t), t.name.as_str()), t)).collect();
    let mut found = Vec::new();
    for text in super::files_in(dir, "pytest", ".xml") {
        let Ok(root_element) = super::xml::parse(&text) else { continue };
        let mut cases = Vec::new();
        root_element.descendants("testcase", &mut cases);
        for case in cases {
            let key = (case.attr("classname").unwrap_or_default().to_string(), case.attr("name").unwrap_or_default());
            let Some(test) = by.get(&key) else { continue };
            let failure = case.child("failure").or(case.child("error"));
            let verdict = if failure.is_some() { Verdict::Failed } else if case.child("skipped").is_some() { Verdict::Skipped } else { Verdict::Passed };
            let trace = failure.map(|f| f.text()).unwrap_or_default();
            let place = PLACE.captures_iter(&trace).last().map(|c| (super::relative_to(root, &c[1]), c[2].parse().ok()));
            let message = failure.map(|f| {
                let said = f.attr("message").unwrap_or_default();
                if trace.trim().is_empty() { said.to_string() } else { format!("{said}\n\n{}", trace.trim()) }
            });
            found.push(Outcome {
                id: test.id.clone(),
                verdict,
                ms: case.attr("time").and_then(|t| t.parse::<f64>().ok()).map(|s| (s * 1000.0).round() as u64),
                message: message.map(|m| super::cut(m.trim())),
                file: place.as_ref().map(|p| p.0.clone()),
                line: place.and_then(|p| p.1),
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("tests")).unwrap();
        std::fs::write(dir.path().join("pyproject.toml"), "[tool.pytest.ini_options]\n").unwrap();
        std::fs::write(dir.path().join("tests/test_math.py"), "import pytest\n\nclass TestAdd:\n    def test_one(self):\n        assert 1\n\ndef test_two(x):\n    pass\n").unwrap();
        dir
    }

    #[test]
    fn pytests_node_ids_are_listed_in_their_files_and_run_by_id() {
        let dir = project();
        assert!(found(dir.path()));
        assert_eq!(program(dir.path()), "pytest");
        let tests = parse_list(dir.path(), "tests/test_math.py::TestAdd::test_one\ntests/test_math.py::test_two[1-2]\n\n2 tests collected in 0.01s\n");
        let shown: Vec<(&str, Vec<String>, &str, Option<u32>)> = tests.iter().map(|t| (t.group.as_str(), t.suite.clone(), t.name.as_str(), t.line)).collect();
        assert_eq!(shown, vec![("tests/test_math.py", vec![String::from("TestAdd")], "test_one", Some(4)), ("tests/test_math.py", vec![], "test_two[1-2]", Some(7))]);
        let out = dir.path().join("out");
        let line = &script(dir.path(), Some(&[Filter::Prefix(vec![tests[0].clone()], vec![String::from("TestAdd")]), Filter::Test(tests[1].clone())]), &out)[0];
        assert!(line.starts_with("& 'pytest' 'tests/test_math.py::TestAdd' 'tests/test_math.py::test_two[1-2]' --junitxml="), "{line}");
        std::fs::create_dir_all(dir.path().join(".venv/bin")).unwrap();
        std::fs::write(dir.path().join(".venv/bin/pytest"), "").unwrap();
        assert_eq!(program(dir.path()), "./.venv/bin/pytest");
    }

    #[test]
    fn pytests_junit_results_give_each_tests_result_and_failing_line() {
        let dir = project();
        let tests = parse_list(dir.path(), "tests/test_math.py::TestAdd::test_one\ntests/test_math.py::test_two[1-2]\n");
        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("pytest.xml"), r#"<?xml version="1.0"?><testsuites><testsuite name="pytest">
<testcase classname="tests.test_math.TestAdd" name="test_one" time="0.012"><failure message="assert 0">def test_one(self):
&gt;       assert 0
E       assert 0

tests/test_math.py:5: AssertionError</failure></testcase>
<testcase classname="tests.test_math" name="test_two[1-2]" time="0.001"/>
</testsuite></testsuites>"#).unwrap();
        let found = outcomes(dir.path(), &tests, &out);
        assert_eq!((found[0].id.as_str(), found[0].verdict, found[0].ms), (tests[0].id.as_str(), Verdict::Failed, Some(12)));
        assert_eq!((found[0].file.as_deref(), found[0].line), (Some("tests/test_math.py"), Some(5)));
        assert!(found[0].message.as_deref().unwrap().starts_with("assert 0"));
        assert_eq!((found[1].id.as_str(), found[1].verdict), (tests[1].id.as_str(), Verdict::Passed));
    }
}
