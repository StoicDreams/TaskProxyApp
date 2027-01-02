//! Runs plugins with Extism, and answers what they ask of Task Proxy.
//!
//! A plugin has no WASI and no Extism HTTP or file access. Its only way out is the `taskproxy_host` import, which
//! takes one JSON request and returns `{"ok": ...}` or `{"error": "..."}`. [`CallContext::handle`] checks each request
//! against the plugin's manifest, so a plugin only reaches the hosts, variables, and files it declared.
use super::account::{self, AccountRequest};
use super::manifest::PluginManifest;
use crate::services::tasks::plugins::Change;
use crate::prelude::*;
use extism::{CompiledPlugin, Function, PTR, Plugin, PluginBuilder, UserData, Wasm};
use std::time::Instant;

/// The longest a single call into a plugin may run, not counting time spent waiting on its HTTP requests or on the
/// AI model (`Budget`).
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// The most redirects a plugin's `GET` with `redirect: "follow"` is sent on (the spec's `follow` redirects).
const MAX_REDIRECTS: usize = 5;
/// 64 KiB pages, so 64 MiB.
const MEMORY_PAGES: u32 = 1024;
/// The largest response body a plugin's HTTP request may receive.
pub(crate) const HTTP_MAX_BYTES: usize = 10 * 1024 * 1024;
/// The largest file a plugin may write to the project.
const FILE_MAX_BYTES: usize = 1024 * 1024;
/// The largest file a plugin may read from its folder in the project: as much as an HTTP answer may be.
const FILE_READ_MAX_BYTES: u64 = HTTP_MAX_BYTES as u64;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HttpRequest {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub body: Option<String>,
    /// `base64` answers with the body's bytes as base64, for images and other files that are not text. Since the spec
    /// added base64 bodies.
    #[serde(default)]
    pub encoding: Option<String>,
    /// `follow` follows a `GET`'s redirects (`follow_redirects`). Since the spec added redirects.
    #[serde(default)]
    pub redirect: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HttpResponse {
    pub status: u16,
    pub body: String,
    /// A redirect's `Location`, which only Task Proxy reads, to follow it when asked.
    #[serde(skip)]
    pub location: Option<String>,
}

/// Sends a plugin's HTTP requests, so tests can answer them without a network.
pub(crate) trait HttpSend: Send + Sync {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String>;
}

/// Writes with the AI model the user chose for plugins (`aiWrite`), so tests can answer without a provider.
pub(crate) trait AiSend: Send + Sync {
    /// What the model wrote following `instructions` with `text`, or why it can't, such as AI being off for plugins.
    fn write(&self, plugin: &str, instructions: &str, text: &str) -> Result<String, String>;
}

/// Task Proxy's own side of a call: the open project's items, and the services the user's account reaches, so tests can
/// answer without either.
pub(crate) trait AppSide: Send + Sync {
    /// The items of the project at `root` (`tasksRead`).
    fn tasks_read(&self, plugin: &str, root: &Path) -> Result<Value, String>;
    /// Makes changes to them (`tasksWrite`).
    fn tasks_write(&self, plugin: &str, root: &Path, changes: Vec<Change>) -> Result<Value, String>;
    /// Sends a request already found to be one of the service's (`accountRequest`), signed in as the user.
    fn account(&self, request: &AccountRequest) -> Result<HttpResponse, String>;
}

/// A call's 30 seconds of WebAssembly time: the time since it started, less the time spent waiting on what it asked
/// of Task Proxy (HTTP, the AI model), which doesn't count (spec 5.1).
#[derive(Default)]
pub(crate) struct Budget {
    state: Mutex<BudgetState>,
    changed: std::sync::Condvar,
}

#[derive(Default)]
struct BudgetState {
    waited: Duration,
    waiting_since: Option<Instant>,
    done: bool,
    /// When the call started, once watched.
    started: Option<Instant>,
}

/// The most a call may take in all, waits included: HTTP waits don't count toward its 30 seconds, so a plugin asking
/// one address after another could otherwise run for ever, holding its thread and compiled copy (notifications are
/// asked every two minutes, and each busy copy has another compiled).
pub(crate) const MOST_CALL: Duration = Duration::from_secs(300);

impl BudgetState {
    /// Whether a call started at `started` is over its time by `now`: `limit` of its own, or `MOST_CALL` in all.
    fn over(&self, started: Instant, now: Instant, limit: Duration) -> bool {
        self.used(started, now) >= limit || now.saturating_duration_since(started) >= MOST_CALL
    }

    /// The WebAssembly time used by `now` of a call started at `started`.
    fn used(&self, started: Instant, now: Instant) -> Duration {
        let waiting = self.waiting_since.map_or(Duration::ZERO, |since| now.saturating_duration_since(since));
        now.saturating_duration_since(started).saturating_sub(self.waited + waiting)
    }
}

impl Budget {
    /// Whether the call has used all `MOST_CALL`: then it asks nothing more (it's stopped once back in WebAssembly).
    fn out_of_time(&self) -> bool {
        self.state.lock().is_ok_and(|state| state.started.is_some_and(|started| started.elapsed() >= MOST_CALL))
    }

    /// Runs `wait`, something the plugin waits on, without counting its time.
    fn waiting<T>(&self, wait: impl FnOnce() -> T) -> T {
        if let Ok(mut state) = self.state.lock() {
            state.waiting_since = Some(Instant::now());
        }
        let answer = wait();
        if let Ok(mut state) = self.state.lock() {
            if let Some(since) = state.waiting_since.take() {
                state.waited += since.elapsed();
            }
            self.changed.notify_all();
        }
        answer
    }

    /// Stops the call with `cancel` once it has used `limit`, until `finish` is called.
    fn watch(self: &Arc<Self>, limit: Duration, cancel: extism::CancelHandle) -> std::thread::JoinHandle<()> {
        let budget = self.clone();
        let started = Instant::now();
        if let Ok(mut state) = self.state.lock() {
            state.started = Some(started);
        }
        std::thread::spawn(move || {
            let Ok(mut state) = budget.state.lock() else { return };
            loop {
                if state.done {
                    return;
                }
                let now = Instant::now();
                if state.over(started, now, limit) {
                    let _ = cancel.cancel();
                    return;
                }
                let whole_left = MOST_CALL.saturating_sub(now.saturating_duration_since(started));
                if state.waiting_since.is_some() {
                    // (Its own time doesn't count until the wait ends; the whole call's does)
                    state = match budget.changed.wait_timeout(state, whole_left) {
                        Ok((state, _)) => state,
                        Err(_) => return,
                    };
                    continue;
                }
                let used = state.used(started, now);
                state = match budget.changed.wait_timeout(state, (limit - used).min(whole_left)) {
                    Ok((state, _)) => state,
                    Err(_) => return,
                };
            }
        })
    }

    fn finish(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.done = true;
        }
        self.changed.notify_all();
    }
}

/// What a plugin asks of Task Proxy, by `op`. The SDK's `HostRequest` is the other side of this.
#[derive(Deserialize, Debug)]
#[serde(tag = "op", rename_all = "camelCase")]
enum HostRequest {
    Var {
        key: String,
    },
    StoreGet {
        key: String,
    },
    StoreSet {
        key: String,
        value: Option<Value>,
    },
    ProjectFileRead {
        path: String,
    },
    ProjectFileWrite {
        path: String,
        text: String,
    },
    CurrentBranch,
    Now,
    Http {
        request: HttpRequest,
    },
    /// Since the spec added `hostInfo`.
    HostInfo,
    /// Since the spec added `gitRemotes`.
    GitRemotes,
    /// Since the spec added `aiWrite`.
    AiWrite {
        instructions: String,
        text: String,
    },
    /// Since the spec added tasks.
    TasksRead,
    TasksWrite {
        changes: Vec<Change>,
    },
    /// Since the spec added the user's account.
    AccountRequest {
        request: AccountRequest,
    },
}

/// A plugin's own storage, kept in memory and saved encrypted after a call changes it.
#[derive(Default, Debug)]
pub(crate) struct PluginStore {
    pub values: HashMap<String, Value>,
    pub changed: bool,
}

/// Everything one call into a plugin may use.
pub(crate) struct CallContext {
    pub manifest: PluginManifest,
    /// The declared variables that have values, already looked up project first, then global.
    pub variables: HashMap<String, String>,
    pub store: Arc<Mutex<PluginStore>>,
    /// The open project's root, when one is open.
    pub project_root: Option<PathBuf>,
    /// The repo whose branch `currentBranch` reports.
    pub repo_path: Option<PathBuf>,
    /// That repo's folder relative to the project, `""` for the project's own: the Git Controller's selected repo.
    pub selected_repo: Option<String>,
    pub http: Arc<dyn HttpSend>,
    pub ai: Arc<dyn AiSend>,
    pub app: Arc<dyn AppSide>,
    /// The call's WebAssembly time, which waiting on HTTP and AI doesn't count toward.
    pub budget: Arc<Budget>,
}

/// The folder in the project a plugin may read and write: `.taskproxy/plugins/<id>`.
pub(crate) fn plugin_project_folder(id: &str) -> String {
    format!(".taskproxy/plugins/{}", id)
}

impl CallContext {
    /// The project whose items a plugin may `read` or `write`.
    fn tasks_root(&self, permission: &str) -> Result<&Path, String> {
        if !self.manifest.allows_tasks(permission) {
            return Err(format!("{} did not ask to {} the project's problems, solutions and tasks.", self.manifest.name, permission));
        }
        if self.budget.out_of_time() {
            return Err(String::from("The call has taken too long."));
        }
        self.project_root.as_deref().ok_or_else(|| String::from("No project is open."))
    }

    /// Answers one host request, as `{"ok": ...}` or `{"error": "..."}`.
    pub fn handle(&self, request: &[u8]) -> Vec<u8> {
        let answer = serde_json::from_slice::<HostRequest>(request)
            .map_err(|err| format!("Task Proxy did not understand the request: {}", err))
            .and_then(|request| self.answer(request));
        let value = match answer {
            Ok(value) => serde_json::json!({ "ok": value }),
            Err(error) => serde_json::json!({ "error": error }),
        };
        serde_json::to_vec(&value).unwrap_or_default()
    }

    fn answer(&self, request: HostRequest) -> Result<Value, String> {
        match request {
            HostRequest::Var { key } => {
                if !self.manifest.declares_variable(&key) {
                    return Err(format!(
                        "{} did not declare the variable {}.",
                        self.manifest.name, key
                    ));
                }
                Ok(self
                    .variables
                    .get(&key)
                    .cloned()
                    .map(Value::String)
                    .unwrap_or(Value::Null))
            }
            HostRequest::StoreGet { key } => {
                let store = self.store.lock().map_err(|err| err.to_string())?;
                Ok(store.values.get(&key).cloned().unwrap_or(Value::Null))
            }
            HostRequest::StoreSet { key, value } => {
                let mut store = self.store.lock().map_err(|err| err.to_string())?;
                match value {
                    Some(Value::Null) | None => store.values.remove(&key),
                    Some(value) => store.values.insert(key, value),
                };
                store.changed = true;
                Ok(Value::Null)
            }
            HostRequest::ProjectFileRead { path } => {
                let file = self.project_file(&path)?;
                if !file.is_file() {
                    return Ok(Value::Null);
                }
                ensure_inside_root(self.project_root.as_deref().unwrap_or(Path::new("")), &file)?;
                // (A repository can bring a file of any size there, and the whole of it would be held here)
                if fs::metadata(&file).map(|meta| meta.len()).unwrap_or(0) > FILE_READ_MAX_BYTES {
                    return Err(format!("{} is larger than 10 MB.", path));
                }
                fs::read_to_string(&file)
                    .map(Value::String)
                    .map_err(|err| format!("Could not read {}: {}", path, err))
            }
            HostRequest::ProjectFileWrite { path, text } => {
                if text.len() > FILE_MAX_BYTES {
                    return Err(format!("{} is larger than 1 MB.", path));
                }
                let file = self.project_file(&path)?;
                ensure_inside_root(self.project_root.as_deref().unwrap_or(Path::new("")), &file)?;
                write_atomic(&file, text.as_bytes())
                    .map_err(|err| format!("Could not write {}: {}", path, err))?;
                Ok(Value::Null)
            }
            HostRequest::CurrentBranch => {
                if !self.manifest.allows_git("currentBranch") {
                    return Err(format!(
                        "{} did not ask to read the current branch.",
                        self.manifest.name
                    ));
                }
                Ok(self
                    .repo_path
                    .as_deref()
                    .and_then(current_branch)
                    .map(Value::String)
                    .unwrap_or(Value::Null))
            }
            HostRequest::Now => Ok(Value::from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_millis() as u64)
                    .unwrap_or(0),
            )),
            HostRequest::HostInfo => Ok(serde_json::json!({
                "app": env!("CARGO_PKG_VERSION"),
                "spec": self.manifest.spec_version()?.to_string(),
                "platform": std::env::consts::OS,
            })),
            HostRequest::Http { request } => {
                self.check_url(&request.url)?;
                if self.budget.out_of_time() {
                    return Err(String::from("The call has taken too long."));
                }
                let response = self
                    .budget
                    .waiting(|| send_following(&*self.http, request))?;
                serde_json::to_value(response).map_err(|err| err.to_string())
            }
            HostRequest::GitRemotes => {
                if !self.manifest.allows_git("remotes") {
                    return Err(format!(
                        "{} did not ask to read the project's repos.",
                        self.manifest.name
                    ));
                }
                let root = self
                    .project_root
                    .as_deref()
                    .ok_or_else(|| String::from("No project is open."))?;
                serde_json::to_value(git_repos(root, self.selected_repo.as_deref()))
                    .map_err(|err| err.to_string())
            }
            HostRequest::AiWrite { instructions, text } => {
                if self.budget.out_of_time() {
                    return Err(String::from("The call has taken too long."));
                }
                if !self.manifest.allows_ai("write") {
                    return Err(format!(
                        "{} did not ask to write with AI.",
                        self.manifest.name
                    ));
                }
                let written = self
                    .budget
                    .waiting(|| self.ai.write(&self.manifest.name, &instructions, &text))?;
                Ok(Value::String(written))
            }
            HostRequest::TasksRead => {
                let root = self.tasks_root("read")?;
                self.budget.waiting(|| self.app.tasks_read(&self.manifest.id, root))
            }
            HostRequest::TasksWrite { changes } => {
                let root = self.tasks_root("write")?;
                self.budget.waiting(|| self.app.tasks_write(&self.manifest.id, root, changes))
            }
            HostRequest::AccountRequest { request } => {
                if !self.manifest.allows_account(&request.service) {
                    return Err(format!("{} did not ask to use {} with your account.", self.manifest.name, request.service));
                }
                account::check(&request)?;
                if self.budget.out_of_time() {
                    return Err(String::from("The call has taken too long."));
                }
                let response = self.budget.waiting(|| self.app.account(&request))?;
                serde_json::to_value(response).map_err(|err| err.to_string())
            }
        }
    }

    /// A path inside the plugin's own project folder.
    fn project_file(&self, path: &str) -> Result<PathBuf, String> {
        let root = self
            .project_root
            .as_ref()
            .ok_or_else(|| String::from("No project is open."))?;
        let relative = safe_relative_path(path)?;
        if relative.as_os_str().is_empty() || targets_git_dir(&relative) {
            return Err(format!("Invalid path: {}", path));
        }
        let folder = root.join(plugin_project_folder(&self.manifest.id));
        let file = folder.join(relative);
        // A repo can hold links: the plugin's folder, and anything on the way to it, must be the real folder, and the
        // file must stay inside it, or a link could send the plugin's files anywhere in the project, or into .git.
        let real_root = fs::canonicalize(root).map_err(|err| err.to_string())?;
        let mut existing = folder.as_path();
        while fs::symlink_metadata(existing).is_err() {
            existing = existing.parent().unwrap_or(root);
        }
        let resolved = fs::canonicalize(existing).map_err(|err| err.to_string())?;
        let expected = real_root.join(existing.strip_prefix(root).map_err(|err| err.to_string())?);
        if resolved != expected {
            return Err(format!(
                "{} can't use a linked folder for its files.",
                self.manifest.name
            ));
        }
        if folder.exists() {
            ensure_inside_root(&folder, &file)?;
        }
        Ok(file)
    }

    fn check_url(&self, url: &str) -> Result<(), String> {
        let parsed = reqwest::Url::parse(url).map_err(|_| format!("Invalid address: {}", url))?;
        if parsed.scheme() != "https" {
            return Err(format!(
                "Plugins can only use https addresses, not {}.",
                url
            ));
        }
        let host = parsed.host_str().unwrap_or("");
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(String::from(
                "Send credentials in a header, not in the address.",
            ));
        }
        // (A server the user named in a server variable, on the port it names; else a declared host, on 443)
        let port = parsed.port_or_known_default().unwrap_or(443);
        let own_server = self.manifest.permissions.variables.iter().filter(|v| v.server).filter_map(|v| self.variables.get(&v.key)).filter_map(|value| super::manifest::server_of(value)).any(|(server, server_port)| server == host.to_ascii_lowercase() && server_port == port);
        if own_server {
            return Ok(());
        }
        if !self.manifest.allows_host(host) {
            return Err(format!(
                "{} is not allowed to reach {}.",
                self.manifest.name, host
            ));
        }
        // (The host on https's own port: a host's other ports are other services, which the manifest didn't name)
        if parsed.port().is_some_and(|port| port != 443) {
            return Err(format!("{} may reach {} only on https's port, 443.", self.manifest.name, host));
        }
        Ok(())
    }
}

/// Sends a request, following a `GET`'s redirects when it asks to (the spec's `follow` redirects): at most `MAX_REDIRECTS`, each to an
/// https address with no user name or password, its headers sent only to the host the plugin named, and the last
/// response answered. The hosts it's sent on to need not be the plugin's, since it chose none of them and sends
/// them nothing of its own.
pub(crate) fn send_following(http: &dyn HttpSend, request: HttpRequest) -> Result<HttpResponse, String> {
    let follow = request.redirect.as_deref() == Some("follow") && request.method.eq_ignore_ascii_case("GET");
    let mut response = http.send(&request)?;
    if !follow {
        return Ok(response);
    }
    let first = reqwest::Url::parse(&request.url).map_err(|_| format!("Invalid address: {}", request.url))?;
    let mut at = first.clone();
    for _ in 0..MAX_REDIRECTS {
        let Some(location) = response.location.take().filter(|_| (300..400).contains(&response.status)) else {
            return Ok(response);
        };
        let next = at
            .join(&location)
            .map_err(|_| format!("The server sent the request on to an invalid address: {}", location))?;
        if next.scheme() != "https" {
            return Err(format!("The server sent the request on to {}, which isn't https.", next));
        }
        if !next.username().is_empty() || next.password().is_some() {
            return Err(String::from("The server sent the request on to an address with a user name or password."));
        }
        // (The host and port the plugin asked itself are ones it may reach, wherever they are: a server the user named
        // can be on their own network, and its redirects to itself, as `/logs` to `/logs/`, are followed as any are)
        let same_host = next.host_str() == first.host_str() && next.port_or_known_default() == first.port_or_known_default();
        if !same_host && !public_address(&next) {
            return Err(format!("The server sent the request on to {}, which is this computer or its network.", next.host_str().unwrap_or_default()));
        }
        let hop = HttpRequest {
            method: String::from("GET"),
            url: next.to_string(),
            headers: if same_host { request.headers.clone() } else { HashMap::new() },
            body: None,
            encoding: request.encoding.clone(),
            redirect: None,
        };
        response = http.send(&hop)?;
        at = next;
    }
    if response.location.is_some() && (300..400).contains(&response.status) {
        return Err(format!("The server sent the request on more than {} times.", MAX_REDIRECTS));
    }
    Ok(response)
}

/// Whether `url` is on the internet, not this computer or its network: a redirect a plugin follows goes only to such
/// a host, or a server the plugin may reach could send it on to the user's router, a local dev server or the company's
/// intranet and hand it what came back. (A public name can still resolve to a private address; this stops what the
/// address itself says.)
pub(crate) fn public_address(url: &reqwest::Url) -> bool {
    use std::net::IpAddr;
    let private_v4 = |ip: std::net::Ipv4Addr| {
        let [a, b, ..] = ip.octets();
        ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified() || ip.is_broadcast() || ip.is_documentation() || a == 0 || (a == 100 && (64..128).contains(&b)) || (a == 198 && (18..20).contains(&b)) || a >= 224
    };
    let private = |ip: IpAddr| match ip {
        IpAddr::V4(v4) => private_v4(v4),
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            v6.is_loopback() || v6.is_unspecified() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80 || (first & 0xff00) == 0xff00 || v6.to_ipv4_mapped().is_some_and(private_v4)
        }
    };
    match url.host() {
        Some(url::Host::Ipv4(ip)) => !private(IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => !private(IpAddr::V6(ip)),
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            const LOCAL: [&str; 9] = [".localhost", ".local", ".internal", ".lan", ".home", ".corp", ".intranet", ".home.arpa", ".localdomain"];
            name.contains('.') && name != "localhost" && !LOCAL.iter().any(|end| name.ends_with(end))
        }
        None => false,
    }
}

/// One of the open project's repos, as `gitRemotes` answers.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GitRepoInfo {
    pub repo: String,
    pub selected: bool,
    pub branch: Option<String>,
    pub remotes: Vec<GitRemoteInfo>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct GitRemoteInfo {
    pub name: String,
    pub url: String,
}

/// Every repo of the project the Git Controller lists, the project's own first, with which is selected (or the first,
/// when none is, as the Git Controller chooses), its branch and its remotes without user names or passwords.
pub(crate) fn git_repos(root: &Path, selected: Option<&str>) -> Vec<GitRepoInfo> {
    let repos: Vec<String> = crate::services::git_controller::find_git_repos(root)
        .into_iter()
        .map(|repo| repo.replace('\\', "/"))
        .collect();
    let chosen = selected
        .map(|s| s.replace('\\', "/"))
        .filter(|s| repos.contains(s))
        .or_else(|| repos.first().cloned());
    repos
        .iter()
        .map(|repo| {
            let path = if repo.is_empty() { root.to_path_buf() } else { root.join(repo) };
            let remotes = crate::common::open_repo(&path)
                .ok()
                .map(|repository| {
                    let names = repository.remotes().ok();
                    names
                        .iter()
                        .flat_map(|names| names.iter().flatten())
                        .filter_map(|name| {
                            let remote = repository.find_remote(name).ok()?;
                            Some(GitRemoteInfo { name: name.to_string(), url: without_userinfo(remote.url().ok()?) })
                        })
                        .collect()
                })
                .unwrap_or_default();
            GitRepoInfo {
                repo: repo.clone(),
                selected: chosen.as_deref() == Some(repo.as_str()),
                branch: current_branch(&path),
                remotes,
            }
        })
        .collect()
}

/// A remote's address without the user name and password some carry: `https://user:token@host/x` is
/// `https://host/x`, and `git@host:owner/name.git` is `host:owner/name.git`.
pub(crate) fn without_userinfo(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
            let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
            format!("{scheme}://{host}{path}")
        }
        // (The scp form, user@host:path, when the part before the first ':' names a user)
        None => match url.split_once(':') {
            Some((authority, path)) if authority.contains('@') && !authority.contains('/') => {
                format!("{}:{}", authority.rsplit_once('@').map_or(authority, |(_, host)| host), path)
            }
            _ => url.to_string(),
        },
    }
}

/// The branch HEAD points at, even before its first commit. `None` when HEAD is detached.
pub(crate) fn current_branch(repo: &Path) -> Option<String> {
    let repository = crate::common::open_repo(repo).ok()?;
    let head = repository.find_reference("HEAD").ok()?;
    head.symbolic_target().ok()??
        .strip_prefix("refs/heads/")
        .map(String::from)
}

/// Compiles a plugin once, so each call only creates a fresh instance.
/// Each call's time is kept by its `Budget`, not Extism's timeout, which would count the time spent waiting on HTTP.
pub(crate) fn compile(wasm: &[u8]) -> Result<CompiledPlugin, String> {
    let manifest = extism::Manifest::new([Wasm::data(wasm.to_vec())]).with_memory_max(MEMORY_PAGES);
    let host = Function::new(
        "taskproxy_host",
        [PTR],
        [PTR],
        UserData::new(()),
        |plugin, inputs, outputs, _| {
            let request: Vec<u8> = plugin.memory_get_val(&inputs[0])?;
            let context = plugin.host_context::<Arc<CallContext>>()?.clone();
            let answer = context.handle(&request);
            plugin.memory_set_val(&mut outputs[0], answer)?;
            Ok(())
        },
    );
    let builder = PluginBuilder::new(manifest)
        .with_wasi(false)
        .with_cache_disabled()
        .with_functions([host]);
    CompiledPlugin::new(builder).map_err(|err| format!("The plugin could not be loaded: {}", err))
}

/// Calls one of a plugin's exports with JSON input, and returns what it answered.
/// Blocks, so run it on a blocking thread.
pub(crate) fn call(
    compiled: &CompiledPlugin,
    export: &str,
    input: &Value,
    context: Arc<CallContext>,
) -> Result<Value, String> {
    call_within(compiled, export, input, context, CALL_TIMEOUT)
}

fn call_within(
    compiled: &CompiledPlugin,
    export: &str,
    input: &Value,
    context: Arc<CallContext>,
    limit: Duration,
) -> Result<Value, String> {
    let name = context.manifest.name.clone();
    let mut plugin = Plugin::new_from_compiled(compiled)
        .map_err(|err| format!("{} could not start: {}", name, err))?;
    if !plugin.function_exists(export) {
        return Err(format!("{} has no {} function.", name, export));
    }
    let input = serde_json::to_vec(input).map_err(|err| err.to_string())?;
    let budget = context.budget.clone();
    let watch = budget.watch(limit, plugin.cancel_handle());
    let output = plugin.call_with_host_context::<_, Vec<u8>, _>(export, input, context);
    budget.finish();
    let _ = watch.join();
    let output = output.map_err(|err| format!("{} stopped with an error: {}", name, describe(&err)))?;
    let mut answer: Value = serde_json::from_slice(&output)
        .map_err(|err| format!("{} answered with something that is not JSON: {}", name, err))?;
    if let Some(error) = answer.get("error") {
        return Err(error.as_str().unwrap_or("The plugin failed.").to_string());
    }
    Ok(answer.get_mut("ok").map(Value::take).unwrap_or(Value::Null))
}

fn describe(err: &extism::Error) -> String {
    let text = format!("{:#}", err);
    if text.contains("timeout") || text.contains("interrupt") {
        String::from("it took too long and was stopped")
    } else {
        text.lines().next().unwrap_or("unknown error").to_string()
    }
}

/// Sends plugin HTTP requests with the shared client, which follows no redirects, since a redirect could lead to
/// a host the plugin is not allowed to reach.
pub(crate) struct NetworkHttp;

static PLUGIN_CLIENT: std::sync::LazyLock<Option<reqwest::Client>> =
    std::sync::LazyLock::new(|| {
        crate::common::use_tls();
        reqwest::Client::builder()
            .user_agent("TaskProxy")
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .ok()
    });

/// Headers the connection itself sets, never a plugin: its `Host` would send the request to another site behind an
/// allowed host's address.
const MANAGED_HEADERS: [&str; 7] = ["host", "connection", "transfer-encoding", "content-length", "upgrade", "te", "trailer"];

/// The headers of a plugin's request that are sent: all but [`MANAGED_HEADERS`].
fn sent_headers(headers: &HashMap<String, String>) -> impl Iterator<Item = (&String, &String)> {
    headers.iter().filter(|(name, _)| !MANAGED_HEADERS.iter().any(|h| name.eq_ignore_ascii_case(h)))
}

impl HttpSend for NetworkHttp {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let client = PLUGIN_CLIENT
            .as_ref()
            .ok_or_else(|| String::from("HTTP is not available."))?;
        let method = reqwest::Method::from_bytes(request.method.to_ascii_uppercase().as_bytes())
            .map_err(|_| format!("Unknown HTTP method {}", request.method))?;
        let mut builder = client.request(method, &request.url);
        for (name, value) in sent_headers(&request.headers) {
            builder = builder.header(name, value);
        }
        if let Some(body) = &request.body {
            builder = builder.body(body.clone());
        }
        crate::app::block_on(async move {
            let mut response = builder.send().await.map_err(|err| {
                if err.is_timeout() {
                    String::from("The server took too long to answer.")
                } else {
                    // (Without its address, which can hold a key)
                    format!("Could not reach the server: {}", crate::common::with_causes(&err.without_url()))
                }
            })?;
            let status = response.status().as_u16();
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .map(String::from);
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|err| crate::common::with_causes(&err.without_url()))? {
                if body.len() + chunk.len() > HTTP_MAX_BYTES {
                    return Err(String::from("The server's answer was larger than 10 MB."));
                }
                body.extend_from_slice(&chunk);
            }
            Ok(HttpResponse {
                status,
                body: encode_body(&body, request.encoding.as_deref()),
                location,
            })
        })
    }
}

/// A response body as text, or as base64 when the plugin asked for that.
pub(crate) fn encode_body(body: &[u8], encoding: Option<&str>) -> String {
    match encoding {
        Some("base64") => general_purpose::STANDARD.encode(body),
        _ => String::from_utf8_lossy(body).into_owned(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// The test plugin built from TaskProxyPlugins/test-plugin. Rebuild it with scripts/build.ps1 there.
    pub(crate) const TEST_WASM: &[u8] =
        include_bytes!("../../tests/fixtures/plugins/test/plugin.wasm");
    pub(crate) const TEST_MANIFEST: &str =
        include_str!("../../tests/fixtures/plugins/test/plugin.json");

    pub(crate) struct FakeHttp(pub Mutex<Vec<HttpRequest>>);

    impl HttpSend for FakeHttp {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
            self.0.lock().unwrap().push(request.clone());
            Ok(HttpResponse {
                status: 200,
                body: format!("answer from {}", request.url),
                location: None,
            })
        }
    }

    /// Answers what the test plugin's AI writes, with what it was asked.
    pub(crate) struct FakeAi;

    impl AiSend for FakeAi {
        fn write(&self, plugin: &str, instructions: &str, text: &str) -> Result<String, String> {
            Ok(format!("{plugin} asked: {instructions} | {text}"))
        }
    }

    /// Stands in for Task Proxy: what it was asked, in order.
    #[derive(Default)]
    pub(crate) struct FakeApp(pub Mutex<Vec<String>>);

    impl AppSide for FakeApp {
        fn tasks_read(&self, plugin: &str, root: &Path) -> Result<Value, String> {
            self.0.lock().unwrap().push(format!("read {plugin} {}", root.display()));
            Ok(json!({ "items": [] }))
        }

        fn tasks_write(&self, plugin: &str, _root: &Path, changes: Vec<Change>) -> Result<Value, String> {
            self.0.lock().unwrap().push(format!("write {plugin} {}", changes.len()));
            Ok(json!([]))
        }

        fn account(&self, request: &AccountRequest) -> Result<HttpResponse, String> {
            self.0.lock().unwrap().push(format!("{} {}", request.method, request.path));
            Ok(HttpResponse { status: 200, body: String::from("{}"), location: None })
        }
    }

    /// A context for `manifest`, in a temp project with no repo, to answer host requests directly.
    fn context_for(manifest: &str, project: Option<PathBuf>, http: Arc<dyn HttpSend>) -> CallContext {
        CallContext {
            manifest: PluginManifest::parse(manifest).unwrap(),
            variables: HashMap::new(),
            store: Arc::new(Mutex::new(PluginStore::default())),
            project_root: project.clone(),
            repo_path: project,
            selected_repo: None,
            http,
            ai: Arc::new(FakeAi),
            app: Arc::new(FakeApp::default()),
            budget: Arc::default(),
        }
    }

    fn answer(context: &CallContext, request: Value) -> Value {
        serde_json::from_slice(&context.handle(request.to_string().as_bytes())).unwrap()
    }

    /// The project's items and the user's account are reached only by a plugin that asked for them, and the account only
    /// for the addresses of the service it asked for.
    #[test]
    fn items_and_the_account_are_reached_only_when_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let change = json!({ "op": "tasksWrite", "changes": [{ "op": "delete", "id": "p1", "version": "1" }] });
        let ask = |path: &str| json!({ "op": "accountRequest", "request": { "service": "task-story", "method": "GET", "path": path } });
        let plain = context_for(TEST_MANIFEST, Some(dir.path().to_path_buf()), Arc::new(FakeHttp(Mutex::default())));
        for request in [json!({ "op": "tasksRead" }), change.clone(), ask("sync")] {
            assert!(answer(&plain, request)["error"].as_str().unwrap().contains("did not ask"));
        }
        let mut manifest: Value = serde_json::from_str(TEST_MANIFEST).unwrap();
        manifest["permissions"]["tasks"] = json!(["read"]);
        manifest["permissions"]["account"] = json!(["task-story"]);
        let app = Arc::new(FakeApp::default());
        let mut context = context_for(&manifest.to_string(), Some(dir.path().to_path_buf()), Arc::new(FakeHttp(Mutex::default())));
        context.app = app.clone();
        assert_eq!(answer(&context, json!({ "op": "tasksRead" })), json!({ "ok": { "items": [] } }));
        assert!(answer(&context, change)["error"].as_str().unwrap().contains("did not ask to write"));
        assert_eq!(answer(&context, ask("sync")), json!({ "ok": { "status": 200, "body": "{}" } }));
        assert!(answer(&context, ask("../app/account"))["error"].is_string());
        assert_eq!(*app.0.lock().unwrap(), [format!("read test {}", dir.path().display()), String::from("GET sync")]);
    }

    struct Setup {
        compiled: CompiledPlugin,
        context: Arc<CallContext>,
        http: Arc<FakeHttp>,
        _dir: tempfile::TempDir,
    }

    fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let repository = git2::Repository::init(&project).unwrap();
        repository.set_head("refs/heads/TEST-7-login").unwrap();
        let http = Arc::new(FakeHttp(Mutex::new(Vec::new())));
        let context = Arc::new(CallContext {
            manifest: PluginManifest::parse(TEST_MANIFEST).unwrap(),
            variables: HashMap::from([
                ("test_site".to_string(), "https://a.example.com".to_string()),
                ("git_pat".to_string(), "never sent".to_string()),
            ]),
            store: Arc::new(Mutex::new(PluginStore::default())),
            project_root: Some(project.clone()),
            repo_path: Some(project),
            selected_repo: Some(String::new()),
            http: http.clone(),
            ai: Arc::new(FakeAi),
            app: Arc::new(FakeApp::default()),
            budget: Arc::default(),
        });
        Setup {
            compiled: compile(TEST_WASM).unwrap(),
            context,
            http,
            _dir: dir,
        }
    }

    impl CallContext {
        /// A copy of this context to change, for tests.
        fn clone_for_test(&self) -> CallContext {
            CallContext {
                manifest: self.manifest.clone(),
                variables: self.variables.clone(),
                store: self.store.clone(),
                project_root: self.project_root.clone(),
                repo_path: self.repo_path.clone(),
                selected_repo: self.selected_repo.clone(),
                http: self.http.clone(),
                ai: self.ai.clone(),
                app: self.app.clone(),
                budget: Arc::default(),
            }
        }
    }

    /// Runs the test plugin's `call` action, which makes one host call and returns its answer as text.
    fn host_call(setup: &Setup, params: Value) -> String {
        let request = json!({ "page": "home", "action": "call", "params": params });
        let answer = call(&setup.compiled, "action", &request, setup.context.clone()).unwrap();
        answer["ui"]["text"].as_str().unwrap().to_string()
    }

    #[cfg(unix)]
    #[test]
    fn a_plugins_files_stay_in_its_real_folder() {
        let setup = setup();
        let root = setup.context.project_root.clone().unwrap();
        let folder = root.join(plugin_project_folder(&setup.context.manifest.id));
        // Its own folder, real, works.
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(
            setup.context.project_file("data.json").unwrap(),
            folder.join("data.json")
        );
        assert!(setup.context.project_file(".git/config").is_err());
        // A repo's link from the plugin's folder to the project, or into .git, is refused.
        fs::remove_dir(&folder).unwrap();
        std::os::unix::fs::symlink(&root, &folder).unwrap();
        assert!(setup.context.project_file("data.json").is_err());
        fs::remove_file(&folder).unwrap();
        std::os::unix::fs::symlink(root.join(".git"), &folder).unwrap();
        assert!(setup.context.project_file("config").is_err());
        // A link on the way to it is refused too.
        fs::remove_file(&folder).unwrap();
        fs::remove_dir_all(root.join(".taskproxy")).unwrap();
        fs::create_dir_all(root.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere"), root.join(".taskproxy")).unwrap();
        assert!(setup.context.project_file("data.json").is_err());
    }

    #[test]
    fn a_page_renders_with_its_params() {
        let setup = setup();
        let answer = call(
            &setup.compiled,
            "render",
            &json!({ "page": "home", "params": { "key": "P-1" } }),
            setup.context.clone(),
        )
        .unwrap();
        assert_eq!(answer["type"], "stack");
        assert_eq!(answer["children"][1]["text"], r#"params: {"key":"P-1"}"#);
    }

    #[test]
    fn plugin_errors_come_back_as_messages() {
        let setup = setup();
        let err = call(
            &setup.compiled,
            "render",
            &json!({ "page": "nope" }),
            setup.context.clone(),
        )
        .unwrap_err();
        assert_eq!(err, "No page named nope");
        let err = call(
            &setup.compiled,
            "missing",
            &json!({}),
            setup.context.clone(),
        )
        .unwrap_err();
        assert!(err.contains("has no missing function"), "{}", err);
    }

    #[test]
    fn a_plugin_that_crashes_is_reported_and_the_next_call_still_works() {
        let setup = setup();
        let err = call(
            &setup.compiled,
            "render",
            &json!({ "page": "panic" }),
            setup.context.clone(),
        )
        .unwrap_err();
        assert!(err.contains("stopped with an error"), "{}", err);
        assert!(
            call(
                &setup.compiled,
                "render",
                &json!({ "page": "home" }),
                setup.context.clone()
            )
            .is_ok()
        );
    }

    #[test]
    fn only_declared_variables_are_readable() {
        let setup = setup();
        assert_eq!(
            host_call(&setup, json!({ "op": "var", "key": "test_site" })),
            r#"ok: "https://a.example.com""#
        );
        assert_eq!(
            host_call(&setup, json!({ "op": "var", "key": "test_token" })),
            "ok: null"
        );
        assert_eq!(
            host_call(&setup, json!({ "op": "var", "key": "git_pat" })),
            "error: Test Plugin did not declare the variable git_pat."
        );
    }

    #[test]
    fn storage_keeps_values_and_marks_itself_changed() {
        let setup = setup();
        assert_eq!(
            host_call(
                &setup,
                json!({ "op": "storeSet", "key": "views", "value": [1, 2] })
            ),
            r#"ok: "saved""#
        );
        assert_eq!(
            host_call(&setup, json!({ "op": "storeGet", "key": "views" })),
            "ok: [1,2]"
        );
        assert!(setup.context.store.lock().unwrap().changed);
        host_call(&setup, json!({ "op": "storeSet", "key": "views" }));
        assert_eq!(
            host_call(&setup, json!({ "op": "storeGet", "key": "views" })),
            "ok: null"
        );
    }

    #[test]
    fn project_files_stay_in_the_plugins_own_folder() {
        let setup = setup();
        assert_eq!(
            host_call(
                &setup,
                json!({ "op": "fileWrite", "key": "views.json", "text": "[]" })
            ),
            r#"ok: "written""#
        );
        let root = setup.context.project_root.clone().unwrap();
        assert_eq!(
            fs::read_to_string(root.join(".taskproxy/plugins/test/views.json")).unwrap(),
            "[]"
        );
        assert_eq!(
            host_call(&setup, json!({ "op": "fileRead", "key": "views.json" })),
            r#"ok: "[]""#
        );
        assert_eq!(
            host_call(&setup, json!({ "op": "fileRead", "key": "none.json" })),
            "ok: null"
        );
        for path in ["../Navigation.json", "../../.git/config", "/etc/passwd", ""] {
            let answer = host_call(
                &setup,
                json!({ "op": "fileWrite", "key": path, "text": "x" }),
            );
            assert!(answer.starts_with("error: "), "{} -> {}", path, answer);
        }
        assert!(!root.join(".taskproxy/Navigation.json").exists());
    }

    #[test]
    fn http_reaches_only_allowed_https_hosts() {
        let setup = setup();
        assert_eq!(
            host_call(
                &setup,
                json!({ "op": "http", "key": "https://a.example.com/rest" })
            ),
            r#"ok: {"body":"answer from https://a.example.com/rest","status":200}"#
        );
        for (url, error) in [
            ("http://a.example.com/rest", "only use https"),
            (
                "https://example.com/rest",
                "not allowed to reach example.com",
            ),
            ("https://a.example.com.evil.net/", "not allowed to reach"),
            ("https://user:pw@a.example.com/", "in a header"),
            ("https://a.example.com:8443/", "port, 443"),
            ("not a url", "Invalid address"),
        ] {
            let answer = host_call(&setup, json!({ "op": "http", "key": url }));
            assert!(answer.contains(error), "{} -> {}", url, answer);
        }
        assert_eq!(setup.http.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn the_current_branch_and_clock_are_available() {
        let setup = setup();
        assert_eq!(
            host_call(&setup, json!({ "op": "branch" })),
            r#"ok: "TEST-7-login""#
        );
        assert_eq!(host_call(&setup, json!({ "op": "now" })), "ok: true");
    }

    #[test]
    fn bodies_that_are_not_text_can_come_back_as_base64() {
        let png = [0x89u8, b'P', b'N', b'G', 0, 0xff];
        assert_eq!(encode_body(&png, Some("base64")), "iVBORwD/");
        assert_eq!(encode_body(b"plain", None), "plain");
        assert_eq!(encode_body(b"plain", Some("other")), "plain");
        let request: HttpRequest = serde_json::from_value(serde_json::json!({
            "method": "GET", "url": "https://a.example.com/x", "encoding": "base64"
        }))
        .unwrap();
        assert_eq!(request.encoding.as_deref(), Some("base64"));
    }

    #[test]
    fn host_info_names_the_app_spec_and_platform() {
        let setup = setup();
        let answer: Value =
            serde_json::from_slice(&setup.context.handle(br#"{"op":"hostInfo"}"#)).unwrap();
        assert_eq!(answer["ok"]["app"], env!("CARGO_PKG_VERSION"));
        // The test plugin names only apiVersion 1, which runs as the newest patch of the first spec line.
        assert_eq!(answer["ok"]["spec"], crate::plugins::spec::SPEC_VERSIONS[0]);
        assert_eq!(answer["ok"]["platform"], std::env::consts::OS);
        let unknown: Value =
            serde_json::from_slice(&setup.context.handle(br#"{"op":"processes"}"#)).unwrap();
        assert!(
            unknown["error"]
                .as_str()
                .unwrap()
                .contains("did not understand")
        );
    }

    #[test]
    fn branch_info_is_a_card_or_nothing() {
        let setup = setup();
        let card = call(
            &setup.compiled,
            "branch_info",
            &json!({ "branch": "TEST-7-login" }),
            setup.context.clone(),
        )
        .unwrap();
        assert_eq!(card["text"], "Branch TEST-7-login");
        let none = call(
            &setup.compiled,
            "branch_info",
            &json!({ "branch": "main" }),
            setup.context.clone(),
        )
        .unwrap();
        assert_eq!(none, Value::Null);
    }

    #[test]
    fn a_plugin_that_never_finishes_is_stopped() {
        let setup = setup();
        let err = call_within(
            &setup.compiled,
            "render",
            &json!({ "page": "spin" }),
            setup.context.clone(),
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(err.contains("took too long"), "{}", err);
        // (A call after it runs as usual)
        assert!(call(&setup.compiled, "render", &json!({ "page": "home" }), setup.context.clone()).is_ok());
    }

    /// Time spent waiting on HTTP or the AI model doesn't count toward a call's time (spec 5.1).
    #[test]
    fn waiting_on_task_proxy_does_not_count_toward_a_calls_time() {
        let started = Instant::now();
        let at = |secs: u64| started + Duration::from_secs(secs);
        let mut state = BudgetState::default();
        assert_eq!(state.used(started, at(10)), Duration::from_secs(10));
        // Waiting since 10 s: nothing more counts while it waits
        state.waiting_since = Some(at(10));
        assert_eq!(state.used(started, at(70)), Duration::from_secs(10));
        // A 60 s wait that ended counts for nothing
        state.waiting_since = None;
        state.waited = Duration::from_secs(60);
        assert_eq!(state.used(started, at(75)), Duration::from_secs(15));
        // But a call can't wait for ever: waits count toward the whole call's most
        assert!(!state.over(started, at(75), Duration::from_secs(30)));
        state.waiting_since = Some(at(75));
        assert!(!state.over(started, at(75) + MOST_CALL - Duration::from_secs(76), Duration::from_secs(30)));
        assert!(state.over(started, at(0) + MOST_CALL, Duration::from_secs(30)), "five minutes in all, waits included");
    }

    #[test]
    fn git_remotes_lists_the_projects_repos_without_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let own = git2::Repository::init(&root).unwrap();
        own.set_head("refs/heads/main").unwrap();
        own.remote("origin", "https://user:token@github.com/acme/app.git").unwrap();
        own.remote("mirror", "git@gitlab.com:acme/app.git").unwrap();
        let manifest = TEST_MANIFEST.replace(r#""git": ["currentBranch", "createBranch"]"#, r#""git": ["remotes"]"#);
        assert!(manifest.contains(r#"["remotes"]"#), "the test manifest names its git permissions");
        let mut context = context_for(&manifest, Some(root.clone()), Arc::new(FakeHttp(Mutex::new(Vec::new()))));
        context.selected_repo = Some(String::new());
        let listed = answer(&context, json!({ "op": "gitRemotes" }));
        assert_eq!(
            listed["ok"],
            json!([{ "repo": "", "selected": true, "branch": "main", "remotes": [
                { "name": "mirror", "url": "gitlab.com:acme/app.git" },
                { "name": "origin", "url": "https://github.com/acme/app.git" },
            ] }])
        );
        // Without the permission, or a project, it's refused
        let refused = context_for(TEST_MANIFEST, Some(root), Arc::new(FakeHttp(Mutex::new(Vec::new()))));
        assert!(answer(&refused, json!({ "op": "gitRemotes" }))["error"].as_str().unwrap().contains("did not ask to read the project's repos"));
        let no_project = context_for(&manifest, None, Arc::new(FakeHttp(Mutex::new(Vec::new()))));
        assert_eq!(answer(&no_project, json!({ "op": "gitRemotes" }))["error"], "No project is open.");
    }

    #[test]
    fn nested_repos_are_listed_with_the_one_selected() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        for repo in ["api", "web"] {
            git2::Repository::init(root.join(repo)).unwrap();
        }
        let listed = git_repos(&root, Some("web"));
        let shown: Vec<(&str, bool)> = listed.iter().map(|r| (r.repo.as_str(), r.selected)).collect();
        assert_eq!(shown, vec![("api", false), ("web", true)]);
        // None chosen, or one gone: the first, as the Git Controller shows
        assert!(git_repos(&root, Some("gone"))[0].selected);
    }

    #[test]
    fn user_names_and_passwords_are_left_out_of_remote_addresses() {
        assert_eq!(without_userinfo("https://x-access-token:abc@github.com/a/b.git"), "https://github.com/a/b.git");
        assert_eq!(without_userinfo("ssh://git@github.com:22/a/b"), "ssh://github.com:22/a/b");
        assert_eq!(without_userinfo("git@github.com:a/b.git"), "github.com:a/b.git");
        assert_eq!(without_userinfo("https://github.com/a/b"), "https://github.com/a/b");
        assert_eq!(without_userinfo("/srv/git/app.git"), "/srv/git/app.git");
    }

    #[test]
    fn ai_write_needs_its_permission_and_answers_what_was_written() {
        let manifest = TEST_MANIFEST.replace(r#""git": ["currentBranch", "createBranch"]"#, r#""git": [], "ai": ["write"]"#);
        let context = context_for(&manifest, None, Arc::new(FakeHttp(Mutex::new(Vec::new()))));
        assert_eq!(
            answer(&context, json!({ "op": "aiWrite", "instructions": "Describe it", "text": "diff" }))["ok"],
            "Test Plugin asked: Describe it | diff"
        );
        let refused = context_for(TEST_MANIFEST, None, Arc::new(FakeHttp(Mutex::new(Vec::new()))));
        assert!(answer(&refused, json!({ "op": "aiWrite", "instructions": "x", "text": "y" }))["error"].as_str().unwrap().contains("did not ask to write with AI"));
        // A refusal from the AI side, such as AI being off for plugins, is the plugin's error as it is
        struct Off;
        impl AiSend for Off {
            fn write(&self, _: &str, _: &str, _: &str) -> Result<String, String> {
                Err(String::from("Turn it on."))
            }
        }
        let mut off = context_for(&manifest, None, Arc::new(FakeHttp(Mutex::new(Vec::new()))));
        off.ai = Arc::new(Off);
        assert_eq!(answer(&off, json!({ "op": "aiWrite", "instructions": "x", "text": "y" }))["error"], "Turn it on.");
    }

    /// Answers by address: a redirect to `location`, or 200, keeping each request sent.
    struct Redirects(HashMap<&'static str, &'static str>, Mutex<Vec<HttpRequest>>);

    impl HttpSend for Redirects {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
            self.1.lock().unwrap().push(request.clone());
            Ok(match self.0.get(request.url.as_str()) {
                Some(location) => HttpResponse { status: 302, body: String::new(), location: Some(location.to_string()) },
                None => HttpResponse { status: 200, body: format!("at {}", request.url), location: None },
            })
        }
    }

    fn get(url: &str, follow: bool) -> HttpRequest {
        HttpRequest {
            method: String::from("GET"),
            url: url.to_string(),
            headers: HashMap::from([(String::from("Authorization"), String::from("Bearer t"))]),
            redirect: follow.then(|| String::from("follow")),
            ..Default::default()
        }
    }

    #[test]
    fn redirects_are_followed_only_when_asked_with_headers_kept_to_the_first_host() {
        let http = Redirects(
            HashMap::from([
                ("https://api.example.com/logs", "https://blobs.other.net/file?sig=1"),
                ("https://api.example.com/moved", "/logs"),
            ]),
            Mutex::new(Vec::new()),
        );
        // Not asked: the redirect is the answer
        let answered = send_following(&http, get("https://api.example.com/logs", false)).unwrap();
        assert_eq!(answered.status, 302);
        // Asked: followed to another host, which gets no headers
        let answered = send_following(&http, get("https://api.example.com/logs", true)).unwrap();
        assert_eq!((answered.status, answered.body.as_str()), (200, "at https://blobs.other.net/file?sig=1"));
        let sent = std::mem::take(&mut *http.1.lock().unwrap());
        assert!(sent[2].headers.is_empty(), "{:?}", sent[2]);
        // A relative address on the same host keeps them, through two hops
        send_following(&http, get("https://api.example.com/moved", true)).unwrap();
        let sent = std::mem::take(&mut *http.1.lock().unwrap());
        assert_eq!(sent.iter().map(|r| r.url.as_str()).collect::<Vec<_>>(), vec!["https://api.example.com/moved", "https://api.example.com/logs", "https://blobs.other.net/file?sig=1"]);
        assert!(!sent[1].headers.is_empty() && sent[2].headers.is_empty());
        // A POST isn't followed
        let mut post = get("https://api.example.com/logs", true);
        post.method = String::from("POST");
        assert_eq!(send_following(&http, post).unwrap().status, 302);
    }

    /// A server variable (the spec's server variables) lets a plugin reach the server the user named there, on the port named, and
    /// nothing else; a server is never a secret.
    #[test]
    fn a_server_the_user_names_is_reached_and_only_it() {
        let mut manifest: Value = serde_json::from_str(TEST_MANIFEST).unwrap();
        manifest["permissions"]["variables"] = json!([{ "key": "git_server", "label": "Server", "server": true }]);
        let mut context = (*setup().context).clone_for_test();
        context.manifest = PluginManifest::parse(&manifest.to_string()).unwrap();
        context.variables = HashMap::from([(String::from("git_server"), String::from("https://git.corp.internal:8443/"))]);
        assert!(context.check_url("https://git.corp.internal:8443/api/v4/projects").is_ok());
        assert!(context.check_url("https://git.corp.internal/api").unwrap_err().contains("not allowed"), "another port");
        assert!(context.check_url("https://other.corp.internal:8443/").unwrap_err().contains("not allowed"));
        assert!(context.check_url("https://a.example.com/").is_ok(), "its declared hosts still");
        context.variables.clear();
        assert!(context.check_url("https://git.corp.internal:8443/").is_err(), "nothing named: nothing reached");
        assert_eq!(super::super::manifest::server_of("git.corp.internal"), Some((String::from("git.corp.internal"), 443)));
        assert_eq!(super::super::manifest::server_of("http://git.corp.internal"), None);
        assert_eq!(super::super::manifest::server_of("https://me:pw@git.corp.internal"), None);
        manifest["permissions"]["variables"] = json!([{ "key": "git_server", "server": true, "secret": true }]);
        assert!(PluginManifest::parse(&manifest.to_string()).unwrap_err().contains("never a secret"));
    }

    #[test]
    fn a_plugin_never_sets_the_connections_own_headers() {
        let headers = HashMap::from([(String::from("HOST"), String::from("intranet.corp")), (String::from("Transfer-Encoding"), String::from("chunked")), (String::from("Authorization"), String::from("Bearer t"))]);
        let sent: Vec<&str> = sent_headers(&headers).map(|(name, _)| name.as_str()).collect();
        assert_eq!(sent, vec!["Authorization"]);
    }

    #[test]
    fn redirects_never_lead_to_this_computer_or_its_network() {
        for local in ["https://localhost:8443/x", "https://127.0.0.1/x", "https://192.168.1.1/", "https://10.0.0.5/", "https://169.254.169.254/latest", "https://[::1]/", "https://[fd00::1]/", "https://[::ffff:192.168.1.1]/", "https://intranet/x", "https://nas.local/", "https://db.corp/", "https://100.64.0.1/"] {
            let http = Redirects(HashMap::from([("https://api.example.com/x", local)]), Mutex::new(Vec::new()));
            let err = send_following(&http, get("https://api.example.com/x", true)).unwrap_err();
            assert!(err.contains("this computer or its network"), "{local}: {err}");
            assert_eq!(http.1.lock().unwrap().len(), 1, "{local}: never sent on");
        }
        for public in ["https://blobs.other.net/a", "https://8.8.8.8/", "https://[2606:4700::1111]/"] {
            assert!(public_address(&reqwest::Url::parse(public).unwrap()), "{public}");
        }
    }

    /// A server the user named on their own network sends a request on to itself, and it's followed there with the
    /// plugin's headers; sent on to another address of that network, it's refused as before.
    #[test]
    fn a_redirect_to_the_host_the_plugin_asked_is_followed_on_the_users_own_network() {
        let http = Redirects(
            HashMap::from([
                ("https://git.corp.internal:8443/logs", "/logs/"),
                ("https://git.corp.internal:8443/elsewhere", "https://wiki.corp.internal:8443/x"),
                ("https://git.corp.internal:8443/port", "https://git.corp.internal/x"),
            ]),
            Mutex::new(Vec::new()),
        );
        let answered = send_following(&http, get("https://git.corp.internal:8443/logs", true)).unwrap();
        assert_eq!((answered.status, answered.body.as_str()), (200, "at https://git.corp.internal:8443/logs/"));
        let sent = std::mem::take(&mut *http.1.lock().unwrap());
        assert!(!sent[1].headers.is_empty(), "its own host keeps the headers");
        for other in ["https://git.corp.internal:8443/elsewhere", "https://git.corp.internal:8443/port"] {
            let err = send_following(&http, get(other, true)).unwrap_err();
            assert!(err.contains("this computer or its network"), "{other}: {err}");
        }
    }

    /// A file a repository brought into the plugin's folder is read only up to the most a plugin is handed at once.
    #[test]
    fn a_plugins_file_larger_than_it_may_read_is_refused() {
        let setup = setup();
        let root = setup.context.project_root.clone().unwrap();
        let folder = root.join(plugin_project_folder(&setup.context.manifest.id));
        fs::create_dir_all(&folder).unwrap();
        // (Sparse: its length without its bytes)
        fs::File::create(folder.join("huge.json")).unwrap().set_len(FILE_READ_MAX_BYTES + 1).unwrap();
        fs::write(folder.join("small.json"), "[]").unwrap();
        let read = |path: &str| answer(&setup.context, json!({ "op": "projectFileRead", "path": path }));
        assert_eq!(read("huge.json")["error"], "huge.json is larger than 10 MB.");
        assert_eq!(read("small.json")["ok"], "[]");
    }

    #[test]
    fn redirects_stop_at_five_and_never_leave_https() {
        let loop_http = Redirects(HashMap::from([("https://a.example.com/x", "https://a.example.com/x")]), Mutex::new(Vec::new()));
        let err = send_following(&loop_http, get("https://a.example.com/x", true)).unwrap_err();
        assert!(err.contains("more than 5"), "{err}");
        assert_eq!(loop_http.1.lock().unwrap().len(), 6);
        let plain = Redirects(HashMap::from([("https://a.example.com/x", "http://a.example.com/y")]), Mutex::new(Vec::new()));
        assert!(send_following(&plain, get("https://a.example.com/x", true)).unwrap_err().contains("isn't https"));
        let creds = Redirects(HashMap::from([("https://a.example.com/x", "https://u:p@b.example.com/")]), Mutex::new(Vec::new()));
        assert!(send_following(&creds, get("https://a.example.com/x", true)).unwrap_err().contains("user name or password"));
    }
}
