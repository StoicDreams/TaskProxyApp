//! One copy of the native app at a time: two would save over each other's data. The first copy holds a lock on
//! `native-instance.lock` in the app's data folder for as long as it runs, and listens on a local port it writes to
//! `native-instance`; a copy started after it asks it to show its window, and ends. One started with `--replace` (a new
//! build, by `RunNative.ps1`) asks it to close and open that build instead: the copy running does it itself, once it
//! has saved, so a script in its own Terminals can start a new build though the script ends with it.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const FILE: &str = "native-instance";
/// Locked by the copy running, until it ends (the system lets go of it then, however it ended).
const LOCK: &str = "native-instance.lock";
const SHOW: &str = "show";
const RESTART: &str = "restart";
/// What to open next, for the copy running to read when it's asked to restart: kept in the data folder, which only
/// this user can write, as anything on the computer can reach the port.
const NEXT_FILE: &str = "native-next";
/// Asks the copy running, if any, to close and open this build.
pub const REPLACE: &str = "--replace";
/// How long the copy running may take to save and close when it's replaced.
const CLOSE_WAIT: Duration = Duration::from_secs(60);
/// The most read of a line on the port: `show` and its line end fit many times over, and whatever else connects can't
/// make this copy keep more.
const MOST_LINE: u64 = 64;

/// Reads one line of at most `MOST_LINE` bytes.
fn read_short_line(from: impl Read) -> std::io::Result<String> {
    let mut line = String::new();
    BufReader::new(from.take(MOST_LINE)).read_line(&mut line)?;
    Ok(line)
}

/// Whether this copy is the one to run.
pub enum Claim {
    /// This is the only copy: `listener` hears from copies started later, when a port could be had, and `lock` is
    /// held while it runs, when it could be.
    First { listener: Option<TcpListener>, lock: Option<std::fs::File> },
    /// Another copy runs, and was asked to show its window.
    Other,
}

/// The port the copy running wrote in `dir`, if one ever did.
fn port_in(dir: &Path) -> Option<u16> {
    std::fs::read_to_string(dir.join(FILE)).ok()?.trim().parse().ok()
}

/// Asks the copy listening on the port written in `dir` to show its window: whether one answered.
fn ask_to_show(dir: &Path) -> bool {
    ask(dir, SHOW)
}

/// Asks the copy listening on the port written in `dir` for `what`: whether one answered that it will.
fn ask(dir: &Path, what: &str) -> bool {
    let Some(port) = port_in(dir) else { return false };
    let Ok(mut stream) = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(1)) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    // Only a copy of this app answers what it was asked; anything else on the port isn't one.
    writeln!(stream, "{what}").is_ok() && read_short_line(stream).is_ok_and(|answer| answer.trim() == what)
}

/// The lock file, opened (made when missing), or None when it can't be.
fn lock_file(dir: &Path) -> Option<std::fs::File> {
    std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(LOCK)).ok()
}

/// Claims the app for this copy, or asks the copy running to show itself.
pub fn claim(dir: &Path) -> Claim {
    // (A copy from before the lock was kept only listens)
    if ask_to_show(dir) {
        return Claim::Other;
    }
    let _ = std::fs::create_dir_all(dir);
    let lock = match lock_file(dir).map(|file| (file.try_lock(), file)) {
        Some((Ok(()), file)) => Some(file),
        // Another copy runs, started so near this one that it hasn't written its port yet (two started at once both
        // found none, and both ran: 2026-12-10). It shows its window as it opens.
        Some((Err(std::fs::TryLockError::WouldBlock), _)) => {
            let _ = ask_to_show(dir);
            return Claim::Other;
        }
        // (The lock can't be had for another reason: the app runs as it did before there was one)
        Some((Err(std::fs::TryLockError::Error(_)), _)) | None => None,
    };
    match TcpListener::bind(("127.0.0.1", 0)) {
        Ok(listener) => {
            if let Ok(address) = listener.local_addr() {
                let _ = std::fs::write(dir.join(FILE), address.port().to_string());
            }
            Claim::First { listener: Some(listener), lock }
        }
        // With no port to listen on, the app still runs, kept to one copy by its lock alone.
        Err(err) => {
            eprintln!("Task Proxy can't hear from copies started later: {err}");
            Claim::First { listener: None, lock }
        }
    }
}

/// Whether something takes connections on `port`.
fn answers(port: u16) -> bool {
    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(500)).is_ok()
}

/// Whether a copy runs in `dir`: one answers on its port, or holds the lock.
fn running(dir: &Path) -> bool {
    let listening = port_in(dir).is_some_and(answers);
    // (Let go of at once when this one gets it: the lock file's handle closes with it)
    listening || lock_file(dir).is_some_and(|file| matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

/// Set by a copy restarting into an update for the copy it starts: that copy waits for this one to end, rather than
/// asking it to show its window and ending (2026-12-07: every update's restart said the new copy "stopped at once
/// with exit code 0", since this copy was still running when it started).
pub const REPLACES: &str = taskproxy::services::updates::REPLACES;

/// Claims the app for this copy, which replaces the copy running (`REPLACES`): it waits up to `wait` for that copy to
/// end (its port no longer taking connections, and its lock let go of), never asking it to show itself, then claims
/// it as `claim` does.
pub fn claim_replacing(dir: &Path, wait: Duration) -> Claim {
    let started = std::time::Instant::now();
    while started.elapsed() < wait && running(dir) {
        std::thread::sleep(Duration::from_millis(100));
    }
    claim(dir)
}

/// A program to open in this copy's place.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Next {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// What came of asking the copy running to give way (`replace`).
#[derive(Debug, PartialEq)]
pub enum Replaced {
    /// None runs: this copy is the one to run.
    NoneRuns,
    /// It closed, and opens `Next` itself: this one ends.
    Closed,
    /// It said it would, and is still running.
    StillRuns,
    /// It's from before copies could be asked: this one waits for it to be closed by hand.
    CantBeAsked,
}

/// Asks the copy running in `dir` to save, close, and open `next`, and waits up to `wait` for it to close.
pub fn replace(dir: &Path, next: &Next, wait: Duration) -> Replaced {
    if !running(dir) {
        return Replaced::NoneRuns;
    }
    let port = port_in(dir);
    let file = dir.join(NEXT_FILE);
    let written = serde_json::to_vec(next).is_ok_and(|text| std::fs::write(&file, text).is_ok());
    if !written || !ask(dir, RESTART) {
        let _ = std::fs::remove_file(&file);
        return Replaced::CantBeAsked;
    }
    // (By the port it had: the copy it opens has another)
    let started = std::time::Instant::now();
    while port.is_some_and(answers) {
        if started.elapsed() >= wait {
            return Replaced::StillRuns;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Replaced::Closed
}

/// Started with `--replace`: this build is opened in place of the copy running, by that copy, or by this one when none
/// runs or the one that does is too old to. Either way it's a program of its own, and this copy ends: the build opened
/// ended with the terminal the script ran in, or the one the copy before it was started from (2026-12-28).
pub fn started_to_replace(dir: &Path) -> Result<(), String> {
    let next = Next { program: std::env::current_exe().map_err(|err| err.to_string())?, args: args_without_replace(std::env::args()) };
    match replace(dir, &next, CLOSE_WAIT) {
        Replaced::NoneRuns => open(&next),
        Replaced::Closed => Ok(()),
        Replaced::StillRuns => Err(String::from("The Task Proxy running didn't close. Close it, then run this again.")),
        Replaced::CantBeAsked => {
            println!("The Task Proxy running is too old to close itself: close it within a minute, and this one opens.");
            open(&next)
        }
    }
}

/// The app's arguments (its own name aside) without `--replace`, which was for the copy that asked alone.
fn args_without_replace(args: impl Iterator<Item = String>) -> Vec<String> {
    args.skip(1).filter(|arg| arg != REPLACE).collect()
}

/// What this copy opens once it has closed.
static NEXT: Mutex<Option<Next>> = Mutex::new(None);

/// Hears from copies started later: the window is shown, or closed as its close button does, with the build asked for
/// opened after (`open_next`).
pub fn hear(listener: TcpListener, dir: Option<PathBuf>, ui: std::sync::Arc<dyn crate::ui::UiSender>) {
    use crate::ui::UiMessage;
    let shown = ui.clone();
    listen(listener, move || shown.send(UiMessage::Show), move || {
        let Some(next) = dir.as_deref().and_then(take_next) else { return false };
        if let Ok(mut kept) = NEXT.lock() {
            *kept = Some(next);
        }
        ui.send(UiMessage::CloseRequested);
        true
    });
}

/// What a copy started with `--replace` asked to be opened, taken from `dir`.
fn take_next(dir: &Path) -> Option<Next> {
    let file = dir.join(NEXT_FILE);
    let next = serde_json::from_slice(&std::fs::read(&file).ok()?).ok();
    let _ = std::fs::remove_file(&file);
    next
}

/// Opens what `hear` was asked to, as this copy ends: the last thing it does, so nothing it ends takes it along.
pub fn open_next() {
    let Some(next) = NEXT.lock().ok().and_then(|mut next| next.take()) else { return };
    if let Err(err) = open(&next) {
        eprintln!("{err}");
    }
}

/// Opens `next` as a program of its own.
fn open(next: &Next) -> Result<(), String> {
    let mut command = command_for(next, &taskproxy::os::process().host_env());
    taskproxy::os::on_its_own(&mut command);
    command.spawn().map(|_| ()).map_err(|err| format!("{} couldn't be opened: {err}", next.program.display()))
}

/// How `next` is started: with the computer's own environment, and told it replaces this copy, so it waits for its end.
/// In its own folder: this copy's may be inside an AppImage, which goes away with it.
fn command_for(next: &Next, host_env: &[(String, Option<String>)]) -> std::process::Command {
    let mut command = std::process::Command::new(&next.program);
    command.args(&next.args);
    for (name, value) in host_env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    // (Those of the script it may be started by: `script_api`)
    command.env_remove("TASKPROXY_URL").env_remove("TASKPROXY_RUN");
    command.env(REPLACES, "1");
    if let Some(folder) = next.program.parent().filter(|folder| folder.is_dir()) {
        command.current_dir(folder);
    }
    command
}

/// Calls `show` or `restart` whenever a copy started later asks, on a thread of its own. The copy is answered when
/// it's done (`restart` says whether it will be).
pub fn listen(listener: TcpListener, show: impl Fn() + Send + 'static, restart: impl Fn() -> bool + Send + 'static) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            match read_short_line(&stream).unwrap_or_default().trim() {
                SHOW => {
                    let _ = writeln!(&stream, "{SHOW}");
                    show();
                }
                RESTART if restart() => {
                    let _ = writeln!(&stream, "{RESTART}");
                }
                _ => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// Whatever connects to the port can't make this copy keep a line without end.
    #[test]
    fn a_line_on_the_port_is_read_only_so_far() {
        let endless = std::io::repeat(b'x').take(1 << 20);
        assert_eq!(read_short_line(endless).unwrap().len() as u64, MOST_LINE);
        assert_eq!(read_short_line(&b"show\nmore"[..]).unwrap(), "show\n");
    }

    #[test]
    fn a_second_copy_asks_the_first_to_show_its_window_and_ends() {
        let dir = tempfile::tempdir().unwrap();
        let Claim::First { listener: Some(listener), lock: Some(_lock) } = claim(dir.path()) else {
            panic!("the first copy runs")
        };
        let (shown, heard) = mpsc::channel();
        listen(listener, move || shown.send(()).unwrap(), || false);
        assert!(matches!(claim(dir.path()), Claim::Other));
        heard.recv().unwrap();
    }

    /// Two copies started at once: the second, finding no port written yet, ran too (and the two saved over each
    /// other's data). The lock the first holds keeps it from running.
    #[test]
    fn a_copy_started_before_the_first_wrote_its_port_still_doesnt_run() {
        let dir = tempfile::tempdir().unwrap();
        let first = claim(dir.path());
        assert!(matches!(first, Claim::First { lock: Some(_), .. }), "the first copy runs, holding the lock");
        // (As before the first has written its port)
        std::fs::remove_file(dir.path().join(FILE)).unwrap();
        assert!(matches!(claim(dir.path()), Claim::Other), "the second doesn't");
        // Once the first ends, the next runs
        drop(first);
        assert!(matches!(claim(dir.path()), Claim::First { lock: Some(_), .. }));
    }

    /// A copy started by an update's restart waits for the copy it replaces to end, never asking it to show itself,
    /// then runs: before, it asked, ended at once, and the update said the restart failed.
    #[test]
    fn a_copy_replacing_the_running_one_waits_for_it_to_end_then_runs() {
        let dir = tempfile::tempdir().unwrap();
        let Claim::First { listener: Some(old), lock: Some(old_lock) } = claim(dir.path()) else {
            panic!("the first copy runs")
        };
        // The old copy hears what it's asked, until it ends
        old.set_nonblocking(true).unwrap();
        let (asked, heard) = mpsc::channel::<String>();
        let ended = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let running = std::thread::spawn({
            let ended = ended.clone();
            move || {
                while !ended.load(std::sync::atomic::Ordering::Relaxed) {
                    if let Ok((stream, _)) = old.accept() {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                        let _ = asked.send(read_short_line(&stream).unwrap_or_default());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                drop(old_lock);
            }
        });
        let (claimed, new) = mpsc::channel();
        let path = dir.path().to_path_buf();
        std::thread::spawn(move || claimed.send(claim_replacing(&path, Duration::from_secs(60))).unwrap());
        // It's waiting while the old copy runs: it has checked the old copy is there at least once
        heard.recv_timeout(Duration::from_secs(60)).unwrap();
        assert!(new.try_recv().is_err(), "it waits for the old copy");
        ended.store(true, std::sync::atomic::Ordering::Relaxed);
        running.join().unwrap();
        assert!(matches!(new.recv_timeout(Duration::from_secs(60)).unwrap(), Claim::First { listener: Some(_), lock: Some(_) }), "then it runs");
        assert!(heard.try_iter().all(|line| line.trim() != SHOW), "the old copy was never asked to show itself");
    }

    /// A new build started with `--replace` has the copy running open it and close (2026-12-28: the running copy had to
    /// be closed by hand before the new one started, or the new one only showed the old one's window). What it opens
    /// comes from the data folder alone, never the port.
    #[test]
    fn a_new_build_replaces_the_copy_running() {
        let dir = tempfile::tempdir().unwrap();
        let next = Next { program: PathBuf::from("/build/taskproxy-native"), args: vec![String::from("--backend"), String::from("winit")] };
        let wait = Duration::from_secs(60);
        assert_eq!(replace(dir.path(), &next, wait), Replaced::NoneRuns);
        assert!(!dir.path().join(NEXT_FILE).exists());

        // The copy running: it stops taking connections once asked, as its process ending does
        let old = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        std::fs::write(dir.path().join(FILE), old.local_addr().unwrap().port().to_string()).unwrap();
        let path = dir.path().to_path_buf();
        let running = std::thread::spawn(move || {
            for stream in old.incoming().flatten() {
                if read_short_line(&stream).unwrap_or_default().trim() == RESTART {
                    let taken = take_next(&path);
                    let _ = writeln!(&stream, "{RESTART}");
                    return taken;
                }
            }
            None
        });
        assert_eq!(replace(dir.path(), &next, wait), Replaced::Closed);
        assert_eq!(running.join().unwrap(), Some(next.clone()));
        assert!(!dir.path().join(NEXT_FILE).exists(), "asked for once");

        // Asked, one that never closes is said to still run
        let Claim::First { listener: Some(listener), lock: Some(_lock) } = claim(dir.path()) else { panic!("this one runs") };
        let (said, heard) = mpsc::channel();
        struct Said(Mutex<mpsc::Sender<crate::ui::UiMessage>>);
        impl crate::ui::UiSender for Said {
            fn send(&self, message: crate::ui::UiMessage) {
                self.0.lock().unwrap().send(message).unwrap();
            }
        }
        hear(listener, Some(dir.path().to_path_buf()), std::sync::Arc::new(Said(Mutex::new(said))));
        assert!(!ask(dir.path(), RESTART), "with nothing to open in the data folder, it stays");
        assert_eq!(replace(dir.path(), &next, Duration::ZERO), Replaced::StillRuns);
        assert_eq!(heard.recv().unwrap(), crate::ui::UiMessage::CloseRequested, "closed as its close button does");
        assert!(heard.try_recv().is_err(), "asked to close once");
        assert_eq!(NEXT.lock().unwrap().take(), Some(next));
    }

    /// A copy from before it could be asked is left to be closed by hand.
    #[test]
    fn a_copy_that_cant_be_asked_is_said_to_be() {
        let dir = tempfile::tempdir().unwrap();
        let Claim::First { listener: Some(listener), lock: Some(_lock) } = claim(dir.path()) else { panic!("the first runs") };
        listen(listener, || {}, || false);
        let next = Next { program: PathBuf::from("/build/new"), args: Vec::new() };
        assert_eq!(replace(dir.path(), &next, Duration::ZERO), Replaced::CantBeAsked);
        assert!(!dir.path().join(NEXT_FILE).exists());
    }

    /// The build opened waits for this copy to end, and isn't started to replace it again.
    #[test]
    fn the_build_opened_is_told_it_replaces_this_copy() {
        let args = args_without_replace(["app", "--replace", "--backend", "gtk"].into_iter().map(String::from));
        assert_eq!(args, ["--backend", "gtk"]);
        let command = command_for(&Next { program: PathBuf::from("/build/new"), args }, &[(String::from("APPDIR"), None)]);
        let env: Vec<_> = command.get_envs().map(|(name, value)| (name.to_str().unwrap(), value.and_then(|v| v.to_str()))).collect();
        assert_eq!(env, [("APPDIR", None), (REPLACES, Some("1")), ("TASKPROXY_RUN", None), ("TASKPROXY_URL", None)]);
        assert_eq!(command.get_args().collect::<Vec<_>>(), ["--backend", "gtk"]);
    }

    #[test]
    fn a_copy_that_ended_without_cleaning_up_doesnt_stop_the_next() {
        let dir = tempfile::tempdir().unwrap();
        // A port nothing listens on any more, and a lock file nobody holds, as after a crash.
        let port = TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        std::fs::write(dir.path().join(FILE), port.to_string()).unwrap();
        std::fs::write(dir.path().join(LOCK), "").unwrap();
        assert!(matches!(claim(dir.path()), Claim::First { .. }));
        // Something else on the port, that doesn't answer as the app does, isn't a copy of it.
        let dir = tempfile::tempdir().unwrap();
        let other = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        std::fs::write(
            dir.path().join(FILE),
            other.local_addr().unwrap().port().to_string(),
        )
        .unwrap();
        std::thread::spawn(move || {
            for stream in other.incoming().flatten() {
                drop(stream);
            }
        });
        assert!(matches!(claim(dir.path()), Claim::First { .. }));
    }
}
