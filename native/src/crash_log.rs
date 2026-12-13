//! What the app writes when it crashes, to `crash.log` in its data folder: a panic's message, place and backtrace, and
//! on Windows a fault the system ends the app for (its exception code and address). A window app has no console, so
//! without it a crash leaves nothing to say why. The newest entries are kept, at most `KEPT` bytes.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The log's file name in the data folder.
pub const FILE: &str = "crash.log";
/// How much of the log is kept: older entries are dropped first.
const KEPT: usize = 256 * 1024;

static LOG: OnceLock<PathBuf> = OnceLock::new();

/// Writes crashes to `crash.log` in `dir` from now on, then does what the app did before with a panic.
pub fn install(dir: &Path) {
    if LOG.set(dir.join(FILE)).is_err() {
        return;
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|text| text.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| String::from("(no message)"));
        let place = info.location().map(|at| at.to_string()).unwrap_or_default();
        let trace = std::backtrace::Backtrace::force_capture().to_string();
        write(&entry(thread.name().unwrap_or("unnamed"), &format!("panicked at {place}: {message}"), &trace));
        before(info);
    }));
    #[cfg(windows)]
    windows::install();
}

/// One entry: when, on which thread, what happened, and the backtrace.
pub fn entry(thread: &str, what: &str, trace: &str) -> String {
    format!(
        "== {} Task Proxy {} on thread '{}'\n{}\n{}\n",
        crate::clock::now().format("%Y-%m-%d %H:%M:%S"),
        crate::VERSION,
        thread,
        what,
        trace.trim_end()
    )
}

/// Held while the log is read and written again, so threads crashing at once each add their entry: one panic often
/// brings others (a lock it held, poisoned), and each read the log, added its own and wrote it whole, so the last
/// written dropped the others' entries, the first panic's (the cause) among them.
static WRITING: Mutex<()> = Mutex::new(());

/// Adds `entry` to the log at `path`, keeping its newest `kept` bytes, from an entry's start.
pub fn append(path: &Path, entry: &str, kept: usize) -> std::io::Result<()> {
    // (A thread that panicked holding it held it only to write: what it guards is the file, not data left half-made)
    let _writing = WRITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut text = std::fs::read_to_string(path).unwrap_or_default();
    text.push_str(entry);
    if text.len() > kept {
        // (From the first whole character, so a message in any language can't make the slice panic)
        let from = (text.len() - kept..text.len()).find(|&at| text.is_char_boundary(at)).unwrap_or(text.len());
        let start = text[from..].find("\n== ").map(|at| from + at + 1).unwrap_or(from);
        text = text[start..].to_string();
    }
    let mut file = std::fs::File::create(path)?;
    file.write_all(text.as_bytes())
}

fn write(entry: &str) {
    if let Some(path) = LOG.get() {
        let _ = append(path, entry, KEPT);
    }
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};

    /// Writes a fault the app is about to end for, then lets Windows end it as it would have.
    unsafe extern "system" fn on_fault(pointers: *const EXCEPTION_POINTERS) -> i32 {
        // SAFETY: Windows passes the fault's records, valid for this call.
        let (code, address) = unsafe {
            match pointers.as_ref().and_then(|p| p.ExceptionRecord.as_ref()) {
                Some(record) => (record.ExceptionCode as u32, record.ExceptionAddress as usize),
                None => (0, 0),
            }
        };
        let trace = std::backtrace::Backtrace::force_capture().to_string();
        super::write(&super::entry(
            std::thread::current().name().unwrap_or("unnamed"),
            &format!("Windows ended it for exception {code:#010x} at {address:#x}"),
            &trace,
        ));
        0 // EXCEPTION_CONTINUE_SEARCH
    }

    pub fn install() {
        // SAFETY: the filter is a plain function that lives as long as the process.
        unsafe {
            SetUnhandledExceptionFilter(Some(on_fault));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An entry says when, which version, which thread and what happened, with its backtrace.
    #[test]
    fn an_entry_says_what_crashed_and_where() {
        let text = entry("main", "panicked at src/local_models.rs:12:5: oops", "   0: frame\n");
        assert!(text.starts_with("== "), "{text}");
        for expected in [crate::VERSION, "thread 'main'", "panicked at src/local_models.rs:12:5: oops", "0: frame"] {
            assert!(text.contains(expected), "{expected} in {text}");
        }
    }

    /// Entries are added after the ones before, and only the newest are kept, whole.
    #[test]
    fn the_log_keeps_the_newest_whole_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        append(&path, "== one\nfirst\n", 1000).unwrap();
        append(&path, "== two\nsecond\n", 1000).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "== one\nfirst\n== two\nsecond\n");
        append(&path, "== three\nthird\n", 30).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "== two\nsecond\n== three\nthird\n");
    }

    /// Threads crashing at once each add their entry: each read the log and wrote it whole with its own added, so the
    /// last one written dropped the others'.
    #[test]
    fn threads_crashing_at_once_each_keep_their_entry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        const THREADS: usize = 16;
        for round in 0..20 {
            std::fs::write(&path, "").unwrap();
            let start = std::sync::Arc::new(std::sync::Barrier::new(THREADS));
            let threads: Vec<_> = (0..THREADS)
                .map(|n| {
                    let (path, start) = (path.clone(), start.clone());
                    std::thread::spawn(move || {
                        start.wait();
                        append(&path, &format!("== thread {n}\n"), 1 << 20).unwrap();
                    })
                })
                .collect();
            for thread in threads {
                thread.join().unwrap();
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for n in 0..THREADS {
                assert!(text.contains(&format!("== thread {n}\n")), "round {round}: thread {n}'s entry in {text:?}");
            }
        }
    }

    /// Keeping the newest bytes never cuts a character in two, wherever the cut falls.
    #[test]
    fn the_log_is_cut_between_characters() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        for kept in 1..12 {
            std::fs::write(&path, "").unwrap();
            append(&path, "== één\nüber ✓\n", kept).unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.len() <= kept, "{kept}: {text:?}");
            assert!("== één\nüber ✓\n".ends_with(&text), "{kept}: {text:?}");
        }
    }
}
