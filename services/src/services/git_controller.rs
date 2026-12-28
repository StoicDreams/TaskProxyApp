use crate::prelude::*;
use git2::{Cred, FetchOptions, PushOptions, RemoteCallbacks, Repository};

const CREDENTIALS_ERROR: &str = "Credentials Missing/Invalid";
/// A server's 404 for a repo, in words: GitHub answers so for a private repo the token can't see, as if it weren't there.
/// The window opens the Auth tab for it, by its first words.
const NO_ACCESS_ERROR: &str = "The Git token can't see this repo, or the repo has moved. Git uses the project's own token, or the global one when it has none: another project's token, or a plugin's, isn't used. In the Git Controller's Auth tab, use another project's token here too, or save one with access to this repo at Project Level.";
const CONNECTION_LOST_ERROR: &str = "The connection to the Git server was lost before it finished. Your commits are safe on this computer: try again, and check your network if it keeps happening.";
const LOCAL_CHANGES_ERROR: &str =
    "Local changes would be overwritten. Commit or stash them first, then try again.";

/// The folder of a repo in the open project. Other services, such as AI drafts, use it too.
pub(crate) fn get_repo_path(state: &&CurrentProject, repo: &str) -> Result<PathBuf, String> {
    let project_state = state
        .lock()
        .map_err(|err| format!("State failure: {}", err))?;
    if project_state.path.is_empty() {
        return Err(String::from("Project not loaded."));
    }
    repo_in(PathBuf::from(&project_state.path), repo)
}

/// The folder of repo `repo` (from the project's folder; "" is its own) in the project at `root`: inside it once
/// links are followed. A repository can bring a link to a folder anywhere, and a repo named through one would be
/// committed to, reset and cleaned out there, outside the project.
fn repo_in(root: PathBuf, repo: &str) -> Result<PathBuf, String> {
    if repo.is_empty() {
        return Ok(root);
    }
    let path = root.join(safe_relative_path(repo)?);
    ensure_inside_root(&root, &path).map_err(|_| format!("{repo} isn't a folder inside the project."))?;
    Ok(path)
}

/// The root of the project a command is for: the open project, or another saved project the UI names,
/// such as one a commit started in before the user switched away.
fn project_root(current: &str, known: &[Project], wanted: Option<&str>) -> Result<PathBuf, String> {
    let normalize = |path: &str| path.replace('\\', "/");
    let Some(wanted) = wanted.map(normalize) else {
        if current.is_empty() {
            return Err(String::from("Project not loaded."));
        }
        return Ok(PathBuf::from(current));
    };
    if wanted.is_empty() {
        return Err(String::from("Project not loaded."));
    }
    if normalize(current) == wanted
        || known
            .iter()
            .any(|project| normalize(&project.path) == wanted)
    {
        return Ok(PathBuf::from(wanted));
    }
    Err(format!("{} is not one of your projects.", wanted))
}

/// The open project's repo `repo` (from its folder; "" is its root), for a command.
pub(crate) fn repo_path_of(app: &AppCtx, repo: &str) -> Result<PathBuf, String> {
    let state = app.state::<CurrentProject>();
    let projects = app.state::<SharedProjects>();
    get_project_repo_path(&state, &projects, None, repo)
}

fn get_project_repo_path(
    state: &&CurrentProject,
    projects: &&SharedProjects,
    project: Option<&str>,
    repo: &str,
) -> Result<PathBuf, String> {
    if project.is_none() {
        return get_repo_path(state, repo);
    }
    let current = state
        .lock()
        .map_err(|err| format!("State failure: {}", err))?
        .path
        .clone();
    let known = projects
        .lock()
        .map_err(|err| format!("State failure: {}", err))?
        .clone();
    repo_in(project_root(&current, &known, project)?, repo)
}

const PAT_KEYS: [&str; 2] = ["git_pat", "github_pat"];
/// The server a token is for, saved beside it in the same scope. A token with none set is for github.com.
pub(crate) const PAT_HOST_KEY: &str = "git_pat_host";
const DEFAULT_PAT_HOST: &str = "github.com";

/// A Git token, and the one server it may be sent to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pat {
    pub token: String,
    pub host: String,
}

/// A host as compared: lower case, without a `www.` in front.
fn plain_host(host: &str) -> String {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    host.strip_prefix("www.").map(String::from).unwrap_or(host)
}

impl Pat {
    /// The token for a server named `host`, when it is the server the token is for.
    pub(crate) fn for_host(&self, host: &str) -> Option<String> {
        (plain_host(host) == plain_host(&self.host)).then(|| self.token.clone())
    }

    /// The token for a remote at `url`: only over https, and only to the server the token is for. Sending it to any
    /// server that asked would give it to whoever a repo's remote names.
    pub(crate) fn for_url(&self, url: &str) -> Result<String, String> {
        let parsed = reqwest::Url::parse(url)
            .map_err(|_| format!("{} isn't an address a token can be sent to.", url))?;
        let host = parsed.host_str().unwrap_or_default();
        if parsed.scheme() != "https" {
            return Err(format!(
                "The Git token is only sent over https, so it wasn't sent to {}. Use the repo's https address.",
                host
            ));
        }
        self.for_host(host).ok_or_else(|| {
            format!(
                "The Git token is for {}, so it wasn't sent to {}. To use a token there, save one with its server set to {} in the Git Controller's Git Auth tab.",
                self.host, host, host
            )
        })
    }
}

/// The first token saved under one of the token variables, with the server saved for it.
fn token_in(data: &HashMap<String, Value>) -> Option<Pat> {
    let token = PAT_KEYS.iter().find_map(|key| {
        data.get(*key)
            .and_then(|value| value.as_str())
            .filter(|token| !token.is_empty())
            .map(String::from)
    })?;
    let host = data
        .get(PAT_HOST_KEY)
        .and_then(|value| value.as_str())
        .map(plain_host)
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| String::from(DEFAULT_PAT_HOST));
    Some(Pat { token, host })
}

fn global_git_credentials(app_handle: &AppCtx) -> Option<Pat> {
    crate::appdata::get_state_data::<TaskProxyData>(app_handle)
        .ok()
        .and_then(|global| token_in(&global.data))
}

fn get_git_credentials(app_handle: &AppCtx) -> Option<Pat> {
    crate::appdata::get_state_data::<ProjectData>(app_handle)
        .ok()
        .and_then(|project| token_in(&project.data))
        .or_else(|| global_git_credentials(app_handle))
}

/// Saved values of projects that aren't open, by their file (the data folder's, then the project's), with the file's
/// modified time and size they were read at, or why they couldn't be read.
type SavedValues = (
    Option<std::time::SystemTime>,
    u64,
    Result<Arc<HashMap<String, Value>>, String>,
);
static SAVED_VALUES: std::sync::LazyLock<Mutex<HashMap<String, SavedValues>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// A saved project's values, as last saved, or none when they can't be read. Read and decrypted again only once its
/// file has changed: the project list asks for every project's every 30 seconds, and decrypting each one each time
/// was slow with many projects.
pub(crate) async fn saved_project_values(
    app_handle: &AppCtx,
    path: &str,
) -> Option<Arc<HashMap<String, Value>>> {
    app_data_dir(app_handle).ok()?;
    Some(read_saved_project_values(app_handle, path).await.unwrap_or_default())
}

/// A saved project's values, as last saved: none when it has no saved file yet, and an error when its file can't be
/// read, decrypted or parsed (which a check that guards something, such as a protected environment, must not take
/// for "none").
pub(crate) async fn read_saved_project_values(
    app_handle: &AppCtx,
    path: &str,
) -> Result<Arc<HashMap<String, Value>>, String> {
    let file_name = format!("{}.enc", crate::services::projects::project_id(path));
    let file = app_data_dir(app_handle)?.join(&file_name);
    let metadata = fs::metadata(&file).ok();
    let stamp = (
        metadata
            .as_ref()
            .and_then(|metadata| metadata.modified().ok()),
        metadata
            .as_ref()
            .map(|metadata| metadata.len())
            .unwrap_or(0),
    );
    // (By the file, not the project's path alone: another data folder's file for the same project is another's)
    let key = file.to_string_lossy().to_string();
    if let Ok(cache) = SAVED_VALUES.lock()
        && let Some((modified, len, values)) = cache.get(&key)
        && (*modified, *len) == stamp
        && stamp.0.is_some()
    {
        return values.clone();
    }
    let values = get_data_from_local_storage(app_handle, &file_name)
        .await
        .and_then(|bytes| {
            if bytes.is_empty() {
                return Ok(HashMap::new());
            }
            serde_json::from_slice::<HashMap<String, Value>>(&bytes).map_err(|err| err.to_string())
        })
        .map(Arc::new);
    // (Only values read are kept: a file that couldn't be read may be readable at the same time and size later, once
    // its key is entered again or it's restored from aside)
    if let Ok(mut cache) = SAVED_VALUES.lock() {
        if values.is_ok() {
            cache.insert(key, (stamp.0, stamp.1, values.clone()));
        } else {
            cache.remove(&key);
        }
    }
    values
}

/// The saved variable values of the project a command names, when that is not the open project.
pub(crate) async fn other_project_values(
    app_handle: &AppCtx,
    state: &&CurrentProject,
    project: Option<&str>,
) -> Result<Option<Arc<HashMap<String, Value>>>, String> {
    let Some(project) = project.map(|path| path.replace('\\', "/")) else {
        return Ok(None);
    };
    let current = state
        .lock()
        .map_err(|err| format!("State failure: {}", err))?
        .path
        .replace('\\', "/");
    if current == project {
        return Ok(None);
    }
    Ok(Some(
        saved_project_values(app_handle, &project)
            .await
            .unwrap_or_default(),
    ))
}

/// Finds the token for a command: the named project's own token, or the open project's, then the global one.
pub(crate) fn credentials_for(
    app_handle: AppCtx,
    other_project: Option<Arc<HashMap<String, Value>>>,
) -> impl Fn() -> Option<Pat> + Send + 'static {
    move || match &other_project {
        Some(values) => token_in(values).or_else(|| global_git_credentials(&app_handle)),
        None => get_git_credentials(&app_handle),
    }
}

/// The other saved projects with a Git token of their own, as `[{name, path, server}]` (never the token), for the open
/// project to use one: a repo moved to a new project leaves its token behind with the old one (2026-12-21).
pub(crate) async fn git_project_tokens(app_handle: &AppCtx) -> Vec<Value> {
    let open = crate::shell_view::open_project_path(app_handle).unwrap_or_default().replace('\\', "/");
    let mut found = Vec::new();
    for project in crate::shell_view::projects(app_handle) {
        if project.path.replace('\\', "/") == open {
            continue;
        }
        if let Some(pat) = saved_project_values(app_handle, &project.path).await.and_then(|values| token_in(&values)) {
            found.push(serde_json::json!({ "name": project.name, "path": project.path, "server": pat.host }));
        }
    }
    found
}

/// What gives the open project the token (and its server) that saved project `from` has.
pub(crate) async fn token_patch_from(app_handle: &AppCtx, from: &str) -> Result<super::shared_data::DataPatch, String> {
    let known = crate::shell_view::projects(app_handle).into_iter().find(|p| p.path.replace('\\', "/") == from.replace('\\', "/"));
    let known = known.ok_or("That project isn't one of Task Proxy's any more.")?;
    let values = read_saved_project_values(app_handle, &known.path).await?;
    let pat = token_in(&values).ok_or_else(|| format!("{} has no Git token of its own any more.", known.name))?;
    let mut patch = super::shared_data::DataPatch::default();
    patch.set.insert(String::from(PAT_KEYS[0]), Value::String(pat.token));
    patch.set.insert(String::from(PAT_HOST_KEY), Value::String(pat.host));
    Ok(patch)
}

/// Helper to construct Git2 remote callbacks for authentication injections.
fn create_remote_callbacks<'a>(token: impl Fn() -> Option<Pat> + 'a) -> RemoteCallbacks<'a> {
    let mut callbacks = RemoteCallbacks::new();
    // libgit2 asks again when a server rejects a credential, so a second request means it failed.
    let mut already_tried = false;
    callbacks.credentials(move |url, username_from_url, _allowed_types| {
        if already_tried {
            return Err(git2::Error::from_str(CREDENTIALS_ERROR));
        }
        already_tried = true;
        match token() {
            Some(pat) => match pat.for_url(url) {
                Ok(token) => Cred::userpass_plaintext(username_from_url.unwrap_or("git"), &token),
                Err(why) => Err(git2::Error::from_str(&why)),
            },
            None => Err(git2::Error::from_str(CREDENTIALS_ERROR)),
        }
    });
    callbacks
}

/// Errors with this text make the UI ask for a new token.
fn remote_error(err: git2::Error) -> String {
    let message = err.message();
    if err.code() == git2::ErrorCode::Auth
        || message.contains(CREDENTIALS_ERROR)
        || message.contains("authentication replays")
    {
        String::from(CREDENTIALS_ERROR)
    } else if err.class() == git2::ErrorClass::Http && message.contains("status code: 404") {
        String::from(NO_ACCESS_ERROR)
    } else if connection_lost(&err) {
        format!("{CONNECTION_LOST_ERROR} ({message})")
    } else {
        err.to_string()
    }
}

/// Whether the server, or the network, ended the connection partway. OpenSSL has no error of its own to name then, so
/// libgit2 gives its empty one, "error:00000000:lib(0)::reason(0)".
fn connection_lost(err: &git2::Error) -> bool {
    use git2::ErrorClass::{Http, Net, Os, Ssl};
    let message = err.message();
    matches!(err.class(), Http | Net | Os | Ssl)
        && ["lib(0)", "early EOF", "unexpected EOF", "syscall failure", "Broken pipe", "reset by peer"]
            .iter()
            .any(|sign| message.contains(sign))
}

fn checkout_error(err: git2::Error) -> String {
    if err.code() == git2::ErrorCode::Conflict {
        String::from(LOCAL_CHANGES_ERROR)
    } else {
        err.to_string()
    }
}

/// Git itself reads paths as patterns, where `[id].tsx` would also match `i.tsx`.
fn escape_pathspec(path: &str) -> String {
    let mut escaped = String::with_capacity(path.len());
    for c in path.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '\\') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

/// Update the working tree to a commit. Fails without changing anything if that would
/// overwrite uncommitted changes.
fn checkout_commit_safely(repository: &Repository, commit: &git2::Commit) -> Result<(), String> {
    repository
        .checkout_tree(
            commit.as_object(),
            Some(git2::build::CheckoutBuilder::new().safe()),
        )
        .map_err(checkout_error)
}

/// The working tree must be updated first, so a refused checkout leaves the branch where it was.
fn fast_forward(repository: &Repository, refname: &str, target: git2::Oid) -> Result<(), String> {
    let commit = repository.find_commit(target).map_err(|e| e.to_string())?;
    checkout_commit_safely(repository, &commit)?;
    repository
        .find_reference(refname)
        .map_err(|e| e.to_string())?
        .set_target(target, "Fast-Forward")
        .map_err(|e| e.to_string())?;
    repository.set_head(refname).map_err(|e| e.to_string())
}

/// Merge into HEAD and commit the result. Uncommitted changes are never overwritten.
fn merge_and_commit(
    repository: &Repository,
    their_commit: &git2::AnnotatedCommit,
    message: &str,
    conflict_message: &str,
) -> Result<(), String> {
    let mut checkout = git2::build::CheckoutBuilder::new();
    checkout.safe().allow_conflicts(true);
    repository
        .merge(&[their_commit], None, Some(&mut checkout))
        .map_err(checkout_error)?;
    let mut index = repository.index().map_err(|e| e.to_string())?;
    if index.has_conflicts() {
        return Err(conflict_message.to_string());
    }
    let oid = index.write_tree().map_err(|e| e.to_string())?;
    let tree = repository.find_tree(oid).map_err(|e| e.to_string())?;
    let signature = repository
        .signature()
        .or_else(|_| git2::Signature::now("Task Proxy User", "user@taskproxy.local"))
        .map_err(|e| e.to_string())?;
    let head_commit = repository
        .head()
        .map_err(|e| e.to_string())?
        .peel_to_commit()
        .map_err(|e| e.to_string())?;
    let their_commit = repository
        .find_commit(their_commit.id())
        .map_err(|e| e.to_string())?;
    repository
        .commit(
            Some("HEAD"),
            &signature,
            &signature,
            message,
            &tree,
            &[&head_commit, &their_commit],
        )
        .map_err(|e| e.to_string())?;
    repository.cleanup_state().map_err(|e| e.to_string())
}

/// The remote and the branch on it that a local branch tracks, as Git's config says: `branch.<name>.remote` and
/// `branch.<name>.merge`. None when it tracks nothing.
fn upstream_of(repository: &Repository, branch_name: &str) -> Option<(String, String)> {
    let refname = format!("refs/heads/{}", branch_name);
    let remote = repository
        .branch_upstream_remote(&refname)
        .ok()?
        .as_str()
        .ok()?
        .to_string();
    let merge = repository
        .config()
        .ok()?
        .get_string(&format!("branch.{}.merge", branch_name))
        .ok()?;
    let merge = merge
        .strip_prefix("refs/heads/")
        .unwrap_or(&merge)
        .to_string();
    Some((remote, merge))
}

/// Fetches the branch a local branch tracks, from the remote it tracks it on. Returns the reference it was
/// fetched to, such as `refs/remotes/origin/main`.
fn fetch_upstream(
    repository: &Repository,
    branch_name: &str,
    token: impl Fn() -> Option<Pat>,
) -> Result<Option<String>, String> {
    let Some((remote_name, merge)) = upstream_of(repository, branch_name) else {
        return Ok(None);
    };
    let mut remote = repository
        .find_remote(&remote_name)
        .map_err(|e| e.to_string())?;
    let tracking = format!("refs/remotes/{}/{}", remote_name, merge);
    let mut fetch_options = FetchOptions::new();
    fetch_options.remote_callbacks(create_remote_callbacks(token));
    remote
        .fetch(
            &[&format!("+refs/heads/{}:{}", merge, tracking)],
            Some(&mut fetch_options),
            None,
        )
        .map_err(remote_error)?;
    Ok(Some(tracking))
}

/// Fetches what Fetch brings: the remote the current branch tracks, or every remote when it tracks none, each with its
/// own refspecs (2026-12-09: only a remote named origin was fetched, so a repository whose remote has another name
/// failed Fetch, and the quiet fetch each minute never updated how far behind it was).
fn fetch_remotes(repository: &Repository, token: impl Fn() -> Option<Pat>) -> Result<(), String> {
    let tracked = repository
        .head()
        .ok()
        .filter(|head| head.is_branch())
        .and_then(|head| head.shorthand().ok().map(String::from))
        .and_then(|branch| upstream_of(repository, &branch))
        .map(|(remote, _)| remote);
    let names: Vec<String> = match tracked {
        Some(remote) => vec![remote],
        None => repository
            .remotes()
            .map_err(|e| e.to_string())?
            .iter()
            .flatten()
            .map(String::from)
            .collect(),
    };
    if names.is_empty() {
        return Err(String::from("The repository has no remote to fetch from."));
    }
    for name in names {
        let mut remote = repository.find_remote(&name).map_err(|e| e.to_string())?;
        let mut fetch_options = FetchOptions::new();
        fetch_options.remote_callbacks(create_remote_callbacks(&token));
        remote
            .fetch(&[] as &[&str], Some(&mut fetch_options), None)
            .map_err(remote_error)?;
    }
    Ok(())
}

/// Brings origin's branch of the same name into a local branch, as the tests set repos up.
#[cfg(test)]
fn integrate_remote_branch(repository: &Repository, branch_name: &str) -> Result<String, String> {
    integrate_from(
        repository,
        branch_name,
        &format!("refs/remotes/origin/{}", branch_name),
    )
}

/// Brings the commits at `tracking`, the reference the branch's upstream was just fetched to, into the local
/// branch. Never `FETCH_HEAD`, which another fetch can have left pointing somewhere else.
fn integrate_from(
    repository: &Repository,
    branch_name: &str,
    tracking: &str,
) -> Result<String, String> {
    let remote_ref_name = tracking.to_string();
    let fetch_head = repository
        .find_reference(&remote_ref_name)
        .map_err(|e| e.to_string())?;
    let fetch_commit = repository
        .reference_to_annotated_commit(&fetch_head)
        .map_err(|e| e.to_string())?;
    let analysis = repository
        .merge_analysis(&[&fetch_commit])
        .map_err(|e| e.to_string())?;
    if analysis.0.is_up_to_date() {
        Ok(String::from("Already up to date."))
    } else if analysis.0.is_fast_forward() {
        fast_forward(
            repository,
            &format!("refs/heads/{}", branch_name),
            fetch_commit.id(),
        )?;
        Ok(String::from("Fast-forward pull successful."))
    } else if analysis.0.is_normal() {
        let message = format!(
            "Merge remote-tracking branch '{}' into {}",
            remote_ref_name.trim_start_matches("refs/remotes/"),
            branch_name
        );
        merge_and_commit(
            repository,
            &fetch_commit,
            &message,
            "Pull resulted in conflicts. Please resolve them manually in your editor.",
        )?;
        Ok(String::from("Pull and merge successful."))
    } else {
        Err(String::from("Merge type not supported."))
    }
}

fn merge_branch_into_head(repository: &Repository, branch: &str) -> Result<String, String> {
    let mut reference = repository
        .resolve_reference_from_short_name(branch)
        .map_err(|e| e.to_string())?;
    // A local branch behind its remote is merged as the remote, which has all of it. One that has moved on its own
    // is merged as it is, and one that has diverged from its remote is refused, since either choice would leave
    // commits out without a word.
    if !branch.contains('/') {
        let remote_branch_name = format!("origin/{}", branch);
        if let Ok(remote_ref) = repository.resolve_reference_from_short_name(&remote_branch_name)
            && let (Some(local_oid), Some(remote_oid)) = (reference.target(), remote_ref.target())
            && local_oid != remote_oid
            && let Ok((ahead, behind)) = repository.graph_ahead_behind(local_oid, remote_oid)
        {
            if ahead > 0 && behind > 0 {
                return Err(format!(
                    "{branch} and {remote_branch_name} have both changed since they last matched. Switch to {branch} and pull, then merge it."
                ));
            }
            if behind > 0 {
                reference = remote_ref;
            }
        }
    }
    let annotated_commit = repository
        .reference_to_annotated_commit(&reference)
        .map_err(|e| e.to_string())?;
    let analysis = repository
        .merge_analysis(&[&annotated_commit])
        .map_err(|e| e.to_string())?;
    if analysis.0.is_up_to_date() {
        Ok(String::from("Already up to date."))
    } else if analysis.0.is_fast_forward() {
        let head_ref = repository.head().map_err(|e| e.to_string())?;
        if !head_ref.is_branch() {
            return Err(String::from("Cannot merge while no branch is checked out."));
        }
        let refname = head_ref
            .name()
            .map_err(|_| "Invalid current branch name")?
            .to_string();
        fast_forward(repository, &refname, annotated_commit.id())?;
        Ok(String::from("Fast-forward merge successful."))
    } else if analysis.0.is_normal() {
        let head_name = repository
            .head()
            .map_err(|e| e.to_string())?
            .shorthand()
            .unwrap_or("HEAD")
            .to_string();
        let message = format!("Merge branch '{}' into '{}'", branch, head_name);
        merge_and_commit(
            repository,
            &annotated_commit,
            &message,
            "Merge resulted in conflicts. Please resolve them manually in your editor.",
        )?;
        Ok(String::from("Merge successful."))
    } else {
        Err(String::from("Merge type not supported."))
    }
}

fn switch_to_reference(
    repository: &Repository,
    refname: &str,
    commit: &git2::Commit,
) -> Result<(), String> {
    checkout_commit_safely(repository, commit)?;
    repository.set_head(refname).map_err(|e| e.to_string())
}

fn switch_branch(repository: &Repository, branch: &str) -> Result<String, String> {
    if let Ok(mut local) = repository.find_branch(branch, git2::BranchType::Local) {
        if local.upstream().is_err() {
            let upstream_candidate = format!("origin/{}", branch);
            if repository
                .find_branch(&upstream_candidate, git2::BranchType::Remote)
                .is_ok()
            {
                let _ = local.set_upstream(Some(&upstream_candidate));
            }
        }
        let commit = local.get().peel_to_commit().map_err(|e| e.to_string())?;
        let refname = local
            .get()
            .name()
            .map_err(|_| "Invalid local branch reference")?
            .to_string();
        switch_to_reference(repository, &refname, &commit)?;
    } else if let Ok(remote) = repository.find_branch(branch, git2::BranchType::Remote) {
        let local_name = branch.split_once('/').map_or(branch, |(_, name)| name);
        // An existing local branch may hold unpushed commits, so it is used as it is.
        if let Ok(mut local) = repository.find_branch(local_name, git2::BranchType::Local) {
            if local.upstream().is_err() {
                let _ = local.set_upstream(Some(branch));
            }
            let commit = local.get().peel_to_commit().map_err(|e| e.to_string())?;
            let refname = local
                .get()
                .name()
                .map_err(|_| "Invalid local branch reference")?
                .to_string();
            switch_to_reference(repository, &refname, &commit)?;
        } else {
            let commit = remote.get().peel_to_commit().map_err(|e| e.to_string())?;
            let mut local = repository
                .branch(local_name, &commit, false)
                .map_err(|e| e.to_string())?;
            let _ = local.set_upstream(Some(branch));
            let refname = local
                .get()
                .name()
                .map_err(|_| "Invalid local branch reference")?
                .to_string();
            if let Err(err) = switch_to_reference(repository, &refname, &commit) {
                let _ = local.delete();
                return Err(err);
            }
        }
    } else {
        return Err(format!("Branch not found: {}", branch));
    }
    Ok(String::from("Branch switched successfully."))
}

fn restore_file(repository: &Repository, file: &str) -> Result<String, String> {
    let mut checkout_builder = git2::build::CheckoutBuilder::new();
    checkout_builder.path(escape_pathspec(file)).map_err(|e| e.to_string())?.force();
    repository
        .checkout_head(Some(&mut checkout_builder))
        .map_err(|e| e.to_string())?;
    Ok(format!("Successfully reverted {}", file))
}

pub(crate) fn file_diff(repository: &Repository, file: &str) -> Result<String, String> {
    let tree = match repository.head() {
        Ok(head) => Some(head.peel_to_tree().map_err(|e| e.to_string())?),
        Err(_) => None,
    };
    let mut diff_opts = git2::DiffOptions::new();
    diff_opts.pathspec(file).map_err(|e| e.to_string())?.disable_pathspec_match(true);
    let diff = repository
        .diff_tree_to_workdir(tree.as_ref(), Some(&mut diff_opts))
        .map_err(|e| e.to_string())?;
    let mut diff_text = String::new();
    diff.print(git2::DiffFormat::Patch, |_delta, _hunk, line| {
        let origin = line.origin();
        if origin == '+' || origin == '-' || origin == ' ' {
            diff_text.push(origin);
        }
        // Lines that are not valid UTF-8 must still show, or the diff would look shorter than it is.
        diff_text.push_str(&String::from_utf8_lossy(line.content()));
        true
    })
    .map_err(|e| e.to_string())?;
    Ok(diff_text)
}

/// Push and confirm the server accepted it. A server rejection is only reported per
/// reference through a callback, the push call itself still succeeds.
pub(crate) fn push_refspec(
    remote: &mut git2::Remote,
    refspec: &str,
    token: impl Fn() -> Option<Pat>,
) -> Result<(), String> {
    let rejections = Arc::new(Mutex::new(Vec::new()));
    let recorded = rejections.clone();
    // Why a server refused a push, such as GitHub's repository rules, comes as the "remote:" lines git prints,
    // while the reference's status is only a short code.
    let said = Arc::new(Mutex::new(String::new()));
    let saying = said.clone();
    let mut callbacks = create_remote_callbacks(token);
    callbacks.push_update_reference(move |refname, status| {
        if let (Some(status), Ok(mut recorded)) = (status, recorded.lock()) {
            recorded.push(format!("{}: {}", refname, status));
        }
        Ok(())
    });
    callbacks.sideband_progress(move |data| {
        if let Ok(mut said) = saying.lock() {
            said.push_str(&String::from_utf8_lossy(data));
        }
        true
    });
    let mut push_options = PushOptions::new();
    push_options.remote_callbacks(callbacks);
    // libgit2 asks the server for its branches, then packs what's sent while that connection sits idle, on one core
    // unless told otherwise. A large commit took 21 seconds, by when GitHub had hung up, and the upload failed
    // (2026-12-24). Every core packs it, and each request gets a connection of its own, so none waits for the packing.
    // Windows' own HTTP client keeps its connections itself, and finds out when one was closed.
    push_options.packbuilder_parallelism(0);
    if !cfg!(windows) {
        push_options.custom_headers(&["Connection: close"]).map_err(|e| e.to_string())?;
    }
    let pushed = remote.push(&[refspec], Some(&mut push_options));
    let explained = |message: String| {
        let lines = said
            .lock()
            .map(|said| remote_messages(&said))
            .unwrap_or_default();
        if lines.is_empty() || message == CREDENTIALS_ERROR {
            message
        } else {
            format!("{}\n{}", message, lines.join("\n"))
        }
    };
    pushed.map_err(|err| explained(remote_error(err)))?;
    let rejections = rejections
        .lock()
        .map_err(|err| format!("Push result failure: {}", err))?;
    if rejections.is_empty() {
        Ok(())
    } else {
        Err(explained(format!(
            "Push rejected by remote. {}",
            rejections.join("; ")
        )))
    }
}

/// What a server said during a push, without its progress lines, such as "Resolving deltas: 100% (3/3)", which
/// redraw themselves with carriage returns.
fn remote_messages(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in text.split(['\n', '\r']) {
        let line = line.trim();
        if line.is_empty() || line.contains('%') || lines.iter().any(|seen| seen == line) {
            continue;
        }
        lines.push(line.to_string());
    }
    lines
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GitBranchDetail {
    pub name: String,
    pub is_current: bool,
    pub updated_date: String,
    /// A remote's branch (`refs/remotes/...`), whatever the remote is named: a screen can't tell from the name (a
    /// local branch can be named `origin/x`, a remote `upstream`).
    pub is_remote: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GitBranchInfo {
    pub branches: Vec<GitBranchDetail>,
    pub current_branch: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GitRemoteStatus {
    /// The branch checked out, or the commit when none is.
    pub branch: String,
    pub has_upstream: bool,
    pub upstream_name: String,
    pub ahead: u32,
    pub behind: u32,
    pub remote_url: String,
}

/// Lines added and removed in one changed file, compared with the last commit.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GitFileLineStats {
    pub path: String,
    pub additions: usize,
    pub deletions: usize,
    pub binary: bool,
    /// The file's size in bytes now, or None when it was deleted.
    #[serde(default)]
    pub size: Option<u64>,
    /// The file's size in bytes in the last commit, or None when it is new.
    #[serde(default)]
    pub saved_size: Option<u64>,
}

pub(crate) async fn git_push(
    repo: String,
    project: Option<String>,
    state: &CurrentProject,
    projects: &SharedProjects,
    app_handle: AppCtx,
) -> Result<String, String> {
    let git_path = get_project_repo_path(&state, &projects, project.as_deref(), &repo)?;
    let other_project = other_project_values(&app_handle, &state, project.as_deref()).await?;
    let token = credentials_for(app_handle, other_project);
    let result = task::spawn_blocking(move || push_repo(&git_path, token)).await;
    result.map_err(|err| format!("{}", err))?
}

/// Pushes the repo at `git_path`'s current branch to origin, tracking it there. Git Across Repos pushes each project
/// with it too.
pub(crate) fn push_repo(git_path: &Path, token: impl Fn() -> Option<Pat>) -> Result<String, String> {
    let repository = crate::common::open_repo(git_path).map_err(|e| e.to_string())?;
    let mut remote = repository
        .find_remote("origin")
        .map_err(|e| e.to_string())?;
    let head = repository.head().map_err(|e| e.to_string())?;
    let branch_name = head.shorthand().map_err(|_| "Invalid branch name")?;
    let refspec = format!("refs/heads/{}:refs/heads/{}", branch_name, branch_name);
    push_refspec(&mut remote, &refspec, token)?;
    if let Ok(mut local_branch) = repository.find_branch(branch_name, git2::BranchType::Local) {
        let upstream_name = format!("origin/{}", branch_name);
        let _ = local_branch.set_upstream(Some(&upstream_name));
    }
    Ok(String::from("Push Successful"))
}

pub(crate) async fn git_pull(
    repo: String,
    project: Option<String>,
    state: &CurrentProject,
    projects: &SharedProjects,
    app_handle: AppCtx,
) -> Result<String, String> {
    let git_path = get_project_repo_path(&state, &projects, project.as_deref(), &repo)?;
    let other_project = other_project_values(&app_handle, &state, project.as_deref()).await?;
    let token = credentials_for(app_handle, other_project);
    let result = task::spawn_blocking(move || pull_repo(&git_path, token)).await;
    result.map_err(|err| format!("{}", err))?
}

/// The message a pull gives for a branch that tracks nothing.
pub(crate) const NO_UPSTREAM: &str = "No remote tracking branch set. Skipping pull.";

/// Pulls the branch the repo at `git_path` has checked out from the branch it tracks. Git Across Repos pulls each
/// project with it too.
pub(crate) fn pull_repo(git_path: &Path, token: impl Fn() -> Option<Pat>) -> Result<String, String> {
    let repository = crate::common::open_repo(git_path).map_err(|e| e.to_string())?;
    let head = repository.head().map_err(|e| e.to_string())?;
    let branch_name = head.shorthand().map_err(|_| "Invalid branch name")?;
    // The branch it tracks, wherever that is, as Git would pull: not always origin's branch of the same name.
    let Some(tracking) = fetch_upstream(&repository, branch_name, token)? else {
        return Ok(String::from(NO_UPSTREAM));
    };
    integrate_from(&repository, branch_name, &tracking)
}

pub(crate) async fn git_pull_overwrite(
    repo: String,
    state: &CurrentProject,
    app_handle: AppCtx,
) -> Result<String, String> {
    let git_path = get_repo_path(&state, &repo)?;
    let app_handle_clone = app_handle.clone();
    let result = task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        let head = repository.head().map_err(|e| e.to_string())?;
        let branch_name = head.shorthand().map_err(|_| "Invalid branch name")?;
        let Some(tracking) = fetch_upstream(&repository, branch_name, || {
            get_git_credentials(&app_handle_clone)
        })?
        else {
            return Ok(String::from(
                "No remote tracking branch set. Skipping pull overwrite.",
            ));
        };
        let fetch_commit = repository
            .find_reference(&tracking)
            .map_err(|e| e.to_string())?
            .peel_to_commit()
            .map_err(|e| e.to_string())?;
        let mut checkout_builder = git2::build::CheckoutBuilder::new();
        checkout_builder.force();
        repository
            .reset(
                fetch_commit.as_object(),
                git2::ResetType::Hard,
                Some(&mut checkout_builder),
            )
            .map_err(|e| e.to_string())?;

        Ok(format!(
            "Successfully pulled and overwrote local branch '{}'",
            branch_name
        ))
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

pub(crate) async fn git_sync(
    repo: String,
    project: Option<String>,
    state: &CurrentProject,
    projects: &SharedProjects,
    app_handle: AppCtx,
) -> Result<String, String> {
    let pull = git_pull(
        repo.clone(),
        project.clone(),
        state,
        projects,
        app_handle.clone(),
    )
    .await?;
    let push = git_push(repo, project, state, projects, app_handle).await?;
    Ok(format!("{}\n{}", pull, push))
}

pub(crate) async fn git_commit(
    repo: String,
    files: Vec<String>,
    message: String,
    project: Option<String>,
    state: &CurrentProject,
    projects: &SharedProjects,
) -> Result<String, String> {
    let git_path = get_project_repo_path(&state, &projects, project.as_deref(), &repo)?;
    let result = task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        commit_files(&repository, &git_path, &files, &message)
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

pub(crate) fn commit_files(
    repository: &Repository,
    git_path: &Path,
    files: &[String],
    message: &str,
) -> Result<String, String> {
    let merge_head_path = repository.path().join("MERGE_HEAD");
    let is_merging = merge_head_path.exists();
    let mut index = repository.index().map_err(|e| e.to_string())?;
    if !is_merging {
        if let Ok(head) = repository.head() {
            if let Ok(tree) = head.peel_to_tree() {
                let _ = index.read_tree(&tree);
            }
        } else {
            let _ = index.clear();
        }
    }
    // Checked before staging anything, because staging a file also clears its conflict.
    let conflicts: Vec<PathBuf> = if is_merging && index.has_conflicts() {
        index
            .conflicts()
            .map_err(|e| e.to_string())?
            .flatten()
            .filter_map(|c| {
                c.our
                    .or(c.their)
                    .or(c.ancestor)
                    .and_then(|entry| String::from_utf8(entry.path).ok())
                    .map(PathBuf::from)
            })
            .collect()
    } else {
        Vec::new()
    };
    for rel_path in &conflicts {
        if let Ok(content) = fs::read_to_string(git_path.join(rel_path))
            && content.contains("<<<<<<<")
            && content.contains("=======")
            && content.contains(">>>>>>>")
        {
            return Err(format!(
                "Conflict markers still present in {}",
                rel_path.display()
            ));
        }
    }
    for file in files {
        let file_path = safe_relative_path(file)?;
        let file_path = file_path.as_path();
        // A broken symbolic link does not "exist", though it is a file to add.
        if fs::symlink_metadata(git_path.join(file_path)).is_ok() {
            index
                .add_path(file_path)
                .map_err(|e| format!("Failed to add file: {}", e))?;
        } else {
            let _ = index.remove_path(file_path);
        }
    }
    // A merge cannot be committed while any file is left unresolved, selected or not.
    for rel_path in conflicts {
        if fs::symlink_metadata(git_path.join(&rel_path)).is_ok() {
            index
                .add_path(&rel_path)
                .map_err(|e| format!("Failed to stage resolved file: {}", e))?;
        } else {
            let _ = index.remove_path(&rel_path);
        }
    }
    let oid = index.write_tree().map_err(|e| e.to_string())?;
    let mut parent_commits = Vec::new();
    if let Ok(head) = repository.head()
        && let Ok(commit) = head.peel_to_commit()
    {
        parent_commits.push(commit);
    }
    // Finishing a merge records the merge itself, so it can have no changes of its own.
    if !is_merging {
        let unchanged = match parent_commits.first() {
            Some(parent) => parent.tree_id() == oid,
            None => index.is_empty(),
        };
        if unchanged {
            // Put back the index, which still holds the staged changes of files left out.
            let _ = index.read(true);
            return Err(String::from("There are no changes to commit."));
        }
    }
    index.write().map_err(|e| e.to_string())?;
    let signature = repository
        .signature()
        .or_else(|_| git2::Signature::now("Task Proxy User", "user@taskproxy.local"))
        .map_err(|e| e.to_string())?;
    if is_merging {
        let merge_head_content = fs::read_to_string(&merge_head_path).unwrap_or_default();
        for line in merge_head_content.lines() {
            if let Ok(oid) = git2::Oid::from_str(line.trim())
                && let Ok(commit) = repository.find_commit(oid)
            {
                parent_commits.push(commit);
            }
        }
    }
    let tree = repository.find_tree(oid).map_err(|e| e.to_string())?;
    let parents: Vec<&git2::Commit> = parent_commits.iter().collect();
    repository
        .commit(
            Some("HEAD"),
            &signature,
            &signature,
            message,
            &tree,
            &parents,
        )
        .map_err(|e| e.to_string())?;
    if is_merging {
        let _ = repository.cleanup_state();
    }
    Ok(String::from("Commit successful."))
}

pub(crate) async fn get_git_repos(state: &CurrentProject) -> Result<Vec<String>, String> {
    let project_path = get_repo_path(&state, "")?;
    task::spawn_blocking(move || find_git_repos(&project_path))
        .await
        .map_err(|err| format!("{}", err))
}

pub(crate) async fn get_git_changes(
    path: String,
    project: Option<String>,
    state: &CurrentProject,
    projects: &SharedProjects,
) -> Result<Vec<String>, String> {
    let git_path = get_project_repo_path(&state, &projects, project.as_deref(), &path)?;
    let result = task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        collect_changes(&repository)
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

/// Changed files and commits ahead of and behind the remote for every saved project, for the repo
/// selected in that project's Git Controller and leaving out the files that project ignores. Ahead and
/// behind compare with the last fetch, so they use no network. A project that cannot be read is left out.
/// The open project's selected repo comes from the UI, since a new choice may not have reached here yet.
pub(crate) async fn get_project_git_status(
    current_repo: Option<String>,
    app_handle: AppCtx,
    state: &CurrentProject,
    projects: &SharedProjects,
) -> Result<HashMap<String, ProjectGitStatus>, String> {
    let known = projects
        .lock()
        .map_err(|err| format!("State failure: {}", err))?
        .clone();
    // Only what the status needs is taken from the open project, not all of its values.
    let (current_path, current_selected, current_ignored) = {
        let current = state
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        (
            current.path.replace('\\', "/"),
            selected_repo(&current.data),
            ignored_files(&current.data),
        )
    };
    let mut jobs = Vec::new();
    for project in known {
        let path = project.path.replace('\\', "/");
        // The open project's settings can be newer than what is saved.
        let (selected, ignored) = if path == current_path {
            (
                current_repo.clone().or_else(|| current_selected.clone()),
                current_ignored.clone(),
            )
        } else {
            let data = saved_project_values(&app_handle, &path).await;
            (
                data.as_deref().and_then(selected_repo),
                data.as_deref().map(ignored_files).unwrap_or_default(),
            )
        };
        let root = PathBuf::from(&path);
        jobs.push((project.path, move || {
            project_git_status(&root, &ignored, selected.as_deref())
        }));
    }
    // Each project's status is sent as it's read, so a list of many shows the first at once rather than waiting for
    // the slowest.
    let each = app_handle.clone();
    Ok(run_together_each(jobs, move |path, status| {
        super::git_watch::send(&each, path, Some(status.clone()), false);
    })
    .await)
}

/// The event sent with each project's git status as `get_project_git_status` reads it: `{path, status}`.
pub const PROJECT_GIT_STATUS: &str = "project-git-status";

/// Runs blocking jobs a few at a time, each on its own thread, and gives back what each returned, by key. The
/// projects' statuses were read one after another, so the list waited for the slowest sum of them.
pub(crate) async fn run_together<T: Send + 'static>(
    jobs: Vec<(String, impl FnOnce() -> Option<T> + Send + 'static)>,
) -> HashMap<String, T> {
    run_together_each(jobs, |_, _| {}).await
}

/// As `run_together`, calling `each` with each result as it's done.
pub(crate) async fn run_together_each<T: Send + 'static>(
    jobs: Vec<(String, impl FnOnce() -> Option<T> + Send + 'static)>,
    each: impl Fn(&str, &T),
) -> HashMap<String, T> {
    let jobs = jobs
        .into_iter()
        .map(|(key, job)| (key, async move { task::spawn_blocking(job).await.ok()? }))
        .collect();
    run_futures_each(jobs, each).await
}

/// How many projects `run_together` works on at once.
pub(crate) const AT_ONCE: usize = 4;

/// As `run_together_each`, for jobs that wait on other work, such as a commit's script (Git Across Repos): each one
/// starts once fewer than `AT_ONCE` run, and one that fails or panics stops none of the others.
pub(crate) async fn run_futures_each<T: Send + 'static, F>(
    jobs: Vec<(String, F)>,
    each: impl Fn(&str, &T),
) -> HashMap<String, T>
where
    F: std::future::Future<Output = Option<T>> + Send + 'static,
{
    let limit = Arc::new(tokio::sync::Semaphore::new(AT_ONCE));
    let mut running = tokio::task::JoinSet::new();
    for (key, job) in jobs {
        let limit = limit.clone();
        running.spawn(async move {
            let _turn = limit.acquire_owned().await.ok()?;
            let value = job.await?;
            Some((key, value))
        });
    }
    let mut results = HashMap::new();
    while let Some(done) = running.join_next().await {
        if let Ok(Some((key, value))) = done {
            each(&key, &value);
            results.insert(key, value);
        }
    }
    results
}

/// Changed files and commits ahead of and behind the last fetch for each repo in the open project,
/// leaving out the files it ignores. A repo that cannot be read is left out.
pub(crate) async fn get_git_repo_status(
    state: &CurrentProject,
) -> Result<HashMap<String, ProjectGitStatus>, String> {
    let (root, ignored) = {
        let current = state
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        if current.path.is_empty() {
            return Err(String::from("Project not loaded."));
        }
        (PathBuf::from(&current.path), ignored_files(&current.data))
    };
    task::spawn_blocking(move || repo_statuses(&root, &ignored))
        .await
        .map_err(|err| format!("{}", err))
}

fn repo_statuses(
    root: &Path,
    ignored: &std::collections::HashSet<String>,
) -> HashMap<String, ProjectGitStatus> {
    find_git_repos(root)
        .into_iter()
        .filter_map(|repo| repo_git_status(root, &repo, ignored).map(|status| (repo, status)))
        .collect()
}

/// Fetches every saved project's repos from their origin, each with its own project's token, so ahead
/// and behind counts stay current for projects that are not open. Failures are skipped quietly, since
/// a project may be offline or have no token.
pub(crate) async fn fetch_project_remotes(
    app_handle: AppCtx,
    state: &CurrentProject,
    projects: &SharedProjects,
) -> Result<usize, String> {
    let known = projects
        .lock()
        .map_err(|err| format!("State failure: {}", err))?
        .clone();
    let mut jobs = Vec::new();
    for project in known {
        let other_project = other_project_values(&app_handle, &state, Some(&project.path)).await?;
        let token = credentials_for(app_handle.clone(), other_project);
        let root = PathBuf::from(&project.path);
        jobs.push((project.path, move || {
            Some(fetch_project_repos(&root, token))
        }));
    }
    Ok(run_together(jobs).await.values().sum())
}

/// Fetches each repo in a project that has a remote (`fetch_remotes`). Returns how many fetched.
fn fetch_project_repos(root: &Path, token: impl Fn() -> Option<Pat>) -> usize {
    if !root.is_dir() {
        return 0;
    }
    find_git_repos(root)
        .into_iter()
        .filter(|repo| {
            let Ok(repository) = crate::common::open_repo(root.join(repo)) else {
                return false;
            };
            fetch_remotes(&repository, &token).is_ok()
        })
        .count()
}

/// The repo chosen in a project's Git Controller, saved as its path or as the chosen option.
pub(crate) fn selected_repo(data: &HashMap<String, Value>) -> Option<String> {
    match data.get("selectedGitRepo")? {
        Value::String(repo) => Some(repo.clone()),
        Value::Object(option) => option
            .get("value")
            .and_then(|value| value.as_str())
            .map(String::from),
        _ => None,
    }
}

/// The files a project's Git Controller always leaves out, written as repo/file.
pub(crate) fn ignored_files(data: &HashMap<String, Value>) -> std::collections::HashSet<String> {
    data.get("_gitIgnoreFiles")
        .and_then(|value| value.as_array())
        .map(|files| {
            files
                .iter()
                .filter_map(|file| file.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// What the project and repo dropdowns show for a repo.
#[derive(Serialize, Default, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectGitStatus {
    pub changes: usize,
    pub ahead: usize,
    pub behind: usize,
}

/// The status of the selected repo, or of the first repo, as the Git Controller shows when none is chosen
/// or the chosen one is gone.
fn project_git_status(
    root: &Path,
    ignored: &std::collections::HashSet<String>,
    selected: Option<&str>,
) -> Option<ProjectGitStatus> {
    repo_git_status(root, &chosen_repo(root, selected)?, ignored)
}

/// The selected repo of the project at `root`, or its first when none is or the one selected is gone.
pub(crate) fn chosen_repo(root: &Path, selected: Option<&str>) -> Option<String> {
    if !root.is_dir() {
        return None;
    }
    let mut repos = find_git_repos(root);
    let at = selected.and_then(|selected| repos.iter().position(|repo| repo == selected)).unwrap_or(0);
    (at < repos.len()).then(|| repos.swap_remove(at))
}

/// Changed files and commits ahead of and behind the last fetch for one repo in a project.
pub(crate) fn repo_git_status(
    root: &Path,
    repo: &str,
    ignored: &std::collections::HashSet<String>,
) -> Option<ProjectGitStatus> {
    let repository = crate::common::open_repo(root.join(repo)).ok()?;
    let changes = collect_changes(&repository).ok()?;
    let count = changes
        .iter()
        .filter_map(|line| line.get(3..))
        .map(|name| {
            let name = name.trim();
            name.split(" -> ").last().unwrap_or(name)
        })
        .filter(|name| !ignored.contains(&format!("{}/{}", repo, name)))
        .count();
    let remote = remote_status(&repository).ok();
    Some(ProjectGitStatus {
        changes: count,
        ahead: remote.as_ref().map_or(0, |status| status.ahead as usize),
        behind: remote.as_ref().map_or(0, |status| status.behind as usize),
    })
}

pub(crate) fn collect_changes(repository: &Repository) -> Result<Vec<String>, String> {
    let mut options = git2::StatusOptions::new();
    options.include_untracked(true).recurse_untracked_dirs(true);
    let statuses = repository
        .statuses(Some(&mut options))
        .map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    for entry in statuses.iter() {
        let status = entry.status();
        if status.is_ignored() {
            continue;
        }
        let mut status_str = String::with_capacity(2);
        if status.contains(git2::Status::CONFLICTED) {
            status_str = "C ".to_string();
        } else {
            if status.contains(git2::Status::INDEX_NEW) {
                status_str.push('A');
            } else if status.contains(git2::Status::INDEX_MODIFIED) {
                status_str.push('M');
            } else if status.contains(git2::Status::INDEX_DELETED) {
                status_str.push('D');
            } else if status.contains(git2::Status::INDEX_RENAMED) {
                status_str.push('R');
            } else if status.contains(git2::Status::INDEX_TYPECHANGE) {
                status_str.push('T');
            } else {
                status_str.push(' ');
            }
            if status.contains(git2::Status::WT_NEW) {
                if status_str == " " {
                    status_str = "??".to_string();
                } else {
                    status_str.push('?');
                }
            } else if status.contains(git2::Status::WT_MODIFIED) {
                status_str.push('M');
            } else if status.contains(git2::Status::WT_DELETED) {
                status_str.push('D');
            } else if status.contains(git2::Status::WT_RENAMED) {
                status_str.push('R');
            } else if status.contains(git2::Status::WT_TYPECHANGE) {
                status_str.push('T');
            } else if status_str != "??" {
                status_str.push(' ');
            }
        }
        let path_val = if status.contains(git2::Status::INDEX_RENAMED)
            || status.contains(git2::Status::WT_RENAMED)
        {
            let old_path = entry
                .head_to_index()
                .and_then(|d| d.old_file().path().and_then(|p| p.to_str()))
                .unwrap_or("");
            let new_path = entry.path().unwrap_or("");
            format!("{} -> {}", old_path, new_path)
        } else {
            entry.path().unwrap_or("").to_string()
        };
        files.push(format!("{} {}", status_str, path_val));
    }
    Ok(files)
}

/// The line counts of each change in a repo of the open project, or of the saved project at `project` (a path), as
/// Git Across Repos reviews each project's changes.
pub(crate) async fn get_git_change_stats(
    repo: String,
    project: Option<String>,
    state: &CurrentProject,
    projects: &SharedProjects,
) -> Result<Vec<GitFileLineStats>, String> {
    let git_path = get_project_repo_path(&state, &projects, project.as_deref(), &repo)?;
    task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        change_line_stats(&repository)
    })
    .await
    .map_err(|err| format!("{}", err))?
}

/// Line counts for every change a commit would take: staged, unstaged and untracked, compared with HEAD.
/// Counts are per file, so the UI can total only the files it will commit.
pub(crate) fn change_line_stats(repository: &Repository) -> Result<Vec<GitFileLineStats>, String> {
    let head_tree = match repository.head() {
        Ok(head) => Some(head.peel_to_tree().map_err(|e| e.to_string())?),
        // A repository with no commits yet compares with nothing, so every file is added.
        Err(_) => None,
    };
    let mut options = git2::DiffOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .show_untracked_content(true);
    let mut diff = repository
        .diff_tree_to_workdir_with_index(head_tree.as_ref(), Some(&mut options))
        .map_err(|e| e.to_string())?;
    // Staged renames are listed under the new name, so count them as one change rather than a delete and an add.
    let mut find = git2::DiffFindOptions::new();
    find.renames(true);
    diff.find_similar(Some(&mut find))
        .map_err(|e| e.to_string())?;
    let mut stats = Vec::new();
    for index in 0..diff.deltas().len() {
        let Some(delta) = diff.get_delta(index) else {
            continue;
        };
        let path = delta
            .new_file()
            .path()
            .or_else(|| delta.old_file().path())
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        // Binary is only known once the patch has read the contents. A file that can't be read, such as one
        // libgit2 looks for by another case of its name when `core.ignorecase` is on, counts no lines rather than
        // failing every other file's counts.
        let (additions, deletions, binary) = match git2::Patch::from_diff(&diff, index) {
            Ok(Some(patch)) if !patch.delta().flags().is_binary() => patch
                .line_stats()
                .map(|(_context, additions, deletions)| (additions, deletions, false))
                .unwrap_or((0, 0, false)),
            Ok(_) => (0, 0, true),
            Err(_) => (0, 0, false),
        };
        // The committed size from its blob, and the current size from the working copy, which holds the change.
        let saved_size = Some(delta.old_file().id())
            .filter(|id| !id.is_zero())
            .and_then(|id| repository.find_blob(id).ok())
            .map(|blob| blob.size() as u64);
        let size = if delta.status() == git2::Delta::Deleted {
            None
        } else {
            repository
                .workdir()
                .and_then(|root| std::fs::metadata(root.join(&path)).ok())
                .map(|meta| meta.len())
        };
        stats.push(GitFileLineStats {
            path,
            additions,
            deletions,
            binary,
            size,
            saved_size,
        });
    }
    Ok(stats)
}

/// A changed file's diff, in a repo of the open project or of the saved project at `project` (a path).
pub(crate) async fn get_git_file_diff(
    repo: String,
    file: String,
    project: Option<String>,
    state: &CurrentProject,
    projects: &SharedProjects,
) -> Result<String, String> {
    let git_path = get_project_repo_path(&state, &projects, project.as_deref(), &repo)?;
    safe_relative_path(&file)?;
    task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        file_diff(&repository, &file)
    })
    .await
    .map_err(|err| format!("{}", err))?
}

/// The project's repositories by their paths in it (`""` for its own), in order of their paths, so they're listed
/// the same on every computer (a folder's entries come in whatever order its file system keeps).
pub(crate) fn find_git_repos(root: &Path) -> Vec<String> {
    let mut results = Vec::new();
    find_git_repos_recursive(root, root, &mut results);
    results.sort();
    results
}

fn find_git_repos_recursive(root: &Path, path: &Path, results: &mut Vec<String>) {
    // TODO: Make this extendable through a config file setting.
    const IGNORED_DIRS: &[&str] = &[
        "node_modules",
        "target",
        "dist",
        "build",
        ".taskproxy",
        ".vscode",
        ".git",
        ".github",
    ];
    // A .git file rather than a folder marks a submodule or worktree.
    if path.join(".git").exists() {
        if let Ok(rel_path) = path.strip_prefix(root) {
            results.push(rel_path.to_string_lossy().to_string());
        }
        return;
    }
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            let name = entry.file_name();
            if is_dir && !IGNORED_DIRS.contains(&name.to_string_lossy().as_ref()) {
                find_git_repos_recursive(root, &entry.path(), results);
            }
        }
    }
}

pub(crate) async fn get_git_branches(
    repo: String,
    state: &CurrentProject,
) -> Result<GitBranchInfo, String> {
    let git_path = get_repo_path(&state, &repo)?;
    let result = task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        list_branches(&repository)
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

fn list_branches(repository: &Repository) -> Result<GitBranchInfo, String> {
    let mut branches = Vec::new();
    let mut current_branch = String::new();
    let head = repository.head().ok();
    let head_name = head.as_ref().and_then(|h| h.name().ok());
    let iterator = repository.branches(None).map_err(|e| e.to_string())?;
    for (branch, branch_type) in iterator.flatten() {
        // A symbolic reference such as origin/HEAD is an alias, not a branch.
        if branch.get().kind() == Some(git2::ReferenceType::Symbolic) {
            continue;
        }
        if let Ok(name) = branch.name() {
            let is_current = head_name == branch.get().name().ok();
            if is_current {
                current_branch = name.to_string();
            }
            let mut updated_date = String::new();
            if let Ok(commit) = branch.get().peel_to_commit() {
                let time = commit.time();
                if let Some(dt) = chrono::DateTime::from_timestamp(time.seconds(), 0) {
                    updated_date = dt.format("%Y-%m-%d").to_string();
                }
            }
            branches.push(GitBranchDetail {
                name: name.to_string(),
                is_current,
                updated_date,
                is_remote: branch_type == git2::BranchType::Remote,
            });
        }
    }
    Ok(GitBranchInfo {
        branches,
        current_branch,
    })
}

pub(crate) async fn git_switch_branch(
    repo: String,
    branch: String,
    state: &CurrentProject,
) -> Result<String, String> {
    let git_path = get_repo_path(&state, &repo)?;
    let result = task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        switch_branch(&repository, &branch)
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

pub(crate) async fn git_create_branch(
    repo: String,
    branch: String,
    base_branch: String,
    state: &CurrentProject,
) -> Result<String, String> {
    let git_path = get_repo_path(&state, &repo)?;
    let result = task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        create_branch(&repository, &branch, &base_branch)
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

pub(crate) fn create_branch(
    repository: &Repository,
    branch: &str,
    base_branch: &str,
) -> Result<String, String> {
    let target_commit = if !base_branch.is_empty() {
        let reference = repository
            .resolve_reference_from_short_name(base_branch)
            .map_err(|e| format!("Base branch not found: {}", e))?;
        reference.peel_to_commit().map_err(|e| e.to_string())?
    } else {
        let head = repository.head().map_err(|e| e.to_string())?;
        head.peel_to_commit().map_err(|e| e.to_string())?
    };
    let mut new_branch = repository
        .branch(branch, &target_commit, false)
        .map_err(|e| format!("Failed to create branch: {}", e))?;
    if let Ok(name) = new_branch.get().name().map(str::to_string)
        && let Err(err) = switch_to_reference(repository, &name, &target_commit)
    {
        let _ = new_branch.delete();
        return Err(err);
    }
    Ok(format!("Branch '{}' created.", branch))
}

/// Checks out `branch` in a repo, as Git Across Repos does in each project: the local branch when there is one, else
/// origin's of that name as a local branch tracking it, else a new branch from what's checked out. Refuses to
/// overwrite uncommitted work, as switching branches always does.
pub(crate) fn branch_in(repository: &Repository, branch: &str) -> Result<String, String> {
    let branch = branch.trim();
    if branch.is_empty() {
        return Err(String::from("Name the branch first."));
    }
    let current = repository
        .head()
        .ok()
        .and_then(|head| head.shorthand().ok().map(String::from));
    if current.as_deref() == Some(branch) {
        return Ok(format!("Already on {}.", branch));
    }
    if repository
        .find_branch(branch, git2::BranchType::Local)
        .is_ok()
    {
        switch_branch(repository, branch)?;
        return Ok(format!("Switched to {}.", branch));
    }
    let remote = format!("origin/{}", branch);
    if repository
        .find_branch(&remote, git2::BranchType::Remote)
        .is_ok()
    {
        switch_branch(repository, &remote)?;
        return Ok(format!("Switched to {}, tracking {}.", branch, remote));
    }
    create_branch(repository, branch, "")?;
    Ok(match current {
        Some(from) => format!("Made {} from {}.", branch, from),
        None => format!("Made {}.", branch),
    })
}

pub(crate) async fn git_delete_branch(
    repo: String,
    branch: String,
    force: Option<bool>,
    state: &CurrentProject,
    app_handle: AppCtx,
) -> Result<String, String> {
    let git_path = get_repo_path(&state, &repo)?;
    let app_handle_clone = app_handle.clone();
    let result = task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        if let Ok(mut local_branch) = repository.find_branch(&branch, git2::BranchType::Local) {
            // As `git branch -d` does: commits nothing else has would be lost, so it is said first.
            if !force.unwrap_or(false) {
                let unmerged = unmerged_commits(&repository, &local_branch);
                if unmerged > 0 {
                    return Err(format!(
                        "{} has {} {} that no other branch has, so it isn't merged. {}",
                        branch,
                        unmerged,
                        if unmerged == 1 { "commit" } else { "commits" },
                        UNMERGED_NOTE
                    ));
                }
            }
            local_branch
                .delete()
                .map_err(|e| format!("Failed to delete local branch: {}", e))?;
            return Ok(format!("Branch '{}' deleted.", branch));
        }
        if branch.contains('/') {
            let parts: Vec<&str> = branch.splitn(2, '/').collect();
            if parts.len() == 2 {
                let remote_name = parts[0];
                let remote_branch = parts[1];
                let mut remote = repository
                    .find_remote(remote_name)
                    .map_err(|e| e.to_string())?;
                let refspec = format!(":refs/heads/{}", remote_branch);
                push_refspec(&mut remote, &refspec, || {
                    get_git_credentials(&app_handle_clone)
                })?;
                return Ok(format!("Remote branch '{}' deleted.", branch));
            }
        }
        Err(format!(
            "Branch '{}' not found or could not be deleted.",
            branch
        ))
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

pub(crate) async fn git_merge_branch(
    repo: String,
    branch: String,
    state: &CurrentProject,
) -> Result<String, String> {
    let git_path = get_repo_path(&state, &repo)?;
    let result = task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        merge_branch_into_head(&repository, &branch)
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

/// Reports status from local data. The UI decides when to fetch, since that uses the network.
pub(crate) async fn get_git_remote_status(
    repo: String,
    state: &CurrentProject,
) -> Result<GitRemoteStatus, String> {
    let git_path = get_repo_path(&state, &repo)?;
    let result = task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        remote_status(&repository)
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

fn remote_status(repository: &Repository) -> Result<GitRemoteStatus, String> {
    // The branch checked out, one with no commit yet too, or the commit when it's none
    let branch = match repository.find_reference("HEAD") {
        Ok(head) => match head.symbolic_target() {
            Ok(Some(name)) => name.strip_prefix("refs/heads/").unwrap_or(name).to_string(),
            _ => head.target().map(|commit| format!("None (at {})", &commit.to_string()[..8])).unwrap_or_default(),
        },
        Err(_) => String::new(),
    };
    let mut upstream_name = String::new();
    let mut has_upstream = false;
    let mut ahead = 0;
    let mut behind = 0;
    // The address as it's written in the repo's config, not one an `insteadOf` rule rewrites it to (a mirror, or a
    // folder standing in for it)
    let remote_url = repository
        .config()
        .and_then(|config| config.get_string("remote.origin.url"))
        .or_else(|_| {
            repository
                .find_remote("origin")
                .map(|remote| remote.url().unwrap_or("").to_string())
        })
        .unwrap_or_default();
    if let Ok(head) = repository.head()
        && head.is_branch()
        && let Ok(branch_name) = head.shorthand()
        && let Ok(local_branch) = repository.find_branch(branch_name, git2::BranchType::Local)
        && let Ok(upstream) = local_branch.upstream()
    {
        has_upstream = true;
        upstream_name = upstream
            .name()
            .unwrap_or("")
            .to_string();
        if let (Some(local_oid), Some(upstream_oid)) =
            (local_branch.get().target(), upstream.get().target())
            && let Ok((a, b)) = repository.graph_ahead_behind(local_oid, upstream_oid)
        {
            ahead = a as u32;
            behind = b as u32;
        }
    }
    Ok(GitRemoteStatus {
        branch,
        has_upstream,
        upstream_name,
        ahead,
        behind,
        remote_url,
    })
}

pub(crate) async fn git_fetch(
    repo: String,
    state: &CurrentProject,
    app_handle: AppCtx,
) -> Result<String, String> {
    let git_path = get_repo_path(&state, &repo)?;
    let app_handle_clone = app_handle.clone();
    let result = task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        fetch_remotes(&repository, || get_git_credentials(&app_handle_clone))?;
        Ok(String::from("Fetch successful. Remote data is up to date."))
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

/// Stash uncommitted changes to tracked files, with an optional message.
fn stash_changes(repository: &mut Repository, message: &str) -> Result<String, String> {
    let signature = repository
        .signature()
        .or_else(|_| git2::Signature::now("Task Proxy User", "user@taskproxy.local"))
        .map_err(|e| e.to_string())?;
    let msg = if message.is_empty() {
        None
    } else {
        Some(message)
    };
    repository
        .stash_save2(&signature, msg, Some(git2::StashFlags::DEFAULT))
        .map_err(|e| e.to_string())?;
    Ok(String::from("Changes stashed successfully."))
}

/// Apply the newest stash and drop it. libgit2 checks out safely, so uncommitted work is never overwritten,
/// and the stash is kept if it cannot be applied.
fn pop_stash(repository: &mut Repository) -> Result<String, String> {
    let mut options = git2::StashApplyOptions::new();
    repository
        .stash_pop(0, Some(&mut options))
        .map_err(|e| e.to_string())?;
    Ok(String::from("Stash popped successfully."))
}

pub(crate) async fn git_stash(
    repo: String,
    message: String,
    state: &CurrentProject,
) -> Result<String, String> {
    let git_path = get_repo_path(&state, &repo)?;
    let result = task::spawn_blocking(move || {
        let mut repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        stash_changes(&mut repository, &message)
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

pub(crate) async fn git_stash_pop(repo: String, state: &CurrentProject) -> Result<String, String> {
    let git_path = get_repo_path(&state, &repo)?;
    let result = task::spawn_blocking(move || {
        let mut repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        pop_stash(&mut repository)
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

pub(crate) async fn git_restore_file(
    repo: String,
    file: String,
    state: &CurrentProject,
) -> Result<String, String> {
    let git_path = get_repo_path(&state, &repo)?;
    safe_relative_path(&file)?;
    let result = task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        restore_file(&repository, &file)
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

pub(crate) async fn git_delete_file(
    repo: String,
    file: String,
    state: &CurrentProject,
) -> Result<String, String> {
    let git_path = get_repo_path(&state, &repo)?;
    let result = task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        delete_file(&repository, &git_path, &file)
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

fn delete_file(repository: &Repository, git_path: &Path, file: &str) -> Result<String, String> {
    let relative_path = safe_relative_path(file)?;
    if targets_git_dir(&relative_path) {
        return Err(format!("Cannot delete inside a .git folder: {}", file));
    }
    let target_path = git_path.join(&relative_path);
    // Only the folder needs checking. Deleting a symbolic link removes the link, not its target.
    let parent = target_path.parent().unwrap_or(git_path);
    ensure_inside_root(git_path, parent)?;
    if crate::common::reaches_git_dir(git_path, parent) {
        return Err(format!("Cannot delete inside a .git folder: {}", file));
    }
    if fs::symlink_metadata(&target_path).is_err() {
        return Err(format!("File {} does not exist", file));
    }
    let mut index = repository.index().map_err(|e| e.to_string())?;
    let _ = index.remove_path(&relative_path);
    index.write().map_err(|e| e.to_string())?;
    fs::remove_file(&target_path).map_err(|e| format!("Failed to delete file {}: {}", file, e))?;
    Ok(format!("Successfully deleted {}", file))
}

pub(crate) async fn git_restore_all(
    repo: String,
    kept: Option<Vec<String>>,
    state: &CurrentProject,
) -> Result<String, String> {
    let git_path = get_repo_path(&state, &repo)?;
    let kept = kept.unwrap_or_default();
    let result = task::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        restore_all(&repository, &git_path, &kept)
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

/// Discard every change, including staged files and any merge in progress. `kept` are the files the user marked to
/// always leave out of commits, such as local settings, which stay as they are. A folder that holds another
/// repository is left too, as `git clean` leaves it: deleting it would delete that repository and its own work.
fn restore_all(
    repository: &Repository,
    git_path: &Path,
    kept: &[String],
) -> Result<String, String> {
    let kept: Vec<PathBuf> = kept
        .iter()
        .filter_map(|path| safe_relative_path(path).ok())
        .collect();
    let is_kept = |path: &Path| {
        kept.iter()
            .any(|keep| path == keep || path.starts_with(keep))
    };
    // The kept files are put back once the rest is reset.
    let saved: Vec<(PathBuf, Vec<u8>)> = kept
        .iter()
        .map(|relative| git_path.join(relative))
        .filter(|file| fs::symlink_metadata(file).is_ok_and(|meta| meta.is_file()))
        .filter(|file| ensure_inside_root(git_path, file).is_ok())
        .filter_map(|file| fs::read(&file).ok().map(|bytes| (file, bytes)))
        .collect();
    let head = repository
        .head()
        .and_then(|head| head.peel_to_commit())
        .map_err(|e| e.to_string())?;
    let mut checkout_builder = git2::build::CheckoutBuilder::new();
    checkout_builder.force();
    repository
        .reset(
            head.as_object(),
            git2::ResetType::Hard,
            Some(&mut checkout_builder),
        )
        .map_err(|e| e.to_string())?;
    repository.cleanup_state().map_err(|e| e.to_string())?;
    // What couldn't be put back or removed is said, not reported as reverted (2026-12-09: both were dropped, so a
    // local settings file lost in the reset was reported as "successfully reverted").
    let named = |file: &Path, err: &dyn std::fmt::Display| {
        format!("{} ({err})", file.strip_prefix(git_path).unwrap_or(file).display())
    };
    let mut not_put_back = Vec::new();
    for (file, bytes) in &saved {
        if let Err(err) = write_atomic(file, bytes) {
            not_put_back.push(named(file, &err));
        }
    }
    let mut not_removed = Vec::new();
    let mut unlisted = None;
    let mut status_opts = git2::StatusOptions::new();
    status_opts
        .include_untracked(true)
        .recurse_untracked_dirs(true);
    match repository.statuses(Some(&mut status_opts)) {
        Err(err) => unlisted = Some(format!("The new files couldn't be listed to remove them ({err}).")),
        Ok(statuses) => for entry in statuses.iter() {
            if entry.status().contains(git2::Status::WT_NEW)
                && let Ok(path_str) = entry.path()
            {
                let target_path = git_path.join(path_str);
                if is_kept(Path::new(path_str.trim_end_matches('/'))) {
                    continue;
                }
                let removed = if target_path.is_dir() {
                    if contains_repository(&target_path) {
                        continue;
                    }
                    fs::remove_dir_all(&target_path)
                } else {
                    fs::remove_file(&target_path)
                };
                if let Err(err) = removed {
                    not_removed.push(named(&target_path, &err));
                }
            }
        },
    }
    let mut problems = Vec::new();
    if !not_put_back.is_empty() {
        problems.push(format!(
            "These files left out of commits couldn't be put back: {}.",
            not_put_back.join(", ")
        ));
    }
    if !not_removed.is_empty() {
        problems.push(format!(
            "These new files couldn't be removed: {}.",
            not_removed.join(", ")
        ));
    }
    problems.extend(unlisted);
    if !problems.is_empty() {
        return Err(format!("The changes were reverted, but not everything: {}", problems.join(" ")));
    }
    Ok(String::from("All changes have been successfully reverted."))
}

/// Says a branch's delete was refused because it holds commits nothing else has, which the window asks about.
pub(crate) const UNMERGED_NOTE: &str = "Deleting it loses those commits.";

/// How many of a local branch's commits are on neither the current branch nor the branch's upstream, nor any other
/// local branch, so deleting it would lose them.
fn unmerged_commits(repository: &Repository, branch: &git2::Branch) -> usize {
    let Some(tip) = branch.get().target() else {
        return 0;
    };
    let Ok(mut walk) = repository.revwalk() else {
        return 0;
    };
    if walk.push(tip).is_err() {
        return 0;
    }
    let name = branch.get().name().unwrap_or_default().to_string();
    let mut others: Vec<git2::Oid> = Vec::new();
    if let Ok(head) = repository.head()
        && head.name().ok() != Some(name.as_str())
        && let Some(head) = head.target()
    {
        others.push(head);
    }
    if let Some(upstream) = branch
        .upstream()
        .ok()
        .and_then(|upstream| upstream.get().target())
    {
        others.push(upstream);
    }
    if let Ok(branches) = repository.branches(Some(git2::BranchType::Local)) {
        for (other, _) in branches.flatten() {
            if other.get().name().ok() != Some(name.as_str())
                && let Some(target) = other.get().target()
            {
                others.push(target);
            }
        }
    }
    for other in others {
        let _ = walk.hide(other);
    }
    walk.flatten().count()
}

/// Whether a folder holds another repository, at its top or anywhere inside it.
fn contains_repository(folder: &Path) -> bool {
    ignore::WalkBuilder::new(folder)
        .standard_filters(false)
        .follow_links(false)
        .build()
        .flatten()
        .any(|entry| entry.depth() > 0 && entry.file_name() == ".git")
}

/// The most of a .gitignore file that is read or saved. Far more than any ignore list needs.
const GITIGNORE_LIMIT: usize = 1024 * 1024;

/// Where a .gitignore file is in a repo, where `file` is its path from the repo's root, such as `.gitignore` or
/// `src/.gitignore`. Only those files are touched: never one inside `.git`, nor one that is a symbolic link.
fn gitignore_path(git_path: &Path, file: &str) -> Result<PathBuf, String> {
    let relative = safe_relative_path(file)?;
    if relative.file_name().and_then(|name| name.to_str()) != Some(".gitignore") {
        return Err(format!("{} is not a .gitignore file", file));
    }
    if targets_git_dir(&relative) {
        return Err(format!(
            "Cannot change a file inside a .git folder: {}",
            file
        ));
    }
    let target = git_path.join(&relative);
    let parent = target.parent().unwrap_or(git_path);
    ensure_inside_root(git_path, parent)?;
    if crate::common::reaches_git_dir(git_path, parent) {
        return Err(format!(
            "Cannot change a file inside a .git folder: {}",
            file
        ));
    }
    if fs::symlink_metadata(&target).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(format!(
            "{} is a symbolic link, so it is not changed.",
            file
        ));
    }
    Ok(target)
}

/// The .gitignore files in a repo, by their paths from its root, sorted. Folders the ignore rules leave out, and the
/// build folders, are not searched.
fn list_gitignores(git_path: &Path) -> Vec<String> {
    let mut files = Vec::new();
    walk_project_files(git_path, COMMON_SKIP_DIRS, |path| {
        if path.file_name().and_then(|name| name.to_str()) == Some(".gitignore")
            && let Ok(relative) = path.strip_prefix(git_path)
        {
            files.push(relative.to_string_lossy().replace('\\', "/"));
        }
    });
    files.sort();
    files
}

/// A .gitignore file's text, or nothing when it does not exist yet, so one can be written for a new folder.
pub(crate) fn read_gitignore(git_path: &Path, file: &str) -> Result<String, String> {
    let target = gitignore_path(git_path, file)?;
    match fs::metadata(&target) {
        Ok(meta) if meta.len() > GITIGNORE_LIMIT as u64 => {
            Err(format!("{} is too large to edit here.", file))
        }
        Ok(_) => {
            fs::read_to_string(&target).map_err(|err| format!("Could not read {}: {}", file, err))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(format!("Could not read {}: {}", file, err)),
    }
}

pub(crate) fn save_gitignore(git_path: &Path, file: &str, contents: &str) -> Result<String, String> {
    let target = gitignore_path(git_path, file)?;
    if contents.len() > GITIGNORE_LIMIT {
        return Err(format!("{} is too large to save here.", file));
    }
    write_atomic(&target, contents.as_bytes())
        .map_err(|err| format!("Could not save {}: {}", file, err))?;
    Ok(format!("Saved {}", file))
}

/// Whether a path in a repo is ignored, and whether git tracks it. Tracked files stay in the repo whatever the rules say.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IgnoreCheck {
    pub ignored: bool,
    pub tracked: bool,
}

pub(crate) fn check_ignored(git_path: &Path, path: &str) -> Result<IgnoreCheck, String> {
    let relative = safe_relative_path(path)?;
    if targets_git_dir(&relative) {
        return Err(format!("{} is inside a .git folder.", path));
    }
    let repository = crate::common::open_repo(git_path).map_err(|e| e.to_string())?;
    let ignored = repository
        .is_path_ignored(&relative)
        .map_err(|e| e.to_string())?;
    let index = repository.index().map_err(|e| e.to_string())?;
    Ok(IgnoreCheck {
        ignored,
        tracked: index.get_path(&relative, 0).is_some(),
    })
}

pub(crate) async fn git_list_gitignores(
    repo: String,
    state: &CurrentProject,
) -> Result<Vec<String>, String> {
    let git_path = get_repo_path(&state, &repo)?;
    task::spawn_blocking(move || list_gitignores(&git_path))
        .await
        .map_err(|err| err.to_string())
}

pub(crate) async fn git_read_gitignore(
    repo: String,
    file: String,
    state: &CurrentProject,
) -> Result<String, String> {
    let git_path = get_repo_path(&state, &repo)?;
    task::spawn_blocking(move || read_gitignore(&git_path, &file))
        .await
        .map_err(|err| err.to_string())?
}

pub(crate) async fn git_save_gitignore(
    repo: String,
    file: String,
    contents: String,
    state: &CurrentProject,
) -> Result<String, String> {
    let git_path = get_repo_path(&state, &repo)?;
    task::spawn_blocking(move || save_gitignore(&git_path, &file, &contents))
        .await
        .map_err(|err| err.to_string())?
}

pub(crate) async fn git_check_ignored(
    repo: String,
    path: String,
    state: &CurrentProject,
) -> Result<IgnoreCheck, String> {
    let git_path = get_repo_path(&state, &repo)?;
    task::spawn_blocking(move || check_ignored(&git_path, &path))
        .await
        .map_err(|err| err.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// libgit2 is built to reach https and ssh remotes (2026-12-17: an update of its crate left both out unless asked
    /// for, so every pull, push and fetch failed with "there is no TLS stream available").
    #[test]
    fn git_reaches_https_and_ssh_remotes() {
        let version = git2::Version::get();
        assert!(version.https(), "no https");
        assert!(version.ssh(), "no ssh");
    }

    fn saved(path: &str) -> Project {
        Project {
            name: String::from("Saved"),
            path: String::from(path),
        }
    }

    /// A saved file that couldn't be read is read again, never answered with that error from memory, once it can be
    /// read at the same time and size.
    #[tokio::test]
    async fn a_saved_file_that_couldnt_be_read_is_read_again_once_readable_at_the_same_time_and_size() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let path = "/work/read-again";
        let file = format!("{}.enc", get_hash_code(path));
        let json = serde_json::json!({ "a": "kept" }).to_string();
        crate::appdata::save_json_to_local_storage("Project secrets", &app, json, &file).await.unwrap();
        let on_disk = app_data_dir(&app).unwrap().join(&file);
        let readable = fs::read(&on_disk).unwrap();
        let at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(2_000_000);
        let put = |bytes: &[u8]| {
            fs::write(&on_disk, bytes).unwrap();
            fs::File::options().write(true).open(&on_disk).unwrap().set_modified(at).unwrap();
        };
        // (Another key's file, then the same file put back as it was, as restoring it from aside does)
        put(&vec![7u8; readable.len()]);
        assert!(read_saved_project_values(&app, path).await.is_err());
        put(&readable);
        assert_eq!(read_saved_project_values(&app, path).await.unwrap().get("a"), Some(&serde_json::json!("kept")));
    }

    /// A saved project's values are read from this app's own data folder, never taken from another app's read of the
    /// same project's file that happened to have the same time and size.
    #[tokio::test]
    async fn saved_values_are_kept_apart_by_data_folder() {
        let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (first, _) = crate::app::tests::test_app(one.path());
        let (second, _) = crate::app::tests::test_app(two.path());
        let path = "/work/kept-apart";
        let file = format!("{}.enc", get_hash_code(path));
        let at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        for (app, value) in [(&first, "one"), (&second, "two")] {
            let json = serde_json::json!({ "a": value }).to_string();
            crate::appdata::save_json_to_local_storage("Project secrets", app, json, &file).await.unwrap();
            fs::File::options().write(true).open(app_data_dir(app).unwrap().join(&file)).unwrap().set_modified(at).unwrap();
        }
        assert_eq!(read_saved_project_values(&first, path).await.unwrap().get("a"), Some(&serde_json::json!("one")));
        assert_eq!(read_saved_project_values(&second, path).await.unwrap().get("a"), Some(&serde_json::json!("two")));
    }

    /// A repo is a folder inside its project: one named through a link that leads out of it is refused, for the open
    /// project and for another saved one.
    #[cfg(unix)]
    #[test]
    fn a_repo_named_through_a_link_out_of_the_project_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let outside = dir.path().join("elsewhere");
        fs::create_dir_all(root.join("libs/api")).unwrap();
        Repository::init(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("linked")).unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let path = root.to_string_lossy().replace('\\', "/");
        app.state::<CurrentProject>().lock().unwrap().path = path.clone();
        assert_eq!(repo_path_of(&app, ""), Ok(PathBuf::from(&path)));
        assert_eq!(repo_path_of(&app, "libs/api"), Ok(root.join("libs/api")));
        let err = repo_path_of(&app, "linked").unwrap_err();
        assert!(err.contains("isn't a folder inside the project"), "{err}");
        let (state, projects) = (app.state::<CurrentProject>(), app.state::<SharedProjects>());
        assert!(get_project_repo_path(&state, &projects, Some(&path), "linked").is_err());
        assert!(get_project_repo_path(&state, &projects, Some(&path), "libs/api").is_ok());
    }

    #[test]
    fn remote_messages_keep_why_a_push_was_refused_without_progress() {
        let said = "Resolving deltas:  50% (1/2)\rResolving deltas: 100% (2/2)\rResolving deltas: 100% (2/2), done.\n\
            error: GH013: Repository rule violations found for refs/heads/main.\n\
            \n\
            - Commits must have verified signatures.\n\
              Found 1 violation:\n\
            \n\
              abc1234\n\
            \n\
            - Commits must have verified signatures.\n";
        assert_eq!(
            remote_messages(said),
            vec![
                "error: GH013: Repository rule violations found for refs/heads/main.",
                "- Commits must have verified signatures.",
                "Found 1 violation:",
                "abc1234",
            ]
        );
    }

    #[test]
    fn project_root_is_the_open_project_when_none_is_named() {
        assert_eq!(project_root("/open", &[], None), Ok(PathBuf::from("/open")));
        assert!(project_root("", &[], None).is_err());
    }

    #[test]
    fn a_token_is_found_under_either_name_and_blank_ones_are_skipped() {
        let values = |pairs: &[(&str, &str)]| -> HashMap<String, Value> {
            pairs
                .iter()
                .map(|(key, value)| (key.to_string(), Value::from(*value)))
                .collect()
        };
        assert_eq!(
            token_in(&values(&[("git_pat", "a")]))
                .map(|pat| pat.token)
                .as_deref(),
            Some("a")
        );
        assert_eq!(
            token_in(&values(&[("github_pat", "b")]))
                .map(|pat| pat.token)
                .as_deref(),
            Some("b")
        );
        assert_eq!(
            token_in(&values(&[("git_pat", ""), ("github_pat", "b")]))
                .map(|pat| pat.token)
                .as_deref(),
            Some("b")
        );
        assert_eq!(
            token_in(&values(&[("git_pat", "a"), ("github_pat", "b")]))
                .map(|pat| pat.token)
                .as_deref(),
            Some("a")
        );
        assert_eq!(token_in(&values(&[("other", "c")])), None);
    }

    #[test]
    fn a_token_goes_only_to_its_server_over_https() {
        let values = |pairs: &[(&str, &str)]| -> HashMap<String, Value> {
            pairs
                .iter()
                .map(|(key, value)| (key.to_string(), Value::String(value.to_string())))
                .collect()
        };
        let github = token_in(&values(&[("git_pat", "a")])).unwrap();
        assert_eq!(github.host, "github.com");
        assert_eq!(
            github
                .for_url("https://github.com/owner/repo.git")
                .as_deref(),
            Ok("a")
        );
        assert_eq!(
            github
                .for_url("https://www.GitHub.com/owner/repo.git")
                .as_deref(),
            Ok("a")
        );
        for url in [
            "https://gitlab.attacker.tld/x.git",
            "https://github.com.attacker.tld/x.git",
            "http://github.com/owner/repo.git",
        ] {
            let err = github.for_url(url).unwrap_err();
            assert!(!err.contains("a\""), "{err}");
        }
        let gitlab = token_in(&values(&[
            ("git_pat", "b"),
            (PAT_HOST_KEY, " GitLab.Example.com "),
        ]))
        .unwrap();
        assert_eq!(gitlab.host, "gitlab.example.com");
        assert_eq!(
            gitlab
                .for_url("https://gitlab.example.com/g/p.git")
                .as_deref(),
            Ok("b")
        );
        assert!(gitlab.for_url("https://github.com/owner/repo.git").is_err());
        assert_eq!(gitlab.for_host("gitlab.example.com").as_deref(), Some("b"));
        assert_eq!(gitlab.for_host("github.com"), None);
    }

    #[test]
    fn project_root_can_be_another_saved_project() {
        let known = [saved("C:\\work\\first"), saved("/work/second")];
        assert_eq!(
            project_root("/open", &known, Some("/work/second")),
            Ok(PathBuf::from("/work/second"))
        );
        // Windows paths match either way the slashes are written.
        assert_eq!(
            project_root("/open", &known, Some("C:/work/first")),
            Ok(PathBuf::from("C:/work/first"))
        );
        assert_eq!(
            project_root("/open", &[], Some("/open")),
            Ok(PathBuf::from("/open"))
        );
    }

    #[test]
    fn project_root_refuses_a_folder_that_is_not_a_project() {
        let known = [saved("/work/second")];
        assert!(project_root("/open", &known, Some("/etc")).is_err());
        assert!(project_root("/open", &known, Some("")).is_err());
    }

    fn commit_all(repo: &Repository, message: &str) -> git2::Oid {
        let mut index = repo.index().unwrap();
        index
            .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
            .unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let signature = git2::Signature::now("Test", "test@example.com").unwrap();
        let parent = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
        let parents: Vec<&git2::Commit> = parent.iter().collect();
        repo.commit(
            Some("HEAD"),
            &signature,
            &signature,
            message,
            &tree,
            &parents,
        )
        .unwrap()
    }

    fn write(repo: &Repository, file: &str, contents: &str) {
        fs::write(repo.workdir().unwrap().join(file), contents).unwrap();
    }

    fn read(repo: &Repository, file: &str) -> String {
        fs::read_to_string(repo.workdir().unwrap().join(file)).unwrap()
    }

    fn fetch(repo: &Repository) {
        repo.find_remote("origin")
            .unwrap()
            .fetch(&["+refs/heads/*:refs/remotes/origin/*"], None, None)
            .unwrap();
    }

    /// An upstream repo and a clone of it, with one newer commit upstream that changes a.txt.
    fn upstream_and_clone(dir: &Path) -> (Repository, Repository) {
        let upstream = Repository::init(dir.join("upstream")).unwrap();
        write(&upstream, "a.txt", "one\n");
        write(&upstream, "other.txt", "original\n");
        commit_all(&upstream, "first");
        let local =
            Repository::clone(dir.join("upstream").to_str().unwrap(), dir.join("local")).unwrap();
        write(&upstream, "a.txt", "two\n");
        commit_all(&upstream, "second");
        fetch(&local);
        (upstream, local)
    }

    fn head_branch(repo: &Repository) -> String {
        repo.head().unwrap().shorthand().unwrap().to_string()
    }

    #[test]
    fn project_status_is_for_the_selected_repo_or_else_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let first = Repository::init(root.join("first")).unwrap();
        commit_all(&first, "start");
        let second = Repository::init(root.join("libs").join("second")).unwrap();
        let third = Repository::init(root.join("third")).unwrap();
        write(&first, "a.txt", "new\n");
        write(&second, "b.txt", "new\n");
        write(&second, "c.txt", "new\n");
        write(&third, "d.txt", "new\n");
        write(&third, "e.txt", "new\n");
        write(&third, "f.txt", "new\n");
        let none = std::collections::HashSet::new();
        let changes = |selected| project_git_status(&root, &none, selected).map(|s| s.changes);
        assert_eq!(changes(Some("third")), Some(3));
        assert_eq!(changes(Some("libs/second")), Some(2));
        assert_eq!(changes(Some("first")), Some(1));
        // With no choice, or one that is gone, it is the first repo the Git Controller lists.
        let first_listed = find_git_repos(&root)[0].clone();
        let expected = changes(Some(first_listed.as_str()));
        assert_eq!(changes(None), expected);
        assert_eq!(changes(Some("removed")), expected);
    }

    #[test]
    fn each_repo_in_a_project_has_its_own_status() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        write(&local, "mine.txt", "x\n");
        commit_all(&local, "mine");
        let other = Repository::init(dir.path().join("other")).unwrap();
        write(&other, "a.txt", "new\n");
        write(&other, "b.txt", "new\n");
        write(&other, "skip.txt", "new\n");
        let ignored = std::collections::HashSet::from([String::from("other/skip.txt")]);
        let statuses = repo_statuses(dir.path(), &ignored);
        assert_eq!(
            statuses.get("local"),
            Some(&ProjectGitStatus {
                changes: 0,
                ahead: 1,
                behind: 1
            })
        );
        assert_eq!(
            statuses.get("other"),
            Some(&ProjectGitStatus {
                changes: 2,
                ahead: 0,
                behind: 0
            })
        );
        assert!(statuses.contains_key("upstream"));
    }

    #[test]
    fn the_selected_repo_is_read_as_a_path_or_a_chosen_option() {
        let data = |value: Value| HashMap::from([(String::from("selectedGitRepo"), value)]);
        assert_eq!(
            selected_repo(&data(Value::from("third"))).as_deref(),
            Some("third")
        );
        assert_eq!(
            selected_repo(&data(
                serde_json::json!({ "value": "libs/second", "display": "libs/second" })
            ))
            .as_deref(),
            Some("libs/second")
        );
        assert_eq!(selected_repo(&data(Value::Null)), None);
        assert_eq!(selected_repo(&HashMap::new()), None);
    }

    #[test]
    fn project_changes_leave_out_ignored_files() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path()).unwrap();
        write(&repo, "a.txt", "new\n");
        write(&repo, "local.env", "secret\n");
        let ignored = ignored_files(&HashMap::from([(
            String::from("_gitIgnoreFiles"),
            serde_json::json!(["/local.env"]),
        )]));
        assert_eq!(
            project_git_status(dir.path(), &ignored, None).map(|s| s.changes),
            Some(1)
        );
    }

    #[test]
    fn a_project_with_no_changes_counts_zero_and_one_without_a_repo_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path().join("repo")).unwrap();
        write(&repo, "a.txt", "one\n");
        commit_all(&repo, "start");
        let none = std::collections::HashSet::new();
        assert_eq!(
            project_git_status(&dir.path().join("repo"), &none, None),
            Some(ProjectGitStatus::default())
        );
        std::fs::create_dir(dir.path().join("plain")).unwrap();
        assert_eq!(
            project_git_status(&dir.path().join("plain"), &none, None),
            None
        );
        assert_eq!(
            project_git_status(&dir.path().join("missing"), &none, None),
            None
        );
    }

    #[test]
    fn project_status_counts_commits_ahead_and_behind_the_last_fetch() {
        let dir = tempfile::tempdir().unwrap();
        let (upstream, local) = upstream_and_clone(dir.path());
        write(&local, "mine.txt", "x\n");
        commit_all(&local, "mine");
        write(&local, "theirs.txt", "y\n");
        let none = std::collections::HashSet::new();
        let root = dir.path().join("local");
        assert_eq!(
            project_git_status(&root, &none, None),
            Some(ProjectGitStatus {
                changes: 1,
                ahead: 1,
                behind: 1
            })
        );
        // Behind only changes once the remote is fetched.
        write(&upstream, "a.txt", "three\n");
        commit_all(&upstream, "third");
        assert_eq!(project_git_status(&root, &none, None).unwrap().behind, 1);
        assert_eq!(fetch_project_repos(&root, || None), 1);
        assert_eq!(project_git_status(&root, &none, None).unwrap().behind, 2);
    }

    #[test]
    fn fetching_skips_repos_without_an_origin_and_missing_projects() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path().join("plain")).unwrap();
        commit_all(&repo, "start");
        assert_eq!(fetch_project_repos(&dir.path().join("plain"), || None), 0);
        assert_eq!(fetch_project_repos(&dir.path().join("missing"), || None), 0);
    }

    /// A remote with another name than origin is fetched: the one the branch tracks, or every one when it tracks none.
    #[test]
    fn fetching_reaches_a_remote_named_other_than_origin() {
        let dir = tempfile::tempdir().unwrap();
        let upstream = Repository::init(dir.path().join("upstream")).unwrap();
        write(&upstream, "a.txt", "one\n");
        commit_all(&upstream, "first");
        let branch = head_branch(&upstream);
        let local = Repository::init(dir.path().join("local")).unwrap();
        local
            .remote("upstream", dir.path().join("upstream").to_str().unwrap())
            .unwrap();
        // Tracking nothing yet, every remote is fetched
        fetch_remotes(&local, || None).unwrap();
        let fetched = local
            .find_reference(&format!("refs/remotes/upstream/{branch}"))
            .unwrap()
            .target()
            .unwrap();
        let first = local.find_commit(fetched).unwrap();
        local.branch(&branch, &first, true).unwrap();
        local.set_head(&format!("refs/heads/{branch}")).unwrap();
        local
            .find_branch(&branch, git2::BranchType::Local)
            .unwrap()
            .set_upstream(Some(&format!("upstream/{branch}")))
            .unwrap();
        // Tracking upstream's branch, only upstream is fetched (a remote that can't be reached is left alone)
        local
            .remote("broken", dir.path().join("missing").to_str().unwrap())
            .unwrap();
        write(&upstream, "a.txt", "two\n");
        let second = commit_all(&upstream, "second");
        let root = dir.path().join("local");
        assert_eq!(fetch_project_repos(&root, || None), 1);
        assert_eq!(
            local
                .find_reference(&format!("refs/remotes/upstream/{branch}"))
                .unwrap()
                .target(),
            Some(second)
        );
    }

    /// Each result is handed on as soon as its job is done, not once the slowest is: here the second job only finishes
    /// once the first's result has been handed on.
    #[tokio::test]
    async fn each_result_is_handed_on_as_its_job_finishes() {
        let (tell, heard) = std::sync::mpsc::channel::<()>();
        let heard = Arc::new(Mutex::new(heard));
        type Job = Box<dyn FnOnce() -> Option<u32> + Send>;
        let jobs: Vec<(String, Job)> = vec![
            ("quick".into(), Box::new(|| Some(1))),
            (
                "slow".into(),
                Box::new(move || heard.lock().ok()?.recv_timeout(Duration::from_secs(60)).ok().map(|_| 2)),
            ),
        ];
        let tell = Mutex::new(tell);
        let results = run_together_each(jobs, |key, _| {
            if key == "quick" {
                let _ = tell.lock().unwrap().send(());
            }
        })
        .await;
        assert_eq!(results.get("slow"), Some(&2), "the slow job heard the quick one's result first");
    }

    /// Every project's status is sent as an event as it's read, for screens to show each without waiting for all.
    #[tokio::test(flavor = "multi_thread")]
    async fn each_projects_status_is_sent_as_its_read() {
        let dir = tempfile::tempdir().unwrap();
        let (app, host) = crate::app::tests::test_app(&dir.path().join("data"));
        for name in ["one", "two"] {
            let repo = Repository::init(dir.path().join(name)).unwrap();
            write(&repo, "a.txt", "one\n");
            commit_all(&repo, "start");
            let path = dir.path().join(name).to_string_lossy().replace('\\', "/");
            app.state::<SharedProjects>().lock().unwrap().push(crate::datatypes::Project::new(name, &path));
        }
        let all = get_project_git_status(None, app.clone(), app.state(), app.state()).await.unwrap();
        assert_eq!(all.len(), 2);
        let sent: Vec<String> = host
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|(event, _, _)| event == PROJECT_GIT_STATUS)
            .filter_map(|(_, payload, _)| payload["path"].as_str().map(|p| p.rsplit('/').next().unwrap_or(p).to_string()))
            .collect();
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert!(sent.contains(&"one".to_string()) && sent.contains(&"two".to_string()), "{sent:?}");
    }

    #[tokio::test]
    async fn jobs_run_together_and_each_result_is_kept_by_its_key() {
        let started = Arc::new(std::sync::Barrier::new(4));
        let jobs: Vec<_> = (0..6)
            .map(|at| {
                let started = started.clone();
                (format!("p{at}"), move || {
                    // The first four wait for one another, which only finishes when four run at once.
                    if at < 4 {
                        started.wait();
                    }
                    (at != 5).then_some(at * 10)
                })
            })
            .collect();
        let results = tokio::time::timeout(Duration::from_secs(60), run_together(jobs))
            .await
            .expect("they ran together");
        let mut keys: Vec<_> = results
            .iter()
            .map(|(key, value)| (key.clone(), *value))
            .collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                ("p0".into(), 0),
                ("p1".into(), 10),
                ("p2".into(), 20),
                ("p3".into(), 30),
                ("p4".into(), 40)
            ]
        );
    }

    #[test]
    fn pull_takes_the_branch_a_branch_tracks_whatever_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let (upstream, local) = upstream_and_clone(dir.path());
        let main = head_branch(&local);
        // "work" tracks origin's main branch under another name, as `git checkout -b work --track origin/main` does.
        let start = local.head().unwrap().peel_to_commit().unwrap();
        let mut work = local.branch("work", &start, false).unwrap();
        work.set_upstream(Some(&format!("origin/{}", main)))
            .unwrap();
        local.set_head("refs/heads/work").unwrap();
        // A branch named "work" on the remote, which must not be what is pulled.
        let upstream_head = upstream.head().unwrap().peel_to_commit().unwrap();
        upstream.branch("work", &upstream_head, false).unwrap();
        write(&upstream, "a.txt", "three\n");
        commit_all(&upstream, "third, on main");
        assert_eq!(
            upstream_of(&local, "work"),
            Some((String::from("origin"), main.clone()))
        );
        let tracking = fetch_upstream(&local, "work", || None).unwrap().unwrap();
        assert_eq!(tracking, format!("refs/remotes/origin/{}", main));
        integrate_from(&local, "work", &tracking).unwrap();
        assert_eq!(read(&local, "a.txt"), "three\n");
        // A branch that tracks nothing is left alone.
        local.branch("loose", &start, false).unwrap();
        assert_eq!(fetch_upstream(&local, "loose", || None).unwrap(), None);
    }

    #[test]
    fn fast_forward_pull_keeps_uncommitted_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        write(&local, "other.txt", "my work\n");
        let branch = head_branch(&local);
        let message = integrate_remote_branch(&local, &branch).unwrap();
        assert!(message.contains("Fast-forward"));
        assert_eq!(read(&local, "a.txt"), "two\n");
        assert_eq!(read(&local, "other.txt"), "my work\n");
    }

    #[test]
    fn fast_forward_pull_refuses_to_overwrite_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        write(&local, "a.txt", "my work\n");
        let before = local.head().unwrap().target();
        let branch = head_branch(&local);
        let err = integrate_remote_branch(&local, &branch).unwrap_err();
        assert_eq!(err, LOCAL_CHANGES_ERROR);
        assert_eq!(read(&local, "a.txt"), "my work\n");
        assert_eq!(local.head().unwrap().target(), before);
    }

    #[test]
    fn merging_pull_keeps_uncommitted_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        write(&local, "local.txt", "committed\n");
        commit_all(&local, "local commit");
        write(&local, "other.txt", "my work\n");
        let branch = head_branch(&local);
        let message = integrate_remote_branch(&local, &branch).unwrap();
        assert!(message.contains("merge"));
        assert_eq!(read(&local, "a.txt"), "two\n");
        assert_eq!(read(&local, "other.txt"), "my work\n");
        assert_eq!(local.state(), git2::RepositoryState::Clean);
    }

    #[test]
    fn merging_pull_refuses_to_overwrite_and_leaves_no_merge_in_progress() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        write(&local, "local.txt", "committed\n");
        commit_all(&local, "local commit");
        write(&local, "a.txt", "my work\n");
        let branch = head_branch(&local);
        assert!(integrate_remote_branch(&local, &branch).is_err());
        assert_eq!(read(&local, "a.txt"), "my work\n");
        assert_eq!(local.state(), git2::RepositoryState::Clean);
    }

    #[test]
    fn merge_conflicts_are_written_for_the_user_to_resolve() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        write(&local, "a.txt", "conflicting\n");
        commit_all(&local, "local commit");
        let branch = head_branch(&local);
        let err = integrate_remote_branch(&local, &branch).unwrap_err();
        assert!(err.contains("conflicts"));
        assert!(read(&local, "a.txt").contains("<<<<<<<"));
        assert_eq!(local.state(), git2::RepositoryState::Merge);
    }

    #[test]
    fn merging_a_branch_never_leaves_its_own_commits_out() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path().join("repo")).unwrap();
        write(&repo, "a.txt", "base\n");
        let base = commit_all(&repo, "base");
        let main = head_branch(&repo);
        let base_commit = repo.find_commit(base).unwrap();
        // origin/feature with a commit the local branch doesn't have.
        repo.branch("remote-work", &base_commit, false).unwrap();
        repo.set_head("refs/heads/remote-work").unwrap();
        write(&repo, "remote.txt", "remote\n");
        let remote = commit_all(&repo, "remote work");
        repo.reference("refs/remotes/origin/feature", remote, true, "test")
            .unwrap();
        // Local feature, still at the base: behind its remote, so the remote is merged.
        repo.branch("feature", &base_commit, false).unwrap();
        switch_branch(&repo, &main).unwrap();
        merge_branch_into_head(&repo, "feature").unwrap();
        assert_eq!(read(&repo, "remote.txt"), "remote\n");
        // Local feature with a commit of its own as well: diverged, so it is refused rather than either side left out.
        repo.set_head("refs/heads/feature").unwrap();
        repo.checkout_head(Some(git2::build::CheckoutBuilder::new().force()))
            .unwrap();
        write(&repo, "local.txt", "local\n");
        commit_all(&repo, "local work");
        repo.branch("main2", &base_commit, false).unwrap();
        switch_branch(&repo, "main2").unwrap();
        let err = merge_branch_into_head(&repo, "feature").unwrap_err();
        assert!(err.contains("have both changed"), "{err}");
        assert!(!dir.path().join("repo/local.txt").exists());
        // Its remote moved to include it: the local branch is behind no more, so it is merged as it is.
        let local_tip = repo.revparse_single("refs/heads/feature").unwrap().id();
        repo.reference("refs/remotes/origin/feature", base, true, "test")
            .unwrap();
        merge_branch_into_head(&repo, "feature").unwrap();
        assert_eq!(read(&repo, "local.txt"), "local\n");
        assert!(
            repo.graph_descendant_of(repo.head().unwrap().target().unwrap(), local_tip)
                .unwrap()
                || repo.head().unwrap().target().unwrap() == local_tip
        );
    }

    #[test]
    fn merge_branch_keeps_uncommitted_changes() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path().join("repo")).unwrap();
        write(&repo, "a.txt", "one\n");
        write(&repo, "other.txt", "original\n");
        let first = commit_all(&repo, "first");
        let main = head_branch(&repo);
        let commit = repo.find_commit(first).unwrap();
        repo.branch("feature", &commit, false).unwrap();
        repo.set_head("refs/heads/feature").unwrap();
        write(&repo, "a.txt", "two\n");
        commit_all(&repo, "feature work");
        switch_branch(&repo, &main).unwrap();
        write(&repo, "other.txt", "my work\n");
        merge_branch_into_head(&repo, "feature").unwrap();
        assert_eq!(read(&repo, "a.txt"), "two\n");
        assert_eq!(read(&repo, "other.txt"), "my work\n");
    }

    #[test]
    fn switching_to_a_remote_branch_keeps_unpushed_local_commits() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        let main = head_branch(&local);
        let start = local.head().unwrap().peel_to_commit().unwrap();
        local.branch("work", &start, false).unwrap();
        switch_branch(&local, "work").unwrap();
        write(&local, "unpushed.txt", "x\n");
        let unpushed = commit_all(&local, "unpushed");
        switch_branch(&local, &main).unwrap();
        // origin/work does not need to exist for the local branch check; make it exist.
        let tip = local.head().unwrap().peel_to_commit().unwrap();
        local
            .reference("refs/remotes/origin/work", tip.id(), true, "test")
            .unwrap();
        switch_branch(&local, "origin/work").unwrap();
        assert_eq!(head_branch(&local), "work");
        assert_eq!(local.head().unwrap().target(), Some(unpushed));
    }

    #[test]
    fn switching_branches_refuses_to_overwrite_changes() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path().join("repo")).unwrap();
        write(&repo, "a.txt", "one\n");
        let first = commit_all(&repo, "first");
        let main = head_branch(&repo);
        repo.branch("feature", &repo.find_commit(first).unwrap(), false)
            .unwrap();
        switch_branch(&repo, "feature").unwrap();
        write(&repo, "a.txt", "two\n");
        commit_all(&repo, "feature work");
        write(&repo, "a.txt", "my work\n");
        assert_eq!(
            switch_branch(&repo, &main).unwrap_err(),
            LOCAL_CHANGES_ERROR
        );
        assert_eq!(head_branch(&repo), "feature");
        assert_eq!(read(&repo, "a.txt"), "my work\n");
    }

    #[test]
    fn file_names_with_pattern_characters_are_treated_literally() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path().join("repo")).unwrap();
        for name in ["[id].tsx", "i.tsx"] {
            write(&repo, name, "original\n");
        }
        commit_all(&repo, "first");
        for name in ["[id].tsx", "i.tsx"] {
            write(&repo, name, "changed\n");
        }
        let diff = file_diff(&repo, "[id].tsx").unwrap();
        assert!(diff.contains("[id].tsx"));
        assert!(!diff.contains("b/i.tsx"));
        restore_file(&repo, "[id].tsx").unwrap();
        assert_eq!(read(&repo, "[id].tsx"), "original\n");
        assert_eq!(read(&repo, "i.tsx"), "changed\n");
    }

    #[test]
    fn restoring_a_file_also_clears_its_staged_change() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path().join("repo")).unwrap();
        write(&repo, "a.txt", "original\n");
        commit_all(&repo, "first");
        write(&repo, "a.txt", "staged\n");
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("a.txt")).unwrap();
        index.write().unwrap();
        restore_file(&repo, "a.txt").unwrap();
        assert_eq!(read(&repo, "a.txt"), "original\n");
        let statuses = repo.statuses(None).unwrap();
        assert_eq!(statuses.len(), 0);
    }

    fn all_changes(repo: &Repository) -> Vec<String> {
        let mut changes = collect_changes(repo).unwrap();
        changes.sort();
        changes
    }

    fn committed_files(repo: &Repository) -> Vec<String> {
        let tree = repo.head().unwrap().peel_to_tree().unwrap();
        let mut names: Vec<String> = tree
            .iter()
            .map(|entry| entry.name().unwrap().to_string())
            .collect();
        names.sort();
        names
    }

    fn new_repo(dir: &Path) -> Repository {
        let repo = Repository::init(dir.join("repo")).unwrap();
        write(&repo, "a.txt", "one\n");
        commit_all(&repo, "first");
        repo
    }

    fn root_of(repo: &Repository) -> PathBuf {
        repo.workdir().unwrap().to_path_buf()
    }

    fn files(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn commit_only_includes_the_selected_files() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        write(&repo, "b.txt", "b\n");
        write(&repo, "c.txt", "c\n");
        commit_files(&repo, &root_of(&repo), &files(&["b.txt"]), "msg").unwrap();
        assert_eq!(committed_files(&repo), ["a.txt", "b.txt"]);
        assert_eq!(all_changes(&repo), ["?? c.txt"]);
        assert_eq!(
            repo.head().unwrap().peel_to_commit().unwrap().message().ok(),
            Some("msg")
        );
    }

    #[test]
    fn commit_records_deleted_files() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        write(&repo, "b.txt", "b\n");
        commit_all(&repo, "second");
        fs::remove_file(root_of(&repo).join("b.txt")).unwrap();
        commit_files(&repo, &root_of(&repo), &files(&["b.txt"]), "remove").unwrap();
        assert_eq!(committed_files(&repo), ["a.txt"]);
    }

    #[test]
    fn commit_with_no_changes_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        let before = repo.head().unwrap().target();
        write(&repo, "b.txt", "b\n");
        let err = commit_files(&repo, &root_of(&repo), &[], "msg").unwrap_err();
        assert!(err.contains("no changes"));
        assert_eq!(repo.head().unwrap().target(), before);
    }

    #[test]
    fn commit_works_in_a_new_repository() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path().join("repo")).unwrap();
        write(&repo, "a.txt", "one\n");
        commit_files(&repo, &root_of(&repo), &files(&["a.txt"]), "first").unwrap();
        assert_eq!(committed_files(&repo), ["a.txt"]);
    }

    #[test]
    fn commit_refuses_paths_outside_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        assert!(commit_files(&repo, &root_of(&repo), &files(&["../x"]), "msg").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn commit_adds_a_broken_symbolic_link() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        std::os::unix::fs::symlink("missing-target", root_of(&repo).join("link")).unwrap();
        commit_files(&repo, &root_of(&repo), &files(&["link"]), "msg").unwrap();
        assert_eq!(committed_files(&repo), ["a.txt", "link"]);
    }

    #[test]
    fn finishing_a_merge_commits_with_both_parents() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        write(&local, "a.txt", "conflicting\n");
        commit_all(&local, "local commit");
        let branch = head_branch(&local);
        integrate_remote_branch(&local, &branch).unwrap_err();
        let root = root_of(&local);
        let err = commit_files(&local, &root, &files(&["a.txt"]), "merge").unwrap_err();
        assert!(err.contains("Conflict markers"));
        write(&local, "a.txt", "resolved\n");
        commit_files(&local, &root, &files(&["a.txt"]), "merge").unwrap();
        assert_eq!(
            local
                .head()
                .unwrap()
                .peel_to_commit()
                .unwrap()
                .parent_count(),
            2
        );
        assert_eq!(local.state(), git2::RepositoryState::Clean);
    }

    #[test]
    fn changes_report_each_kind_of_status() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        write(&repo, "gone.txt", "x\n");
        write(&repo, "staged.txt", "x\n");
        commit_all(&repo, "second");
        write(&repo, "a.txt", "changed\n");
        write(&repo, "new file.txt", "x\n");
        fs::remove_file(root_of(&repo).join("gone.txt")).unwrap();
        write(&repo, "staged.txt", "changed\n");
        write(&repo, "added.txt", "x\n");
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("staged.txt")).unwrap();
        index.add_path(Path::new("added.txt")).unwrap();
        index.write().unwrap();
        assert_eq!(
            all_changes(&repo),
            [
                " D gone.txt",
                " M a.txt",
                "?? new file.txt",
                "A  added.txt",
                "M  staged.txt"
            ]
        );
    }

    #[test]
    fn changes_list_files_inside_new_folders_and_skip_ignored_ones() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        write(&repo, ".gitignore", "skip.txt\n");
        commit_all(&repo, "ignore");
        fs::create_dir_all(root_of(&repo).join("sub/deep")).unwrap();
        write(&repo, "sub/deep/b.txt", "x\n");
        write(&repo, "skip.txt", "x\n");
        assert_eq!(all_changes(&repo), ["?? sub/deep/b.txt"]);
    }

    #[test]
    fn conflicts_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        write(&local, "a.txt", "conflicting\n");
        commit_all(&local, "local commit");
        let branch = head_branch(&local);
        integrate_remote_branch(&local, &branch).unwrap_err();
        assert_eq!(all_changes(&local), ["C  a.txt"]);
    }

    #[test]
    fn diff_keeps_lines_that_are_not_utf8() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        fs::write(root_of(&repo).join("a.txt"), b"caf\xE9 changed\n").unwrap();
        let diff = file_diff(&repo, "a.txt").unwrap();
        assert!(diff.contains("-one"));
        assert!(diff.contains("+caf\u{FFFD} changed"));
    }

    #[test]
    fn restoring_everything_removes_all_kinds_of_change() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        write(&repo, "a.txt", "changed\n");
        write(&repo, "untracked.txt", "x\n");
        fs::create_dir_all(root_of(&repo).join("new/deep")).unwrap();
        write(&repo, "new/deep/x.txt", "x\n");
        write(&repo, "staged-new.txt", "x\n");
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("staged-new.txt")).unwrap();
        index.write().unwrap();
        restore_all(&repo, &root_of(&repo), &[]).unwrap();
        assert_eq!(all_changes(&repo), Vec::<String>::new());
        assert_eq!(read(&repo, "a.txt"), "one\n");
        assert!(!root_of(&repo).join("staged-new.txt").exists());
    }

    #[test]
    fn a_branch_with_commits_nothing_else_has_is_unmerged() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("merged", &head, false).unwrap();
        repo.branch("ahead", &head, false).unwrap();
        repo.set_head("refs/heads/ahead").unwrap();
        write(&repo, "a.txt", "ahead\n");
        commit_all(&repo, "only on ahead");
        let main = repo
            .branches(Some(git2::BranchType::Local))
            .unwrap()
            .flatten()
            .map(|(branch, _)| branch.name().unwrap().to_string())
            .find(|name| name != "merged" && name != "ahead")
            .unwrap();
        repo.set_head(&format!("refs/heads/{}", main)).unwrap();
        let count = |name: &str| {
            unmerged_commits(
                &repo,
                &repo.find_branch(name, git2::BranchType::Local).unwrap(),
            )
        };
        assert_eq!(count("merged"), 0);
        assert_eq!(count("ahead"), 1);
    }

    #[test]
    fn restoring_everything_keeps_nested_repos_and_files_left_out_of_commits() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        // A repository inside this one, not yet ignored, with its own work.
        let nested = root_of(&repo).join("libs/second");
        fs::create_dir_all(&nested).unwrap();
        Repository::init(&nested).unwrap();
        fs::write(nested.join("work.txt"), "mine\n").unwrap();
        // Files the user always leaves out: a changed tracked one and an untracked one.
        write(&repo, "a.txt", "local setting\n");
        write(&repo, "local.env", "secret=1\n");
        write(&repo, "untracked.txt", "x\n");
        restore_all(
            &repo,
            &root_of(&repo),
            &["a.txt".into(), "local.env".into()],
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(nested.join("work.txt")).unwrap(),
            "mine\n"
        );
        assert!(nested.join(".git").exists());
        assert_eq!(read(&repo, "a.txt"), "local setting\n");
        assert_eq!(read(&repo, "local.env"), "secret=1\n");
        assert!(!root_of(&repo).join("untracked.txt").exists());
    }

    /// A file left out of commits that can't be put back after the reset is said, not reported as reverted.
    #[test]
    fn restoring_everything_says_which_kept_files_couldnt_be_put_back() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        // A tracked folder, conf, replaced by a kept file of that name: the reset brings the folder back in its way.
        fs::create_dir_all(root_of(&repo).join("conf")).unwrap();
        write(&repo, "conf/x.txt", "x\n");
        commit_all(&repo, "conf folder");
        fs::remove_dir_all(root_of(&repo).join("conf")).unwrap();
        write(&repo, "conf", "local setting\n");
        let err = restore_all(&repo, &root_of(&repo), &["conf".into()]).unwrap_err();
        assert!(
            err.contains("couldn't be put back: conf ("),
            "{err}"
        );
        assert!(!err.contains("successfully"), "{err}");
    }

    #[test]
    fn restoring_everything_ends_a_merge_in_progress() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        write(&local, "a.txt", "conflicting\n");
        let kept = commit_all(&local, "local commit");
        let branch = head_branch(&local);
        integrate_remote_branch(&local, &branch).unwrap_err();
        assert_eq!(local.state(), git2::RepositoryState::Merge);
        restore_all(&local, &root_of(&local), &[]).unwrap();
        assert_eq!(local.state(), git2::RepositoryState::Clean);
        assert_eq!(local.head().unwrap().target(), Some(kept));
        assert_eq!(read(&local, "a.txt"), "conflicting\n");
    }

    #[test]
    fn deleting_a_file_removes_it_and_any_staged_copy() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        write(&repo, "b.txt", "x\n");
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("b.txt")).unwrap();
        index.write().unwrap();
        delete_file(&repo, &root_of(&repo), "b.txt").unwrap();
        assert!(!root_of(&repo).join("b.txt").exists());
        assert_eq!(all_changes(&repo), Vec::<String>::new());
    }

    #[test]
    fn deleting_refuses_git_internals_and_outside_paths() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        let root = root_of(&repo);
        assert!(delete_file(&repo, &root, ".git/config").is_err());
        assert!(root.join(".git/config").exists());
        assert!(delete_file(&repo, &root, "../outside.txt").is_err());
        assert!(delete_file(&repo, &root, "missing.txt").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn deleting_a_symbolic_link_keeps_its_target() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        let outside = dir.path().join("outside.txt");
        fs::write(&outside, "keep\n").unwrap();
        std::os::unix::fs::symlink(&outside, root_of(&repo).join("link")).unwrap();
        delete_file(&repo, &root_of(&repo), "link").unwrap();
        assert!(fs::symlink_metadata(root_of(&repo).join("link")).is_err());
        assert_eq!(fs::read_to_string(outside).unwrap(), "keep\n");
    }

    #[cfg(unix)]
    #[test]
    fn deleting_through_a_link_to_the_git_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        let root = root_of(&repo);
        std::os::unix::fs::symlink(".git", root.join("g")).unwrap();
        assert!(delete_file(&repo, &root, "g/config").is_err());
        assert!(root.join(".git/config").exists());
    }

    #[cfg(unix)]
    #[test]
    fn deleting_through_a_linked_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        let outside = dir.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.txt"), "keep\n").unwrap();
        std::os::unix::fs::symlink(&outside, root_of(&repo).join("linked")).unwrap();
        assert!(delete_file(&repo, &root_of(&repo), "linked/keep.txt").is_err());
        assert!(outside.join("keep.txt").exists());
    }

    #[test]
    fn branches_list_local_and_remote_without_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        let main = head_branch(&local);
        create_branch(&local, "feature", "").unwrap();
        let info = list_branches(&local).unwrap();
        assert_eq!(info.current_branch, "feature");
        let names: Vec<&str> = info.branches.iter().map(|b| b.name.as_str()).collect();
        assert!(names.contains(&"feature"));
        assert!(names.contains(&main.as_str()));
        assert!(names.contains(&format!("origin/{}", main).as_str()));
        assert!(!names.contains(&"origin/HEAD"));
        assert_eq!(info.branches.iter().filter(|b| b.is_current).count(), 1);
        assert!(info.branches.iter().all(|b| b.updated_date.len() == 10));
    }

    /// Each branch says whether it's a remote's, by what it is rather than its name: a remote not named origin is
    /// remote, a local branch named `origin/...` is local (2026-12-10: the Git Controller guessed from `origin/`, so a
    /// remote named otherwise was described as local, and its Delete deleted the branch from the remote).
    #[test]
    fn branches_say_whether_they_are_a_remotes_by_their_kind_not_their_name() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        let main = head_branch(&local);
        let head = local.head().unwrap().peel_to_commit().unwrap();
        local.reference("refs/remotes/upstream/topic", head.id(), false, "test").unwrap();
        local.branch("origin/local-name", &head, false).unwrap();
        let info = list_branches(&local).unwrap();
        let remote = |name: &str| info.branches.iter().find(|b| b.name == name).map(|b| b.is_remote);
        assert_eq!(remote("upstream/topic"), Some(true));
        assert_eq!(remote(&format!("origin/{main}")), Some(true));
        assert_eq!(remote("origin/local-name"), Some(false));
        assert_eq!(remote(&main), Some(false));
        assert!(serde_json::to_value(&info.branches[0]).unwrap()["isRemote"].is_boolean());
    }

    #[test]
    fn a_branch_can_start_from_another_branch() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        let main = head_branch(&local);
        create_branch(&local, "from-remote", &format!("origin/{}", main)).unwrap();
        assert_eq!(head_branch(&local), "from-remote");
        assert_eq!(read(&local, "a.txt"), "two\n");
    }

    #[test]
    fn creating_a_branch_that_would_overwrite_changes_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        let main = head_branch(&local);
        write(&local, "a.txt", "my work\n");
        assert!(create_branch(&local, "bad", &format!("origin/{}", main)).is_err());
        assert_eq!(head_branch(&local), main);
        assert!(local.find_branch("bad", git2::BranchType::Local).is_err());
        assert_eq!(read(&local, "a.txt"), "my work\n");
    }

    #[test]
    fn creating_a_branch_that_exists_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        create_branch(&repo, "feature", "").unwrap();
        let main_tip = repo.head().unwrap().target();
        assert!(create_branch(&repo, "feature", "").is_err());
        assert_eq!(repo.head().unwrap().target(), main_tip);
    }

    #[test]
    fn switching_to_a_remote_branch_creates_a_tracking_branch() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        let tip = local.head().unwrap().peel_to_commit().unwrap();
        local
            .reference("refs/remotes/origin/topic/one", tip.id(), true, "test")
            .unwrap();
        switch_branch(&local, "origin/topic/one").unwrap();
        assert_eq!(head_branch(&local), "topic/one");
        let branch = local
            .find_branch("topic/one", git2::BranchType::Local)
            .unwrap();
        assert_eq!(
            branch.upstream().unwrap().name().unwrap(),
            "origin/topic/one"
        );
    }

    #[test]
    fn switching_to_an_unknown_branch_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        assert!(
            switch_branch(&repo, "nope")
                .unwrap_err()
                .contains("not found")
        );
    }

    #[test]
    fn remote_status_reports_ahead_and_behind() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        let status = remote_status(&local).unwrap();
        assert!(status.has_upstream);
        assert_eq!((status.ahead, status.behind), (0, 1));
        assert!(status.upstream_name.starts_with("origin/"));
        assert!(status.remote_url.contains("upstream"));
        write(&local, "local.txt", "x\n");
        commit_all(&local, "local");
        assert_eq!(remote_status(&local).unwrap().ahead, 1);
    }

    #[test]
    fn the_remote_url_shown_is_the_one_written_not_one_insteadof_rewrites_it_to() {
        let dir = tempfile::tempdir().unwrap();
        let (upstream, local) = upstream_and_clone(dir.path());
        let folder = upstream.path().to_string_lossy().to_string();
        let mut config = local.config().unwrap();
        config.set_str("remote.origin.url", "https://github.com/acme/storefront.git").unwrap();
        config.set_str(&format!("url.{folder}.insteadOf"), "https://github.com/acme/storefront.git").unwrap();
        let status = remote_status(&Repository::open(local.workdir().unwrap()).unwrap()).unwrap();
        assert_eq!(status.remote_url, "https://github.com/acme/storefront.git");
        assert!(status.has_upstream);
    }

    #[test]
    fn remote_status_with_no_remote_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        let status = remote_status(&repo).unwrap();
        assert!(!status.has_upstream);
        assert_eq!(status.remote_url, "");
    }

    #[test]
    fn push_updates_the_remote() {
        let dir = tempfile::tempdir().unwrap();
        let bare = Repository::init_bare(dir.path().join("remote.git")).unwrap();
        let local = new_repo(dir.path());
        local
            .remote("origin", dir.path().join("remote.git").to_str().unwrap())
            .unwrap();
        let branch = head_branch(&local);
        let refspec = format!("refs/heads/{0}:refs/heads/{0}", branch);
        let mut remote = local.find_remote("origin").unwrap();
        push_refspec(&mut remote, &refspec, || None).unwrap();
        let pushed = bare.find_branch(&branch, git2::BranchType::Local).unwrap();
        assert_eq!(pushed.get().target(), local.head().unwrap().target());
    }

    /// A Git server over HTTP on this computer that hangs up after each answer, as one does on a connection left idle
    /// while a large commit is packed. It says so only when asked to, and takes any push of `branch`.
    #[cfg(not(windows))]
    fn server_that_hangs_up(branch: String) -> String {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/repo.git", listener.local_addr().unwrap());
        let line = |text: &str| format!("{:04x}{text}", text.len() + 4);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = BufReader::new(stream.unwrap());
                let mut head = Vec::new();
                loop {
                    let mut text = String::new();
                    if stream.read_line(&mut text).unwrap_or(0) == 0 || text.trim().is_empty() {
                        break;
                    }
                    head.push(text.trim().to_lowercase());
                }
                let Some(first) = head.first() else { continue };
                let (kind, body) = if first.starts_with("get") {
                    let none = "0".repeat(40);
                    let refs = line(&format!("{none} capabilities^{{}}\0report-status delete-refs\n"));
                    ("advertisement", format!("{}0000{refs}0000", line("# service=git-receive-pack\n")))
                } else {
                    // The pack comes in chunks, the last of them empty.
                    loop {
                        let mut size = String::new();
                        stream.read_line(&mut size).unwrap();
                        let size = usize::from_str_radix(size.trim(), 16).unwrap();
                        stream.read_exact(&mut vec![0; size + 2]).unwrap();
                        if size == 0 {
                            break;
                        }
                    }
                    ("result", format!("{}{}0000", line("unpack ok\n"), line(&format!("ok refs/heads/{branch}\n"))))
                };
                let closing = if head.iter().any(|h| h == "connection: close") { "Connection: close\r\n" } else { "" };
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-git-receive-pack-{kind}\r\n{closing}Content-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                stream.get_mut().write_all(answer.as_bytes()).unwrap();
            }
        });
        url
    }

    #[cfg(not(windows))]
    #[test]
    fn a_push_reaches_a_server_that_hangs_up_while_the_commit_is_packed() {
        let dir = tempfile::tempdir().unwrap();
        let local = new_repo(dir.path());
        let branch = head_branch(&local);
        let mut remote = local.remote("origin", &server_that_hangs_up(branch.clone())).unwrap();
        push_refspec(&mut remote, &format!("refs/heads/{branch}:refs/heads/{branch}"), || None).unwrap();
    }

    #[test]
    fn a_lost_connection_says_what_happened_and_what_to_do() {
        use git2::{Error, ErrorClass, ErrorCode};
        let error = |class, message: &str| remote_error(Error::new(ErrorCode::GenericError, class, message));
        for (class, message) in [
            (ErrorClass::Ssl, "SSL error: error:00000000:lib(0)::reason(0)"),
            (ErrorClass::Net, "error receiving data from socket: Broken pipe"),
            (ErrorClass::Http, "unexpected EOF"),
        ] {
            let said = error(class, message);
            assert!(said.starts_with(CONNECTION_LOST_ERROR) && said.contains(message), "{said}");
        }
        assert!(!error(ErrorClass::Ssl, "the SSL certificate is invalid").contains(CONNECTION_LOST_ERROR));
    }

    #[test]
    fn push_that_is_not_a_fast_forward_fails() {
        let dir = tempfile::tempdir().unwrap();
        let (_upstream, local) = upstream_and_clone(dir.path());
        Repository::init_bare(dir.path().join("remote.git")).unwrap();
        local.remote_delete("origin").unwrap();
        local
            .remote("origin", dir.path().join("remote.git").to_str().unwrap())
            .unwrap();
        let branch = head_branch(&local);
        let refspec = format!("refs/heads/{0}:refs/heads/{0}", branch);
        write(&local, "x.txt", "1\n");
        let first = commit_all(&local, "one");
        let mut remote = local.find_remote("origin").unwrap();
        push_refspec(&mut remote, &refspec, || None).unwrap();
        // Rewrite history locally, so the remote has a commit this branch does not.
        local
            .find_commit(first)
            .unwrap()
            .parent(0)
            .and_then(|parent| local.reset(parent.as_object(), git2::ResetType::Hard, None))
            .unwrap();
        write(&local, "y.txt", "2\n");
        commit_all(&local, "two");
        let mut remote = local.find_remote("origin").unwrap();
        assert!(push_refspec(&mut remote, &refspec, || None).is_err());
    }

    #[test]
    fn credential_errors_are_recognized_by_the_frontend() {
        let err = git2::Error::from_str("too many redirects or authentication replays");
        assert_eq!(remote_error(err), CREDENTIALS_ERROR);
        let err = git2::Error::from_str(CREDENTIALS_ERROR);
        assert_eq!(remote_error(err), CREDENTIALS_ERROR);
        let err = git2::Error::from_str("network down");
        assert_ne!(remote_error(err), CREDENTIALS_ERROR);
    }

    /// Another project's token is listed by its project alone, never its value, and used here with its server.
    #[tokio::test]
    async fn another_projects_token_is_offered_by_name_and_used_with_its_server() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        for (name, token) in [("old", Some("ghp_moved")), ("bare", None)] {
            let path = dir.path().join(name).to_string_lossy().replace('\\', "/");
            app.state::<SharedProjects>().lock().unwrap().push(crate::datatypes::Project::new(name, &path));
            let mut data = ProjectData { id: crate::services::projects::project_id(&path), path: path.clone(), ..ProjectData::new() };
            if let Some(token) = token {
                data.data.insert(String::from("git_pat"), Value::String(String::from(token)));
                data.data.insert(String::from(PAT_HOST_KEY), Value::String(String::from("git.example.com")));
            }
            crate::services::projects::persist_project_data(data, &app).await.unwrap();
        }
        let listed = git_project_tokens(&app).await;
        let old = dir.path().join("old").to_string_lossy().replace('\\', "/");
        assert_eq!(listed, [serde_json::json!({ "name": "old", "path": old, "server": "git.example.com" })]);
        let patch = token_patch_from(&app, &old).await.unwrap();
        assert_eq!((patch.set["git_pat"].as_str(), patch.set[PAT_HOST_KEY].as_str()), (Some("ghp_moved"), Some("git.example.com")));
        let bare = dir.path().join("bare").to_string_lossy().to_string();
        assert!(token_patch_from(&app, &bare).await.unwrap_err().contains("no Git token of its own"));
        assert!(token_patch_from(&app, "/elsewhere").await.is_err(), "only a saved project's");
        // The open project isn't offered its own
        app.state::<CurrentProject>().lock().unwrap().path = old.clone();
        app.state::<CurrentProject>().lock().unwrap().id = crate::services::projects::project_id(&old);
        assert!(git_project_tokens(&app).await.is_empty());
    }

    /// A server that answers 404, as GitHub does for a private repo the token can't see, is explained: which token
    /// Git uses and where to set it, not the bare status code (2026-12-21).
    #[test]
    fn a_repo_the_token_cant_see_says_which_token_to_set() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut asked = Vec::new();
                let mut part = [0; 1024];
                while !asked.windows(4).any(|end| end == b"\r\n\r\n") {
                    match stream.read(&mut part) {
                        Ok(read) if read > 0 => asked.extend_from_slice(&part[..read]),
                        _ => break,
                    }
                }
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let repository = Repository::init(dir.path()).unwrap();
        repository.remote("origin", &format!("http://{address}/team/private.git")).unwrap();
        assert_eq!(fetch_remotes(&repository, || None).unwrap_err(), NO_ACCESS_ERROR);
    }

    #[test]
    fn pattern_characters_are_escaped() {
        assert_eq!(escape_pathspec("a[b]*?\\c.txt"), "a\\[b\\]\\*\\?\\\\c.txt");
        assert_eq!(escape_pathspec("plain/path.txt"), "plain/path.txt");
    }

    #[test]
    fn repositories_inside_a_repository_are_not_searched() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        Repository::init(&root).unwrap();
        Repository::init(root.join("nested")).unwrap();
        assert_eq!(find_git_repos(&root), [""]);
    }

    #[test]
    fn build_folders_are_not_searched_for_repositories() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        Repository::init(root.join("node_modules/pkg")).unwrap();
        Repository::init(root.join("target/x")).unwrap();
        Repository::init(root.join("apps/web")).unwrap();
        let expected = Path::new("apps").join("web").to_string_lossy().into_owned();
        assert_eq!(find_git_repos(&root), [expected]);
    }

    #[test]
    fn repositories_are_found_in_any_root_folder_and_through_git_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("build");
        Repository::init(root.join("app")).unwrap();
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("sub/.git"), "gitdir: ../elsewhere\n").unwrap();
        let mut repos = find_git_repos(&root);
        repos.sort();
        assert_eq!(repos, ["app", "sub"]);
    }

    #[test]
    fn repositories_are_listed_in_order_of_their_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("workspace");
        for name in ["zeta", "alpha", "mid/beta", "Mid2"] {
            Repository::init(root.join(name)).unwrap();
        }
        assert_eq!(find_git_repos(&root), ["Mid2", "alpha", "mid/beta", "zeta"].map(|p| p.replace('/', std::path::MAIN_SEPARATOR_STR)));
    }

    fn line_stats(repo: &Repository) -> Vec<(String, usize, usize, bool)> {
        let mut stats: Vec<_> = change_line_stats(repo)
            .unwrap()
            .into_iter()
            .map(|s| (s.path, s.additions, s.deletions, s.binary))
            .collect();
        stats.sort();
        stats
    }

    #[test]
    fn line_stats_count_modified_new_and_deleted_files() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        write(&repo, "gone.txt", "x\ny\nz\n");
        commit_all(&repo, "second");
        write(&repo, "a.txt", "one changed\ntwo\n");
        write(&repo, "new.txt", "1\n2\n3\n");
        fs::remove_file(root_of(&repo).join("gone.txt")).unwrap();
        assert_eq!(
            line_stats(&repo),
            [
                ("a.txt".to_string(), 2, 1, false),
                ("gone.txt".to_string(), 0, 3, false),
                ("new.txt".to_string(), 3, 0, false),
            ]
        );
    }

    #[test]
    fn line_stats_give_the_size_now_and_in_the_last_commit() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        write(&repo, "grow.txt", "12345");
        write(&repo, "gone.txt", "abc");
        commit_all(&repo, "second");
        write(&repo, "grow.txt", "1234567890");
        write(&repo, "new.txt", "xy");
        fs::remove_file(root_of(&repo).join("gone.txt")).unwrap();
        let mut sizes: Vec<_> = change_line_stats(&repo)
            .unwrap()
            .into_iter()
            .map(|s| (s.path, s.size, s.saved_size))
            .collect();
        sizes.sort();
        assert_eq!(
            sizes,
            [
                ("gone.txt".to_string(), None, Some(3)),
                ("grow.txt".to_string(), Some(10), Some(5)),
                ("new.txt".to_string(), Some(2), None),
            ]
        );
    }

    #[test]
    fn line_stats_combine_staged_and_unstaged_changes() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        write(&repo, "a.txt", "one\ntwo\n");
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("a.txt")).unwrap();
        index.write().unwrap();
        write(&repo, "a.txt", "one\ntwo\nthree\n");
        assert_eq!(line_stats(&repo), [("a.txt".to_string(), 2, 0, false)]);
    }

    #[test]
    fn line_stats_include_files_in_new_folders_and_skip_ignored_ones() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        write(&repo, ".gitignore", "skip.txt\n");
        commit_all(&repo, "ignore");
        fs::create_dir(root_of(&repo).join("folder")).unwrap();
        write(&repo, "folder/inner.txt", "a\nb\n");
        write(&repo, "skip.txt", "ignored\n");
        assert_eq!(
            line_stats(&repo),
            [("folder/inner.txt".to_string(), 2, 0, false)]
        );
    }

    #[test]
    fn line_stats_mark_binary_files_without_counting_lines() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        fs::write(
            root_of(&repo).join("image.bin"),
            [0u8, 159, 146, 150, 0, 1, 2],
        )
        .unwrap();
        assert_eq!(line_stats(&repo), [("image.bin".to_string(), 0, 0, true)]);
    }

    #[test]
    fn line_stats_work_before_the_first_commit() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path().join("empty")).unwrap();
        write(&repo, "first.txt", "a\nb\n");
        assert_eq!(line_stats(&repo), [("first.txt".to_string(), 2, 0, false)]);
    }

    #[test]
    fn line_stats_count_a_staged_rename_under_its_new_name() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        write(&repo, "old.txt", "1\n2\n3\n4\n5\n");
        commit_all(&repo, "second");
        fs::rename(
            root_of(&repo).join("old.txt"),
            root_of(&repo).join("new.txt"),
        )
        .unwrap();
        let mut index = repo.index().unwrap();
        index.remove_path(Path::new("old.txt")).unwrap();
        index.add_path(Path::new("new.txt")).unwrap();
        index.write().unwrap();
        assert_eq!(line_stats(&repo), [("new.txt".to_string(), 0, 0, false)]);
    }

    /// A repo with `core.ignorecase` on a case-sensitive file system, as one copied from Windows or macOS can be,
    /// makes libgit2 open a renamed file by its old name, which is gone. That file can't be counted, but the
    /// others still are, rather than the whole list failing (the Git Controller's counts and AI drafts need it).
    #[test]
    fn a_file_that_cannot_be_read_does_not_stop_the_others_being_counted() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        write(&repo, "cargo.toml", "[package]\n");
        commit_all(&repo, "second");
        repo.config()
            .unwrap()
            .set_bool("core.ignorecase", true)
            .unwrap();
        let repo = Repository::open(root_of(&repo)).unwrap();
        fs::remove_file(root_of(&repo).join("cargo.toml")).unwrap();
        write(&repo, "Cargo.toml", "[package]\nname = \"renamed\"\n");
        write(&repo, "a.txt", "one changed\ntwo\n");
        let stats = line_stats(&repo);
        assert!(
            stats.contains(&("a.txt".to_string(), 2, 1, false)),
            "{:?}",
            stats
        );
    }

    #[test]
    fn no_changes_means_no_line_stats() {
        let dir = tempfile::tempdir().unwrap();
        let repo = new_repo(dir.path());
        assert!(line_stats(&repo).is_empty());
    }

    /// A repo with one commit holding a.txt, and a name and email for stashing.
    fn repo_with_commit(dir: &Path) -> Repository {
        let repo = Repository::init(dir.join("repo")).unwrap();
        let mut config = repo.config().unwrap();
        config.set_str("user.name", "Test").unwrap();
        config.set_str("user.email", "test@example.com").unwrap();
        write(&repo, "a.txt", "one\n");
        commit_all(&repo, "first");
        repo
    }

    #[test]
    fn stash_sets_changes_aside_and_pop_brings_them_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = repo_with_commit(dir.path());
        write(&repo, "a.txt", "my work\n");
        stash_changes(&mut repo, "before pulling").unwrap();
        assert_eq!(read(&repo, "a.txt"), "one\n");
        let mut messages = Vec::new();
        repo.stash_foreach(|_, message, _| {
            messages.push(message.to_string());
            true
        })
        .unwrap();
        assert_eq!(messages.len(), 1);
        assert!(messages[0].contains("before pulling"));

        pop_stash(&mut repo).unwrap();
        assert_eq!(read(&repo, "a.txt"), "my work\n");
        let mut count = 0;
        repo.stash_foreach(|_, _, _| {
            count += 1;
            true
        })
        .unwrap();
        assert_eq!(count, 0, "a popped stash is dropped");
    }

    #[test]
    fn stash_with_no_message_still_stashes() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = repo_with_commit(dir.path());
        write(&repo, "a.txt", "my work\n");
        stash_changes(&mut repo, "").unwrap();
        assert_eq!(read(&repo, "a.txt"), "one\n");
    }

    #[test]
    fn stash_with_nothing_changed_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = repo_with_commit(dir.path());
        assert!(stash_changes(&mut repo, "").is_err());
    }

    #[test]
    fn pop_with_no_stash_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = repo_with_commit(dir.path());
        assert!(pop_stash(&mut repo).is_err());
    }

    #[test]
    fn pop_never_overwrites_uncommitted_work_and_keeps_the_stash() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = repo_with_commit(dir.path());
        write(&repo, "a.txt", "stashed work\n");
        stash_changes(&mut repo, "").unwrap();
        write(&repo, "a.txt", "newer work\n");
        assert!(pop_stash(&mut repo).is_err());
        assert_eq!(read(&repo, "a.txt"), "newer work\n");
        let mut count = 0;
        repo.stash_foreach(|_, _, _| {
            count += 1;
            true
        })
        .unwrap();
        assert_eq!(count, 1, "the stash is kept when it cannot be applied");
    }

    #[test]
    fn gitignore_files_are_listed_read_and_saved_and_nothing_else() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        Repository::init(root).unwrap();
        fs::write(root.join(".gitignore"), "target/\n").unwrap();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src").join(".gitignore"), "*.tmp\n").unwrap();
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join("target").join(".gitignore"), "*\n").unwrap();
        assert_eq!(list_gitignores(root), vec![".gitignore", "src/.gitignore"]);
        assert_eq!(read_gitignore(root, "src/.gitignore").unwrap(), "*.tmp\n");
        // A file not made yet reads as empty, so one can be written in a new folder.
        assert_eq!(read_gitignore(root, "docs/.gitignore").unwrap(), "");
        assert_eq!(
            save_gitignore(root, "docs/.gitignore", "*.log\n").unwrap(),
            "Saved docs/.gitignore"
        );
        assert_eq!(read_gitignore(root, "docs/.gitignore").unwrap(), "*.log\n");
        // Other files, git's own folder, and paths out of the repo are refused.
        assert!(read_gitignore(root, "src/main.rs").is_err());
        assert!(save_gitignore(root, "../.gitignore", "x").is_err());
        assert!(save_gitignore(root, ".git/.gitignore", "x").is_err());
        assert!(save_gitignore(root, "/etc/.gitignore", "x").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_gitignore_through_a_link_to_the_git_folder_is_never_touched() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        Repository::init(root).unwrap();
        fs::write(root.join(".git/info/.gitignore"), "keep").unwrap();
        std::os::unix::fs::symlink(".git", root.join("g")).unwrap();
        assert!(read_gitignore(root, "g/info/.gitignore").is_err());
        assert!(save_gitignore(root, "g/info/.gitignore", "x").is_err());
        assert_eq!(fs::read_to_string(root.join(".git/info/.gitignore")).unwrap(), "keep");
    }

    #[test]
    fn a_gitignore_symbolic_link_is_never_followed_or_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        Repository::init(root).unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), "keep").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path().join("secret.txt"), root.join(".gitignore"))
            .unwrap();
        #[cfg(unix)]
        {
            assert!(read_gitignore(root, ".gitignore").is_err());
            assert!(save_gitignore(root, ".gitignore", "x").is_err());
            assert_eq!(
                fs::read_to_string(outside.path().join("secret.txt")).unwrap(),
                "keep"
            );
        }
    }

    #[test]
    fn a_path_is_checked_for_ignore_rules_and_tracking() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let repository = Repository::init(root).unwrap();
        fs::write(root.join(".gitignore"), "*.log\n").unwrap();
        fs::write(root.join("build.log"), "x").unwrap();
        fs::write(root.join("kept.log"), "x").unwrap();
        let mut index = repository.index().unwrap();
        index.add_path(Path::new("kept.log")).unwrap();
        index.write().unwrap();
        assert_eq!(
            check_ignored(root, "build.log").unwrap(),
            IgnoreCheck {
                ignored: true,
                tracked: false
            }
        );
        // Tracked, so the rule does not hide it from git, though it still matches.
        assert_eq!(
            check_ignored(root, "kept.log").unwrap(),
            IgnoreCheck {
                ignored: true,
                tracked: true
            }
        );
        assert!(!check_ignored(root, "main.rs").unwrap().ignored);
        assert!(check_ignored(root, ".git/config").is_err());
    }
}
