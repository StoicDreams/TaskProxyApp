//! The result of the CI runs for each repo's last pushed commit, from GitHub Actions, GitLab CI/CD or Azure
//! Pipelines, shown as
//! an icon beside the repo in the project and repo dropdowns.
//!
//! Finding the pushed commit, caching, and the icon are shared. Only asking the server is not, since every
//! Git server has its own API: adding one means a `CiServer` variant, a match in `CiServer::from_remote_url`,
//! and a request in `CiServer::fetch`.
use crate::os::Os;
use crate::prelude::*;
use crate::services::git_controller::{
    Pat, credentials_for, find_git_repos, other_project_values, selected_repo,
};
use std::sync::LazyLock;
use std::time::Instant;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CiState {
    Running,
    Success,
    Failure,
}

/// The combined result of the CI runs for one commit.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CiStatus {
    pub state: CiState,
    /// The service's name, for the icon's title, such as "GitHub Actions".
    pub service: String,
    /// A page about the run, for the one that decided the state.
    pub url: String,
}

/// CI results to give in place of asking the servers, per project path (and per repo in the open project, as
/// `repo:<its path in the project>`, `repo:` for the project's own): set only by
/// `shell_view::testing::show_ci`, for the native app's recordings, which must never reach an outside service.
#[derive(Default)]
pub(crate) struct CiShown(pub Mutex<Option<HashMap<String, CiStatus>>>);

/// Gives `results` (CI results by project path, in `get_project_ci_status`'s form) as every project's in place of
/// asking the servers (see `shell_view::testing::show_ci`).
#[cfg(feature = "test-support")]
pub(crate) fn show_ci(state: &CiShown, results: serde_json::Value) -> Result<(), String> {
    let results: HashMap<String, CiStatus> = serde_json::from_value(results).map_err(|err| err.to_string())?;
    *state.0.lock().map_err(|err| err.to_string())? = Some(results);
    Ok(())
}

/// A server that reports CI results for commits, found from a remote URL.
#[derive(Clone, Debug, PartialEq)]
enum CiServer {
    GitHub {
        owner: String,
        repo: String,
    },
    /// A project on gitlab.com, or on a self-hosted server whose name starts with `gitlab.`.
    /// `path` is the full project path, which can include subgroups, as in group/subgroup/project.
    GitLab {
        host: String,
        path: String,
    },
    /// A repository in Azure Repos: `host` is dev.azure.com or the organization's own `{org}.visualstudio.com`,
    /// whose API is asked under the same name (so a token for that host is the one sent).
    AzureDevOps {
        host: String,
        org: String,
        project: String,
        repo: String,
    },
}

impl CiServer {
    /// The Git server the repo is on, which a token must be for to be sent to its CI.
    fn host(&self) -> &str {
        match self {
            CiServer::GitHub { .. } => "github.com",
            CiServer::GitLab { host, .. } => host,
            CiServer::AzureDevOps { host, .. } => host,
        }
    }

    fn from_remote_url(url: &str) -> Option<Self> {
        if let Some(azure) = azure_repo(url) {
            return Some(azure);
        }
        let (host, path) = host_and_path(url)?;
        let host = host.to_ascii_lowercase();
        let path = path.trim_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        let parts: Vec<&str> = path.split('/').collect();
        if parts.len() < 2 || parts.iter().any(|part| part.is_empty()) {
            return None;
        }
        match host.as_str() {
            "github.com" | "www.github.com" if parts.len() == 2 => Some(CiServer::GitHub {
                owner: parts[0].to_string(),
                repo: parts[1].to_string(),
            }),
            _ if is_gitlab_host(&host) => Some(CiServer::GitLab {
                host,
                path: parts.join("/"),
            }),
            _ => None,
        }
    }

    fn key(&self) -> String {
        match self {
            CiServer::GitHub { owner, repo } => format!("github:{}/{}", owner, repo),
            CiServer::GitLab { host, path } => format!("gitlab:{}/{}", host, path),
            CiServer::AzureDevOps { host, org, project, repo } => format!("azure:{host}/{org}/{project}/{repo}"),
        }
    }

    /// Asks the server for the runs on a commit. `None` when it has none, or cannot say.
    async fn fetch(&self, os: &dyn Os, sha: &str, token: Option<String>) -> Option<CiStatus> {
        match self {
            CiServer::GitHub { owner, repo } => {
                let url = format!(
                    "https://api.github.com/repos/{}/{}/actions/runs?head_sha={}&per_page=100",
                    owner, repo, sha
                );
                let headers = [
                    ("Accept", "application/vnd.github+json"),
                    ("X-GitHub-Api-Version", "2022-11-28"),
                ];
                let body = get_json(os, &url, &headers, token.map(|t| format!("Bearer {t}"))).await?;
                summarize_github_runs(&body)
            }
            CiServer::GitLab { host, path } => {
                // Project paths only hold letters, digits, '-', '_' and '.', so only the slashes need encoding.
                let url = format!(
                    "https://{}/api/v4/projects/{}/pipelines?sha={}&per_page=100",
                    host,
                    path.replace('/', "%2F"),
                    sha
                );
                let body = get_json(os, &url, &[("Accept", "application/json")], token.map(|t| format!("Bearer {t}"))).await?;
                summarize_gitlab_pipelines(&body)
            }
            CiServer::AzureDevOps { host, org, project, repo } => {
                // The builds list can't be asked by commit, so the newest builds are read and those of this
                // repository and commit kept. dev.azure.com names the organization in the path; its own
                // visualstudio.com host does not.
                let base = if host == "dev.azure.com" { format!("https://{host}/{}", encode_segment(org)) } else { format!("https://{host}") };
                let url = format!("{base}/{}/_apis/build/builds?api-version=7.1&queryOrder=queueTimeDescending&$top=100", encode_segment(project));
                // Azure DevOps takes a personal access token as Basic with no user name.
                let auth = token.map(|t| format!("Basic {}", base64::Engine::encode(&base64::engine::general_purpose::STANDARD, format!(":{t}"))));
                let body = get_json(os, &url, &[("Accept", "application/json")], auth).await?;
                summarize_azure_builds(&body, repo, sha)
            }
        }
    }
}

/// A path segment as a URL holds it: project names in Azure DevOps may have spaces and other characters.
fn encode_segment(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A path segment as a remote URL writes it, decoded (`My%20Project` is `My Project`).
fn decode_segment(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = text.get(i + 1..i + 3)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// An Azure Repos remote, in each form Azure DevOps gives: `https://dev.azure.com/{org}/{project}/_git/{repo}`,
/// `https://{org}.visualstudio.com/[DefaultCollection/]{project}/_git/{repo}`, and over SSH
/// `git@ssh.dev.azure.com:v3/{org}/{project}/{repo}` or `{org}@vs-ssh.visualstudio.com:v3/{org}/{project}/{repo}`.
fn azure_repo(url: &str) -> Option<CiServer> {
    let (host, path) = host_and_path(url)?;
    let host = host.to_ascii_lowercase();
    let parts: Vec<String> = path.trim_matches('/').split('/').map(decode_segment).collect();
    if parts.iter().any(String::is_empty) {
        return None;
    }
    let azure = |host: &str, org: &str, project: &str, repo: &str| {
        let repo = repo.strip_suffix(".git").unwrap_or(repo);
        Some(CiServer::AzureDevOps { host: host.to_string(), org: org.to_string(), project: project.to_string(), repo: repo.to_string() })
    };
    match host.as_str() {
        "dev.azure.com" => match parts.as_slice() {
            [org, project, git, repo] if git == "_git" => azure(&host, org, project, repo),
            _ => None,
        },
        "ssh.dev.azure.com" | "vs-ssh.visualstudio.com" => match parts.as_slice() {
            [v3, org, project, repo] if v3 == "v3" => {
                let api = if host == "ssh.dev.azure.com" { String::from("dev.azure.com") } else { format!("{}.visualstudio.com", org.to_ascii_lowercase()) };
                azure(&api, org, project, repo)
            }
            _ => None,
        },
        _ => {
            let org = host.strip_suffix(".visualstudio.com").filter(|org| !org.is_empty() && !org.contains('.'))?;
            match parts.as_slice() {
                [collection, project, git, repo] if collection.eq_ignore_ascii_case("DefaultCollection") && git == "_git" => azure(&host, org, project, repo),
                [project, git, repo] if git == "_git" => azure(&host, org, project, repo),
                _ => None,
            }
        }
    }
}

/// gitlab.com, or a self-hosted server named like gitlab.example.com. Other self-hosted names cannot be told
/// apart from any other Git server by their URL.
fn is_gitlab_host(host: &str) -> bool {
    host == "gitlab.com" || host == "www.gitlab.com" || host.starts_with("gitlab.")
}

/// The host and the path after it, from an https or ssh remote URL, leaving out any user or token.
fn host_and_path(url: &str) -> Option<(String, String)> {
    let url = url.trim();
    if let Some(rest) = url.split_once("://").map(|(_, rest)| rest) {
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next()?;
        let host = host.split(':').next()?;
        return Some((host.to_string(), path.to_string()));
    }
    // The scp-like form, as in git@github.com:owner/repo.git
    let (authority, path) = url.split_once(':')?;
    let host = authority.rsplit('@').next()?;
    if host.is_empty() || host.contains('/') {
        return None;
    }
    Some((host.to_string(), path.to_string()))
}

/// GitHub Actions runs for one commit, combined: running while any run is unfinished, then failed when any
/// failed, then passed when any passed.
fn summarize_github_runs(body: &Value) -> Option<CiStatus> {
    let runs = body.get("workflow_runs")?.as_array()?;
    let field = |run: &Value, name: &str| {
        run.get(name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let status = |state: CiState, run: &Value| CiStatus {
        state,
        service: String::from("GitHub Actions"),
        url: field(run, "html_url"),
    };
    if let Some(run) = runs.iter().find(|run| field(run, "status") != "completed") {
        return Some(status(CiState::Running, run));
    }
    let failed = ["failure", "timed_out", "startup_failure", "action_required"];
    if let Some(run) = runs
        .iter()
        .find(|run| failed.contains(&field(run, "conclusion").as_str()))
    {
        return Some(status(CiState::Failure, run));
    }
    runs.iter()
        .find(|run| field(run, "conclusion") == "success")
        .map(|run| status(CiState::Success, run))
}

/// Azure Pipelines builds of one repository's commit, combined as GitHub's runs are. Only the newest build of each
/// pipeline counts, since a build queued again replaces the old one, and canceled builds neither pass nor fail.
fn summarize_azure_builds(body: &Value, repo: &str, sha: &str) -> Option<CiStatus> {
    let text = |build: &Value, path: &str| build.pointer(path).and_then(Value::as_str).unwrap_or("").to_string();
    let mut seen = Vec::new();
    // Builds come newest first (queueTimeDescending).
    let builds: Vec<&Value> = body
        .get("value")?
        .as_array()?
        .iter()
        .filter(|build| text(build, "/sourceVersion").eq_ignore_ascii_case(sha) && text(build, "/repository/name").eq_ignore_ascii_case(repo))
        .filter(|build| {
            let definition = build.pointer("/definition/id").map(Value::to_string).unwrap_or_default();
            if seen.contains(&definition) {
                return false;
            }
            seen.push(definition);
            true
        })
        .collect();
    let status = |state: CiState, build: &Value| CiStatus { state, service: String::from("Azure Pipelines"), url: text(build, "/_links/web/href") };
    if let Some(build) = builds.iter().find(|build| !matches!(text(build, "/status").as_str(), "completed" | "cancelling")) {
        return Some(status(CiState::Running, build));
    }
    if let Some(build) = builds.iter().find(|build| text(build, "/result") == "failed") {
        return Some(status(CiState::Failure, build));
    }
    builds.iter().find(|build| matches!(text(build, "/result").as_str(), "succeeded" | "partiallySucceeded")).map(|build| status(CiState::Success, build))
}

/// GitLab pipelines for one commit, combined the same way as GitHub's runs. Only the newest pipeline for each
/// ref counts, since a pipeline that is run again replaces the old one, as on GitLab's own commit page.
/// Pipelines GitLab Duo runs for itself, on refs under refs/workloads/, are not about the push and are left out.
fn summarize_gitlab_pipelines(body: &Value) -> Option<CiStatus> {
    let mut pipelines: Vec<&Value> = body.as_array()?.iter().collect();
    let id = |pipeline: &Value| pipeline.get("id").and_then(Value::as_u64).unwrap_or(0);
    let field = |pipeline: &Value, name: &str| {
        pipeline
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    pipelines.sort_by_key(|pipeline| std::cmp::Reverse(id(pipeline)));
    let mut refs = Vec::new();
    pipelines.retain(|pipeline| {
        let name = field(pipeline, "ref");
        if name.starts_with("refs/workloads/") || refs.contains(&name) {
            return false;
        }
        refs.push(name);
        true
    });
    let status = |state: CiState, pipeline: &Value| CiStatus {
        state,
        service: String::from("GitLab CI/CD"),
        url: field(pipeline, "web_url"),
    };
    let find = |states: &[&str]| {
        pipelines
            .iter()
            .find(|pipeline| states.contains(&field(pipeline, "status").as_str()))
            .copied()
    };
    // canceled, skipped, and manual (waiting for someone to start a job) neither pass nor fail.
    let running = [
        "created",
        "waiting_for_resource",
        "preparing",
        "pending",
        "running",
        "scheduled",
    ];
    if let Some(pipeline) = find(&running) {
        return Some(status(CiState::Running, pipeline));
    }
    if let Some(pipeline) = find(&["failed"]) {
        return Some(status(CiState::Failure, pipeline));
    }
    find(&["success"]).map(|pipeline| status(CiState::Success, pipeline))
}

/// Reads a JSON response through `os`. A token (`authorization`, the header's whole value) the server refuses is
/// dropped and the request made again, since the token may be for another server and a public repo needs none.
async fn get_json(
    os: &dyn Os,
    url: &str,
    headers: &[(&str, &str)],
    token: Option<String>,
) -> Option<Value> {
    let request = |token: Option<&str>| {
        let mut headers: Vec<(String, String)> = headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        if let Some(token) = token {
            headers.push((String::from("Authorization"), token.to_string()));
        }
        os.http_get(crate::os::HttpGet {
            url: url.to_string(),
            headers,
            most: RESPONSE_MOST,
            // (A token rides on these: never over plain http, not even where a server sends the request on to)
            https_only: true,
            timeout: Duration::from_secs(15),
        })
    };
    let mut response = request(token.as_deref()).await.ok()?;
    if token.is_some() && response.status == 401 {
        response = request(None).await.ok()?;
    }
    if !response.is_success() {
        return None;
    }
    serde_json::from_slice(&response.body).ok()
}

/// The most a CI server's answer may be.
const RESPONSE_MOST: usize = 8 * 1024 * 1024;

/// How long to wait before asking again about a commit whose runs are unfinished or not started yet.
/// Finished results do not change, so they are kept.
const RECHECK: Duration = Duration::from_secs(60);
const CACHE_LIMIT: usize = 500;

/// How long to wait before asking again about a commit still without runs once `SOON` has passed: most such
/// repositories have no CI at all (2026-12-22: each was asked about every minute for as long as the app ran).
const RECHECK_NONE: Duration = Duration::from_secs(15 * 60);
const SOON: Duration = Duration::from_secs(10 * 60);

/// What a CI server said of a commit: when it was asked first and last, whether with a token, and its answer.
struct Asked {
    first: Instant,
    last: Instant,
    with_token: bool,
    status: Option<CiStatus>,
}

/// Each commit's result, by server, repo, and commit.
type CiCache = HashMap<String, Asked>;
static CACHE: LazyLock<Mutex<CiCache>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Whether a result found `age` ago still stands, its commit first asked about `known` before that.
fn is_fresh(status: &Option<CiStatus>, age: Duration, known: Duration) -> bool {
    match status {
        None if known >= SOON => age < RECHECK_NONE,
        Some(CiStatus {
            state: CiState::Success | CiState::Failure,
            ..
        }) => true,
        _ => age < RECHECK,
    }
}

async fn cached_status(
    os: &dyn Os,
    server: &CiServer,
    sha: &str,
    token: Option<String>,
) -> Option<CiStatus> {
    let key = format!("{}@{}", server.key(), sha);
    let with_token = token.is_some();
    let mut first = Instant::now();
    if let Ok(cache) = CACHE.lock()
        && let Some(asked) = cache.get(&key)
        // (A token given since can show runs that couldn't be seen without it)
        && asked.with_token == with_token
    {
        if is_fresh(&asked.status, asked.last.elapsed(), asked.last - asked.first) {
            return asked.status.clone();
        }
        first = asked.first;
    }
    let status = server.fetch(os, sha, token).await;
    if let Ok(mut cache) = CACHE.lock() {
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(key, Asked { first, last: Instant::now(), with_token, status: status.clone() });
    }
    status
}

/// The server for a repo's origin, and the commit its branch last pushed: the tip of the branch it tracks.
fn pushed_commit(path: &Path) -> Option<(CiServer, String)> {
    let repository = crate::common::open_repo(path).ok()?;
    let remote = repository.find_remote("origin").ok()?;
    let server = CiServer::from_remote_url(remote.url().ok()?)?;
    let head = repository.head().ok()?;
    if !head.is_branch() {
        return None;
    }
    let branch = repository
        .find_branch(head.shorthand().ok()?, git2::BranchType::Local)
        .ok()?;
    let sha = branch.upstream().ok()?.get().target()?.to_string();
    Some((server, sha))
}

async fn repo_ci_status(
    os: Arc<dyn Os>,
    root: PathBuf,
    repo: String,
    token: impl Fn() -> Option<Pat>,
) -> Option<CiStatus> {
    let found = task::spawn_blocking(move || pushed_commit(&root.join(repo)))
        .await
        .ok()??;
    // The token goes only to the server it is for: a repo's remote can name any server, gitlab.anything included.
    let token = token().and_then(|pat| pat.for_host(found.0.host()));
    cached_status(os.as_ref(), &found.0, &found.1, token).await
}

/// What GitHub says of the commit the repo at `root` last pushed, for the end-to-end tests (`crate::e2e`).
#[cfg(feature = "e2e")]
pub(crate) async fn pushed_ci_for_e2e(root: &Path) -> Result<(String, Option<String>), String> {
    let (server, sha) = pushed_commit(root).ok_or("The repo doesn't track a branch on GitHub, GitLab or Azure DevOps.")?;
    let status = server.fetch(crate::os::process().as_ref(), &sha, None).await;
    Ok((format!("{} @ {}", server.key(), sha), status.map(|status| format!("{:?}", status.state))))
}

/// What gitlab.com says of the newest commit on a public project's default branch, for the end-to-end tests.
#[cfg(feature = "e2e")]
pub(crate) async fn public_gitlab_for_e2e() -> Result<Option<String>, String> {
    let os = crate::os::process();
    let server = CiServer::from_remote_url("https://gitlab.com/gitlab-org/gitlab-runner.git").ok_or("Not a GitLab project.")?;
    let commit = get_json(
        os.as_ref(),
        "https://gitlab.com/api/v4/projects/gitlab-org%2Fgitlab-runner/repository/commits/main",
        &[],
        None,
    )
    .await
    .ok_or("gitlab.com didn't answer.")?;
    let sha = commit["id"].as_str().ok_or("gitlab.com named no commit.")?;
    Ok(server.fetch(os.as_ref(), sha, None).await.map(|status| format!("{:?}", status.state)))
}

/// The CI result for each saved project's selected repo, by project path. Projects with no result are left out.
pub(crate) async fn get_project_ci_status(
    current_repo: Option<String>,
    app_handle: AppCtx,
    state: &CurrentProject,
    projects: &SharedProjects,
) -> Result<HashMap<String, CiStatus>, String> {
    if let Some(shown) = app_handle.try_state::<CiShown>().and_then(|s| s.0.lock().ok().and_then(|s| s.clone())) {
        return Ok(shown);
    }
    let known = projects
        .lock()
        .map_err(|err| format!("State failure: {}", err))?
        .clone();
    let (current_path, current_selected) = {
        let current = state
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        (
            current.path.replace('\\', "/"),
            selected_repo(&current.data),
        )
    };
    let mut checks = tokio::task::JoinSet::new();
    let limit = Arc::new(tokio::sync::Semaphore::new(AT_ONCE));
    for project in known {
        let path = project.path.replace('\\', "/");
        let other = other_project_values(&app_handle, &state, Some(&path)).await?;
        let selected = if path == current_path {
            current_repo.clone().or_else(|| current_selected.clone())
        } else {
            other.as_deref().and_then(selected_repo)
        };
        let token = credentials_for(app_handle.clone(), other);
        let limit = limit.clone();
        let os = crate::os::of(&app_handle);
        // Projects are asked about a few at a time: one after another, the list waited for all of them in turn.
        checks.spawn(async move {
            let _turn = limit.acquire_owned().await.ok()?;
            let root = PathBuf::from(&path);
            let repos = {
                let root = root.clone();
                task::spawn_blocking(move || find_git_repos(&root))
                    .await
                    .ok()?
            };
            // As the Git Controller does: the selected repo, or the first when none is chosen or it is gone.
            let repo = selected
                .filter(|selected| repos.contains(selected))
                .or_else(|| repos.first().cloned())?;
            let status = repo_ci_status(os, root, repo, token).await?;
            Some((project.path, status))
        });
    }
    let mut statuses = HashMap::new();
    while let Some(done) = checks.join_next().await {
        if let Ok(Some((path, status))) = done {
            // (Sent as each is found, so the first show without waiting for the slowest server)
            crate::events::send(&app_handle, PROJECT_CI_STATUS, serde_json::json!({ "path": path, "status": status }));
            statuses.insert(path, status);
        }
    }
    Ok(statuses)
}

/// The event sent with each project's CI result as `get_project_ci_status` finds it: `{path, status}`.
pub const PROJECT_CI_STATUS: &str = "project-ci-status";

/// How many projects or repos are asked about at once.
const AT_ONCE: usize = 4;

/// The CI result for each repo in the open project, by repo. Repos with no result are left out.
pub(crate) async fn get_git_repo_ci_status(
    app_handle: AppCtx,
    state: &CurrentProject,
) -> Result<HashMap<String, CiStatus>, String> {
    if let Some(shown) = app_handle.try_state::<CiShown>().and_then(|s| s.0.lock().ok().and_then(|s| s.clone())) {
        return Ok(shown.into_iter().filter_map(|(key, status)| key.strip_prefix("repo:").map(|repo| (repo.to_string(), status))).collect());
    }
    let root = {
        let current = state
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        if current.path.is_empty() {
            return Err(String::from("Project not loaded."));
        }
        PathBuf::from(&current.path)
    };
    repos_ci_status(app_handle, root, None).await
}

/// The CI result for each repo in the project at `root`, by repo, with the open project's token (`other` None) or,
/// for a saved project not open, its saved values' (`other`), else the global one. Repos with no result are left out.
pub(crate) async fn repos_ci_status(
    app_handle: AppCtx,
    root: PathBuf,
    other: Option<Arc<HashMap<String, Value>>>,
) -> Result<HashMap<String, CiStatus>, String> {
    if let Some(shown) = app_handle.try_state::<CiShown>().and_then(|s| s.0.lock().ok().and_then(|s| s.clone())) {
        return Ok(shown.into_iter().filter_map(|(key, status)| key.strip_prefix("repo:").map(|repo| (repo.to_string(), status))).collect());
    }
    let repos = {
        let root = root.clone();
        task::spawn_blocking(move || find_git_repos(&root))
            .await
            .map_err(|err| format!("{}", err))?
    };
    let mut checks = tokio::task::JoinSet::new();
    let limit = Arc::new(tokio::sync::Semaphore::new(AT_ONCE));
    for repo in repos {
        let token = credentials_for(app_handle.clone(), other.clone());
        let (root, limit) = (root.clone(), limit.clone());
        let os = crate::os::of(&app_handle);
        checks.spawn(async move {
            let _turn = limit.acquire_owned().await.ok()?;
            let status = repo_ci_status(os, root, repo.clone(), token).await?;
            Some((repo, status))
        });
    }
    let mut statuses = HashMap::new();
    while let Some(done) = checks.join_next().await {
        if let Ok(Some((repo, status))) = done {
            statuses.insert(repo, status);
        }
    }
    Ok(statuses)
}

#[cfg(test)]
mod tests {
    use super::*;
    use git2::Repository;

    /// Results given for a recording are what every project's CI reads as, and no server is asked (the project's
    /// remote is GitHub's, which would otherwise be).
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn ci_results_shown_for_a_recording_are_given_without_asking_a_server() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        let repo = dir.path().join("shop");
        let repo_git = git2::Repository::init(&repo).unwrap();
        repo_git.remote("origin", "https://github.com/acme/shop.git").unwrap();
        let path = repo.to_string_lossy().replace('\\', "/");
        app.state::<SharedProjects>().lock().unwrap().push(crate::datatypes::Project::new("Shop", &path));
        show_ci(app.state(), serde_json::json!({
            path.clone(): { "state": "failure", "service": "GitHub Actions", "url": "https://github.com/acme/shop/actions" },
            "repo:packages/api": { "state": "running", "service": "GitHub Actions", "url": "https://github.com/acme/api/actions" },
        }))
        .unwrap();
        let shown = get_project_ci_status(None, app.clone(), app.state(), app.state()).await.unwrap();
        assert_eq!(shown[&path], CiStatus { state: CiState::Failure, service: String::from("GitHub Actions"), url: String::from("https://github.com/acme/shop/actions") });
        // The open project's repos get theirs
        let repos = get_git_repo_ci_status(app.clone(), app.state()).await.unwrap();
        assert_eq!(repos.keys().collect::<Vec<_>>(), ["packages/api"]);
        assert_eq!(repos["packages/api"].state, CiState::Running);
    }
    use serde_json::json;

    fn github(owner: &str, repo: &str) -> Option<CiServer> {
        Some(CiServer::GitHub {
            owner: owner.into(),
            repo: repo.into(),
        })
    }

    #[test]
    fn github_remotes_are_found_in_every_url_form() {
        for url in [
            "https://github.com/StoicDreams/TaskProxyApp.git",
            "https://github.com/StoicDreams/TaskProxyApp",
            "https://github.com/StoicDreams/TaskProxyApp/",
            "https://user:token@github.com/StoicDreams/TaskProxyApp.git",
            "git@github.com:StoicDreams/TaskProxyApp.git",
            "ssh://git@github.com/StoicDreams/TaskProxyApp.git",
            "ssh://git@github.com:22/StoicDreams/TaskProxyApp",
            "https://GitHub.com/StoicDreams/TaskProxyApp",
        ] {
            assert_eq!(
                CiServer::from_remote_url(url),
                github("StoicDreams", "TaskProxyApp"),
                "{}",
                url
            );
        }
    }

    fn gitlab(host: &str, path: &str) -> Option<CiServer> {
        Some(CiServer::GitLab {
            host: host.into(),
            path: path.into(),
        })
    }

    #[test]
    fn gitlab_remotes_are_found_with_subgroups_and_self_hosted_servers() {
        for (url, expected) in [
            (
                "https://gitlab.com/group/project.git",
                gitlab("gitlab.com", "group/project"),
            ),
            (
                "git@gitlab.com:group/sub/project.git",
                gitlab("gitlab.com", "group/sub/project"),
            ),
            (
                "https://oauth2:token@GitLab.com/group/sub/deeper/project",
                gitlab("gitlab.com", "group/sub/deeper/project"),
            ),
            (
                "ssh://git@gitlab.example.com:2222/team/app.git",
                gitlab("gitlab.example.com", "team/app"),
            ),
        ] {
            assert_eq!(CiServer::from_remote_url(url), expected, "{}", url);
        }
    }

    fn azure(host: &str, org: &str, project: &str, repo: &str) -> Option<CiServer> {
        Some(CiServer::AzureDevOps { host: host.into(), org: org.into(), project: project.into(), repo: repo.into() })
    }

    #[test]
    fn azure_repos_remotes_are_found_in_every_form_azure_devops_gives() {
        for (url, expected) in [
            ("https://dev.azure.com/acme/Shop/_git/web", azure("dev.azure.com", "acme", "Shop", "web")),
            ("https://acme@dev.azure.com/acme/My%20Project/_git/web.git", azure("dev.azure.com", "acme", "My Project", "web")),
            ("git@ssh.dev.azure.com:v3/acme/Shop/web", azure("dev.azure.com", "acme", "Shop", "web")),
            ("https://acme.visualstudio.com/Shop/_git/web", azure("acme.visualstudio.com", "acme", "Shop", "web")),
            ("https://acme.visualstudio.com/DefaultCollection/Shop/_git/web", azure("acme.visualstudio.com", "acme", "Shop", "web")),
            ("acme@vs-ssh.visualstudio.com:v3/acme/Shop/web", azure("acme.visualstudio.com", "acme", "Shop", "web")),
            ("https://dev.azure.com/acme/Shop", None),
            ("https://dev.azure.com/acme/Shop/_git/", None),
            ("https://visualstudio.com/Shop/_git/web", None),
            ("https://evil.example.com.visualstudio.com/Shop/_git/web", None),
        ] {
            assert_eq!(CiServer::from_remote_url(url), expected, "{}", url);
        }
    }

    #[test]
    fn azure_builds_of_the_commit_combine_with_the_newest_of_each_pipeline() {
        let build = |definition: u64, repo: &str, sha: &str, status: &str, result: &str| {
            json!({ "definition": { "id": definition }, "repository": { "name": repo }, "sourceVersion": sha, "status": status, "result": result, "_links": { "web": { "href": format!("build/{definition}/{status}/{result}") } } })
        };
        let state = |builds: Vec<Value>| summarize_azure_builds(&json!({ "value": builds }), "web", "abc").map(|s| (s.state, s.url));
        // Newest first: pipeline 1 failed, then passed when queued again; only the newer one counts.
        assert_eq!(state(vec![build(1, "web", "abc", "completed", "succeeded"), build(1, "web", "abc", "completed", "failed")]), Some((CiState::Success, String::from("build/1/completed/succeeded"))));
        assert_eq!(state(vec![build(2, "web", "abc", "inProgress", "none"), build(1, "web", "abc", "completed", "failed")]).unwrap().0, CiState::Running);
        assert_eq!(state(vec![build(2, "web", "abc", "completed", "partiallySucceeded"), build(1, "web", "abc", "completed", "failed")]).unwrap().0, CiState::Failure);
        // Another repository's or commit's builds, and canceled ones, say nothing.
        assert_eq!(state(vec![build(1, "api", "abc", "completed", "failed"), build(2, "web", "def", "completed", "failed"), build(3, "web", "abc", "completed", "canceled")]), None);
    }

    #[test]
    fn other_servers_and_odd_paths_have_no_ci_server() {
        for url in [
            "https://bitbucket.org/team/project.git",
            "https://git.example.com/team/project.git",
            "https://mygitlab.example.com/team/project.git",
            "https://gitlab.com/group",
            "https://gitlab.com/group//project",
            "https://github.com/StoicDreams",
            "https://github.com/a/b/c",
            "/home/me/upstream",
            "C:/repos/upstream",
            "",
        ] {
            assert_eq!(CiServer::from_remote_url(url), None, "{}", url);
        }
    }

    fn runs(list: &[(&str, &str)]) -> Value {
        let runs: Vec<Value> = list
            .iter()
            .enumerate()
            .map(|(index, (status, conclusion))| {
                json!({ "status": status, "conclusion": conclusion, "html_url": format!("run/{}", index) })
            })
            .collect();
        json!({ "total_count": runs.len(), "workflow_runs": runs })
    }

    fn state(list: &[(&str, &str)]) -> Option<(CiState, String)> {
        summarize_github_runs(&runs(list)).map(|status| (status.state, status.url))
    }

    #[test]
    fn github_runs_combine_into_one_result() {
        assert_eq!(state(&[]), None);
        assert_eq!(
            state(&[("completed", "success"), ("in_progress", "")]),
            Some((CiState::Running, "run/1".into()))
        );
        assert_eq!(
            state(&[("queued", ""), ("completed", "failure")]),
            Some((CiState::Running, "run/0".into()))
        );
        assert_eq!(
            state(&[("completed", "success"), ("completed", "failure")]),
            Some((CiState::Failure, "run/1".into()))
        );
        assert_eq!(
            state(&[("completed", "timed_out")]).map(|found| found.0),
            Some(CiState::Failure)
        );
        assert_eq!(
            state(&[("completed", "skipped"), ("completed", "success")]),
            Some((CiState::Success, "run/1".into()))
        );
        assert_eq!(state(&[("completed", "cancelled")]), None);
        assert_eq!(
            summarize_github_runs(&json!({ "message": "Not Found" })),
            None
        );
    }

    fn gitlab_state(list: &[(u64, &str, &str)]) -> Option<(CiState, String)> {
        let pipelines: Vec<Value> = list
            .iter()
            .map(|(id, reference, status)| {
                json!({ "id": id, "ref": reference, "status": status, "web_url": format!("pipeline/{}", id) })
            })
            .collect();
        summarize_gitlab_pipelines(&json!(pipelines)).map(|status| (status.state, status.url))
    }

    #[test]
    fn gitlab_pipelines_combine_into_one_result() {
        assert_eq!(gitlab_state(&[]), None);
        assert_eq!(
            gitlab_state(&[(1, "main", "success"), (2, "dev", "pending")]),
            Some((CiState::Running, "pipeline/2".into()))
        );
        assert_eq!(
            gitlab_state(&[(1, "main", "success"), (2, "dev", "failed")]),
            Some((CiState::Failure, "pipeline/2".into()))
        );
        // A newer pipeline on the same ref replaces the failed one, whatever order they come in.
        assert_eq!(
            gitlab_state(&[(5, "main", "success"), (3, "main", "failed")]),
            Some((CiState::Success, "pipeline/5".into()))
        );
        assert_eq!(
            gitlab_state(&[(3, "main", "success"), (5, "main", "failed")]),
            Some((CiState::Failure, "pipeline/5".into()))
        );
        assert_eq!(
            gitlab_state(&[(1, "main", "success"), (2, "refs/workloads/0f5e", "failed")]),
            Some((CiState::Success, "pipeline/1".into()))
        );
        assert_eq!(gitlab_state(&[(1, "main", "canceled")]), None);
        assert_eq!(gitlab_state(&[(1, "main", "manual")]), None);
        assert_eq!(
            summarize_gitlab_pipelines(&json!({ "message": "404 Project Not Found" })),
            None
        );
    }

    #[test]
    fn finished_results_are_kept_and_others_checked_again() {
        let status = |state| {
            Some(CiStatus {
                state,
                service: String::new(),
                url: String::new(),
            })
        };
        let long = RECHECK * 10;
        assert!(is_fresh(&status(CiState::Success), long, long));
        assert!(is_fresh(&status(CiState::Failure), long, long));
        assert!(!is_fresh(&status(CiState::Running), long, long));
        assert!(!is_fresh(&None, long, Duration::ZERO));
        assert!(is_fresh(&None, Duration::from_secs(1), Duration::ZERO));
        // (Runs start soon after a push: a commit without any for a while is asked about less often, not never)
        let minutes = |n: u64| Duration::from_secs(n * 60);
        assert!(!is_fresh(&None, minutes(2), minutes(5)));
        assert!(is_fresh(&None, minutes(2), minutes(11)));
        assert!(!is_fresh(&None, minutes(16), minutes(11)));
    }

    fn commit_file(repo: &Repository, name: &str, text: &str) -> git2::Oid {
        std::fs::write(repo.workdir().unwrap().join(name), text).unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(name)).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let signature = git2::Signature::now("Test", "test@example.com").unwrap();
        let parent = repo.head().ok().and_then(|head| head.peel_to_commit().ok());
        let parents: Vec<&git2::Commit> = parent.iter().collect();
        repo.commit(
            Some("HEAD"),
            &signature,
            &signature,
            "commit",
            &tree,
            &parents,
        )
        .unwrap()
    }

    #[test]
    fn the_pushed_commit_is_the_tracked_branch_not_local_commits() {
        let dir = tempfile::tempdir().unwrap();
        let upstream = Repository::init(dir.path().join("upstream")).unwrap();
        let pushed = commit_file(&upstream, "a.txt", "one\n");
        let local_path = dir.path().join("local");
        let local =
            Repository::clone(dir.path().join("upstream").to_str().unwrap(), &local_path).unwrap();
        // A local path is not a CI server, so nothing is found until origin points at GitHub.
        assert_eq!(pushed_commit(&local_path), None);
        local
            .remote_set_url("origin", "https://github.com/owner/name.git")
            .unwrap();
        commit_file(&local, "b.txt", "not pushed\n");
        assert_eq!(
            pushed_commit(&local_path),
            Some((github("owner", "name").unwrap(), pushed.to_string()))
        );
    }
}

#[cfg(test)]
mod played_server_tests {
    use super::*;

    #[tokio::test]
    async fn githubs_runs_are_asked_with_the_token_and_again_without_one_it_refuses() {
        let played = crate::os::Played::new();
        let server = CiServer::from_remote_url("https://github.com/owner/name.git").unwrap();
        let url = "https://api.github.com/repos/owner/name/actions/runs?head_sha=abc123&per_page=100";
        played.answer(url, 401, "");
        assert_eq!(server.fetch(&played, "abc123", Some(String::from("secret"))).await, None);
        let asked = played.asked();
        assert_eq!(asked.len(), 2, "asked again without the token");
        assert!(asked[0].headers.contains(&(String::from("Authorization"), String::from("Bearer secret"))));
        assert!(asked[1].headers.iter().all(|(name, _)| name != "Authorization"));
        assert!(asked[0].headers.contains(&(String::from("X-GitHub-Api-Version"), String::from("2022-11-28"))));
        let runs = serde_json::json!({ "workflow_runs": [
            { "status": "completed", "conclusion": "success", "html_url": "https://github.com/owner/name/actions/runs/1" }
        ] });
        played.answer(url, 200, runs.to_string());
        let status = server.fetch(&played, "abc123", None).await.unwrap();
        assert_eq!(status.state, CiState::Success);
    }

    /// Every CI server is asked over https only, with or without a token, so one never travels over plain http.
    #[tokio::test]
    async fn ci_servers_are_asked_over_https_only() {
        let played = crate::os::Played::new();
        for remote in ["https://github.com/acme/shop.git", "http://gitlab.example.com/group/shop.git", "https://dev.azure.com/acme/Shop/_git/shop"] {
            let server = CiServer::from_remote_url(remote).unwrap();
            assert_eq!(server.fetch(&played, "abc123", Some(String::from("secret"))).await, None);
        }
        let asked = played.asked();
        assert!(asked.len() >= 3, "{}", asked.len());
        assert!(asked.iter().all(|asked| asked.https_only && asked.url.starts_with("https://")), "{:?}", asked.iter().map(|a| &a.url).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn gitlabs_pipelines_are_asked_of_its_own_host() {
        let played = crate::os::Played::new();
        let server = CiServer::from_remote_url("https://gitlab.example.com/group/sub/app.git").unwrap();
        let url = "https://gitlab.example.com/api/v4/projects/group%2Fsub%2Fapp/pipelines?sha=abc123&per_page=100";
        played.answer(url, 200, r#"[{"status":"failed","web_url":"https://gitlab.example.com/p/1"}]"#);
        let status = server.fetch(&played, "abc123", None).await.unwrap();
        assert_eq!(status.state, CiState::Failure);
        assert_eq!(played.asked()[0].url, url);
    }

    #[tokio::test]
    async fn azure_builds_are_asked_with_the_token_as_basic_of_the_organizations_own_host() {
        let played = crate::os::Played::new();
        let server = CiServer::from_remote_url("https://dev.azure.com/acme/My%20Project/_git/web").unwrap();
        let url = "https://dev.azure.com/acme/My%20Project/_apis/build/builds?api-version=7.1&queryOrder=queueTimeDescending&$top=100";
        let builds = serde_json::json!({ "value": [{ "definition": { "id": 4 }, "repository": { "name": "web" }, "sourceVersion": "abc123", "status": "completed", "result": "failed", "_links": { "web": { "href": "https://dev.azure.com/acme/b/4" } } }] });
        played.answer(url, 200, builds.to_string());
        let status = server.fetch(&played, "abc123", Some(String::from("secret"))).await.unwrap();
        assert_eq!((status.state, status.service.as_str()), (CiState::Failure, "Azure Pipelines"));
        // ":secret" in base64
        assert!(played.asked()[0].headers.contains(&(String::from("Authorization"), String::from("Basic OnNlY3JldA=="))));
        assert_eq!(server.host(), "dev.azure.com", "a token is sent only when it is for this host");
        let own = CiServer::from_remote_url("https://acme.visualstudio.com/Shop/_git/web").unwrap();
        let url = "https://acme.visualstudio.com/Shop/_apis/build/builds?api-version=7.1&queryOrder=queueTimeDescending&$top=100";
        played.answer(url, 200, r#"{"value":[]}"#);
        assert_eq!(own.fetch(&played, "abc123", None).await, None);
        assert_eq!(played.asked().last().unwrap().url, url);
    }
}
