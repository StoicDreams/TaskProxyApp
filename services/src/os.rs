//! What Task Proxy asks of the computer it runs on, in one place: the programs it starts (piped, in a pseudo-terminal,
//! or run for their output), the user's environment as a new session would have it, files where programs are, the
//! limits scripts run with, the process list, the memory and graphics cards, and the web addresses it downloads from.
//!
//! The app asks through `of(app)`, an `Os` each app context keeps (`OsState`, made by `with_app_states`), and code
//! without an app through `process()`. Both are `ThisComputer` in the app. In this crate's tests, and wherever the
//! `test-support` feature is on (another crate's tests, snapshots, recordings), each app starts with a `Played`
//! computer of its own, which has no programs, an empty environment and no network until a test gives it some, so no
//! test can reach the real computer by forgetting a call. `play(app)` gives an app a new `Played` to script.

#[cfg(any(test, feature = "test-support"))]
pub mod played;
pub mod pipe;
mod proxy;
mod real;

#[cfg(any(test, feature = "test-support"))]
pub use played::{Call, Called, Played};
pub use real::ThisComputer;
pub(crate) use real::{kept_redirects, this_program};

use crate::app::{AppCtx, BoxFuture};
use crate::services::performance::ScriptPerformance;
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};

/// The environment a program starts with, before its `Spec::env`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StartEnv {
    /// The user's as a new session would have it now (`Os::user_env`), so a tool installed since Task Proxy started is
    /// found: every program Task Proxy runs for the user.
    #[default]
    User,
    /// Task Proxy's own.
    Own,
    /// Nothing but `Spec::env`.
    Empty,
}

/// Whether a program's standard input or output is connected to Task Proxy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Io {
    #[default]
    Null,
    Piped,
}

/// Has `command` start as a program of its own: in no terminal, console or session of this one's, and printing
/// nowhere, so closing the terminal this one was started from doesn't end it (nor its next print fail).
pub fn on_its_own(command: &mut std::process::Command) {
    use std::process::Stdio;
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    // SAFETY: setsid is safe to call between fork and exec, and touches nothing of this process
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(command, || if libc::setsid() == -1 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
    #[cfg(windows)]
    {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        std::os::windows::process::CommandExt::creation_flags(command, DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
}

/// A program to start: what, with what, where, and how it ends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spec {
    pub program: String,
    pub args: Vec<String>,
    pub start_env: StartEnv,
    /// Variables set (Some) or removed (None), in order, over `start_env`.
    pub env: Vec<(String, Option<String>)>,
    pub cwd: Option<PathBuf>,
    pub stdin: Io,
    pub stdout: Io,
    pub stderr: Io,
    /// Leads a process group of its own (Unix), so `Process::end_tree` ends what it started too.
    pub own_group: bool,
    /// It and everything it starts are one tree: in a group (Unix) or a job (Windows) of their own, ended together when
    /// it's dropped before it ends, and what it left running ends when it ends (an AI command, whose tools would
    /// otherwise keep running).
    pub tree: bool,
    /// Ended when dropped before it ends.
    pub end_on_drop: bool,
    /// Windows: in a console window of its own, rather than none.
    pub new_console: bool,
    /// The limits the programs a script run by Proxy Terminal starts are given (`proxy`): it has no process of its own
    /// to limit.
    pub limits: Option<ScriptPerformance>,
}

impl Spec {
    /// `program` with the user's environment, no input or output, and no window.
    pub fn new(program: impl Into<String>) -> Self {
        Spec {
            program: program.into(),
            ..Spec::default()
        }
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn args<I: IntoIterator<Item = S>, S: Into<String>>(mut self, args: I) -> Self {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((name.into(), Some(value.into())));
        self
    }

    pub fn env_remove(mut self, name: impl Into<String>) -> Self {
        self.env.push((name.into(), None));
        self
    }

    /// Each of `changes` (set, or removed for None), in order.
    pub fn envs(mut self, changes: impl IntoIterator<Item = (String, Option<String>)>) -> Self {
        self.env.extend(changes);
        self
    }

    pub fn start_env(mut self, start: StartEnv) -> Self {
        self.start_env = start;
        self
    }

    pub fn cwd(mut self, folder: impl Into<PathBuf>) -> Self {
        self.cwd = Some(folder.into());
        self
    }

    pub fn piped_in(mut self) -> Self {
        self.stdin = Io::Piped;
        self
    }

    pub fn piped_out(mut self) -> Self {
        self.stdout = Io::Piped;
        self
    }

    pub fn piped_err(mut self) -> Self {
        self.stderr = Io::Piped;
        self
    }

    pub fn own_group(mut self) -> Self {
        self.own_group = true;
        self
    }

    pub fn tree(mut self) -> Self {
        self.tree = true;
        self.own_group = true;
        self
    }

    pub fn end_on_drop(mut self) -> Self {
        self.end_on_drop = true;
        self
    }

    pub fn limits(mut self, limits: Option<ScriptPerformance>) -> Self {
        self.limits = limits;
        self
    }

    pub fn new_console(mut self) -> Self {
        self.new_console = true;
        self
    }
}

/// How a program ended: its exit code, or None when a signal ended it or it was stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exit {
    pub code: Option<i32>,
}

impl Exit {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

impl std::fmt::Display for Exit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.code {
            Some(code) => write!(f, "exit code {code}"),
            None => write!(f, "it was stopped"),
        }
    }
}

impl From<std::process::ExitStatus> for Exit {
    fn from(status: std::process::ExitStatus) -> Self {
        Exit {
            code: status.code(),
        }
    }
}

pub type ReadPipe = Box<dyn AsyncRead + Send + Unpin>;
pub type WritePipe = Box<dyn AsyncWrite + Send + Unpin>;

/// A program started with `Os::start`, its pipes read and written asynchronously.
pub struct Started {
    pub stdin: Option<WritePipe>,
    pub stdout: Option<ReadPipe>,
    pub stderr: Option<ReadPipe>,
    pub process: Box<dyn Process>,
}

/// A running program, waited for asynchronously.
pub trait Process: Send {
    fn id(&self) -> Option<u32>;
    /// Waits for it to end. With `Spec::tree`, what it left running is ended first.
    fn wait(&mut self) -> BoxFuture<'_, io::Result<Exit>>;
    fn try_wait(&mut self) -> io::Result<Option<Exit>>;
    /// Ends it, and with `Spec::own_group` or `Spec::tree` everything it started.
    fn end_tree(&mut self);
}

/// A program started with `Os::start_blocking`, its pipes read and written by threads that may wait.
pub struct StartedBlocking {
    pub stdin: Option<Box<dyn Write + Send>>,
    pub stdout: Option<Box<dyn Read + Send>>,
    pub stderr: Option<Box<dyn Read + Send>>,
    pub process: Box<dyn BlockingProcess>,
}

/// A running program, waited for by a thread.
pub trait BlockingProcess: Send {
    fn id(&self) -> Option<u32>;
    fn wait(&mut self) -> io::Result<Exit>;
    fn try_wait(&mut self) -> io::Result<Option<Exit>>;
    /// Ends it, and with `Spec::own_group` or `Spec::tree` everything it started.
    fn kill(&mut self);
}

/// A pseudo-terminal's size, in characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalSize {
    pub cols: u16,
    pub rows: u16,
}

/// A program started in a pseudo-terminal (`Os::start_pty`): its output (and errors) and its input are the terminal's.
pub struct PtyStarted {
    pub id: Option<u32>,
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub terminal: Box<dyn Terminal>,
    pub process: Box<dyn PtyProcess>,
}

/// The pseudo-terminal a program runs in. Dropping it closes the terminal, which ends its output.
pub trait Terminal: Send + Sync {
    fn resize(&self, size: TerminalSize) -> Result<(), String>;
}

/// A program running in a pseudo-terminal.
pub trait PtyProcess: Send {
    /// Something that ends it and everything it started, from another thread.
    fn killer(&self) -> Box<dyn FnMut() + Send + Sync>;
    /// Waits for it to end: None when that couldn't be told.
    fn wait(self: Box<Self>) -> Option<Exit>;
}

/// What a program run for its output (`Os::run`) printed, and how it ended: `exit` is None when it took too long and
/// was ended.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ran {
    pub exit: Option<Exit>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Ran {
    pub fn success(&self) -> bool {
        self.exit.is_some_and(|exit| exit.success())
    }
}

/// A web address to read, with the headers sent, as much as may be read, and how long it may take.
#[derive(Clone, Debug, PartialEq)]
pub struct HttpGet {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub most: usize,
    pub https_only: bool,
    pub timeout: Duration,
}

/// A request to send as written (a page's request block): its method, address, headers and body, as much of the
/// answer as may be read, and how long it may take.
#[derive(Clone, Debug, PartialEq)]
pub struct HttpSend {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub most: usize,
    pub timeout: Duration,
    /// Where the address's host is reached instead (a project VPN's port forward on this computer), its name still
    /// the one TLS checks and the request names.
    pub via: Option<std::net::SocketAddr>,
    /// The server's certificate is accepted whoever signed it: only where a person said so for this server.
    pub trust_cert: bool,
}

/// A server's whole answer: its status, headers and body.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HttpReply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// A server's answer: its status and body.
#[derive(Clone, Debug, PartialEq)]
pub struct HttpAnswer {
    pub status: u16,
    pub body: Vec<u8>,
}

impl HttpAnswer {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// One process as the Task Manager reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProcessRecord {
    pub pid: u32,
    pub parent: Option<u32>,
    pub session: Option<u32>,
    pub name: String,
    pub cmd: Vec<OsString>,
    pub exe: String,
    pub cwd: String,
    /// Seconds since 1970.
    pub started: u64,
    /// Percent of one CPU thread.
    pub cpu: f32,
    pub memory: u64,
    pub status: String,
    /// Its user, as the system names them.
    pub user: Option<String>,
}

/// The process list and the machine's use, read at once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProcessSnapshot {
    pub processes: Vec<ProcessRecord>,
    pub cpu_count: usize,
    pub cpu: f32,
    pub memory_total: u64,
    pub memory_used: u64,
    /// Task Proxy's own process.
    pub me: u32,
    /// The ports each process listens on, when read.
    pub ports: std::collections::HashMap<u32, Vec<u16>>,
}

/// The computer's processes, read again on each refresh while the Task Manager shows (`Os::processes`).
pub trait Processes: Send {
    /// Reads every process again, and with `ports` the ports they listen on.
    fn refresh(&mut self, ports: bool) -> ProcessSnapshot;
    /// Asks `pid` to stop, or with `force` ends it. Whether that was done.
    fn stop(&mut self, pid: u32, force: bool) -> bool;
}

/// A graphics card, with its memory in bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Graphics {
    pub name: String,
    pub memory: u64,
    /// `nvidia`, `amd`, `apple` or `other`.
    pub kind: String,
}

/// The computer's memory and graphics cards, for whether a model fits.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hardware {
    pub memory: u64,
    pub graphics: Vec<Graphics>,
}

/// What is put on the clipboard.
#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    Text(String),
    /// Formatted text, with plain text for apps that can't paste it formatted.
    Html { html: String, text: String },
    /// Files, pasted as a file manager pastes copied files.
    Files(Vec<PathBuf>),
    /// An image's RGBA pixels.
    Image {
        width: usize,
        height: usize,
        rgba: Vec<u8>,
    },
}

/// What the clipboard holds for a page: a picture or files copied, when it holds no text.
#[derive(Clone, Debug, PartialEq)]
pub enum Pasted {
    /// Text, or nothing: the text field pastes it itself.
    Nothing,
    /// A picture (a screenshot, an image copied in a browser), as PNG.
    Image(Vec<u8>),
    /// Files copied in a file manager.
    Files(Vec<PathBuf>),
}

/// Held while the computer is kept from sleeping (`Os::keep_awake`); dropping it lets it sleep.
pub type AwakeHold = Box<dyn std::any::Any + Send>;

/// What changed in a watched folder since last asked (`FileWatch::take`).
#[derive(Clone, Debug, PartialEq)]
pub enum FileChanges {
    /// These files or folders were made, changed or removed (none: nothing changed).
    Paths(Vec<PathBuf>),
    /// Too much to say (the system's queue overflowed, or watching failed): look at everything again.
    Rescan,
}

/// A folder watched through the system's file events (`Os::watch_files`), until dropped.
pub trait FileWatch: Send {
    /// What changed since this was last asked.
    fn take(&mut self) -> FileChanges;
}

/// What Task Proxy asks of the computer (see the module's notes).
pub trait Os: Send + Sync + 'static {
    /// What a program started now needs over Task Proxy's own environment: each variable to set, or to remove (None).
    fn user_env(&self) -> Vec<(String, Option<String>)>;
    /// A variable of Task Proxy's own environment.
    fn var(&self, name: &str) -> Option<String>;
    /// The user's home folder.
    fn home(&self) -> Option<PathBuf>;
    /// Whether there's a file at `path`, such as a program.
    fn is_file(&self, path: &Path) -> bool;
    /// Whether anything is at `path`.
    fn exists(&self, path: &Path) -> bool;
    /// What every program started gets over Task Proxy's own environment so it has the computer's own rather than an
    /// AppImage's (`common::host_env_changes`).
    fn host_env(&self) -> Vec<(String, Option<String>)>;
    /// The computer's network name.
    fn host_name(&self) -> Option<String>;
    /// Task Proxy's own program. Asked for with `--proxy-terminal` first, it isn't started: Proxy Terminal runs inside
    /// Task Proxy (`proxy`), but for a script in a terminal window of its own.
    fn own_program(&self) -> Option<String>;
    /// What Linux this is (`/etc/os-release`), for install steps by distribution; None elsewhere.
    fn os_release(&self) -> Option<String>;

    /// Starts a program, its pipes read and written asynchronously.
    fn start(&self, spec: &Spec) -> io::Result<Started>;
    /// Starts a program, its pipes read and written by threads that may wait.
    fn start_blocking(&self, spec: &Spec) -> io::Result<StartedBlocking>;
    /// Starts a program in a pseudo-terminal of `size`. Its environment is `Spec::env` over Task Proxy's own.
    fn start_pty(&self, spec: &Spec, size: TerminalSize) -> Result<PtyStarted, String>;

    /// The CPU threads Task Proxy itself may use, which scripts are limited to the first of.
    fn cpus(&self) -> Vec<usize>;
    /// Limits a script that has just started, and what it starts, to the choices in Settings.
    fn limit_started(&self, pid: u32, settings: ScriptPerformance);

    /// The computer's processes, for the Task Manager.
    fn processes(&self) -> Result<Box<dyn Processes>, String>;
    /// The computer's memory and graphics cards.
    fn hardware(&self) -> Hardware;

    /// Reads a web address.
    fn http_get(&self, request: HttpGet) -> BoxFuture<'static, Result<HttpAnswer, String>>;
    /// Sends a request as written and reads the whole answer, headers too.
    fn http_send(&self, request: HttpSend) -> BoxFuture<'static, Result<HttpReply, String>>;
    /// Opens a TCP connection to `host`'s `port` (a database's), giving up after `timeout`.
    fn tcp_connect(&self, host: &str, port: u16, timeout: std::time::Duration) -> BoxFuture<'static, Result<tokio::net::TcpStream, String>>;
    /// A UDP socket connected to `host`'s `port` (a VPN server's), the name looked up by the computer.
    fn udp_connect(&self, host: &str, port: u16) -> BoxFuture<'static, Result<tokio::net::UdpSocket, String>>;
    /// Opens a web or mail address (checked already) in the computer's own browser. Waits while the browser starts.
    fn open_in_browser(&self, url: &str) -> Result<(), String>;

    /// Puts `clip` on the clipboard.
    fn clipboard_put(&self, clip: Clip) -> Result<(), String>;
    /// The clipboard's text, empty when it holds none.
    fn clipboard_text(&self) -> Result<String, String>;
    /// The picture or files the clipboard holds, when it holds no text.
    fn clipboard_media(&self) -> Result<Pasted, String>;
    /// Moves a file or folder to the system's trash; where there is none, an error rather than removing it for good.
    fn trash(&self, path: &Path) -> Result<(), String>;
    /// Watches `folder` and everything in it through the system's file events; None where it can't (too many folders
    /// for the system's limit, say), and the caller looks for itself.
    fn watch_files(&self, folder: &Path) -> Option<Box<dyn FileWatch>>;
    /// Keeps the computer from sleeping until what this returns is dropped.
    fn keep_awake(&self) -> Result<AwakeHold, String>;
    /// A secret kept in the OS keychain under `service` and `name`.
    fn secret(&self, service: &str, name: &str) -> Result<Option<String>, String>;
    fn set_secret(&self, service: &str, name: &str, value: &str) -> Result<(), String>;
    fn delete_secret(&self, service: &str, name: &str);

    /// The PATH a program started now gets.
    fn user_path(&self) -> OsString {
        let name_is_path = |name: &str| {
            if cfg!(windows) {
                name.eq_ignore_ascii_case("PATH")
            } else {
                name == "PATH"
            }
        };
        self.user_env()
            .into_iter()
            .rev()
            .find(|(name, _)| name_is_path(name))
            .and_then(|(_, value)| value.map(OsString::from))
            .or_else(|| self.var("PATH").map(OsString::from))
            .unwrap_or_default()
    }

    /// Runs a program for its output, with no input, ending it once it takes longer than `limit` (None: no limit).
    /// An error when it couldn't start.
    fn run(&self, spec: &Spec, limit: Option<Duration>) -> io::Result<Ran> {
        let mut spec = spec.clone();
        spec.stdin = Io::Null;
        spec.stdout = Io::Piped;
        spec.stderr = Io::Piped;
        let mut started = self.start_blocking(&spec)?;
        // Read as it runs, so a program that prints a lot can't fill its pipe and wait forever. What was read is kept
        // where it can be taken before the pipe ends.
        let read = |pipe: Option<Box<dyn Read + Send>>| {
            let kept = Arc::new(std::sync::Mutex::new(Vec::new()));
            let (done, ended) = std::sync::mpsc::channel::<()>();
            let into = kept.clone();
            std::thread::spawn(move || {
                if let Some(mut pipe) = pipe {
                    read_pipe(&mut pipe, &into, MOST_OUTPUT);
                }
                drop(done);
            });
            (kept, ended)
        };
        let out = read(started.stdout.take());
        let err = read(started.stderr.take());
        let deadline = limit.and_then(|limit| Instant::now().checked_add(limit));
        let exit = wait_within(started.process.as_mut(), || {
            deadline.is_some_and(|deadline| Instant::now() >= deadline)
        });
        if exit.is_none() {
            // Ended for taking too long: what it printed isn't waited for, since a program it left running can hold its
            // pipes open long after.
            return Ok(Ran::default());
        }
        // A program it left running can hold its pipes open long after it ended, so the pipes are waited for only
        // until the same deadline, then what arrived is taken (2026-12-09: the login shell's environment read, run as
        // every program starts, waited forever on a background job it started). One that ended just before it gets
        // OUTPUT_GRACE from its end for what's still in its pipes (2026-12-09: its output, printed in time, was lost
        // when the readers hadn't read it yet by the deadline).
        let ended_at = Instant::now();
        let until = deadline.map(|deadline| ended_at.checked_add(OUTPUT_GRACE).map_or(deadline, |grace| deadline.max(grace)));
        let take = |(kept, ended): (Arc<std::sync::Mutex<Vec<u8>>>, std::sync::mpsc::Receiver<()>)| {
            let _ = match until {
                Some(until) => ended.recv_timeout(until.saturating_duration_since(Instant::now())).is_ok(),
                None => ended.recv().is_ok(),
            };
            kept.lock().map(|kept| kept.clone()).unwrap_or_default()
        };
        Ok(Ran {
            exit,
            stdout: take(out),
            stderr: take(err),
        })
    }

    /// Downloads `url`, refusing more than `most` bytes, or an answer that isn't a success.
    fn download(&self, url: &str, most: usize) -> BoxFuture<'static, Result<Vec<u8>, String>> {
        let answer = self.http_get(HttpGet {
            url: url.to_string(),
            headers: Vec::new(),
            most,
            https_only: true,
            timeout: Duration::from_secs(60),
        });
        let url = url.to_string();
        Box::pin(async move {
            let answer = answer.await?;
            if !answer.is_success() {
                return Err(format!("The server answered {} for {}.", answer.status, url));
            }
            Ok(answer.body)
        })
    }

    /// PowerShell's program, when it's installed (`look_for_pwsh`).
    fn find_pwsh(&self) -> Option<String> {
        look_for_pwsh(cfg!(windows), |name| self.var(name), |spec| self.run(spec, Some(PWSH_CHECK)).is_ok())
    }
}

/// How long a run that ended in time may still take for what's in its pipes, past its limit.
const OUTPUT_GRACE: Duration = Duration::from_secs(2);

/// The most of a program's output (and of its errors) `Os::run` keeps: what it's run for is a version, a list or a
/// report, and a program that never stops printing would otherwise fill memory until its time is up, or for good when
/// something it started keeps its pipe.
const MOST_OUTPUT: usize = 256 * 1024 * 1024;

/// Reads `pipe` to its end into `into` as it arrives, reading again when a signal interrupts a read (as
/// `read_to_end` did; 2026-12-09: the readers stopped at an interrupted read, losing the rest of the output). At most
/// `most` bytes are kept: the rest is still read, so the program never waits on a full pipe, and dropped.
fn read_pipe(pipe: &mut dyn Read, into: &std::sync::Mutex<Vec<u8>>, most: usize) {
    let mut chunk = [0u8; 8192];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                if let Ok(mut kept) = into.lock() {
                    let room = most.saturating_sub(kept.len()).min(read);
                    kept.extend_from_slice(&chunk[..room]);
                }
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
}

/// PowerShell's program, when `starts` can start it: `pwsh` on the PATH, else where installers put it, else Windows
/// PowerShell (`is_windows_powershell`), by the folder Windows keeps it in, or on the PATH. `var` reads Task Proxy's own
/// environment.
pub(crate) fn look_for_pwsh(windows: bool, var: impl Fn(&str) -> Option<String>, starts: impl Fn(&Spec) -> bool) -> Option<String> {
    let under = |name: &str, path: &str| var(name).filter(|folder| !folder.is_empty()).map(|folder| format!("{}{path}", folder.trim_end_matches('\\')));
    let mut newer = vec![String::from("pwsh")];
    let mut older = Vec::new();
    if windows {
        newer.extend(under("ProgramFiles", r"\PowerShell\7\pwsh.exe"));
        older.extend(under("SystemRoot", r"\System32\WindowsPowerShell\v1.0\powershell.exe"));
    } else {
        newer.extend(["/opt/homebrew/bin/pwsh", "/usr/local/bin/pwsh", "/usr/bin/pwsh", "/snap/bin/pwsh"].map(String::from));
    }
    older.push(String::from("powershell"));
    newer
        .into_iter()
        .find(|program| starts(&Spec::new(program).arg("-v")))
        // (Windows PowerShell has no `-v` to print its version with)
        .or_else(|| older.into_iter().find(|program| starts(&Spec::new(program).args(["-NoProfile", "-NonInteractive", "-Command", "exit"]))))
}

/// Whether `program` is Windows PowerShell (5.1), which comes with Windows, rather than PowerShell (`pwsh`): it reads a
/// script without a byte order mark in the computer's old code page, and doesn't have what later versions added
/// (`&&`, `? :`, `$IsWindows`).
pub(crate) fn is_windows_powershell(program: &str) -> bool {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program).to_ascii_lowercase();
    matches!(name.as_str(), "powershell" | "powershell.exe")
}

/// How long `pwsh -v` may take when looking for PowerShell.
pub(crate) const PWSH_CHECK: Duration = Duration::from_secs(20);

/// Waits for a program to end, ending it once `expired` says it took too long: how it ended, or None when it was
/// ended for taking too long.
pub fn wait_within(
    process: &mut dyn BlockingProcess,
    mut expired: impl FnMut() -> bool,
) -> Option<Exit> {
    loop {
        match process.try_wait() {
            Ok(Some(exit)) => return Some(exit),
            Ok(None) if !expired() => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                process.kill();
                let _ = process.wait();
                return None;
            }
        }
    }
}

/// The `Os` an app context keeps, which a test can replace (`play`).
pub struct OsState(RwLock<Arc<dyn Os>>);

impl Default for OsState {
    fn default() -> Self {
        OsState(RwLock::new(default_os()))
    }
}

/// The computer as Task Proxy's builds have it: this one, or in tests a played one with nothing on it.
fn default_os() -> Arc<dyn Os> {
    #[cfg(any(test, feature = "test-support"))]
    return Arc::new(Played::new());
    #[cfg(not(any(test, feature = "test-support")))]
    Arc::new(ThisComputer::default())
}

/// Whether this build plays the computer by default (tests, snapshots, recordings), rather than using the real one.
pub fn played_by_default() -> bool {
    cfg!(any(test, feature = "test-support"))
}

/// The `Os` `app` uses.
pub fn of(app: &AppCtx) -> Arc<dyn Os> {
    match app.try_state::<OsState>() {
        Some(state) => state
            .0
            .read()
            .map(|os| os.clone())
            .unwrap_or_else(|_| default_os()),
        None => process(),
    }
}

/// The `Os` for code that has no app: this computer, or in tests a played one with nothing on it.
pub fn process() -> Arc<dyn Os> {
    #[cfg(any(test, feature = "test-support"))]
    return Arc::new(Played::new());
    #[cfg(not(any(test, feature = "test-support")))]
    {
        static THIS: std::sync::LazyLock<Arc<dyn Os>> =
            std::sync::LazyLock::new(|| Arc::new(ThisComputer::default()));
        THIS.clone()
    }
}

/// Makes `app` use `os` from now on.
pub fn use_os(app: &AppCtx, os: Arc<dyn Os>) {
    if let Some(state) = app.try_state::<OsState>()
        && let Ok(mut slot) = state.0.write()
    {
        *slot = os;
    }
}

/// Gives `app` a new played computer, with no programs, environment or network, and returns it to script.
#[cfg(any(test, feature = "test-support"))]
pub fn play(app: &AppCtx) -> Played {
    let played = Played::new();
    use_os(app, Arc::new(played.clone()));
    played
}

/// Set by the test binary's constructor as it loads (`app.rs`), before any test runs.
#[cfg(any(test, feature = "test-support"))]
pub(crate) static KEPT_AT_LOAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How long git (libgit2) waits to reach a server, and then for each read or write once connected, before it gives up.
pub const GIT_CONNECT_WAIT_MS: i32 = 20_000;
pub const GIT_STALL_WAIT_MS: i32 = 60_000;

/// Makes git's fetches, pulls and pushes give up on a server that stops answering, rather than wait for ever
/// (2026-12-18: libgit2 waits with no limit by default, so a stalled connection to GitHub held the quiet fetch each
/// minute for good, and closing the app, which waits for such work, froze). Call before the app's threads start.
pub fn limit_git_network_waits() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: done once, as the app starts, before its threads use libgit2.
        unsafe {
            let _ = git2::opts::set_server_connect_timeout_in_milliseconds(GIT_CONNECT_WAIT_MS);
            let _ = git2::opts::set_server_timeout_in_milliseconds(GIT_STALL_WAIT_MS);
        }
    });
}

/// Under a test build, libgit2 never reads the user's or the system's git configuration (`~/.gitconfig`,
/// `/etc/gitconfig`), so a test acts the same on any computer: its search paths are emptied before any test runs (a
/// constructor in the binary), and again when an app is made, in case the constructor was left out.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn keep_git_to_its_repos() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        for level in [
            git2::ConfigLevel::System,
            git2::ConfigLevel::XDG,
            git2::ConfigLevel::Global,
        ] {
            // SAFETY: done once, before tests use libgit2 (or as an app is made, before it reads any repo).
            unsafe {
                let _ = git2::opts::set_search_path(level, "");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows without `pwsh` on the PATH still finds it where its installer puts it, and else Windows PowerShell in its
    /// own folder, whatever the PATH holds (2026-12-27: a computer without `pwsh` couldn't run a script).
    #[test]
    fn windows_finds_powershell_where_its_installed_else_its_own() {
        let var = |name: &str| match name {
            "ProgramFiles" => Some(String::from(r"C:\Program Files")),
            "SystemRoot" => Some(String::from(r"C:\Windows\")),
            _ => None,
        };
        let look = |there: &[&str]| look_for_pwsh(true, var, |spec| there.contains(&spec.program.as_str()));
        let (newer, older) = (r"C:\Program Files\PowerShell\7\pwsh.exe", r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");
        assert_eq!(look(&["pwsh", newer, older]).as_deref(), Some("pwsh"));
        assert_eq!(look(&[newer, older, "powershell"]).as_deref(), Some(newer));
        assert_eq!(look(&[older, "powershell"]).as_deref(), Some(older));
        assert_eq!(look(&["powershell"]).as_deref(), Some("powershell"));
        assert_eq!(look(&[]), None);
        assert!(is_windows_powershell(older) && is_windows_powershell("powershell") && is_windows_powershell("PowerShell.EXE"));
        assert!(!is_windows_powershell(newer) && !is_windows_powershell("/usr/bin/pwsh"));
    }

    /// Git gives up on a server that stops answering: its waits are limited once the app has set them.
    #[test]
    fn git_gives_up_on_a_server_that_stops_answering() {
        limit_git_network_waits();
        // SAFETY: reads only; every setter in the process sets the same values
        unsafe {
            assert_eq!(git2::opts::get_server_connect_timeout_in_milliseconds().unwrap(), GIT_CONNECT_WAIT_MS);
            assert_eq!(git2::opts::get_server_timeout_in_milliseconds().unwrap(), GIT_STALL_WAIT_MS);
        }
    }

    /// A program that's only ever done after `polls` checks.
    struct Slow {
        polls: usize,
        killed: bool,
    }

    impl BlockingProcess for Slow {
        fn id(&self) -> Option<u32> {
            Some(1)
        }
        fn wait(&mut self) -> io::Result<Exit> {
            Ok(Exit { code: None })
        }
        fn try_wait(&mut self) -> io::Result<Option<Exit>> {
            if self.killed {
                return Ok(Some(Exit { code: None }));
            }
            self.polls = self.polls.saturating_sub(1);
            Ok((self.polls == 0).then_some(Exit { code: Some(0) }))
        }
        fn kill(&mut self) {
            self.killed = true;
        }
    }

    #[test]
    fn a_program_that_takes_too_long_is_ended_and_one_that_ends_in_time_says_how() {
        let mut slow = Slow {
            polls: 100,
            killed: false,
        };
        let mut checks = 0;
        let exit = wait_within(&mut slow, || {
            checks += 1;
            checks > 3
        });
        assert_eq!(exit, None);
        assert!(slow.killed, "it was ended");
        let mut quick = Slow {
            polls: 2,
            killed: false,
        };
        assert_eq!(wait_within(&mut quick, || false), Some(Exit { code: Some(0) }));
        assert!(!quick.killed);
    }

    /// A program that ended, leaving something running that holds its output open, gives what it printed by its
    /// limit, rather than waiting for its output to end (it never did).
    #[test]
    fn a_run_whose_output_is_held_open_after_it_ends_answers_by_its_limit() {
        let played = Played::new();
        let (hold_tx, hold_rx) = std::sync::mpsc::channel::<()>();
        let hold_rx = Arc::new(std::sync::Mutex::new(Some(hold_rx)));
        played.program("shell", move |mut call| {
            call.print("PATH=/bin\n");
            // A background job left running with the shell's output: it ends when the test does
            let held = std::mem::replace(&mut call.stdout, crate::os::pipe::pipe().0);
            let hold = hold_rx.lock().unwrap().take();
            std::thread::spawn(move || {
                let _held = held;
                if let Some(hold) = hold {
                    let _ = hold.recv();
                }
            });
            0
        });
        let (ran_tx, ran_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = ran_tx.send(played.run(&Spec::new("shell"), Some(Duration::from_millis(200))).unwrap());
        });
        let ran = ran_rx.recv_timeout(Duration::from_secs(60)).expect("the run answered by its limit");
        drop(hold_tx);
        assert_eq!(ran.exit, Some(Exit { code: Some(0) }));
        assert_eq!(ran.stdout, b"PATH=/bin\n");
    }

    /// A read interrupted by a signal is read again, not taken for the output's end.
    #[test]
    fn a_pipe_read_interrupted_by_a_signal_is_read_again() {
        struct Interrupted(Vec<io::Result<&'static [u8]>>);
        impl Read for Interrupted {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                match self.0.pop() {
                    Some(Ok(bytes)) => {
                        buf[..bytes.len()].copy_from_slice(bytes);
                        Ok(bytes.len())
                    }
                    Some(Err(err)) => Err(err),
                    None => Ok(0),
                }
            }
        }
        let mut pipe = Interrupted(vec![Ok(b"rest\n"), Err(io::ErrorKind::Interrupted.into()), Ok(b"first\n")]);
        let kept = std::sync::Mutex::new(Vec::new());
        read_pipe(&mut pipe, &kept, usize::MAX);
        assert_eq!(kept.into_inner().unwrap(), b"first\nrest\n");
    }

    /// A program that never stops printing is read to its end (so it never waits on a full pipe), and only so much of
    /// what it printed is kept: all of it was, until memory ran out.
    #[test]
    fn output_past_the_most_kept_is_read_and_dropped() {
        struct Endless(usize);
        impl Read for Endless {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let count = self.0.min(buf.len());
                buf[..count].fill(b'x');
                self.0 -= count;
                Ok(count)
            }
        }
        let mut pipe = Endless(1_000_000);
        let kept = std::sync::Mutex::new(Vec::new());
        read_pipe(&mut pipe, &kept, 10_000);
        assert_eq!(kept.into_inner().unwrap().len(), 10_000);
        assert_eq!(pipe.0, 0, "read to its end");
    }

    /// A program that ended in time gets a grace past its limit for what's still coming through its pipes.
    #[test]
    fn a_run_that_ends_in_time_gets_its_output_still_in_its_pipes_past_its_limit() {
        let played = Played::new();
        let limit = Duration::from_millis(200);
        played.program("late", move |mut call| {
            let started = Instant::now();
            // What it printed still coming through after the limit (a stand-in's sleep, for time passing)
            let mut out = std::mem::replace(&mut call.stdout, crate::os::pipe::pipe().0);
            std::thread::spawn(move || {
                std::thread::sleep((started + limit + Duration::from_millis(100)).saturating_duration_since(Instant::now()));
                let _ = out.write_all(b"late\n");
            });
            0
        });
        let ran = played.run(&Spec::new("late"), Some(limit)).unwrap();
        assert_eq!(ran.exit, Some(Exit { code: Some(0) }));
        assert_eq!(ran.stdout, b"late\n");
    }

    #[test]
    fn libgit2_reads_no_configuration_but_a_repos_own() {
        assert!(
            KEPT_AT_LOAD.load(std::sync::atomic::Ordering::SeqCst),
            "kept to its repos as the test binary loaded, before any test could use libgit2"
        );
        for level in [
            git2::ConfigLevel::System,
            git2::ConfigLevel::XDG,
            git2::ConfigLevel::Global,
        ] {
            // SAFETY: reading the search path set above
            let path = unsafe { git2::opts::get_search_path(level) }.unwrap();
            assert_eq!(path.as_bytes(), b"", "{level:?}");
        }
        let dir = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(dir.path()).unwrap();
        let config = repo.config().unwrap().snapshot().unwrap();
        let mut levels = Vec::new();
        config
            .entries(None)
            .unwrap()
            .for_each(|entry| levels.push(entry.level()))
            .unwrap();
        assert!(
            levels.iter().all(|level| *level == git2::ConfigLevel::Local),
            "{levels:?}"
        );
    }
}
