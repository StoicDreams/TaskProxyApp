//! This computer, as the app asks it (`Os`). Its own checks start real programs and read the real system, so they're
//! in the end-to-end tests (`e2e/`), never this crate's.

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

    fn os_release(&self) -> Option<String> {
        if cfg!(target_os = "linux") { std::fs::read_to_string("/etc/os-release").ok() } else { None }
    }

    fn start(&self, spec: &Spec) -> io::Result<Started> {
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
        let (send, events) = std::sync::mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |event| {
            let _ = send.send(event);
        })
        .ok()?;
        watcher.watch(folder, notify::RecursiveMode::Recursive).ok()?;
        Some(Box::new(SystemWatch { _watcher: watcher, events }))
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
        let found = look_for_pwsh(|spec| self.run(spec, Some(PWSH_CHECK)).is_ok())?;
        if let Ok(mut kept) = self.pwsh.lock() {
            *kept = Some(found.clone());
        }
        Some(found)
    }
}

static CLIENT: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| client(false));
static HTTPS_CLIENT: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| client(true));

fn client(https_only: bool) -> Option<reqwest::Client> {
    crate::common::use_tls();
    reqwest::Client::builder()
        .user_agent("TaskProxy")
        .https_only(https_only)
        .build()
        .ok()
}

async fn http_get(request: HttpGet) -> Result<HttpAnswer, String> {
    let client = if request.https_only {
        HTTPS_CLIENT.as_ref()
    } else {
        CLIENT.as_ref()
    }
    .ok_or_else(|| String::from("HTTP is not available."))?;
    let mut asked = client.get(&request.url).timeout(request.timeout);
    for (name, value) in &request.headers {
        asked = asked.header(name, value);
    }
    let mut response = asked
        .send()
        .await
        .map_err(|err| format!("Could not reach {}: {}", request.url, err))?;
    let status = response.status().as_u16();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| err.to_string())? {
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
    // (Through a VPN's forward: a client of its own that reaches the host there)
    let routed = match (request.via, url::Url::parse(&request.url).ok().and_then(|u| u.host_str().map(String::from))) {
        (Some(via), Some(host)) => {
            crate::common::use_tls();
            Some(reqwest::Client::builder().user_agent("TaskProxy").resolve(&host, via).build().map_err(|err| err.to_string())?)
        }
        _ => None,
    };
    let client = match &routed {
        Some(client) => client,
        None => CLIENT.as_ref().ok_or_else(|| String::from("HTTP is not available."))?,
    };
    let method = reqwest::Method::from_bytes(request.method.as_bytes()).map_err(|_| format!("{} isn't an HTTP method.", request.method))?;
    let mut asked = client.request(method, &request.url).timeout(request.timeout);
    for (name, value) in &request.headers {
        asked = asked.header(name, value);
    }
    if !request.body.is_empty() {
        asked = asked.body(request.body.clone());
    }
    let mut response = asked.send().await.map_err(|err| format!("Could not reach {}: {}", request.url, err))?;
    let status = response.status().as_u16();
    let headers = response.headers().iter().map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).to_string())).collect();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| err.to_string())? {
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
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};
    let pair = native_pty_system()
        .openpty(PtySize {
            cols: size.cols,
            rows: size.rows,
            pixel_width: 0,
            pixel_height: 0,
        })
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

struct PtyTerminal(Mutex<Box<dyn portable_pty::MasterPty + Send>>);

impl Terminal for PtyTerminal {
    fn resize(&self, size: TerminalSize) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|err| err.to_string())?
            .resize(portable_pty::PtySize {
                cols: size.cols,
                rows: size.rows,
                pixel_width: 0,
                pixel_height: 0,
            })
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

/// A folder watched through the system's file events (notify's watcher for this system).
struct SystemWatch {
    _watcher: notify::RecommendedWatcher,
    events: std::sync::mpsc::Receiver<notify::Result<notify::Event>>,
}

impl super::FileWatch for SystemWatch {
    fn take(&mut self) -> super::FileChanges {
        let mut paths = Vec::new();
        for event in self.events.try_iter() {
            match event {
                Ok(event) if !event.need_rescan() => paths.extend(event.paths),
                _ => return super::FileChanges::Rescan,
            }
        }
        super::FileChanges::Paths(paths)
    }
}
