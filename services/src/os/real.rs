//! This computer, as the app asks it (`Os`). Its own checks start real programs and read the real system, so they're
//! in the end-to-end tests (`e2e/`), never this crate's; only what's worked out here without the system is tested here.

use super::*;
use std::process::Stdio;
use std::sync::{LazyLock, Mutex};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// No window for a program started on Windows.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// A console window of its own for a program started on Windows.
#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

/// This computer.
#[derive(Default)]
pub struct ThisComputer {
    /// PowerShell's program once found, since each look starts programs.
    pwsh: Mutex<Option<String>>,
}

impl ThisComputer {
    /// Whether `spec` is a script for Proxy Terminal, which runs in Task Proxy itself.
    fn runs_here(&self, spec: &Spec) -> bool {
        let asks = spec.args.first().is_some_and(|arg| arg == crate::services::script_shell::PROXY_TERMINAL_ARG);
        asks && proxy::asked(spec, self.own_program().as_deref())
    }
}

/// The whole environment `spec` starts with, as `command` gives it.
fn whole_env(spec: &Spec) -> Vec<(String, String)> {
    let text = |name: OsString, value: OsString| (name.to_string_lossy().into_owned(), value.to_string_lossy().into_owned());
    let start = if spec.start_env == StartEnv::Empty { Vec::new() } else { std::env::vars_os().map(|(name, value)| text(name, value)).collect() };
    let mut changes = if spec.start_env == StartEnv::User { crate::user_env::user_env() } else { Vec::new() };
    changes.extend(spec.env.iter().cloned());
    proxy::environment(start, &changes, cfg!(windows))
}

/// `spec` as a command, its environment and folder set, with no window on Windows unless it asks for one.
fn command(spec: &Spec) -> std::process::Command {
    let mut command = std::process::Command::new(&spec.program);
    command.args(&spec.args);
    match spec.start_env {
        StartEnv::User => crate::user_env::apply(&mut command),
        StartEnv::Own => {}
        StartEnv::Empty => {
            command.env_clear();
        }
    }
    for (name, value) in &spec.env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    if let Some(cwd) = &spec.cwd {
        command.current_dir(cwd);
    }
    let stdio = |io: Io| match io {
        Io::Null => Stdio::null(),
        Io::Piped => Stdio::piped(),
    };
    command
        .stdin(stdio(spec.stdin))
        .stdout(stdio(spec.stdout))
        .stderr(stdio(spec.stderr));
    #[cfg(unix)]
    if spec.own_group || spec.tree {
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
    }
    #[cfg(windows)]
    command.creation_flags(if spec.new_console {
        CREATE_NEW_CONSOLE
    } else {
        CREATE_NO_WINDOW
    });
    command
}

impl Os for ThisComputer {
    fn user_env(&self) -> Vec<(String, Option<String>)> {
        crate::user_env::user_env()
    }

    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn home(&self) -> Option<PathBuf> {
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn host_env(&self) -> Vec<(String, Option<String>)> {
        crate::common::host_env().to_vec()
    }

    fn host_name(&self) -> Option<String> {
        sysinfo::System::host_name().ok()
    }

    fn own_program(&self) -> Option<String> {
        Some(running_program(std::env::current_exe().ok()?, std::process::id()).to_string_lossy().into_owned())
    }

    fn os_release(&self) -> Option<String> {
        if cfg!(target_os = "linux") { std::fs::read_to_string("/etc/os-release").ok() } else { None }
    }

    fn start(&self, spec: &Spec) -> io::Result<Started> {
        if self.runs_here(spec) {
            let run = proxy::start_piped(Arc::new(ThisComputer::default()), None, spec, whole_env(spec))?;
            return Ok(Started {
                stdin: run.stdin.map(|pipe| Box::new(tokio::fs::File::from_std(pipe)) as WritePipe),
                stdout: run.stdout.map(|pipe| Box::new(tokio::fs::File::from_std(pipe)) as ReadPipe),
                stderr: run.stderr.map(|pipe| Box::new(tokio::fs::File::from_std(pipe)) as ReadPipe),
                process: Box::new(run.process),
            });
        }
        let mut command = tokio::process::Command::from(command(spec));
        command.kill_on_drop(spec.end_on_drop && !spec.tree);
        let mut child = command.spawn()?;
        let stdin = child.stdin.take().map(|pipe| Box::new(pipe) as WritePipe);
        let stdout = child.stdout.take().map(|pipe| Box::new(pipe) as ReadPipe);
        let stderr = child.stderr.take().map(|pipe| Box::new(pipe) as ReadPipe);
        Ok(Started {
            stdin,
            stdout,
            stderr,
            process: Box::new(ProcessTree::new(child, spec.tree, spec.own_group)),
        })
    }

    fn start_blocking(&self, spec: &Spec) -> io::Result<StartedBlocking> {
        if self.runs_here(spec) {
            let run = proxy::start_piped(Arc::new(ThisComputer::default()), None, spec, whole_env(spec))?;
            return Ok(StartedBlocking {
                stdin: run.stdin.map(|pipe| Box::new(pipe) as Box<dyn Write + Send>),
                stdout: run.stdout.map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
                stderr: run.stderr.map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
                process: Box::new(run.process),
            });
        }
        let mut child = command(spec).spawn()?;
        let stdin = child.stdin.take().map(|pipe| Box::new(pipe) as Box<dyn Write + Send>);
        let stdout = child.stdout.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>);
        let stderr = child.stderr.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>);
        Ok(StartedBlocking {
            stdin,
            stdout,
            stderr,
            process: Box::new(BlockingChild {
                child,
                own_group: spec.own_group || spec.tree,
            }),
        })
    }

    fn start_pty(&self, spec: &Spec, size: TerminalSize) -> Result<PtyStarted, String> {
        if self.runs_here(spec) {
            return proxy::start_pty(Arc::new(ThisComputer::default()), None, spec, whole_env(spec), size, cfg!(windows))
                .map_err(|err| format!("Failed to start Proxy Terminal: {err}"));
        }
        start_pty(spec, size)
    }

    fn cpus(&self) -> Vec<usize> {
        crate::services::performance::allowed_cpus()
    }

    fn limit_started(&self, pid: u32, settings: ScriptPerformance) {
        crate::services::performance::limit_started(pid, settings);
    }

    fn processes(&self) -> Result<Box<dyn Processes>, String> {
        crate::services::task_manager::SystemProcesses::read()
            .map(|processes| Box::new(processes) as Box<dyn Processes>)
    }

    fn hardware(&self) -> Hardware {
        crate::services::ollama::fit::read_hardware(self)
    }

    fn http_get(&self, request: HttpGet) -> BoxFuture<'static, Result<HttpAnswer, String>> {
        Box::pin(http_get(request))
    }

    fn http_send(&self, request: HttpSend) -> BoxFuture<'static, Result<HttpReply, String>> {
        Box::pin(http_send(request))
    }

    fn tcp_connect(&self, host: &str, port: u16, timeout: std::time::Duration) -> BoxFuture<'static, Result<tokio::net::TcpStream, String>> {
        let host = host.to_string();
        Box::pin(async move {
            match tokio::time::timeout(timeout, tokio::net::TcpStream::connect((host.as_str(), port))).await {
                Ok(Ok(stream)) => Ok(stream),
                Ok(Err(err)) => Err(format!("{host}:{port} can't be reached: {err}")),
                Err(_) => Err(format!("{host}:{port} didn't answer in {} s.", timeout.as_secs())),
            }
        })
    }

    fn udp_connect(&self, host: &str, port: u16) -> BoxFuture<'static, Result<tokio::net::UdpSocket, String>> {
        let host = host.trim_matches(['[', ']']).to_string();
        Box::pin(async move {
            let found = tokio::net::lookup_host((host.as_str(), port)).await.map_err(|err| format!("{host} can't be found: {err}"))?;
            let mut last = format!("{host} has no address.");
            for address in found {
                let local: std::net::SocketAddr = if address.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { (std::net::Ipv6Addr::UNSPECIFIED, 0).into() };
                let socket = match tokio::net::UdpSocket::bind(local).await {
                    Ok(socket) => socket,
                    Err(err) => {
                        last = err.to_string();
                        continue;
                    }
                };
                match socket.connect(address).await {
                    Ok(()) => return Ok(socket),
                    Err(err) => last = format!("{host}:{port} can't be reached: {err}"),
                }
            }
            Err(last)
        })
    }

    fn open_in_browser(&self, url: &str) -> Result<(), String> {
        crate::services::browser::open_here(url)
    }

    fn clipboard_put(&self, clip: Clip) -> Result<(), String> {
        crate::services::clipboard::put_here(clip)
    }

    fn clipboard_text(&self) -> Result<String, String> {
        crate::services::clipboard::text_here()
    }

    fn clipboard_media(&self) -> Result<Pasted, String> {
        crate::services::clipboard::media_here()
    }

    fn trash(&self, path: &Path) -> Result<(), String> {
        trash::delete(path).map_err(|err| format!("Couldn't move it to the trash: {}", err))
    }

    fn watch_files(&self, folder: &Path) -> Option<Box<dyn super::FileWatch>> {
        use notify::Watcher;
        let pending = Arc::new(Mutex::new(Pending::default()));
        let into = pending.clone();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let paths = match event {
                Ok(event) if !event.need_rescan() => Some(event.paths),
                _ => None,
            };
            if let Ok(mut pending) = into.lock() {
                pending.add(paths);
            }
        })
        .ok()?;
        watcher.watch(folder, notify::RecursiveMode::Recursive).ok()?;
        Some(Box::new(SystemWatch { _watcher: watcher, pending }))
    }

    fn keep_awake(&self) -> Result<AwakeHold, String> {
        crate::remote::awake::hold().map(|held| Box::new(held) as AwakeHold)
    }

    fn secret(&self, service: &str, name: &str) -> Result<Option<String>, String> {
        let entry = keyring::Entry::new(service, name)
            .map_err(|err| format!("The keychain could not be opened: {:?}", err))?;
        match entry.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(format!("The keychain could not be read: {:?}", err)),
        }
    }

    fn set_secret(&self, service: &str, name: &str, value: &str) -> Result<(), String> {
        keyring::Entry::new(service, name)
            .map_err(|err| format!("The keychain could not be opened: {:?}", err))?
            .set_password(value)
            .map_err(|err| format!("{:?}", err))
    }

    fn delete_secret(&self, service: &str, name: &str) {
        if let Ok(entry) = keyring::Entry::new(service, name) {
            let _ = entry.delete_credential();
        }
    }

    fn find_pwsh(&self) -> Option<String> {
        if let Ok(found) = self.pwsh.lock()
            && let Some(found) = found.as_ref()
        {
            return Some(found.clone());
        }
        let found = look_for_pwsh(cfg!(windows), |name| self.var(name), |spec| self.run(spec, Some(PWSH_CHECK)).is_ok())?;
        // (Windows PowerShell isn't kept: PowerShell installed since, by Setup or Terminals, is used at once)
        if !super::is_windows_powershell(&found)
            && let Ok(mut kept) = self.pwsh.lock()
        {
            *kept = Some(found.clone());
        }
        Some(found)
    }
}

static CLIENT: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| client(false, false));
static HTTPS_CLIENT: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| client(true, false));
/// The clients for requests carrying headers of their own (a page request's secrets, a token), which follow a redirect
/// only to the same place (`follows`).
static KEPT_CLIENT: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| client(false, true));
static KEPT_HTTPS_CLIENT: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| client(true, true));

fn client(https_only: bool, kept: bool) -> Option<reqwest::Client> {
    crate::common::use_tls();
    let builder = reqwest::Client::builder().user_agent("TaskProxy").https_only(https_only);
    let builder = if kept { builder.redirect(kept_redirects()) } else { builder };
    builder.build().ok()
}

/// Redirects followed only where `follows` says (at most 10), else the redirect is the answer: for any client whose
/// requests carry headers that may be secret (a token, an AI provider's key), which reqwest sends on to wherever a
/// redirect names but for Authorization and Cookie.
pub(crate) fn kept_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let from = attempt.previous().last().cloned();
        match from {
            Some(from) if attempt.previous().len() < 10 && follows(&from, attempt.url()) => attempt.follow(),
            _ => attempt.stop(),
        }
    })
}

/// Why an address couldn't be read, naming only its host: its path and query (a webhook's key, a token) never, and
/// reqwest's own words without the address it puts in them, with their causes (a certificate refused, a name not
/// found), which it leaves out.
fn unreached(url: &str, err: reqwest::Error) -> String {
    let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| String::from("the address"));
    format!("Could not reach {host}: {}", crate::common::with_causes(&err.without_url()))
}

/// Whether a header says only what's wanted back (`Accept`), never anything secret, so a request carrying only such
/// headers follows redirects anywhere, as a download does.
fn harmless_header(name: &str) -> bool {
    ["accept", "accept-language", "accept-encoding", "user-agent", "content-type"].iter().any(|h| name.trim().eq_ignore_ascii_case(h))
}

/// Whether a request carrying headers of its own follows a redirect from `from` to `to`: only to the same scheme, host
/// and port. Elsewhere (another host, or from https to http) its headers, which reqwest sends on but for
/// Authorization and Cookie, would reach whoever the redirect names.
pub(crate) fn follows(from: &url::Url, to: &url::Url) -> bool {
    from.scheme() == to.scheme() && from.host_str() == to.host_str() && from.port_or_known_default() == to.port_or_known_default()
}

async fn http_get(request: HttpGet) -> Result<HttpAnswer, String> {
    // (With headers of its own that may be secret, such as a token, a redirect elsewhere isn't followed)
    let plain = request.headers.iter().all(|(name, _)| harmless_header(name));
    let client = match (request.https_only, plain) {
        (true, true) => HTTPS_CLIENT.as_ref(),
        (false, true) => CLIENT.as_ref(),
        (true, false) => KEPT_HTTPS_CLIENT.as_ref(),
        (false, false) => KEPT_CLIENT.as_ref(),
    }
    .ok_or_else(|| String::from("HTTP is not available."))?;
    let mut asked = client.get(&request.url).timeout(request.timeout);
    for (name, value) in &request.headers {
        asked = asked.header(name, value);
    }
    let mut response = asked
        .send()
        .await
        .map_err(|err| unreached(&request.url, err))?;
    let status = response.status().as_u16();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| unreached(&request.url, err))? {
        if body.len() + chunk.len() > request.most {
            return Err(format!(
                "The download is larger than {} KB.",
                request.most / 1024
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(HttpAnswer { status, body })
}

async fn http_send(request: HttpSend) -> Result<HttpReply, String> {
    // (Through a VPN's forward, a client of its own that reaches the host there; to a server whose own certificate is
    // trusted, one that takes it)
    let forward = request.via.zip(url::Url::parse(&request.url).ok().and_then(|u| u.host_str().map(String::from)));
    let routed = if forward.is_some() || request.trust_cert {
        crate::common::use_tls();
        let mut own = reqwest::Client::builder().user_agent("TaskProxy").redirect(kept_redirects()).danger_accept_invalid_certs(request.trust_cert);
        if let Some((via, host)) = &forward {
            own = own.resolve(host, *via);
        }
        Some(own.build().map_err(|err| err.to_string())?)
    } else {
        None
    };
    // (A request as written carries its own headers, secrets among them: a redirect elsewhere is the answer, never
    // followed with them)
    let client = match &routed {
        Some(client) => client,
        None => KEPT_CLIENT.as_ref().ok_or_else(|| String::from("HTTP is not available."))?,
    };
    let method = reqwest::Method::from_bytes(request.method.as_bytes()).map_err(|_| format!("{} isn't an HTTP method.", request.method))?;
    let mut asked = client.request(method, &request.url).timeout(request.timeout);
    for (name, value) in &request.headers {
        asked = asked.header(name, value);
    }
    if !request.body.is_empty() {
        asked = asked.body(request.body.clone());
    }
    let mut response = asked.send().await.map_err(|err| unreached(&request.url, err))?;
    let status = response.status().as_u16();
    let headers = response.headers().iter().map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).to_string())).collect();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| unreached(&request.url, err))? {
        if body.len() + chunk.len() > request.most {
            return Err(format!("The answer is larger than {} KB.", request.most / 1024));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(HttpReply { status, headers, body })
}

/// A program started to wait for on a thread.
struct BlockingChild {
    child: std::process::Child,
    /// It leads a process group of its own (`Spec::own_group` or `Spec::tree`), which `kill` ends with it.
    own_group: bool,
}

impl BlockingProcess for BlockingChild {
    fn id(&self) -> Option<u32> {
        Some(self.child.id())
    }
    fn wait(&mut self) -> io::Result<Exit> {
        self.child.wait().map(Exit::from)
    }
    fn try_wait(&mut self) -> io::Result<Option<Exit>> {
        self.child.try_wait().map(|status| status.map(Exit::from))
    }
    fn kill(&mut self) {
        // (Only while it hasn't been waited for: until then its group's id can't go to another group)
        if self.own_group && matches!(self.child.try_wait(), Ok(None)) {
            end_group(Some(self.child.id()));
        }
        let _ = self.child.kill();
    }
}

/// A program's process, and with `tree` every process it starts. Dropped before it ends, such as when the user cancels
/// or it takes too long, it ends all of them: `kill_on_drop` ends only PowerShell, and `claude` would keep running.
/// Once the command ends, what it left running in the background ends too, which nothing else would end.
pub(crate) struct ProcessTree {
    /// Always set until it is dropped, when Windows hands it to the thread that ends the tree.
    child: Option<tokio::process::Child>,
    tree: bool,
    own_group: bool,
    /// A job holding the command and everything it starts, which ends them all when it is closed.
    #[cfg(windows)]
    job: Option<Job>,
}

impl ProcessTree {
    pub(crate) fn new(child: tokio::process::Child, tree: bool, own_group: bool) -> Self {
        Self {
            #[cfg(windows)]
            job: if tree { Job::holding(&child) } else { None },
            child: Some(child),
            tree,
            own_group: own_group || tree,
        }
    }
}

impl Process for ProcessTree {
    fn id(&self) -> Option<u32> {
        self.child.as_ref().and_then(|child| child.id())
    }

    /// Waits for the command to end. On Unix, with `tree`, what it left in its process group is ended before the
    /// command is waited for: until then the group's id can't go to another group, and after it, it could.
    fn wait(&mut self) -> BoxFuture<'_, io::Result<Exit>> {
        Box::pin(async move {
            let tree = self.tree;
            let Some(child) = self.child.as_mut() else {
                return Err(io::Error::other("The command was already ended."));
            };
            #[cfg(unix)]
            if tree
                && let Some(pid) = child.id()
                && let Ok(group) = libc::pid_t::try_from(pid)
                && tokio::task::spawn_blocking(move || ended_unreaped(pid))
                    .await
                    .unwrap_or(false)
            {
                // SAFETY: killpg only sends a signal. The command leads the group and hasn't been waited for yet, so
                // the group is still its own.
                unsafe {
                    libc::killpg(group, libc::SIGKILL);
                }
            }
            #[cfg(not(unix))]
            let _ = tree;
            child.wait().await.map(Exit::from)
        })
    }

    fn try_wait(&mut self) -> io::Result<Option<Exit>> {
        match self.child.as_mut() {
            Some(child) => child.try_wait().map(|status| status.map(Exit::from)),
            None => Ok(None),
        }
    }

    fn end_tree(&mut self) {
        let Some(child) = self.child.as_mut() else {
            return;
        };
        if self.own_group {
            end_group(child.id());
        }
        let _ = child.start_kill();
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        // The id is gone once the process has ended and been waited for, when `wait` has already ended its group.
        if self.tree
            && let Some(child) = self.child.take()
            && child.id().is_some()
        {
            kill_tree(child);
        }
        // On Windows, closing the job as this is dropped ends what is left in it.
    }
}

/// Ends a process group led by `process_id`, or on Windows the process and every process under it.
pub(crate) fn end_group(process_id: Option<u32>) {
    let Some(process_id) = process_id else {
        return;
    };
    #[cfg(unix)]
    // SAFETY: kill only sends a signal. Programs started with their own group lead it, so this reaches nothing else.
    unsafe {
        libc::kill(-(process_id as i32), libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        let _ = command(
            &Spec::new("taskkill").args(["/PID", &process_id.to_string(), "/T", "/F"]),
        )
        .status();
    }
}

/// Waits for a process to end, leaving it to be waited for again, so its id stays its own. False when it can't be
/// waited for, such as when it was already.
#[cfg(unix)]
fn ended_unreaped(pid: u32) -> bool {
    loop {
        // SAFETY: waitid writes only to the zeroed siginfo given. WNOWAIT leaves the process to be reaped later.
        let result = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(libc::P_PID, pid, &mut info, libc::WEXITED | libc::WNOWAIT)
        };
        if result == 0 {
            return true;
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return false;
        }
    }
}

/// Ends a command's process group. The command leads its own group, so this reaches only what it started.
#[cfg(unix)]
fn kill_tree(mut child: tokio::process::Child) {
    if let Some(group) = child.id().and_then(|id| libc::pid_t::try_from(id).ok()) {
        // SAFETY: killpg only sends a signal. The group can't be another's, since its leader hasn't been waited for.
        unsafe {
            libc::killpg(group, libc::SIGKILL);
        }
    }
    let _ = child.start_kill();
}

/// Ends a command's process and every process under it. `taskkill` is waited for on a thread of its own, since this
/// runs on one of the async runtime's threads. The thread keeps the process until then, so PowerShell is still
/// running for `taskkill` to find the tree under it, and its id can't go to another process meanwhile.
#[cfg(windows)]
fn kill_tree(mut child: tokio::process::Child) {
    let Some(id) = child.id() else {
        return;
    };
    std::thread::spawn(move || {
        end_group(Some(id));
        let _ = child.start_kill();
    });
}

#[cfg(not(any(unix, windows)))]
fn kill_tree(mut child: tokio::process::Child) {
    let _ = child.start_kill();
}

/// A Windows job object that ends every process in it when it is closed. PowerShell is put in it as it starts, and
/// every process it starts after that is in it too.
#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);

// SAFETY: a job's handle can be used and closed from any thread.
#[cfg(windows)]
unsafe impl Send for Job {}
#[cfg(windows)]
unsafe impl Sync for Job {}

#[cfg(windows)]
impl Job {
    /// A job holding `child`, or None when one couldn't be made, when the command ends as it did before jobs.
    fn holding(child: &tokio::process::Child) -> Option<Job> {
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };
        let process = child.raw_handle()?;
        // SAFETY: each call is given a valid handle, and the limits a pointer to a value of the size given.
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return None;
            }
            // Closed by its drop if it can't be set up.
            let job = Job(handle);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) == 0
            {
                return None;
            }
            if AssignProcessToJobObject(job.0, process.cast()) == 0 {
                return None;
            }
            Some(job)
        }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is this job's own, and closed only here.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Starts a program in a pseudo-terminal, so it behaves as it would in a terminal window.
fn start_pty(spec: &Spec, size: TerminalSize) -> Result<PtyStarted, String> {
    use portable_pty::{CommandBuilder, native_pty_system};
    let pair = native_pty_system()
        .openpty(pty_size(size))
        .map_err(|e| format!("Failed to open a terminal: {}", e))?;
    // The script leads the terminal's session, so when it ends every program it started there is sent a hangup, which
    // closes terminal windows it opened. In a terminal window the shell leads the session instead, so ignore the
    // hangup, as programs the script starts inherit that.
    #[cfg(unix)]
    let mut cmd = {
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.args(["-c", "trap '' HUP; exec \"$0\" \"$@\"", &spec.program]);
        cmd
    };
    #[cfg(not(unix))]
    let mut cmd = CommandBuilder::new(&spec.program);
    if spec.start_env == StartEnv::Empty {
        cmd.env_clear();
    }
    cmd.args(&spec.args);
    if let Some(cwd) = &spec.cwd {
        cmd.cwd(cwd);
    }
    for (name, value) in &spec.env {
        match value {
            Some(value) => cmd.env(name, value),
            None => cmd.env_remove(name),
        }
    }
    let child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("Failed to start in a terminal: {}", e))?;
    // The script holds its own end now. Keeping this one would stop the output from ever ending.
    drop(pair.slave);
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| format!("Failed to read the terminal: {}", e))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|e| format!("Failed to write to the terminal: {}", e))?;
    Ok(PtyStarted {
        id: child.process_id(),
        reader,
        writer,
        terminal: Box::new(PtyTerminal(Mutex::new(pair.master))),
        process: Box::new(PtyChild(child)),
    })
}

pub(super) fn pty_size(size: TerminalSize) -> portable_pty::PtySize {
    portable_pty::PtySize { cols: size.cols, rows: size.rows, pixel_width: 0, pixel_height: 0 }
}

pub(super) struct PtyTerminal(Mutex<Box<dyn portable_pty::MasterPty + Send>>);

impl PtyTerminal {
    #[cfg(unix)]
    pub(super) fn new(master: Box<dyn portable_pty::MasterPty + Send>) -> Self {
        PtyTerminal(Mutex::new(master))
    }
}

impl Terminal for PtyTerminal {
    fn resize(&self, size: TerminalSize) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|err| err.to_string())?
            .resize(pty_size(size))
            .map_err(|e| format!("Failed to resize the terminal: {}", e))
    }
}

struct PtyChild(Box<dyn portable_pty::Child + Send + Sync>);

impl PtyProcess for PtyChild {
    fn killer(&self) -> Box<dyn FnMut() + Send + Sync> {
        let id = self.0.process_id();
        let mut killer = self.0.clone_killer();
        Box::new(move || {
            end_group(id);
            let _ = killer.kill();
        })
    }

    fn wait(mut self: Box<Self>) -> Option<Exit> {
        let status = self.0.wait().ok()?;
        Some(Exit {
            code: status.signal().is_none().then(|| status.exit_code() as i32),
        })
    }
}

/// The most changed paths kept between two looks at a watched folder: past it, everything is looked at again.
const MOST_CHANGES: usize = 20_000;

/// What a watched folder's events said since it was last asked: the paths changed, or that there's too much to say.
/// Kept to `MOST_CHANGES` paths, since nothing may ask for a long while (triggers paused, a project's triggers file
/// unreadable, tests running) while a build changes files by the million: every event was kept until asked for.
#[derive(Default)]
struct Pending {
    paths: Vec<PathBuf>,
    rescan: bool,
}

impl Pending {
    /// Adds an event's paths, or with None that the system couldn't say what changed.
    fn add(&mut self, paths: Option<Vec<PathBuf>>) {
        match paths {
            Some(paths) if !self.rescan && self.paths.len() + paths.len() <= MOST_CHANGES => self.paths.extend(paths),
            _ => {
                self.rescan = true;
                self.paths = Vec::new();
            }
        }
    }

    fn take(&mut self) -> super::FileChanges {
        let paths = std::mem::take(&mut self.paths);
        if std::mem::take(&mut self.rescan) { super::FileChanges::Rescan } else { super::FileChanges::Paths(paths) }
    }
}

/// A folder watched through the system's file events (notify's watcher for this system).
struct SystemWatch {
    _watcher: notify::RecommendedWatcher,
    pending: Arc<Mutex<Pending>>,
}

impl super::FileWatch for SystemWatch {
    fn take(&mut self) -> super::FileChanges {
        match self.pending.lock() {
            Ok(mut pending) => pending.take(),
            Err(_) => super::FileChanges::Rescan,
        }
    }
}

/// The file of this program, to start it again. On Linux, once the file is replaced while it runs (rebuilt, or updated
/// by a package manager), the system names it `<path> (deleted)`, which can't be started (scripts failed with
/// "taskproxy-native (deleted): No such file or directory"): the program now at its path is started instead.
pub(crate) fn this_program() -> std::io::Result<PathBuf> {
    std::env::current_exe().map(live_program)
}

/// This program as it runs now (process `pid`), to run scripts with. On Linux, a program whose file was removed or
/// replaced is still there under `/proc`: the file at its path may not be (a build folder cleaned, a build not
/// finished), and every script failed with "taskproxy-native: No such file or directory".
fn running_program(path: PathBuf, pid: u32) -> PathBuf {
    if live_program(path.clone()) == path { path } else { PathBuf::from(format!("/proc/{pid}/exe")) }
}

fn live_program(path: PathBuf) -> PathBuf {
    if cfg!(target_os = "linux")
        && !path.exists()
        && let Some(replaced) = path.to_str().and_then(|text| text.strip_suffix(" (deleted)"))
    {
        return PathBuf::from(replaced);
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os::FileChanges;

    /// A program replaced while it runs is started from its path, not from the name Linux gives the removed file.
    #[test]
    fn a_program_replaced_while_it_runs_is_started_from_its_path() {
        let gone = PathBuf::from("/no/such/folder/taskproxy-native (deleted)");
        let expected = if cfg!(target_os = "linux") { PathBuf::from("/no/such/folder/taskproxy-native") } else { gone.clone() };
        assert_eq!(live_program(gone), expected);
        // (A file truly named so, still there, is left as it is)
        let here = std::env::temp_dir().join(format!("live-program-{} (deleted)", std::process::id()));
        std::fs::write(&here, b"").unwrap();
        assert_eq!(live_program(here.clone()), here);
        let _ = std::fs::remove_file(&here);
        assert_eq!(live_program(PathBuf::from("/usr/bin/taskproxy")), PathBuf::from("/usr/bin/taskproxy"));
    }

    /// A program whose file is gone (its build folder cleaned while it ran) still runs scripts, from its running copy:
    /// each failed with "No such file or directory".
    #[test]
    fn a_program_whose_file_is_gone_runs_scripts_from_its_running_copy() {
        let gone = PathBuf::from("/no/such/folder/taskproxy-native (deleted)");
        let expected = if cfg!(target_os = "linux") { PathBuf::from("/proc/42/exe") } else { gone.clone() };
        assert_eq!(running_program(gone, 42), expected);
        assert_eq!(running_program(PathBuf::from("/usr/bin/taskproxy"), 42), PathBuf::from("/usr/bin/taskproxy"));
    }

    /// A request carrying headers of its own follows a redirect only to the same scheme, host and port: one to another
    /// host, or from https to http, was followed with its headers (a page request's secret `X-Api-Key` sent on).
    #[test]
    fn a_redirect_is_followed_only_to_the_same_place() {
        let url = |u: &str| url::Url::parse(u).unwrap();
        let from = url("https://api.example.com/v1/items");
        assert!(follows(&from, &url("https://api.example.com/v2/items?page=2")));
        assert!(follows(&from, &url("https://api.example.com:443/v2")));
        assert!(!follows(&from, &url("https://other.example.net/v1/items")));
        assert!(!follows(&from, &url("http://api.example.com/v1/items")));
        assert!(!follows(&from, &url("https://api.example.com:8443/v1/items")));
        // (A request with only `Accept` follows redirects anywhere, as a download does; one with a token doesn't)
        assert!(harmless_header("Accept") && !harmless_header("Authorization") && !harmless_header("X-Api-Key"));
    }

    /// Why an address couldn't be reached names its host, never its path or query, which can hold a secret (a
    /// webhook's key, a token): the whole address was in the error, twice with reqwest's own words.
    #[tokio::test]
    async fn an_address_that_cant_be_reached_is_said_without_its_secrets() {
        // (Loopback's port 1, where nothing listens: refused at once)
        let url = format!("http://127.0.0.1:1/hooks/{}?token={}", "path-secret-1234", "query-secret-5678");
        let get = HttpGet { url: url.clone(), headers: Vec::new(), most: 1024, https_only: false, timeout: Duration::from_secs(30) };
        let send = HttpSend { method: String::from("POST"), url, headers: Vec::new(), body: Vec::new(), most: 1024, timeout: Duration::from_secs(30), via: None, trust_cert: false };
        for err in [http_get(get).await.unwrap_err(), http_send(send).await.unwrap_err()] {
            assert!(err.starts_with("Could not reach 127.0.0.1"), "{err}");
            assert!(!err.contains("secret") && !err.contains("/hooks"), "{err}");
        }
    }

    /// Events nobody asks about for a long while are kept only so far: past that, what's kept is let go, and the
    /// next look is told to look at everything again (every event was kept until memory ran out).
    #[test]
    fn changes_nobody_asks_about_are_kept_only_so_far() {
        let mut pending = Pending::default();
        pending.add(Some(vec![PathBuf::from("a"), PathBuf::from("b")]));
        assert_eq!(pending.take(), FileChanges::Paths(vec![PathBuf::from("a"), PathBuf::from("b")]));
        assert_eq!(pending.take(), FileChanges::Paths(Vec::new()));
        for n in 0..3 * MOST_CHANGES {
            pending.add(Some(vec![PathBuf::from(n.to_string())]));
            assert!(pending.paths.len() <= MOST_CHANGES);
        }
        assert_eq!(pending.take(), FileChanges::Rescan);
        // Asked: it starts afresh
        pending.add(Some(vec![PathBuf::from("c")]));
        assert_eq!(pending.take(), FileChanges::Paths(vec![PathBuf::from("c")]));
        // The system couldn't say what changed
        pending.add(None);
        pending.add(Some(vec![PathBuf::from("d")]));
        assert_eq!(pending.take(), FileChanges::Rescan);
    }
}
