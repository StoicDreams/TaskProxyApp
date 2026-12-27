//! A computer played by a test: programs are Rust closures run on threads of their own, with pipes in memory
//! (`pipe.rs`); the environment, home, files, CPU threads, processes, hardware and web answers are whatever the test
//! gives it. Every program started is recorded (`calls`), with its arguments, environment and folder, and processes
//! are kept as a tree, so a test can check what ending one ends (`is_running`).
//!
//! A program named without a folder (`program("pwsh", …)`) is on the PATH: started by that name, or found by
//! `Os::is_file` in any folder of the played PATH. One named with a folder is only at that path.

use super::pipe::{Closer, PipeReader, PipeWriter, pipe};
use super::*;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use tokio::sync::watch;

type BlockingProgram = Arc<dyn Fn(Call) -> i32 + Send + Sync>;
type AsyncProgram = Arc<dyn Fn(Call) -> BoxFuture<'static, i32> + Send + Sync>;

#[derive(Clone)]
enum Program {
    Blocking(BlockingProgram),
    Async(AsyncProgram),
}

/// A program started on a played computer, as `Played::calls` lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Called {
    pub pid: u32,
    pub program: String,
    pub args: Vec<String>,
    /// The whole environment it started with.
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
    /// Started in a pseudo-terminal.
    pub terminal: bool,
    pub spec: Spec,
}

impl Called {
    pub fn var(&self, name: &str) -> Option<&str> {
        self.env
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The argument after `flag`, as `-File <path>`.
    pub fn arg_after(&self, flag: &str) -> Option<&str> {
        let at = self.args.iter().position(|arg| arg == flag)?;
        self.args.get(at + 1).map(String::as_str)
    }
}

#[derive(Default)]
struct ProcState {
    alive: bool,
    exit: Option<Exit>,
    killed: bool,
}

/// A process on the played computer: a program started, or one a program left running (`Call::start_child`).
struct Proc {
    pid: u32,
    parent: Option<u32>,
    state: Mutex<ProcState>,
    changed: Condvar,
    exited: watch::Sender<Option<Exit>>,
    killed: watch::Sender<bool>,
    pipes: Mutex<Vec<Closer>>,
    /// Every size its terminal was given, the first as it started.
    sizes: Mutex<Vec<TerminalSize>>,
}

impl Proc {
    fn new(pid: u32, parent: Option<u32>) -> Arc<Proc> {
        Arc::new(Proc {
            pid,
            parent,
            state: Mutex::new(ProcState {
                alive: true,
                ..ProcState::default()
            }),
            changed: Condvar::new(),
            exited: watch::channel(None).0,
            killed: watch::channel(false).0,
            pipes: Mutex::new(Vec::new()),
            sizes: Mutex::new(Vec::new()),
        })
    }

    fn lock(&self) -> MutexGuard<'_, ProcState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Ends it with `exit`, unless it already ended. Killed, it has no exit code whichever gets here first: `kill`,
    /// or the program seeing it was killed and returning.
    fn end(&self, exit: Exit) {
        let mut state = self.lock();
        if !state.alive {
            return;
        }
        let exit = if state.killed { Exit { code: None } } else { exit };
        state.alive = false;
        state.exit = Some(exit);
        drop(state);
        self.changed.notify_all();
        self.exited.send_replace(Some(exit));
    }

    fn kill(&self) {
        self.lock().killed = true;
        self.killed.send_replace(true);
        for pipe in self.pipes.lock().map(|p| p.clone()).unwrap_or_default() {
            pipe.close();
        }
        self.end(Exit { code: None });
    }

    fn exit(&self) -> Option<Exit> {
        self.lock().exit
    }

    fn wait_blocking(&self) -> Exit {
        let mut state = self.lock();
        loop {
            if let Some(exit) = state.exit {
                return exit;
            }
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    async fn wait(&self) -> Exit {
        let mut exited = self.exited.subscribe();
        loop {
            if let Some(exit) = *exited.borrow_and_update() {
                return exit;
            }
            if exited.changed().await.is_err() {
                return self.exit().unwrap_or(Exit { code: None });
            }
        }
    }
}

#[derive(Default)]
struct Inner {
    /// Task Proxy's own environment.
    vars: Mutex<Vec<(String, String)>>,
    /// What a new session's environment changes over it (`Os::user_env`).
    session: Mutex<Vec<(String, Option<String>)>>,
    home: Mutex<Option<PathBuf>>,
    files: Mutex<HashSet<PathBuf>>,
    programs: Mutex<Vec<(String, Program)>>,
    calls: Mutex<Vec<Called>>,
    procs: Mutex<HashMap<u32, Arc<Proc>>>,
    next_pid: AtomicU32,
    cpus: Mutex<Option<Vec<usize>>>,
    limits: Mutex<Vec<(u32, ScriptPerformance)>>,
    processes: Mutex<Option<ProcessSnapshot>>,
    stopped: Mutex<Vec<(u32, bool)>>,
    hardware: Mutex<Hardware>,
    os_release: Mutex<Option<String>>,
    answers: Mutex<HashMap<String, Result<HttpAnswer, String>>>,
    asked: Mutex<Vec<HttpGet>>,
    replies: Mutex<HashMap<String, HttpReply>>,
    sent: Mutex<Vec<HttpSend>>,
    /// The connections asked for (host, port).
    connects: Mutex<Vec<(String, u16)>>,
    no_terminals: Mutex<bool>,
    opened: Mutex<Vec<String>>,
    clipboard: Mutex<Option<Clip>>,
    trashed: Mutex<Vec<PathBuf>>,
    no_trash: Mutex<bool>,
    /// The file events of watched folders (`Os::watch_files`) not yet taken, and whether watching fails.
    file_events: Arc<Mutex<Vec<super::FileChanges>>>,
    no_file_events: Mutex<bool>,
    watched: Mutex<Vec<PathBuf>>,
    awake: Arc<AtomicU32>,
    secrets: Mutex<HashMap<(String, String), String>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A computer played by a test (see the module's notes). Cheap to clone: every clone is the same computer.
#[derive(Clone, Default)]
pub struct Played(Arc<Inner>);

/// Task Proxy's own program on a played computer (`Os::own_program`): a test plays it with `program` to run Proxy
/// Terminal as the real one does.
pub const OWN_PROGRAM: &str = "taskproxy";

/// The first pid a played program gets: far from Task Proxy's own, so nothing mistakes one for a real process.
const FIRST_PID: u32 = 4_000_000;

impl Played {
    /// A computer with no programs, files or network, and an empty environment.
    pub fn new() -> Self {
        let played = Played::default();
        played.0.next_pid.store(FIRST_PID, Ordering::SeqCst);
        played
    }

    /* ---- What the test gives it ---- */

    /// Sets a variable of Task Proxy's own environment.
    pub fn set_var(&self, name: &str, value: &str) -> &Self {
        let mut vars = locked(&self.0.vars);
        vars.retain(|(n, _)| n != name);
        vars.push((name.into(), value.into()));
        self
    }

    /// Sets a variable a new session would have (`Os::user_env`), as a profile or installer would.
    pub fn set_session_var(&self, name: &str, value: &str) -> &Self {
        let mut session = locked(&self.0.session);
        session.retain(|(n, _)| n != name);
        session.push((name.into(), Some(value.into())));
        self
    }

    pub fn set_home(&self, home: impl Into<PathBuf>) -> &Self {
        *locked(&self.0.home) = Some(home.into());
        self
    }

    /// Puts a file at `path`, for `Os::is_file`.
    pub fn add_file(&self, path: impl Into<PathBuf>) -> &Self {
        locked(&self.0.files).insert(path.into());
        self
    }

    /// Installs a program that runs `play` on a thread of its own each time it's started: its exit code is what
    /// `play` returns. Named without a folder, it's on the PATH; with one, only at that path.
    pub fn program(&self, name: &str, play: impl Fn(Call) -> i32 + Send + Sync + 'static) -> &Self {
        self.install(name, Program::Blocking(Arc::new(play)))
    }

    /// `program`, with `play` async: ending the program drops it where it waits.
    pub fn program_async(
        &self,
        name: &str,
        play: impl Fn(Call) -> BoxFuture<'static, i32> + Send + Sync + 'static,
    ) -> &Self {
        self.install(name, Program::Async(Arc::new(play)))
    }

    /// Installs PowerShell (`pwsh` on the PATH): `pwsh -v` ends well, as Task Proxy's look for it asks, and any
    /// other run plays `play`.
    pub fn pwsh(&self, play: impl Fn(Call) -> i32 + Send + Sync + 'static) -> &Self {
        self.program("pwsh", move |call| {
            if call.args == ["-v"] {
                return 0;
            }
            play(call)
        })
    }

    /// Makes pseudo-terminals fail to open, as where there are none, so scripts run with piped output.
    pub fn without_terminals(&self) -> &Self {
        *locked(&self.0.no_terminals) = true;
        self
    }

    fn install(&self, name: &str, program: Program) -> &Self {
        let mut programs = locked(&self.0.programs);
        programs.retain(|(n, _)| n != name);
        programs.push((name.into(), program));
        self
    }

    pub fn set_cpus(&self, cpus: Vec<usize>) -> &Self {
        *locked(&self.0.cpus) = Some(cpus);
        self
    }

    /// The process list the Task Manager reads, and stops processes in.
    pub fn set_processes(&self, snapshot: ProcessSnapshot) -> &Self {
        *locked(&self.0.processes) = Some(snapshot);
        self
    }

    pub fn set_hardware(&self, hardware: Hardware) -> &Self {
        *locked(&self.0.hardware) = hardware;
        self
    }

    /// Answers `url` with `status` and `body`.
    pub fn answer(&self, url: &str, status: u16, body: impl Into<Vec<u8>>) -> &Self {
        locked(&self.0.answers).insert(
            url.into(),
            Ok(HttpAnswer {
                status,
                body: body.into(),
            }),
        );
        self
    }

    /// Plays a Linux whose `/etc/os-release` says `text`.
    pub fn set_os_release(&self, text: &str) -> &Self {
        *locked(&self.0.os_release) = Some(text.to_string());
        self
    }

    /// Answers a request sent to `url` (any method) with `reply`, its headers too. A request to an address only
    /// `answer` answers gets that status and body, with no headers.
    pub fn reply(&self, url: &str, reply: HttpReply) -> &Self {
        locked(&self.0.replies).insert(url.into(), reply);
        self
    }

    /// The TCP connections and UDP sockets asked for, as (host, port).
    pub fn connects(&self) -> Vec<(String, u16)> {
        locked(&self.0.connects).clone()
    }

    /// The requests sent as written, in order.
    pub fn sent(&self) -> Vec<HttpSend> {
        locked(&self.0.sent).clone()
    }

    /// Fails `url` as an unreachable server does, with `why`.
    pub fn unreachable(&self, url: &str, why: &str) -> &Self {
        locked(&self.0.answers).insert(url.into(), Err(why.into()));
        self
    }

    /* ---- What a test checks ---- */

    /// Every program started, in order.
    pub fn calls(&self) -> Vec<Called> {
        locked(&self.0.calls).clone()
    }

    /// The programs started with `program` (by name, or a path ending in it).
    pub fn calls_of(&self, program: &str) -> Vec<Called> {
        self.calls()
            .into_iter()
            .filter(|call| matches_name(&call.program, program))
            .collect()
    }

    /// Whether the process `pid` is still running.
    pub fn is_running(&self, pid: u32) -> bool {
        self.proc(pid).is_some_and(|proc| proc.lock().alive)
    }

    /// How `pid` ended, once it has.
    pub fn exit_of(&self, pid: u32) -> Option<Exit> {
        self.proc(pid).and_then(|proc| proc.exit())
    }

    /// Waits until `pid` has ended.
    pub async fn ended(&self, pid: u32) -> Exit {
        match self.proc(pid) {
            Some(proc) => proc.wait().await,
            None => Exit { code: None },
        }
    }

    /// Every size `pid`'s terminal was given, the first as it started.
    pub fn sizes_of(&self, pid: u32) -> Vec<TerminalSize> {
        self.proc(pid).map(|proc| locked(&proc.sizes).clone()).unwrap_or_default()
    }

    /// The limits each script was given as it started (`Os::limit_started`).
    pub fn limits(&self) -> Vec<(u32, ScriptPerformance)> {
        locked(&self.0.limits).clone()
    }

    /// The processes the Task Manager stopped, and whether it forced each.
    pub fn stopped(&self) -> Vec<(u32, bool)> {
        locked(&self.0.stopped).clone()
    }

    /// Puts `clip` on the clipboard, as another program copying would.
    pub fn copy(&self, clip: Clip) -> &Self {
        *locked(&self.0.clipboard) = Some(clip);
        self
    }

    /// What the clipboard holds.
    pub fn clipboard(&self) -> Option<Clip> {
        locked(&self.0.clipboard).clone()
    }

    /// Says `paths` changed to whatever watches their folder (`Os::watch_files`), as the system's file events would.
    pub fn files_changed(&self, paths: &[PathBuf]) {
        locked(&self.0.file_events).push(super::FileChanges::Paths(paths.to_vec()));
    }

    /// Says too much changed to tell, as when the system's queue of file events overflows.
    pub fn files_rescanned(&self) {
        locked(&self.0.file_events).push(super::FileChanges::Rescan);
    }

    /// Makes watching folders fail, as past the system's limit.
    pub fn without_file_events(&self) -> &Self {
        *locked(&self.0.no_file_events) = true;
        self
    }

    /// The folders watched, in order.
    pub fn watched(&self) -> Vec<PathBuf> {
        locked(&self.0.watched).clone()
    }

    /// What was moved to the trash, in order.
    pub fn trashed(&self) -> Vec<PathBuf> {
        locked(&self.0.trashed).clone()
    }

    /// Makes the computer have no trash, so moving to it fails.
    pub fn without_trash(&self) -> &Self {
        *locked(&self.0.no_trash) = true;
        self
    }

    /// How many times the computer is being kept awake now.
    pub fn kept_awake(&self) -> u32 {
        self.0.awake.load(Ordering::SeqCst)
    }

    /// A secret in the played keychain.
    pub fn secret_of(&self, service: &str, name: &str) -> Option<String> {
        locked(&self.0.secrets).get(&(service.to_string(), name.to_string())).cloned()
    }

    /// The addresses opened in the browser, in order.
    pub fn opened(&self) -> Vec<String> {
        locked(&self.0.opened).clone()
    }

    /// The web addresses read, in order.
    pub fn asked(&self) -> Vec<HttpGet> {
        locked(&self.0.asked).clone()
    }

    /* ---- The played processes ---- */

    fn proc(&self, pid: u32) -> Option<Arc<Proc>> {
        locked(&self.0.procs).get(&pid).cloned()
    }

    fn new_proc(&self, parent: Option<u32>) -> Arc<Proc> {
        let pid = self.0.next_pid.fetch_add(1, Ordering::SeqCst);
        let proc = Proc::new(pid, parent);
        locked(&self.0.procs).insert(pid, proc.clone());
        proc
    }

    /// Every process `pid` started, and theirs, while it lives.
    fn descendants(&self, pid: u32) -> Vec<Arc<Proc>> {
        let procs: Vec<Arc<Proc>> = locked(&self.0.procs).values().cloned().collect();
        let mut found = Vec::new();
        let mut at = vec![pid];
        while let Some(parent) = at.pop() {
            for proc in procs.iter().filter(|p| p.parent == Some(parent)) {
                at.push(proc.pid);
                found.push(proc.clone());
            }
        }
        found
    }

    fn end_descendants(&self, pid: u32) {
        for proc in self.descendants(pid) {
            proc.kill();
        }
    }

    fn end_tree(&self, pid: u32) {
        self.end_descendants(pid);
        if let Some(proc) = self.proc(pid) {
            proc.kill();
        }
    }

    fn find(&self, name: &str) -> Option<Program> {
        locked(&self.0.programs)
            .iter()
            .rev()
            .find(|(installed, _)| {
                installed == name || (is_bare(installed) && matches_name(name, installed))
            })
            .map(|(_, program)| program.clone())
    }

    /// The environment `spec` starts with.
    fn env_for(&self, spec: &Spec, over: &[(String, Option<String>)]) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = match spec.start_env {
            StartEnv::Empty => Vec::new(),
            _ => locked(&self.0.vars).clone(),
        };
        let mut apply = |changes: &[(String, Option<String>)]| {
            for (name, value) in changes {
                env.retain(|(n, _)| n != name);
                if let Some(value) = value {
                    env.push((name.clone(), value.clone()));
                }
            }
        };
        if spec.start_env == StartEnv::User {
            apply(&locked(&self.0.session).clone());
        }
        apply(over);
        env
    }

    /// Starts `spec`'s program: its process, the ends of its pipes Task Proxy keeps, and its own.
    fn launch(&self, spec: &Spec, terminal: Option<TerminalSize>) -> io::Result<Launched> {
        let program = self.find(&spec.program).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} isn't on the played computer.", spec.program),
            )
        })?;
        let proc = self.new_proc(None);
        let env = self.env_for(spec, &spec.env);
        locked(&self.0.calls).push(Called {
            pid: proc.pid,
            program: spec.program.clone(),
            args: spec.args.clone(),
            env: env.clone(),
            cwd: spec.cwd.clone(),
            terminal: terminal.is_some(),
            spec: spec.clone(),
        });
        let (stdin_writer, stdin_reader) = pipe();
        let (stdout_writer, stdout_reader) = pipe();
        let (stderr_writer, stderr_reader) = if terminal.is_some() {
            (stdout_writer.clone(), None)
        } else {
            let (writer, reader) = pipe();
            (writer, Some(reader))
        };
        if let Ok(mut pipes) = proc.pipes.lock() {
            pipes.extend([
                stdin_reader.closer(),
                stdout_writer.closer(),
                stderr_writer.closer(),
            ]);
        }
        locked(&proc.sizes).extend(terminal);
        // A pipe not connected is empty for the program, and what it writes there goes nowhere.
        let keep = |io: Io| terminal.is_some() || io == Io::Piped;
        let stdin_writer = if keep(spec.stdin) {
            Some(stdin_writer)
        } else {
            drop(stdin_writer);
            None
        };
        let call = Call {
            pid: proc.pid,
            program: spec.program.clone(),
            args: spec.args.clone(),
            env,
            cwd: spec.cwd.clone(),
            stdin: stdin_reader,
            stdout: stdout_writer,
            stderr: stderr_writer,
            played: self.clone(),
            proc: proc.clone(),
        };
        let running = proc.clone();
        std::thread::spawn(move || {
            // A program that panics ends as a crashed one does, and the panic shows in the test's output
            let code = match program {
                Program::Blocking(play) => {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| play(call)))
                        .unwrap_or(101)
                        .into()
                }
                Program::Async(play) => {
                    let mut killed = running.killed.subscribe();
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .ok()
                        .and_then(|runtime| {
                            runtime.block_on(async move {
                                tokio::select! {
                                    code = play(call) => Some(code),
                                    _ = killed.wait_for(|killed| *killed) => None,
                                }
                            })
                        })
                }
            };
            running.end(Exit { code });
        });
        Ok(Launched {
            proc,
            stdin: stdin_writer,
            stdout: keep(spec.stdout).then_some(stdout_reader),
            stderr: if keep(spec.stderr) { stderr_reader } else { None },
        })
    }
}

/// A program's own name, without its folder or `.exe`.
fn own_name(program: &str) -> &str {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    name.strip_suffix(".exe").unwrap_or(name)
}

fn is_bare(name: &str) -> bool {
    !name.contains(['/', '\\'])
}

fn matches_name(program: &str, name: &str) -> bool {
    program == name || own_name(program) == own_name(name)
}

struct Launched {
    proc: Arc<Proc>,
    stdin: Option<PipeWriter>,
    stdout: Option<PipeReader>,
    stderr: Option<PipeReader>,
}

/// A played program's run: what it was started with, its pipes, and its process.
pub struct Call {
    pub pid: u32,
    pub program: String,
    pub args: Vec<String>,
    /// The whole environment it started with.
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
    pub stdin: PipeReader,
    pub stdout: PipeWriter,
    /// In a pseudo-terminal, the same as `stdout`.
    pub stderr: PipeWriter,
    played: Played,
    proc: Arc<Proc>,
}

impl Call {
    pub fn var(&self, name: &str) -> Option<&str> {
        self.env
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The argument after `flag`, as `-File <path>`.
    pub fn arg_after(&self, flag: &str) -> Option<&str> {
        let at = self.args.iter().position(|arg| arg == flag)?;
        self.args.get(at + 1).map(String::as_str)
    }

    /// The terminal's size now, in a pseudo-terminal.
    pub fn size(&self) -> Option<TerminalSize> {
        locked(&self.proc.sizes).last().copied()
    }

    pub fn print(&mut self, text: &str) {
        let _ = self.stdout.write_all(text.as_bytes());
    }

    pub fn eprint(&mut self, text: &str) {
        let _ = self.stderr.write_all(text.as_bytes());
    }

    /// Everything its input gives, until it ends.
    pub fn read_input(&mut self) -> String {
        let mut text = Vec::new();
        let _ = self.stdin.read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    }

    /// Its input up to the next line end (`\r` or `\n`, as a terminal sends Enter), or None at its end.
    pub fn read_line(&mut self) -> Option<String> {
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            match self.stdin.read(&mut byte) {
                Ok(1) if byte[0] == b'\n' || byte[0] == b'\r' => break,
                Ok(1) => line.push(byte[0]),
                _ if line.is_empty() => return None,
                _ => break,
            }
        }
        Some(String::from_utf8_lossy(&line).into_owned())
    }

    /// Starts a process of its own that keeps running until it's ended, as a background job does: its pid.
    pub fn start_child(&self) -> u32 {
        self.played.new_proc(Some(self.pid)).pid
    }

    /// Whether it was ended.
    pub fn killed(&self) -> bool {
        self.proc.lock().killed
    }

    /// Waits, as a program that never ends on its own does, until it's ended.
    pub fn wait_until_ended(&self) {
        let mut state = self.proc.lock();
        while !state.killed {
            state = self
                .proc
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
}

/// A played program's process, waited for asynchronously.
struct PlayedProcess {
    played: Played,
    proc: Arc<Proc>,
    tree: bool,
    own_group: bool,
    end_on_drop: bool,
}

impl Process for PlayedProcess {
    fn id(&self) -> Option<u32> {
        self.proc.exit().is_none().then_some(self.proc.pid)
    }

    fn wait(&mut self) -> BoxFuture<'_, io::Result<Exit>> {
        Box::pin(async move {
            let exit = self.proc.wait().await;
            if self.tree {
                self.played.end_descendants(self.proc.pid);
            }
            Ok(exit)
        })
    }

    fn try_wait(&mut self) -> io::Result<Option<Exit>> {
        Ok(self.proc.exit())
    }

    fn end_tree(&mut self) {
        if self.own_group || self.tree {
            self.played.end_tree(self.proc.pid);
        } else {
            self.proc.kill();
        }
    }
}

impl Drop for PlayedProcess {
    fn drop(&mut self) {
        if self.proc.exit().is_some() {
            return;
        }
        if self.tree {
            self.played.end_tree(self.proc.pid);
        } else if self.end_on_drop {
            self.proc.kill();
        }
    }
}

struct PlayedBlocking {
    played: Played,
    proc: Arc<Proc>,
    /// `Spec::own_group` or `Spec::tree`: `kill` ends what it started too.
    own_group: bool,
}

impl BlockingProcess for PlayedBlocking {
    fn id(&self) -> Option<u32> {
        Some(self.proc.pid)
    }
    fn wait(&mut self) -> io::Result<Exit> {
        Ok(self.proc.wait_blocking())
    }
    fn try_wait(&mut self) -> io::Result<Option<Exit>> {
        Ok(self.proc.exit())
    }
    fn kill(&mut self) {
        if self.own_group {
            self.played.end_tree(self.proc.pid);
        } else {
            self.proc.kill();
        }
    }
}

struct PlayedTerminal(Arc<Proc>);

impl Terminal for PlayedTerminal {
    fn resize(&self, size: TerminalSize) -> Result<(), String> {
        locked(&self.0.sizes).push(size);
        Ok(())
    }
}

struct PlayedPty(Played, Arc<Proc>);

impl PtyProcess for PlayedPty {
    fn killer(&self) -> Box<dyn FnMut() + Send + Sync> {
        let (played, pid) = (self.0.clone(), self.1.pid);
        Box::new(move || played.end_tree(pid))
    }
    fn wait(self: Box<Self>) -> Option<Exit> {
        Some(self.1.wait_blocking())
    }
}

/// The played process list (`Played::set_processes`), which stopping removes processes from.
struct PlayedProcesses(Played);

impl Processes for PlayedProcesses {
    fn refresh(&mut self, ports: bool) -> ProcessSnapshot {
        let mut snapshot = locked(&self.0.0.processes).clone().unwrap_or_default();
        if !ports {
            snapshot.ports.clear();
        }
        snapshot
    }
    fn stop(&mut self, pid: u32, force: bool) -> bool {
        locked(&self.0.0.stopped).push((pid, force));
        let mut processes = locked(&self.0.0.processes);
        let Some(snapshot) = processes.as_mut() else {
            return false;
        };
        let before = snapshot.processes.len();
        snapshot.processes.retain(|p| p.pid != pid);
        snapshot.processes.len() != before
    }
}

impl Os for Played {
    fn user_env(&self) -> Vec<(String, Option<String>)> {
        locked(&self.0.session).clone()
    }

    fn var(&self, name: &str) -> Option<String> {
        locked(&self.0.vars)
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    }

    fn home(&self) -> Option<PathBuf> {
        locked(&self.0.home).clone()
    }

    fn is_file(&self, path: &Path) -> bool {
        if locked(&self.0.files).contains(path) {
            return true;
        }
        let path_text = path.to_string_lossy();
        let programs = locked(&self.0.programs);
        if programs.iter().any(|(name, _)| !is_bare(name) && Path::new(name) == path) {
            return true;
        }
        let Some(folder) = path.parent() else {
            return false;
        };
        drop(programs);
        let on_path = std::env::split_paths(&self.user_path()).any(|dir| dir == folder);
        on_path
            && locked(&self.0.programs)
                .iter()
                .any(|(name, _)| is_bare(name) && own_name(&path_text) == own_name(name))
    }

    fn exists(&self, path: &Path) -> bool {
        self.is_file(path)
    }

    fn host_env(&self) -> Vec<(String, Option<String>)> {
        if cfg!(target_os = "linux") {
            crate::common::host_env_changes(locked(&self.0.vars).clone())
        } else {
            Vec::new()
        }
    }

    fn host_name(&self) -> Option<String> {
        Some(String::from("played-computer"))
    }

    fn own_program(&self) -> Option<String> {
        Some(String::from(OWN_PROGRAM))
    }

    fn os_release(&self) -> Option<String> {
        locked(&self.0.os_release).clone()
    }

    fn start(&self, spec: &Spec) -> io::Result<Started> {
        let launched = self.launch(spec, None)?;
        Ok(Started {
            stdin: launched.stdin.map(|pipe| Box::new(pipe) as WritePipe),
            stdout: launched.stdout.map(|pipe| Box::new(pipe) as ReadPipe),
            stderr: launched.stderr.map(|pipe| Box::new(pipe) as ReadPipe),
            process: Box::new(PlayedProcess {
                played: self.clone(),
                proc: launched.proc,
                tree: spec.tree,
                own_group: spec.own_group,
                end_on_drop: spec.end_on_drop,
            }),
        })
    }

    fn start_blocking(&self, spec: &Spec) -> io::Result<StartedBlocking> {
        let launched = self.launch(spec, None)?;
        Ok(StartedBlocking {
            stdin: launched.stdin.map(|pipe| Box::new(pipe) as Box<dyn Write + Send>),
            stdout: launched.stdout.map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
            stderr: launched.stderr.map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
            process: Box::new(PlayedBlocking {
                played: self.clone(),
                proc: launched.proc,
                own_group: spec.own_group || spec.tree,
            }),
        })
    }

    fn start_pty(&self, spec: &Spec, size: TerminalSize) -> Result<PtyStarted, String> {
        if *locked(&self.0.no_terminals) {
            return Err(String::from("Failed to open a terminal: the played computer has none."));
        }
        let mut spec = spec.clone();
        if spec.start_env != StartEnv::Empty {
            spec.start_env = StartEnv::Own;
        }
        let launched = self
            .launch(&spec, Some(size))
            .map_err(|err| format!("Failed to start in a terminal: {}", err))?;
        let (Some(writer), Some(reader)) = (launched.stdin, launched.stdout) else {
            return Err(String::from("Failed to open a terminal."));
        };
        Ok(PtyStarted {
            id: Some(launched.proc.pid),
            reader: Box::new(reader),
            writer: Box::new(writer),
            terminal: Box::new(PlayedTerminal(launched.proc.clone())),
            process: Box::new(PlayedPty(self.clone(), launched.proc)),
        })
    }

    fn cpus(&self) -> Vec<usize> {
        locked(&self.0.cpus).clone().unwrap_or_else(|| vec![0, 1, 2, 3])
    }

    fn limit_started(&self, pid: u32, settings: ScriptPerformance) {
        locked(&self.0.limits).push((pid, settings));
    }

    fn processes(&self) -> Result<Box<dyn Processes>, String> {
        Ok(Box::new(PlayedProcesses(self.clone())))
    }

    fn hardware(&self) -> Hardware {
        locked(&self.0.hardware).clone()
    }

    fn http_get(&self, request: HttpGet) -> BoxFuture<'static, Result<HttpAnswer, String>> {
        locked(&self.0.asked).push(request.clone());
        let answer = locked(&self.0.answers)
            .get(&request.url)
            .cloned()
            .unwrap_or_else(|| {
                Err(format!(
                    "The played computer has no network: nothing answers {}.",
                    request.url
                ))
            })
            .and_then(|answer| {
                if answer.body.len() > request.most {
                    Err(format!(
                        "The download is larger than {} KB.",
                        request.most / 1024
                    ))
                } else {
                    Ok(answer)
                }
            });
        Box::pin(async move { answer })
    }

    fn http_send(&self, request: HttpSend) -> BoxFuture<'static, Result<HttpReply, String>> {
        locked(&self.0.sent).push(request.clone());
        let reply = match locked(&self.0.replies).get(&request.url).cloned() {
            Some(reply) => Ok(reply),
            None => locked(&self.0.answers)
                .get(&request.url)
                .cloned()
                .unwrap_or_else(|| Err(format!("The played computer has no network: nothing answers {}.", request.url)))
                .map(|answer| HttpReply { status: answer.status, headers: Vec::new(), body: answer.body }),
        }
        .and_then(|reply| if reply.body.len() > request.most { Err(format!("The answer is larger than {} KB.", request.most / 1024)) } else { Ok(reply) });
        Box::pin(async move { reply })
    }

    fn tcp_connect(&self, host: &str, port: u16, timeout: std::time::Duration) -> BoxFuture<'static, Result<tokio::net::TcpStream, String>> {
        locked(&self.0.connects).push((host.to_string(), port));
        // (Only a test's own servers, on this computer's loopback: there's no other network)
        let loopback = matches!(host, "127.0.0.1" | "::1" | "[::1]");
        let host = host.trim_matches(['[', ']']).to_string();
        Box::pin(async move {
            if !loopback {
                return Err(format!("The played computer has no network: nothing answers {host}:{port}."));
            }
            match tokio::time::timeout(timeout, tokio::net::TcpStream::connect((host.as_str(), port))).await {
                Ok(result) => result.map_err(|err| err.to_string()),
                Err(_) => Err(String::from("No answer.")),
            }
        })
    }

    fn udp_connect(&self, host: &str, port: u16) -> BoxFuture<'static, Result<tokio::net::UdpSocket, String>> {
        locked(&self.0.connects).push((host.to_string(), port));
        // (Only a test's own servers, on this computer's loopback: there's no other network)
        let loopback = matches!(host, "127.0.0.1" | "::1" | "[::1]");
        let host = host.trim_matches(['[', ']']).to_string();
        Box::pin(async move {
            if !loopback {
                return Err(format!("The played computer has no network: nothing answers {host}:{port}."));
            }
            let socket = tokio::net::UdpSocket::bind((host.as_str(), 0)).await.map_err(|err| err.to_string())?;
            socket.connect((host.as_str(), port)).await.map_err(|err| err.to_string())?;
            Ok(socket)
        })
    }

    fn open_in_browser(&self, url: &str) -> Result<(), String> {
        locked(&self.0.opened).push(url.to_string());
        Ok(())
    }

    fn clipboard_put(&self, clip: Clip) -> Result<(), String> {
        *locked(&self.0.clipboard) = Some(clip);
        Ok(())
    }

    fn clipboard_text(&self) -> Result<String, String> {
        Ok(match locked(&self.0.clipboard).as_ref() {
            Some(Clip::Text(text)) | Some(Clip::Html { text, .. }) => text.clone(),
            _ => String::new(),
        })
    }

    fn clipboard_media(&self) -> Result<Pasted, String> {
        Ok(match locked(&self.0.clipboard).clone() {
            Some(Clip::Files(files)) if !files.is_empty() => Pasted::Files(files),
            Some(Clip::Image { width, height, rgba }) => Pasted::Image(
                crate::services::clipboard::png_of(width as u32, height as u32, rgba)?,
            ),
            _ => Pasted::Nothing,
        })
    }

    fn watch_files(&self, folder: &Path) -> Option<Box<dyn super::FileWatch>> {
        if *locked(&self.0.no_file_events) {
            return None;
        }
        locked(&self.0.watched).push(folder.to_path_buf());
        Some(Box::new(PlayedWatch(self.0.file_events.clone())))
    }

    /// Moving to the played trash removes it from its folder, as moving it to a real trash does, and remembers it.
    fn trash(&self, path: &Path) -> Result<(), String> {
        if *locked(&self.0.no_trash) {
            return Err(String::from("Couldn't move it to the trash: this computer has none."));
        }
        let removed = if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
        removed.map_err(|err| format!("Couldn't move it to the trash: {}", err))?;
        locked(&self.0.trashed).push(path.to_path_buf());
        Ok(())
    }

    fn keep_awake(&self) -> Result<AwakeHold, String> {
        struct Held(Arc<AtomicU32>);
        impl Drop for Held {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        self.0.awake.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Held(self.0.awake.clone())))
    }

    fn secret(&self, service: &str, name: &str) -> Result<Option<String>, String> {
        Ok(self.secret_of(service, name))
    }

    fn set_secret(&self, service: &str, name: &str, value: &str) -> Result<(), String> {
        locked(&self.0.secrets).insert((service.to_string(), name.to_string()), value.to_string());
        Ok(())
    }

    fn delete_secret(&self, service: &str, name: &str) {
        locked(&self.0.secrets).remove(&(service.to_string(), name.to_string()));
    }
}

/// A played folder's file events: what the test says changed.
struct PlayedWatch(Arc<Mutex<Vec<super::FileChanges>>>);

impl super::FileWatch for PlayedWatch {
    fn take(&mut self) -> super::FileChanges {
        let said: Vec<super::FileChanges> = std::mem::take(&mut *locked(&self.0));
        if said.contains(&super::FileChanges::Rescan) {
            return super::FileChanges::Rescan;
        }
        super::FileChanges::Paths(said.into_iter().flat_map(|c| match c {
            super::FileChanges::Paths(paths) => paths,
            super::FileChanges::Rescan => Vec::new(),
        }).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn a_played_program_gets_its_arguments_input_and_environment_and_says_how_it_ended() {
        let played = Played::new();
        played.set_var("OWN", "1").set_session_var("TOOL", "/opt/tool");
        played.program("tool", |mut call| {
            let input = call.read_input();
            let text = format!("{} {} {:?} {:?}", call.args.join(","), input, call.var("OWN"), call.var("TOOL"));
            call.print(&text);
            call.eprint("warned");
            7
        });
        let started = played
            .start(&Spec::new("tool").args(["a", "b"]).env("ADDED", "x").piped_in().piped_out().piped_err())
            .unwrap();
        let Started { stdin, stdout, stderr, mut process } = started;
        let mut stdin = stdin.unwrap();
        stdin.write_all(b"typed").await.unwrap();
        drop(stdin);
        let mut out = String::new();
        stdout.unwrap().read_to_string(&mut out).await.unwrap();
        let mut err = String::new();
        stderr.unwrap().read_to_string(&mut err).await.unwrap();
        assert_eq!(process.wait().await.unwrap(), Exit { code: Some(7) });
        assert_eq!(out, "a,b typed Some(\"1\") Some(\"/opt/tool\")");
        assert_eq!(err, "warned");
        let called = &played.calls_of("tool")[0];
        assert_eq!(called.var("ADDED"), Some("x"));
        // Without the user's environment, a new session's variables aren't there
        played.program("plain", |call| if call.var("TOOL").is_none() { 0 } else { 1 });
        let ran = played.run(&Spec::new("plain").start_env(StartEnv::Own), None).unwrap();
        assert!(ran.success());
    }

    #[test]
    fn a_missing_program_cant_start_and_a_bare_one_is_found_on_the_path() {
        let played = Played::new();
        assert_eq!(
            played.run(&Spec::new("git"), None).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        played.program("git", |_| 0).set_session_var("PATH", "/usr/bin");
        assert!(played.is_file(Path::new("/usr/bin/git")));
        assert!(!played.is_file(Path::new("/elsewhere/git")));
        assert!(played.run(&Spec::new("/usr/bin/git"), None).unwrap().success());
        played.program("/opt/ls/server", |_| 3);
        assert!(played.is_file(Path::new("/opt/ls/server")));
        assert!(played.run(&Spec::new("server"), None).is_err(), "a program at a path isn't on the PATH");
    }

    /// A blocking program ended for taking too long ends what it started too when it has a group of its own, and
    /// alone when it hasn't.
    #[test]
    fn a_blocking_program_ended_at_its_limit_ends_its_group() {
        let played = Played::new();
        let (child_tx, child_rx) = std::sync::mpsc::channel();
        played.program("install", move |call| {
            let _ = child_tx.send(call.start_child());
            call.wait_until_ended();
            0
        });
        for (spec, group) in [
            (Spec::new("install").tree(), true),
            (Spec::new("install").own_group(), true),
            (Spec::new("install"), false),
        ] {
            let mut started = played.start_blocking(&spec).unwrap();
            let mut child = None;
            // (Its limit is reached once it has started its child)
            let exit = wait_within(started.process.as_mut(), || {
                child = Some(child_rx.recv().unwrap());
                true
            });
            assert_eq!(exit, None, "ended at its limit");
            assert_eq!(played.is_running(child.unwrap()), !group);
        }
    }

    /// A killed program that sees it was killed and returns before `kill` has ended it was killed all the same: it
    /// was kept as ending well, which failed tests of what's killed on a busy computer.
    #[test]
    fn a_killed_program_returning_first_has_no_exit_code() {
        let proc = Proc::new(1, None);
        proc.lock().killed = true;
        proc.end(Exit { code: Some(0) });
        assert_eq!(proc.exit(), Some(Exit { code: None }));
    }

    #[tokio::test]
    async fn ending_a_tree_ends_what_its_program_started_and_ending_it_alone_doesnt() {
        let played = Played::new();
        let (child_tx, child_rx) = std::sync::mpsc::channel();
        played.program("script", move |call| {
            let _ = child_tx.send(call.start_child());
            call.wait_until_ended();
            0
        });
        let mut started = played.start(&Spec::new("script").own_group()).unwrap();
        let child = child_rx.recv().unwrap();
        assert!(played.is_running(child));
        started.process.end_tree();
        assert_eq!(started.process.wait().await.unwrap(), Exit { code: None });
        assert!(!played.is_running(child));
        // A program that ends on its own leaves what it started running, unless it's a tree.
        let (child_tx, child_rx) = std::sync::mpsc::channel();
        played.program("leaves", move |call| {
            let _ = child_tx.send(call.start_child());
            0
        });
        let mut started = played.start(&Spec::new("leaves")).unwrap();
        started.process.wait().await.unwrap();
        assert!(played.is_running(child_rx.recv().unwrap()));
        let mut started = played.start(&Spec::new("leaves").tree()).unwrap();
        started.process.wait().await.unwrap();
        assert!(!played.is_running(child_rx.recv().unwrap()));
    }

    #[test]
    fn an_async_program_ended_while_it_waits_ends_at_once() {
        let played = Played::new();
        played.program_async("server", |call| {
            Box::pin(async move {
                std::future::pending::<()>().await;
                drop(call);
                0
            })
        });
        let mut started = played.start_blocking(&Spec::new("server")).unwrap();
        assert_eq!(started.process.try_wait().unwrap(), None);
        started.process.kill();
        assert_eq!(started.process.wait().unwrap(), Exit { code: None });
    }

    #[test]
    fn a_pty_program_reads_typed_input_and_is_told_its_size() {
        let played = Played::new();
        played.program("pwsh", |mut call| {
            let line = call.read_line().unwrap_or_default();
            let size = call.size().unwrap();
            call.print(&format!("got {line} in {} {}\r\n", size.rows, size.cols));
            3
        });
        let started = played
            .start_pty(&Spec::new("pwsh"), TerminalSize { cols: 90, rows: 25 })
            .unwrap();
        let pid = started.id.unwrap();
        let PtyStarted { mut reader, mut writer, terminal, process, .. } = started;
        terminal.resize(TerminalSize { cols: 150, rows: 40 }).unwrap();
        writer.write_all(b"yes\r").unwrap();
        assert_eq!(process.wait(), Some(Exit { code: Some(3) }));
        drop(terminal);
        let mut out = String::new();
        reader.read_to_string(&mut out).unwrap();
        assert_eq!(out, "got yes in 40 150\r\n", "it was resized before the line was typed");
        assert_eq!(
            played.sizes_of(pid),
            [TerminalSize { cols: 90, rows: 25 }, TerminalSize { cols: 150, rows: 40 }]
        );
    }

    #[tokio::test]
    async fn downloads_are_answered_only_as_the_test_says() {
        let played = Played::new();
        played.answer("https://cdn.example.com/a.json", 200, "{}");
        played.answer("https://cdn.example.com/gone", 404, "");
        assert_eq!(played.download("https://cdn.example.com/a.json", 10).await.unwrap(), b"{}");
        assert!(played.download("https://cdn.example.com/a.json", 1).await.unwrap_err().contains("larger"));
        assert!(played.download("https://cdn.example.com/gone", 10).await.unwrap_err().contains("404"));
        assert!(played.download("https://cdn.myfi.ws/x", 10).await.unwrap_err().contains("no network"));
        assert_eq!(played.asked().len(), 4);
    }
}

