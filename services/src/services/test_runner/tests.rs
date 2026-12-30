//! The Tests tool's services: choosing what runs, what's about a file, flaky tests, and a project's tests listed, run
//! and run again on save on a played computer.

use super::*;
use crate::datatypes::{CurrentProject, SharedAppData};

fn case(unit: &str, suite: &[&str], name: &str) -> TestCase {
    let suite: Vec<String> = suite.iter().map(|s| s.to_string()).collect();
    let run = suite.iter().cloned().chain(std::iter::once(name.to_string())).collect::<Vec<_>>().join("::");
    TestCase::new(Framework::Cargo, unit, unit, suite, name, Some(format!("{unit}.rs")), None, &run, vec![String::from("--lib")])
}

fn ids(tests: &[&TestCase]) -> HashSet<String> {
    tests.iter().map(|t| t.id.clone()).collect()
}

/// Every test is no filter; a unit wholly chosen is itself; a module wholly chosen its path; else each test.
#[test]
fn the_fewest_filters_cover_what_was_chosen() {
    let all = vec![case("a", &["m", "x"], "one"), case("a", &["m", "x"], "two"), case("a", &["m"], "three"), case("a", &["n"], "four"), case("b", &[], "five")];
    let refs: Vec<&TestCase> = all.iter().collect();
    assert_eq!(cover(&all, &ids(&refs)), None);
    let filters = cover(&all, &ids(&[&all[0], &all[1], &all[3], &all[4]])).unwrap();
    assert_eq!(filters, vec![
        Filter::Prefix(vec![all[0].clone(), all[1].clone()], vec![String::from("m"), String::from("x")]),
        Filter::Test(all[3].clone()),
        Filter::Unit(vec![all[4].clone()]),
    ]);
    // (A module of one test is that test)
    assert_eq!(cover(&all, &ids(&[&all[2]])).unwrap(), vec![Filter::Test(all[2].clone())]);
}

#[test]
fn a_files_tests_are_its_own_or_named_for_it() {
    let at = |framework: Framework, file: Option<&str>, suite: &[&str]| {
        let mut t = case("u", &[], "x");
        t.framework = framework;
        t.file = file.map(String::from);
        t.suite = suite.iter().map(|s| s.to_string()).collect();
        t
    };
    assert!(related("src/math.ts", &at(Framework::Vitest, Some("tests/math.test.ts"), &[])));
    assert!(related("src/build.py", &at(Framework::Pytest, Some("tests/test_build.py"), &[])));
    assert!(related("PowerShell/Publish.ps1", &at(Framework::Pester, Some("tests/powershell/Publish.Tests.ps1"), &[])));
    assert!(related("src/Cart.cs", &at(Framework::Dotnet, None, &["Shop.Tests.CartTests"])));
    assert!(related("services/src/runs.rs", &at(Framework::Cargo, Some("services/src/runs.rs"), &[])));
    assert!(!related("services/src/lib.rs", &at(Framework::Cargo, Some("services/src/runs.rs"), &[])));
    assert!(!related("src/other.ts", &at(Framework::Vitest, Some("tests/math.test.ts"), &[])));
}

/// Passing and failing with the files the same is flaky; with a change between them it isn't; each test keeps its newest
/// runs only, and its last says whether it failed.
#[test]
fn runs_are_kept_and_tell_a_flaky_test() {
    let ran = |verdict, state: &str| Ran { at: 1, verdict, ms: None, state: state.to_string(), message: None, file: None, line: None };
    assert!(!flaky(&[ran(Verdict::Passed, "a"), ran(Verdict::Failed, "b")]));
    assert!(flaky(&[ran(Verdict::Passed, "a"), ran(Verdict::Failed, "b"), ran(Verdict::Failed, "a")]));
    assert!(!flaky(&[ran(Verdict::Passed, ""), ran(Verdict::Failed, "")]), "not in git: can't tell");
    let t = case("a", &[], "one");
    let mut kept = Kept { tests: vec![t.clone()], ..Kept::default() };
    for n in 0..MOST_RUNS + 3 {
        let verdict = if n % 2 == 0 { Verdict::Passed } else { Verdict::Failed };
        let last = kept.record(vec![Outcome { id: t.id.clone(), verdict, ms: Some(n as u64), message: None, file: None, line: None }], n as u64, "s", "All");
        assert_eq!((last.passed, last.failed), if n % 2 == 0 { (1, 0) } else { (0, 1) });
    }
    assert_eq!(kept.history[&t.id].len(), MOST_RUNS);
    assert_eq!(kept.history[&t.id][0].at, 3, "the oldest went");
    assert!(kept.failed().is_empty(), "its last run passed");
}

/// Commits everything in the repository at `root` (made when it isn't one).
fn commit_all(root: &Path) {
    let repo = git2::Repository::open(root).or_else(|_| git2::Repository::init(root)).unwrap();
    let sig = git2::Signature::new("Test", "test@example.com", &git2::Time::new(1_700_000_000, 0)).unwrap();
    let mut index = repo.index().unwrap();
    index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None).unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let parents: Vec<git2::Commit> = repo.head().ok().and_then(|h| h.peel_to_commit().ok()).into_iter().collect();
    let parents: Vec<&git2::Commit> = parents.iter().collect();
    repo.commit(Some("HEAD"), &sig, &sig, "Start", &tree, &parents).unwrap();
}

/// A trusted project opened in `dir` with Cargo and pytest tests, and a played PowerShell.
fn project(dir: &Path) -> (AppCtx, PathBuf, crate::os::Played) {
    let (app, _) = crate::app::tests::test_app(&dir.join("data"));
    let root = dir.join("shop");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("tests")).unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"shop\"\n").unwrap();
    std::fs::write(root.join("src/lib.rs"), "mod cart;\n").unwrap();
    std::fs::write(root.join("src/cart.rs"), "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n    #[test]\n    fn totals() {}\n}\n").unwrap();
    std::fs::write(root.join("pytest.ini"), "[pytest]\n").unwrap();
    std::fs::write(root.join("tests/test_cart.py"), "def test_empty():\n    pass\n").unwrap();
    commit_all(&root);
    let path = root.to_string_lossy().to_string();
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = path.clone();
        p.id = String::from("p1");
    }
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([path]));
    }
    let played = crate::os::play(&app);
    (app, root, played)
}

/// What the played PowerShell answers: Cargo's and pytest's list commands, and a run's script, whose cargo tests and
/// pytest results come out as `fail` says (a Rust test's name failing).
fn play_frameworks(played: &crate::os::Played, root: &Path, fail: Arc<Mutex<Vec<String>>>, scripts: Arc<Mutex<Vec<String>>>) {
    let src = root.join("src/lib.rs").to_string_lossy().replace('\\', "/");
    played.pwsh(move |mut call| {
        if let Some(command) = call.arg_after("-Command").map(String::from) {
            if command.contains("cargo metadata") {
                call.print(&json!({ "packages": [{ "name": "shop", "targets": [{ "name": "shop", "kind": ["lib"], "src_path": src }] }] }).to_string());
            } else if command.contains("cargo test") {
                call.print("     Running unittests src/lib.rs (target/debug/deps/shop-1f2e)\ncart::tests::adds: test\ncart::tests::totals: test\n\n2 tests, 0 benchmarks\n");
            } else if command.contains("--collect-only") {
                call.print("tests/test_cart.py::test_empty\n\n1 test collected\n");
            }
            return 0;
        }
        let script = std::fs::read_to_string(call.arg_after("-File").unwrap_or_default()).unwrap_or_default();
        scripts.lock().unwrap().push(script.clone());
        let failing = fail.lock().unwrap().clone();
        if script.contains("& cargo test") {
            call.print("     Running unittests src/lib.rs (target/debug/deps/shop-1f2e)\r\n");
            for name in ["adds", "totals"] {
                let wanted = script.contains("& cargo test --no-fail-fast") || script.contains(&format!("cart::tests::{name}'")) || script.contains("'cart::tests::'");
                if wanted {
                    let result = if failing.iter().any(|f| f == name) { "FAILED" } else { "ok" };
                    call.print(&format!("test cart::tests::{name} ... {result}\r\n"));
                }
            }
            for name in &failing {
                call.print(&format!("\r\n---- cart::tests::{name} stdout ----\r\nthread 'cart::tests::{name}' panicked at src/cart.rs:4:20:\r\nnot right\r\n\r\nfailures:\r\n"));
            }
        }
        if let Some(at) = script.find("--junitxml=") {
            let rest = &script[at + "--junitxml='".len()..];
            let path = rest[..rest.find('\'').unwrap()].replace("''", "'");
            std::fs::write(path, r#"<testsuites><testsuite><testcase classname="tests.test_cart" name="test_empty" time="0.002"/></testsuite></testsuites>"#).unwrap();
        }
        if failing.is_empty() { 0 } else { 1 }
    });
}

async fn until(what: &str, done: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(60), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} never happened"));
}

fn list(app: &AppCtx) -> Value {
    tests_list(app).unwrap()
}

fn last_of<'a>(listed: &'a Value, name: &str) -> &'a Value {
    &listed["tests"].as_array().unwrap().iter().find(|t| t["name"] == name).unwrap()["last"]
}

/// Found with each framework's list command, kept; every test run in the Tests terminal, its results kept with the
/// failure's message and line; then only last run's failures, and a flaky test told once it passes with nothing changed.
#[tokio::test(flavor = "multi_thread")]
async fn a_projects_tests_are_listed_run_and_kept_with_their_history() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root, played) = project(dir.path());
    let (fail, scripts) = (Arc::new(Mutex::new(vec![String::from("totals")])), Arc::new(Mutex::new(Vec::new())));
    play_frameworks(&played, &root, fail.clone(), scripts.clone());
    let frameworks: Vec<String> = list(&app)["frameworks"].as_array().unwrap().iter().map(|f| f["label"].as_str().unwrap().to_string()).collect();
    assert_eq!(frameworks, vec!["Cargo", "pytest"]);
    tests_refresh(&app).unwrap();
    until("listed", || list(&app)["listing"] == false && list(&app)["tests"].as_array().is_some_and(|t| t.len() == 3)).await;
    let listed = list(&app);
    let adds = listed["tests"].as_array().unwrap().iter().find(|t| t["name"] == "adds").unwrap();
    assert_eq!((adds["file"].as_str(), adds["line"].as_u64(), adds["group"].as_str()), (Some("src/cart.rs"), Some(4), Some("shop")));
    let started = tests_run(app.clone(), Pick { scope: String::from("all"), ..Pick::default() }).await.unwrap();
    assert_eq!(started["count"].as_u64(), Some(3));
    // (Its results are kept a moment before it's no longer running: both are waited for)
    until("ran", || list(&app)["lastRun"]["failed"] == 1 && list(&app)["running"].is_null()).await;
    let listed = list(&app);
    assert_eq!((listed["lastRun"]["passed"].as_u64(), listed["running"].clone()), (Some(2), Value::Null));
    assert_eq!(last_of(&listed, "totals")["verdict"], "failed");
    assert_eq!(last_of(&listed, "test_empty")["verdict"], "passed");
    let totals = listed["tests"].as_array().unwrap().iter().find(|t| t["name"] == "totals").unwrap()["id"].as_str().unwrap().to_string();
    let history = tests_history(&app, &totals).unwrap();
    assert_eq!((history["runs"][0]["file"].as_str(), history["runs"][0]["line"].as_u64()), (Some("src/cart.rs"), Some(4)));
    assert!(history["runs"][0]["message"].as_str().unwrap().contains("not right"));
    let script = scripts.lock().unwrap().join("\n");
    assert!(script.contains("& cargo test --no-fail-fast") && script.contains("--junitxml="), "{script}");
    // Last run's failures: the one Rust test by its exact name, nothing of pytest's
    fail.lock().unwrap().clear();
    tests_run(app.clone(), Pick { scope: String::from("failed"), ..Pick::default() }).await.unwrap();
    until("ran the failure", || list(&app)["lastRun"]["passed"] == 1 && list(&app)["running"].is_null()).await;
    let script = scripts.lock().unwrap().last().cloned().unwrap();
    assert!(script.contains("--exact 'cart::tests::totals'") && !script.contains("junitxml"), "{script}");
    let listed = list(&app);
    let totals_row = listed["tests"].as_array().unwrap().iter().find(|t| t["name"] == "totals").unwrap();
    assert_eq!(totals_row["flaky"], true, "failed then passed with the files the same");
    // (Nothing failed now)
    assert_eq!(tests_run(app.clone(), Pick { scope: String::from("failed"), ..Pick::default() }).await.unwrap_err(), "No test failed last time.");
    // Kept on this computer: read again after a restart
    live(&app).unwrap().kept.clear();
    assert_eq!(list(&app)["tests"].as_array().unwrap().len(), 3);
    assert_eq!(last_of(&list(&app), "totals")["verdict"], "passed");
}

/// Not trusted: nothing is listed or run.
#[tokio::test]
async fn an_untrusted_projects_tests_are_neither_listed_nor_run() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root, played) = project(dir.path());
    play_frameworks(&played, &root, Arc::default(), Arc::default());
    app.state::<SharedAppData>().lock().unwrap().data.remove("app-trusted-projects");
    assert!(tests_refresh(&app).unwrap_err().starts_with("Trust "));
    assert!(tests_run(app.clone(), Pick { scope: String::from("all"), ..Pick::default() }).await.unwrap_err().starts_with("Trust "));
    assert!(played.calls().is_empty());
}

/// With Run on Save on, a file saved runs its tests (a Rust file its own, and those named for it); a build's file never does; off, nothing is
/// watched.
#[tokio::test(flavor = "multi_thread")]
async fn saving_a_file_runs_its_tests_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root, played) = project(dir.path());
    let scripts = Arc::new(Mutex::new(Vec::new()));
    play_frameworks(&played, &root, Arc::default(), scripts.clone());
    tests_refresh(&app).unwrap();
    until("listed", || list(&app)["tests"].as_array().is_some_and(|t| t.len() == 3)).await;
    // Off: nothing is watched
    look(&app).await;
    assert!(live(&app).unwrap().watching.is_none());
    app.state::<CurrentProject>().lock().unwrap().data.insert(String::from(ON_SAVE_KEY), json!(true));
    look(&app).await;
    played.files_changed(&[root.join("target/debug/x.rs")]);
    look(&app).await;
    assert!(scripts.lock().unwrap().is_empty(), "a build's file runs nothing");
    played.files_changed(&[root.join("src/cart.rs")]);
    look(&app).await;
    until("ran on save", || list(&app)["lastRun"]["label"] == "Saved: src/cart.rs" && list(&app)["running"].is_null()).await;
    let script = scripts.lock().unwrap().join("\n");
    // (Both Rust tests are in the file, so all of Cargo's; and pytest's test_cart.py is named for it)
    assert!(script.contains("& cargo test --no-fail-fast") && script.contains("--junitxml="), "{script}");
    assert_eq!(list(&app)["onSave"], true);
}

/// The tests of what changed since the last commit: a file changed's own and those named for it.
#[tokio::test(flavor = "multi_thread")]
async fn the_tests_of_what_changed_since_the_last_commit_run() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root, played) = project(dir.path());
    let scripts = Arc::new(Mutex::new(Vec::new()));
    play_frameworks(&played, &root, Arc::default(), scripts.clone());
    assert!(changed_files(&root).is_empty());
    let before = tree_state(&root);
    tests_refresh(&app).unwrap();
    until("listed", || list(&app)["tests"].as_array().is_some_and(|t| t.len() == 3)).await;
    assert_eq!(tests_run(app.clone(), Pick { scope: String::from("changed"), ..Pick::default() }).await.unwrap_err(), "No listed test is about the files changed since the last commit.");
    std::fs::write(root.join("cart.py"), "x = 1\n").unwrap();
    assert_ne!(tree_state(&root), before, "a new file changes the files' state");
    assert_eq!(changed_files(&root), vec![String::from("cart.py")]);
    tests_run(app.clone(), Pick { scope: String::from("changed"), ..Pick::default() }).await.unwrap();
    until("ran", || list(&app)["lastRun"]["passed"] == 1 && list(&app)["running"].is_null()).await;
    let script = scripts.lock().unwrap().join("\n");
    assert!(script.contains("--junitxml=") && !script.contains("cargo"), "pytest's test of cart.py only: {script}");
}

/// A run's counts are of the tests that ran: a test the run's filter left out, which a report names as skipped
/// (Vitest's JSON report names every test of a file it ran a few of), isn't counted or kept as skipped; one chosen and
/// skipped is; one not chosen that passed or failed did run. (Before, running one test of a file of ten said "1
/// passed, 9 skipped", and the nine lost their last result.)
#[test]
fn only_tests_that_ran_are_counted() {
    let outcome = |id: &str, verdict| Outcome { id: id.to_string(), verdict, ms: None, message: None, file: None, line: None };
    let chosen: HashSet<String> = ["a", "b"].iter().map(|s| s.to_string()).collect();
    let found = vec![outcome("a", Verdict::Passed), outcome("b", Verdict::Skipped), outcome("c", Verdict::Skipped), outcome("d", Verdict::Failed)];
    let ran: Vec<String> = ran_only(found, &chosen).into_iter().map(|o| o.id).collect();
    assert_eq!(ran, vec!["a", "b", "d"]);
    let mut kept = Kept::default();
    let last = kept.record(ran_only(vec![outcome("a", Verdict::Passed), outcome("c", Verdict::Skipped)], &chosen), 1, "s", "a");
    assert_eq!((last.passed, last.failed, last.skipped), (1, 0, 0));
    assert!(!kept.history.contains_key("c"), "a test left out keeps its last result");
}

/// A run with coverage runs every Cargo test through cargo-llvm-cov, keeps each file's lines from its lcov (beside
/// the tests' results), gives the Coverage tab its summary and files, and Files a file's lines while its text is as
/// it was; a coverage run that writes no report says so for its framework.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_with_coverage_keeps_each_files_lines() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root, played) = project(dir.path());
    let scripts = Arc::new(Mutex::new(Vec::new()));
    let src = root.join("src/lib.rs").to_string_lossy().replace('\\', "/");
    let cart = root.join("src/cart.rs").to_string_lossy().replace('\\', "/");
    let (seen, write_report) = (scripts.clone(), Arc::new(AtomicBool::new(true)));
    let writes = write_report.clone();
    played.pwsh(move |mut call| {
        if let Some(command) = call.arg_after("-Command").map(String::from) {
            if command.contains("cargo metadata") {
                call.print(&json!({ "packages": [{ "name": "shop", "targets": [{ "name": "shop", "kind": ["lib"], "src_path": src }] }] }).to_string());
            } else if command.contains("cargo test") {
                call.print("     Running unittests src/lib.rs (target/debug/deps/shop-1f2e)\ncart::tests::adds: test\ncart::tests::totals: test\n\n2 tests, 0 benchmarks\n");
            } else if command.contains("Get-Command cargo-llvm-cov") {
                call.print("ready\n");
            }
            return 0;
        }
        let script = std::fs::read_to_string(call.arg_after("-File").unwrap_or_default()).unwrap_or_default();
        seen.lock().unwrap().push(script.clone());
        if let Some(at) = script.find("--output-path '") {
            let rest = &script[at + "--output-path '".len()..];
            let path = rest[..rest.find('\'').unwrap()].replace("''", "'");
            if writes.load(Ordering::SeqCst) {
                std::fs::write(path, format!("SF:{cart}\nDA:3,2\nDA:4,2\nBRDA:4,0,0,1\nBRDA:4,0,1,0\nDA:6,0\nend_of_record\n")).unwrap();
            }
            call.print("     Running unittests src/lib.rs (target/debug/deps/shop-1f2e)\r\ntest cart::tests::adds ... ok\r\ntest cart::tests::totals ... ok\r\n");
        }
        0
    });
    tests_refresh(&app).unwrap();
    until("listed", || list(&app)["tests"].as_array().is_some_and(|t| t.len() == 2)).await;
    let tools = tests_coverage_tools(&app).await.unwrap();
    assert_eq!(tools["tools"][0]["state"], "ready");
    assert_eq!(tests_run(app.clone(), Pick { scope: String::from("tests"), ids: vec![String::from("x")], coverage: true, ..Pick::default() }).await.unwrap_err(), "Coverage is collected by running every test of a framework.");
    let started = tests_run(app.clone(), Pick { scope: String::from("all"), framework: Some(Framework::Cargo), coverage: true, ..Pick::default() }).await.unwrap();
    assert_eq!(started["label"], "Every Cargo test, with coverage");
    until("ran", || list(&app)["lastRun"]["passed"] == 2 && list(&app)["running"].is_null()).await;
    assert!(scripts.lock().unwrap()[0].contains("& cargo llvm-cov --no-fail-fast --lcov --output-path "), "{}", scripts.lock().unwrap()[0]);
    let view = tests_coverage(&app).unwrap();
    let cargo = &view["frameworks"][0];
    assert_eq!((cargo["label"].as_str(), cargo["total"]["lines"].as_u64(), cargo["total"]["linePct"].as_f64(), cargo["total"]["branchPct"].as_f64()), (Some("Cargo"), Some(3), Some(66.7), Some(50.0)));
    assert_eq!((cargo["files"][0]["path"].as_str(), cargo["files"][0]["firstMissed"].as_u64(), cargo["groups"][0]["name"].as_str()), (Some("src/cart.rs"), Some(6), Some(".")));
    assert_eq!(cargo["measured"], json!(["The root: crate shop, built with default features"]), "what the run measured is said");
    assert_eq!(cargo["total"]["branchesMeasured"], true);
    let lines = tests_coverage_file(&app, "src/cart.rs").unwrap();
    assert_eq!(lines["lines"], json!([[3, "c"], [4, "p"], [6, "u"]]));
    assert_eq!(lines["hash"].as_str(), Some(crate::services::explorer::hash_of(&std::fs::read(root.join("src/cart.rs")).unwrap()).as_str()));
    // Kept on this computer: read again after a restart
    live(&app).unwrap().coverage.clear();
    assert_eq!(tests_coverage(&app).unwrap()["frameworks"][0]["files"][0]["covered"], 1);
    // The file changed since: none of its lines are coloured by what no longer fits them
    std::fs::write(root.join("src/cart.rs"), "// changed\n").unwrap();
    assert_eq!(tests_coverage_file(&app, "src/cart.rs").unwrap()["lines"], json!([]));
    assert!(tests_coverage_file(&app, "../outside.rs").is_err());
    // Run with All Features, kept in the project's data: the coverage run builds every crate with all its features,
    // and says so
    app.state::<CurrentProject>().lock().unwrap().data.insert(String::from(coverage::ALL_FEATURES_KEY), json!(true));
    assert_eq!(list(&app)["allFeatures"], true);
    tests_run(app.clone(), Pick { scope: String::from("all"), framework: Some(Framework::Cargo), coverage: true, ..Pick::default() }).await.unwrap();
    until("ran with all features", || scripts.lock().unwrap().len() == 2 && list(&app)["running"].is_null()).await;
    assert!(scripts.lock().unwrap()[1].contains("& cargo llvm-cov --all-features --no-fail-fast --lcov"), "{}", scripts.lock().unwrap()[1]);
    assert_eq!(tests_coverage(&app).unwrap()["frameworks"][0]["measured"], json!(["The root: crate shop, built with all features"]));
    // No report written: said for Cargo, and its last coverage kept
    write_report.store(false, Ordering::SeqCst);
    tests_run(app.clone(), Pick { scope: String::from("all"), framework: Some(Framework::Cargo), coverage: true, ..Pick::default() }).await.unwrap();
    until("ran again", || tests_coverage(&app).unwrap()["errors"].as_array().is_some_and(|e| !e.is_empty()) && list(&app)["running"].is_null()).await;
    let view = tests_coverage(&app).unwrap();
    assert!(view["errors"][0]["error"].as_str().unwrap().starts_with("Cargo's run wrote no coverage report"), "{view}");
    assert_eq!(view["frameworks"][0]["files"][0]["path"], "src/cart.rs");
}

/// A folder of repositories: each one's coverage tool is looked for in its own folder, where its `global.json` says
/// what runs its tests, and a run without the tool says what's missing.
#[tokio::test(flavor = "multi_thread")]
async fn a_repositorys_missing_coverage_tool_is_found_in_its_own_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root, played) = project(dir.path());
    played.pwsh(|mut call| {
        call.print("missing\n");
        0
    });
    std::fs::remove_dir_all(root.join(".git")).unwrap();
    let make = |repo: &str, package: &str| {
        let folder = root.join(repo);
        git2::Repository::init(&folder).unwrap();
        std::fs::write(folder.join("global.json"), r#"{ "test": { "runner": "Microsoft.Testing.Platform" } }"#).unwrap();
        for name in ["A.Test", "B.Test"] {
            std::fs::create_dir_all(folder.join("tests").join(name)).unwrap();
            std::fs::write(folder.join("tests").join(name).join(format!("{name}.csproj")), format!(r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="xunit.v3" /><PackageReference Include="{package}" /></ItemGroup></Project>"#)).unwrap();
        }
    };
    make("ui", "coverlet.collector");
    let of = |tools: Value| tools["tools"].as_array().unwrap().iter().find(|t| t["framework"] == "dotnet").cloned().unwrap();
    let tool = of(tests_coverage_tools(&app).await.unwrap());
    let why = "2 test projects (tests/A.Test/A.Test.csproj and 1 more) reference no coverage package that works under Microsoft.Testing.Platform (coverlet.collector doesn't). dotnet-coverage collects their coverage without changing them, but isn't installed.";
    assert_eq!((tool["state"].as_str(), tool["why"].as_str()), (Some("missing"), Some(format!("ui: {why}").as_str())));
    let install = tool["install"].as_str().unwrap();
    let mut lines = install.lines();
    assert!(lines.next().unwrap().starts_with("Set-Location -LiteralPath ") && lines.next() == Some("& dotnet tool install --global dotnet-coverage"), "from its own folder: {install}");
    // (Its run, made without the tool, says why it gave none; one that failed for another reason doesn't)
    let none = |dir: &Path| coverage::reports_of(&root.join("ui"), Framework::Dotnet, dir, std::time::SystemTime::now(), &[]).unwrap_err();
    let results = dir.path().join("results");
    std::fs::create_dir_all(&results).unwrap();
    assert!(none(&results).starts_with(".NET's run wrote no coverage report"));
    std::fs::write(results.join("dotnet-coverage-missing"), "").unwrap();
    assert_eq!(none(&results), why);
    // Another repository that can: coverage runs, and the one that can't is still said
    make("api", "Microsoft.Testing.Extensions.CodeCoverage");
    let tool = of(tests_coverage_tools(&app).await.unwrap());
    assert_eq!((tool["state"].as_str(), tool["why"].as_str()), (Some("partly"), Some(format!("ui: {why}").as_str())));
    // Only the repositories chosen on the page, and only the projects the solutions chosen hold, are looked in
    let choose = |key: &str, chosen: Value| app.state::<CurrentProject>().lock().unwrap().data.insert(String::from(key), chosen);
    choose(repos::REPOS_KEY, json!(["api"]));
    assert_eq!(of(tests_coverage_tools(&app).await.unwrap())["state"], "ready");
    choose(repos::REPOS_KEY, json!(["ui"]));
    for (solution, name) in [("One.slnx", "A.Test"), ("Two.slnx", "B.Test")] {
        std::fs::write(root.join("ui").join(solution), format!(r#"<Solution><Project Path="tests/{name}/{name}.csproj" /></Solution>"#)).unwrap();
    }
    choose(dotnet::SOLUTIONS_KEY, json!(["ui/Two.slnx"]));
    let tool = of(tests_coverage_tools(&app).await.unwrap());
    assert!(tool["why"].as_str().unwrap().starts_with("ui: tests/B.Test/B.Test.csproj references no coverage package "), "{tool}");
}

/// Each repository's coverage is kept on its own: a run of one, or one that gives no report, leaves the others' as
/// they were, and only the repositories chosen are shown.
#[test]
fn each_repositorys_coverage_is_kept_and_shown_on_its_own() {
    let file = |path: &str, covered: Vec<u32>| coverage::FileCoverage { path: String::from(path), group: path.split('/').next().unwrap().to_string(), covered, uncovered: vec![9], ..coverage::FileCoverage::default() };
    let both = [String::from("api"), String::from("ui")];
    let mut kept = coverage::CoverageKept::default();
    kept.record(Framework::Vitest, "ui", 5, Ok((vec![file("ui/a.ts", vec![1])], vec![String::from("All")])));
    kept.record(Framework::Vitest, "api", 6, Ok((vec![file("api/b.ts", vec![1, 2])], vec![String::from("All")])));
    let paths = |v: &Value| v["frameworks"].as_array().unwrap().iter().flat_map(|f| f["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap().to_string())).collect::<Vec<_>>();
    let view = kept.view(&both);
    assert_eq!(paths(&view), vec!["ui/a.ts", "api/b.ts"]);
    assert_eq!((view["frameworks"][0]["at"].as_u64(), &view["frameworks"][0]["measured"]), (Some(6), &json!(["api: All", "ui: All"])));
    let ui = kept.view(&both[1..]);
    assert_eq!((paths(&ui), ui["frameworks"][0]["at"].as_u64(), ui["frameworks"][0]["total"]["lines"].as_u64()), (vec![String::from("ui/a.ts")], Some(5), Some(2)));
    // One runs again, and the other gives no report: neither loses what the other has
    kept.record(Framework::Vitest, "ui", 7, Ok((vec![file("ui/c.ts", vec![1])], Vec::new())));
    kept.record(Framework::Vitest, "api", 7, Err(String::from("none")));
    let view = kept.view(&both);
    assert_eq!((paths(&view), view["errors"][0]["error"].as_str()), (vec![String::from("api/b.ts"), String::from("ui/c.ts")], Some("api: none")));
    assert_eq!(kept.view(&both[1..])["errors"], json!([]));
    assert_eq!(kept.view(&[])["frameworks"], json!([]));
}

/// Red in Files: where a test failing in its latest run failed, its own line and the places its failure names in the
/// project's own files (not the language's or a package's), whatever its framework writes; none once it passes.
#[test]
fn a_failing_tests_places_are_its_failed_lines_until_it_passes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for path in ["src/cart.rs", "src/Cart.cs", "tests/test_cart.py", "web/cart.ts", "Build.ps1"] {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), "x\n").unwrap();
    }
    let mut test = case("shop src/lib.rs", &["cart", "tests"], "totals");
    test.file = Some(String::from("src/cart.rs"));
    test.line = Some(20);
    let mut kept = Kept { tests: vec![test.clone()], ..Kept::default() };
    let message = "thread 'cart::tests::totals' panicked at src/cart.rs:12:5:\nleft != right\n   at /rustc/abc/library/core/src/panicking.rs:75:14\n   in /x/src/Cart.cs:line 7\ntests/test_cart.py:9: AssertionError\n  at web/cart.ts:4:2\n  at node_modules/vitest/dist/index.js:1:1\nat <ScriptBlock>, Build.ps1: line 3";
    let failed = Outcome { id: test.id.clone(), verdict: Verdict::Failed, ms: None, message: Some(message.replace("/x/", &format!("{}/", root.to_string_lossy().replace('\\', "/")))), file: Some(String::from("src/cart.rs")), line: Some(12) };
    kept.record(vec![failed], 1, "", "Every test");
    assert_eq!(failed_lines(root, &kept, "src/cart.rs"), vec![12, 20], "the place it failed and the test's own line");
    assert_eq!(failed_lines(root, &kept, "src/Cart.cs"), vec![7]);
    assert_eq!(failed_lines(root, &kept, "tests/test_cart.py"), vec![9]);
    assert_eq!(failed_lines(root, &kept, "web/cart.ts"), vec![4]);
    assert_eq!(failed_lines(root, &kept, "Build.ps1"), vec![3]);
    assert!(places_in(root, message).iter().all(|(f, _)| !f.contains("panicking") && !f.contains("node_modules")));
    // Passing now: none
    kept.record(vec![Outcome { id: test.id.clone(), verdict: Verdict::Passed, ms: None, message: None, file: None, line: None }], 2, "", "Every test");
    assert!(failed_lines(root, &kept, "src/cart.rs").is_empty());
}

/// A .NET project at the root that isn't a test project has none of the tests: the test projects in its folders are
/// run (before, `dotnet test` of the root's project ran none); a solution, or a test project, at the root is run.
#[test]
fn a_dotnet_root_project_without_tests_runs_its_test_projects() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("Shop.csproj"), "<Project />").unwrap();
    for name in ["Shop.Tests", "Shop.Api.Tests"] {
        std::fs::create_dir_all(root.join("tests").join(name)).unwrap();
        std::fs::write(root.join("tests").join(name).join(format!("{name}.csproj")), r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Microsoft.NET.Test.Sdk" /></ItemGroup></Project>"#).unwrap();
    }
    assert_eq!(dotnet::targets(root, &[]), vec!["tests/Shop.Api.Tests/Shop.Api.Tests.csproj", "tests/Shop.Tests/Shop.Tests.csproj"]);
    std::fs::write(root.join("Shop.sln"), "").unwrap();
    assert_eq!(dotnet::targets(root, &[]), vec!["Shop.sln"]);
}

/// A run on save is named by the first few files saved, the rest counted: a checkout saves thousands at once, and the
/// run's name is shown, kept with its results and written into its script.
#[test]
fn a_run_on_save_names_a_few_of_the_files_saved() {
    assert_eq!(saved_label(&[String::from("src/cart.rs")]), "Saved: src/cart.rs");
    assert_eq!(saved_label(&[String::from("a.rs"), String::from("b.rs"), String::from("c.rs")]), "Saved: a.rs, b.rs, c.rs");
    let many: Vec<String> = (0..5000).map(|n| format!("src/f{n}.rs")).collect();
    assert_eq!(saved_label(&many), "Saved: src/f0.rs, src/f1.rs, src/f2.rs and 4997 more");
}

/// Finding the tests, running them and looking for coverage's tools give PowerShell the project's variables marked as
/// environment variables (2026-12-11: a .NET project's private feed needs `GH_USER` and `GH_PAT` to restore, and the
/// listing failed with NU1301).
#[tokio::test(flavor = "multi_thread")]
async fn finding_and_running_tests_get_the_projects_marked_variables() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root, played) = project(dir.path());
    crate::services::project_env::tests::trusted_project(&app, &root, &["GH_USER|text|", "GH_PAT|secret|"], &[("GH_USER", json!("erik")), ("GH_PAT", json!("ghp_1"))]);
    play_frameworks(&played, &root, Arc::default(), Arc::default());
    tests_refresh(&app).unwrap();
    until("listed", || list(&app)["listing"] == false && list(&app)["tests"].as_array().is_some_and(|t| t.len() == 3)).await;
    tests_coverage_tools(&app).await.unwrap();
    tests_run(app.clone(), Pick { scope: String::from("all"), ..Pick::default() }).await.unwrap();
    until("ran", || list(&app)["running"].is_null() && !list(&app)["lastRun"].is_null()).await;
    let calls = played.calls_of("pwsh");
    let (finding, running): (Vec<_>, Vec<_>) = calls.iter().filter(|c| c.arg_after("-Command").is_some() || c.arg_after("-File").is_some()).partition(|c| c.arg_after("-Command").is_some());
    assert!(!finding.is_empty() && !running.is_empty());
    for call in finding.iter().chain(&running) {
        assert_eq!((call.var("GH_USER"), call.var("GH_PAT")), (Some("erik"), Some("ghp_1")), "{:?}", call.args);
    }
}

/// What each part of a run does on the played computer: Cargo's (`cargo`) and pytest's (`pytest`), given how many
/// parts have started, the call (to print or wait on), and the part's script; its exit code.
type PartPlay = Arc<dyn Fn(&str, &Arc<std::sync::atomic::AtomicUsize>, &mut crate::os::Call, &str) -> i32 + Send + Sync>;

/// The played PowerShell listing Cargo's and pytest's tests as `play_frameworks` does, each part of a run (its own
/// script) played by `part`.
fn play_parts(played: &crate::os::Played, root: &Path, part: PartPlay) -> Arc<std::sync::atomic::AtomicUsize> {
    let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let src = root.join("src/lib.rs").to_string_lossy().replace('\\', "/");
    let counted = started.clone();
    played.pwsh(move |mut call| {
        if let Some(command) = call.arg_after("-Command").map(String::from) {
            if command.contains("cargo metadata") {
                call.print(&json!({ "packages": [{ "name": "shop", "targets": [{ "name": "shop", "kind": ["lib"], "src_path": src }] }] }).to_string());
            } else if command.contains("cargo test") {
                call.print("     Running unittests src/lib.rs (target/debug/deps/shop-1f2e)\ncart::tests::adds: test\ncart::tests::totals: test\n\n2 tests, 0 benchmarks\n");
            } else if command.contains("--collect-only") {
                call.print("tests/test_cart.py::test_empty\n\n1 test collected\n");
            }
            return 0;
        }
        let script = std::fs::read_to_string(call.arg_after("-File").unwrap_or_default()).unwrap_or_default();
        let which = if script.contains("& cargo test") { "cargo" } else { "pytest" };
        counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        part(which, &counted, &mut call, &script)
    });
    started
}

/// Cargo's passing results, as its part prints them.
fn cargo_passes(call: &mut crate::os::Call) -> i32 {
    call.print("     Running unittests src/lib.rs (target/debug/deps/shop-1f2e)\r\ntest cart::tests::adds ... ok\r\ntest cart::tests::totals ... FAILED\r\n\r\n---- cart::tests::totals stdout ----\r\nthread 'cart::tests::totals' panicked at src/cart.rs:4:20:\r\nnot right\r\n\r\nfailures:\r\n");
    1
}

/// pytest's passing result, written where its part's script says.
fn pytest_passes(script: &str) -> i32 {
    let at = script.find("--junitxml=").unwrap();
    let rest = &script[at + "--junitxml='".len()..];
    let path = rest[..rest.find('\'').unwrap()].replace("''", "'");
    std::fs::write(path, r#"<testsuites><testsuite><testcase classname="tests.test_cart" name="test_empty" time="0.002"/></testsuite></testsuites>"#).unwrap();
    0
}

/// Waits until both parts have started, or 60 s (said, when they never were together).
fn wait_for_both(started: &Arc<std::sync::atomic::AtomicUsize>, call: &mut crate::os::Call) -> bool {
    let since = std::time::Instant::now();
    while started.load(std::sync::atomic::Ordering::SeqCst) < 2 {
        if since.elapsed() > Duration::from_secs(60) || call.killed() {
            call.print("never together\r\n");
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    true
}

async fn listed_project(dir: &Path, part: PartPlay) -> (AppCtx, PathBuf, crate::os::Played) {
    let (app, root, played) = project(dir);
    play_parts(&played, &root, part);
    tests_refresh(&app).unwrap();
    until("listed", || list(&app)["listing"] == false && list(&app)["tests"].as_array().is_some_and(|t| t.len() == 3)).await;
    (app, root, played)
}

/// Each framework's part of a run starts at the same time as the others, in a terminal of its own, and each test's
/// outcome is read from its own part and kept against it; the last run counts them all, and names each part.
#[tokio::test(flavor = "multi_thread")]
async fn a_runs_frameworks_run_together_each_in_its_own_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _root, played) = listed_project(dir.path(), Arc::new(|which, started, call, script| {
        if !wait_for_both(started, call) {
            return 1;
        }
        if which == "cargo" { cargo_passes(call) } else { pytest_passes(script) }
    }))
    .await;
    tests_run(app.clone(), Pick { scope: String::from("all"), ..Pick::default() }).await.unwrap();
    until("ran", || list(&app)["running"].is_null() && !list(&app)["lastRun"].is_null()).await;
    let listed = list(&app);
    assert_eq!((listed["lastRun"]["passed"].as_u64(), listed["lastRun"]["failed"].as_u64()), (Some(2), Some(1)), "{}", listed["lastRun"]);
    assert_eq!(last_of(&listed, "adds")["verdict"], "passed");
    assert_eq!(last_of(&listed, "totals")["verdict"], "failed");
    assert_eq!(last_of(&listed, "test_empty")["verdict"], "passed");
    let terminals: HashSet<String> = listed["lastRun"]["parts"].as_array().unwrap().iter().map(|p| p["terminal"].as_str().unwrap().to_string()).collect();
    assert_eq!(terminals, HashSet::from([String::from("Tests: Cargo"), String::from("Tests: pytest")]));
    let files: Vec<_> = played.calls_of("pwsh").into_iter().filter(|c| c.arg_after("-File").is_some()).collect();
    assert_eq!(files.len(), 2, "one script for each part");
}

/// A part that fails before any result (Cargo's build) doesn't stop the others: pytest's outcome is kept, and the
/// last run says why Cargo's part gave none.
#[tokio::test(flavor = "multi_thread")]
async fn a_failing_part_doesnt_stop_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _root, _played) = listed_project(dir.path(), Arc::new(|which, _, call, script| {
        if which == "cargo" {
            call.print("error[E0425]: cannot find value `x`\r\n");
            101
        } else {
            pytest_passes(script)
        }
    }))
    .await;
    tests_run(app.clone(), Pick { scope: String::from("all"), ..Pick::default() }).await.unwrap();
    until("ran", || list(&app)["running"].is_null() && !list(&app)["lastRun"].is_null()).await;
    let listed = list(&app);
    assert_eq!(last_of(&listed, "test_empty")["verdict"], "passed");
    assert_eq!(listed["lastRun"]["passed"].as_u64(), Some(1));
    let parts = listed["lastRun"]["parts"].as_array().unwrap();
    let cargo = parts.iter().find(|p| p["name"] == "Cargo").unwrap();
    assert_eq!(cargo["state"], "error");
    assert!(cargo["error"].as_str().unwrap().contains("Tests: Cargo"), "{cargo}");
    assert_eq!(parts.iter().find(|p| p["name"] == "pytest").unwrap()["state"], "passed");
}

/// Stop ends every part of a run, and the run ends, with nothing kept as passed.
#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_run_ends_every_part() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _root, played) = listed_project(dir.path(), Arc::new(|_, _, call, _| {
        call.wait_until_ended();
        1
    }))
    .await;
    tests_run(app.clone(), Pick { scope: String::from("all"), ..Pick::default() }).await.unwrap();
    until("both parts running", || played.calls_of("pwsh").iter().filter(|c| c.arg_after("-File").is_some() && played.is_running(c.pid)).count() == 2).await;
    tests_stop(&app).unwrap();
    until("stopped", || list(&app)["running"].is_null() && !list(&app)["lastRun"].is_null()).await;
    for call in played.calls_of("pwsh").iter().filter(|c| c.arg_after("-File").is_some()) {
        assert!(!played.is_running(call.pid), "{:?} still running", call.args);
    }
    assert!(list(&app)["lastRun"]["parts"].as_array().unwrap().iter().all(|p| p["state"] == "stopped"), "{}", list(&app)["lastRun"]);
}

/// Stop ends the run's own parts, not what the user has since run in the terminal of a part that ended.
#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_run_leaves_a_later_run_in_its_terminal_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root, _played) = listed_project(dir.path(), Arc::new(|_, _, call, _| {
        call.wait_until_ended();
        1
    }))
    .await;
    let target = runs::run_target(app.state(), app.state(), None).unwrap();
    let terminal = String::from("Tests: Cargo");
    let request = RunRequest { terminal_id: terminal.clone(), script_content: String::from("cargo run"), args: Vec::new(), in_separate_window: false, is_page_script: false, display_script: None, cols: None, rows: None, content_only: true, language: Default::default() };
    let later = runs::start_now(&app, &target, &request).await.unwrap();
    {
        // (Its part has ended there, its results being read)
        let mut live = live(&app).unwrap();
        let key = path_key(&root.to_string_lossy());
        live.running.insert(key.clone(), String::from("all"));
        live.parts.insert(key, vec![PartState { name: String::from("Cargo"), terminal: terminal.clone(), state: String::from("running"), ..Default::default() }]);
    }
    tests_stop(&app).unwrap();
    let now = app.state::<Runs>().lock().unwrap().info(&target.project_id, &terminal).unwrap();
    assert!(now.run == later.run && !now.stopped, "{now:?}");
    runs::stop_this_run(&app, &target.project_id, &terminal, later.run).unwrap();
}

/// Cargo's part is split by Cargo project (each with its own build), each a part of its own named for its folder;
/// the other frameworks are a part each.
#[test]
fn cargo_is_a_part_for_each_project() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"shop\"\n").unwrap();
    std::fs::create_dir_all(root.join("e2e")).unwrap();
    std::fs::write(root.join("e2e/Cargo.toml"), "[package]\nname = \"shop-e2e\"\n").unwrap();
    let parts = parts_for(root, &[(Framework::Cargo, None), (Framework::Pytest, None)], &[], 4, root, None);
    let named: Vec<(&str, String)> = parts.iter().map(|p| (p.name.as_str(), p.terminal())).collect();
    assert_eq!(named, vec![("Cargo", String::from("Tests: Cargo")), ("Cargo (e2e)", String::from("Tests: Cargo (e2e)")), ("pytest", String::from("Tests: pytest"))]);
    assert!(parts[1].lines.iter().any(|l| l.contains("e2e/Cargo.toml")) && !parts[0].lines.iter().any(|l| l.contains("e2e/Cargo.toml")), "{parts:?}");
}

/// Pester runs a file's tests one at a time, so its tests are shared out into parts that run at once, each in
/// PowerShell of its own writing its results in a folder of its own (so a part reads only its own). A whole run's parts
/// each find the tests themselves as they start and run their share, never the listed lines: a file changed since the
/// list (its lines moved) had every part select nothing, 2026-12-11. Chosen tests are shared out in line order,
/// each file's apart, and found by their names as their part starts; with coverage, one part, whose report covers them all.
#[test]
fn pesters_tests_are_shared_out_into_parts_that_run_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let test = |file: &str, line: u32| {
        let unit = format!("tests/powershell/{file}");
        TestCase::new(Framework::Pester, &unit, &unit, vec![String::from("x")], &format!("t{line}"), Some(unit.clone()), Some(line), &format!("{unit}:{line}"), Vec::new())
    };
    let tests = vec![test("Build.Tests.ps1", 30), test("Build.Tests.ps1", 10), test("Build.Tests.ps1", 20), test("Build.Tests.ps1", 40), test("Publish.Tests.ps1", 5), test("Publish.Tests.ps1", 9)];
    let out = root.join("results");
    let parts = parts_for(root, &[(Framework::Pester, None)], &tests, 3, &out, None);
    let named: Vec<&str> = parts.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(named, vec!["Pester (1 of 3)", "Pester (2 of 3)", "Pester (3 of 3)"]);
    for (n, part) in parts.iter().enumerate() {
        let script = part.lines.join("\n");
        assert!(script.contains("$find.Run.SkipRun = $true") && script.contains(&format!("-Skip ({n} * $each)")) && script.contains("/ 3)"), "{script}");
        assert!(!script.contains("Build.Tests.ps1:"), "{script}");
        assert!(part.dir.starts_with(&out) && script.contains(&*part.dir.to_string_lossy()));
    }
    assert_eq!(parts.iter().map(|p| &p.dir).collect::<std::collections::HashSet<_>>().len(), parts.len());
    // (Never more parts than tests listed, and one when none are listed yet)
    assert_eq!(parts_for(root, &[(Framework::Pester, None)], &tests[..2], 8, &out, None).len(), 2);
    assert_eq!(parts_for(root, &[(Framework::Pester, None)], &[], 8, &out, None).iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["Pester"]);
    // (Chosen tests, by their names, each file's in line order)
    let chosen = parts_for(root, &[(Framework::Pester, Some(tests.iter().cloned().map(Filter::Test).collect()))], &tests, 3, &out, None);
    assert_eq!(chosen.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec![
        "Pester (tests/powershell/Build.Tests.ps1, 1 of 2)",
        "Pester (tests/powershell/Build.Tests.ps1, 2 of 2)",
        "Pester (tests/powershell/Publish.Tests.ps1)",
    ]);
    let script = |at: usize| chosen[at].lines.join("\n");
    assert!(script(0).contains("Build.Tests.ps1 › x › t10'") && script(0).contains("Build.Tests.ps1 › x › t20'") && !script(0).contains("t30"), "{}", script(0));
    assert!(script(1).contains("Build.Tests.ps1 › x › t30'") && script(1).contains("Build.Tests.ps1 › x › t40'"), "{}", script(1));
    let one = parts_for(root, &[(Framework::Pester, Some(vec![Filter::Test(tests[4].clone())]))], &tests, 3, &out, None);
    assert_eq!(one.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["Pester (tests/powershell/Publish.Tests.ps1)"]);
    // (A -ForEach test's cases share a line, which runs them all: they're kept in one part)
    let cases = vec![test("Build.Tests.ps1", 10), test("Build.Tests.ps1", 20), test("Build.Tests.ps1", 20), test("Build.Tests.ps1", 30)];
    let split = parts_for(root, &[(Framework::Pester, Some(cases.iter().cloned().map(Filter::Test).collect()))], &cases, 4, &out, None);
    let at_20: Vec<usize> = split.iter().enumerate().filter(|(_, p)| p.lines.join("\n").contains("Build.Tests.ps1 › x › t20'")).map(|(i, _)| i).collect();
    assert_eq!(at_20.len(), 1, "{split:?}");
    let covered = parts_for(root, &[(Framework::Pester, None)], &tests, 3, &out, Some(coverage::Settings::default()));
    assert_eq!(covered.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["Pester"]);
}

/// A project folder holding several repositories (none itself): each one's tests are found and run from its own
/// folder, named from the project's root, each repository's part its own; only those chosen are found, shown and run.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_of_repositories_finds_and_runs_each_chosen_ones_tests_from_its_own_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
    let team = dir.path().join("team");
    for repo in ["admin", "shop"] {
        let root = team.join(repo);
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::write(root.join("pytest.ini"), "[pytest]\n").unwrap();
        std::fs::write(root.join("tests/test_cart.py"), "def test_empty():\n    pass\n").unwrap();
        commit_all(&root);
    }
    let path = team.to_string_lossy().to_string();
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = path.clone();
        p.id = String::from("p1");
    }
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([path]));
    }
    let played = crate::os::play(&app);
    let listed_in = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let scripts = Arc::new(Mutex::new(Vec::<String>::new()));
    let (seen, ran) = (listed_in.clone(), scripts.clone());
    played.pwsh(move |mut call| {
        if call.arg_after("-Command").is_some_and(|c| c.contains("--collect-only")) {
            seen.lock().unwrap().push(call.cwd.clone().unwrap_or_default());
            call.print("tests/test_cart.py::test_empty\n\n1 test collected\n");
            return 0;
        }
        if call.arg_after("-Command").is_some() {
            return 0;
        }
        let script = std::fs::read_to_string(call.arg_after("-File").unwrap_or_default()).unwrap_or_default();
        ran.lock().unwrap().push(script.clone());
        pytest_passes(&script)
    });
    tests_refresh(&app).unwrap();
    until("listed", || list(&app)["listing"] == false && list(&app)["tests"].as_array().is_some_and(|t| t.len() == 2)).await;
    let listed = list(&app);
    assert_eq!(listed["repos"], json!([{ "repo": "admin", "chosen": true }, { "repo": "shop", "chosen": true }]));
    let mut groups: Vec<&str> = listed["tests"].as_array().unwrap().iter().map(|t| t["group"].as_str().unwrap()).collect();
    groups.sort();
    assert_eq!(groups, vec!["admin/tests/test_cart.py", "shop/tests/test_cart.py"]);
    let mut folders = listed_in.lock().unwrap().clone();
    folders.sort();
    assert_eq!(folders, vec![team.join("admin"), team.join("shop")], "each listed from its own folder");
    tests_run(app.clone(), Pick { scope: String::from("all"), ..Pick::default() }).await.unwrap();
    until("ran", || list(&app)["running"].is_null() && !list(&app)["lastRun"].is_null()).await;
    let listed = list(&app);
    assert_eq!(listed["lastRun"]["passed"].as_u64(), Some(2), "{}", listed["lastRun"]);
    assert!(listed["tests"].as_array().unwrap().iter().all(|t| t["last"]["verdict"] == "passed"), "{}", listed["tests"]);
    let mut names: Vec<String> = listed["lastRun"]["parts"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect();
    names.sort();
    assert_eq!(names, vec!["admin: pytest", "shop: pytest"]);
    for repo in ["admin", "shop"] {
        let from = format!("Set-Location -LiteralPath '{}'", team.join(repo).to_string_lossy());
        assert!(scripts.lock().unwrap().iter().any(|s| s.contains(&from)), "{repo}'s part runs from its folder");
    }
    // Only shop chosen: admin's tests are neither shown nor run, nor found again
    app.state::<CurrentProject>().lock().unwrap().data.insert(String::from(repos::REPOS_KEY), json!(["shop"]));
    let listed = list(&app);
    assert_eq!(listed["repos"], json!([{ "repo": "admin", "chosen": false }, { "repo": "shop", "chosen": true }]));
    assert_eq!(listed["tests"].as_array().unwrap().iter().map(|t| t["group"].as_str().unwrap()).collect::<Vec<_>>(), vec!["shop/tests/test_cart.py"]);
    scripts.lock().unwrap().clear();
    tests_run(app.clone(), Pick { scope: String::from("all"), ..Pick::default() }).await.unwrap();
    until("ran shop's", || list(&app)["running"].is_null() && list(&app)["lastRun"]["parts"].as_array().is_some_and(|p| p.len() == 1)).await;
    assert_eq!(list(&app)["lastRun"]["parts"][0]["name"], "shop: pytest");
    assert!(scripts.lock().unwrap().iter().all(|s| !s.contains(&*team.join("admin").to_string_lossy())));
    listed_in.lock().unwrap().clear();
    tests_refresh(&app).unwrap();
    until("found again", || list(&app)["listing"] == false && !listed_in.lock().unwrap().is_empty()).await;
    assert_eq!(listed_in.lock().unwrap().clone(), vec![team.join("shop")]);
}
