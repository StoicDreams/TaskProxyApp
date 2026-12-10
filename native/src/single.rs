//! One copy of the native app at a time: two would save over each other's data. The first copy listens on a local
//! port it writes to `native-instance` in the app's data folder; a copy started after it asks it to show its window,
//! and ends.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

const FILE: &str = "native-instance";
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
    /// This is the only copy: `listener` hears from copies started later, when a port could be had.
    First(Option<TcpListener>),
    /// Another copy runs, and was asked to show its window.
    Other,
}

/// Claims the app for this copy, or asks the copy running to show itself.
pub fn claim(dir: &Path) -> Claim {
    if let Ok(port) = std::fs::read_to_string(dir.join(FILE))
        && let Ok(port) = port.trim().parse::<u16>()
        && let Ok(mut stream) =
            TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(1))
    {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        // Only a copy of this app answers what it was asked; anything else on the port isn't one.
        if writeln!(stream, "{SHOW}").is_ok() && read_short_line(stream).is_ok_and(|answer| answer.trim() == SHOW) {
            return Claim::Other;
        }
    }
    match TcpListener::bind(("127.0.0.1", 0)) {
        Ok(listener) => {
            if let Ok(address) = listener.local_addr() {
                let _ = std::fs::create_dir_all(dir);
                let _ = std::fs::write(dir.join(FILE), address.port().to_string());
            }
            Claim::First(Some(listener))
        }
        // With no port to listen on, the app still runs, without keeping to one copy.
        Err(err) => {
            eprintln!("Task Proxy can't make sure it runs once: {err}");
            Claim::First(None)
        }
    }
}

/// Set by a copy restarting into an update for the copy it starts: that copy waits for this one to end, rather than
/// asking it to show its window and ending (2026-12-07: every update's restart said the new copy "stopped at once
/// with exit code 0", since this copy was still running when it started).
pub const REPLACES: &str = taskproxy::services::updates::REPLACES;

/// Claims the app for this copy, which replaces the copy running (`REPLACES`): it waits up to `wait` for that copy to
/// end (its port no longer taking connections), never asking it to show itself, then claims it as `claim` does.
pub fn claim_replacing(dir: &Path, wait: Duration) -> Claim {
    let started = std::time::Instant::now();
    while started.elapsed() < wait {
        let alive = std::fs::read_to_string(dir.join(FILE))
            .ok()
            .and_then(|port| port.trim().parse::<u16>().ok())
            .is_some_and(|port| TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(500)).is_ok());
        if !alive {
            break;
        }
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
        let Claim::First(Some(listener)) = claim(dir.path()) else {
            panic!("the first copy runs")
        };
        let (shown, heard) = mpsc::channel();
        listen(listener, move || shown.send(()).unwrap());
        assert!(matches!(claim(dir.path()), Claim::Other));
        heard.recv().unwrap();
    }

    /// A copy started by an update's restart waits for the copy it replaces to end, never asking it to show itself,
    /// then runs: before, it asked, ended at once, and the update said the restart failed.
    #[test]
    fn a_copy_replacing_the_running_one_waits_for_it_to_end_then_runs() {
        let dir = tempfile::tempdir().unwrap();
        let Claim::First(Some(old)) = claim(dir.path()) else {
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
        assert!(matches!(new.recv_timeout(Duration::from_secs(60)).unwrap(), Claim::First(Some(_))), "then it runs");
        assert!(heard.try_iter().all(|line| line.trim() != SHOW), "the old copy was never asked to show itself");
    }

    #[test]
    fn a_copy_that_ended_without_cleaning_up_doesnt_stop_the_next() {
        let dir = tempfile::tempdir().unwrap();
        // A port nothing listens on any more, as after a crash.
        let port = TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        std::fs::write(dir.path().join(FILE), port.to_string()).unwrap();
        assert!(matches!(claim(dir.path()), Claim::First(_)));
        // Something else on the port, that doesn't answer as the app does, isn't a copy of it.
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
        assert!(matches!(claim(dir.path()), Claim::First(_)));
    }
}
