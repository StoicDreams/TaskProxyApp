//! One copy of the native app at a time: two would save over each other's data. The first copy listens on a local
//! port it writes to `native-instance` in the app's data folder; a copy started after it asks it to show its window,
//! and ends.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

const FILE: &str = "native-instance";
const SHOW: &str = "show";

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
        if writeln!(stream, "{SHOW}").is_ok() {
            let mut answer = String::new();
            if BufReader::new(stream).read_line(&mut answer).is_ok() && answer.trim() == SHOW {
                return Claim::Other;
            }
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

/// Calls `show` whenever a copy started later asks, on a thread of its own.
pub fn listen(listener: TcpListener, show: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            let mut reader = BufReader::new(&stream);
            if reader.read_line(&mut line).is_ok() && line.trim() == SHOW {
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
