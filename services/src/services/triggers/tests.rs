//! Triggers: their patterns, schedules and git events, and a project's triggers running on their own.

use super::*;
use crate::datatypes::{CurrentProject, SharedAppData};
use chrono::NaiveDate;

fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
    // (December 2026: the 7th is a Monday, the 12th a Saturday)
    NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(hour, minute, 0).unwrap()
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
    let bad = |trigger: Trigger| triggers_save(&app, Triggers { triggers: vec![trigger] }).unwrap_err();
    assert!(bad(t(json!({ "id": "a", "name": "A", "run": "x" }))).contains("needs a moment"));
    assert!(bad(t(json!({ "id": "a", "name": "A", "open": true }))).contains("a script or command, or an agent"));
    triggers_save(&app, Triggers { triggers: vec![t(json!({ "id": "b", "name": "B", "agent": "summary", "open": true }))] }).unwrap();
    assert!(bad(t(json!({ "id": "a", "name": "A", "run": "x", "git": ["push"] }))).contains("isn't pull, checkout or commit"));
    assert!(bad(t(json!({ "id": "a", "name": "A", "run": "x", "schedule": { "at": "8.30" } }))).contains("isn't HH:MM"));
    triggers_save(&app, Triggers { triggers: vec![t(json!({ "id": "a", "name": "A", "run": "x", "open": true }))] }).unwrap();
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
    triggers_save(&app, Triggers { triggers }).unwrap();
    let played = crate::os::play(&app);
    let scripts = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
    let kept = scripts.clone();
    played.pwsh(move |call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        kept.lock().unwrap().push(std::fs::read_to_string(file).unwrap_or_default());
        0
    });
    let ran = |text: &str| scripts.lock().unwrap().iter().filter(|s| s.contains(text)).count();
    async fn until(what: &str, done: impl Fn() -> bool) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{what} never happened"));
    }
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
        triggers_save(&app, Triggers { triggers: vec![styles] }).unwrap();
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
        async fn until(what: &str, done: impl Fn() -> bool) {
            tokio::time::timeout(Duration::from_secs(10), async {
                while !done() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("{what} never happened"));
        }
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
    triggers_save(&app, Triggers { triggers: vec![errors] }).unwrap();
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
    async fn until(what: &str, done: impl Fn() -> bool) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{what} never happened"));
    }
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
    triggers_save(&app, Triggers { triggers: vec![broken] }).unwrap();
    let bad: Trigger = serde_json::from_value(json!({ "id": "x", "name": "X", "run": "x", "pipeline": "sometimes" })).unwrap();
    assert!(triggers_save(&app, Triggers { triggers: vec![bad] }).is_err());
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
    async fn until(what: &str, done: impl Fn() -> bool) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{what} never happened"));
    }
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
    triggers_save(&app, Triggers { triggers: vec![t] }).unwrap();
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
    triggers_save(&app, Triggers { triggers: vec![triage] }).unwrap();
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
    async fn until(what: &str, done: impl Fn() -> bool) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{what} never happened"));
    }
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
