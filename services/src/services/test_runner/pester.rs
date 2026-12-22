//! PowerShell's tests through Pester 5: listed by Pester's own discovery (`Run.SkipRun`), run by file or by each test's
//! line (`Filter.Line`), found by its name as the run starts, and read from the results Pester passes back, written as JSON by the run's script.

use super::{Filter, Framework, Lister, Outcome, TestCase, Verdict, q};
use regex::Regex;
use serde_json::Value;
use std::path::Path;
use std::sync::LazyLock;

/// A place in a PowerShell stack trace: `at <ScriptBlock>, C:\x\a.Tests.ps1: line 12`.
static TRACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"at [^,\n]*, (.+?): line (\d+)").unwrap());

/// What each test is written out as, for the list and the results: its file, line, blocks and name, and once run its
/// result, time, message and stack trace.
const PROJECTION: &str = "ForEach-Object { [ordered]@{ file = $_.ScriptBlock.File; line = $_.StartLine; blocks = @($_.Path | Select-Object -SkipLast 1); name = $_.ExpandedName; data = $_.Data; result = \"$($_.Result)\"; ms = [int]$_.Duration.TotalMilliseconds; message = $(if ($_.ErrorRecord) { \"$($_.ErrorRecord[0])\" }); trace = $(if ($_.ErrorRecord) { \"$($_.ErrorRecord[0].ScriptStackTrace)\" }) } }";

/// Folders whose `*.Tests.ps1` files are never the project's own tests: builds' (Cargo's `target/package` keeps a copy
/// of a crate's files, its tests too, which ran as the project's, failing for want of the scripts beside them,
/// 2026-12-11), packages' and dependencies'.
const NOT_TESTS: &[&str] = &["target", "node_modules", "bin", "obj", "dist", ".git"];

/// The project at `root`'s own `*.Tests.ps1` files (full paths, in name order): not those in its builds' or
/// dependencies' folders (`NOT_TESTS`) or ones git ignores, down to six deep.
pub fn test_files(root: &Path) -> Vec<String> {
    let mut files: Vec<String> = ignore::WalkBuilder::new(root)
        .max_depth(Some(6))
        .filter_entry(|e| !(e.file_type().is_some_and(|t| t.is_dir()) && NOT_TESTS.contains(&e.file_name().to_string_lossy().as_ref())))
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()) && e.file_name().to_string_lossy().to_lowercase().ends_with(".tests.ps1"))
        .map(|e| e.path().to_string_lossy().to_string())
        .collect();
    files.sort();
    files
}

/// Whether the project at `root` has a `*.Tests.ps1` file of its own (`test_files`).
pub fn found(root: &Path) -> bool {
    !test_files(root).is_empty()
}

/// The project at `root`'s own test files (`test_files`) as Pester's `Run.Path` takes them: each quoted, and the
/// characters it reads as wildcards escaped, so a folder named with [ ] is found as it is.
fn run_paths(root: &Path) -> String {
    format!("@({})", test_files(root).iter().map(|f| pester_path(f)).collect::<Vec<_>>().join(", "))
}

/// A path as Pester's `Run.Path` takes it, quoted, with the characters it reads as wildcards escaped.
fn pester_path(path: &str) -> String {
    q(&path.replace('`', "``").replace('[', "`[").replace(']', "`]").replace('*', "`*").replace('?', "`?"))
}

/// The PowerShell running part `n` (from 0) of `of` of the project at `root`'s Pester tests, its results written in
/// `dir`: Pester finds the tests itself as the part starts, so a file changed since they were listed (its lines moved,
/// tests added) is run as it is now, and the part runs its share of their places (file and line, a -ForEach test's
/// cases one place) in order. A part with no share runs nothing.
pub fn part_script(root: &Path, n: usize, of: usize, dir: &Path) -> Vec<String> {
    let out = q(&dir.join("pester-0.json").to_string_lossy());
    let paths = run_paths(root);
    vec![
        String::from("Import-Module Pester -MinimumVersion 5.0"),
        String::from("$find = New-PesterConfiguration"),
        format!("$find.Run.Path = {paths}"),
        String::from("$find.Run.SkipRun = $true"),
        String::from("$find.Run.PassThru = $true"),
        String::from("$find.Output.Verbosity = 'None'"),
        String::from("$found = Invoke-Pester -Configuration $find"),
        String::from("$places = [System.Collections.Generic.List[string]]::new()"),
        String::from("foreach ($test in $found.Tests) { $place = \"$($test.ScriptBlock.File):$($test.StartLine)\"; if (-not $places.Contains($place)) { $places.Add($place) } }"),
        format!("$each = [int][Math]::Ceiling($places.Count / {of})"),
        format!("$mine = @($places | Select-Object -Skip ({n} * $each) -First $each)"),
        format!("if ($mine.Count -eq 0) {{ Set-Content -LiteralPath {out} -Value '[]'; $global:LASTEXITCODE = 0; return }}"),
        String::from("$c = New-PesterConfiguration"),
        format!("$c.Run.Path = {paths}"),
        String::from("$c.Filter.Line = $mine"),
        String::from("$c.Run.PassThru = $true"),
        String::from("$c.Output.Verbosity = 'Detailed'"),
        String::from("$r = Invoke-Pester -Configuration $c"),
        format!("ConvertTo-Json -Depth 5 -Compress -InputObject @($r.Tests | {PROJECTION}) | Set-Content -LiteralPath {out} -Encoding utf8"),
        String::from("$global:LASTEXITCODE = [int]($r.FailedCount -gt 0)"),
    ]
}

/// A test's name with each `<key>` in it filled in from its -ForEach data, as Pester names it when it runs: `<_>` is
/// the data itself, `<a.b>` a property of a key's value; a key it hasn't is nothing.
fn filled(name: &str, data: &Value) -> String {
    static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<([^<>]+)>").unwrap());
    if data.is_null() {
        return name.to_string();
    }
    KEY.replace_all(name, |c: &regex::Captures| {
        let mut path = c[1].split('.');
        let first = path.next().unwrap_or_default();
        let get = |v: &Value, key: &str| v.as_object().and_then(|o| o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.clone())).unwrap_or(Value::Null);
        let mut value = if first == "_" { data.clone() } else { get(data, first) };
        for key in path {
            value = get(&value, key);
        }
        match value {
            Value::Null => String::new(),
            Value::String(s) => s,
            Value::Bool(b) => String::from(if b { "True" } else { "False" }),
            other => other.to_string(),
        }
    })
    .into_owned()
}

/// The tests Pester's discovery listed, `listed` (its JSON), of the project at `root`.
pub fn parse_list(root: &Path, listed: &str) -> Result<Vec<TestCase>, String> {
    let text = super::strip_ansi(listed);
    let Some(from) = text.find(['[', '{']) else {
        return Ok(Vec::new());
    };
    let list: Value = serde_json::from_str(text[from..].trim()).map_err(|_| String::from("Pester's list couldn't be read."))?;
    let items = match list {
        Value::Array(items) => items,
        one => vec![one],
    };
    Ok(items
        .iter()
        .filter_map(|t| {
            let file = super::relative_to(root, t["file"].as_str()?);
            let line = t["line"].as_u64().map(|l| l as u32);
            let suite: Vec<String> = t["blocks"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
            // (Discovery leaves a -ForEach test's name as written, `<Skip> leaves out <Step>`: filled in from its data,
            // as the run names it, so its result is found and each of its cases is a test of its own)
            let name = filled(t["name"].as_str()?, &t["data"]);
            let run = format!("{file}:{}", line.unwrap_or(0));
            Some(TestCase::new(Framework::Pester, &file, &file, suite, &name, Some(file.clone()), line, &run, Vec::new()))
        })
        .collect())
}

/// What ends a listing whose discovery failed in a file (Pester says so only in its output, which listing hides, and
/// lists the other files' tests), with each file's error, so it isn't a list missing that file's tests.
const DISCOVERY_FAILED: &str = "$failed = @($r.Containers | Where-Object { \"$($_.Result)\" -eq 'Failed' })\nif ($failed.Count -gt 0) { foreach ($f in $failed) { [Console]::Error.WriteLine(\"Discovery in $($f.Item) failed: $(@($f.ErrorRecord)[0])\") }; exit 1 }";

pub fn list(lister: &Lister) -> Result<Vec<TestCase>, String> {
    let paths = run_paths(lister.root);
    let script = format!(
        "$ErrorActionPreference = 'Stop'\nImport-Module Pester -MinimumVersion 5.0\n$c = New-PesterConfiguration\n$c.Run.Path = {paths}\n$c.Run.SkipRun = $true\n$c.Run.PassThru = $true\n$c.Output.Verbosity = 'None'\n$r = Invoke-Pester -Configuration $c\n{DISCOVERY_FAILED}\nConvertTo-Json -Depth 5 -Compress -InputObject @($r.Tests | {PROJECTION})"
    );
    parse_list(lister.root, &lister.command(&script)?)
}

/// What parts a test's file, blocks and name in the names `invoke` looks for.
const BETWEEN: &str = " \u{203a} ";

/// One run of Pester over `paths` (absolute), only `tests` (each its absolute file, blocks and name, `BETWEEN` them)
/// when there are any, its results written to `out`. Pester finds those itself first, for the lines they're at now: the
/// ones listed move as their file is edited (2026-12-21), and running by line runs a skipped test asked for, where
/// running by name doesn't. A -ForEach test's name is found as written, each `<key>` in it anything.
fn invoke(paths: &[String], tests: &[String], out: &Path) -> Vec<String> {
    let paths = format!("@({})", paths.iter().map(|p| pester_path(p)).collect::<Vec<_>>().join(", "));
    let mut script = vec![String::from("Import-Module Pester -MinimumVersion 5.0")];
    if !tests.is_empty() {
        script.extend([
            String::from("$find = New-PesterConfiguration"),
            format!("$find.Run.Path = {paths}"),
            String::from("$find.Run.SkipRun = $true"),
            String::from("$find.Run.PassThru = $true"),
            String::from("$find.Output.Verbosity = 'None'"),
            String::from("$found = Invoke-Pester -Configuration $find"),
            format!("$wanted = @({})", tests.iter().map(|t| q(t)).collect::<Vec<_>>().join(", ")),
            format!(
                "$lines = @($found.Tests | Where-Object {{ $name = '^' + ([regex]::Escape((@($_.ScriptBlock.File -replace '\\\\', '/') + @($_.Path | Select-Object -SkipLast 1) + @($_.ExpandedName)) -join {}) -replace '<[^<>]+>', '[\\s\\S]*') + '$'; @($wanted -match $name).Count -gt 0 }} | ForEach-Object {{ \"$($_.ScriptBlock.File):$($_.StartLine)\" }} | Select-Object -Unique)",
                q(BETWEEN)
            ),
            // (No line would run every test of the files)
            String::from("if ($lines.Count -eq 0) { Write-Host 'None of these tests are in their files now: find the tests again.'; exit 1 }"),
        ]);
    }
    script.extend([String::from("$c = New-PesterConfiguration"), format!("$c.Run.Path = {paths}")]);
    if !tests.is_empty() {
        script.push(String::from("$c.Filter.Line = $lines"));
    }
    script.extend([
        String::from("$c.Run.PassThru = $true"),
        String::from("$c.Output.Verbosity = 'Detailed'"),
        String::from("$r = Invoke-Pester -Configuration $c"),
        format!("ConvertTo-Json -Depth 5 -Compress -InputObject @($r.Tests | {PROJECTION}) | Set-Content -LiteralPath {} -Encoding utf8", q(&out.to_string_lossy())),
        String::from("$global:LASTEXITCODE = [int]($r.FailedCount -gt 0)"),
    ]);
    script
}

/// The PowerShell that runs `filters` of the project at `root`'s Pester tests (None: all), writing results in `dir`:
/// whole files in one run, tests by their names in another.
pub fn script(root: &Path, filters: Option<&[Filter]>, dir: &Path) -> Vec<String> {
    let Some(filters) = filters else {
        return invoke(&test_files(root), &[], &dir.join("pester-0.json"));
    };
    let abs = |file: &str| root.join(file).to_string_lossy().to_string();
    let mut whole: Vec<String> = filters.iter().filter(|f| matches!(f, Filter::Unit(_))).map(|f| abs(&f.first().unit)).collect();
    whole.dedup();
    let (mut files, mut tests) = (Vec::new(), Vec::new());
    for filter in filters.iter().filter(|f| !matches!(f, Filter::Unit(_))) {
        for test in filter.tests() {
            if !files.contains(&abs(&test.unit)) {
                files.push(abs(&test.unit));
            }
            // (With / whatever the system parts folders with, as the names found are written)
            tests.push([abs(&test.unit).replace('\\', "/")].into_iter().chain(test.suite.iter().cloned()).chain([test.name.clone()]).collect::<Vec<_>>().join(BETWEEN));
        }
    }
    let mut script = Vec::new();
    if !whole.is_empty() {
        script.extend(invoke(&whole, &[], &dir.join("pester-1.json")));
    }
    if !tests.is_empty() {
        script.extend(invoke(&files, &tests, &dir.join("pester-2.json")));
    }
    script
}

/// What Pester's results in `dir` say of the project at `root`'s tests.
pub fn outcomes(root: &Path, dir: &Path) -> Vec<Outcome> {
    let mut found = Vec::new();
    for text in super::files_in(dir, "pester-", ".json") {
        let Ok(list) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else { continue };
        let items = match list {
            Value::Array(items) => items,
            one => vec![one],
        };
        for t in &items {
            let Some(file) = t["file"].as_str().map(|f| super::relative_to(root, f)) else { continue };
            let suite: Vec<String> = t["blocks"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
            // (A test left out by the run's filter is in Pester's results as NotRun: it didn't run, so it isn't read)
            let verdict = match t["result"].as_str() {
                Some("Passed") => Verdict::Passed,
                Some("Failed") => Verdict::Failed,
                Some("NotRun") => continue,
                _ => Verdict::Skipped,
            };
            let trace = t["trace"].as_str().unwrap_or_default();
            let places: Vec<(String, Option<u32>)> = TRACE.captures_iter(trace).map(|c| (super::relative_to(root, c[1].trim()), c[2].parse().ok())).collect();
            let place = places.iter().find(|p| p.0.to_lowercase().ends_with(".tests.ps1")).or(places.first()).cloned();
            found.push(Outcome {
                id: TestCase::id_of(Framework::Pester, &file, &suite, t["name"].as_str().unwrap_or_default()),
                verdict,
                ms: t["ms"].as_u64(),
                message: t["message"].as_str().filter(|_| verdict == Verdict::Failed).map(super::cut),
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
    use serde_json::json;

    #[test]
    fn pesters_list_is_read_and_its_tests_run_by_file_or_line() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("tests")).unwrap();
        std::fs::write(dir.path().join("tests/Build.Tests.ps1"), "").unwrap();
        assert!(found(dir.path()));
        let file = dir.path().join("tests/Build.Tests.ps1").to_string_lossy().to_string();
        let one = json!({ "file": file, "line": 4, "blocks": ["Build"], "name": "writes the zip" });
        let tests = parse_list(dir.path(), &one.to_string()).unwrap();
        assert_eq!((tests[0].group.as_str(), tests[0].suite.clone(), tests[0].name.as_str(), tests[0].line), ("tests/Build.Tests.ps1", vec![String::from("Build")], "writes the zip", Some(4)));
        let two = json!([one, { "file": file, "line": 9, "blocks": ["Build", "on Windows"], "name": "signs it" }]);
        let tests = parse_list(dir.path(), &format!("WARNING: x\n{two}")).unwrap();
        assert_eq!(tests.len(), 2);
        let out = dir.path().join("out");
        let lines = script(dir.path(), Some(&[Filter::Test(tests[1].clone())]), &out).join("\n");
        // (By its name, at whatever line it's found as the run starts, not the one it was listed at)
        assert!(lines.contains(&format!("$wanted = @({})", q(&format!("{} \u{203a} Build \u{203a} on Windows \u{203a} signs it", file.replace('\\', "/"))))), "{lines}");
        assert!(lines.contains("$c.Filter.Line = $lines") && !lines.contains(":9"), "{lines}");
        assert!(lines.contains(&format!("$c.Run.Path = @({})", q(&file))), "{lines}");
        let whole = script(dir.path(), Some(&[Filter::Unit(tests.clone())]), &out).join("\n");
        assert!(!whole.contains("Filter.Line"), "{whole}");
        assert!(script(dir.path(), None, &out).join("\n").contains(&format!("$c.Run.Path = @({})", q(&file))));
    }

    /// A file whose discovery failed fails the listing with its error, where Pester listed the other files' tests and
    /// said nothing.
    #[test]
    fn a_files_failed_discovery_fails_pesters_listing() {
        let dir = tempfile::tempdir().unwrap();
        let played = crate::os::Played::new();
        played.pwsh(|mut call| {
            let command = call.arg_after("-Command").unwrap_or_default().to_string();
            // (As Pester does: the broken file's container failed, the other's tests listed)
            if command.contains("$r.Containers") && command.contains("exit 1") {
                call.eprint("Discovery in /repo/tests/Broken.Tests.ps1 failed: Missing closing '}' in statement block.\n");
                return 1;
            }
            call.print("[]");
            0
        });
        let lister = Lister { os: &played, pwsh: String::from("pwsh"), root: dir.path(), env: &[], solutions: &[] };
        let said = list(&lister).unwrap_err();
        assert!(said.contains("Discovery in /repo/tests/Broken.Tests.ps1 failed"), "{said}");
    }

    #[test]
    fn pesters_results_give_each_tests_result_and_the_line_it_failed_at() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tests/Build.Tests.ps1").to_string_lossy().to_string();
        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let results = json!([
            { "file": file, "blocks": ["Build"], "name": "writes the zip", "result": "Passed", "ms": 31 },
            { "file": file, "blocks": ["Build"], "name": "signs it", "result": "Failed", "ms": 5, "message": "Expected 1, but got 2.", "trace": format!("at <ScriptBlock>, {file}: line 12") },
            { "file": file, "blocks": ["Build"], "name": "later", "result": "Skipped", "ms": 0 },
            { "file": file, "blocks": ["Build"], "name": "left out by the filter", "result": "NotRun", "ms": 0 }
        ]);
        std::fs::write(out.join("pester-2.json"), format!("\u{feff}{results}")).unwrap();
        let found = outcomes(dir.path(), &out);
        let verdicts: Vec<Verdict> = found.iter().map(|o| o.verdict).collect();
        // (A test the run's filter left out didn't run: it isn't read, so it isn't counted as skipped)
        assert_eq!(verdicts, vec![Verdict::Passed, Verdict::Failed, Verdict::Skipped]);
        assert_eq!(found[1].id, TestCase::id_of(Framework::Pester, "tests/Build.Tests.ps1", &[String::from("Build")], "signs it"));
        assert_eq!((found[1].file.as_deref(), found[1].line, found[1].message.as_deref()), (Some("tests/Build.Tests.ps1"), Some(12), Some("Expected 1, but got 2.")));
    }

    /// Pester's discovery lists a -ForEach test's cases under the name as written (`<Skip> leaves out <Step>`), each the
    /// same, where the run names each from its data: listed so, no case ever found its result. Each is listed by the
    /// name the run gives it, so each is a test of its own with its own result.
    #[test]
    fn a_foreach_tests_cases_are_listed_by_the_names_their_runs_give_them() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tests/Build.Tests.ps1").to_string_lossy().to_string();
        let case = |skip: &str, step: &str| json!({ "file": file, "line": 7, "blocks": ["Publish"], "name": "<Skip> leaves out <Step>", "data": { "Step": step, "Skip": skip } });
        let listed = json!([
            case("-SkipMinify", "Minify"),
            case("-SkipSiteMap", "BuildSiteMap"),
            { "file": file, "line": 9, "blocks": ["Publish"], "name": "runs <_> as <_.length> letters, <missing> and <step>", "data": "abc" },
            { "file": file, "line": 11, "blocks": ["Publish"], "name": "keeps <this> without data", "data": null }
        ]);
        let tests = parse_list(dir.path(), &listed.to_string()).unwrap();
        let names: Vec<&str> = tests.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["-SkipMinify leaves out Minify", "-SkipSiteMap leaves out BuildSiteMap", "runs abc as  letters,  and ", "keeps <this> without data"]);
        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let ran = json!([{ "file": file, "blocks": ["Publish"], "name": "-SkipSiteMap leaves out BuildSiteMap", "result": "Passed", "ms": 3 }]);
        std::fs::write(out.join("pester-0.json"), ran.to_string()).unwrap();
        assert_eq!(outcomes(dir.path(), &out)[0].id, tests[1].id);
    }

    /// Only the project's own test files are found and run: never the copies in its builds' folders (Cargo's
    /// `target/package` keeps a crate's tests, which ran as the project's and failed), nor its dependencies'; a
    /// folder named with [ ] is found as it is.
    #[test]
    fn only_the_projects_own_test_files_are_found_and_run() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Media [new]");
        for file in ["tests/powershell/Publish.Tests.ps1", "target/package/media-0.1.7/tests/powershell/Publish.Tests.ps1", "node_modules/x/a.Tests.ps1", "bin/b.Tests.ps1"] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), "").unwrap();
        }
        let own = root.join("tests/powershell/Publish.Tests.ps1").to_string_lossy().to_string();
        assert_eq!(test_files(&root), vec![own.clone()]);
        assert!(found(&root));
        let part = part_script(&root, 0, 2, &root.join("out")).join("\n");
        let escaped = q(&own.replace('[', "`[").replace(']', "`]"));
        assert!(part.contains(&format!("$find.Run.Path = @({escaped})")) && part.contains(&format!("$c.Run.Path = @({escaped})")), "{part}");
        assert!(!part.contains("target") && !part.contains("'.'"), "{part}");
        assert!(script(&root, None, &root.join("out")).join("\n").contains(&format!("$c.Run.Path = @({escaped})")));
    }
}
