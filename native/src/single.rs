//! One copy of the native app at a time: two would save over each other's data. The first copy holds a lock on
//! `native-instance.lock` in the app's data folder for as long as it runs, and listens on a local port it writes to
//! `native-instance`; a copy started after it asks it to show its window, and ends.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

const FILE: &str = "native-instance";
/// Locked by the copy running, until it ends (the system lets go of it then, however it ended).
const LOCK: &str = "native-instance.lock";
const SHOW: &str = "show";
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

/// Asks the copy listening on the port written in `dir` to show its window: whether one answered.
fn ask_to_show(dir: &Path) -> bool {
    let Ok(port) = std::fs::read_to_string(dir.join(FILE)) else { return false };
    let Ok(port) = port.trim().parse::<u16>() else { return false };
    let Ok(mut stream) = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(1)) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    // Only a copy of this app answers what it was asked; anything else on the port isn't one.
    writeln!(stream, "{SHOW}").is_ok() && read_short_line(stream).is_ok_and(|answer| answer.trim() == SHOW)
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

/// Whether a copy runs in `dir`: one answers on its port, or holds the lock.
fn running(dir: &Path) -> bool {
    let listening = std::fs::read_to_string(dir.join(FILE))
        .ok()
        .and_then(|port| port.trim().parse::<u16>().ok())
        .is_some_and(|port| TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(500)).is_ok());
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

/// Calls `show` whenever a copy started later asks, on a thread of its own.
pub fn listen(listener: TcpListener, show: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            if read_short_line(&stream).is_ok_and(|line| line.trim() == SHOW) {
                let _ = writeln!(&stream, "{SHOW}");
                show();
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
        listen(listener, move || shown.send(()).unwrap());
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
