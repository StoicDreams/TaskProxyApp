//! Git Across Repos: the same git action, or the same script, in many saved projects at once, as a change across a
//! shared library and the apps that use it needs (the Tasks page's "Work across repos").
//!
//! Each project is worked on in the repo its Git Controller has chosen (`selectedGitRepo`, else its first), with its own
//! token, as the project list's status is read. Four projects run at a time (`git_controller::run_futures_each`), a
//! failure in one stops none of the others, and each one's result is sent as it ends (`RESULT`), for its row. A batch
//! is cancelled by its id: projects not started yet don't start, and scripts and commits running are stopped.
//!
//! Commits go through the commit queue (`commit_queue::commit_enqueue`), as the Git Controller's do, so each runs its
//! project's Run Before Commit script first (in a trusted project only), and scripts run as any project script runs
//! (`runs::run_and_wait`), each in a terminal of its own project, so each one's output is kept apart in Terminals.

use crate::prelude::*;
use crate::services::commit_queue::{self, CommitQueue, JobScript};
use crate::services::git_controller::{self, credentials_for, other_project_values};
use crate::services::runs::{self, RunRequest};
use std::collections::HashSet;

/// The event sent with each project's result as a batch goes: `{batch, path, ok, text}`.
pub const RESULT: &str = "repos-result";
/// The event sent with each project's status as `repos_status` reads it: `{path, status}`.
pub const STATUS: &str = "repos-status";
/// The terminal a typed command runs in, in each project.
pub(crate) const TERMINAL: &str = "Across Repos";
/// The largest script file read for its parameters.
const SCRIPT_LIMIT: u64 = 1024 * 1024;

/// One project's result in a batch.
#[derive(Clone, Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RowResult {
    pub batch: String,
    pub path: String,
    pub ok: bool,
    pub text: String,
    /// A web address the result names, such as the pull request opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// What a project's job did: its row's text, and any web address it names.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Done {
    pub text: String,
    pub url: Option<String>,
}

impl From<String> for Done {
    fn from(text: String) -> Self {
        Done { text, url: None }
    }
}

/// One project's repo as the table shows it: the repo worked on, its branch, its changes, and commits ahead of and
/// behind the last fetch.
#[derive(Clone, Serialize, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RepoStatus {
    pub repo: String,
    pub branch: String,
    pub changes: usize,
    pub ahead: usize,
    pub behind: usize,
}

/// What a project commits with: its repo, the files it always leaves out there, and its Run Before Commit script
/// with the values chosen for it, as its Git Controller keeps them.
#[derive(Clone, Serialize, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RepoDetails {
    pub path: String,
    pub name: String,
    pub repo: Option<String>,
    pub branch: String,
    /// The files always left out, as `repo/file`.
    pub ignored: Vec<String>,
    /// The script chosen for the repo, its parameters' values, and its text (None when it can't be read).
    pub script: Option<String>,
    pub values: Value,
    pub script_text: Option<String>,
    pub trusted: bool,
}

/// One project's commit, as the review left it.
#[derive(Clone, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CommitItem {
    pub project: String,
    pub repo: String,
    pub files: Vec<String>,
    #[serde(default)]
    pub excluded: Vec<String>,
    #[serde(default)]
    pub ignored: Vec<String>,
    #[serde(default)]
    pub script: Option<JobScript>,
}

/// A batch going: whether it was cancelled, and the scripts and commits it started, to stop them.
#[derive(Default)]
pub(crate) struct Batch {
    cancelled: AtomicBool,
    /// Scripts running: project id and terminal id.
    scripts: Mutex<Vec<(String, String, u64)>>,
    commits: Mutex<Vec<String>>,
}

impl Batch {
    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// The batches going in an app, by id: one of the app's states, so each app (and each test's) has its own, never
/// sharing ids with another's.
#[derive(Default)]
pub(crate) struct Batches(
    Mutex<HashMap<String, Arc<Batch>>>,
    /// What each of this app's batches' scripts do once added to the batch, before they start (tests only): by batch
    /// id, in the app's own state so no other app's batch of that id runs it.
    #[cfg(test)]
    Mutex<HashMap<String, tests::BeforeRun>>,
);

/// The app's batches. An app built without them can't run a batch, rather than sharing anyone else's.
fn batches(app: &AppCtx) -> Result<&Batches, String> {
    app.try_state::<Batches>().ok_or_else(|| String::from("Git Across Repos isn't set up in this app."))
}

/// Says the batch `id` started in `app`, refusing an id already going there.
fn begin(app: &AppCtx, id: &str) -> Result<Arc<Batch>, String> {
    if id.trim().is_empty() {
        return Err(String::from("A batch needs an id."));
    }
    let mut going = batches(app)?.0.lock().map_err(|err| err.to_string())?;
    if going.contains_key(id) {
        return Err(String::from("That batch is already going."));
    }
    let batch = Arc::new(Batch::default());
    going.insert(id.to_string(), batch.clone());
    Ok(batch)
}

fn end(app: &AppCtx, id: &str) {
    if let Ok(batches) = batches(app)
        && let Ok(mut going) = batches.0.lock()
    {
        going.remove(id);
    }
}

/// A chosen project, as an action reads it.
#[derive(Clone)]
pub(crate) struct Target {
    /// As saved, which is how results name it.
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) root: PathBuf,
    selected: Option<String>,
    ignored: HashSet<String>,
    /// Its saved values, when it isn't the open project (None: the open project's are used).
    values: Option<Arc<HashMap<String, Value>>>,
    pub(crate) data: Arc<HashMap<String, Value>>,
}

impl Target {
    /// The repo worked on: the one its Git Controller chose, else its first. Reads the folder.
    fn repo(&self) -> Result<String, String> {
        let repos = git_controller::find_git_repos(&self.root);
        self.selected
            .clone()
            .filter(|selected| repos.contains(selected))
            .or_else(|| repos.first().cloned())
            .ok_or_else(|| String::from("This project has no git repo."))
    }

    fn repo_path(&self) -> Result<PathBuf, String> {
        let repo = self.repo()?;
        Ok(if repo.is_empty() {
            self.root.clone()
        } else {
            self.root.join(safe_relative_path(&repo)?)
        })
    }
}

fn normalize(path: &str) -> String {
    path.replace('\\', "/")
}

/// The chosen projects, each with what it's worked on with; a path that isn't a saved project is an error in its
/// place.
pub(crate) async fn targets(app: &AppCtx, paths: &[String]) -> Result<Vec<Result<Target, (String, String)>>, String> {
    let state = app.state::<CurrentProject>();
    let known = app
        .state::<SharedProjects>()
        .lock()
        .map_err(|err| format!("State failure: {}", err))?
        .clone();
    let (open_path, open_data) = {
        let open = state
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        (normalize(&open.path), Arc::new(open.data.clone()))
    };
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for path in paths {
        if !seen.insert(normalize(path)) {
            continue;
        }
        let Some(project) = known.iter().find(|p| normalize(&p.path) == normalize(path)) else {
            found.push(Err((path.clone(), format!("{} is not one of your projects.", path))));
            continue;
        };
        let values = other_project_values(app, &state, Some(&project.path)).await?;
        let data = if normalize(&project.path) == open_path {
            open_data.clone()
        } else {
            values.clone().unwrap_or_default()
        };
        found.push(Ok(Target {
            path: project.path.clone(),
            name: if project.name.is_empty() { project.path.clone() } else { project.name.clone() },
            root: PathBuf::from(&project.path),
            selected: git_controller::selected_repo(&data),
            ignored: git_controller::ignored_files(&data),
            values,
            data,
        }));
    }
    Ok(found)
}

/// Runs `job` for each project, a few at a time, sending each one's result as it ends, and gives the results in the
/// order the projects were named. Projects not started when the batch is cancelled don't start.
pub(crate) async fn across<Fut, T>(
    app: &AppCtx,
    id: &str,
    paths: &[String],
    job: impl Fn(Target, Arc<Batch>) -> Fut,
) -> Result<Vec<RowResult>, String>
where
    Fut: std::future::Future<Output = Result<T, String>> + Send + 'static,
    T: Into<Done> + Send + 'static,
{
    let batch = begin(app, id)?;
    let found = match targets(app, paths).await {
        Ok(found) => found,
        Err(err) => {
            end(app, id);
            return Err(err);
        }
    };
    let row = |path: &str, result: Result<Done, String>| {
        let (ok, text, url) = match result {
            Ok(done) => (true, done.text, done.url),
            Err(err) => (false, err, None),
        };
        RowResult { batch: id.to_string(), path: path.to_string(), ok, text, url }
    };
    let mut order = Vec::new();
    let mut early = HashMap::new();
    let mut jobs = Vec::new();
    for target in found {
        match target {
            Err((path, why)) => {
                let result = row(&path, Err(why));
                crate::events::send(app, RESULT, &result);
                order.push(path.clone());
                early.insert(path, result);
            }
            Ok(target) => {
                order.push(target.path.clone());
                let path = target.path.clone();
                let work = job(target, batch.clone());
                let batch = batch.clone();
                jobs.push((path, async move {
                    if batch.cancelled() {
                        return Some(Err(String::from("Cancelled before it started.")));
                    }
                    Some(work.await.map(Into::into))
                }));
            }
        }
    }
    let sent = app.clone();
    let done = git_controller::run_futures_each(jobs, |path, result: &Result<Done, String>| {
        crate::events::send(&sent, RESULT, row(path, result.clone()));
    })
    .await;
    end(app, id);
    Ok(order
        .into_iter()
        .map(|path| {
            early.remove(&path).unwrap_or_else(|| match done.get(&path) {
                Some(result) => row(&path, result.clone()),
                None => row(&path, Err(String::from("It stopped before it said how it went."))),
            })
        })
        .collect())
}

/// Runs blocking git work on a project's repo, on a thread of its own.
async fn blocking(work: impl FnOnce() -> Result<String, String> + Send + 'static) -> Result<String, String> {
    task::spawn_blocking(work).await.map_err(|err| err.to_string())?
}

/// Each project's repo status, sent as each is read (`STATUS`), by project path. A project that can't be read is
/// left out.
pub(crate) async fn repos_status(app: AppCtx, projects: Vec<String>) -> Result<HashMap<String, RepoStatus>, String> {
    let jobs = targets(&app, &projects)
        .await?
        .into_iter()
        .flatten()
        .map(|target| (target.path.clone(), move || status_of(&target)))
        .collect();
    let sent = app.clone();
    Ok(git_controller::run_together_each(jobs, move |path, status| {
        crate::events::send(&sent, STATUS, serde_json::json!({ "path": path, "status": status }));
    })
    .await)
}

/// The branches the projects' repositories have, local and on their remotes (`origin/x` as `x`), each with how many of
/// the projects have it, most first then by name: for choosing a branch to check out or merge into in each.
pub(crate) async fn repos_branches(app: AppCtx, projects: Vec<String>) -> Result<Vec<Value>, String> {
    let targets: Vec<Target> = targets(&app, &projects).await?.into_iter().flatten().collect();
    crate::app::spawn_blocking(move || {
        let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for target in &targets {
            let Some(repo) = target.repo_path().ok().and_then(|p| crate::common::open_repo(p).ok()) else { continue };
            let mut names: HashSet<String> = HashSet::new();
            for (branch, kind) in repo.branches(None).into_iter().flatten().flatten() {
                let Some(name) = branch.name().ok().map(String::from) else { continue };
                let name = match kind {
                    git2::BranchType::Local => name,
                    git2::BranchType::Remote => match name.split_once('/') {
                        Some((_, rest)) if rest != "HEAD" => rest.to_string(),
                        _ => continue,
                    },
                };
                names.insert(name);
            }
            for name in names {
                *counts.entry(name).or_default() += 1;
            }
        }
        let mut list: Vec<(String, usize)> = counts.into_iter().collect();
        list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        list.into_iter().map(|(name, projects)| serde_json::json!({ "name": name, "projects": projects })).collect()
    })
    .await
    .map_err(|err| err.to_string())
}

fn status_of(target: &Target) -> Option<RepoStatus> {
    let repo = target.repo().ok()?;
    let counted = git_controller::repo_git_status(&target.root, &repo, &target.ignored)?;
    let branch = crate::common::open_repo(target.repo_path().ok()?)
        .ok()?
        .head()
        .ok()
        .and_then(|head| head.shorthand().ok().map(String::from))
        .unwrap_or_default();
    Some(RepoStatus {
        repo,
        branch,
        changes: counted.changes,
        ahead: counted.ahead,
        behind: counted.behind,
    })
}

/// What each project commits with, for the review before a commit across them.
pub(crate) async fn repos_details(app: AppCtx, projects: Vec<String>) -> Result<Vec<RepoDetails>, String> {
    let trusted = app
        .state::<SharedAppData>()
        .lock()
        .map_err(|err| format!("State failure: {}", err))?
        .data
        .clone();
    let mut details = Vec::new();
    for target in targets(&app, &projects).await?.into_iter().flatten() {
        let trusted = crate::services::page_scripts::is_trusted(&trusted, &target.path);
        let found = task::spawn_blocking(move || details_of(&target, trusted))
            .await
            .map_err(|err| err.to_string())?;
        details.push(found);
    }
    Ok(details)
}

fn details_of(target: &Target, trusted: bool) -> RepoDetails {
    let repo = target.repo().ok();
    let branch = status_of(target).map(|s| s.branch).unwrap_or_default();
    let prefix = repo.as_deref().map(|r| format!("{}/", r)).unwrap_or_default();
    let mut ignored: Vec<String> = target
        .ignored
        .iter()
        .filter(|file| repo.is_some() && file.starts_with(&prefix))
        .cloned()
        .collect();
    ignored.sort();
    let saved = target.data.get("_gitBeforeCommit").cloned().unwrap_or(Value::Null);
    let script = repo
        .as_deref()
        .and_then(|repo| saved["scripts"][repo].as_str())
        .filter(|path| !path.is_empty())
        .map(String::from);
    let values = script
        .as_deref()
        .map(|path| saved["values"][path].clone())
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Default::default()));
    let script_text = script.as_deref().and_then(|path| {
        let file = target.root.join(safe_relative_path(path).ok()?);
        ensure_inside_root(&target.root, &file).ok()?;
        (fs::metadata(&file).ok()?.len() <= SCRIPT_LIMIT).then_some(())?;
        fs::read_to_string(file).ok()
    });
    RepoDetails {
        path: target.path.clone(),
        name: target.name.clone(),
        repo,
        branch,
        ignored,
        script,
        values,
        script_text,
        trusted,
    }
}

/// Pulls each project's repo from the branch it tracks.
pub(crate) async fn repos_pull(app: AppCtx, batch: String, projects: Vec<String>) -> Result<Vec<RowResult>, String> {
    across(&app, &batch, &projects, |target, _| {
        let token = credentials_for(app.clone(), target.values.clone());
        blocking(move || git_controller::pull_repo(&target.repo_path()?, token))
    })
    .await
}

/// Pushes each project's repo's branch to origin.
pub(crate) async fn repos_push(app: AppCtx, batch: String, projects: Vec<String>) -> Result<Vec<RowResult>, String> {
    across(&app, &batch, &projects, |target, _| {
        let token = credentials_for(app.clone(), target.values.clone());
        blocking(move || git_controller::push_repo(&target.repo_path()?, token))
    })
    .await
}

/// Checks out `branch` in each project's repo, making it where it isn't yet (`git_controller::branch_in`).
pub(crate) async fn repos_branch(
    app: AppCtx,
    batch: String,
    projects: Vec<String>,
    branch: String,
) -> Result<Vec<RowResult>, String> {
    let branch = branch.trim().to_string();
    if branch.is_empty() {
        return Err(String::from("Name the branch first."));
    }
    across(&app, &batch, &projects, |target, _| {
        let branch = branch.clone();
        blocking(move || {
            let repository = crate::common::open_repo(target.repo_path()?).map_err(|e| e.to_string())?;
            git_controller::branch_in(&repository, &branch)
        })
    })
    .await
}

/// Commits `message` in each project, as each one's review left it, through the commit queue (its Run Before Commit
/// script first), then syncs it (pulls, then pushes) when `sync`, waiting for each to end.
pub(crate) async fn repos_commit(
    app: AppCtx,
    batch: String,
    message: String,
    items: Vec<CommitItem>,
    sync: bool,
) -> Result<Vec<RowResult>, String> {
    if message.trim().is_empty() {
        return Err(String::from("You forgot to set your message!"));
    }
    let paths: Vec<String> = items.iter().map(|item| item.project.clone()).collect();
    let items: HashMap<String, CommitItem> = items
        .into_iter()
        .map(|item| (normalize(&item.project), item))
        .collect();
    across(&app, &batch, &paths, |target, batch| {
        let (app, message) = (app.clone(), message.clone());
        let item = items.get(&normalize(&target.path)).cloned();
        async move {
            let item = item.ok_or_else(|| String::from("Nothing was chosen to commit here."))?;
            let job = commit_queue::commit_enqueue(
                app.clone(),
                app.state::<CommitQueue>(),
                app.state::<CurrentProject>(),
                app.state::<SharedProjects>(),
                Some(target.path.clone()),
                item.repo,
                message,
                item.files,
                item.excluded,
                item.ignored,
                sync,
                item.script,
                false,
                Vec::new(),
            )?;
            if let Ok(mut commits) = batch.commits.lock() {
                commits.push(job.id.clone());
            }
            // (Cancelled while it was being added)
            if batch.cancelled() {
                let _ = cancel_commit(&app, &job.id);
            }
            let ended = commit_queue::wait_for(&app, &job.id)
                .await
                .ok_or_else(|| String::from("The commit queue lost this commit."))?;
            let outcome = ended.outcome.unwrap_or(commit_queue::JobOutcome {
                state: String::new(),
                text: String::from("It ended without saying how."),
                theme: String::new(),
            });
            if ended.committed {
                Ok(outcome.text)
            } else {
                Err(outcome.text)
            }
        }
    })
    .await
}

fn cancel_commit(app: &AppCtx, id: &str) -> Result<bool, String> {
    commit_queue::commit_cancel(
        app.clone(),
        app.state::<CommitQueue>(),
        id.to_string(),
    )
}

/// What a script across repos runs in each project: one of its own `.ps1` files by its path in the project, or a
/// command typed in (only the desktop may send one, `commands.rs`).
#[derive(Clone, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Script {
    File(String),
    Command(String),
}

/// Runs a script in each project, in a terminal of that project, waiting for each to end. Each project must be
/// trusted, and a script file must be one of that project's own.
pub(crate) async fn repos_script(
    app: AppCtx,
    batch: String,
    projects: Vec<String>,
    script: Script,
) -> Result<Vec<RowResult>, String> {
    if let Script::Command(command) | Script::File(command) = &script
        && command.trim().is_empty()
    {
        return Err(String::from("Choose a script or type a command first."));
    }
    let id = batch.clone();
    across(&app, &batch, &projects, |target, batch| {
        let (app, script, id) = (app.clone(), script.clone(), id.clone());
        async move {
            let run_target = runs::run_target(
                app.state::<CurrentProject>(),
                app.state::<SharedProjects>(),
                Some(&target.path),
            )?;
            runs::require_trusted(&app, &run_target)?;
            let request = match &script {
                Script::File(path) => {
                    crate::remote::dispatch::require_script_file(&app, Some(&target.path), path)
                        .map_err(|_| format!("This project has no script {}.", path))?;
                    RunRequest {
                        terminal_id: path.clone(),
                        script_content: String::new(),
                        args: Vec::new(),
                        in_separate_window: false,
                        is_page_script: false,
                        display_script: None,
                        cols: None,
                        rows: None,
                        content_only: false,
                        language: Default::default(),
                    }
                }
                Script::Command(command) => RunRequest {
                    terminal_id: TERMINAL.into(),
                    script_content: command.clone(),
                    args: Vec::new(),
                    in_separate_window: false,
                    is_page_script: false,
                    display_script: None,
                    cols: None,
                    rows: None,
                    content_only: true,
                    language: Default::default(),
                },
            };
            #[cfg(test)]
            tests::before_run(&app, &id);
            #[cfg(not(test))]
            let _ = &id;
            if batch.cancelled() {
                return Err(String::from("Cancelled before it started."));
            }
            let ours = std::sync::OnceLock::new();
            let mut run = std::pin::pin!(runs::run_and_wait_as(&app, &run_target, &request, |info| {
                let _ = ours.set(info.run);
                if let Ok(mut scripts) = batch.scripts.lock() {
                    scripts.push((info.project_id.clone(), info.id.clone(), info.run));
                }
            }));
            // Its first poll lists the run as running, before anything it waits on, so a cancel from here on finds it
            // to stop; one that came between the check above and now is caught here.
            let first = std::future::poll_fn(|cx| std::task::Poll::Ready(run.as_mut().poll(cx))).await;
            if let Some(run) = ours.get().filter(|_| batch.cancelled()) {
                let _ = runs::stop_this_run(&app, &run_target.project_id, &request.terminal_id, *run);
            }
            let run = match first {
                std::task::Poll::Ready(run) => run,
                std::task::Poll::Pending => run.await,
            }?;
            match (run.exit_code, run.stopped) {
                (_, true) => Err(String::from("Stopped.")),
                (Some(0), false) => Ok(String::from("Finished (exit code 0).")),
                (Some(code), false) => Err(format!("Failed with exit code {}.", code)),
                (None, false) => Err(String::from("Ended without an exit code.")),
            }
        }
    })
    .await
}

/// What `repos_pull_requests` opens in each project.
#[derive(Clone, Deserialize, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PullAsk {
    /// The plugin that opens them, one contributing `pullRequests`.
    pub plugin: String,
    /// Blank: each project's own, as its plugin chooses.
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// Blank: each repository's default branch.
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub draft: bool,
}

/// Opens a pull request from each project's repo's checked-out branch, through a git hosting plugin (the spec's
/// `pullRequests`), each in its own project's sign-in. One already open for the branch is named, not opened again.
pub(crate) async fn repos_pull_requests(
    app: AppCtx,
    batch: String,
    projects: Vec<String>,
    ask: PullAsk,
) -> Result<Vec<RowResult>, String> {
    if ask.plugin.trim().is_empty() {
        return Err(String::from("Choose the plugin that opens them first."));
    }
    across(&app, &batch, &projects, |target, _| {
        let (app, ask) = (app.clone(), ask.clone());
        async move {
            let repo = target.repo()?;
            let path = target.repo_path()?;
            let branch = task::spawn_blocking(move || crate::plugins::runtime::current_branch(&path))
                .await
                .map_err(|err| err.to_string())?
                .ok_or_else(|| String::from("Check out a branch to open a pull request from it."))?;
            let base = Some(ask.base.trim()).filter(|base| !base.is_empty());
            let request = serde_json::json!({ "branch": branch, "base": base, "title": ask.title.trim(), "body": ask.body, "draft": ask.draft });
            let opened = crate::plugins::commands::open_pull_in(&app, &ask.plugin, &target.root, &repo, target.values.clone(), request).await?;
            let text = |field: &str| opened.get(field).and_then(Value::as_str).unwrap_or_default().to_string();
            let (number, title) = (text("number"), text("title"));
            let said = if opened.get("existing").and_then(Value::as_bool).unwrap_or(false) {
                format!("#{} was already open: {}", number, title)
            } else {
                format!("Opened #{}: {}", number, title)
            };
            Ok(Done { text: said, url: Some(text("url")).filter(|url| url.starts_with("https://")) })
        }
    })
    .await
}

/// Cancels the batch `id`: projects not started don't start, and its scripts and commits running are stopped. A
/// pull, push or checkout already going finishes. Returns whether the batch was going.
pub(crate) fn repos_cancel(app: AppCtx, batch: String) -> Result<bool, String> {
    let Some(going) = batches(&app)?
        .0
        .lock()
        .map_err(|err| err.to_string())?
        .get(&batch)
        .cloned()
    else {
        return Ok(false);
    };
    going.cancelled.store(true, Ordering::SeqCst);
    let scripts = going.scripts.lock().map(|s| s.clone()).unwrap_or_default();
    for (project_id, terminal_id, run) in scripts {
        let _ = runs::stop_this_run(&app, &project_id, &terminal_id, run);
    }
    let commits = going.commits.lock().map(|c| c.clone()).unwrap_or_default();
    for id in commits {
        let _ = cancel_commit(&app, &id);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use git2::Repository;
    use crate::app::tests::test_app;

    /// An app made with every service's state (`with_app_states`) can run a batch: its batches are one of them (an app
    /// without them can't run any).
    #[test]
    fn an_app_with_every_services_state_runs_batches() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = test_app(dir.path());
        let batch = begin(&app, "wired").expect("the app has its batches");
        assert!(!batch.cancelled());
        end(&app, "wired");
    }

    /// Two apps run batches of the same id at once, each its own: the batches going are each app's, never shared
    /// (they were kept for the whole process, so two apps, or two tests, using one id refused each other's).
    #[test]
    fn two_apps_run_batches_of_the_same_id_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (one, _) = test_app(&dir.path().join("one"));
        let (two, _) = test_app(&dir.path().join("two"));
        let first = begin(&one, "same").unwrap();
        let second = begin(&two, "same").expect("another app's batch of that id is its own");
        assert!(begin(&one, "same").is_err(), "within one app an id going is still refused");
        assert!(repos_cancel(two.clone(), String::from("same")).unwrap());
        assert!(second.cancelled() && !first.cancelled(), "cancelling one app's batch leaves the other's");
        end(&one, "same");
        end(&two, "same");
    }

    /// A repository at `path` whose first branch is main.
    fn init(path: &Path, bare: bool) -> Repository {
        let mut options = git2::RepositoryInitOptions::new();
        options.bare(bare).initial_head("main").unwrap();
        Repository::init_opts(path, &options).unwrap()
    }

    /// Commits every change in the work tree, as `git add -A; git commit -m` does.
    fn commit_all(repo: &Repository, message: &str) {
        let mut index = repo.index().unwrap();
        index.add_all(["*"], git2::IndexAddOption::DEFAULT, None).unwrap();
        index.write().unwrap();
        commit_tree(repo, message, index.write_tree().unwrap());
    }

    /// A commit of `tree` on HEAD, with HEAD as its parent when there is one.
    fn commit_tree(repo: &Repository, message: &str, tree: git2::Oid) {
        let signature = git2::Signature::now("Test", "test@example.com").unwrap();
        let tree = repo.find_tree(tree).unwrap();
        let parent = repo.head().ok().and_then(|head| head.peel_to_commit().ok());
        let parents: Vec<&git2::Commit> = parent.iter().collect();
        repo.commit(Some("HEAD"), &signature, &signature, message, &tree, &parents).unwrap();
    }

    /// A commit with nothing changed, as `git commit --allow-empty` makes.
    fn commit_empty(repo: &Repository, message: &str) {
        let tree = repo.head().unwrap().peel_to_tree().unwrap().id();
        commit_tree(repo, message, tree);
    }

    /// Pushes `branch` to origin and tracks it there, as `git push -u origin <branch>` does.
    fn push(repo: &Repository, branch: &str) {
        let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
        repo.find_remote("origin").unwrap().push(&[refspec.as_str()], None).unwrap();
        repo.find_branch(branch, git2::BranchType::Local)
            .unwrap()
            .set_upstream(Some(&format!("origin/{branch}")))
            .unwrap();
    }

    /// Makes `branch` at HEAD and checks it out, as `git checkout -b` does.
    fn checkout_new(repo: &Repository, branch: &str) {
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch(branch, &head, false).unwrap();
        repo.set_head(&format!("refs/heads/{branch}")).unwrap();
    }

    fn fetch(repo: &Repository) {
        repo.find_remote("origin").unwrap().fetch(&[] as &[&str], None, None).unwrap();
    }

    /// A bare remote with one commit on main, and `names` projects cloned from it beside it.
    fn projects(dir: &Path, names: &[&str]) -> Vec<String> {
        let remote = dir.join("remote.git");
        init(&remote, true);
        let seed = init(&dir.join("seed"), false);
        std::fs::write(dir.join("seed/a.txt"), "one\n").unwrap();
        commit_all(&seed, "start\n");
        seed.remote("origin", &remote.to_string_lossy()).unwrap();
        push(&seed, "main");
        names
            .iter()
            .map(|name| {
                Repository::clone(&remote.to_string_lossy(), dir.join(name)).unwrap();
                dir.join(name).to_string_lossy().replace('\\', "/")
            })
            .collect()
    }

    fn save(app: &AppCtx, paths: &[String]) {
        let mut known = app.state::<SharedProjects>().lock().unwrap();
        for path in paths {
            known.push(Project { name: path.rsplit('/').next().unwrap().to_string(), path: path.clone() });
        }
    }

    fn trust(app: &AppCtx, paths: &[String]) {
        app.state::<SharedAppData>()
            .lock()
            .unwrap()
            .data
            .insert(String::from("app-trusted-projects"), serde_json::json!(paths));
    }

    fn sent(host: &crate::app::tests::TestHost, name: &str) -> Vec<Value> {
        host.events.lock().unwrap().iter().filter(|(event, _, _)| event == name).map(|(_, payload, _)| payload.clone()).collect()
    }

    fn head_message(path: &str) -> String {
        let repository = Repository::open(path).unwrap();
        repository.head().unwrap().peel_to_commit().unwrap().message().unwrap().to_string()
    }

    #[tokio::test]
    async fn pulls_each_project_and_a_failure_in_one_stops_none_of_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let (app, host) = test_app(&dir.path().join("data"));
        let paths = projects(dir.path(), &["one", "two", "three", "four", "five"]);
        // A new commit on the remote, and one project with no repo at all
        std::fs::write(dir.path().join("seed/a.txt"), "two\n").unwrap();
        let seed = Repository::open(dir.path().join("seed")).unwrap();
        commit_all(&seed, "second\n");
        push(&seed, "main");
        let plain = dir.path().join("plain").to_string_lossy().replace('\\', "/");
        std::fs::create_dir_all(&plain).unwrap();
        let mut chosen = paths.clone();
        chosen.insert(2, plain.clone());
        chosen.push(String::from("/not/saved"));
        save(&app, &chosen[..6]);
        let results = repos_pull(app.clone(), String::from("b1"), chosen.clone()).await.unwrap();
        assert_eq!(results.iter().map(|r| r.path.clone()).collect::<Vec<_>>(), chosen, "in the order chosen");
        for path in &paths {
            assert_eq!(head_message(path), "second\n", "{path} pulled");
        }
        let row = |path: &str| results.iter().find(|r| r.path == path).unwrap().clone();
        assert!(row(&paths[0]).ok, "{:?}", row(&paths[0]));
        assert!(!row(&plain).ok && row(&plain).text.contains("no git repo"), "{:?}", row(&plain));
        assert!(!row("/not/saved").ok && row("/not/saved").text.contains("not one of your projects"));
        // Each row was sent as it ended
        let sent = sent(&host, RESULT);
        assert_eq!(sent.len(), chosen.len());
        assert!(sent.iter().all(|e| e["batch"] == "b1"));
    }

    #[tokio::test]
    async fn the_same_branch_is_made_or_checked_out_in_each_and_pushed() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = test_app(&dir.path().join("data"));
        let paths = projects(dir.path(), &["one", "two"]);
        save(&app, &paths);
        // One has the branch on its remote already
        let seed = Repository::open(dir.path().join("seed")).unwrap();
        checkout_new(&seed, "feature");
        push(&seed, "feature");
        fetch(&Repository::open(&paths[1]).unwrap());
        let made = repos_branch(app.clone(), String::from("b2"), paths.clone(), String::from(" feature ")).await.unwrap();
        assert!(made.iter().all(|r| r.ok), "{made:?}");
        assert!(made[0].text.starts_with("Made feature"), "{:?}", made[0]);
        assert!(made[1].text.contains("tracking origin/feature"), "{:?}", made[1]);
        let again = repos_branch(app.clone(), String::from("b3"), paths.clone(), String::from("feature")).await.unwrap();
        assert!(again.iter().all(|r| r.ok && r.text.starts_with("Already on")), "{again:?}");
        let pushed = repos_push(app.clone(), String::from("b4"), vec![paths[0].clone()]).await.unwrap();
        assert!(pushed[0].ok, "{pushed:?}");
        let remote = Repository::open(dir.path().join("remote.git")).unwrap();
        assert!(remote.find_branch("feature", git2::BranchType::Local).is_ok());
        assert!(repos_branch(app, String::from("b5"), paths, String::new()).await.is_err());
    }

    /// The branches offered are the projects' own and their remotes', each with how many projects have it.
    #[tokio::test]
    async fn the_branches_the_projects_have_are_listed_with_how_many_have_each() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = test_app(&dir.path().join("data"));
        let paths = projects(dir.path(), &["one", "two"]);
        save(&app, &paths);
        let seed = Repository::open(dir.path().join("seed")).unwrap();
        checkout_new(&seed, "feature");
        push(&seed, "feature");
        fetch(&Repository::open(&paths[1]).unwrap());
        checkout_new(&Repository::open(&paths[0]).unwrap(), "mine");
        let branches = repos_branches(app, paths).await.unwrap();
        let named: Vec<(String, u64)> = branches.iter().map(|b| (b["name"].as_str().unwrap().to_string(), b["projects"].as_u64().unwrap())).collect();
        assert_eq!(named, vec![(String::from("main"), 2), (String::from("feature"), 1), (String::from("mine"), 1)]);
    }

    #[tokio::test]
    async fn a_commit_goes_through_the_queue_in_each_project_with_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = test_app(&dir.path().join("data"));
        let paths = projects(dir.path(), &["one", "two"]);
        save(&app, &paths);
        for path in &paths {
            std::fs::write(Path::new(path).join("a.txt"), "changed\n").unwrap();
            std::fs::write(Path::new(path).join("left.txt"), "left out\n").unwrap();
        }
        let item = |path: &str| CommitItem {
            project: path.to_string(),
            repo: String::new(),
            files: vec![String::from("a.txt")],
            excluded: vec![String::from("left.txt")],
            ignored: Vec::new(),
            script: None,
        };
        // The second's script can't run: the project isn't trusted
        let mut second = item(&paths[1]);
        second.script = Some(JobScript { path: String::from("build.ps1"), content: String::from("exit 0") });
        let results = repos_commit(app.clone(), String::from("c1"), String::from("Same change"), vec![item(&paths[0]), second], false).await.unwrap();
        assert!(results[0].ok, "{results:?}");
        assert_eq!(head_message(&paths[0]), "Same change");
        let repository = Repository::open(&paths[0]).unwrap();
        let head = repository.head().unwrap().peel_to_tree().unwrap();
        assert!(head.get_path(Path::new("left.txt")).is_err(), "the excluded file stays out");
        assert!(!results[1].ok && results[1].text.contains("Trust"), "{results:?}");
        assert_eq!(head_message(&paths[1]), "start\n");
        assert!(repos_commit(app, String::from("c2"), String::from(" "), Vec::new(), false).await.is_err());
    }

    /// A commit that would take a secret commits nothing, in whichever project: a token's shape in one, and a global
    /// secret variable's value in the other, each said with its file and line, never its value.
    #[tokio::test]
    async fn a_commit_that_would_take_a_secret_is_stopped_and_says_where() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = test_app(&dir.path().join("data"));
        let paths = projects(dir.path(), &["one", "two"]);
        save(&app, &paths);
        // Made-up values, put together here so this file holds nothing shaped like a key
        let token = format!("{}{}_{}", "gh", "p", "TestOnly0Fake1Value2NotReal3Abcdefgh");
        let deploy = "global-deploy-TestOnly-value";
        {
            let state = app.state::<SharedAppData>();
            let mut data = state.lock().unwrap();
            data.variables.push(String::from("deploy_key|secret|"));
            data.data.insert(String::from("deploy_key"), serde_json::json!(deploy));
        }
        std::fs::write(Path::new(&paths[0]).join("a.txt"), format!("changed\ntoken = {token}\n")).unwrap();
        std::fs::write(Path::new(&paths[1]).join("a.txt"), format!("key: {deploy}\n")).unwrap();
        let item = |path: &str| CommitItem { project: path.to_string(), repo: String::new(), files: vec![String::from("a.txt")], excluded: Vec::new(), ignored: Vec::new(), script: None };
        let results = repos_commit(app.clone(), String::from("s1"), String::from("Leak"), vec![item(&paths[0]), item(&paths[1])], false).await.unwrap();
        assert!(!results[0].ok && results[0].text.contains("a.txt:2 (a GitHub token)"), "{results:?}");
        assert!(!results[1].ok && results[1].text.contains("a.txt:1 (the deploy_key variable's value)"), "{results:?}");
        for (path, result) in paths.iter().zip(&results) {
            assert_eq!(head_message(path), "start\n", "nothing committed in {path}");
            assert!(!result.text.contains(&token) && !result.text.contains(deploy));
        }
        let jobs = crate::services::commit_queue::commit_jobs(app.state()).unwrap();
        let stopped = jobs.finished.iter().find(|j| j.project_path == paths[0]).unwrap();
        assert_eq!(stopped.findings.len(), 1);
        assert!(!serde_json::to_string(&jobs).unwrap().contains(&token), "the jobs sent to screens never carry it");
    }

    /// A commit cancelled as soon as it's added, before it's begun, commits nothing (2026-12-09: Git Across Repos'
    /// commits start without the queue, and cancelling one that wasn't running its script did nothing, so it
    /// committed though the batch said it was cancelled). On one thread, so the commit waits until the test does.
    #[tokio::test]
    async fn a_commit_cancelled_as_it_is_added_commits_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = test_app(&dir.path().join("data"));
        let paths = projects(dir.path(), &["one"]);
        save(&app, &paths);
        std::fs::write(Path::new(&paths[0]).join("a.txt"), "changed\n").unwrap();
        let job = commit_queue::commit_enqueue(
            app.clone(),
            app.state::<CommitQueue>(),
            app.state::<CurrentProject>(),
            app.state::<SharedProjects>(),
            Some(paths[0].clone()),
            String::new(),
            String::from("Not wanted"),
            vec![String::from("a.txt")],
            Vec::new(),
            Vec::new(),
            false,
            None,
            false,
            Vec::new(),
        )
        .unwrap();
        assert_eq!(cancel_commit(&app, &job.id), Ok(true));
        let ended = commit_queue::wait_for(&app, &job.id).await.expect("it ended");
        assert!(!ended.committed);
        assert_eq!(ended.outcome.map(|o| o.state), Some(String::from("Cancelled")));
        assert_eq!(head_message(&paths[0]), "start\n");
    }

    #[tokio::test]
    async fn statuses_and_details_are_read_for_each_project() {
        let dir = tempfile::tempdir().unwrap();
        let (app, host) = test_app(&dir.path().join("data"));
        let paths = projects(dir.path(), &["one", "two"]);
        save(&app, &paths);
        std::fs::write(Path::new(&paths[0]).join("new.txt"), "x\n").unwrap();
        commit_empty(&Repository::open(&paths[1]).unwrap(), "mine");
        let statuses = repos_status(app.clone(), paths.clone()).await.unwrap();
        assert_eq!(statuses[&paths[0]], RepoStatus { repo: String::new(), branch: String::from("main"), changes: 1, ahead: 0, behind: 0 });
        assert_eq!(statuses[&paths[1]].ahead, 1);
        assert_eq!(sent(&host, STATUS).len(), 2);
        trust(&app, &paths[..1]);
        let details = repos_details(app, paths.clone()).await.unwrap();
        assert_eq!(details[0].repo.as_deref(), Some(""));
        assert_eq!(details[0].branch, "main");
        assert!(details[0].trusted && !details[1].trusted);
        assert_eq!(details[0].script, None);
    }

    #[tokio::test]
    async fn a_script_runs_only_in_trusted_projects_and_a_batch_is_cancelled_by_its_id() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = test_app(&dir.path().join("data"));
        let paths = projects(dir.path(), &["one", "two"]);
        save(&app, &paths);
        trust(&app, &paths[..1]);
        let refused = repos_script(app.clone(), String::from("s1"), paths.clone(), Script::File(String::from("missing.ps1"))).await.unwrap();
        assert!(refused[0].text.contains("no script missing.ps1"), "{refused:?}");
        assert!(refused[1].text.contains("Trust"), "{refused:?}");
        assert!(repos_script(app.clone(), String::from("s2"), paths.clone(), Script::Command(String::from("  "))).await.is_err());
        assert!(!repos_cancel(app.clone(), String::from("s4")).unwrap(), "an unknown batch isn't going");
        let started = begin(&app, "s5").unwrap();
        assert!(begin(&app, "s5").is_err(), "an id already going is refused");
        assert!(repos_cancel(app.clone(), String::from("s5")).unwrap());
        assert!(started.cancelled());
        end(&app, "s5");
    }

    /// What a batch's scripts do once added to the batch, before they start.
    pub(super) type BeforeRun = Box<dyn FnOnce() + Send>;

    /// Runs what app `app`'s batch `batch` was given to do before its scripts start, once.
    pub(super) fn before_run(app: &AppCtx, batch: &str) {
        let hook = batches(app).ok().and_then(|batches| batches.1.lock().unwrap().remove(batch));
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Gives app `app`'s batch `batch` something to do before its scripts start.
    fn on_before_run(app: &AppCtx, batch: &str, hook: BeforeRun) {
        batches(app).unwrap().1.lock().unwrap().insert(batch.to_string(), hook);
    }

    /// One app's hook for a batch runs for that app's batch only, never another app's of the same id (they were kept
    /// for the whole process).
    #[test]
    fn a_batchs_hook_is_its_own_apps() {
        let dir = tempfile::tempdir().unwrap();
        let (one, _) = test_app(&dir.path().join("one"));
        let (two, _) = test_app(&dir.path().join("two"));
        let ran = Arc::new(AtomicBool::new(false));
        let heard = ran.clone();
        on_before_run(&one, "same", Box::new(move || heard.store(true, Ordering::SeqCst)));
        before_run(&two, "same");
        assert!(!ran.load(Ordering::SeqCst), "the other app's batch didn't run it");
        before_run(&one, "same");
        assert!(ran.load(Ordering::SeqCst));
    }

    /// A batch cancelled after a script passed the batch's own check but before `repos_cancel` saw it listed never
    /// runs that script (it used to run to its end).
    #[tokio::test]
    async fn a_script_added_as_its_batch_is_cancelled_never_runs() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = test_app(&dir.path().join("data"));
        let played = crate::os::play(&app);
        played.pwsh(|_| 0);
        let paths = projects(dir.path(), &["one"]);
        save(&app, &paths);
        trust(&app, &paths);
        let canceller = app.clone();
        on_before_run(
            &app,
            "late-cancel",
            Box::new(move || {
                repos_cancel(canceller, String::from("late-cancel")).unwrap();
            }),
        );
        let results = repos_script(app.clone(), String::from("late-cancel"), paths, Script::Command(String::from("exit 0"))).await.unwrap();
        assert!(!results[0].ok, "{results:?}");
        assert!(played.calls().is_empty(), "nothing ran: {:?}", played.calls());
    }

    /// Cancelling a batch leaves alone what the user has since run in the terminal of one of its scripts that ended.
    #[tokio::test(flavor = "multi_thread")]
    async fn cancelling_a_batch_leaves_a_later_run_in_its_terminal_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = test_app(&dir.path().join("data"));
        let ran = AtomicBool::new(false);
        crate::os::play(&app).pwsh(move |call| {
            let first = call.cwd.as_ref().is_some_and(|cwd| cwd.ends_with("one")) && !ran.swap(true, Ordering::SeqCst);
            if !first {
                call.wait_until_ended();
            }
            0
        });
        let paths = projects(dir.path(), &["one"]);
        save(&app, &paths);
        trust(&app, &paths);
        let batch = begin(&app, "b").unwrap();
        let target = runs::run_target(app.state(), app.state(), Some(&paths[0])).unwrap();
        let request = RunRequest { terminal_id: TERMINAL.into(), script_content: String::from("exit 0"), args: Vec::new(), in_separate_window: false, is_page_script: false, display_script: None, cols: None, rows: None, content_only: true, language: Default::default() };
        let ended = runs::run_and_wait(&app, &target, &request).await.unwrap();
        batch.scripts.lock().unwrap().push((target.project_id.clone(), TERMINAL.into(), ended.run));
        let later = runs::start_now(&app, &target, &request).await.unwrap();
        assert!(repos_cancel(app.clone(), String::from("b")).unwrap());
        let now = app.state::<runs::Runs>().lock().unwrap().info(&target.project_id, TERMINAL).unwrap();
        assert!(now.run == later.run && !now.stopped, "{now:?}");
        runs::stop_this_run(&app, &target.project_id, TERMINAL, later.run).unwrap();
        end(&app, "b");
    }

    #[tokio::test]
    async fn a_command_runs_in_each_project_with_each_ones_output_kept_apart() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = test_app(&dir.path().join("data"));
        // PowerShell runs the command in each project's folder, and the second project's fails
        crate::os::play(&app).pwsh(|mut call| {
            let script = std::fs::read_to_string(call.arg_after("-File").unwrap()).unwrap();
            assert!(script.contains("Write-Output"), "{script}");
            let leaf = call.cwd.as_ref().and_then(|cwd| cwd.file_name()).unwrap().to_string_lossy().into_owned();
            call.print(&format!("in {leaf}\r\n"));
            if leaf == "two" { 3 } else { 0 }
        });
        let paths = projects(dir.path(), &["one", "two"]);
        save(&app, &paths);
        trust(&app, &paths);
        let command = Script::Command(String::from("Write-Output \"in $(Split-Path -Leaf (Get-Location))\"; if ((Split-Path -Leaf (Get-Location)) -eq 'two') { exit 3 }"));
        let results = repos_script(app.clone(), String::from("r1"), paths.clone(), command).await.unwrap();
        assert!(results[0].ok, "{results:?}");
        assert_eq!((results[1].ok, results[1].text.as_str()), (false, "Failed with exit code 3."));
        let runs = runs::get_runs(app.state::<runs::Runs>()).unwrap();
        for (path, name) in paths.iter().zip(["one", "two"]) {
            let run = runs.iter().find(|r| r.project_path.replace('\\', "/") == *path && r.id == TERMINAL).unwrap();
            let output = runs::get_run_output(app.state::<runs::Runs>(), app.state::<CurrentProject>(), TERMINAL.into(), Some(run.project_id.clone()), None, None).unwrap().unwrap();
            assert!(output.data.contains(&format!("in {name}")), "{name}: {}", output.data);
            let other = if name == "one" { "in two" } else { "in one" };
            assert!(!output.data.contains(other), "{name}'s output is its own");
        }
    }

    #[tokio::test]
    async fn once_cancelled_the_projects_waiting_their_turn_dont_start() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = test_app(&dir.path().join("data"));
        let paths: Vec<String> = (0..6)
            .map(|n| {
                let path = dir.path().join(format!("p{n}"));
                std::fs::create_dir_all(&path).unwrap();
                path.to_string_lossy().replace('\\', "/")
            })
            .collect();
        save(&app, &paths);
        let first = paths[0].clone();
        let canceller = app.clone();
        let results = across(&app, "x1", &paths, move |target, batch| {
            let (first, app) = (first.clone(), canceller.clone());
            async move {
                if target.path == first {
                    repos_cancel(app, String::from("x1"))?;
                    return Ok(String::from("cancelled the rest"));
                }
                // The others started hold their turn until the batch is cancelled
                while !batch.cancelled() {
                    tokio::task::yield_now().await;
                }
                Ok(String::from("was going"))
            }
        })
        .await
        .unwrap();
        assert_eq!(results[0].text, "cancelled the rest");
        // Four go at once, so the last two waited their turn, and didn't start
        for late in &results[4..] {
            assert_eq!((late.ok, late.text.as_str()), (false, "Cancelled before it started."), "{results:?}");
        }
        assert!(batches(&app).unwrap().0.lock().unwrap().get("x1").is_none(), "an ended batch is forgotten");
    }

    /// A commit made for a ticket and synced gets a note on the ticket through its plugin (the spec's `tickets`),
    /// with the commit pushed; the plugins' tickets are listed with how a message names them.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_synced_commit_notes_its_tickets_through_their_plugin() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = test_app(&dir.path().join("data"));
        let paths = projects(dir.path(), &["one"]);
        save(&app, &paths);
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.path = paths[0].clone();
            project.id = String::from("one");
        }
        let mut manifest: Value = serde_json::from_str(include_str!("../../tests/fixtures/plugins/test/plugin.json")).unwrap();
        manifest["id"] = serde_json::json!("tracker");
        manifest["contributes"] = serde_json::json!(["tickets"]);
        let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
        let kept = asked.clone();
        crate::plugins::commands::show_plugins(
            &app,
            vec![manifest],
            Box::new(|_, _, _| Value::Null),
            Box::new(move |_, request| {
                kept.lock().unwrap().push(request.clone());
                if request.get("tickets").is_some() {
                    serde_json::json!([{ "key": "PROJ-1", "title": "Fix the login", "url": "https://example.com/PROJ-1" }, { "key": "", "title": "no key" }])
                } else if request.get("ticketMoves").is_some() {
                    serde_json::json!([{ "id": "31", "name": "In Review" }, { "id": "", "name": "no id" }])
                } else {
                    serde_json::json!({})
                }
            }),
            Box::new(|_| Vec::new()),
            serde_json::json!([]),
        )
        .unwrap();
        let tickets = crate::plugins::commands::plugin_tickets(app.clone(), String::from("login"), false).await.unwrap();
        // Everyone's, as a part asks
        crate::plugins::commands::plugin_tickets(app.clone(), String::from("checkout"), true).await.unwrap();
        assert!(asked.lock().unwrap().iter().any(|r| r["tickets"] == serde_json::json!({ "search": "checkout", "everyone": true })));
        assert_eq!(tickets.len(), 1);
        assert_eq!((tickets[0]["reference"].as_str(), tickets[0]["plugin"].as_str()), (Some("PROJ-1"), Some("tracker")));
        std::fs::write(Path::new(&paths[0]).join("a.txt"), "two\n").unwrap();
        let ticket = commit_queue::TicketRef { plugin: String::from("tracker"), key: String::from("PROJ-1"), move_to: Some(String::from("31")) };
        let job = commit_queue::commit_enqueue(app.clone(), app.state(), app.state(), app.state(), None, String::new(), String::from("PROJ-1 Fix the login"), vec![String::from("a.txt")], Vec::new(), Vec::new(), true, None, false, vec![ticket]).unwrap();
        let ended = commit_queue::wait_for(&app, &job.id).await.unwrap();
        let outcome = ended.outcome.unwrap();
        assert!(outcome.text.contains("Noted on PROJ-1"), "{outcome:?}");
        let head = Repository::open(&paths[0]).unwrap().head().unwrap().peel_to_commit().unwrap().id().to_string();
        let noted = asked.lock().unwrap().iter().find_map(|r| r.get("ticketCommit").cloned()).unwrap();
        assert_eq!((noted["key"].as_str(), noted["commit"].as_str(), noted["message"].as_str(), noted["branch"].as_str()), (Some("PROJ-1"), Some(head.as_str()), Some("PROJ-1 Fix the login"), Some("main")));
        assert_eq!(noted["moveTo"], "31", "moved where it was chosen to go");
        // Where a ticket can move, as the plugin says
        let moves = crate::plugins::commands::ticket_moves_in(&app, "tracker", "PROJ-1").await.unwrap();
        assert_eq!(moves, serde_json::json!([{ "id": "31", "name": "In Review" }]));
        // Time logged through it too, a minute or more
        assert!(crate::plugins::commands::ticket_time_in(&app, "tracker", serde_json::json!({ "key": "PROJ-1", "seconds": 30, "started": 0 })).await.is_err());
        crate::plugins::commands::ticket_time_in(&app, "tracker", serde_json::json!({ "key": "PROJ-1", "seconds": 600, "started": 0, "comment": "" })).await.unwrap();
        assert!(asked.lock().unwrap().iter().any(|r| r["ticketTime"]["seconds"] == 600));
    }

    /// Pull requests open through the plugin chosen, from each project's checked-out branch, in its own project; one
    /// already open is named, a refusal is that project's row, and a plugin that doesn't open them is refused.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn pull_requests_open_through_the_plugin_from_each_projects_branch() {
        let dir = tempfile::tempdir().unwrap();
        let (app, host) = test_app(&dir.path().join("data"));
        let paths = projects(dir.path(), &["one", "two", "three"]);
        save(&app, &paths);
        for path in &paths[..2] {
            checkout_new(&Repository::open(path).unwrap(), "feature");
        }
        let mut manifest: Value = serde_json::from_str(include_str!("../../tests/fixtures/plugins/test/plugin.json")).unwrap();
        manifest["id"] = serde_json::json!("hosting");
        manifest["contributes"] = serde_json::json!(["pullRequests"]);
        let plain: Value = serde_json::from_str(include_str!("../../tests/fixtures/plugins/test/plugin.json")).unwrap();
        crate::plugins::commands::show_plugins(
            &app,
            vec![manifest, plain],
            Box::new(|_, _, _| Value::Null),
            Box::new(|_, request| {
                let asked = &request["openPull"];
                let project = request["project"].as_str().unwrap_or_default();
                match (project.rsplit('/').next(), asked["branch"].as_str()) {
                    (Some("one"), Some("feature")) => serde_json::json!({ "number": "12", "title": asked["title"], "url": "https://example.com/pull/12" }),
                    (Some("two"), Some("feature")) => serde_json::json!({ "number": "3", "title": "Docs", "url": "https://example.com/pull/3", "existing": true }),
                    _ => serde_json::json!({ "error": format!("main is the branch it would merge into. ({})", asked["base"]) }),
                }
            }),
            Box::new(|_| Vec::new()),
            serde_json::json!([]),
        )
        .unwrap();
        let ask = PullAsk { plugin: String::from("hosting"), title: String::from(" Same change "), base: String::from(" "), ..Default::default() };
        let results = repos_pull_requests(app.clone(), String::from("p1"), paths.clone(), ask.clone()).await.unwrap();
        assert_eq!((results[0].ok, results[0].text.as_str(), results[0].url.as_deref()), (true, "Opened #12: Same change", Some("https://example.com/pull/12")));
        assert_eq!((results[1].ok, results[1].text.as_str()), (true, "#3 was already open: Docs"));
        assert_eq!((results[2].ok, results[2].text.as_str(), results[2].url.as_deref()), (false, "main is the branch it would merge into. (null)", None));
        let sent = sent(&host, RESULT);
        assert_eq!(sent.iter().filter(|e| e["batch"] == "p1").count(), 3);
        // (Side by side, so each is sent as it ends, in any order)
        assert!(sent.iter().any(|e| e["url"] == "https://example.com/pull/12"));
        let refused = repos_pull_requests(app.clone(), String::from("p2"), vec![paths[0].clone()], PullAsk { plugin: String::from("test"), ..ask }).await.unwrap();
        assert_eq!(refused[0].text, "test doesn't open pull requests.");
        assert!(repos_pull_requests(app, String::from("p3"), paths, PullAsk::default()).await.is_err());
    }
}
