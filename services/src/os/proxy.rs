//! Proxy Terminal inside Task Proxy: a program asked for as Task Proxy's own with `--proxy-terminal` first
//! (`services::script_shell`) is the `proxsh` library run on a thread here, so a script needs no terminal program and,
//! on Windows, no console, which a window program like Task Proxy doesn't have.
//!
//! The library is given its own computer (`Hosted`): what it prints goes to the run's screen (`Screen`) or pipes, what
//! it asks for (`Read-Host`) is read from what's typed there, and each program the script starts is given a
//! pseudo-terminal of its own on that screen, so it draws, colors and asks as in a terminal window. Several scripts run
//! at once, each with its own folder, environment and stop: nothing here is the whole process's.

use super::*;
use proxsh::system::{Cancel, Input, Output, RealSystem, SharedWriter, Spawn, System};
use std::collections::VecDeque;
use std::fs::File;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};

/// How long a stopped script may take to end (a `finally` block, a request it's waiting on) before it's left to end on
/// its own, its run over.
const STOP_GRACE: Duration = Duration::from_secs(3);
/// How long the screen waits for more from a program that ended while something it left running holds its terminal.
const LAST_OUTPUT: Duration = Duration::from_millis(400);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A pipe's end as a file, which a program can be given and both kinds of reader read.
#[cfg(unix)]
fn as_file(end: impl Into<std::os::fd::OwnedFd>) -> File {
    File::from(end.into())
}
#[cfg(windows)]
fn as_file(end: impl Into<std::os::windows::io::OwnedHandle>) -> File {
    File::from(end.into())
}

/// Whether `spec` asks for Proxy Terminal, run here rather than as a program (one in a window of its own is one).
pub(super) fn asked(spec: &Spec, own: Option<&str>) -> bool {
    !spec.new_console && own == Some(spec.program.as_str()) && spec.args.first().is_some_and(|arg| arg == crate::services::script_shell::PROXY_TERMINAL_ARG)
}

/// The whole environment of a program started with `changes` over `start`, in which a later value replaces one of the
/// same name (in any case on Windows).
pub(super) fn environment(start: Vec<(String, String)>, changes: &[(String, Option<String>)], any_case: bool) -> Vec<(String, String)> {
    let mut env = start;
    for (name, value) in changes {
        env.retain(|(n, _)| !(n == name || any_case && n.eq_ignore_ascii_case(name)));
        if let Some(value) = value {
            env.push((name.clone(), value.clone()));
        }
    }
    env
}

/// Whether a script is to stop, and what stops with it.
#[derive(Default)]
struct Stop {
    /// Stop was pressed (or the run dropped), rather than Ctrl+C typed.
    stopped: AtomicBool,
    /// What the shell looks at between statements, in loops and while it waits.
    interrupted: Arc<AtomicBool>,
    /// Ends the programs it runs that have no terminal to be told in.
    cancel: Arc<AtomicBool>,
    /// The programs started without being waited for that may still run.
    started: Mutex<Vec<u32>>,
    screen: Option<Arc<Screen>>,
}

impl Stop {
    fn now(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.cancel.store(true, Ordering::SeqCst);
        self.interrupted.store(true, Ordering::SeqCst);
        if let Some(screen) = &self.screen {
            screen.end_programs();
        }
        for pid in std::mem::take(&mut *locked(&self.started)) {
            real::end_group(cfg!(windows).then_some(pid));
            let _ = RealSystem.stop(pid);
        }
    }
}

/// How a run ended, once it has, waited for by threads and by tasks.
struct Ended {
    exit: Mutex<Option<Exit>>,
    changed: Condvar,
    told: tokio::sync::watch::Sender<Option<Exit>>,
}

impl Ended {
    fn new() -> Arc<Self> {
        Arc::new(Ended { exit: Mutex::new(None), changed: Condvar::new(), told: tokio::sync::watch::channel(None).0 })
    }

    fn set(&self, exit: Exit) {
        let mut kept = locked(&self.exit);
        if kept.is_none() {
            *kept = Some(exit);
            self.changed.notify_all();
            self.told.send_replace(Some(exit));
        }
    }

    fn get(&self) -> Option<Exit> {
        *locked(&self.exit)
    }

    /// Waits for the end, for at most `limit`.
    fn wait(&self, limit: Option<Duration>) -> Option<Exit> {
        let kept = locked(&self.exit);
        match limit {
            Some(limit) => *self.changed.wait_timeout_while(kept, limit, |exit| exit.is_none()).unwrap_or_else(|p| p.into_inner()).0,
            None => *self.changed.wait_while(kept, |exit| exit.is_none()).unwrap_or_else(|p| p.into_inner()),
        }
    }
}

/// A script running here.
#[derive(Clone)]
struct Run {
    stop: Arc<Stop>,
    ended: Arc<Ended>,
}

impl Run {
    /// Stops it and what it runs. It's over within `STOP_GRACE` even when it doesn't end.
    fn end(&self) {
        if self.ended.get().is_some() || self.stop.stopped.load(Ordering::SeqCst) {
            return;
        }
        self.stop.now();
        let run = self.clone();
        std::thread::spawn(move || {
            if run.ended.wait(Some(STOP_GRACE)).is_none() {
                run.ended.set(Exit { code: None });
                if let Some(screen) = &run.stop.screen {
                    screen.close();
                }
            }
        });
    }
}

// ---- The screen ----

/// A program on the screen: what's typed goes to it.
struct Shown {
    id: usize,
    /// Whether it draws on the screen, rather than into a pipe (`git log | less`: keys are for `less`).
    draws: bool,
    writer: Box<dyn Write + Send>,
    terminal: Box<dyn Terminal>,
    end: Box<dyn FnMut() + Send + Sync>,
}

/// What a run's screen shows is written to `out`, which its reader (Terminals) reads.
struct Painted {
    out: Option<File>,
    /// Where the cursor is, for Windows' pseudo-terminals, which ask as each program starts and draw from there.
    cursor: Option<Cursor>,
}

struct Screen {
    painted: Mutex<Painted>,
    size: Mutex<TerminalSize>,
    programs: Mutex<Vec<Shown>>,
    next: AtomicUsize,
    /// What's typed while no program is there to read it.
    typed: Mutex<VecDeque<u8>>,
    pressed: Condvar,
    /// No more will be typed.
    closed: AtomicBool,
    interrupted: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
}

impl Screen {
    fn new(size: TerminalSize, out: File, follow_cursor: bool, interrupted: Arc<AtomicBool>, cancel: Arc<AtomicBool>) -> Arc<Self> {
        Arc::new(Screen {
            painted: Mutex::new(Painted { out: Some(out), cursor: follow_cursor.then(|| Cursor::new(size)) }),
            size: Mutex::new(size),
            programs: Mutex::default(),
            next: AtomicUsize::new(0),
            typed: Mutex::default(),
            pressed: Condvar::new(),
            closed: AtomicBool::new(false),
            interrupted,
            cancel,
        })
    }

    /// Shows bytes as a terminal is sent them.
    fn paint(&self, bytes: &[u8]) -> io::Result<()> {
        let mut painted = locked(&self.painted);
        if let Some(cursor) = &mut painted.cursor {
            cursor.follow(bytes);
        }
        match &mut painted.out {
            Some(out) => out.write_all(bytes),
            None => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }

    /// Where the cursor is, as a terminal answers when asked.
    fn cursor_answer(&self) -> Vec<u8> {
        let (row, column) = locked(&self.painted).cursor.as_ref().map_or((1, 1), Cursor::at);
        format!("\x1b[{row};{column}R").into_bytes()
    }

    fn resize(&self, size: TerminalSize) {
        *locked(&self.size) = size;
        if let Some(cursor) = &mut locked(&self.painted).cursor {
            cursor.resize(size);
        }
        for program in locked(&self.programs).iter() {
            let _ = program.terminal.resize(size);
        }
    }

    /// Sends what's typed to the program on the screen, or keeps it for what the script asks next. Ctrl+C stops the
    /// script too, as it does in a terminal, once the program it reaches has ended.
    fn type_in(&self, bytes: &[u8]) -> io::Result<()> {
        let stops = bytes.contains(&3);
        if stops {
            self.interrupted.store(true, Ordering::SeqCst);
        }
        let mut programs = locked(&self.programs);
        let at = programs.iter().rposition(|p| p.draws).or_else(|| programs.len().checked_sub(1));
        if let Some(at) = at {
            let program = &mut programs[at];
            return program.writer.write_all(bytes).and_then(|()| program.writer.flush());
        }
        drop(programs);
        if stops {
            self.cancel.store(true, Ordering::SeqCst);
        }
        locked(&self.typed).extend(bytes);
        self.pressed.notify_all();
        Ok(())
    }

    /// The next byte typed: None once `over`, or no more will be.
    fn next_byte(&self, over: &dyn Fn() -> bool) -> Option<u8> {
        let mut typed = locked(&self.typed);
        loop {
            if let Some(byte) = typed.pop_front() {
                return Some(byte);
            }
            if over() || self.closed.load(Ordering::SeqCst) {
                return None;
            }
            // (Looked at now and then too: what ends the wait may be told elsewhere)
            typed = self.pressed.wait_timeout(typed, Duration::from_millis(50)).unwrap_or_else(|p| p.into_inner()).0;
        }
    }

    /// A line typed, shown as it's typed unless `secret`, with Backspace taking back a character. None when it was
    /// stopped before Enter.
    fn read_line(&self, secret: bool, over: &dyn Fn() -> bool) -> Option<String> {
        let mut line: Vec<u8> = Vec::new();
        loop {
            let byte = self.next_byte(over)?;
            match byte {
                b'\r' | b'\n' => {
                    // (The caller of a secret's read ends its line itself)
                    if !secret {
                        let _ = self.paint(b"\r\n");
                    }
                    return Some(String::from_utf8_lossy(&line).into_owned());
                }
                3 => return None,
                8 | 127 => {
                    let text = String::from_utf8_lossy(&line).into_owned();
                    if let Some(last) = text.chars().next_back() {
                        line.truncate(line.len().saturating_sub(last.len_utf8()));
                        if !secret {
                            let wide = unicode_width(last);
                            let _ = self.paint("\u{8} \u{8}".repeat(wide).as_bytes());
                        }
                    }
                }
                // (An arrow key, or a terminal's answer: no part of the line)
                0x1b => self.skip_sequence(over),
                byte if byte < 32 && byte != b'\t' => {}
                byte => {
                    line.push(byte);
                    if !secret {
                        let _ = self.paint(&[byte]);
                    }
                }
            }
        }
    }

    fn skip_sequence(&self, over: &dyn Fn() -> bool) {
        let introduced = locked(&self.typed).front().is_some_and(|b| matches!(b, b'[' | b'O'));
        if !introduced {
            return;
        }
        let _ = self.next_byte(over);
        while let Some(byte) = self.next_byte(over) {
            if (0x40..=0x7e).contains(&byte) {
                break;
            }
        }
    }

    fn show(&self, draws: bool, writer: Box<dyn Write + Send>, terminal: Box<dyn Terminal>, end: Box<dyn FnMut() + Send + Sync>) -> usize {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        locked(&self.programs).push(Shown { id, draws, writer, terminal, end });
        id
    }

    fn answer(&self, id: usize, bytes: &[u8]) {
        if let Some(program) = locked(&self.programs).iter_mut().find(|p| p.id == id) {
            let _ = program.writer.write_all(bytes).and_then(|()| program.writer.flush());
        }
    }

    /// Takes a program that ended off the screen. (Let go outside the lock: closing a Windows pseudo-terminal waits
    /// for its last output to be read)
    fn hide(&self, id: usize) {
        let gone = {
            let mut programs = locked(&self.programs);
            programs.iter().position(|p| p.id == id).map(|at| programs.remove(at))
        };
        drop(gone);
    }

    fn end_programs(&self) {
        for program in locked(&self.programs).iter_mut() {
            (program.end)();
        }
        self.pressed.notify_all();
    }

    /// Nothing more is shown or typed: its reader reaches the end.
    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.pressed.notify_all();
        locked(&self.painted).out.take();
    }
}

fn unicode_width(c: char) -> usize {
    if c == '\t' { 1 } else { unicode_width::UnicodeWidthChar::width(c).unwrap_or(0) }
}

/// What the script itself prints, each line's end made a terminal's (`\r\n`).
struct Lines {
    screen: Arc<Screen>,
    after_return: bool,
}

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut shown = Vec::with_capacity(bytes.len() + 8);
        for &byte in bytes {
            if byte == b'\n' && !self.after_return {
                shown.push(b'\r');
            }
            shown.push(byte);
            self.after_return = byte == b'\r';
        }
        self.screen.paint(&shown)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Follows a screen's output to know where its cursor is.
struct Cursor {
    term: alacritty_terminal::Term<alacritty_terminal::event::VoidListener>,
    parser: alacritty_terminal::vte::ansi::Processor,
}

impl Cursor {
    fn new(size: TerminalSize) -> Self {
        Cursor {
            term: alacritty_terminal::Term::new(alacritty_terminal::term::Config { scrolling_history: 0, ..Default::default() }, &Self::sized(size), alacritty_terminal::event::VoidListener),
            parser: Default::default(),
        }
    }

    fn sized(size: TerminalSize) -> alacritty_terminal::term::test::TermSize {
        alacritty_terminal::term::test::TermSize::new(usize::from(size.cols.max(2)), usize::from(size.rows.max(1)))
    }

    fn follow(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    fn resize(&mut self, size: TerminalSize) {
        self.term.resize(Self::sized(size));
    }

    /// Its row and column, from 1.
    fn at(&self) -> (i32, usize) {
        let point = self.term.grid().cursor.point;
        (point.line.0 + 1, point.column.0 + 1)
    }
}

// ---- The computer the script runs on ----

/// Where what the script reads comes from.
#[derive(Clone)]
enum Typed {
    Screen(Arc<Screen>),
    Pipe(Arc<File>),
    Nothing,
}

/// The computer as a script run here sees it: this one, with its programs on the run's screen.
#[derive(Clone)]
struct Hosted {
    os: Arc<dyn Os>,
    /// This computer; a played one in a test.
    base: Arc<dyn System>,
    /// A test's: its programs run as `base` runs them, rather than started here.
    played: bool,
    own: Option<String>,
    typed: Typed,
    /// What the shell prints to, to tell a program's output meant for it from one captured.
    out: SharedWriter,
    err: SharedWriter,
    /// The output's own pipe, which a program is given as it is.
    out_pipe: Option<Arc<File>>,
    err_pipe: Option<Arc<File>>,
    limits: Option<ScriptPerformance>,
    stop: Arc<Stop>,
}

impl Hosted {
    fn screen(&self) -> Option<&Arc<Screen>> {
        self.stop.screen.as_ref()
    }

    fn over(&self) -> bool {
        self.stop.interrupted.load(Ordering::SeqCst) || self.stop.stopped.load(Ordering::SeqCst)
    }

    fn limit(&self, pid: Option<u32>) {
        if let (Some(limits), Some(pid)) = (self.limits, pid) {
            self.os.limit_started(pid, limits);
        }
    }

    fn is(&self, output: &Output, writer: &SharedWriter) -> bool {
        matches!(output, Output::Shared(w) if Arc::ptr_eq(&w.0, &writer.0))
    }

    /// Runs a program on the screen, in a pseudo-terminal of its own.
    fn run_on_screen(&self, screen: &Arc<Screen>, spawn: &Spawn) -> io::Result<i32> {
        let env = spawn.env.iter().map(|(name, value)| (name.clone(), Some(value.clone())));
        let spec = Spec::new(&spawn.program).args(spawn.args.iter().cloned()).start_env(StartEnv::Empty).envs(env).cwd(&spawn.cwd);
        let size = *locked(&screen.size);
        let started = self.os.start_pty(&spec, size).map_err(io::Error::other)?;
        self.limit(started.id);
        let PtyStarted { reader, writer, terminal, process, .. } = started;
        let mut kill = process.killer();
        let shown = screen.show(true, writer, terminal, process.killer());
        // (Stopped just before it was on the screen to be ended)
        if self.stop.stopped.load(Ordering::SeqCst) {
            kill();
        }
        let done = self.follow(screen, reader, shown);
        let exit = process.wait();
        if cfg!(windows) {
            // (Its last output comes as its pseudo-terminal closes)
            screen.hide(shown);
            done.wait();
        } else {
            done.wait();
            screen.hide(shown);
        }
        Ok(exit.and_then(|exit| exit.code).unwrap_or(130))
    }

    /// Shows what a program's terminal prints until it ends, answering Windows' question of where the cursor is.
    fn follow(&self, screen: &Arc<Screen>, mut reader: Box<dyn Read + Send>, shown: usize) -> Shows {
        let shows = Shows::default();
        let (screen, told) = (screen.clone(), shows.clone());
        std::thread::spawn(move || {
            let mut query = crate::services::terminal_controller::StartupCursorQuery::new(locked(&screen.painted).cursor.is_some());
            let mut buffer = vec![0u8; 64 * 1024];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                    // (Linux ends a terminal nothing holds with an error)
                    Err(_) => break,
                    Ok(count) => {
                        let (bytes, asked) = query.filter(&buffer[..count]);
                        if asked {
                            screen.answer(shown, &screen.cursor_answer());
                        }
                        if screen.paint(&bytes).is_err() {
                            break;
                        }
                        told.0.0.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
            let _ = screen.paint(&query.finish());
            told.end();
        });
        shows
    }

    /// Runs a program with some of its input and output redirected. With a screen on Linux and macOS it still has a
    /// terminal, for what it asks there (`sudo`'s password, `less`' keys) and what it writes to the screen.
    fn run_redirected(&self, spawn: &Spawn, stdin: Input, stdout: Output, stderr: Output) -> io::Result<i32> {
        use std::process::{Command, Stdio};
        let mut command = Command::new(&spawn.program);
        command.args(&spawn.args).current_dir(&spawn.cwd).env_clear().envs(spawn.env.iter().cloned());
        let draws = self.is(&stdout, &self.out);
        #[cfg(unix)]
        let tty = match self.screen() {
            Some(screen) => Some(Tty::open(*locked(&screen.size))?),
            None => None,
        };
        let mut feed = None;
        #[allow(unused_mut, reason = "only a computer without a terminal for it types into a pipe")]
        let mut typing = false;
        command.stdin(match stdin {
            Input::Inherit => match &self.typed {
                #[cfg(unix)]
                Typed::Screen(_) => tty.as_ref().map_or_else(|| Ok(Stdio::null()), |tty| tty.slave.try_clone().map(Stdio::from))?,
                #[cfg(not(unix))]
                Typed::Screen(_) => {
                    typing = true;
                    Stdio::piped()
                }
                Typed::Pipe(pipe) => Stdio::from(pipe.try_clone()?),
                Typed::Nothing => Stdio::null(),
            },
            Input::Null => Stdio::null(),
            Input::File(file) => Stdio::from(file),
            Input::Pipe(pipe) => Stdio::from(pipe),
            Input::Bytes(bytes) => {
                feed = Some(bytes);
                Stdio::piped()
            }
        });
        let mut copies: Vec<(bool, SharedWriter)> = Vec::new();
        let mut to = |output: Output, errors: bool| -> io::Result<Stdio> {
            let (screens, pipe) = if errors { (&self.err, &self.err_pipe) } else { (&self.out, &self.out_pipe) };
            let own = self.is(&output, screens) || self.is(&output, &self.out);
            Ok(match output {
                #[cfg(unix)]
                Output::Shared(_) if own && tty.is_some() => tty.as_ref().map(|tty| tty.slave.try_clone()).transpose()?.map_or_else(Stdio::null, Stdio::from),
                Output::Shared(_) if own && pipe.is_some() => pipe.as_ref().map(|pipe| pipe.try_clone()).transpose()?.map_or_else(Stdio::null, Stdio::from),
                Output::Shared(writer) => {
                    copies.push((errors, writer));
                    Stdio::piped()
                }
                // (Never Task Proxy's own)
                Output::Inherit | Output::Null => Stdio::null(),
                Output::File(file) => Stdio::from(file),
                Output::Pipe(pipe) => Stdio::from(pipe),
            })
        };
        let (out, err) = (to(stdout, false)?, to(stderr, true)?);
        command.stdout(out).stderr(err);
        #[cfg(unix)]
        match &tty {
            Some(tty) => tty.lead(&mut command),
            None => {
                std::os::unix::process::CommandExt::process_group(&mut command, 0);
            }
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        let mut child = command.spawn()?;
        // (Its ends of the pipes are its alone now, so what reads them sees them end)
        drop(command);
        let pid = child.id();
        self.limit(Some(pid));
        #[cfg(unix)]
        let on_screen = match (tty, self.screen()) {
            (Some(Tty { slave, master, reader, writer }), Some(screen)) => {
                drop(slave);
                let shown = screen.show(draws, writer, Box::new(real::PtyTerminal::new(master)), Box::new(move || real::end_group(Some(pid))));
                Some((screen, shown, self.follow(screen, reader, shown)))
            }
            _ => None,
        };
        #[cfg(not(unix))]
        let _ = draws;
        let ended = AtomicBool::new(false);
        let code = std::thread::scope(|scope| {
            let typed_on = if let Typed::Screen(screen) = &self.typed { typing.then_some(screen) } else { None };
            if let Some(screen) = typed_on
                && let Some(mut input) = child.stdin.take()
            {
                let over = || ended.load(Ordering::SeqCst) || self.over();
                scope.spawn(move || {
                    while let Some(line) = screen.read_line(false, &over) {
                        if input.write_all(format!("{line}\r\n").as_bytes()).is_err() {
                            break;
                        }
                    }
                });
            } else if let (Some(bytes), Some(mut input)) = (feed, child.stdin.take()) {
                scope.spawn(move || {
                    let _ = input.write_all(&bytes);
                });
            }
            for (errors, mut writer) in copies {
                let reader: Option<Box<dyn Read + Send>> = if errors { child.stderr.take().map(|r| Box::new(r) as _) } else { child.stdout.take().map(|r| Box::new(r) as _) };
                scope.spawn(move || {
                    if let Some(mut reader) = reader {
                        let _ = io::copy(&mut reader, &mut writer);
                    }
                });
            }
            let cancelled = || self.stop.cancel.load(Ordering::SeqCst) || spawn.cancel.as_ref().is_some_and(Cancel::is_cancelled);
            let mut pause = Duration::from_micros(250);
            let status = loop {
                match child.try_wait() {
                    Ok(None) if cancelled() => {
                        real::end_group(Some(pid));
                        let _ = child.kill();
                        break child.wait();
                    }
                    Ok(None) => {
                        std::thread::sleep(pause);
                        pause = (pause * 2).min(Duration::from_millis(20));
                    }
                    Ok(Some(status)) => break Ok(status),
                    Err(err) => break Err(err),
                }
            };
            ended.store(true, Ordering::SeqCst);
            status.map(exit_code)
        });
        #[cfg(unix)]
        if let Some((screen, shown, done)) = on_screen {
            done.wait();
            screen.hide(shown);
        }
        code
    }

    /// Runs a script that a script runs with the program running it (`(Get-Process -Id $PID).Path`): here too.
    fn run_nested(&self, spawn: &Spawn, stdin: Input, stdout: Output, stderr: Output) -> io::Result<i32> {
        let typed = match stdin {
            Input::Inherit => self.typed.clone(),
            Input::Null => Typed::Nothing,
            Input::File(file) => Typed::Pipe(Arc::new(file)),
            Input::Pipe(pipe) => Typed::Pipe(Arc::new(as_file(pipe))),
            Input::Bytes(bytes) => {
                let (reader, mut writer) = io::pipe()?;
                std::thread::spawn(move || {
                    let _ = writer.write_all(&bytes);
                });
                Typed::Pipe(Arc::new(as_file(reader)))
            }
        };
        let to = |output: Output| -> (SharedWriter, Option<Arc<File>>) {
            match output {
                Output::Shared(writer) => (writer, None),
                Output::File(file) => (SharedWriter::new(file), None),
                Output::Pipe(pipe) => (SharedWriter::new(pipe), None),
                Output::Null | Output::Inherit => (SharedWriter::new(io::sink()), None),
            }
        };
        let ((out, out_pipe), (err, err_pipe)) = (to(stdout), to(stderr));
        let nested = Hosted { typed, out, err, out_pipe, err_pipe, ..self.clone() };
        let (args, env, cwd) = (spawn.args.clone(), spawn.env.clone(), spawn.cwd.clone());
        let thread = std::thread::Builder::new().name("proxsh".into()).stack_size(proxsh::cli::STACK_SIZE).spawn(move || run_shell(nested, &args, env, cwd))?;
        Ok(thread.join().unwrap_or(1))
    }
}

/// Whether a program's terminal has shown all it printed, and how often it showed more.
#[derive(Clone, Default)]
struct Shows(Arc<(AtomicUsize, Mutex<bool>, Condvar)>);

impl Shows {
    fn end(&self) {
        *locked(&self.0.1) = true;
        self.0.2.notify_all();
    }

    /// Waits for the last of it, while more keeps coming: something the program left running may hold its terminal for
    /// good.
    fn wait(&self) {
        let mut done = locked(&self.0.1);
        while !*done {
            let seen = self.0.0.load(Ordering::SeqCst);
            done = self.0.2.wait_timeout_while(done, LAST_OUTPUT, |done| !*done).unwrap_or_else(|p| p.into_inner()).0;
            if self.0.0.load(Ordering::SeqCst) == seen {
                break;
            }
        }
    }
}

fn exit_code(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(1)
}

/// A terminal for a program some of whose input or output goes elsewhere.
#[cfg(unix)]
struct Tty {
    slave: File,
    master: Box<dyn portable_pty::MasterPty + Send>,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
}

#[cfg(unix)]
impl Tty {
    fn open(size: TerminalSize) -> io::Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        let pair = portable_pty::native_pty_system().openpty(real::pty_size(size)).map_err(io::Error::other)?;
        let name = pair.master.tty_name().ok_or_else(|| io::Error::other("the terminal has no name"))?;
        // (Not Task Proxy's own terminal)
        let slave = std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOCTTY).open(name)?;
        let reader = pair.master.try_clone_reader().map_err(io::Error::other)?;
        let writer = pair.master.take_writer().map_err(io::Error::other)?;
        Ok(Tty { slave, master: pair.master, reader, writer })
    }

    /// Makes the program lead a session of its own on this terminal, as one started in a terminal window does, but
    /// without the hangup its windows would be sent as it ends (`real::start_pty`).
    fn lead(&self, command: &mut std::process::Command) {
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        let terminal = self.slave.as_raw_fd();
        // SAFETY: only calls allowed between fork and exec, on a descriptor open until the exec.
        unsafe {
            command.pre_exec(move || {
                if libc::setsid() == -1 || libc::ioctl(terminal, libc::TIOCSCTTY as _, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
                libc::signal(libc::SIGHUP, libc::SIG_IGN);
                Ok(())
            });
        }
    }
}

/// A program started without being waited for, ended with the script when that's stopped.
struct Background {
    running: Box<dyn proxsh::computer::Running>,
    stop: Arc<Stop>,
}

impl Background {
    fn gone(&self) {
        let pid = self.running.id();
        locked(&self.stop.started).retain(|p| *p != pid);
    }
}

impl proxsh::computer::Running for Background {
    fn id(&self) -> u32 {
        self.running.id()
    }

    fn wait(&mut self) -> io::Result<i32> {
        let code = self.running.wait();
        self.gone();
        code
    }

    fn try_wait(&mut self) -> io::Result<Option<i32>> {
        let code = self.running.try_wait();
        if matches!(code, Ok(Some(_))) {
            self.gone();
        }
        code
    }

    fn output(&mut self, errors: bool) -> String {
        self.running.output(errors)
    }
}

impl System for Hosted {
    fn find(&self, name: &str, path: &str, cwd: &Path) -> Option<String> {
        self.base.find(name, path, cwd)
    }

    fn run(&self, spawn: &Spawn, stdin: Input, stdout: Output, stderr: Output) -> io::Result<i32> {
        if self.own.as_deref() == Some(spawn.program.as_str()) && spawn.args.first().is_some_and(|arg| arg == crate::services::script_shell::PROXY_TERMINAL_ARG) {
            return self.run_nested(spawn, stdin, stdout, stderr);
        }
        if let (Some(screen), Input::Inherit, Typed::Screen(_)) = (self.screen(), &stdin, &self.typed)
            && self.is(&stdout, &self.out)
            && self.is(&stderr, &self.err)
        {
            return self.run_on_screen(screen, spawn);
        }
        if self.played {
            return self.base.run(spawn, stdin, stdout, stderr);
        }
        self.run_redirected(spawn, stdin, stdout, stderr)
    }

    fn start(&self, spawn: &Spawn, window: bool, io: proxsh::system::StartIo) -> io::Result<Box<dyn proxsh::system::Running>> {
        let running = self.base.start(spawn, window, io)?;
        self.limit(Some(running.id()));
        locked(&self.stop.started).push(running.id());
        Ok(Box::new(Background { running, stop: self.stop.clone() }))
    }

    fn affinity(&self, pid: u32) -> io::Result<u64> {
        self.base.affinity(pid)
    }

    fn set_affinity(&self, pid: u32, mask: u64) -> io::Result<()> {
        // (A script limiting itself, by `$PID`, would limit Task Proxy)
        if pid == self.pid() { Ok(()) } else { self.base.set_affinity(pid, mask) }
    }

    fn now_ms(&self) -> i64 {
        self.base.now_ms()
    }

    fn local_offset(&self, secs: i64) -> i32 {
        self.base.local_offset(secs)
    }

    fn pid(&self) -> u32 {
        self.base.pid()
    }

    fn processes(&self) -> io::Result<Vec<proxsh::system::ProcessInfo>> {
        self.base.processes()
    }

    /// A script that stops itself (`Stop-Process -Id $PID`) ends, not Task Proxy, whose process it runs in.
    fn stop(&self, pid: u32) -> io::Result<()> {
        if pid == self.pid() {
            self.stop.now();
            return Ok(());
        }
        self.base.stop(pid)
    }

    fn signal(&self, id: u32, group: bool, signal: i32) -> io::Result<()> {
        if id == self.pid() {
            // (0 only asks whether it's there)
            if signal != 0 {
                self.stop.now();
            }
            return Ok(());
        }
        self.base.signal(id, group, signal)
    }

    fn listeners(&self) -> io::Result<Vec<proxsh::system::Listener>> {
        self.base.listeners()
    }

    fn addresses(&self) -> io::Result<Vec<proxsh::system::NetAddress>> {
        self.base.addresses()
    }

    fn os(&self) -> &'static str {
        self.base.os()
    }

    fn temp_folder(&self) -> String {
        self.base.temp_folder()
    }

    fn read_line(&self, secret: bool) -> io::Result<String> {
        match &self.typed {
            Typed::Screen(screen) => Ok(screen.read_line(secret, &|| self.over()).unwrap_or_default()),
            Typed::Pipe(pipe) => {
                // (A byte at a time: what follows the line is for what reads next)
                let (mut line, mut byte) = (Vec::new(), [0u8; 1]);
                while (&**pipe).read(&mut byte)? == 1 && byte[0] != b'\n' {
                    line.push(byte[0]);
                }
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                Ok(String::from_utf8_lossy(&line).into_owned())
            }
            Typed::Nothing => Ok(String::new()),
        }
    }

    fn read_key(&self) -> Option<char> {
        match &self.typed {
            Typed::Screen(screen) => Some(screen.next_byte(&|| self.over()).map_or('\0', char::from)),
            _ => None,
        }
    }

    fn screen_width(&self) -> Option<usize> {
        self.screen().map(|screen| usize::from(locked(&screen.size).cols))
    }
}

// ---- Running ----

/// Runs what `args` ask for (PowerShell's own, after `--proxy-terminal`) on this thread, giving its exit code.
fn run_shell(hosted: Hosted, args: &[String], env: Vec<(String, String)>, cwd: PathBuf) -> i32 {
    use proxsh::cli::Action;
    let action = proxsh::cli::action(args);
    let (stop, err) = (hosted.stop.clone(), hosted.err.clone());
    let config = proxsh::Config {
        env,
        cwd,
        stdout: proxsh::Term::Writer(hosted.out.clone()),
        stderr: proxsh::Term::Writer(hosted.err.clone()),
        stdin: !matches!(hosted.typed, Typed::Nothing),
        color: hosted.screen().is_some(),
        system: Arc::new(hosted),
    };
    let mut shell = proxsh::Shell::new(config);
    shell.interrupted = stop.interrupted.clone();
    shell.cancel = Some(Cancel::from_flag(stop.cancel.clone()));
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match action {
        Action::Script { file, args, powershell } => shell.run_file_as(&file, args, powershell),
        Action::Command { text, powershell: true, args } => shell.run_powershell(&text, args),
        Action::Command { text, powershell: false, args } => {
            shell.set_args(args);
            shell.run_source(&text)
        }
        _ => {
            shell.write_err("proxsh: no script or command to run");
            2
        }
    }));
    ran.unwrap_or_else(|_| {
        let _ = err.clone().write_all(b"proxsh: the script stopped on a fault in Proxy Terminal\n");
        1
    })
}

/// Starts what `spec` asks for on a thread of its own. `env` is its whole environment.
fn launch(mut hosted: Hosted, spec: &Spec, env: Vec<(String, String)>) -> io::Result<Run> {
    hosted.limits = spec.limits;
    let run = Run { stop: hosted.stop.clone(), ended: Ended::new() };
    let (ended, stop, args) = (run.ended.clone(), run.stop.clone(), spec.args.clone());
    let cwd = match &spec.cwd {
        Some(cwd) => cwd.clone(),
        None => std::env::current_dir()?,
    };
    // (A deep stack, as the program of its own gives it: functions and scripts call each other)
    std::thread::Builder::new().name("proxsh".into()).stack_size(proxsh::cli::STACK_SIZE).spawn(move || {
        let code = run_shell(hosted, &args, env, cwd);
        if let Some(screen) = &stop.screen {
            screen.close();
        }
        ended.set(Exit { code: (!stop.stopped.load(Ordering::SeqCst)).then_some(code) });
    })?;
    Ok(run)
}

/// This computer for a script, or a test's (`programs`).
fn hosted(os: Arc<dyn Os>, programs: Option<Arc<dyn System>>, stop: Arc<Stop>, typed: Typed, out: SharedWriter, err: SharedWriter) -> Hosted {
    Hosted {
        own: os.own_program(),
        os,
        played: programs.is_some(),
        base: programs.unwrap_or_else(|| Arc::new(RealSystem)),
        typed,
        out,
        err,
        out_pipe: None,
        err_pipe: None,
        limits: None,
        stop,
    }
}

/// Runs a script on a screen of `size`, as a program in a pseudo-terminal is.
pub(super) fn start_pty(os: Arc<dyn Os>, programs: Option<Arc<dyn System>>, spec: &Spec, env: Vec<(String, String)>, size: TerminalSize, follow_cursor: bool) -> io::Result<PtyStarted> {
    let (reader, writer) = io::pipe()?;
    let mut stop = Stop::default();
    let screen = Screen::new(size, as_file(writer), follow_cursor, stop.interrupted.clone(), stop.cancel.clone());
    stop.screen = Some(screen.clone());
    // (One writer for its output and errors, so each line's end is right whichever wrote last)
    let out = SharedWriter::new(Lines { screen: screen.clone(), after_return: false });
    let run = launch(hosted(os, programs, Arc::new(stop), Typed::Screen(screen.clone()), out.clone(), out), spec, env)?;
    Ok(PtyStarted {
        // (No process of its own: `Spec::limits` limits the programs it starts)
        id: None,
        reader: Box::new(reader),
        writer: Box::new(Keys(screen.clone())),
        terminal: Box::new(ScreenTerminal(screen)),
        process: Box::new(PtyRun(run)),
    })
}

struct Keys(Arc<Screen>);

impl Write for Keys {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.type_in(bytes).map(|()| bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct ScreenTerminal(Arc<Screen>);

impl Terminal for ScreenTerminal {
    fn resize(&self, size: TerminalSize) -> Result<(), String> {
        self.0.resize(size);
        Ok(())
    }
}

struct PtyRun(Run);

impl PtyProcess for PtyRun {
    fn killer(&self) -> Box<dyn FnMut() + Send + Sync> {
        let run = self.0.clone();
        Box::new(move || run.end())
    }

    fn wait(self: Box<Self>) -> Option<Exit> {
        self.0.ended.wait(None)
    }
}

/// The ends of a piped run Task Proxy keeps, and the run.
pub(super) struct Piped {
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
    pub process: PipedRun,
}

/// Runs a script with its input and output piped as `spec` says.
pub(super) fn start_piped(os: Arc<dyn Os>, programs: Option<Arc<dyn System>>, spec: &Spec, env: Vec<(String, String)>) -> io::Result<Piped> {
    let (typed, stdin) = if spec.stdin == Io::Piped {
        let (reader, writer) = io::pipe()?;
        (Typed::Pipe(Arc::new(as_file(reader))), Some(as_file(writer)))
    } else {
        (Typed::Nothing, None)
    };
    let output = |io: Io| -> io::Result<(SharedWriter, Option<Arc<File>>, Option<File>)> {
        if io != Io::Piped {
            return Ok((SharedWriter::new(io::sink()), None, None));
        }
        let (reader, writer) = io::pipe()?;
        let writer = as_file(writer);
        Ok((SharedWriter::new(writer.try_clone()?), Some(Arc::new(writer)), Some(as_file(reader))))
    };
    let (out, out_pipe, stdout) = output(spec.stdout)?;
    let (err, err_pipe, stderr) = output(spec.stderr)?;
    let hosted = Hosted { out_pipe, err_pipe, ..hosted(os, programs, Arc::new(Stop::default()), typed, out, err) };
    let run = launch(hosted, spec, env)?;
    Ok(Piped { stdin, stdout, stderr, process: PipedRun { run, end_on_drop: spec.tree || spec.end_on_drop, tree: spec.tree } })
}

pub(super) struct PipedRun {
    run: Run,
    end_on_drop: bool,
    tree: bool,
}

impl PipedRun {
    /// With `Spec::tree`, what it left running is ended with it.
    fn left(&self, exit: Exit) -> Exit {
        if self.tree {
            for pid in std::mem::take(&mut *locked(&self.run.stop.started)) {
                real::end_group(cfg!(windows).then_some(pid));
                let _ = RealSystem.stop(pid);
            }
        }
        exit
    }
}

impl Drop for PipedRun {
    fn drop(&mut self) {
        if self.end_on_drop {
            self.run.end();
        }
    }
}

impl Process for PipedRun {
    fn id(&self) -> Option<u32> {
        None
    }

    fn wait(&mut self) -> BoxFuture<'_, io::Result<Exit>> {
        Box::pin(async move {
            let mut told = self.run.ended.told.subscribe();
            let exit = told.wait_for(Option::is_some).await.ok().and_then(|exit| *exit).unwrap_or(Exit { code: None });
            Ok(self.left(exit))
        })
    }

    fn try_wait(&mut self) -> io::Result<Option<Exit>> {
        Ok(self.run.ended.get().map(|exit| self.left(exit)))
    }

    fn end_tree(&mut self) {
        self.run.end();
    }
}

impl BlockingProcess for PipedRun {
    fn id(&self) -> Option<u32> {
        None
    }

    fn wait(&mut self) -> io::Result<Exit> {
        Ok(self.left(self.run.ended.wait(None).unwrap_or(Exit { code: None })))
    }

    fn try_wait(&mut self) -> io::Result<Option<Exit>> {
        Ok(self.run.ended.get().map(|exit| self.left(exit)))
    }

    fn kill(&mut self) {
        self.run.end();
    }
}

#[cfg(test)]
#[path = "proxy_tests.rs"]
mod tests;
