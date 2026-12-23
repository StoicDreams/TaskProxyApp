//! Commit jobs: a commit made from the Git Controller, with its Run Before Commit script, then the commit, then a
//! sync when asked.
//!
//! Rust runs them, rather than the window that made them, so a commit finishes whatever happens to that screen,
//! and every screen sees the same jobs. A job made with Queue on waits for the queued ones before it, and they run
//! one at a time. Without Queue it starts straight away.
//!
//! `CommitStore` holds the jobs and decides everything without the app around it, so it is tested directly. `process` runs a
//! job through `runs` and the git commands, and the window shows its progress from `commit-jobs-changed`.

use crate::prelude::*;
use crate::services::git_controller;
use crate::services::runs::{self, RunRequest, RunTarget};
use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

/// How many ended jobs are kept, so the Queue tab can say how each went.
const FINISHED_KEPT: usize = 20;
/// The terminal a commit's script runs in, in the project the commit was made in.
pub(crate) const BEFORE_COMMIT_TERMINAL: &str = "Before Commit";

#[derive(Clone, Copy, Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum JobState {
    Queued,
    Script,
    Committing,
    Finished,
}

/// The script a commit runs first. The window builds `content` from the values chosen for its parameters.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JobScript {
    pub path: String,
    #[serde(skip_serializing)]
    pub content: String,
}

/// A message about a job, and the theme to show it in: info, success, warning, or danger.
#[derive(Clone, Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JobNote {
    pub text: String,
    pub theme: String,
}

/// How a job ended: Committed, "Committed, not synced", Failed, or Cancelled.
#[derive(Clone, Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JobOutcome {
    pub state: String,
    pub text: String,
    pub theme: String,
}

/// A ticket a commit is for: the plugin it's in, its key, and where to move it once the commit is pushed (one of
/// the plugin's `ticket_moves` ids), if anywhere.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TicketRef {
    pub plugin: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_to: Option<String>,
}

/// A commit's web address from its repository's remote (`git@github.com:o/r.git`, `https://gitlab.com/o/r`, Azure
/// DevOps' `/_git/` addresses), where the service's address for a commit is known.
pub(crate) fn commit_url(remote: &str, sha: &str) -> Option<String> {
    let web = web_address(remote)?;
    let web = web.as_str();
    if web.contains("dev.azure.com") || web.contains("visualstudio.com") {
        Some(format!("{web}/commit/{sha}"))
    } else if web.contains("gitlab") {
        Some(format!("{web}/-/commit/{sha}"))
    } else if web.contains("bitbucket.org") {
        Some(format!("{web}/commits/{sha}"))
    } else if web.contains("github") {
        Some(format!("{web}/commit/{sha}"))
    } else {
        None
    }
}

/// A repository's web address from its remote, without a user name, token, `.git` or an ssh port.
pub(crate) fn web_address(remote: &str) -> Option<String> {
    let remote = remote.trim();
    let web = match url::Url::parse(remote) {
        Ok(url) if url.has_host() => {
            let host = url.host_str()?;
            // (Without a user name or token, and without an ssh port, which isn't the web's; an https one is)
            let (scheme, port) = match url.scheme() {
                "https" | "http" => (url.scheme(), url.port().map(|p| format!(":{p}")).unwrap_or_default()),
                "ssh" | "git+ssh" | "ssh+git" => ("https", String::new()),
                _ => return None,
            };
            format!("{scheme}://{host}{port}{}", url.path())
        }
        // scp's form, `user@host:path`
        _ => {
            let (authority, path) = remote.split_once(':')?;
            let (_, host) = authority.rsplit_once('@')?;
            if host.is_empty() || host.contains('/') || path.starts_with("//") {
                return None;
            }
            format!("https://{host}/{}", path.trim_start_matches('/'))
        }
    };
    Some(web.trim_end_matches('/').trim_end_matches(".git").trim_end_matches('/').to_string())
}

/// The repo's branch, HEAD's commit and its `origin`'s web address for it, after a push.
fn pushed_commit(root: &Path, repo: &str) -> Option<(String, String, Option<String>)> {
    let repo = crate::common::open_repo(root.join(repo)).ok()?;
    let head = repo.head().ok()?;
    let branch = head.shorthand().unwrap_or_default().to_string();
    let sha = head.peel_to_commit().ok()?.id().to_string();
    let remote = repo.find_remote("origin").ok().and_then(|r| r.url().ok().map(String::from));
    let url = remote.and_then(|r| commit_url(&r, &sha));
    Some((branch, sha, url))
}

/// Notes about the pushed commit added to the job's tickets, in the open project only: what went wrong, if anything.
async fn note_tickets(app: &AppCtx, job: &CommitJob) -> Vec<String> {
    if job.tickets.is_empty() {
        return Vec::new();
    }
    let open = app.state::<CurrentProject>().lock().map(|p| p.path.clone()).unwrap_or_default();
    if open.replace('\\', "/") != job.project_path.replace('\\', "/") {
        return vec![String::from("Its tickets get notes only from the open project's commits.")];
    }
    let root = PathBuf::from(&job.project_path);
    let repo = job.repo.clone();
    let Ok(Some((branch, sha, url))) = crate::app::spawn_blocking(move || pushed_commit(&root, &repo)).await else {
        return vec![String::from("The commit couldn't be read for its tickets' notes.")];
    };
    let mut problems = Vec::new();
    for ticket in &job.tickets {
        let input = serde_json::json!({ "key": ticket.key, "repo": job.repo, "branch": branch, "commit": sha, "message": job.message, "url": url, "moveTo": ticket.move_to });
        if let Err(err) = crate::plugins::commands::ticket_commit_in(app, &ticket.plugin, input).await {
            problems.push(format!("{}'s note couldn't be added: {err}", ticket.key));
        }
    }
    problems
}

#[derive(Clone, Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CommitJob {
    pub id: String,
    pub project_id: String,
    pub project_path: String,
    pub project_name: String,
    pub repo: String,
    pub message: String,
    /// The files the Git Controller listed as included when the commit was made. The commit takes every file
    /// changed when it runs except the excluded and ignored ones, so a file that changed after the list was
    /// drawn, or that the script changed, joins it too.
    pub files: Vec<String>,
    /// The files marked to leave out, which stay out even when its script changes them.
    pub excluded: Vec<String>,
    /// The project's ignored files, as `repo/file`.
    #[serde(skip_serializing)]
    pub ignored: Vec<String>,
    pub sync_after: bool,
    pub script: Option<JobScript>,
    /// The tickets the commit is for: once it's pushed, each gets a note about it through its plugin.
    pub tickets: Vec<TicketRef>,
    pub state: JobState,
    /// Whether it waited in the queue, rather than starting straight away.
    pub queued: bool,
    /// For a job waiting in the queue: its place in it, from 1, and how many jobs run or wait before it.
    pub place: Option<usize>,
    pub ahead: Option<usize>,
    /// What it is doing, as it goes.
    pub note: Option<JobNote>,
    pub outcome: Option<JobOutcome>,
    pub committed: bool,
    pub created_at: u64,
    pub ended_at: Option<u64>,
    /// Cancel was asked while it ran: it commits nothing from its next step on (`run_job` looks before each).
    #[serde(skip_serializing)]
    pub cancelled: bool,
    /// Its commit has begun (`begin_commit`): cancelling can no longer stop it.
    #[serde(skip_serializing)]
    pub begun: bool,
    /// The possible secrets that stopped it (`secret_scan`), masked: each dealt with on the Secrets tab before it's
    /// made again.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<crate::services::secret_scan::Finding>,
}

/// The jobs every screen shows: those running, then those queued in order, and those that ended, the latest first.
#[derive(Clone, Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CommitJobs {
    /// Raised each time the jobs change, so a screen keeps the newest of two updates.
    pub rev: u64,
    pub active: Vec<CommitJob>,
    pub finished: Vec<CommitJob>,
}

/// What cancelling a job did.
#[derive(Debug, PartialEq)]
pub(crate) enum Cancelled {
    /// It was taken out of the queue.
    Dequeued,
    /// Its script is to be stopped, which ends the job: which run it is, once it runs.
    StopScript { project_id: String, run: Option<u64> },
    /// It's started, and ends at its next step without committing.
    Marked,
    /// It has ended, or is unknown.
    No,
}

#[derive(Default, Debug)]
pub(crate) struct CommitStore {
    /// Jobs waiting or running, in the order they were made.
    jobs: Vec<CommitJob>,
    queue: VecDeque<String>,
    /// Whether a queued job is running, so the next waits for it.
    worker_busy: bool,
    finished: VecDeque<CommitJob>,
    rev: u64,
    /// The run of each job's script, by job, while it runs.
    script_runs: std::collections::HashMap<String, u64>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn normalize(path: &str) -> String {
    path.replace('\\', "/")
}

impl CommitStore {
    fn job_mut(&mut self, id: &str) -> Option<&mut CommitJob> {
        self.jobs.iter_mut().find(|job| job.id == id)
    }

    pub fn get(&self, id: &str) -> Option<CommitJob> {
        self.jobs.iter().find(|job| job.id == id).cloned()
    }

    /// Adds a job, refusing one for a repo that already has a commit waiting or running.
    pub fn add(&mut self, mut job: CommitJob, queue: bool) -> Result<(), String> {
        if self.jobs.iter().any(|other| {
            normalize(&other.project_path) == normalize(&job.project_path) && other.repo == job.repo
        }) {
            return Err(String::from(
                "This repo already has a commit waiting or running.",
            ));
        }
        job.state = JobState::Queued;
        job.queued = queue;
        if queue {
            self.queue.push_back(job.id.clone());
        }
        self.jobs.push(job);
        Ok(())
    }

    /// The next queued job, for the queue's worker, unless a queued job is running. With none left, the worker
    /// is done.
    pub fn next_queued(&mut self) -> Option<String> {
        if self.worker_busy {
            return None;
        }
        let next = self.queue.pop_front();
        self.worker_busy = next.is_some();
        next
    }

    /// Called by the worker when its job has ended.
    pub fn worker_done(&mut self) {
        self.worker_busy = false;
    }

    pub fn set_state(&mut self, id: &str, state: JobState, note: Option<JobNote>) {
        if let Some(job) = self.job_mut(id) {
            job.state = state;
            if note.is_some() {
                job.note = note;
            }
        }
    }

    pub fn set_findings(&mut self, id: &str, findings: Vec<crate::services::secret_scan::Finding>) {
        if let Some(job) = self.job_mut(id) {
            job.findings = findings;
        }
    }

    pub fn set_note(&mut self, id: &str, note: JobNote) {
        if let Some(job) = self.job_mut(id) {
            job.note = Some(note);
        }
    }

    /// Ends a job, keeping it among the last few that ended.
    pub fn finish(&mut self, id: &str, outcome: JobOutcome, committed: bool, now: u64) {
        let Some(at) = self.jobs.iter().position(|job| job.id == id) else {
            return;
        };
        let mut job = self.jobs.remove(at);
        self.queue.retain(|queued| queued != id);
        job.state = JobState::Finished;
        job.outcome = Some(outcome);
        job.committed = committed;
        job.ended_at = Some(now);
        job.place = None;
        job.ahead = None;
        self.finished.push_front(job);
        self.finished.truncate(FINISHED_KEPT);
    }

    /// Cancels a job: one waiting in the queue is taken out; one started is marked, so it commits nothing from its next
    /// step on, and its script, when it runs one, is stopped (2026-12-09: a job started without the queue, as Git
    /// Across Repos' are, or one committing or about to start its script, couldn't be cancelled, and committed).
    pub fn cancel(&mut self, id: &str, now: u64) -> Cancelled {
        let Some(job) = self.get(id) else {
            return Cancelled::No;
        };
        if job.begun {
            return Cancelled::No;
        }
        if !(job.state == JobState::Queued && self.queue.contains(&job.id))
            && let Some(running) = self.jobs.iter_mut().find(|j| j.id == id)
        {
            running.cancelled = true;
        }
        match job.state {
            JobState::Script => Cancelled::StopScript {
                project_id: job.project_id,
                run: self.script_runs.get(id).copied(),
            },
            JobState::Queued if self.queue.contains(&job.id) => {
                self.finish(
                    id,
                    outcome("Cancelled", "Taken out of the queue.", "info"),
                    false,
                    now,
                );
                Cancelled::Dequeued
            }
            JobState::Queued | JobState::Committing => Cancelled::Marked,
            JobState::Finished => Cancelled::No,
        }
    }

    /// Begins job `id`'s commit unless cancel was asked first, in one step, so a cancel is either in time or told it
    /// came too late (2026-12-09: one asked while the commit was being made was answered as if nothing would be).
    pub fn begin_commit(&mut self, id: &str) -> bool {
        match self.jobs.iter_mut().find(|job| job.id == id) {
            Some(job) if !job.cancelled => {
                job.begun = true;
                true
            }
            _ => false,
        }
    }

    /// Whether cancel was asked of job `id` while it ran.
    pub fn is_cancelled(&self, id: &str) -> bool {
        self.jobs.iter().any(|job| job.id == id && job.cancelled)
    }

    /// A job that ended, while it's among the last few kept.
    pub fn ended(&self, id: &str) -> Option<CommitJob> {
        self.finished.iter().find(|job| job.id == id).cloned()
    }

    pub fn snapshot(&self) -> CommitJobs {
        let mut active: Vec<CommitJob> = self
            .jobs
            .iter()
            .filter(|job| !self.queue.contains(&job.id))
            .cloned()
            .collect();
        let running_queued = usize::from(self.worker_busy);
        for (index, id) in self.queue.iter().enumerate() {
            if let Some(mut job) = self.get(id) {
                job.place = Some(index + 1);
                job.ahead = Some(index + running_queued);
                active.push(job);
            }
        }
        CommitJobs {
            rev: self.rev,
            active,
            finished: self.finished.iter().cloned().collect(),
        }
    }
}

fn outcome(state: &str, text: &str, theme: &str) -> JobOutcome {
    JobOutcome {
        state: state.into(),
        text: text.into(),
        theme: theme.into(),
    }
}

fn note(text: impl Into<String>, theme: &str) -> JobNote {
    JobNote {
        text: text.into(),
        theme: theme.into(),
    }
}

/// The file a `git status` style line names, using the new name of a renamed file. The name is taken as written:
/// a file's name may start or end with spaces (2026-12-10: "  /tmp/x" was read as /tmp/x and refused).
pub(crate) fn change_name(line: &str) -> Option<String> {
    let status = line.get(..2)?;
    let name = line.get(3..)?;
    let name = match name.split_once(" -> ") {
        Some((_, renamed)) if status.contains('R') => renamed,
        _ => name,
    };
    Some(name.to_string())
}

/// The files a job commits, in the order git lists them: every changed file, leaving out the files marked to
/// leave out and the project's ignored files. The list the commit was made from can be older than the repo, such
/// as when files changed after it was drawn, and nothing the user didn't leave out may be left behind.
fn files_to_commit(changes: &[String], job: &CommitJob) -> Vec<String> {
    changes
        .iter()
        .filter_map(|line| change_name(line))
        .filter(|name| !job.ignored.contains(&format!("{}/{}", job.repo, name)))
        .filter(|name| !job.excluded.contains(name))
        .collect()
}

/// Why a script stopped the commit, or None when it succeeded.
fn script_failure(path: &str, exit_code: Option<i32>, stopped: bool) -> Option<String> {
    let how = match exit_code {
        Some(0) if !stopped => return None,
        Some(code) if !stopped => format!("failed with exit code {}", code),
        _ => String::from("was stopped"),
    };
    Some(format!(
        "{} {}, so nothing was committed. Its output is in the Terminals panel.",
        path, how
    ))
}

/// The shared commit jobs, one of the app's states.
#[derive(Default)]
pub(crate) struct CommitQueue(pub Mutex<CommitStore>);

impl CommitQueue {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, CommitStore>, String> {
        self.0
            .lock()
            .map_err(|err| format!("State failure: {}", err))
    }
}

/// Wakes whatever waits for a job to end (`wait_for`), each time the jobs change.
static CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Tells every screen the jobs changed.
fn emit_jobs(app: &AppCtx) {
    let jobs = match app.state::<CommitQueue>().lock() {
        Ok(mut store) => {
            store.rev += 1;
            store.snapshot()
        }
        Err(_) => return,
    };
    crate::events::send(app, "commit-jobs-changed", jobs);
    CHANGED.notify_waiters();
}

/// Waits for the job `id` to end, and gives it as it ended: None when the queue doesn't know it. Git Across Repos
/// commits in each project through the queue, the same as the Git Controller, and waits on each this way.
pub(crate) async fn wait_for(app: &AppCtx, id: &str) -> Option<CommitJob> {
    loop {
        // (Made before looking, so a change between the look and the wait still wakes it)
        let changed = CHANGED.notified();
        {
            let store = app.state::<CommitQueue>().lock().ok()?;
            if let Some(job) = store.ended(id) {
                return Some(job);
            }
            store.get(id)?;
        }
        changed.await;
    }
}

/// Changes a job and tells every screen.
fn update(app: &AppCtx, change: impl FnOnce(&mut CommitStore)) {
    if let Ok(mut store) = app.state::<CommitQueue>().lock() {
        change(&mut store);
    }
    emit_jobs(app);
}

/// The files changed in a job's repo, as `git status` style lines.
async fn changes(app: &AppCtx, job: &CommitJob) -> Result<Vec<String>, String> {
    git_controller::get_git_changes(
        job.repo.clone(),
        Some(job.project_path.clone()),
        app.state(),
        app.state(),
    )
    .await
}

/// Whether cancel was asked of job `id` while it ran.
fn cancelled(app: &AppCtx, id: &str) -> bool {
    app.state::<CommitQueue>().lock().is_ok_and(|store| store.is_cancelled(id))
}

/// How a job cancelled while it ran ends.
fn cancelled_outcome() -> JobOutcome {
    outcome("Cancelled", "Cancelled, so nothing was committed.", "info")
}

/// Runs a job: its script, then the commit, then a sync when asked. Returns the outcome and whether it committed.
/// Cancel asked at any step before the commit ends it there.
async fn run_job(app: &AppCtx, job: &CommitJob) -> (JobOutcome, bool) {
    if cancelled(app, &job.id) {
        return (cancelled_outcome(), false);
    }
    if let Some(script) = &job.script {
        update(app, |store| {
            store.set_state(
                &job.id,
                JobState::Script,
                Some(note(
                    format!("Running {} before committing...", script.path),
                    "info",
                )),
            )
        });
        let target = RunTarget {
            project_id: job.project_id.clone(),
            project_path: job.project_path.clone(),
            project_name: job.project_name.clone(),
        };
        let request = RunRequest {
            terminal_id: BEFORE_COMMIT_TERMINAL.into(),
            script_content: script.content.clone(),
            args: Vec::new(),
            in_separate_window: false,
            is_page_script: false,
            display_script: None,
            cols: None,
            rows: None,
            content_only: false,
            language: Default::default(),
        };
        // (Cancel asked as it became the script's step stopped no script yet)
        if cancelled(app, &job.id) {
            return (cancelled_outcome(), false);
        }
        // (Which run it is, so cancelling stops this one, not another commit's script in the same terminal. Cancelled
        // just before it was known, it's stopped here)
        let ran = runs::run_and_wait_as(app, &target, &request, |info| {
            let stop = app.state::<CommitQueue>().lock().is_ok_and(|mut store| {
                store.script_runs.insert(job.id.clone(), info.run);
                store.is_cancelled(&job.id)
            });
            if stop {
                let _ = runs::stop_this_run(app, &info.project_id, &info.id, info.run);
            }
        })
        .await;
        if let Ok(mut store) = app.state::<CommitQueue>().lock() {
            store.script_runs.remove(&job.id);
        }
        match ran {
            Err(err) => {
                let text = format!(
                    "{} could not run, so nothing was committed: {}",
                    script.path, err
                );
                return (outcome("Failed", &text, "danger"), false);
            }
            Ok(run) => {
                if let Some(text) = script_failure(&script.path, run.exit_code, run.stopped) {
                    return (outcome("Failed", &text, "danger"), false);
                }
                if cancelled(app, &job.id) {
                    return (cancelled_outcome(), false);
                }
            }
        }
    }
    update(app, |store| {
        store.set_state(&job.id, JobState::Committing, None)
    });
    let changed = match changes(app, job).await {
        Ok(changed) => changed,
        Err(err) => {
            let text = format!("{} Nothing was committed.", err);
            return (outcome("Failed", &text, "danger"), false);
        }
    };
    let files = files_to_commit(&changed, job);
    if files.is_empty() {
        return (
            outcome("Failed", "No files are left to commit.", "warning"),
            false,
        );
    }
    // Nothing that looks like a secret is committed: each is dealt with first (the Secrets tab)
    match crate::services::secret_scan::check_commit(app, &job.project_path, &job.repo, &files).await {
        Ok(findings) if !findings.is_empty() => {
            let text = crate::services::secret_scan::stopped_text(&findings);
            update(app, |store| store.set_findings(&job.id, findings));
            return (outcome("Secrets found", &text, "danger"), false);
        }
        Ok(_) => {}
        Err(err) => return (outcome("Failed", &format!("{err} Nothing was committed."), "danger"), false),
    }
    if !app.state::<CommitQueue>().lock().is_ok_and(|mut store| store.begin_commit(&job.id)) {
        return (cancelled_outcome(), false);
    }
    let result = match git_controller::git_commit(
        job.repo.clone(),
        files,
        job.message.clone(),
        Some(job.project_path.clone()),
        app.state(),
        app.state(),
    )
    .await
    {
        Ok(result) => result,
        Err(err) => return (outcome("Failed", &err, "danger"), false),
    };
    if !job.sync_after {
        let later = if job.tickets.is_empty() { String::new() } else { String::from(" Its tickets get notes once it's committed with Sync.") };
        return (outcome("Committed", &format!("{result}{later}"), "success"), true);
    }
    update(app, |store| {
        store.set_note(
            &job.id,
            note("Commit successful. Syncing with remote...", "info"),
        )
    });
    match git_controller::git_sync(
        job.repo.clone(),
        Some(job.project_path.clone()),
        app.state(),
        app.state(),
        app.clone(),
    )
    .await
    {
        Ok(_) => {
            // Pushed: its tickets get their notes, and the team's told where the project's set to
            let problems = note_tickets(app, job).await;
            let root = PathBuf::from(&job.project_path);
            let repo = job.repo.clone();
            if let Ok(Some((branch, _, url))) = crate::app::spawn_blocking(move || pushed_commit(&root, &repo)).await
                && app.state::<CurrentProject>().lock().is_ok_and(|p| p.path.replace('\\', "/") == job.project_path.replace('\\', "/"))
            {
                let keys: Vec<String> = job.tickets.iter().map(|t| t.key.clone()).collect();
                crate::services::team_notify::commit_pushed(app, &branch, &job.message, &keys, url.as_deref()).await;
            }
            if problems.is_empty() {
                let said = if job.tickets.is_empty() { String::from("Commit and Sync successful!") } else { format!("Commit and Sync successful! Noted on {}.", job.tickets.iter().map(|t| t.key.as_str()).collect::<Vec<_>>().join(", ")) };
                (outcome("Committed", &said, "success"), true)
            } else {
                (outcome("Committed", &format!("Commit and Sync successful, but {}", problems.join(" ")), "warning"), true)
            }
        }
        Err(err) => {
            let text = format!(
                "{} Syncing failed, so sync it from the Git Controller: {}",
                result, err
            );
            (outcome("Committed, not synced", &text, "danger"), true)
        }
    }
}

async fn process(app: AppCtx, id: String) {
    let Some(job) = app
        .state::<CommitQueue>()
        .lock()
        .ok()
        .and_then(|store| store.get(&id))
    else {
        return;
    };
    let (ended, committed) = run_job(&app, &job).await;
    if committed {
        clear_committed_message(&app, &job).await;
    }
    update(&app, |store| store.finish(&id, ended, committed, now_ms()));
}

/// The project's kept messages (`_gitCommitMessages`) without `repo`'s, when it's still the message committed (one
/// changed since is kept). None when nothing changes.
fn without_committed(messages: Option<&Value>, repo: &str, committed: &str) -> Option<Value> {
    let mut messages = messages?.as_object()?.clone();
    if messages.get(repo).and_then(Value::as_str).map(str::trim) != Some(committed.trim()) {
        return None;
    }
    messages.remove(repo);
    Some(Value::Object(messages))
}

/// Clears the message a commit used from its project, whichever project is open now: the open one's through a patch
/// every screen hears, another's in its saved values, so it isn't there when that project is opened again (it stayed
/// when the window cleared it only for the open project, and the project had changed while the commit ran).
async fn clear_committed_message(app: &AppCtx, job: &CommitJob) {
    const KEY: &str = "_gitCommitMessages";
    // Checked and changed under the project's lock: checked first and patched after, another project could be opened
    // between, and lose its own message (2026-12-09).
    let open = crate::services::shared_data::change_project_value(app, &job.project_path, KEY, "commit-queue", |now| {
        without_committed(now, &job.repo, &job.message)
    });
    if !matches!(open, Ok(false)) {
        return;
    }
    // Read and written in turn with every other save of that project's values: read while an older save was still
    // writing, the older copy landed after this one and put the message back (or this one put older values back)
    let id = crate::services::projects::project_id(&job.project_path);
    crate::appdata::in_project_save_order(app, &id, async {
        // (A file that can't be read is left alone, never written over)
        let Ok(values) = git_controller::read_saved_project_values(app, &job.project_path).await else { return };
        let Some(cleared) = without_committed(values.get(KEY), &job.repo, &job.message) else { return };
        let mut values = (*values).clone();
        values.insert(String::from(KEY), cleared);
        let Ok(text) = serde_json::to_string(&values) else { return };
        let _ = crate::appdata::save_json_to_local_storage("Project secrets", app, text, &format!("{id}.enc")).await;
    })
    .await;
}

/// Runs queued jobs one at a time, until the queue is empty.
async fn work_queue(app: AppCtx) {
    loop {
        let next = match app.state::<CommitQueue>().lock() {
            Ok(mut store) => store.next_queued(),
            Err(_) => None,
        };
        let Some(id) = next else {
            return;
        };
        process(app.clone(), id).await;
        if let Ok(mut store) = app.state::<CommitQueue>().lock() {
            store.worker_done();
        }
    }
}

/// Whether `content` is the Git Controller's call of the script file at `path` (`before_commit_script` in
/// `native/src/git_model.rs`), with parameters that are only names, flags, numbers, and single-quoted text, which can't
/// end their quotes early. A remote browser may run only that.
pub(crate) fn is_script_call(content: &str, path: &str) -> bool {
    use regex::Regex;
    static CALL: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    const QUOTED: &str =
        r"'(?:[^'\u{2018}\u{2019}\u{201A}\u{201B}]|['\u{2018}\u{2019}\u{201A}\u{201B}]{2})*'";
    let call = CALL.get_or_init(|| {
        let argument = format!(
            r"-[A-Za-z_][A-Za-z0-9_]*(?::\$(?:true|false)| {q}| -?\d+(?:\.\d+)?| @\({q}(?:, {q})*\))?",
            q = QUOTED
        );
        Regex::new(&format!(
            r"\A\$ErrorActionPreference = 'Stop'\n\$PSNativeCommandUseErrorActionPreference = \$true\n\$global:LASTEXITCODE = 0\n& ({q})((?: {a})*)\nif \(\$LASTEXITCODE\) \{{ exit \$LASTEXITCODE \}}\n\z",
            q = QUOTED,
            a = argument
        ))
        .unwrap()
    });
    let Some(found) = call.captures(content) else {
        return false;
    };
    let quoted = &found[1];
    let called: String = quoted[1..quoted.len() - 1].replace("''", "'");
    called == format!("./{}", path)
}

/// Makes a commit in a repo of the open project, or of the saved project at `project` (a path). With `queue`, it
/// waits for the queued commits before it. Returns the job, which runs on whatever happens to the window.
#[allow(clippy::too_many_arguments)]
pub(crate) fn commit_enqueue(
    app_handle: AppCtx,
    commits: &CommitQueue,
    project_state: &CurrentProject,
    projects: &SharedProjects,
    project: Option<String>,
    repo: String,
    message: String,
    files: Vec<String>,
    excluded: Vec<String>,
    ignored: Vec<String>,
    sync_after: bool,
    script: Option<JobScript>,
    queue: bool,
    tickets: Vec<TicketRef>,
) -> Result<CommitJob, String> {
    let message = message.trim().to_string();
    if message.is_empty() {
        return Err(String::from("You forgot to set your message!"));
    }
    if files.is_empty() {
        return Err(String::from("Select at least one file to commit."));
    }
    if !repo.is_empty() {
        safe_relative_path(&repo)?;
    }
    let target = runs::run_target(project_state, projects, project.as_deref())?;
    // Run Before Commit runs one of the project's own scripts.
    if script
        .as_ref()
        .is_some_and(|script| !script.content.trim().is_empty())
    {
        runs::require_trusted(&app_handle, &target)?;
    }
    let job = CommitJob {
        id: Uuid::now_v7().to_string(),
        project_id: target.project_id,
        project_path: target.project_path,
        project_name: target.project_name,
        repo,
        message,
        files,
        excluded,
        ignored,
        sync_after,
        script,
        tickets,
        state: JobState::Queued,
        queued: queue,
        place: None,
        ahead: None,
        note: None,
        outcome: None,
        committed: false,
        created_at: now_ms(),
        ended_at: None,
        cancelled: false,
        begun: false,
        findings: Vec::new(),
    };
    commits.lock()?.add(job.clone(), queue)?;
    emit_jobs(&app_handle);
    if queue {
        crate::app::spawn(work_queue(app_handle.clone()));
    } else {
        crate::app::spawn(process(app_handle.clone(), job.id.clone()));
    }
    Ok(commits.lock()?.get(&job.id).unwrap_or(job))
}

/// The commits waiting or running, and the last few that ended.
pub(crate) fn commit_jobs(commits: &CommitQueue) -> Result<CommitJobs, String> {
    Ok(commits.lock()?.snapshot())
}

/// Takes a queued commit out of the queue, or stops the script a running one waits on. Returns whether it did.
pub(crate) fn commit_cancel(
    app_handle: AppCtx,
    commits: &CommitQueue,
    id: String,
) -> Result<bool, String> {
    let cancelled = commits.lock()?.cancel(&id, now_ms());
    match cancelled {
        Cancelled::Dequeued => {
            emit_jobs(&app_handle);
            Ok(true)
        }
        Cancelled::StopScript { project_id, run } => {
            if let Some(run) = run {
                runs::stop_this_run(&app_handle, &project_id, BEFORE_COMMIT_TERMINAL, run)?;
            }
            Ok(true)
        }
        Cancelled::Marked => {
            emit_jobs(&app_handle);
            Ok(true)
        }
        Cancelled::No => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_message_committed_is_cleared() {
        let kept = serde_json::json!({ "": "Fix the cart", "web": "Other" });
        assert_eq!(without_committed(Some(&kept), "", " Fix the cart\n"), Some(serde_json::json!({ "web": "Other" })));
        assert_eq!(without_committed(Some(&kept), "", "Something else"), None, "changed since: kept");
        assert_eq!(without_committed(None, "", "Fix the cart"), None);
    }

    /// A commit's message is cleared from its own project when it ends, even once another project is open (it stayed,
    /// and was there again when that project was opened).
    #[tokio::test]
    async fn a_commits_message_is_cleared_in_its_project_even_when_another_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let job = |path: &str| CommitJob { message: String::from("Fix the cart"), ..job("j1", path, "") };
        // The commit's project, no longer open: its saved values
        let file = format!("{}.enc", crate::common::get_hash_code("/work/shop"));
        let saved = serde_json::json!({ "_gitCommitMessages": { "": "Fix the cart" }, "apiUrl": "https://x" }).to_string();
        crate::appdata::save_json_to_local_storage("Project secrets", &app, saved, &file).await.unwrap();
        {
            let mut open = app.state::<CurrentProject>().lock().unwrap();
            open.id = String::from("other");
            open.path = String::from("/work/blog");
            open.data.insert(String::from("_gitCommitMessages"), serde_json::json!({ "": "Fix the cart" }));
        }
        clear_committed_message(&app, &job("/work/shop")).await;
        let values = git_controller::read_saved_project_values(&app, "/work/shop").await.unwrap();
        assert_eq!(values.get("_gitCommitMessages"), Some(&serde_json::json!({})));
        assert_eq!(values.get("apiUrl"), Some(&serde_json::json!("https://x")), "the rest kept");
        let open = app.state::<CurrentProject>().lock().unwrap().data.get("_gitCommitMessages").cloned();
        assert_eq!(open, Some(serde_json::json!({ "": "Fix the cart" })), "the open project's own message untouched");
        // The commit's project open: cleared there
        clear_committed_message(&app, &job("/work/blog")).await;
        let open = app.state::<CurrentProject>().lock().unwrap().data.get("_gitCommitMessages").cloned();
        assert_eq!(open, Some(serde_json::json!({})));
    }

    /// Clearing a commit's message from a project not open waits for a save of that project's values begun before and
    /// still writing, then reads them: read at once, it wrote the values from before that save, or the older save
    /// landed after it and put the message back.
    #[tokio::test]
    async fn a_commits_message_is_cleared_after_an_older_save_of_its_project() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let id = crate::services::projects::project_id("/work/shop");
        let file: &'static str = Box::leak(format!("{id}.enc").into_boxed_str());
        let values = |api: &str| serde_json::json!({ "_gitCommitMessages": { "": "Fix the cart" }, "apiUrl": api }).to_string();
        crate::appdata::save_json_to_local_storage("Project secrets", &app, values("old"), file).await.unwrap();
        {
            let mut open = app.state::<CurrentProject>().lock().unwrap();
            open.id = String::from("other");
            open.path = String::from("/work/blog");
        }
        let older = {
            let (app, newer) = (app.clone(), values("new"));
            async move {
                crate::appdata::save_json_to_local_storage("Project secrets", &app, newer, file).await.unwrap();
            }
        };
        let clear = {
            let app = app.clone();
            let job = CommitJob { message: String::from("Fix the cart"), ..job("j1", "/work/shop", "") };
            async move { clear_committed_message(&app, &job).await }
        };
        crate::appdata::tests::lands_after_an_older_save(&app, file, older, clear).await;
        let saved = git_controller::read_saved_project_values(&app, "/work/shop").await.unwrap();
        assert_eq!(saved.get("_gitCommitMessages"), Some(&serde_json::json!({})), "the message stays cleared");
        assert_eq!(saved.get("apiUrl"), Some(&serde_json::json!("new")), "the older save's change is kept");
    }

    #[test]
    fn only_the_git_controllers_call_of_the_script_is_a_script_call() {
        let call = |line: &str| {
            format!(
                "$ErrorActionPreference = 'Stop'\n$PSNativeCommandUseErrorActionPreference = $true\n$global:LASTEXITCODE = 0\n{}\nif ($LASTEXITCODE) {{ exit $LASTEXITCODE }}\n",
                line
            )
        };
        let path = "scripts/build.ps1";
        assert!(is_script_call(&call("& './scripts/build.ps1'"), path));
        assert!(is_script_call(
            &call(
                "& './scripts/build.ps1' -Release -Fast:$false -Count 3 -Name 'it''s ok' -Targets @('a', 'b')"
            ),
            path
        ));
        for bad in [
            "& './scripts/build.ps1'; Remove-Item ~ -Recurse",
            "& './scripts/build.ps1' -Name 'x'; calc",
            "& './scripts/build.ps1' -Name 'x\u{2019}; calc; \u{2019}'",
            "& './scripts/other.ps1'",
            "& './scripts/build.ps1' -Name $(calc)",
        ] {
            assert!(!is_script_call(&call(bad), path), "{bad}");
        }
        assert!(!is_script_call(
            &format!("calc\n{}", call("& './scripts/build.ps1'")),
            path
        ));
    }

    #[test]
    fn a_commits_web_address_comes_from_its_remote() {
        assert_eq!(commit_url("git@github.com:acme/shop.git", "abc").as_deref(), Some("https://github.com/acme/shop/commit/abc"));
        assert_eq!(commit_url("https://token@github.com/acme/shop.git", "abc").as_deref(), Some("https://github.com/acme/shop/commit/abc"));
        assert_eq!(commit_url("https://gitlab.com/acme/shop", "abc").as_deref(), Some("https://gitlab.com/acme/shop/-/commit/abc"));
        assert_eq!(commit_url("https://dev.azure.com/acme/Shop/_git/shop", "abc").as_deref(), Some("https://dev.azure.com/acme/Shop/_git/shop/commit/abc"));
        assert_eq!(commit_url("git@bitbucket.org:acme/shop.git", "abc").as_deref(), Some("https://bitbucket.org/acme/shop/commits/abc"));
        assert_eq!(commit_url("/srv/git/shop.git", "abc"), None);
        // An ssh port isn't the web's; an https one is; `@` in a path stays, only the user name and token go
        assert_eq!(commit_url("ssh://git@gitlab.example.com:2222/acme/shop.git", "abc").as_deref(), Some("https://gitlab.example.com/acme/shop/-/commit/abc"));
        assert_eq!(commit_url("https://gitlab.example.com:8443/acme/shop.git", "abc").as_deref(), Some("https://gitlab.example.com:8443/acme/shop/-/commit/abc"));
        assert_eq!(commit_url("https://user:tok@github.com/acme/shop@2.git", "abc").as_deref(), Some("https://github.com/acme/shop@2/commit/abc"));
        assert_eq!(commit_url("git@github.com:team/app.git", "abc").as_deref(), Some("https://github.com/team/app/commit/abc"));
        assert_eq!(commit_url("C:/git/github/shop.git", "abc"), None);
    }

    fn job(id: &str, path: &str, repo: &str) -> CommitJob {
        CommitJob {
            id: id.into(),
            project_id: format!("id-{}", path),
            project_path: path.into(),
            project_name: "Repo".into(),
            repo: repo.into(),
            message: "msg".into(),
            files: vec!["a.txt".into(), "b.txt".into(), "c.txt".into()],
            excluded: Vec::new(),
            ignored: Vec::new(),
            sync_after: false,
            script: None,
            tickets: Vec::new(),
            state: JobState::Queued,
            queued: false,
            place: None,
            ahead: None,
            note: None,
            outcome: None,
            committed: false,
            created_at: 0,
            ended_at: None,
            cancelled: false,
            begun: false,
            findings: Vec::new(),
        }
    }

    fn lines(names: &[&str]) -> Vec<String> {
        names.iter().map(|line| line.to_string()).collect()
    }

    #[test]
    fn a_repo_has_one_commit_waiting_or_running_at_a_time() {
        let mut store = CommitStore::default();
        store.add(job("1", "/repo", ""), false).unwrap();
        assert!(store.add(job("2", "/repo", ""), true).is_err());
        assert!(store.add(job("3", "\\repo", ""), true).is_err());
        store.add(job("4", "/repo", "libs/api"), true).unwrap();
        store.add(job("5", "/other", ""), true).unwrap();
        store.finish(
            "1",
            outcome("Committed", "Commit successful.", "success"),
            true,
            1,
        );
        store.add(job("6", "/repo", ""), false).unwrap();
    }

    #[test]
    fn queued_jobs_run_one_at_a_time_in_order() {
        let mut store = CommitStore::default();
        store.add(job("1", "/repo", ""), true).unwrap();
        store.add(job("2", "/repo", "libs/api"), true).unwrap();
        // A job made without Queue is not in it.
        store.add(job("now", "/other", ""), false).unwrap();
        assert_eq!(store.next_queued().as_deref(), Some("1"));
        assert_eq!(store.next_queued(), None, "1 is running");
        store.finish("1", outcome("Committed", "", "success"), true, 1);
        store.worker_done();
        assert_eq!(store.next_queued().as_deref(), Some("2"));
        store.finish("2", outcome("Committed", "", "success"), true, 2);
        store.worker_done();
        assert_eq!(store.next_queued(), None);
        assert!(!store.worker_busy);
    }

    #[test]
    fn the_snapshot_lists_running_jobs_then_the_queue_with_each_ones_place() {
        let mut store = CommitStore::default();
        store.add(job("1", "/repo", ""), true).unwrap();
        store.add(job("2", "/repo", "libs/api"), true).unwrap();
        store.add(job("3", "/other", ""), true).unwrap();
        store.next_queued();
        store.set_state("1", JobState::Script, Some(note("Running x", "info")));
        let jobs = store.snapshot();
        let shown: Vec<(&str, Option<usize>, Option<usize>)> = jobs
            .active
            .iter()
            .map(|job| (job.id.as_str(), job.place, job.ahead))
            .collect();
        assert_eq!(
            shown,
            [
                ("1", None, None),
                ("2", Some(1), Some(1)),
                ("3", Some(2), Some(2))
            ]
        );
        assert_eq!(jobs.active[0].note, Some(note("Running x", "info")));
        assert!(jobs.finished.is_empty());
    }

    #[test]
    fn cancelling_takes_a_queued_job_out_or_stops_a_running_script() {
        let mut store = CommitStore::default();
        store.add(job("1", "/repo", ""), true).unwrap();
        store.add(job("2", "/repo", "libs/api"), true).unwrap();
        store.next_queued();
        store.set_state("1", JobState::Script, None);
        assert_eq!(store.cancel("2", 5), Cancelled::Dequeued);
        assert_eq!(
            store.cancel("1", 5),
            Cancelled::StopScript { project_id: "id-/repo".into(), run: None },
            "another commit's script may be the one running"
        );
        store.script_runs.insert("1".into(), 7);
        assert_eq!(store.cancel("1", 5), Cancelled::StopScript { project_id: "id-/repo".into(), run: Some(7) }, "its own run");
        store.set_state("1", JobState::Committing, None);
        assert_eq!(store.cancel("1", 5), Cancelled::Marked);
        assert!(store.is_cancelled("1"));
        assert_eq!(store.cancel("missing", 5), Cancelled::No);
        let ended = &store.snapshot().finished[0];
        assert_eq!((ended.id.as_str(), ended.ended_at), ("2", Some(5)));
        assert_eq!(
            ended.outcome,
            Some(outcome("Cancelled", "Taken out of the queue.", "info"))
        );
        assert_eq!(store.next_queued(), None, "2 left the queue");
    }

    #[test]
    fn a_job_that_started_without_the_queue_is_marked_cancelled_not_dequeued() {
        let mut store = CommitStore::default();
        store.add(job("1", "/repo", ""), false).unwrap();
        assert!(!store.is_cancelled("1"));
        assert_eq!(store.cancel("1", 0), Cancelled::Marked);
        assert!(store.is_cancelled("1"), "it ends at its next step");
        assert!(store.snapshot().finished.is_empty(), "its worker ends it");
        assert!(!store.begin_commit("1"), "its commit never begins");
    }

    /// Once a job's commit has begun, cancel says it's too late rather than that nothing will be committed.
    #[test]
    fn a_commit_begun_cannot_be_cancelled() {
        let mut store = CommitStore::default();
        store.add(job("1", "/repo", ""), false).unwrap();
        store.set_state("1", JobState::Committing, None);
        assert!(store.begin_commit("1"));
        assert_eq!(store.cancel("1", 0), Cancelled::No);
        assert!(!store.is_cancelled("1"));
    }

    #[test]
    fn only_the_last_jobs_that_ended_are_kept_the_latest_first() {
        let mut store = CommitStore::default();
        for i in 0..FINISHED_KEPT + 5 {
            let id = i.to_string();
            store.add(job(&id, &format!("/p{}", i), ""), false).unwrap();
            store.finish(&id, outcome("Committed", "", "success"), true, i as u64);
        }
        let finished = store.snapshot().finished;
        assert_eq!(finished.len(), FINISHED_KEPT);
        assert_eq!(finished[0].id, (FINISHED_KEPT + 4).to_string());
    }

    #[test]
    fn the_commit_takes_every_changed_file_but_the_excluded_ones() {
        let mut chosen = job("1", "/repo", "");
        chosen.files = lines(&["a.txt", "c.txt"]);
        chosen.excluded = lines(&["b.txt"]);
        let changes = lines(&[
            " M a.txt",
            "?? b.txt",
            " D c.txt",
            " M a.min.txt",
            " M later.txt",
        ]);
        // a.min.txt and later.txt were not listed when the commit was made, as when a script or an edit
        // changed them after the list was drawn, and only a file left out on purpose stays out.
        assert_eq!(
            files_to_commit(&changes, &chosen),
            ["a.txt", "c.txt", "a.min.txt", "later.txt"]
        );
    }

    #[test]
    fn excluded_and_ignored_files_stay_out_even_when_the_script_changes_them() {
        let mut chosen = job("1", "/repo", "libs/api");
        chosen.files = lines(&["a.txt", "b.txt"]);
        chosen.excluded = lines(&["new.txt"]);
        chosen.ignored = lines(&["libs/api/b.txt", "/a.txt"]);
        let changes = lines(&[" M a.txt", " M b.txt", "?? new.txt"]);
        assert_eq!(files_to_commit(&changes, &chosen), ["a.txt"]);
    }

    #[test]
    fn a_renamed_file_uses_its_new_name_and_an_arrow_in_a_name_is_kept() {
        assert_eq!(
            change_name("R  old.txt -> new.txt").as_deref(),
            Some("new.txt")
        );
        assert_eq!(change_name(" M a -> b.txt").as_deref(), Some("a -> b.txt"));
        assert_eq!(change_name("?? folder/").as_deref(), Some("folder/"));
        assert_eq!(change_name("M"), None);
        // (2026-12-10: the spaces a name starts or ends with were trimmed)
        assert_eq!(change_name("??   /tmp/x ").as_deref(), Some("  /tmp/x "));
    }

    #[test]
    fn a_script_that_failed_or_was_stopped_says_so() {
        assert_eq!(script_failure("Publish.ps1", Some(0), false), None);
        assert_eq!(
            script_failure("Publish.ps1", Some(1), false).unwrap(),
            "Publish.ps1 failed with exit code 1, so nothing was committed. Its output is in the Terminals panel."
        );
        // Stopped counts as stopped whatever PowerShell exits with, and an unknown exit code as stopped.
        for (code, stopped) in [(Some(0), true), (Some(1), true), (None, false)] {
            assert!(
                script_failure("Publish.ps1", code, stopped)
                    .unwrap()
                    .starts_with("Publish.ps1 was stopped,")
            );
        }
    }

    /// A job's commit on a real repository: what was listed, what changed after the list was drawn (by an edit
    /// or the script), and an excluded file the script wrote.
    #[test]
    fn a_job_commits_every_change_but_the_excluded_ones_in_a_real_repository() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let repository = git2::Repository::init(root).unwrap();
        let write = |file: &str, contents: &str| std::fs::write(root.join(file), contents).unwrap();
        for file in ["a.txt", "a.min.txt", "later.txt", "c.txt"] {
            write(file, "first");
        }
        {
            let mut index = repository.index().unwrap();
            index
                .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
                .unwrap();
            index.write().unwrap();
            let tree = repository.find_tree(index.write_tree().unwrap()).unwrap();
            let signature = git2::Signature::now("Test", "test@example.com").unwrap();
            repository
                .commit(Some("HEAD"), &signature, &signature, "first", &tree, &[])
                .unwrap();
        }
        let names = |lines: &[String]| {
            lines
                .iter()
                .filter_map(|line| change_name(line))
                .collect::<Vec<_>>()
        };
        // Listed in the Git Controller: a.txt and c.txt.
        write("a.txt", "listed");
        std::fs::remove_file(root.join("c.txt")).unwrap();
        // Changed after the list was drawn, then by the script: later.txt, a.min.txt, and b.txt, which the user
        // excluded.
        write("later.txt", "changed later");
        write("a.min.txt", "minified");
        write("b.txt", "excluded");
        let mut chosen = job("1", &root.to_string_lossy(), "");
        chosen.files = lines(&["a.txt", "c.txt"]);
        chosen.excluded = lines(&["b.txt"]);
        let after = git_controller::collect_changes(&repository).unwrap();
        let files = files_to_commit(&after, &chosen);
        let mut sorted = files.clone();
        sorted.sort();
        assert_eq!(sorted, ["a.min.txt", "a.txt", "c.txt", "later.txt"]);
        git_controller::commit_files(&repository, root, &files, "Commit with a script").unwrap();

        let head = repository.head().unwrap().peel_to_commit().unwrap();
        assert_eq!(head.message().ok(), Some("Commit with a script"));
        let tree = head.tree().unwrap();
        let committed = |file: &str| {
            tree.get_path(Path::new(file)).ok().map(|entry| {
                String::from_utf8(repository.find_blob(entry.id()).unwrap().content().to_vec())
                    .unwrap()
            })
        };
        assert_eq!(committed("a.txt").as_deref(), Some("listed"));
        assert_eq!(
            committed("a.min.txt").as_deref(),
            Some("minified"),
            "the script's change joins the commit"
        );
        assert_eq!(committed("c.txt"), None, "a listed deletion is committed");
        assert_eq!(
            committed("later.txt").as_deref(),
            Some("changed later"),
            "a change made after the list was drawn is committed"
        );
        assert_eq!(
            committed("b.txt"),
            None,
            "an excluded file stays out even when the script wrote it"
        );
        let left = names(&git_controller::collect_changes(&repository).unwrap());
        assert_eq!(left, ["b.txt"], "only the excluded file is left");
    }
}
