//! JavaScript's tests: Vitest's (`vitest list --json`, run with its JSON reporter) and Playwright's (`playwright test
//! --list --reporter=json`, run with its JSON reporter), each through `npx` in the project's root.

use super::{Filter, Framework, Lister, Outcome, TestCase, Verdict, q, strip_ansi};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

/// A place in a script file, as a stack names it: `file.ts:12:5`.
static PLACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"((?:[A-Za-z]:)?[^\s():'`]+\.(?:[cm]?[jt]sx?)):(\d+):\d+").unwrap());

const VITEST_CONFIGS: &[&str] = &["vitest.config.ts", "vitest.config.js", "vitest.config.mts", "vitest.config.mjs", "vitest.config.cts", "vitest.config.cjs"];
const PLAYWRIGHT_CONFIGS: &[&str] = &["playwright.config.ts", "playwright.config.js", "playwright.config.mts", "playwright.config.mjs", "playwright.config.cjs"];

/// Whether the project at `root` has `package` among its root `package.json`'s packages.
pub(super) fn has_package(root: &Path, package: &str) -> bool {
    std::fs::read_to_string(root.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .is_some_and(|p| ["dependencies", "devDependencies"].iter().any(|k| p[k].get(package).is_some()))
}

/// A Vitest workspace's own file at the root, naming a monorepo's projects (newer Vitest names them in its config's
/// `test.projects`, which a config at the root finds).
const VITEST_WORKSPACES: &[&str] = &["vitest.workspace.ts", "vitest.workspace.js", "vitest.workspace.mts", "vitest.workspace.mjs", "vitest.workspace.json", "vitest.projects.ts", "vitest.projects.js"];

/// Whether the project at `root` is a Vitest workspace: a workspace file, or `projects` in its root config, so a run
/// at the root runs (and covers) every project of it.
pub fn vitest_workspace(root: &Path) -> bool {
    VITEST_WORKSPACES.iter().any(|c| root.join(c).is_file()) || VITEST_CONFIGS.iter().any(|c| std::fs::read_to_string(root.join(c)).is_ok_and(|t| t.contains("projects:") || t.contains("workspace:")))
}

pub fn vitest_found(root: &Path) -> bool {
    VITEST_CONFIGS.iter().any(|c| root.join(c).is_file()) || VITEST_WORKSPACES.iter().any(|c| root.join(c).is_file()) || has_package(root, "vitest")
}

pub fn playwright_found(root: &Path) -> bool {
    PLAYWRIGHT_CONFIGS.iter().any(|c| root.join(c).is_file())
}

/// The JSON in `text`, from its first `open` to its last `close` (tools print notes around it).
fn json_in(text: &str, open: char, close: char) -> Result<Value, String> {
    let text = strip_ansi(text);
    let (Some(from), Some(to)) = (text.find(open), text.rfind(close)) else {
        return Err(String::from("its list couldn't be read."));
    };
    // (A `close` before the first `open`, as in a note printed around nothing, is no list: cutting there panicked)
    let inside = text.get(from..=to).ok_or_else(|| String::from("its list couldn't be read."))?;
    serde_json::from_str(inside).map_err(|_| String::from("its list couldn't be read."))
}

/// The line (from 1) of `file` in the project at `root` that names `title` in quotes.
fn line_naming(root: &Path, file: &str, title: &str, texts: &mut HashMap<String, Vec<String>>) -> Option<u32> {
    let lines = texts.entry(file.to_string()).or_insert_with(|| std::fs::read_to_string(root.join(file)).map(|t| t.lines().map(String::from).collect()).unwrap_or_default());
    let quoted = ['\'', '"', '`'].map(|c| format!("{c}{title}{c}"));
    lines.iter().position(|l| quoted.iter().any(|q| l.contains(q.as_str()))).map(|at| at as u32 + 1)
}

/// Whether what Vitest listed as a test named `name` (as written) is only a call in `lines` on something whose name
/// starts with "test", as `tested.includes(name)` is: Vitest finds tests by reading the source, takes every such call
/// for one, and no run ever has a result for it (2026-12-23). `location` is where Vitest says it is. A call on what makes
/// tests (`test.only('…')`, `testKit.describe('…')`) is one, and so is any whose place can't be read.
fn only_a_call(lines: &[String], location: &Value, name: &str) -> bool {
    static MEMBER_CALL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_$][\w$]*(?:\s*\??\.\s*[A-Za-z_$][\w$]*)*\s*\??\.\s*([A-Za-z_$][\w$]*)\s*\(\s*['\x22`]?").unwrap());
    const MAKES_TESTS: &[&str] = &["test", "it", "describe", "suite", "skip", "only", "todo", "concurrent", "sequential", "fails", "shuffle", "each", "for", "skipIf", "runIf"];
    let (Some(line), Some(column)) = (location["line"].as_u64().and_then(|l| usize::try_from(l).ok()), location["column"].as_u64().and_then(|c| usize::try_from(c).ok())) else { return false };
    let Some(first) = line.checked_sub(1).and_then(|at| lines.get(at)) else { return false };
    // (Its column counts as JavaScript does, in UTF-16 units from 1; a call's name may be a few lines on)
    let units: Vec<u16> = first.encode_utf16().skip(column.saturating_sub(1)).collect();
    let mut from = String::from_utf16_lossy(&units);
    for next in lines.iter().skip(line).take(4) {
        from.push('\n');
        from.push_str(next);
    }
    MEMBER_CALL.captures(&from).is_some_and(|c| !MAKES_TESTS.contains(&&c[1]) && from[c[0].len()..].starts_with(name))
}

/// Vitest's tests in `listed` (`vitest list --json`'s answer) of the project at `root`.
pub fn parse_vitest_list(root: &Path, listed: &str) -> Result<Vec<TestCase>, String> {
    let list = json_in(listed, '[', ']')?;
    let mut texts = HashMap::new();
    Ok(list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let file = super::relative_to(root, t["file"].as_str()?);
            // (The list is read from the source, so its names are as written there: found by that text, named as
            // the run names them, its escapes undone)
            let written: Vec<&str> = t["name"].as_str()?.split(" > ").collect();
            let line = line_naming(root, &file, written.last()?, &mut texts);
            if texts.get(&file).is_some_and(|lines| only_a_call(lines, &t["location"], written[written.len() - 1])) {
                return None;
            }
            let parts: Vec<String> = written.iter().map(|p| js_unescape(p)).collect();
            let (name, suite) = parts.split_last()?;
            Some(TestCase::new(Framework::Vitest, &file, &file, suite.to_vec(), name, Some(file.clone()), line, &parts.join(" "), Vec::new()))
        })
        .collect())
}

pub fn list_vitest(lister: &Lister) -> Result<Vec<TestCase>, String> {
    parse_vitest_list(lister.root, &lister.command("& npx vitest list --json")?)
}

/// `text` with what a JavaScript pattern reads specially escaped.
fn js_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\^$.*+?()[]{}|/".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A name as a JavaScript string literal writes it, its escapes undone: `site\'s` is `site's`.
fn js_unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// A listed name's pieces around its template's `${…}` parts, which the list (read from the source) leaves as written
/// and the run fills in: none when it has none.
fn template_pieces(name: &str) -> Option<Vec<&str>> {
    static FILLED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$\{[^}]*\}").unwrap());
    FILLED.is_match(name).then(|| FILLED.split(name).collect())
}

/// Whether a name the run gave, `ran`, is a listed name's template (`template_pieces`) filled in.
fn fills(pieces: &[&str], ran: &str) -> bool {
    let pattern = format!("^{}$", pieces.iter().map(|p| regex::escape(p)).collect::<Vec<_>>().join(".*?"));
    Regex::new(&pattern).is_ok_and(|r| r.is_match(ran))
}

/// Whether a listed Vitest test is named by a value (`test(url, ...)` in a loop): the list, read from the source,
/// names it by the expression, which the source never writes as text, while the run names it by each value.
fn named_by_value(test: &TestCase) -> bool {
    static EXPRESSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_$][\w$]*(\.[A-Za-z_$][\w$]*)*$").unwrap());
    test.framework == Framework::Vitest && test.line.is_none() && EXPRESSION.is_match(&test.name)
}

/// A pattern matching a full name of Vitest's (its blocks' and its own, spaced) exactly, or every one starting with
/// a block's path.
fn name_pattern(filter: &Filter) -> String {
    match filter {
        Filter::Prefix(_, suite) => format!("^{} ", js_escape(&suite.join(" "))),
        // (A name filled in by a template matches whatever it was filled with)
        // (One named by a value is whichever its values name: every test of its block)
        Filter::Test(t) if named_by_value(t) => match t.suite.is_empty() {
            true => String::from("^"),
            false => format!("^{} ", js_escape(&t.suite.join(" "))),
        },
        Filter::Test(t) => match template_pieces(&t.run) {
            Some(pieces) => format!("^{}$", pieces.iter().map(|p| js_escape(p)).collect::<Vec<_>>().join(".*")),
            None => format!("^{}$", js_escape(&t.run)),
        },
        Filter::Unit(_) => String::from("^"),
    }
}

/// What a run sets first: every test it asks for runs, where a project keeps a test cache that skips those whose files
/// haven't changed (the Stoic Dreams sites' `TEST_CACHE`, which still records what passes): skipped, they showed as
/// skipped, not passed.
const EVERY_TEST: &str = "$env:TEST_CACHE = '0'";

/// The PowerShell that runs `filters` of Vitest's tests (None: all), writing results in `dir`.
pub fn vitest_script(filters: Option<&[Filter]>, dir: &Path) -> Vec<String> {
    let out = |n: usize| q(&dir.join(format!("vitest-{n}.json")).to_string_lossy());
    let run = |n: usize, rest: &str| format!("& npx vitest run{rest} --reporter=default --reporter=json --outputFile.json={}", out(n));
    let Some(filters) = filters else { return vec![EVERY_TEST.to_string(), run(0, "")] };
    let mut lines = vec![EVERY_TEST.to_string()];
    let whole: Vec<String> = filters.iter().filter(|f| matches!(f, Filter::Unit(_))).map(|f| q(&f.first().unit)).collect();
    if !whole.is_empty() {
        lines.push(run(1, &format!(" {}", whole.join(" "))));
    }
    let partial: Vec<&Filter> = filters.iter().filter(|f| !matches!(f, Filter::Unit(_))).collect();
    if !partial.is_empty() {
        let mut files: Vec<String> = partial.iter().map(|f| f.first().unit.clone()).collect();
        files.dedup();
        let pattern = partial.iter().map(|f| name_pattern(f)).collect::<Vec<_>>().join("|");
        lines.push(run(2, &format!(" {} -t {}", files.iter().map(|f| q(f)).collect::<Vec<_>>().join(" "), q(&pattern))));
    }
    lines
}

/// The first place in `text` in the project at `root` that isn't a package's.
fn place_in(root: &Path, text: &str) -> Option<(String, Option<u32>)> {
    PLACE.captures_iter(text).find(|c| !c[1].contains("node_modules")).map(|c| (super::relative_to(root, c[1].trim_start_matches("file://")), c[2].parse().ok()))
}

/// What Vitest's JSON results in `dir` say of the project at `root`'s tests.
/// A test the run named by a listed template's filled-in name (`template_pieces`) keeps the listed test's id.
pub fn vitest_outcomes(root: &Path, tests: &[TestCase], dir: &Path) -> Vec<Outcome> {
    let templates: Vec<(&TestCase, Vec<&str>)> = tests.iter().filter(|t| t.framework == Framework::Vitest).filter_map(|t| template_pieces(&t.name).map(|p| (t, p))).collect();
    let ids: std::collections::HashSet<&str> = tests.iter().map(|t| t.id.as_str()).collect();
    let by_value: Vec<&TestCase> = tests.iter().filter(|t| named_by_value(t)).collect();
    // (A name no listed test has is the run's name for one named by a value, in its file and block)
    let listed = |unit: &str, suite: &[String], name: &str| -> String {
        let id = templates
            .iter()
            .find(|(t, pieces)| t.unit == unit && t.suite == suite && fills(pieces, name))
            .map_or_else(|| TestCase::id_of(Framework::Vitest, unit, suite, name), |(t, _)| t.id.clone());
        if ids.contains(id.as_str()) {
            return id;
        }
        by_value.iter().find(|t| t.unit == unit && t.suite == suite).map_or(id, |t| t.id.clone())
    };
    let mut found = Vec::new();
    for text in super::files_in(dir, "vitest-", ".json") {
        let Ok(report) = serde_json::from_str::<Value>(&text) else { continue };
        for file in report["testResults"].as_array().into_iter().flatten() {
            let unit = super::relative_to(root, file["name"].as_str().unwrap_or_default());
            for a in file["assertionResults"].as_array().into_iter().flatten() {
                let suite: Vec<String> = a["ancestorTitles"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
                let name = a["title"].as_str().unwrap_or_default();
                let verdict = match a["status"].as_str() {
                    Some("passed") => Verdict::Passed,
                    Some("failed") => Verdict::Failed,
                    _ => Verdict::Skipped,
                };
                let message = a["failureMessages"].as_array().and_then(|m| m.first()).and_then(Value::as_str).map(strip_ansi);
                let place = message.as_deref().and_then(|m| place_in(root, m));
                found.push(Outcome {
                    id: listed(&unit, &suite, name),
                    verdict,
                    ms: a["duration"].as_f64().map(|d| d.round() as u64),
                    message: message.filter(|_| verdict == Verdict::Failed).map(|m| super::cut(&m)),
                    file: place.as_ref().map(|p| p.0.clone()),
                    line: place.and_then(|p| p.1),
                });
            }
        }
    }
    found
}

/// Every spec in Playwright's JSON report `report` (its list, or its results): its file (from the project at `root`),
/// its blocks' titles, and itself.
fn playwright_specs<'a>(root: &Path, report: &'a Value) -> Vec<(String, Vec<String>, &'a Value)> {
    fn walk<'a>(suite: &'a Value, titles: &mut Vec<String>, top: bool, base: &Path, root: &Path, out: &mut Vec<(String, Vec<String>, &'a Value)>) {
        if !top {
            titles.push(suite["title"].as_str().unwrap_or_default().to_string());
        }
        for spec in suite["specs"].as_array().into_iter().flatten() {
            let file = spec["file"].as_str().unwrap_or_default();
            out.push((super::relative_to(root, &base.join(file).to_string_lossy()), titles.clone(), spec));
        }
        for inner in suite["suites"].as_array().into_iter().flatten() {
            walk(inner, titles, false, base, root, out);
        }
        if !top {
            titles.pop();
        }
    }
    let base = report["config"]["rootDir"].as_str().map(std::path::PathBuf::from).unwrap_or_else(|| root.to_path_buf());
    let mut out = Vec::new();
    for suite in report["suites"].as_array().into_iter().flatten() {
        walk(suite, &mut Vec::new(), true, &base, root, &mut out);
    }
    out
}

/// Playwright's tests in `listed` (`playwright test --list --reporter=json`'s answer) of the project at `root`.
pub fn parse_playwright_list(root: &Path, listed: &str) -> Result<Vec<TestCase>, String> {
    let report = json_in(listed, '{', '}')?;
    Ok(playwright_specs(root, &report)
        .into_iter()
        .map(|(file, suite, spec)| {
            let name = spec["title"].as_str().unwrap_or_default();
            let line = spec["line"].as_u64().map(|l| l as u32);
            TestCase::new(Framework::Playwright, &file, &file, suite, name, Some(file.clone()), line, name, Vec::new())
        })
        .collect())
}

pub fn list_playwright(lister: &Lister) -> Result<Vec<TestCase>, String> {
    parse_playwright_list(lister.root, &lister.command("& npx playwright test --list --reporter=json")?)
}

/// A pattern matching the name Playwright's `--grep` looks in (the project, the file, its blocks and the test, spaced,
/// with any tags after what they're on) of a filter's test exactly, or of every test under a block's path. The file's
/// name is in it, so a test of the same name in another file asked for isn't run too.
fn grep_pattern(filter: &Filter) -> String {
    const TAGS: &str = r"( @\S+)*";
    let test = filter.first();
    let file = test.unit.rsplit('/').next().unwrap_or(&test.unit);
    let (blocks, name) = match filter {
        Filter::Prefix(_, suite) => (suite, None),
        _ => (&test.suite, Some(&test.name)),
    };
    // (A block without a title isn't in the name)
    let path: Vec<String> = [file].into_iter().chain(blocks.iter().map(String::as_str).filter(|b| !b.is_empty())).chain(name.map(String::as_str)).map(js_escape).collect();
    let end = if name.is_some() { "$" } else { " " };
    format!(r"(^|[ /\\]){}{TAGS}{end}", path.join(&format!("{TAGS} ")))
}

/// The PowerShell that runs `filters` of Playwright's tests (None: all), writing results in `dir`: whole files in one
/// run, tests by their names in another. Never by their lines, which move as their file is edited after it was listed
/// (2026-12-21: running a failed test again after editing its file found no tests, or ran another one).
pub fn playwright_script(filters: Option<&[Filter]>, dir: &Path) -> Vec<String> {
    let run = |report: &str, args: &str| {
        [
            format!("$env:PLAYWRIGHT_JSON_OUTPUT_NAME = {}", q(&dir.join(report).to_string_lossy())),
            // (Quoted: a bare comma joins words into a list, given to Playwright as two arguments where the shell running
            // it splits it, which took `json` for a test file and found none)
            format!("& npx playwright test{args} '--reporter=list,json'"),
        ]
    };
    let Some(filters) = filters else { return run("playwright.json", "").to_vec() };
    let (whole, partial): (Vec<&Filter>, Vec<&Filter>) = filters.iter().partition(|f| matches!(f, Filter::Unit(_)));
    let files = |of: &[&Filter]| {
        let mut files: Vec<&str> = of.iter().map(|f| f.first().unit.as_str()).collect();
        files.dedup();
        files.iter().map(|f| format!(" {}", q(f))).collect::<String>()
    };
    let mut lines = Vec::new();
    if !whole.is_empty() {
        lines.extend(run("playwright-1.json", &files(&whole)));
    }
    if !partial.is_empty() {
        let pattern = partial.iter().map(|f| grep_pattern(f)).collect::<Vec<_>>().join("|");
        lines.extend(run("playwright-2.json", &format!("{} --grep {}", files(&partial), q(&pattern))));
    }
    lines
}

/// What Playwright's JSON results in `dir` say of the project at `root`'s tests: a spec failed when any of its runs
/// (one per browser project) didn't go as expected.
pub fn playwright_outcomes(root: &Path, dir: &Path) -> Vec<Outcome> {
    let mut found = Vec::new();
    for text in super::files_in(dir, "playwright", ".json") {
        let Ok(report) = serde_json::from_str::<Value>(&text) else { continue };
        for (file, suite, spec) in playwright_specs(root, &report) {
            let tests: Vec<&Value> = spec["tests"].as_array().into_iter().flatten().collect();
            let failed = tests.iter().any(|t| t["status"] == "unexpected");
            let skipped = !tests.is_empty() && tests.iter().all(|t| t["status"] == "skipped");
            let results: Vec<&Value> = tests.iter().filter_map(|t| t["results"].as_array().and_then(|r| r.last())).collect();
            let error = results.iter().find_map(|r| r.get("error").filter(|e| !e.is_null()));
            let place = error.and_then(|e| e["location"]["file"].as_str().map(|f| (super::relative_to(root, f), e["location"]["line"].as_u64().map(|l| l as u32))));
            found.push(Outcome {
                id: TestCase::id_of(Framework::Playwright, &file, &suite, spec["title"].as_str().unwrap_or_default()),
                verdict: if failed { Verdict::Failed } else if skipped { Verdict::Skipped } else { Verdict::Passed },
                ms: Some(results.iter().filter_map(|r| r["duration"].as_u64()).fold(0u64, u64::saturating_add)),
                message: error.filter(|_| failed).and_then(|e| e["message"].as_str()).map(|m| super::cut(&strip_ansi(m))),
                file: place.as_ref().filter(|_| failed).map(|p| p.0.clone()),
                line: place.filter(|_| failed).and_then(|p| p.1),
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// What a tool printed with a `]` before any `[` (a note, and no list) can't be read, and says so: it was cut from
    /// the `[` back to the `]`, which panicked.
    #[test]
    fn a_closing_bracket_before_any_opening_one_is_no_list() {
        assert!(json_in("done] see [the notes", '[', ']').is_err());
        assert!(json_in("} {", '{', '}').is_err());
        assert_eq!(json_in("note [1, 2] end", '[', ']').unwrap(), json!([1, 2]));
    }

    /// Times in a report too long to add up are the longest there is, never an overflow.
    #[test]
    fn a_playwright_reports_times_too_long_to_add_are_still_read() {
        let dir = tempfile::tempdir().unwrap();
        let result = json!({ "duration": u64::MAX, "status": "passed" });
        let report = json!({ "suites": [{ "title": "a.spec.ts", "specs": [{ "title": "opens", "file": "a.spec.ts", "tests": [{ "status": "expected", "results": [result] }, { "status": "expected", "results": [result] }] }] }] });
        std::fs::write(dir.path().join("playwright.json"), report.to_string()).unwrap();
        let found = playwright_outcomes(dir.path(), dir.path());
        assert_eq!((found.len(), found[0].verdict, found[0].ms), (1, Verdict::Passed, Some(u64::MAX)));
    }

    /// `vitest list` reads names from the source, as written there (`site\\'s`, `${MIN} to ${MAX}`), where the run
    /// names them as they are (`site's`, `50 to 160`): no such test ever found its result. An escape is undone when
    /// listed; a template's test keeps its listed id when the run fills it in, and is run by a name it fills.
    #[test]
    fn names_written_with_escapes_or_templates_find_their_results() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("tests/unit")).unwrap();
        std::fs::write(dir.path().join("tests/unit/site.test.mjs"), "test('this site\\'s map', () => {});\ntest(`a description of ${MIN} to ${MAX} letters`, () => {});\n").unwrap();
        let file = dir.path().join("tests/unit/site.test.mjs").to_string_lossy().to_string();
        let listed = json!([
            { "name": "site files > this site\\'s map", "file": file },
            { "name": "site files > a description of ${MIN} to ${MAX} letters", "file": file }
        ]);
        let tests = parse_vitest_list(dir.path(), &listed.to_string()).unwrap();
        assert_eq!((tests[0].name.as_str(), tests[0].line), ("this site's map", Some(1)));
        assert_eq!(tests[1].line, Some(2));
        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let result = |title: &str| json!({ "ancestorTitles": ["site files"], "title": title, "status": "passed", "duration": 1 });
        let report = json!({ "testResults": [{ "name": file, "assertionResults": [result("this site's map"), result("a description of 50 to 160 letters"), result("a description of 5 letters")] }] });
        std::fs::write(out.join("vitest-0.json"), report.to_string()).unwrap();
        let ids: Vec<String> = vitest_outcomes(dir.path(), &tests, &out).into_iter().map(|o| o.id).collect();
        assert_eq!(&ids[..2], &[tests[0].id.clone(), tests[1].id.clone()]);
        // (One the template doesn't fill isn't it)
        assert_ne!(ids[2], tests[1].id);
        let lines = vitest_script(Some(&[Filter::Test(tests[1].clone())]), &out).join("\n");
        assert!(lines.contains("^site files a description of .* to .* letters$"), "{lines}");
    }

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("tests/unit")).unwrap();
        std::fs::write(dir.path().join("tests/unit/math.test.ts"), "import { describe, it } from 'vitest';\ndescribe('math', () => {\n  it('adds', () => {});\n  it(\"divides\", () => {});\n});\n").unwrap();
        std::fs::write(dir.path().join("package.json"), r#"{ "devDependencies": { "vitest": "2.3.0" } }"#).unwrap();
        dir
    }

    #[test]
    fn vitest_is_found_by_its_config_or_package_and_its_list_is_read() {
        let dir = project();
        assert!(vitest_found(dir.path()) && !playwright_found(dir.path()));
        let root = dir.path().to_string_lossy().replace('\\', "/");
        let listed = format!("Some note\n[{{\"name\":\"math > adds\",\"file\":\"{root}/tests/unit/math.test.ts\"}},{{\"name\":\"math > divides\",\"file\":\"{root}/tests/unit/math.test.ts\"}}]\n");
        let tests = parse_vitest_list(dir.path(), &listed).unwrap();
        type Shown<'a> = (&'a str, &'a [String], &'a str, Option<u32>, &'a str);
        let shown: Vec<Shown> = tests.iter().map(|t| (t.group.as_str(), t.suite.as_slice(), t.name.as_str(), t.line, t.run.as_str())).collect();
        let math = [String::from("math")];
        assert_eq!(shown, vec![("tests/unit/math.test.ts", &math[..], "adds", Some(3), "math adds"), ("tests/unit/math.test.ts", &math[..], "divides", Some(4), "math divides")]);
        assert!(parse_vitest_list(dir.path(), "no list here").is_err());
    }

    #[test]
    fn vitest_runs_whole_files_apart_from_named_tests_and_reads_its_results() {
        let dir = project();
        let root = dir.path().to_string_lossy().replace('\\', "/");
        let listed = format!("[{{\"name\":\"math > adds\",\"file\":\"{root}/tests/unit/math.test.ts\"}}]");
        let tests = parse_vitest_list(dir.path(), &listed).unwrap();
        let out = dir.path().join("out");
        let lines = vitest_script(Some(&[Filter::Test(tests[0].clone()), Filter::Unit(vec![tests[0].clone()])]), &out);
        // (Every test asked for runs, even where the project caches tests)
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "$env:TEST_CACHE = '0'");
        assert!(lines[1].starts_with("& npx vitest run 'tests/unit/math.test.ts' --reporter=default --reporter=json --outputFile.json="), "{}", lines[1]);
        assert!(lines[2].contains(" -t '^math adds$'"), "{}", lines[2]);
        assert_eq!(vitest_script(None, &out)[0], "$env:TEST_CACHE = '0'");
        assert_eq!(js_escape("a (b) [c].d|e"), "a \\(b\\) \\[c\\]\\.d\\|e");
        std::fs::create_dir_all(&out).unwrap();
        let report = json!({ "testResults": [{ "name": format!("{root}/tests/unit/math.test.ts"), "assertionResults": [
            { "ancestorTitles": ["math"], "title": "adds", "status": "failed", "duration": 12.4, "failureMessages": [format!("AssertionError: expected 1 to be 2\n    at {root}/node_modules/vitest/x.js:1:1\n    at {root}/tests/unit/math.test.ts:3:20")] },
            { "ancestorTitles": ["math"], "title": "divides", "status": "skipped", "duration": null, "failureMessages": [] }
        ] }] });
        std::fs::write(out.join("vitest-2.json"), report.to_string()).unwrap();
        let found = vitest_outcomes(dir.path(), &[], &out);
        assert_eq!((found[0].id.as_str(), found[0].verdict, found[0].ms), (tests[0].id.as_str(), Verdict::Failed, Some(12)));
        assert_eq!((found[0].file.as_deref(), found[0].line), (Some("tests/unit/math.test.ts"), Some(3)));
        assert!(found[0].message.as_deref().unwrap().starts_with("AssertionError"));
        assert_eq!(found[1].verdict, Verdict::Skipped);
    }

    /// A test named by a value (`test(url, ...)` in a loop), which the list names by the expression, gets the results
    /// of the names its values give, and runs as every test of its block (2026-12-12: it never got a result, so its
    /// framework showed as not run).
    #[test]
    fn a_vitest_test_named_by_a_value_gets_the_results_its_values_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("tests")).unwrap();
        std::fs::write(dir.path().join("tests/pages.test.mjs"), "describe('pages', () => {\n  for (const url of ['/a', '/b']) {\n    test(url, () => {});\n  }\n  test('has a home', () => {});\n});\n").unwrap();
        let root = dir.path().to_string_lossy().replace('\\', "/");
        let listed = format!("[{{\"name\":\"pages > url\",\"file\":\"{root}/tests/pages.test.mjs\"}},{{\"name\":\"pages > has a home\",\"file\":\"{root}/tests/pages.test.mjs\"}}]");
        let tests = parse_vitest_list(dir.path(), &listed).unwrap();
        let out = dir.path().join("out");
        assert!(vitest_script(Some(&[Filter::Test(tests[0].clone())]), &out)[1].contains(" -t '^pages '"), "every test of its block");
        std::fs::create_dir_all(&out).unwrap();
        let ran = |title: &str, status: &str| json!({ "ancestorTitles": ["pages"], "title": title, "status": status, "duration": 1.0, "failureMessages": [] });
        let report = json!({ "testResults": [{ "name": format!("{root}/tests/pages.test.mjs"), "assertionResults": [ran("/a", "passed"), ran("/b", "passed"), ran("has a home", "passed")] }] });
        std::fs::write(out.join("vitest-0.json"), report.to_string()).unwrap();
        let found = vitest_outcomes(dir.path(), &tests, &out);
        let ids: Vec<&str> = found.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, vec![tests[0].id.as_str(), tests[0].id.as_str(), tests[1].id.as_str()]);
    }

    /// A call on something whose name starts with "test" isn't a test, though Vitest lists it as one (2026-12-23:
    /// `tested.includes(name)` in MyFiCDN showed as a test that never ran). Every real one stays listed.
    #[test]
    fn a_call_vitest_takes_for_a_test_isnt_listed() {
        let dir = tempfile::tempdir().unwrap();
        let source = "test('é has tests', () => {\n  const é = all.filter(name => !tested.includes(name));\n  tests\n    .push('one');\n  names.some(test => test.startsWith('web'));\n});\ntest.only('alone', () => {});\ntestKit.describe('kit', () => {});\nfor (const url of urls) test.skip(url, () => {});\nmyTest('mine', () => {});\n";
        std::fs::write(dir.path().join("a.test.mjs"), source).unwrap();
        let file = dir.path().join("a.test.mjs").to_string_lossy().to_string();
        let at = |name: &str, line: usize, call: &str| {
            let column = source.lines().nth(line - 1).unwrap().split(call).next().unwrap().encode_utf16().count() + 1;
            json!({ "name": name, "file": file, "location": { "line": line, "column": column } })
        };
        let listed = json!([
            at("é has tests", 1, "test("), at("name", 2, "tested."), at("one", 3, "tests"), at("web", 5, "test.starts"),
            at("alone", 7, "test.only"), at("kit", 8, "testKit"), at("url", 9, "test.skip"), at("mine", 10, "myTest"),
            { "name": "nowhere", "file": file }, { "name": "past", "file": file, "location": { "line": 99, "column": 1 } }
        ]);
        let tests = parse_vitest_list(dir.path(), &listed.to_string()).unwrap();
        assert_eq!(tests.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["é has tests", "alone", "kit", "url", "mine", "nowhere", "past"]);
    }

    #[test]
    fn playwrights_specs_are_listed_run_by_their_names_and_read_from_its_report() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("playwright.config.ts"), "").unwrap();
        assert!(playwright_found(dir.path()));
        let root = dir.path().to_string_lossy().replace('\\', "/");
        let spec = |status: &str, result: Value| json!({ "title": "opens", "file": "home.spec.ts", "line": 7, "tests": [{ "status": status, "results": [result] }] });
        let report = |status: &str, result: Value| json!({ "config": { "rootDir": format!("{root}/tests/browser") }, "suites": [{ "title": "home.spec.ts", "file": "home.spec.ts", "specs": [], "suites": [{ "title": "Home", "specs": [spec(status, result)], "suites": [] }] }] });
        let tests = parse_playwright_list(dir.path(), &format!("Listing\n{}", report("expected", json!({})))).unwrap();
        assert_eq!((tests[0].group.as_str(), tests[0].suite.clone(), tests[0].name.as_str(), tests[0].line), ("tests/browser/home.spec.ts", vec![String::from("Home")], "opens", Some(7)));
        let out = dir.path().join("out");
        let lines = playwright_script(Some(&[Filter::Test(tests[0].clone())]), &out);
        assert_eq!(lines[1], r"& npx playwright test 'tests/browser/home.spec.ts' --grep '(^|[ /\\])home\.spec\.ts( @\S+)* Home( @\S+)* opens( @\S+)*$' '--reporter=list,json'");
        // (What Playwright looks in: the project, file, blocks and test, with their tags)
        let named = Regex::new(&grep_pattern(&Filter::Test(tests[0].clone()))).unwrap();
        assert!(named.is_match("chromium home.spec.ts Home opens") && named.is_match(" pages/home.spec.ts Home @slow opens @smoke @nav"));
        assert!(!named.is_match("chromium home.spec.ts Home opens twice") && !named.is_match("chromium away.spec.ts Home opens"));
        let under = Regex::new(&grep_pattern(&Filter::Prefix(tests.clone(), vec![String::from("Home")]))).unwrap();
        assert!(under.is_match(" home.spec.ts Home opens twice") && !under.is_match(" home.spec.ts Homes open"));
        // (Whole files and single tests run apart, each with a report of its own)
        let both = playwright_script(Some(&[Filter::Unit(tests.clone()), Filter::Test(tests[0].clone())]), &out);
        assert_eq!((both.len(), both[1].as_str()), (4, "& npx playwright test 'tests/browser/home.spec.ts' '--reporter=list,json'"));
        assert!(both[0].contains("playwright-1.json") && both[2].contains("playwright-2.json"));
        assert!(lines[0].starts_with("$env:PLAYWRIGHT_JSON_OUTPUT_NAME = "));
        assert_eq!(playwright_script(None, &out)[1], "& npx playwright test '--reporter=list,json'");
        std::fs::create_dir_all(&out).unwrap();
        let failed = json!({ "status": "failed", "duration": 40, "error": { "message": "\u{1b}[31mTimeout\u{1b}[39m", "location": { "file": format!("{root}/tests/browser/home.spec.ts"), "line": 9 } } });
        std::fs::write(out.join("playwright.json"), report("unexpected", failed).to_string()).unwrap();
        let found = playwright_outcomes(dir.path(), &out);
        assert_eq!((found[0].id.as_str(), found[0].verdict, found[0].ms, found[0].message.as_deref()), (tests[0].id.as_str(), Verdict::Failed, Some(40), Some("Timeout")));
        assert_eq!((found[0].file.as_deref(), found[0].line), (Some("tests/browser/home.spec.ts"), Some(9)));
    }
}
