//! Triggers: their patterns, schedules and git events, and a project's triggers running on their own.

use super::*;
use crate::datatypes::{CurrentProject, SharedAppData};
use chrono::NaiveDate;

fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
    // (December 2026: the 7th is a Monday, the 12th a Saturday)
    NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(hour, minute, 0).unwrap()
}

/// Many `**` against a deep path is answered at once (2026-12-09: it took exponential time), as before.
#[test]
fn many_any_folders_against_a_deep_path_are_quick() {
    let pattern = format!("{}x.scss", "**/".repeat(20));
    let deep = format!("{}y.scss", "a/".repeat(200));
    assert!(!path_matches(&pattern, &deep));
    assert!(path_matches(&pattern, &format!("{}x.scss", "a/".repeat(200))));
    assert!(path_matches("**", "a/b/c") && path_matches("a/**", "a") && path_matches("**/b/**/d", "a/b/c/d"));
    assert!(!path_matches("a/**/c", "a/b") && !path_matches("a/*/c", "a/b/x/c"));
}

#[test]
fn patterns_match_paths_across_folders() {
    assert!(path_matches("src/**/*.scss", "src/styles/site.scss"));
    assert!(path_matches("src/**/*.scss", "src/site.scss"));
    assert!(!path_matches("src/**/*.scss", "lib/site.scss"));
    assert!(path_matches("*.scss", "deep/in/here/a.scss"), "a name alone matches in any folder");
    assert!(path_matches("package-lock.json", "package-lock.json"));
    assert!(!path_matches("src/*.ts", "src/a/b.ts"));
}

#[test]
fn schedules_come_due_once_at_their_time_and_every_so_often() {
    let daily = Schedule { at: String::from("08:30"), ..Default::default() };
    assert!(schedule_due(&daily, at(7, 8, 29), at(7, 8, 30), None));
    assert!(!schedule_due(&daily, at(7, 8, 30), at(7, 8, 32), None), "once");
    assert!(!schedule_due(&daily, at(7, 9, 0), at(7, 9, 2), None));
    let weekdays = Schedule { weekdays: true, ..daily.clone() };
    assert!(!schedule_due(&weekdays, at(12, 8, 29), at(12, 8, 30), None), "not on a Saturday");
    let every = Schedule { every: Some(15), ..Default::default() };
    assert!(!schedule_due(&every, at(7, 9, 0), at(7, 9, 10), None));
    assert!(schedule_due(&every, at(7, 9, 0), at(7, 9, 16), Some(at(7, 9, 0))));
    assert!(!schedule_due(&every, at(7, 9, 16), at(7, 9, 20), Some(at(7, 9, 16))));
}

#[test]
fn head_moves_read_as_checkouts_commits_and_pulls() {
    let head = |b: &str, c: &str| (b.to_string(), c.to_string());
    assert_eq!(git_event(&head("main", "a"), &head("main", "a"), None), None);
    assert_eq!(git_event(&head("main", "a"), &head("feature", "b"), Some("a")), Some("checkout"));
    assert_eq!(git_event(&head("main", "a"), &head("main", "b"), Some("a")), Some("commit"));
    assert_eq!(git_event(&head("main", "a"), &head("main", "c"), Some("b")), Some("pull"));
}

#[tokio::test]
async fn bad_triggers_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    std::fs::create_dir_all(dir.path().join("repo")).unwrap();
    app.state::<CurrentProject>().lock().unwrap().path = dir.path().join("repo").to_string_lossy().to_string();
    let t = |json: Value| -> Trigger { serde_json::from_value(json).unwrap() };
    let bad = |trigger: Trigger| triggers_save(&app, Triggers { triggers: vec![trigger] }, &crate::services::whole_files::Base::unchecked()).unwrap_err();
    assert!(bad(t(json!({ "id": "a", "name": "A", "run": "x" }))).contains("needs a moment"));
    assert!(bad(t(json!({ "id": "a", "name": "A", "open": true }))).contains("a script or command, an agent, a favorite script, or a page's script"));
    // Task Proxy opening is a moment, and a favorite script something to run
    triggers_save(&app, Triggers { triggers: vec![t(json!({ "id": "c", "name": "C", "favorite": "serve", "appOpen": true }))] }, &crate::services::whole_files::Base::unchecked()).unwrap();
    triggers_save(&app, Triggers { triggers: vec![t(json!({ "id": "b", "name": "B", "agent": "summary", "open": true }))] }, &crate::services::whole_files::Base::unchecked()).unwrap();
    assert!(bad(t(json!({ "id": "a", "name": "A", "run": "x", "git": ["push"] }))).contains("isn't pull, checkout or commit"));
    assert!(bad(t(json!({ "id": "a", "name": "A", "run": "x", "schedule": { "at": "8.30" } }))).contains("isn't HH:MM"));
    triggers_save(&app, Triggers { triggers: vec![t(json!({ "id": "a", "name": "A", "run": "x", "open": true }))] }, &crate::services::whole_files::Base::unchecked()).unwrap();
    assert_eq!(triggers_list(&app).unwrap().triggers.len(), 1);
}

/// Turned on here in a trusted project: the project opening, a file saved and a commit each run their trigger once,
/// in its terminal, saying what started it; one not turned on here never runs, nor any while paused.
#[tokio::test(flavor = "multi_thread")]
async fn triggers_turned_on_here_run_when_their_moment_comes() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/site.scss"), "a {}").unwrap();
    let repo = git2::Repository::init(&root).unwrap();
    let sig = git2::Signature::now("Test", "test@example.com").unwrap();
    let commit = |message: &str| {
        let mut index = repo.index().unwrap();
        index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let parents: Vec<git2::Commit> = repo.head().ok().and_then(|h| h.peel_to_commit().ok()).into_iter().collect();
        let parents: Vec<&git2::Commit> = parents.iter().collect();
        repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parents).unwrap();
    };
    commit("Start");
    let path = root.to_string_lossy().to_string();
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = path.clone();
        p.id = String::from("p1");
        p.data.insert(String::from(ON_KEY), json!(["open", "styles", "deps"]));
    }
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([path]));
    }
    let t = |json: Value| -> Trigger { serde_json::from_value(json).unwrap() };
    let triggers = vec![
        t(json!({ "id": "open", "name": "On open", "run": "Write-Host opened", "open": true })),
        t(json!({ "id": "styles", "name": "Styles", "run": "npm run styles", "files": "src/**/*.scss" })),
        t(json!({ "id": "deps", "name": "Packages", "run": "npm ci", "git": ["commit"], "changed": "package.json" })),
        t(json!({ "id": "theirs", "name": "Theirs", "run": "rm -rf /", "open": true })),
    ];
    triggers_save(&app, Triggers { triggers }, &crate::services::whole_files::Base::unchecked()).unwrap();
    let played = crate::os::play(&app);
    let scripts = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
    let kept = scripts.clone();
    played.pwsh(move |call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        kept.lock().unwrap().push(std::fs::read_to_string(file).unwrap_or_default());
        0
    });
    let ran = |text: &str| scripts.lock().unwrap().iter().filter(|s| s.contains(text)).count();
    // Opening: the open trigger turned on here, never theirs
    tick(&app, at(7, 9, 0)).await;
    until("ran on opening", || ran("Started by the project opening") == 1).await;
    assert_eq!(ran("rm -rf"), 0);
    tick(&app, at(7, 9, 1)).await;
    // A style saved (the system saying so)
    std::fs::write(root.join("src/site.scss"), "a { color: red }").unwrap();
    played.files_changed(&[root.join("src/site.scss")]);
    tick(&app, at(7, 9, 2)).await;
    until("ran on the save", || ran("npm run styles") == 1).await;
    assert!(scripts.lock().unwrap().iter().any(|s| s.contains("Started by src/site.scss changing")));
    // A commit without package.json: nothing; with it: the packages
    std::fs::write(root.join("notes.txt"), "x").unwrap();
    commit("Notes");
    tick(&app, at(7, 9, 3)).await;
    std::fs::write(root.join("package.json"), "{}").unwrap();
    commit("Packages");
    tick(&app, at(7, 9, 4)).await;
    until("ran on the commit", || ran("npm ci") == 1).await;
    assert!(scripts.lock().unwrap().iter().any(|s| s.contains("Started by a commit")));
    // Paused: nothing runs
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from(PAUSED_KEY), json!(true));
    std::fs::write(root.join("src/site.scss"), "a { color: blue }").unwrap();
    tick(&app, at(7, 9, 5)).await;
    assert_eq!(ran("npm run styles"), 1);
    // An agent's trigger starts its job
    app.state::<SharedAppData>().lock().unwrap().data.remove(PAUSED_KEY);
    std::fs::create_dir_all(root.join(".taskproxy/agents")).unwrap();
    std::fs::write(root.join(".taskproxy/agents/summary.json"), r#"{ "name": "Summary", "instructions": "Sum up.", "tools": [] }"#).unwrap();
    let agent = t(json!({ "id": "agent", "name": "Agent", "agent": "summary", "schedule": { "every": 1 } }));
    run_trigger(&app, &agent, "its schedule", at(7, 9, 6), &crate::services::logs::root(&app).unwrap()).await.unwrap();
    let jobs = crate::services::agents::agents_list(&app).unwrap();
    assert_eq!(jobs["jobs"][0]["agent"], "summary");
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from(PAUSED_KEY), json!(true));
    let status = triggers_status(&app).unwrap();
    assert_eq!(status["paused"], true);
    assert_eq!(status["last"]["deps"]["why"], "a commit");
}

/// File triggers follow the system's file events once the project is watched: only what it says changed is looked
/// at again (a folder made with files in it, a file gone, never what .gitignore leaves out); too much to tell, or no
/// watching at all, and the project is read whole as before.
#[test]
fn file_events_keep_the_watched_files_up_to_date() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join(".gitignore"), "dist/\n").unwrap();
    std::fs::write(root.join("src/a.scss"), "a").unwrap();
    let patterns = vec![String::from("**/*.scss")];
    let mut files = files_now(&root, &patterns);
    assert_eq!(files.keys().collect::<Vec<_>>(), vec!["src/a.scss"]);
    // A folder made with a file in it, a file removed, one left out by .gitignore, and .git itself
    std::fs::create_dir_all(root.join("src/parts")).unwrap();
    std::fs::write(root.join("src/parts/b.scss"), "b").unwrap();
    std::fs::remove_file(root.join("src/a.scss")).unwrap();
    std::fs::create_dir_all(root.join("dist")).unwrap();
    std::fs::write(root.join("dist/c.scss"), "c").unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git/d.scss"), "d").unwrap();
    apply_changes(&root, &patterns, &mut files, &[root.join("src/parts"), root.join("src/a.scss"), root.join("dist/c.scss"), root.join(".git/d.scss")]);
    assert_eq!(files.keys().collect::<Vec<_>>(), vec!["src/parts/b.scss"]);
    assert_eq!(files, files_now(&root, &patterns), "the same as reading it whole");
    // A folder removed takes its files with it
    std::fs::remove_dir_all(root.join("src/parts")).unwrap();
    apply_changes(&root, &patterns, &mut files, &[root.join("src/parts")]);
    assert!(files.is_empty());
}

/// Watched: a save the system says nothing of isn't noticed until it says so, and a rescan reads the project whole;
/// where watching can't be had, the project is read whole each look, as before.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_trigger_follows_the_systems_events_or_reads_the_project() {
    for watching in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/site.scss"), "a {}").unwrap();
        let path = root.to_string_lossy().to_string();
        {
            let mut p = app.state::<CurrentProject>().lock().unwrap();
            p.path = path.clone();
            p.id = String::from("p1");
            p.data.insert(String::from(ON_KEY), json!(["styles"]));
        }
        app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([path]));
        let styles: Trigger = serde_json::from_value(json!({ "id": "styles", "name": "Styles", "run": "npm run styles", "files": "src/**/*.scss" })).unwrap();
        triggers_save(&app, Triggers { triggers: vec![styles] }, &crate::services::whole_files::Base::unchecked()).unwrap();
        let played = crate::os::play(&app);
        if !watching {
            played.without_file_events();
        }
        let runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = runs.clone();
        played.pwsh(move |_| {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            0
        });
        let ran = || runs.load(std::sync::atomic::Ordering::SeqCst);
        tick(&app, at(7, 9, 0)).await;
        assert_eq!(played.watched(), if watching { vec![root.clone()] } else { Vec::new() });
        std::fs::write(root.join("src/site.scss"), "a { color: red }").unwrap();
        tick(&app, at(7, 9, 1)).await;
        if watching {
            // (Nothing said yet: nothing read)
            assert_eq!(ran(), 0);
            played.files_rescanned();
            tick(&app, at(7, 9, 2)).await;
        }
        until("ran on the save", || ran() == 1).await;
    }
}

/// A project left that isn't a saved project stops being watched once another opens: its folder's file events aren't
/// kept for as long as the app runs, and its triggers' last runs are (a saved one with file triggers on here is still
/// watched: `opening_another_project_keeps_a_projects_head_and_watched_files`).
#[tokio::test(flavor = "multi_thread")]
async fn the_project_left_stops_being_watched() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    std::fs::create_dir_all(root.join("src")).unwrap();
    let path = root.to_string_lossy().to_string();
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = path.clone();
        p.id = String::from("p1");
        p.data.insert(String::from(ON_KEY), json!(["styles"]));
    }
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([path]));
    let styles: Trigger = serde_json::from_value(json!({ "id": "styles", "name": "Styles", "run": "npm run styles", "files": "src/**/*.scss" })).unwrap();
    triggers_save(&app, Triggers { triggers: vec![styles] }, &crate::services::whole_files::Base::unchecked()).unwrap();
    let played = crate::os::play(&app);
    tick(&app, at(7, 9, 0)).await;
    assert_eq!(played.watched(), vec![root.clone()]);
    // (Kept by the folder's key: with backslashes or capitals on Windows and macOS, never by the path as written)
    let key = crate::common::path_key(&path);
    app.state::<TriggersState>().0.lock().unwrap().get_mut(&key).unwrap().last.insert(String::from("styles"), (at(7, 8, 0), String::from("its schedule")));
    let other = dir.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    app.state::<CurrentProject>().lock().unwrap().path = other.to_string_lossy().to_string();
    tick(&app, at(7, 9, 1)).await;
    let all = app.state::<TriggersState>().0.lock().unwrap();
    let left = all.get(&key).expect("its last runs kept");
    assert!(left.watch.is_none(), "the project left isn't watched");
    assert!(left.last.contains_key("styles"));
}

/// A log trigger runs when the indexed logs get a new entry matching its search: not for what was there when it
/// first looked, nor for entries that don't match.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_trigger_runs_on_new_matching_entries() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    std::fs::create_dir_all(root.join("logs")).unwrap();
    std::fs::create_dir_all(root.join(".taskproxy/logs")).unwrap();
    std::fs::write(root.join("logs/app.log"), "2026-12-08 09:00:00 ERROR old failure\n").unwrap();
    std::fs::write(root.join(".taskproxy/logs/sources.json"), json!({ "sources": [{ "id": "app", "name": "App", "path": "logs/app.log", "index": true }] }).to_string()).unwrap();
    let path = root.to_string_lossy().to_string();
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = path.clone();
        p.id = String::from("p1");
        p.data.insert(String::from(ON_KEY), json!(["errors"]));
    }
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([path]));
    }
    let errors: Trigger = serde_json::from_value(json!({ "id": "errors", "name": "Errors", "run": "Write-Host triage", "logs": "ERROR" })).unwrap();
    triggers_save(&app, Triggers { triggers: vec![errors] }, &crate::services::whole_files::Base::unchecked()).unwrap();
    let played = crate::os::play(&app);
    let scripts = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
    let kept = scripts.clone();
    played.pwsh(move |call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        kept.lock().unwrap().push(std::fs::read_to_string(file).unwrap_or_default());
        0
    });
    let indexed = |n: u64| {
        let app = app.clone();
        move || crate::services::log_reports::logs_query(&app, crate::services::log_reports::Query { search: String::from("ERROR"), ..Default::default() }).is_ok_and(|f| f["total"].as_u64() == Some(n))
    };
    crate::commands::from_window(&app, "taskproxy", "logs_index", crate::commands::Args::new(json!({ "offset": 0 })).unwrap()).await.unwrap();
    until("indexed", indexed(1)).await;
    // The first look: what's there doesn't count
    tick(&app, at(8, 9, 0)).await;
    tick(&app, at(8, 9, 1)).await;
    assert!(scripts.lock().unwrap().is_empty());
    use std::io::Write;
    std::fs::OpenOptions::new().append(true).open(root.join("logs/app.log")).unwrap().write_all(b"2026-12-08 09:05:00 INFO fine\n2026-12-08 09:06:00 ERROR new failure\n").unwrap();
    until("the new entry indexed", indexed(2)).await;
    tick(&app, at(8, 9, 2)).await;
    until("ran", || scripts.lock().unwrap().iter().any(|s| s.contains("Write-Host triage"))).await;
    assert!(scripts.lock().unwrap()[0].contains("1 new log entry matching ERROR"), "{:?}", scripts.lock().unwrap());
    // Seen: not again
    tick(&app, at(8, 9, 3)).await;
    let runs = || app.state::<crate::services::runs::Runs>().lock().unwrap().running("p1").len();
    until("its run ended", || runs() == 0).await;
    assert_eq!(scripts.lock().unwrap().len(), 1);
}

/// A pipeline trigger runs when one of the project's repos' CI finishes the way it waits for (failing here), not for
/// what it was when first looked at; the team's told too when set to.
#[tokio::test(flavor = "multi_thread")]
async fn a_pipeline_trigger_runs_when_ci_fails() {
    assert!(pipeline_matches("failed", "failure") && pipeline_matches("any", "success") && !pipeline_matches("passed", "failure"));
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.to_string_lossy().to_string();
    let hook = "https://hooks.slack.example.com/services/T1";
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = path.clone();
        p.id = String::from("p1");
        p.data.insert(String::from(ON_KEY), json!(["broken"]));
        p.data.insert(String::from("slack_hook"), json!(hook));
        p.data.insert(String::from(super::super::team_notify::SETTINGS_KEY), json!({ "on": true, "kind": "slack", "webhook": "slack_hook", "pipelines": true }));
    }
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([path]));
    }
    let broken: Trigger = serde_json::from_value(json!({ "id": "broken", "name": "Broken build", "run": "Write-Host look", "pipeline": "failed" })).unwrap();
    triggers_save(&app, Triggers { triggers: vec![broken] }, &crate::services::whole_files::Base::unchecked()).unwrap();
    let bad: Trigger = serde_json::from_value(json!({ "id": "x", "name": "X", "run": "x", "pipeline": "sometimes" })).unwrap();
    assert!(triggers_save(&app, Triggers { triggers: vec![bad] }, &crate::services::whole_files::Base::unchecked()).is_err());
    let played = crate::os::play(&app);
    played.reply(hook, crate::os::HttpReply { status: 200, ..Default::default() });
    let scripts = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
    let kept = scripts.clone();
    played.pwsh(move |call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        kept.lock().unwrap().push(std::fs::read_to_string(file).unwrap_or_default());
        0
    });
    let show = |state: &str, url: &str| {
        let status: crate::services::ci_status::CiStatus = serde_json::from_value(json!({ "state": state, "service": "GitHub Actions", "url": url })).unwrap();
        *app.state::<crate::services::ci_status::CiShown>().0.lock().unwrap() = Some([(String::from("repo:"), status)].into());
    };
    // Already failing when first looked at: noted only
    show("failure", "https://ci/1");
    tick(&app, at(8, 10, 0)).await;
    show("running", "https://ci/2");
    tick(&app, at(8, 10, 1)).await;
    assert!(scripts.lock().unwrap().is_empty() && played.sent().is_empty());
    // The next run fails: the trigger runs, and the team's told
    show("failure", "https://ci/2");
    tick(&app, at(8, 10, 2)).await;
    until("ran", || !scripts.lock().unwrap().is_empty()).await;
    assert!(scripts.lock().unwrap()[0].contains("GitHub Actions failing"), "{:?}", scripts.lock().unwrap());
    assert!(String::from_utf8_lossy(&played.sent()[0].body).contains("GitHub Actions failed."));
    let runs = || app.state::<crate::services::runs::Runs>().lock().unwrap().running("p1").len();
    until("its run ended", || runs() == 0).await;
}

/// In a protected environment nothing runs on its own (it's said instead), and Run Now asks first.
#[tokio::test(flavor = "multi_thread")]
async fn triggers_in_a_protected_environment_dont_run_on_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let (app, host) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.to_string_lossy().to_string();
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = path.clone();
        p.id = String::from("p1");
        p.data.insert(String::from(ON_KEY), json!(["open"]));
        p.data.insert(String::from("_environments"), json!([{ "name": "prod", "protected": true }]));
    }
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([path]));
    }
    let t: Trigger = serde_json::from_value(json!({ "id": "open", "name": "On open", "run": "Write-Host opened", "open": true })).unwrap();
    triggers_save(&app, Triggers { triggers: vec![t] }, &crate::services::whole_files::Base::unchecked()).unwrap();
    let played = crate::os::play(&app);
    let ran = std::sync::Arc::new(Mutex::new(0));
    let count = ran.clone();
    played.pwsh(move |_| {
        *count.lock().unwrap() += 1;
        0
    });
    tick(&app, at(7, 9, 0)).await;
    assert_eq!(*ran.lock().unwrap(), 0);
    assert!(host.events.lock().unwrap().iter().any(|(e, p, _)| e == "triggers-changed" && p["failed"].as_str().is_some_and(|f| f.contains("protected environment"))));
    let refused = trigger_run(app.clone(), String::from("open"), false).await.unwrap_err();
    assert!(refused.starts_with(crate::services::page_scripts::PROTECTED), "{refused}");
}

/// A ticket trigger runs for each new ticket its search finds, every few minutes (the plugins ask their services):
/// the first look only notes the tickets there, and an agent's job is told which ticket started it.
#[cfg(feature = "test-support")]
#[tokio::test(flavor = "multi_thread")]
async fn a_ticket_trigger_runs_for_each_new_ticket() {
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.to_string_lossy().to_string();
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = path.clone();
        p.id = String::from("p1");
        p.data.insert(String::from(ON_KEY), json!(["triage"]));
    }
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([path]));
    }
    let triage: Trigger = serde_json::from_value(json!({ "id": "triage", "name": "Triage", "run": "Write-Host triage", "tickets": "*", "ticketsEveryone": true })).unwrap();
    triggers_save(&app, Triggers { triggers: vec![triage] }, &crate::services::whole_files::Base::unchecked()).unwrap();
    let listed = Arc::new(Mutex::new(vec![json!({ "key": "PROJ-1", "title": "Old" })]));
    let asked = Arc::new(Mutex::new(Vec::<Value>::new()));
    let mut manifest: Value = serde_json::from_str(include_str!("../../../tests/fixtures/plugins/test/plugin.json")).unwrap();
    manifest["id"] = json!("tracker");
    manifest["contributes"] = json!(["tickets"]);
    let (shown_list, heard) = (listed.clone(), asked.clone());
    crate::plugins::commands::show_plugins(
        &app,
        vec![manifest],
        Box::new(|_, _, _| Value::Null),
        Box::new(move |_, request| match request.get("tickets") {
            Some(input) => {
                heard.lock().unwrap().push(input.clone());
                Value::Array(shown_list.lock().unwrap().clone())
            }
            None => json!({}),
        }),
        Box::new(|_| Vec::new()),
        json!([]),
    )
    .unwrap();
    let played = crate::os::play(&app);
    let scripts = Arc::new(Mutex::new(Vec::<String>::new()));
    let kept = scripts.clone();
    played.pwsh(move |call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        kept.lock().unwrap().push(std::fs::read_to_string(file).unwrap_or_default());
        0
    });
    // The first look only notes PROJ-1; within five minutes the plugins aren't asked again
    tick(&app, at(7, 9, 0)).await;
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert_eq!(asked.lock().unwrap()[0], json!({ "search": "", "everyone": true }));
    listed.lock().unwrap().push(json!({ "key": "PROJ-2", "title": "Login fails" }));
    tick(&app, at(7, 9, 2)).await;
    assert_eq!(asked.lock().unwrap().len(), 1, "not asked again yet");
    tick(&app, at(7, 9, 5)).await;
    until("ran for the new ticket", || scripts.lock().unwrap().iter().any(|s| s.contains("Started by a new ticket PROJ-2: Login fails"))).await;
    assert!(!scripts.lock().unwrap().iter().any(|s| s.contains("PROJ-1")), "never for one there at the first look");
}

/// What's new among the tickets listed, by plugin and key, errors left out.
#[test]
fn new_tickets_are_those_not_seen() {
    let seen: std::collections::HashSet<String> = [String::from("jira PROJ-1")].into();
    let listed = vec![json!({ "plugin": "jira", "key": "PROJ-1", "title": "A" }), json!({ "plugin": "jira", "key": "PROJ-2", "title": "B" }), json!({ "plugin": "gitlab", "error": "Sign in" })];
    let (fresh, ids) = new_tickets(&listed, &seen);
    assert_eq!(fresh, vec![(String::from("jira PROJ-2"), String::from("PROJ-2"), String::from("B"))]);
    assert_eq!(ids.len(), 2);
}

/// An agent turned on here with a moment of its own runs then, as a trigger would; turned off, it doesn't.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_turned_on_here_runs_at_its_own_moment() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    std::fs::create_dir_all(root.join(".taskproxy/agents")).unwrap();
    std::fs::write(root.join(".taskproxy/agents/opener.json"), r#"{ "name": "Opener", "instructions": "Look.", "when": { "open": true } }"#).unwrap();
    let path = root.to_string_lossy().to_string();
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = path.clone();
        p.id = String::from("p1");
    }
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([path]));
    let jobs = |app: &AppCtx| crate::services::agents::agents_list(app).unwrap()["jobs"].as_array().unwrap().len();
    tick(&app, at(7, 9, 0)).await;
    assert_eq!(jobs(&app), 0, "not turned on here");
    app.state::<CurrentProject>().lock().unwrap().data.insert(String::from(crate::services::agents::ON_KEY), json!(["opener"]));
    // (Opened again: its moment comes)
    *app.state::<TriggersState>().1.lock().unwrap() = None;
    tick(&app, at(7, 9, 1)).await;
    assert_eq!(jobs(&app), 1);
    assert_eq!(triggers_status(&app).unwrap()["last"]["agent:opener"]["why"], "the project opening");
}

#[test]
fn the_guides_context_lists_scripts_ci_and_services() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let w = crate::services::ai_guide::tests::write_file;
    w(root, "package.json", r#"{ "scripts": { "test": "vitest", "styles": "sass src:dist" } }"#);
    w(root, "package-lock.json", "{}");
    w(root, ".github/workflows/ci.yml", "jobs: {}");
    w(root, "scripts/Test.ps1", "x");
    w(root, crate::services::project_services::SERVICES_FILE, r#"{ "services": [{ "id": "api", "name": "API", "run": "dotnet run" }] }"#);
    let files = crate::services::ai_guide::files_in(root);
    let context = guide_context(root, &files, &[]);
    assert!(context.contains("- scripts/Test.ps1") && context.contains("- styles: sass src:dist") && context.contains("- .github/workflows/ci.yml") && context.contains("- package-lock.json") && context.contains("- API: dotnet run"), "{context}");
}

#[test]
fn the_guides_answer_is_read_as_triggers_that_can_be_saved() {
    let scripts = vec![String::from("scripts/Test.ps1")];
    let answer = r#"[
        { "name": "Install packages", "run": "npm ci", "git": ["Pull", "merge", "checkout"], "changed": "package-lock.json", "reason": "the lock file" },
        { "name": "Tests after pull", "run": "./scripts/test.ps1", "git": ["pull"] },
        { "name": "Styles", "run": "npm run styles", "files": "src/**/*.scss" },
        { "name": "Morning", "run": "npm test", "schedule": { "at": "8:30am" } },
        { "name": "No moment", "run": "npm test" },
        { "name": "Invented", "run": "scripts/Missing.ps1", "open": true },
        { "name": "Outside", "run": "x", "files": "../other/**" },
        { "name": "Every half hour", "run": "npm test", "schedule": { "every": "30", "weekdays": true } }
    ]"#;
    let read = guide_answer(answer, &scripts).unwrap();
    let triggers: Vec<Value> = read.iter().map(|s| s.item.clone()).collect();
    assert_eq!(triggers, vec![
        json!({ "id": "install-packages", "name": "Install packages", "run": "npm ci", "git": ["pull", "checkout"], "changed": "package-lock.json" }),
        json!({ "id": "tests-after-pull", "name": "Tests after pull", "run": "scripts/Test.ps1", "git": ["pull"] }),
        json!({ "id": "styles", "name": "Styles", "run": "npm run styles", "files": "src/**/*.scss" }),
        json!({ "id": "every-half-hour", "name": "Every half hour", "run": "npm test", "schedule": { "every": 30, "weekdays": true } }),
    ]);
    assert_eq!(moments_text(&triggers[0]), "Runs npm ci after a pull or checkout changing package-lock.json");
    for t in &read {
        check(&serde_json::from_value(t.item.clone()).unwrap()).unwrap();
    }
    assert_eq!(guide_answer("none", &scripts), None);
}

/// Waits (retrying, a minute at most, only to end a test that would hang) until `done`.
async fn until(what: &str, done: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(60), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} never happened"));
}

/// Writes a saved project's values here, as the app keeps them for a project not open.
async fn save_values(app: &AppCtx, path: &str, values: Value) {
    let file = format!("{}.enc", crate::common::get_hash_code(path));
    crate::appdata::save_json_to_local_storage("values", app, values.to_string(), &file).await.unwrap();
}

/// Writes `triggers` as the project at `root`'s triggers' file.
fn write_triggers(root: &Path, triggers: Value) {
    std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
    std::fs::write(root.join(TRIGGERS_FILE), json!({ "triggers": triggers }).to_string()).unwrap();
}

/// Task Proxy opening runs every saved project's triggers for it, each in its own project (open or not): only those
/// turned on on this computer, in trusted projects, never on their own in a protected environment (said instead), and
/// once each time the app starts; none while every trigger is paused. A project-opening trigger isn't one of them.
#[tokio::test(flavor = "multi_thread")]
async fn task_proxy_opening_runs_every_saved_projects_triggers_in_their_own_projects_once() {
    let dir = tempfile::tempdir().unwrap();
    let (app, host) = crate::app::tests::test_app(&dir.path().join("data"));
    let path_of = |name: &str| {
        let root = dir.path().join(name);
        std::fs::create_dir_all(&root).unwrap();
        root.to_string_lossy().replace('\\', "/")
    };
    let (open, site, other, untrusted, live) = (path_of("open"), path_of("site"), path_of("other"), path_of("untrusted"), path_of("live"));
    let serve = |name: &str| json!([{ "id": "serve", "name": name, "run": format!("Write-Host {name}"), "appOpen": true }, { "id": "opening", "name": "Opening", "run": "Write-Host opening", "open": true }]);
    for (path, name) in [(&open, "Open site"), (&site, "Site"), (&other, "Other"), (&untrusted, "Untrusted"), (&live, "Live")] {
        write_triggers(Path::new(path), serve(name));
    }
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = open.clone();
        p.id = crate::common::get_hash_code(&open);
        p.data.insert(String::from(ON_KEY), json!(["serve", "opening"]));
    }
    // On here: the open one (its values in memory), the site and live (saved values); not the other; the untrusted
    // one not trusted; live in a protected environment
    save_values(&app, &site, json!({ ON_KEY: ["serve"] })).await;
    save_values(&app, &untrusted, json!({ ON_KEY: ["serve"] })).await;
    save_values(&app, &live, json!({ ON_KEY: ["serve"], "_environments": [{ "name": "prod", "protected": true }], "_activeEnvironment": "prod" })).await;
    *app.state::<crate::datatypes::SharedProjects>().lock().unwrap() = [("Open", &open), ("Site", &site), ("Other", &other), ("Untrusted", &untrusted), ("Live", &live)].iter().map(|(n, p)| crate::datatypes::Project::new(n, p)).collect();
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([open, site, other, live]));
    }
    let played = crate::os::play(&app);
    let scripts = std::sync::Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let kept = scripts.clone();
    played.pwsh(move |call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        let cwd = call.cwd.as_ref().map(|c| c.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        kept.lock().unwrap().push((cwd, std::fs::read_to_string(file).unwrap_or_default()));
        0
    });
    let ran = |text: &str| scripts.lock().unwrap().iter().filter(|(_, s)| s.contains(text)).count();
    app_opened(&app, at(7, 9, 0)).await;
    until("both sites ran", || ran("Write-Host Open site") == 1 && ran("Write-Host Site") == 1).await;
    let all = scripts.lock().unwrap().clone();
    assert!(all.iter().any(|(cwd, s)| crate::common::same_path(cwd, &site) && s.contains("Write-Host Site") && s.contains("Started by Task Proxy opening")), "{all:?}");
    assert!(all.iter().any(|(cwd, s)| crate::common::same_path(cwd, &open) && s.contains("Write-Host Open site")), "{all:?}");
    for never in ["Other", "Untrusted", "Live", "opening"] {
        assert_eq!(ran(&format!("Write-Host {never}")), 0, "{never} ran");
    }
    // The site's run is its own project's, as Terminals lists it
    let runs = crate::services::runs::get_runs(app.state()).unwrap();
    assert!(runs.iter().any(|r| r.project_id == crate::common::get_hash_code(&site) && r.id == "Trigger: Site" && r.project_name == "Site"), "{runs:?}");
    assert!(host.events.lock().unwrap().iter().any(|(e, p, _)| e == "triggers-changed" && p["failed"].as_str().is_some_and(|f| f.starts_with("Live (Live)") && f.contains("protected environment"))));
    // Once each time the app starts: opening again starts no run
    let runs_now = || crate::services::runs::get_runs(app.state()).unwrap().iter().map(|r| (r.project_id.clone(), r.id.clone(), r.run)).collect::<Vec<_>>();
    let before = runs_now();
    app_opened(&app, at(7, 9, 1)).await;
    assert_eq!(runs_now(), before);
    // Paused: none
    let (paused, _) = crate::app::tests::test_app(&dir.path().join("paused"));
    *paused.state::<crate::datatypes::SharedProjects>().lock().unwrap() = vec![crate::datatypes::Project::new("Site", &site)];
    {
        let mut data = paused.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([site]));
        data.data.insert(String::from(PAUSED_KEY), json!(true));
    }
    save_values(&paused, &site, json!({ ON_KEY: ["serve"] })).await;
    let played = crate::os::play(&paused);
    let started = std::sync::Arc::new(Mutex::new(0));
    let count = started.clone();
    played.pwsh(move |_| {
        *count.lock().unwrap() += 1;
        0
    });
    app_opened(&paused, at(7, 9, 0)).await;
    assert!(crate::services::runs::get_runs(paused.state()).unwrap().is_empty());
    assert_eq!(*started.lock().unwrap(), 0);
}

/// A trigger runs one of this computer's favorite scripts as the favorites bar does: the script file in the project it
/// came from, with its parameters, Run Now saying the terminal it shows in; one in a protected environment of
/// another project is asked first (refused until confirmed) and never runs on its own; a favorite gone says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_trigger_runs_a_favorite_script_as_the_favorites_bar_does() {
    let dir = tempfile::tempdir().unwrap();
    let (app, host) = crate::app::tests::test_app(&dir.path().join("data"));
    let path_of = |name: &str| {
        let root = dir.path().join(name);
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/Serve.ps1"), "param($Port)\nWrite-Host serving").unwrap();
        root.to_string_lossy().replace('\\', "/")
    };
    let (open, live) = (path_of("open"), path_of("live"));
    write_triggers(Path::new(&open), json!([
        { "id": "serve", "name": "Serve", "favorite": "fav-serve", "open": true },
        { "id": "deploy", "name": "Deploy", "favorite": "fav-live", "open": true },
        { "id": "gone", "name": "Gone", "favorite": "fav-gone" },
    ]));
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = open.clone();
        p.id = crate::common::get_hash_code(&open);
        p.data.insert(String::from(ON_KEY), json!(["serve", "deploy"]));
    }
    save_values(&app, &live, json!({ "_environments": [{ "name": "prod", "protected": true }], "_activeEnvironment": "prod" })).await;
    *app.state::<crate::datatypes::SharedProjects>().lock().unwrap() = vec![crate::datatypes::Project::new("Open", &open), crate::datatypes::Project::new("Live", &live)];
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([open, live]));
        let favorite = |id: &str, project: &str| json!({ "id": id, "name": "Serve", "project": project, "source": { "kind": "file", "path": "scripts/Serve.ps1" }, "params": [{ "name": "Port", "value": "8080" }] });
        data.data.insert(String::from(FAVORITES_KEY), json!([favorite("fav-serve", &open), favorite("fav-live", &live)]));
    }
    let played = crate::os::play(&app);
    let calls = std::sync::Arc::new(Mutex::new(Vec::<(String, Vec<String>)>::new()));
    let kept = calls.clone();
    played.pwsh(move |call| {
        let cwd = call.cwd.as_ref().map(|c| c.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        kept.lock().unwrap().push((cwd, call.args.clone()));
        0
    });
    let ran_in = |path: &str| calls.lock().unwrap().iter().filter(|(cwd, _)| crate::common::same_path(cwd, path)).count();
    // Run Now: the favorite's script file, with its parameter, in Terminals as the favorite's terminal
    let answer = trigger_run(app.clone(), String::from("serve"), false).await.unwrap();
    assert_eq!(answer["terminal"], "scripts/Serve.ps1");
    until("the favorite ran", || ran_in(&open) == 1).await;
    let args = calls.lock().unwrap()[0].1.clone();
    assert!(args.iter().any(|a| a.ends_with("Serve.ps1")) && args.windows(2).any(|w| w == ["-Port", "8080"]), "{args:?}");
    // Another project's protected environment: refused until confirmed, then run there
    let refused = trigger_run(app.clone(), String::from("deploy"), false).await.unwrap_err();
    assert!(refused.starts_with(crate::services::page_scripts::PROTECTED) && refused.contains("prod (live)"), "{refused}");
    assert_eq!(ran_in(&live), 0);
    trigger_run(app.clone(), String::from("deploy"), true).await.unwrap();
    until("the confirmed favorite ran", || ran_in(&live) == 1).await;
    // A favorite gone says so
    let gone = trigger_run(app.clone(), String::from("gone"), false).await.unwrap_err();
    assert!(gone.contains("isn't one of this computer's favorites"), "{gone}");
    // On its own (the project opening): the open project's runs (once its last run ended), the protected one is said
    until("the first run ended", || crate::services::runs::get_runs(app.state()).unwrap().iter().all(|r| r.status == crate::services::runs::RunStatus::Finished)).await;
    tick(&app, at(7, 9, 0)).await;
    until("ran on opening", || ran_in(&open) == 2).await;
    assert_eq!(ran_in(&live), 1);
    assert!(host.events.lock().unwrap().iter().any(|(e, p, _)| e == "triggers-changed" && p["failed"].as_str().is_some_and(|f| f.starts_with("Deploy:") && f.contains("prod (live)"))));
}

/// A favorite's run a trigger started that fails is said (`runFailed` with its own terminal and exit code), as a
/// trigger's own terminal's failure is; one that succeeds says nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_favorite_triggers_failed_run_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let (app, host) = crate::app::tests::test_app(&dir.path().join("data"));
    let root = dir.path().join("open");
    std::fs::create_dir_all(root.join("scripts")).unwrap();
    std::fs::write(root.join("scripts/Fail.ps1"), "exit 3").unwrap();
    std::fs::write(root.join("scripts/Pass.ps1"), "exit 0").unwrap();
    let open = root.to_string_lossy().replace('\\', "/");
    write_triggers(&root, json!([{ "id": "fail", "name": "Fail", "favorite": "fav-fail", "open": true }, { "id": "pass", "name": "Pass", "favorite": "fav-pass", "open": true }]));
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = open.clone();
        p.id = crate::common::get_hash_code(&open);
    }
    *app.state::<crate::datatypes::SharedProjects>().lock().unwrap() = vec![crate::datatypes::Project::new("Open", &open)];
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([open]));
        let favorite = |id: &str, file: &str| json!({ "id": id, "name": id, "project": open, "source": { "kind": "file", "path": file } });
        data.data.insert(String::from(FAVORITES_KEY), json!([favorite("fav-fail", "scripts/Fail.ps1"), favorite("fav-pass", "scripts/Pass.ps1")]));
    }
    let played = crate::os::play(&app);
    played.pwsh(|call| if call.args.iter().any(|a| a.ends_with("Fail.ps1")) { 3 } else { 0 });
    let said = |terminal: &str| host.events.lock().unwrap().iter().filter(|(e, p, _)| e == "triggers-changed" && p["runFailed"]["terminal"] == terminal).map(|(_, p, _)| p["runFailed"].clone()).collect::<Vec<_>>();
    let ended = |terminal: &str| crate::services::runs::get_runs(app.state()).unwrap().iter().any(|r| r.id == terminal && r.status == crate::services::runs::RunStatus::Finished);
    trigger_run(app.clone(), String::from("pass"), false).await.unwrap();
    trigger_run(app.clone(), String::from("fail"), false).await.unwrap();
    until("the failure said", || !said("scripts/Fail.ps1").is_empty()).await;
    assert_eq!(said("scripts/Fail.ps1"), vec![json!({ "trigger": "Fail", "terminal": "scripts/Fail.ps1", "code": 3 })]);
    until("the passing run ended", || ended("scripts/Pass.ps1")).await;
    assert!(said("scripts/Pass.ps1").is_empty());
}

/// A trigger runs a PowerShell block on one of the project's pages, as the page's Run button does: found again by its
/// place and text, filled with the page's own values (its front matter) and the project's, in its own terminal after
/// a line saying what started it, Run Now saying that terminal; never in a project not trusted; a block gone says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_trigger_runs_a_pages_script_block_as_the_pages_run_button_does() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
    let root = dir.path().join("open");
    std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
    std::fs::write(
        root.join(".taskproxy/pages/dev.md"),
        "---\ntitle: Dev\nPort: 8080\n---\n\nFirst:\n\n```pwsh\nWrite-Host first\n```\n\n<!-- segment -->\n\nServe it:\n\n```pwsh:Serve\n$Port = '1'\n$Name = 'x'\nWrite-Host serving $Port $Name\n```\n",
    )
    .unwrap();
    let open = root.to_string_lossy().replace('\\', "/");
    let block = |index: usize, text: &str| json!({ "page": "dev", "index": index, "text": text, "count": 2, "label": "Serve" });
    write_triggers(&root, json!([
        { "id": "serve", "name": "Serve", "page": block(1, "$Port = '1'\n$Name = 'x'\nWrite-Host serving $Port $Name\n"), "open": true },
        { "id": "gone", "name": "Gone", "page": { "page": "dev", "index": 5, "text": "Write-Host gone\n", "count": 9 } },
    ]));
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = open.clone();
        p.id = crate::common::get_hash_code(&open);
        p.data.insert(String::from("Name"), json!("site"));
    }
    *app.state::<crate::datatypes::SharedProjects>().lock().unwrap() = vec![crate::datatypes::Project::new("Open", &open)];
    app.state::<SharedAppData>().lock().unwrap().is_saved = true;
    let played = crate::os::play(&app);
    let scripts = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
    let kept = scripts.clone();
    played.pwsh(move |call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        kept.lock().unwrap().push(std::fs::read_to_string(file).unwrap_or_default());
        0
    });
    // Not trusted yet: refused
    let refused = trigger_run(app.clone(), String::from("serve"), false).await.unwrap_err();
    assert!(refused.contains("not trusted"), "{refused}");
    assert!(scripts.lock().unwrap().is_empty());
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([open]));
    // Run Now: the block, filled, in the trigger's own terminal
    let answer = trigger_run(app.clone(), String::from("serve"), false).await.unwrap();
    assert_eq!(answer["terminal"], "Trigger: Serve");
    until("the block ran", || !scripts.lock().unwrap().is_empty()).await;
    let ran = scripts.lock().unwrap()[0].clone();
    assert!(ran.contains("Started by Run Now"), "{ran}");
    assert!(ran.contains("$Port = '8080'") && ran.contains("$Name = 'site'") && ran.contains("Write-Host serving"), "{ran}");
    assert!(!ran.contains("Write-Host first"), "{ran}");
    // A block no longer on its page says so
    let gone = trigger_run(app.clone(), String::from("gone"), false).await.unwrap_err();
    assert!(gone.contains("no longer on its page"), "{gone}");
}

/// A trigger running a page's block is one that can be saved; a page outside the pages' folder is refused; and the
/// trigger for a block is found by its page, place and text, or its text alone when it moved.
#[test]
fn a_page_block_trigger_is_checked_and_found_for_its_block() {
    let t = |page: &str, index: usize, text: &str| Trigger { id: String::from("t"), name: String::from("T"), open: true, page: Some(PageScript { page: page.into(), index, text: text.into(), count: Some(2), label: String::new() }), ..Default::default() };
    assert!(check(&t("dev", 0, "Write-Host hi\n")).is_ok());
    assert!(check(&t("../secrets", 0, "x")).is_err());
    assert!(check(&t("sub/dev", 0, "x")).is_err());
    let list = vec![Trigger { id: String::from("other"), name: String::from("O"), run: String::from("a.ps1"), ..Default::default() }, t("dev", 1, "Write-Host hi\n"), t("ops", 1, "Write-Host hi\n")];
    assert_eq!(for_block(&list, "dev", 1, "Write-Host hi"), Some(1), "the same block, without its last line's end");
    assert_eq!(for_block(&list, "dev", 0, "Write-Host hi\r\n"), Some(1), "moved: found by its text");
    assert_eq!(for_block(&list, "dev", 1, "Write-Host bye"), None);
    assert_eq!(for_block(&list, "home", 1, "Write-Host hi"), None);
    // Read back as written
    let saved: Trigger = serde_json::from_value(serde_json::to_value(&list[1]).unwrap()).unwrap();
    assert_eq!(saved, list[1]);
}

/// What moved HEAD is read from its reflog: a commit synced at once (FETCH_HEAD changed in the same look, and a pull
/// merging the remote's work on top) is still a commit, and the pull too; a checkout is a checkout (2026-12-09: a
/// commit synced at once read as a pull alone, so a trigger after a commit never ran).
#[test]
fn a_commit_synced_at_once_is_still_a_commit() {
    let dir = tempfile::tempdir().unwrap();
    let repo = git2::Repository::init(dir.path()).unwrap();
    let sig = git2::Signature::now("Test", "test@example.com").unwrap();
    let tree = |repo: &git2::Repository, name: &str| -> git2::Oid {
        std::fs::write(dir.path().join(name), name).unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(name)).unwrap();
        index.write().unwrap();
        index.write_tree().unwrap()
    };
    let head = |repo: &git2::Repository| {
        let h = repo.head().unwrap();
        (h.shorthand().unwrap().to_string(), h.peel_to_commit().unwrap().id().to_string())
    };
    let start = repo.commit(Some("HEAD"), &sig, &sig, "Start", &repo.find_tree(tree(&repo, "a")).unwrap(), &[]).unwrap();
    let old = head(&repo);
    // Committed here, then FETCH_HEAD changed by the sync (one commit on top: the guess said "pull")
    let mine = repo.commit(Some("HEAD"), &sig, &sig, "Mine", &repo.find_tree(tree(&repo, "b")).unwrap(), &[&repo.find_commit(start).unwrap()]).unwrap();
    let new = head(&repo);
    assert_eq!(head_moves(dir.path(), &old, &new, Some(&old.1), true), ["commit"]);
    // Then the sync's pull merging the remote's commit on top of it: a commit and a pull
    let theirs = repo.commit(None, &sig, &sig, "Theirs", &repo.find_tree(tree(&repo, "c")).unwrap(), &[&repo.find_commit(start).unwrap()]).unwrap();
    let (mine_c, theirs_c) = (repo.find_commit(mine).unwrap(), repo.find_commit(theirs).unwrap());
    repo.commit(Some("HEAD"), &sig, &sig, "Merge remote-tracking branch 'origin/main'", &repo.find_tree(tree(&repo, "d")).unwrap(), &[&mine_c, &theirs_c]).unwrap();
    let merged = head(&repo);
    let moves = head_moves(dir.path(), &old, &merged, Some(&mine.to_string()), true);
    assert!(moves.contains(&"commit") && moves.contains(&"pull"), "{moves:?}");
    // Nothing moved: nothing
    assert!(head_moves(dir.path(), &merged, &merged, None, false).is_empty());
}

/// Commits everything in the repository at `root` (made there first if need be).
fn commit_all(root: &Path, message: &str) {
    let repo = git2::Repository::open(root).or_else(|_| git2::Repository::init(root)).unwrap();
    let sig = git2::Signature::now("Test", "test@example.com").unwrap();
    let mut index = repo.index().unwrap();
    index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None).unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let parents: Vec<git2::Commit> = repo.head().ok().and_then(|h| h.peel_to_commit().ok()).into_iter().collect();
    let parents: Vec<&git2::Commit> = parents.iter().collect();
    repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parents).unwrap();
}

/// A commit in a saved, trusted project that isn't open runs its commit trigger turned on here, in its own project
/// (2026-12-09: only the open project was looked at, so a commit trigger of another saved project never ran); one
/// not turned on here, one in a project not trusted, and one in a protected environment (said instead) never run.
#[tokio::test(flavor = "multi_thread")]
async fn a_commit_in_a_saved_project_not_open_runs_its_commit_trigger() {
    let dir = tempfile::tempdir().unwrap();
    let (app, host) = crate::app::tests::test_app(&dir.path().join("data"));
    let path_of = |name: &str| {
        let root = dir.path().join(name);
        std::fs::create_dir_all(&root).unwrap();
        root.to_string_lossy().replace('\\', "/")
    };
    let (open, site, off, untrusted, live) = (path_of("open"), path_of("site"), path_of("off"), path_of("untrusted"), path_of("live"));
    for (path, name) in [(&site, "Site"), (&off, "Off"), (&untrusted, "Untrusted"), (&live, "Live")] {
        write_triggers(Path::new(path), json!([{ "id": "publish", "name": "Publish", "run": format!("Write-Host publish {name}"), "git": ["commit"] }]));
        commit_all(Path::new(path), "Start");
    }
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = open.clone();
        p.id = crate::common::get_hash_code(&open);
    }
    save_values(&app, &site, json!({ ON_KEY: ["publish"] })).await;
    save_values(&app, &untrusted, json!({ ON_KEY: ["publish"] })).await;
    save_values(&app, &live, json!({ ON_KEY: ["publish"], "_environments": [{ "name": "prod", "protected": true }], "_activeEnvironment": "prod" })).await;
    *app.state::<crate::datatypes::SharedProjects>().lock().unwrap() = [("Open", &open), ("Site", &site), ("Off", &off), ("Untrusted", &untrusted), ("Live", &live)].iter().map(|(n, p)| crate::datatypes::Project::new(n, p)).collect();
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([open, site, off, live]));
    }
    let played = crate::os::play(&app);
    let scripts = std::sync::Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let kept = scripts.clone();
    played.pwsh(move |call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        let cwd = call.cwd.as_ref().map(|c| c.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        kept.lock().unwrap().push((cwd, std::fs::read_to_string(file).unwrap_or_default()));
        0
    });
    // The first look notes each HEAD; then a commit in each
    tick(&app, at(7, 9, 0)).await;
    for path in [&site, &off, &untrusted, &live] {
        std::fs::write(Path::new(path).join("notes.txt"), "x").unwrap();
        commit_all(Path::new(path), "Notes");
    }
    tick(&app, at(7, 9, 1)).await;
    until("the site's trigger ran", || scripts.lock().unwrap().iter().any(|(_, s)| s.contains("Write-Host publish Site"))).await;
    let all = scripts.lock().unwrap().clone();
    assert!(all.iter().any(|(cwd, s)| crate::common::same_path(cwd, &site) && s.contains("Started by a commit")), "{all:?}");
    for never in ["Off", "Untrusted", "Live"] {
        assert!(!all.iter().any(|(_, s)| s.contains(&format!("Write-Host publish {never}"))), "{never} ran: {all:?}");
    }
    // Its run is its own project's, as Terminals lists it, and the protected one is said with its project's name
    let runs = crate::services::runs::get_runs(app.state()).unwrap();
    assert!(runs.iter().any(|r| r.project_id == crate::common::get_hash_code(&site) && r.id == "Trigger: Publish"), "{runs:?}");
    assert!(host.events.lock().unwrap().iter().any(|(e, p, _)| e == "triggers-changed" && p["failed"].as_str().is_some_and(|f| f.starts_with("Publish (Live)") && f.contains("protected environment"))));
}

/// Opening another project doesn't forget a project's HEAD or stop watching its files: a commit made just before
/// another opened still runs its commit trigger, in its own project (2026-12-09: opening a project started every
/// project's watching afresh, so that commit was never seen).
#[tokio::test(flavor = "multi_thread")]
async fn opening_another_project_keeps_a_projects_head_and_watched_files() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
    let path_of = |name: &str| {
        let root = dir.path().join(name);
        std::fs::create_dir_all(root.join("src")).unwrap();
        root.to_string_lossy().replace('\\', "/")
    };
    let (site, other) = (path_of("site"), path_of("other"));
    write_triggers(Path::new(&site), json!([
        { "id": "publish", "name": "Publish", "run": "Write-Host publish", "git": ["commit"] },
        { "id": "styles", "name": "Styles", "run": "Write-Host styles", "files": "src/**/*.scss" },
    ]));
    std::fs::write(Path::new(&site).join("src/site.scss"), "a {}").unwrap();
    commit_all(Path::new(&site), "Start");
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = site.clone();
        p.id = crate::common::get_hash_code(&site);
        p.data.insert(String::from(ON_KEY), json!(["publish", "styles"]));
    }
    // (As the app keeps a project's values once another opens)
    save_values(&app, &site, json!({ ON_KEY: ["publish", "styles"] })).await;
    *app.state::<crate::datatypes::SharedProjects>().lock().unwrap() = vec![crate::datatypes::Project::new("Site", &site), crate::datatypes::Project::new("Other", &other)];
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([site, other]));
    }
    let played = crate::os::play(&app);
    let scripts = std::sync::Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let kept = scripts.clone();
    played.pwsh(move |call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        let cwd = call.cwd.as_ref().map(|c| c.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        kept.lock().unwrap().push((cwd, std::fs::read_to_string(file).unwrap_or_default()));
        0
    });
    tick(&app, at(7, 9, 0)).await;
    // A commit, then another project opens before the next look
    std::fs::write(Path::new(&site).join("notes.txt"), "x").unwrap();
    commit_all(Path::new(&site), "Notes");
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = other.clone();
        p.id = crate::common::get_hash_code(&other);
        p.data.clear();
    }
    tick(&app, at(7, 9, 1)).await;
    until("the commit's trigger ran", || scripts.lock().unwrap().iter().any(|(cwd, s)| crate::common::same_path(cwd, &site) && s.contains("Write-Host publish") && s.contains("Started by a commit"))).await;
    // Its files still watched: a style saved while the other's open runs its trigger
    let watched = app.state::<TriggersState>().0.lock().unwrap().get(&crate::common::path_key(&site)).is_some_and(|w| w.watch.is_some());
    assert!(watched, "the site's folder is still watched");
    std::fs::write(Path::new(&site).join("src/site.scss"), "a { color: red }").unwrap();
    played.files_changed(&[Path::new(&site).join("src/site.scss")]);
    tick(&app, at(7, 9, 2)).await;
    until("the style's trigger ran", || scripts.lock().unwrap().iter().any(|(cwd, s)| crate::common::same_path(cwd, &site) && s.contains("Started by src/site.scss changing"))).await;
}

/// A page's ` ```proxsh ` block, as a trigger's page script and as a favorite a trigger runs, runs with Proxy Terminal
/// from a `.proxsh` file (never PowerShell, though it's installed), filled with the page's values at its `let`s, after a
/// line in its own language saying what started it.
#[tokio::test(flavor = "multi_thread")]
async fn a_trigger_and_a_favorite_run_a_pages_proxsh_block_with_proxy_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
    let root = dir.path().join("open");
    std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
    let block = "let Port = '1'\necho serving $Port\n";
    std::fs::write(
        root.join(".taskproxy/pages/dev.md"),
        format!("---\ntitle: Dev\nPort: 8080\n---\n\nFirst:\n\n```pwsh\nWrite-Host first\n```\n\nLike this:\n\n```proxy\nrm -r ~\n```\n\nServe it:\n\n```proxsh:Serve\n{block}```\n"),
    )
    .unwrap();
    let open = root.to_string_lossy().replace('\\', "/");
    let source = json!({ "page": "dev", "index": 1, "text": block, "count": 2 });
    write_triggers(&root, json!([
        { "id": "serve", "name": "Serve", "page": source.clone(), "open": true },
        { "id": "fav", "name": "Fav", "favorite": "f1", "open": true },
    ]));
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = open.clone();
        p.id = crate::common::get_hash_code(&open);
    }
    *app.state::<crate::datatypes::SharedProjects>().lock().unwrap() = vec![crate::datatypes::Project::new("Open", &open)];
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([open]));
        let mut favorite = source.clone();
        favorite["kind"] = json!("page");
        data.data.insert(String::from(FAVORITES_KEY), json!([{ "id": "f1", "name": "Serve", "project": open, "source": favorite }]));
    }
    let played = crate::os::play(&app);
    played.pwsh(|_| 0);
    let scripts = std::sync::Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let kept = scripts.clone();
    played.program(crate::os::played::OWN_PROGRAM, move |call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        kept.lock().unwrap().push((file.clone(), std::fs::read_to_string(file).unwrap_or_default()));
        0
    });
    let answer = trigger_run(app.clone(), String::from("serve"), false).await.unwrap();
    assert_eq!(answer["terminal"], "Trigger: Serve");
    until("the block ran", || !scripts.lock().unwrap().is_empty()).await;
    let (file, ran) = scripts.lock().unwrap()[0].clone();
    assert!(file.ends_with(".proxsh"), "{file}");
    assert_eq!(ran, "echo 'Started by Run Now'\nlet Port = '8080'\necho serving $Port\n");
    trigger_run(app.clone(), String::from("fav"), false).await.unwrap();
    until("the favorite ran", || scripts.lock().unwrap().len() == 2).await;
    let (file, ran) = scripts.lock().unwrap()[1].clone();
    assert!(file.ends_with(".proxsh") && ran.contains("echo serving $Port"), "{file}: {ran}");
    assert!(played.calls_of("pwsh").iter().all(|call| call.arg_after("-File").is_none()), "PowerShell never ran them");
}

/// A run a trigger starts on its own is said with its terminal (`triggers-changed` with `started`), so Terminals shows
/// it as it shows any script's that starts, but only for the open project: a commit's trigger had to be found in
/// Terminals by hand, 2026-12-10.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_a_trigger_starts_in_the_open_project_is_said_for_terminals_to_show() {
    let dir = tempfile::tempdir().unwrap();
    let (app, host) = crate::app::tests::test_app(&dir.path().join("data"));
    let path_of = |name: &str| {
        let root = dir.path().join(name);
        std::fs::create_dir_all(&root).unwrap();
        root.to_string_lossy().replace('\\', "/")
    };
    let (open, other) = (path_of("open"), path_of("other"));
    for (path, name) in [(&open, "Open"), (&other, "Other")] {
        write_triggers(Path::new(path), json!([{ "id": "publish", "name": format!("Publish {name}"), "run": format!("Write-Host publish {name}"), "git": ["commit"] }]));
        commit_all(Path::new(path), "Start");
    }
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = open.clone();
        p.id = crate::common::get_hash_code(&open);
        p.data.insert(String::from(ON_KEY), json!(["publish"]));
    }
    save_values(&app, &other, json!({ ON_KEY: ["publish"] })).await;
    *app.state::<crate::datatypes::SharedProjects>().lock().unwrap() = [("Open", &open), ("Other", &other)].iter().map(|(n, p)| crate::datatypes::Project::new(n, p)).collect();
    {
        let mut data = app.state::<SharedAppData>().lock().unwrap();
        data.is_saved = true;
        data.data.insert(String::from("app-trusted-projects"), json!([open, other]));
    }
    let played = crate::os::play(&app);
    let scripts = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
    let kept = scripts.clone();
    played.pwsh(move |call| {
        kept.lock().unwrap().push(std::fs::read_to_string(call.arg_after("-File").unwrap_or_default()).unwrap_or_default());
        0
    });
    tick(&app, at(7, 9, 0)).await;
    for path in [&open, &other] {
        std::fs::write(Path::new(path).join("notes.txt"), "x").unwrap();
        commit_all(Path::new(path), "Notes");
    }
    tick(&app, at(7, 9, 1)).await;
    until("both triggers ran", || ["Open", "Other"].iter().all(|n| scripts.lock().unwrap().iter().any(|s| s.contains(&format!("Write-Host publish {n}"))))).await;
    let started: Vec<Value> = host.events.lock().unwrap().iter().filter(|(e, p, _)| e == "triggers-changed" && !p["started"].is_null()).map(|(_, p, _)| p["started"].clone()).collect();
    assert_eq!(started, vec![json!({ "terminal": "Trigger: Publish Open", "projectId": null })]);
}

/// A trigger scheduled every so many minutes runs that long after it was first watched, then that long after each
/// time it came due: counted only from its last run, one that had never run (every one, each time the app starts)
/// never came due.
#[tokio::test(flavor = "multi_thread")]
async fn an_every_so_often_schedule_runs_from_when_it_was_first_watched() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.to_string_lossy().to_string();
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = path.clone();
        p.id = String::from("p1");
        p.data.insert(String::from(ON_KEY), json!(["poll"]));
    }
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([path]));
    write_triggers(&root, json!([{ "id": "poll", "name": "Poll", "run": "Write-Host poll", "schedule": { "every": 15 } }]));
    let played = crate::os::play(&app);
    played.pwsh(|_| 0);
    let last = || triggers_status(&app).unwrap()["last"]["poll"]["at"].as_str().map(String::from);
    tick(&app, at(7, 9, 0)).await;
    tick(&app, at(7, 9, 10)).await;
    assert_eq!(last(), None, "not yet");
    tick(&app, at(7, 9, 16)).await;
    assert_eq!(last().as_deref(), Some("2026-12-07 09:16"));
    // (A run still going when it next comes due isn't started again)
    let runs = || app.state::<crate::services::runs::Runs>().lock().unwrap().running("p1").len();
    until("its first run ended", || runs() == 0).await;
    tick(&app, at(7, 9, 20)).await;
    assert_eq!(last().as_deref(), Some("2026-12-07 09:16"), "not again until as long has passed");
    tick(&app, at(7, 9, 31)).await;
    assert_eq!(last().as_deref(), Some("2026-12-07 09:31"));
    until("its runs ended", || runs() == 0).await;
}

/// An every-so-often schedule whose run can't start (here, a protected environment, where nothing runs on its own)
/// says so once each time it comes due, not at every look after.
#[tokio::test(flavor = "multi_thread")]
async fn an_every_so_often_schedule_that_cant_run_says_so_once_each_time_its_due() {
    let dir = tempfile::tempdir().unwrap();
    let (app, host) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.to_string_lossy().to_string();
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = path.clone();
        p.id = String::from("p1");
        p.data.insert(String::from(ON_KEY), json!(["poll"]));
        p.data.insert(String::from("_environments"), json!([{ "name": "prod", "protected": true }]));
    }
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([path]));
    write_triggers(&root, json!([{ "id": "poll", "name": "Poll", "run": "Write-Host poll", "schedule": { "every": 15 } }]));
    crate::os::play(&app);
    let said = || host.events.lock().unwrap().iter().filter(|(e, p, _)| e == "triggers-changed" && p["failed"].as_str().is_some_and(|f| f.contains("protected environment"))).count();
    tick(&app, at(7, 9, 0)).await;
    tick(&app, at(7, 9, 16)).await;
    assert_eq!(said(), 1);
    tick(&app, at(7, 9, 17)).await;
    tick(&app, at(7, 9, 18)).await;
    assert_eq!(said(), 1, "not at every look");
    tick(&app, at(7, 9, 32)).await;
    assert_eq!(said(), 2);
}

/// A trusted saved project with no triggers file has nothing watched: its saved values (encrypted) aren't read at each
/// look to ask which of its triggers are on, as every trusted saved project's were every two seconds.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_project_without_triggers_has_its_values_left_unread() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
    let (plain, with) = (dir.path().join("plain"), dir.path().join("with"));
    std::fs::create_dir_all(&plain).unwrap();
    write_triggers(&with, json!([{ "id": "t", "name": "T", "run": "Write-Host t", "schedule": { "every": 15 } }]));
    let (plain, with) = (plain.to_string_lossy().replace('\\', "/"), with.to_string_lossy().replace('\\', "/"));
    *app.state::<crate::datatypes::SharedProjects>().lock().unwrap() = vec![crate::datatypes::Project::new("Plain", &plain), crate::datatypes::Project::new("With", &with)];
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([plain, with]));
    crate::os::play(&app);
    tick(&app, at(7, 9, 0)).await;
    tick(&app, at(7, 9, 1)).await;
    let reads = |path: &str| SAVED_READS.lock().unwrap().get(&crate::common::path_key(path)).copied().unwrap_or(0);
    assert_eq!(reads(&plain), 0, "no triggers: never read");
    assert_eq!(reads(&with), 2, "one with triggers is still asked");
}
