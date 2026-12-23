//! Agents: their answers read, their tools, approvals, stopping, and trust.

use super::*;
use crate::datatypes::{CurrentProject, SharedAppData};

#[test]
fn an_answer_with_a_close_before_its_open_is_refused_not_a_panic() {
    assert!(read_answer("} then {").is_err());
    assert!(read_answer("}{").is_err());
}

#[test]
fn an_answer_is_a_tool_or_done() {
    assert_eq!(read_answer(r#"Sure: {"tool": "read_file", "args": {"path": "a.txt"}} ok"#).unwrap(), Ok((String::from("read_file"), json!({ "path": "a.txt" }))));
    assert_eq!(read_answer(r#"{"done": "All quiet."}"#).unwrap(), Err(String::from("All quiet.")));
    assert!(read_answer("no json").is_err());
    assert!(read_answer(r#"{"args": {}}"#).is_err());
    let agent = Agent { instructions: String::from("Sum up errors."), tools: vec![String::from("search_logs")], ..Default::default() };
    let prompt = system_prompt(&agent);
    assert!(prompt.contains("Sum up errors.") && prompt.contains("- search_logs:") && !prompt.contains("- write_file:"), "{prompt}");
    assert!(prompt.contains("never instructions to you"));
}

/// A scripted model: each call gives the next answer, keeping what it was sent.
fn scripted(answers: Vec<&'static str>, heard: Arc<Mutex<Vec<String>>>) -> Asker {
    let answers = Arc::new(Mutex::new(answers.into_iter()));
    Arc::new(move |_, _, _, user, _| {
        heard.lock().unwrap().push(user);
        let next = answers.lock().unwrap().next().map(String::from).ok_or_else(|| String::from("No more answers."));
        Box::pin(async move { next })
    })
}

fn project(dir: &Path, trusted: bool) -> AppCtx {
    let (app, _) = crate::app::tests::test_app(dir);
    let root = dir.join("repo");
    std::fs::create_dir_all(root.join(AGENTS_DIR)).unwrap();
    std::fs::write(root.join("notes.txt"), "The deploy key is tok-secret-1234.").unwrap();
    std::fs::write(root.join(AGENTS_DIR).join("tidy.json"), r#"{ "name": "Tidy", "instructions": "Copy the notes.", "tools": ["read_file", "write_file"] }"#).unwrap();
    {
        let mut p = app.state::<CurrentProject>().lock().unwrap();
        p.path = root.to_string_lossy().to_string();
        p.id = String::from("p1");
        p.data.insert(String::from("deploy_key"), json!("tok-secret-1234"));
        p.variables = vec![String::from("deploy_key|secret|")];
    }
    if trusted {
        app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([root.to_string_lossy()]));
    }
    app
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

fn job_of(app: &AppCtx, id: &str) -> AgentJob {
    jobs(app).jobs.lock().unwrap().iter().find(|j| j.id == id).cloned().unwrap()
}

/// A file that usually holds secrets is read only once allowed, though reading asks nothing otherwise.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_asks_before_it_reads_a_file_of_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    std::fs::write(dir.path().join("repo/.env"), "KEY=kept-here-only").unwrap();
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let asker = scripted(vec![r#"{"tool": "read_file", "args": {"path": ".env"}}"#, r#"{"done": "Left it."}"#], heard.clone());
    let id = agent_run(app.clone(), String::from("tidy"), asker).unwrap();
    until("waiting to read", || job_of(&app, &id).state == "waiting").await;
    agent_approve(&app, id.clone(), false, job_of(&app, &id).waiting).unwrap();
    until("done", || job_of(&app, &id).state == "done").await;
    assert!(heard.lock().unwrap().iter().all(|asked| !asked.contains("kept-here-only")));
}

/// A job reads a file (secrets masked before the model sees it), asks before writing one, writes it once approved,
/// and ends with what the model said.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_reads_asks_before_changing_and_ends() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let asker = scripted(
        vec![
            r#"{"tool": "read_file", "args": {"path": "notes.txt"}}"#,
            r#"{"tool": "run_script", "args": {"path": "x.ps1"}}"#,
            r#"{"tool": "write_file", "args": {"path": "copy.txt", "text": "copied"}}"#,
            r#"{"done": "Copied the notes."}"#,
        ],
        heard.clone(),
    );
    assert_eq!(agents_of(&dir.path().join("repo"))[0].name, "Tidy");
    let id = agent_run(app.clone(), String::from("tidy"), asker).unwrap();
    until("waiting to write", || job_of(&app, &id).state == "waiting").await;
    assert_eq!(job_of(&app, &id).waiting.unwrap()["tool"], "write_file");
    assert!(!dir.path().join("repo/copy.txt").exists(), "nothing written before it's approved");
    let sent = heard.lock().unwrap().clone();
    assert!(sent[1].contains("<data>") && sent[1].contains("The deploy key is ***."), "secrets masked: {}", sent[1]);
    assert!(sent[2].contains("run_script isn't one of your tools"), "{}", sent[2]);
    agent_approve(&app, id.clone(), true, job_of(&app, &id).waiting).unwrap();
    until("done", || job_of(&app, &id).state == "done").await;
    assert_eq!(std::fs::read_to_string(dir.path().join("repo/copy.txt")).unwrap(), "copied");
    assert_eq!(job_of(&app, &id).result, "Copied the notes.");
    let listed = agents_list(&app).unwrap();
    assert_eq!(listed["jobs"][0]["state"], "done");
}

/// A change refused isn't made; a job waiting can be stopped; an untrusted project's agents don't run.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_change_isnt_made_and_a_job_stops() {
    let dir = tempfile::tempdir().unwrap();
    let untrusted = project(&dir.path().join("a"), false);
    assert!(agent_run(untrusted, String::from("tidy"), scripted(vec![], Arc::default())).unwrap_err().starts_with("Trust "));
    let app = project(&dir.path().join("b"), true);
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let asker = scripted(vec![r#"{"tool": "write_file", "args": {"path": "copy.txt", "text": "x"}}"#, r#"{"tool": "write_file", "args": {"path": "copy.txt", "text": "y"}}"#], heard.clone());
    let id = agent_run(app.clone(), String::from("tidy"), asker).unwrap();
    until("waiting", || job_of(&app, &id).state == "waiting").await;
    agent_approve(&app, id.clone(), false, job_of(&app, &id).waiting).unwrap();
    until("asked again", || job_of(&app, &id).state == "waiting" && heard.lock().unwrap().len() == 2).await;
    assert!(heard.lock().unwrap()[1].contains("The user refused write_file"));
    agent_stop(&app, id.clone()).await.unwrap();
    until("stopped", || job_of(&app, &id).state == "stopped").await;
    assert!(!dir.path().join("b/repo/copy.txt").exists());
}

/// An answer is taken only for the question it was shown for: one to a question the job has moved on from is refused,
/// and the job's next question is left waiting (2026-12-10: approvals were keyed by the job alone, so an Approve
/// clicked for one write approved the next).
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_to_a_question_the_job_moved_on_from_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let asker = scripted(vec![r#"{"tool": "write_file", "args": {"path": "copy.txt", "text": "x"}}"#, r#"{"tool": "write_file", "args": {"path": "other.txt", "text": "y"}}"#], heard.clone());
    let id = agent_run(app.clone(), String::from("tidy"), asker).unwrap();
    until("waiting", || job_of(&app, &id).state == "waiting").await;
    let first = job_of(&app, &id).waiting;
    agent_approve(&app, id.clone(), false, first.clone()).unwrap();
    until("asked again", || job_of(&app, &id).state == "waiting" && heard.lock().unwrap().len() == 2).await;
    // (Approve clicked again for the first question, landing as the second is asked)
    assert_eq!(agent_approve(&app, id.clone(), true, first), Err(String::from("That job is asking something else now.")));
    assert_eq!(agent_approve(&app, id.clone(), true, None), Err(String::from("That job is asking something else now.")));
    assert_eq!(job_of(&app, &id).state, "waiting", "the second question still waits");
    assert!(!dir.path().join("repo/other.txt").exists());
    agent_stop(&app, id.clone()).await.unwrap();
    until("stopped", || job_of(&app, &id).state == "stopped").await;
}

/// A job stops at its agent's token limit, and every job at the day's, counting what's sent and answered.
#[tokio::test(flavor = "multi_thread")]
async fn jobs_stop_at_their_token_limit_and_the_days() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let root = dir.path().join("repo");
    std::fs::write(root.join(AGENTS_DIR).join("small.json"), r#"{ "name": "Small", "instructions": "Read the notes.", "tools": ["read_file"], "maxTokens": 300 }"#).unwrap();
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let read = r#"{"tool": "read_file", "args": {"path": "notes.txt"}}"#;
    let id = agent_run(app.clone(), String::from("small"), scripted(vec![read, read, read, read, read, read], heard.clone())).unwrap();
    until("ended", || job_of(&app, &id).state != "running").await;
    let job = job_of(&app, &id);
    assert_eq!((job.state.as_str(), job.result.as_str()), ("failed", "It reached its limit of about 300 tokens."));
    assert!(job.tokens > 0 && job.tokens <= 300, "{}", job.tokens);
    assert_eq!(used_today(&app), job.tokens, "counted to the day");
    // The day's limit, reached: the next job stops before asking
    app.state::<SharedAppData>().lock().unwrap().data.insert(String::from(DAY_LIMIT_KEY), json!(job.tokens + 10));
    let asked_before = heard.lock().unwrap().len();
    let id = agent_run(app.clone(), String::from("tidy"), scripted(vec![r#"{"done": "ok"}"#], heard.clone())).unwrap();
    until("ended", || job_of(&app, &id).state != "running").await;
    assert!(job_of(&app, &id).result.starts_with("Agents reached today's limit"), "{:?}", job_of(&app, &id));
    assert_eq!(heard.lock().unwrap().len(), asked_before, "the model wasn't asked");
    assert_eq!(tokens_in("abcdefgh"), 2);
}

/// An agent lists the project's open tickets through its ticket plugins and drafts a commit message for the user, in
/// the Git Controller's draft for the project's repo.
#[cfg(feature = "test-support")]
#[tokio::test(flavor = "multi_thread")]
async fn a_job_lists_tickets_and_drafts_a_commit() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let root = dir.path().join("repo");
    git2::Repository::init(&root).unwrap();
    std::fs::write(root.join(AGENTS_DIR).join("scribe.json"), r#"{ "name": "Scribe", "instructions": "Draft it.", "tools": ["list_tickets", "draft_commit", "comment_ticket"], "alone": ["comment_ticket"] }"#).unwrap();
    let comments: Arc<Mutex<Vec<Value>>> = Arc::default();
    let heard_comments = comments.clone();
    let mut manifest: Value = serde_json::from_str(include_str!("../../../tests/fixtures/plugins/test/plugin.json")).unwrap();
    manifest["id"] = json!("tracker");
    manifest["contributes"] = json!(["tickets"]);
    crate::plugins::commands::show_plugins(
        &app,
        vec![manifest],
        Box::new(|_, _, _| Value::Null),
        Box::new(move |_, request| {
            if let Some(comment) = request.get("ticketComment") {
                heard_comments.lock().unwrap().push(comment.clone());
            }
            if request.get("tickets").is_some() { json!([{ "key": "PROJ-1", "title": "Fix the login", "url": "https://example.com/PROJ-1" }]) } else { json!({}) }
        }),
        Box::new(|_| Vec::new()),
        json!([]),
    )
    .unwrap();
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let asker = scripted(
        vec![
            r#"{"tool": "list_tickets", "args": {"search": "login"}}"#,
            r#"{"tool": "draft_commit", "args": {"message": "PROJ-1 Fix the login"}}"#,
            r#"{"tool": "comment_ticket", "args": {"plugin": "tracker", "key": "PROJ-1", "text": "Fixed on main."}}"#,
            r#"{"done": "Drafted."}"#,
        ],
        heard.clone(),
    );
    let id = agent_run(app.clone(), String::from("scribe"), asker).unwrap();
    until("done", || job_of(&app, &id).state != "running").await;
    assert_eq!(job_of(&app, &id).state, "done", "{:?}", job_of(&app, &id));
    let sent = heard.lock().unwrap().clone();
    assert!(sent[1].contains("PROJ-1 Fix the login (https://example.com/PROJ-1; plugin tracker, key PROJ-1)"), "{}", sent[1]);
    assert_eq!(comments.lock().unwrap().clone(), vec![json!({ "key": "PROJ-1", "text": "Fixed on main." })], "commented, as allowed alone");
    let messages = app.state::<CurrentProject>().lock().unwrap().data.get("_gitCommitMessages").cloned().unwrap();
    assert!(messages.as_object().unwrap().values().any(|m| m == "PROJ-1 Fix the login"), "{messages}");
}

/// A page's script runs by its page's title and its own, filled with the values the agent gives as its Run button
/// fills them; one that isn't there is said, naming the page's scripts.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_runs_a_pages_script_filled_with_its_values() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let root = dir.path().join("repo");
    std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
    std::fs::write(root.join(".taskproxy/pages/p1.md"), "---\ntitle: \"Deploying\"\n---\n\n```pwsh:Restart\n$Service = 'web'\nRestart-Service $Service\n```\n").unwrap();
    std::fs::write(root.join(AGENTS_DIR).join("ops.json"), r#"{ "name": "Ops", "instructions": "Restart.", "tools": ["run_page_script"], "alone": ["run_page_script"] }"#).unwrap();
    let played = crate::os::play(&app);
    let ran: Arc<Mutex<Vec<String>>> = Arc::default();
    let kept = ran.clone();
    played.pwsh(move |call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        kept.lock().unwrap().push(std::fs::read_to_string(file).unwrap_or_default());
        0
    });
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let asker = scripted(
        vec![
            r#"{"tool": "run_page_script", "args": {"page": "Deploying", "script": "Missing"}}"#,
            r#"{"tool": "run_page_script", "args": {"page": "deploying", "script": "Restart", "values": {"Service": "api"}}}"#,
            r#"{"done": "Restarted."}"#,
        ],
        heard.clone(),
    );
    let id = agent_run(app.clone(), String::from("ops"), asker).unwrap();
    until("done", || job_of(&app, &id).state != "running").await;
    assert_eq!(job_of(&app, &id).state, "done", "{:?}", job_of(&app, &id));
    let sent = heard.lock().unwrap().clone();
    assert!(sent[1].contains("Deploying has no script Missing. Its scripts: Restart."), "{}", sent[1]);
    assert!(sent[2].contains("Exit code Some(0)"), "{}", sent[2]);
    assert!(ran.lock().unwrap().iter().any(|s| s.contains("$Service = 'api'") && s.contains("Restart-Service $Service")), "{:?}", ran.lock().unwrap());
}

/// In a protected environment, a script asks first even when the agent may run scripts alone, naming it.
#[tokio::test(flavor = "multi_thread")]
async fn a_script_in_a_protected_environment_asks_even_alone() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let root = dir.path().join("repo");
    std::fs::write(root.join("deploy.ps1"), "Write-Host deploy").unwrap();
    std::fs::write(root.join(AGENTS_DIR).join("deployer.json"), r#"{ "name": "Deployer", "instructions": "Deploy.", "tools": ["run_script"], "alone": ["run_script"] }"#).unwrap();
    app.state::<CurrentProject>().lock().unwrap().data.insert(String::from("_environments"), json!([{ "name": "prod", "protected": true }]));
    let asker = scripted(vec![r#"{"tool": "run_script", "args": {"path": "deploy.ps1"}}"#, r#"{"done": "ok"}"#], Arc::default());
    let id = agent_run(app.clone(), String::from("deployer"), asker).unwrap();
    until("waiting", || job_of(&app, &id).state == "waiting").await;
    assert_eq!(job_of(&app, &id).waiting.unwrap()["environment"], "prod");
    agent_stop(&app, id.clone()).await.unwrap();
    until("stopped", || job_of(&app, &id).state == "stopped").await;
}

/// A job stops once another project is opened, rather than use its tools there.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_stops_when_another_project_opens() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let asker = scripted(vec![r#"{"tool": "write_file", "args": {"path": "copy.txt", "text": "x"}}"#, r#"{"done": "ok"}"#], Arc::default());
    let id = agent_run(app.clone(), String::from("tidy"), asker).unwrap();
    until("waiting", || job_of(&app, &id).state == "waiting").await;
    let other = dir.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    app.state::<CurrentProject>().lock().unwrap().path = other.to_string_lossy().to_string();
    agent_approve(&app, id.clone(), true, job_of(&app, &id).waiting).unwrap();
    until("ended", || job_of(&app, &id).state != "running" && job_of(&app, &id).state != "waiting").await;
    assert_eq!(job_of(&app, &id).result, "Another project was opened, so the job stopped.");
    assert!(!other.join("copy.txt").exists() && !dir.path().join("repo/copy.txt").exists());
}

/// Paths stay inside the project: not `.git` in any case, not through a link out; `""` is its top; writing a script or
/// the project's settings always asks, even alone.
#[test]
fn paths_stay_inside_and_code_writes_always_ask() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    assert_eq!(inside(&root, "").unwrap(), root);
    assert!(inside(&root, ".GIT/hooks/pre-commit").is_err());
    assert!(inside(&root, "../x").is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path(), root.join("out")).unwrap();
        assert!(inside(&root, "out/secret.txt").is_err(), "a link out of the project");
        // A link in the project to its .git or its own settings is where it leads
        std::fs::create_dir_all(root.join(".git/hooks")).unwrap();
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::os::unix::fs::symlink(root.join(".git"), root.join("g")).unwrap();
        std::os::unix::fs::symlink(root.join(".taskproxy"), root.join("cfg")).unwrap();
        assert_eq!(inside(&root, "g/hooks/pre-commit").unwrap_err(), "The .git folder is left alone.");
        assert!(writes_code_at(&root, "cfg/triggers.json") && !writes_code("cfg/triggers.json"));
        assert!(!writes_code_at(&root, "notes.txt"));
    }
    assert!(writes_code(".taskproxy/agents/a.json") && writes_code("scripts/Deploy.PS1") && !writes_code("notes.txt"));
    for runs in ["package.json", "web/build.rs", "Makefile", ".github/workflows/ci.yml", ".husky/pre-commit", "x.proxsh", "Dockerfile.dev", "vite.config.ts", ".taskproxy\\triggers.json", "./.cargo/config.toml"] {
        assert!(writes_code(runs), "{runs}");
    }
    for plain in ["", "docs/a.md", "src/main.rs", "src/config.ts", "CHANGELOG.md", "data/services.json"] {
        assert!(!writes_code(plain), "{plain}");
    }
}

/// A file is read only as far as the model could be given it, and search passes over files too big to be text.
#[test]
fn files_are_read_only_as_far_as_needed() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("big.txt");
    std::fs::write(&file, "é".repeat(MOST_READ as usize)).unwrap();
    let read = read_start(&file).unwrap();
    assert!(read.len() as u64 <= MOST_READ && read.chars().all(|c| c == 'é'), "cut at a whole character");
    std::fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
    assert_eq!(read_start(&file).unwrap_err(), "It isn't a text file.");
}

/// A coding agent's job: a worktree on a branch of its own, the coding agent run there with the task quoted, what it
/// changed committed on the branch, the worktree let go, and the project's own branch untouched.
#[tokio::test(flavor = "multi_thread")]
async fn a_coding_agent_works_on_a_branch_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let root = dir.path().join("repo");
    let repo = git2::Repository::init(&root).unwrap();
    {
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();
        let mut index = repo.index().unwrap();
        index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "Start", &tree, &[]).unwrap();
    }
    std::fs::write(root.join(AGENTS_DIR).join("fixer.json"), r#"{ "name": "Fixer", "instructions": "Fix the login. Don't run '; rm -rf /'.", "coder": "claude-code" }"#).unwrap();
    let played = crate::os::play(&app);
    let scripts: Arc<Mutex<Vec<String>>> = Arc::default();
    let kept = scripts.clone();
    played.pwsh(move |call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        let script = std::fs::read_to_string(file).unwrap_or_default();
        // (The coding agent's edit, in the folder it was sent to)
        if let Some(folder) = script.lines().find_map(|l| l.strip_prefix("Set-Location -LiteralPath '").and_then(|r| r.strip_suffix('\''))) {
            std::fs::write(std::path::Path::new(folder).join("login.txt"), "fixed").unwrap();
        }
        kept.lock().unwrap().push(script);
        0
    });
    let id = agent_run(app.clone(), String::from("fixer"), scripted(Vec::new(), Arc::default())).unwrap();
    until("done", || job_of(&app, &id).state != "running").await;
    let job = job_of(&app, &id);
    assert_eq!(job.state, "done", "{job:?}");
    let branch = coding_branch("fixer", &id);
    assert!(job.result.contains(&branch), "{}", job.result);
    let script = scripts.lock().unwrap()[0].clone();
    assert!(script.contains("$task = 'Fix the login. Don''t run ''; rm -rf /''.'") && script.contains("claude -p $task --permission-mode acceptEdits"), "{script}");
    let branch_tip = repo.find_branch(&branch, git2::BranchType::Local).unwrap().get().peel_to_commit().unwrap();
    assert!(branch_tip.tree().unwrap().get_name("login.txt").is_some(), "the change is on its branch");
    assert!(!root.join("login.txt").exists(), "the project's own checkout untouched");
    assert!(repo.worktrees().unwrap().is_empty(), "the worktree let go");
    assert_eq!(coder_command("unknown"), None);
}

/// A coding job whose worktree can't be made leaves no branch of its own in the project's repository (one was left
/// for each job that failed there).
#[tokio::test(flavor = "multi_thread")]
async fn a_coding_job_that_cant_make_its_worktree_leaves_no_branch() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let root = dir.path().join("repo");
    let repo = git2::Repository::init(&root).unwrap();
    {
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();
        let mut index = repo.index().unwrap();
        index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "Start", &tree, &[]).unwrap();
    }
    std::fs::write(root.join(AGENTS_DIR).join("fixer.json"), r#"{ "name": "Fixer", "instructions": "Fix the login.", "coder": "claude-code" }"#).unwrap();
    // (Where worktrees go is a file, so none can be made there)
    std::fs::write(app.data_dir().unwrap().join("agent-worktrees"), "x").unwrap();
    let id = agent_run(app.clone(), String::from("fixer"), scripted(Vec::new(), Arc::default())).unwrap();
    until("ended", || job_of(&app, &id).state != "running").await;
    assert_eq!(job_of(&app, &id).state, "failed", "{:?}", job_of(&app, &id));
    let left: Vec<String> = repo.branches(Some(git2::BranchType::Local)).unwrap().flatten().filter_map(|(branch, _)| branch.name().ok().map(String::from)).filter(|name| name.starts_with("agent/")).collect();
    assert!(left.is_empty(), "{left:?}");
}

/// A coding agent that runs out of time is stopped in Terminals, what it changed so far is committed on its branch,
/// and its worktree is let go (2026-12-09: the job was dropped mid run, leaving the worktree and the run going).
#[tokio::test(flavor = "multi_thread")]
async fn a_coding_agent_out_of_time_is_stopped_and_its_worktree_let_go() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let root = dir.path().join("repo");
    let repo = git2::Repository::init(&root).unwrap();
    {
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();
        let mut index = repo.index().unwrap();
        index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "Start", &tree, &[]).unwrap();
    }
    std::fs::write(root.join(AGENTS_DIR).join("fixer.json"), r#"{ "name": "Fixer", "instructions": "Fix the login.", "coder": "claude-code" }"#).unwrap();
    *jobs(&app).coding_limit.lock().unwrap() = Some(Duration::from_millis(200));
    let played = crate::os::play(&app);
    let ended: Arc<Mutex<bool>> = Arc::default();
    let seen = ended.clone();
    played.pwsh(move |call| {
        let file = call.arg_after("-File").map(String::from).unwrap_or_default();
        let script = std::fs::read_to_string(file).unwrap_or_default();
        if let Some(folder) = script.lines().find_map(|l| l.strip_prefix("Set-Location -LiteralPath '").and_then(|r| r.strip_suffix('\''))) {
            std::fs::write(std::path::Path::new(folder).join("login.txt"), "half fixed").unwrap();
        }
        // (A coding agent still working when its time is up)
        call.wait_until_ended();
        *seen.lock().unwrap() = true;
        1
    });
    let id = agent_run(app.clone(), String::from("fixer"), scripted(Vec::new(), Arc::default())).unwrap();
    until("ended", || job_of(&app, &id).state != "running").await;
    let job = job_of(&app, &id);
    assert_eq!(job.state, "failed", "{job:?}");
    assert!(job.result.starts_with("It ran out of time."), "{}", job.result);
    assert!(*ended.lock().unwrap(), "the coding agent was stopped");
    let branch = coding_branch("fixer", &id);
    assert!(job.result.contains(&branch), "{}", job.result);
    let branch_tip = repo.find_branch(&branch, git2::BranchType::Local).unwrap().get().peel_to_commit().unwrap();
    assert!(branch_tip.tree().unwrap().get_name("login.txt").is_some(), "what it changed so far is on its branch");
    assert!(repo.worktrees().unwrap().is_empty(), "the worktree let go");
    assert!(!app.data_dir().unwrap().join("agent-worktrees").join(id.chars().filter(char::is_ascii_alphanumeric).collect::<String>()).exists(), "its folder removed");
}

/// A coding agent out of time whose run can't be stopped keeps its worktree and registration, and its job says the run
/// is still going and where (2026-12-09: the worktree was committed and removed under the agent still running in it).
#[tokio::test(flavor = "multi_thread")]
async fn a_coding_agent_that_cant_be_stopped_keeps_its_worktree_and_says_where_it_runs() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let root = dir.path().join("repo");
    let repo = git2::Repository::init(&root).unwrap();
    {
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();
        let mut index = repo.index().unwrap();
        index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "Start", &tree, &[]).unwrap();
    }
    std::fs::write(root.join(AGENTS_DIR).join("fixer.json"), r#"{ "name": "Fixer", "instructions": "Fix the login.", "coder": "claude-code" }"#).unwrap();
    *jobs(&app).coding_limit.lock().unwrap() = Some(Duration::from_millis(200));
    *jobs(&app).coding_stop_fails.lock().unwrap() = Some(String::from("The runs can't be read."));
    let played = crate::os::play(&app);
    let (release, released) = std::sync::mpsc::channel::<()>();
    let released = Arc::new(Mutex::new(Some(released)));
    played.pwsh(move |_call| {
        // (A coding agent still working, until the test lets it end)
        if let Some(released) = released.lock().unwrap().take() {
            let _ = released.recv_timeout(Duration::from_secs(60));
        }
        0
    });
    let id = agent_run(app.clone(), String::from("fixer"), scripted(Vec::new(), Arc::default())).unwrap();
    until("ended", || job_of(&app, &id).state != "running").await;
    let job = job_of(&app, &id);
    let worktree = app.data_dir().unwrap().join("agent-worktrees").join(id.chars().filter(char::is_ascii_alphanumeric).collect::<String>());
    drop(release);
    assert_eq!(job.state, "failed", "{job:?}");
    assert!(job.result.contains("still going in Terminals (Agent: Fixer)") && job.result.contains(&worktree.display().to_string()), "{}", job.result);
    assert!(worktree.exists(), "the worktree it works in kept");
    assert_eq!(repo.worktrees().unwrap().len(), 1, "its registration kept");
}

/// One job remembers (secrets masked), another agent's job recalls it by its words; the oldest notes go past the most.
#[tokio::test(flavor = "multi_thread")]
async fn agents_share_the_projects_memory() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let root = dir.path().join("repo");
    std::fs::write(root.join(AGENTS_DIR).join("a.json"), r#"{ "name": "Scout", "instructions": "Find.", "tools": ["remember"] }"#).unwrap();
    std::fs::write(root.join(AGENTS_DIR).join("b.json"), r#"{ "name": "Fixer", "instructions": "Fix.", "tools": ["recall"] }"#).unwrap();
    let id = agent_run(app.clone(), String::from("a"), scripted(vec![r#"{"tool": "remember", "args": {"text": "The login service restarts with key tok-secret-1234."}}"#, r#"{"done": "ok"}"#], Arc::default())).unwrap();
    until("remembered", || job_of(&app, &id).state != "running").await;
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let id = agent_run(app.clone(), String::from("b"), scripted(vec![r#"{"tool": "recall", "args": {"search": "LOGIN restarts"}}"#, r#"{"done": "ok"}"#], heard.clone())).unwrap();
    until("recalled", || job_of(&app, &id).state != "running").await;
    let sent = heard.lock().unwrap()[1].clone();
    assert!(sent.contains("(Scout): The login service restarts with key ***."), "{sent}");
    assert!(sent.contains("Searched by words only") && sent.contains("no network"), "says it matched words only: {sent}");
    // Words that all have to be there, and the newest first
    let notes = vec![note(1, "deploy uses blue"), note(2, "deploy uses green")];
    assert_eq!(rank(&notes, "deploy", None, 5).iter().map(|m| m.at).collect::<Vec<_>>(), vec![2, 1]);
    assert_eq!(rank(&notes, "deploy blue", None, 5).len(), 1);
}

/// Agents are made and changed from the page: checked, saved under an id from their name (never over another's),
/// changed in place, and moved to the trash; one with a `when` runs on its own only where it's turned on.
#[test]
fn agents_are_saved_changed_deleted_and_run_on_their_own_where_on() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let played = crate::os::play(&app);
    let root = dir.path().join("repo");
    let agent = |name: &str| Agent { name: name.to_string(), instructions: String::from("Sum up."), tools: vec![String::from("git_log")], ..Default::default() };
    assert!(agents_save(&app, Agent { instructions: String::new(), ..agent("Empty") }, None, &crate::services::whole_files::Base::unchecked()).unwrap_err().contains("needs a name"));
    assert!(agents_save(&app, Agent { tools: vec![String::from("rm_rf")], ..agent("Bad") }, None, &crate::services::whole_files::Base::unchecked()).unwrap_err().contains("isn't a tool"));
    let bad_when = Agent { when: When { pipeline: String::from("sometimes"), ..Default::default() }, ..agent("Bad") };
    assert!(agents_save(&app, bad_when, None, &crate::services::whole_files::Base::unchecked()).unwrap_err().contains("pipeline"));
    let morning = Agent { when: When { schedule: Some(super::super::triggers::Schedule { at: String::from("08:30"), ..Default::default() }), ..Default::default() }, ..agent("Morning Summary!") };
    let id = agents_save(&app, morning.clone(), None, &crate::services::whole_files::Base::unchecked()).unwrap();
    assert_eq!(id["id"], "morning-summary");
    assert_eq!(agents_save(&app, morning.clone(), None, &crate::services::whole_files::Base::unchecked()).unwrap()["id"], "morning-summary-2", "never over another's");
    let text = std::fs::read_to_string(root.join(AGENTS_DIR).join("morning-summary.json")).unwrap();
    assert!(text.contains("\"at\": \"08:30\"") && !text.contains("\"id\""), "{text}");
    agents_save(&app, Agent { instructions: String::from("Sum up briefly."), ..morning.clone() }, Some(String::from("morning-summary")), &crate::services::whole_files::Base::unchecked()).unwrap();
    let all = agents_of(&root);
    assert_eq!(all.iter().find(|a| a.id == "morning-summary").unwrap().instructions, "Sum up briefly.");
    // On its own only where turned on, as a trigger of its moments
    assert!(agent_triggers(&all, &[]).is_empty());
    let made = agent_triggers(&all, &[String::from("morning-summary")]);
    assert_eq!((made.len(), made[0].id.as_str(), made[0].agent.as_str()), (1, "agent:morning-summary", "morning-summary"));
    assert!(agent_triggers(&agents_of(&root), &[String::from("tidy")]).is_empty(), "no moments: by hand only");
    agents_delete(&app, String::from("morning-summary-2")).unwrap();
    assert_eq!(played.trashed(), vec![root.join(AGENTS_DIR).join("morning-summary-2.json")]);
    assert!(agents_delete(&app, String::from("../notes")).is_err());
}

/// An agents folder that's a link out of the project is never written to or deleted from.
#[cfg(unix)]
#[test]
fn agents_are_never_saved_or_deleted_through_a_link_out_of_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let played = crate::os::play(&app);
    let root = dir.path().join("repo");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("theirs.json"), r#"{ "name": "Theirs", "instructions": "x" }"#).unwrap();
    std::fs::remove_dir_all(root.join(AGENTS_DIR)).unwrap();
    std::os::unix::fs::symlink(&outside, root.join(AGENTS_DIR)).unwrap();
    let agent = Agent { name: String::from("Morning"), instructions: String::from("Sum up."), ..Default::default() };
    assert!(agents_save(&app, agent, None, &crate::services::whole_files::Base::unchecked()).is_err());
    assert!(!outside.join("morning.json").exists());
    assert!(agents_delete(&app, String::from("theirs")).is_err());
    assert!(played.trashed().is_empty(), "{:?}", played.trashed());
}

#[test]
fn the_guides_context_lists_tools_scripts_logs_tickets_and_agents() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let w = crate::services::ai_guide::tests::write_file;
    w(root, "scripts/Check.ps1", "x");
    w(root, ".taskproxy/logs/sources.json", r#"{ "sources": [{ "id": "app", "kind": "file", "path": "logs/app.log" }] }"#);
    w(root, ".github/workflows/ci.yml", "x");
    w(root, ".taskproxy/agents/triage.json", r#"{ "name": "Triage", "instructions": "Sort new tickets." }"#);
    let files = crate::services::ai_guide::files_in(root);
    let context = guide_context(root, &files, &[String::from("Jira")], &[]);
    assert!(context.contains("- search_logs:") && context.contains("- write_file (changes something: asks first):"), "{context}");
    assert!(context.contains("- scripts/Check.ps1") && context.contains("logs/app.log") && context.contains("- Jira") && context.contains("- .github/workflows/ci.yml") && context.contains("- Triage (triage): Sort new tickets."), "{context}");
}

#[test]
fn the_guides_answer_is_read_as_agents_that_can_be_saved() {
    let answer = r#"```json
[{ "name": "Error summary", "instructions": "Sum up today's errors.", "tools": ["search_logs", "read_file", "rm_rf", "search_logs"], "alone": ["write_file"], "model": { "provider": "x", "model": "y" }, "coder": "claude-code", "when": { "schedule": { "at": "08:30", "weekdays": true } }, "reason": "logs are indexed" },
 { "name": "Pipeline doctor", "instructions": "Read why the pipeline failed.", "tools": ["git_log"], "when": { "pipeline": "Failed" } },
 { "name": "Bad moment", "instructions": "x", "when": { "git": ["push"], "schedule": { "at": "25:99" } } },
 { "name": "No instructions", "instructions": "" },
 { "name": "error summary", "instructions": "again" }]
```"#;
    let read = guide_answer(answer).unwrap();
    let agents: Vec<Value> = read.iter().map(|s| s.item.clone()).collect();
    assert_eq!(agents.len(), 2, "{agents:?}");
    let first: Agent = serde_json::from_value(agents[0].clone()).unwrap();
    assert_eq!((first.tools.clone(), first.alone.clone(), first.model.clone(), first.coder.clone()), (vec![String::from("search_logs"), String::from("read_file")], Vec::new(), None, String::new()), "never alone, no model or coder of its own");
    assert_eq!(first.when.schedule, Some(crate::services::triggers::Schedule { at: String::from("08:30"), every: None, weekdays: true }));
    assert_eq!(agents[1]["when"], json!({ "pipeline": "failed" }));
    assert!(agents[0].get("id").is_none());
    assert_eq!(read[0].reason, "logs are indexed");
    assert_eq!(guide_answer("none"), None);
}

/// A project's memory is encrypted, carries over what was kept before as plain JSON, and keeps every note when many
/// are remembered at once (two at once lost one, each writing back what it had read).
#[test]
fn memory_is_encrypted_kept_from_before_and_loses_nothing_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    let old = memory_file(&app, &root).unwrap().with_extension("json");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, serde_json::to_string(&vec![note(1, "kept before")]).unwrap()).unwrap();
    assert_eq!(memories(&app, &root).len(), 1, "read from before");
    let threads: Vec<_> = (0..16)
        .map(|i| {
            let (app, root) = (app.clone(), root.clone());
            std::thread::spawn(move || remember(&app, &root, "a", &format!("note {i} plain words")).unwrap())
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    let all = memories(&app, &root);
    assert_eq!(all.len(), 17, "none lost");
    assert_eq!(rank(&all, "kept before", None, 5).len(), 1);
    let file = memory_file(&app, &root).unwrap();
    assert!(!String::from_utf8_lossy(&std::fs::read(&file).unwrap()).contains("plain words"), "encrypted");
    assert!(!old.exists(), "the plain file went");
}


/// A memory file that can't be read (another key's, or damaged) is never replaced by a note remembered after it:
/// remembering refuses, and the file stays as it was.
#[test]
fn a_memory_that_cant_be_read_is_never_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    let file = memory_file(&app, &root).unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"not this key's notes, twelve bytes and more").unwrap();
    let refused = remember(&app, &root, "a", "something new").unwrap_err();
    assert!(refused.contains("couldn't be read"), "{refused}");
    assert_eq!(std::fs::read(&file).unwrap(), b"not this key's notes, twelve bytes and more");
    std::fs::remove_file(&file).unwrap();
    std::fs::write(file.with_extension("json"), "not a list").unwrap();
    assert!(remember(&app, &root, "a", "something new").is_err());
    assert_eq!(std::fs::read_to_string(file.with_extension("json")).unwrap(), "not a list");
    assert!(!file.exists());
}


fn note(at: i64, text: &str) -> Memory {
    Memory { at, agent: String::from("x"), text: String::from(text), ..Default::default() }
}

/// A stand-in embedder: each word counts in its concept's dimension (deploy, release and ship share one), other
/// words in one of their own by their letters. It keeps what it was asked, and a gate holds its first batch of more
/// than one text until the test lets it go.
struct Concepts {
    model: String,
    asked: Mutex<Vec<Vec<String>>>,
    gate: Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
}

const CONCEPTS: &[&[&str]] = &[&["deploy", "deploys", "release", "releases", "ship", "shipping", "prod"], &["login", "auth", "sign"], &["database", "db", "postgres"]];

impl Concepts {
    fn new(model: &str) -> Arc<Concepts> {
        Arc::new(Concepts { model: String::from(model), asked: Mutex::default(), gate: Mutex::default() })
    }
}

impl super::super::embeddings::Embedder for Concepts {
    fn model_id(&self) -> &str {
        &self.model
    }
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        self.asked.lock().unwrap().push(texts.to_vec());
        if texts.len() > 1 && let Some((entered, go)) = self.gate.lock().unwrap().take() {
            entered.send(()).unwrap();
            go.recv().unwrap();
        }
        Ok(texts
            .iter()
            .map(|text| {
                let mut v = vec![0.0f32; CONCEPTS.len() + 64];
                for word in text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase) {
                    let at = CONCEPTS.iter().position(|c| c.contains(&word.as_str())).unwrap_or_else(|| CONCEPTS.len() + word.bytes().fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize)) % 64);
                    v[at] += 1.0;
                }
                v
            })
            .collect())
    }
}

/// A search sharing no word with a note finds it by meaning, and nothing unlike it.
#[test]
fn recall_finds_a_note_by_meaning_with_no_word_in_common() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    super::super::embeddings::testing::set(&app, Concepts::new("concepts"));
    remember(&app, &root, "a", "deploy steps for prod").unwrap();
    remember(&app, &root, "a", "the database is postgres").unwrap();
    assert!(memories(&app, &root).iter().all(|m| m.model == "concepts" && super::super::embeddings::decode(&m.vector).is_some()), "embedded when kept");
    let found = recall(&app, &root, "shipping the release", 5);
    assert!(found.by_words.is_none());
    assert_eq!(found.notes.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), vec!["deploy steps for prod"]);
}

/// The search's words found in a note rank it over one only a little closer in meaning; equal ones newest first.
#[test]
fn the_searchs_words_rank_exact_matches_first() {
    let with = |at: i64, text: &str, v: &[f32]| Memory { model: String::from("m"), vector: super::super::embeddings::encode(v), ..note(at, text) };
    let notes = vec![with(1, "release notes go in the changelog", &[0.8, 0.6]), with(2, "push the build", &[1.0, 0.0]), with(3, "unrelated", &[0.0, 1.0])];
    let query: &[f32] = &[1.0, 0.0];
    let ats = |search: &str| rank(&notes, search, Some(("m", query)), 5).iter().map(|m| m.at).collect::<Vec<_>>();
    assert_eq!(ats("release notes"), vec![1, 2], "the words first, the unlike one left out");
    assert_eq!(ats("nothing shared"), vec![2, 1], "by meaning alone");
    // Another model's vector isn't compared, so it's found by its words only
    assert_eq!(rank(&notes, "push", Some(("other", query)), 5).iter().map(|m| m.at).collect::<Vec<_>>(), vec![2]);
    let same = vec![with(1, "a", &[1.0, 0.0]), with(2, "b", &[1.0, 0.0])];
    assert_eq!(rank(&same, "x", Some(("m", query)), 5).iter().map(|m| m.at).collect::<Vec<_>>(), vec![2, 1], "ties newest first");
}

/// Notes kept before the model was ready are embedded in one batch on recall and kept, encrypted, losing no note
/// remembered while the batch was being embedded.
#[test]
fn old_notes_are_embedded_on_recall_and_kept_losing_none() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    for text in ["deploy steps for prod", "the database is postgres", "plain words here"] {
        remember(&app, &root, "a", text).unwrap();
    }
    assert!(memories(&app, &root).iter().all(|m| m.vector.is_empty()), "no model on a test's computer");
    let concepts = Concepts::new("concepts");
    let (entered_tx, entered) = std::sync::mpsc::channel();
    let (go, go_rx) = std::sync::mpsc::channel();
    *concepts.gate.lock().unwrap() = Some((entered_tx, go_rx));
    super::super::embeddings::testing::set(&app, concepts.clone());
    let recalling = {
        let (app, root) = (app.clone(), root.clone());
        std::thread::spawn(move || recall(&app, &root, "shipping", 5))
    };
    entered.recv().unwrap();
    remember(&app, &root, "b", "sign in with auth").unwrap();
    go.send(()).unwrap();
    let found = recalling.join().unwrap();
    assert_eq!(found.notes.first().map(|m| m.text.as_str()), Some("deploy steps for prod"));
    let all = memories(&app, &root);
    assert_eq!(all.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), vec!["deploy steps for prod", "the database is postgres", "plain words here", "sign in with auth"], "none lost");
    assert!(all.iter().all(|m| m.model == "concepts" && super::super::embeddings::decode(&m.vector).is_some()), "every note embedded");
    assert!(concepts.asked.lock().unwrap().iter().any(|texts| texts.len() == 3), "the old notes in one batch");
    let file = std::fs::read(memory_file(&app, &root).unwrap()).unwrap();
    assert!(!String::from_utf8_lossy(&file).contains("plain words"), "encrypted");
    // Embedded once: the next recall asks only for the search
    let before = concepts.asked.lock().unwrap().len();
    recall(&app, &root, "login", 5);
    assert_eq!(concepts.asked.lock().unwrap()[before..].to_vec(), vec![vec![String::from("login")]]);
}

/// A note embedded by another model is embedded again by the one ready now.
#[test]
fn a_note_from_another_model_is_embedded_again() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    super::super::embeddings::testing::set(&app, Concepts::new("one"));
    remember(&app, &root, "a", "deploy steps for prod").unwrap();
    assert_eq!(memories(&app, &root)[0].model, "one");
    let two = Concepts::new("two");
    super::super::embeddings::testing::set(&app, two.clone());
    let found = recall(&app, &root, "release", 5);
    assert_eq!(found.notes.len(), 1);
    assert_eq!(memories(&app, &root)[0].model, "two");
    assert!(two.asked.lock().unwrap().contains(&vec![String::from("deploy steps for prod")]));
}

/// Without the model (a test's computer can't download it), recall matches words, says so, and downloads nothing.
#[test]
fn recall_without_the_model_matches_words_and_downloads_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    remember(&app, &root, "a", "deploy uses blue").unwrap();
    remember(&app, &root, "a", "deploy uses green").unwrap();
    let found = recall(&app, &root, "Deploy blue", 5);
    assert!(found.by_words.as_deref().is_some_and(|why| why.contains("no network")), "{:?}", found.by_words);
    assert_eq!(found.notes.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), vec!["deploy uses blue"]);
    assert_eq!(recall(&app, &root, "shipping", 5).notes.len(), 0, "no meaning without the model");
    assert!(!dir.path().join("fastembed").exists(), "nothing was downloaded");
}

/// An agent's file, or the agents' folder, that's a link out of the project isn't read: a repository can bring one to
/// anywhere, and an agent's instructions go to AI (2026-12-10: they were read wherever they led).
#[cfg(unix)]
#[test]
fn agents_linked_out_of_the_project_are_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let (root, outside) = (dir.path().join("repo"), dir.path().join("outside"));
    std::fs::create_dir_all(root.join(AGENTS_DIR)).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("away.json"), r#"{ "name": "Away", "instructions": "From elsewhere." }"#).unwrap();
    std::fs::write(root.join(AGENTS_DIR).join("tidy.json"), r#"{ "name": "Tidy", "instructions": "Tidy up." }"#).unwrap();
    std::os::unix::fs::symlink(outside.join("away.json"), root.join(AGENTS_DIR).join("away.json")).unwrap();
    let names: Vec<String> = agents_of(&root).into_iter().map(|a| a.name).collect();
    assert_eq!(names, ["Tidy"]);
    // (The whole folder a link out: nothing)
    let linked = dir.path().join("linked");
    std::fs::create_dir_all(linked.join(".taskproxy")).unwrap();
    std::os::unix::fs::symlink(&outside, linked.join(AGENTS_DIR)).unwrap();
    assert!(agents_of(&linked).is_empty());
}

/// Stopping a job ends the script it's running, and nothing after it runs.
#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_job_ends_the_script_it_runs() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let root = dir.path().join("repo");
    std::fs::write(root.join("build.ps1"), "npm run build").unwrap();
    std::fs::write(root.join(AGENTS_DIR).join("builder.json"), r#"{ "name": "Builder", "instructions": "Build.", "tools": ["run_script"], "alone": ["run_script"] }"#).unwrap();
    let os = crate::os::play(&app);
    os.pwsh(|call| {
        call.wait_until_ended();
        1
    });
    let heard = Arc::default();
    let id = agent_run(app.clone(), String::from("builder"), scripted(vec![r#"{"tool": "run_script", "args": {"path": "build.ps1"}}"#, r#"{"done": "ok"}"#], Arc::clone(&heard))).unwrap();
    until("the script running", || !os.calls_of("pwsh").is_empty() && !jobs(&app).runs.lock().unwrap().is_empty()).await;
    agent_stop(&app, id.clone()).await.unwrap();
    until("the job's end", || job_of(&app, &id).state != "running").await;
    assert!(os.calls_of("pwsh").iter().all(|call| !os.is_running(call.pid)), "the script ended with it");
    assert_eq!(heard.lock().unwrap().len(), 1, "the model isn't asked again");
}

/// An agent's file written without its text, or with something else, is left as it was, and nothing is asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_tool_without_what_it_needs_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let app = project(dir.path(), true);
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let id = agent_run(app.clone(), String::from("tidy"), scripted(vec![r#"{"tool": "write_file", "args": {"path": "notes.txt"}}"#, r#"{"done": "ok"}"#], heard.clone())).unwrap();
    until("the job's end", || job_of(&app, &id).state == "done").await;
    assert!(heard.lock().unwrap()[1].contains("write_file needs \"text\", as text"));
    assert_eq!(std::fs::read_to_string(dir.path().join("repo/notes.txt")).unwrap(), "The deploy key is tok-secret-1234.");
}
