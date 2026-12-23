//! Task Proxy's end-to-end tests (`tests/`): what its services do on the real computer, which the services' own tests
//! only play. Run on a developer's computer by `PowerShell/Publish.ps1`, never by CI. A test fails, never skips, when
//! what it needs (sh, pwsh, systemd, a network) isn't there.

use std::sync::mpsc;
use std::time::{Duration, Instant};
pub use taskproxy::os::{Os, Spec, StartEnv, TerminalSize, ThisComputer};

/// This computer, checked to be the real one: with `test-support` on (another crate's tests built in the same cargo
/// run) the services play the computer, and these tests would check nothing.
pub fn this_computer() -> ThisComputer {
    assert!(
        !taskproxy::os::played_by_default(),
        "Run the end-to-end tests on their own (cargo test -p taskproxy-e2e): built with another crate's tests, the \
         services play the computer."
    );
    ThisComputer::default()
}

/// How long a test waits for something that should happen at once before it fails rather than hanging.
pub const GUARD: Duration = Duration::from_secs(30);

/// Reads `reader` on a thread of its own, sending what it reads.
pub fn read_on_a_thread(mut reader: Box<dyn std::io::Read + Send>) -> mpsc::Receiver<Vec<u8>> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = vec![0u8; 16 * 1024];
        // Linux reports an error rather than the end once a terminal's programs have all exited.
        while let Ok(count) = reader.read(&mut buffer) {
            if count == 0 || send.send(buffer[..count].to_vec()).is_err() {
                break;
            }
        }
    });
    receive
}

/// What `chunks` give until `done` says it has what it needs, or they end. Fails once `GUARD` has passed.
pub fn text_until(chunks: &mpsc::Receiver<Vec<u8>>, done: impl Fn(&str) -> bool) -> String {
    let start = Instant::now();
    let mut text = String::new();
    while !done(&text) {
        let left = GUARD.checked_sub(start.elapsed()).unwrap_or_else(|| panic!("Waited too long; got {text:?}"));
        match chunks.recv_timeout(left) {
            Ok(chunk) => text.push_str(&String::from_utf8_lossy(&chunk)),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("Waited too long; got {text:?}"),
        }
    }
    text
}

/// The pid printed after `label=` in `text`.
pub fn pid_after(text: &str, label: &str) -> Option<i32> {
    let rest = text.split(&format!("{label}=")).nth(1)?;
    let pid = rest.split_whitespace().next()?;
    rest.contains('\n').then(|| pid.parse().ok()).flatten()
}

/// Whether process `pid` is running.
#[cfg(unix)]
pub fn is_alive(pid: i32) -> bool {
    // SAFETY: kill with signal 0 only checks the process is there.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Waits for process `pid` to end, failing once `GUARD` has passed.
#[cfg(unix)]
pub fn wait_for_end(pid: i32) {
    let start = Instant::now();
    while is_alive(pid) {
        assert!(start.elapsed() < GUARD, "process {pid} is still running");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Ends process `pid`, which a test left running.
#[cfg(unix)]
pub fn end(pid: i32) {
    // SAFETY: kill only sends a signal to the process the test started.
    unsafe {
        libc::kill(pid, libc::SIGKILL);
    }
}

/// A headless display for this process alone, ended once it is.
#[cfg(target_os = "linux")]
pub fn private_display() {
    use std::os::unix::process::CommandExt;
    let name = format!("taskproxy-e2e-{}", std::process::id());
    let runtime = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR, where a display's socket goes"));
    let watched = format!("dbus-run-session -- kwin_wayland --virtual --socket {name} --width 1280 --height 800 --no-lockscreen --no-global-shortcuts & while kill -0 {} 2>/dev/null; do sleep 1; done; kill 0", std::process::id());
    let null = std::process::Stdio::null;
    // (Never waited for: it outlives this process to end the display after it)
    #[allow(clippy::zombie_processes)]
    std::process::Command::new("sh").args(["-c", &watched]).process_group(0).env_remove("WAYLAND_DISPLAY").env_remove("DISPLAY").stdin(null()).stdout(null()).stderr(null()).spawn().expect("sh");
    let start = Instant::now();
    while !runtime.join(&name).exists() {
        assert!(start.elapsed() < GUARD, "No headless display: these tests need KWin (kwin_wayland), so nothing shows on the desktop.");
        std::thread::sleep(Duration::from_millis(50));
    }
    // SAFETY: the process's one test, before anything that reads the environment on another thread
    unsafe {
        std::env::set_var("WAYLAND_DISPLAY", name);
        std::env::set_var("GDK_BACKEND", "wayland");
        std::env::remove_var("DISPLAY");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pid_is_read_only_once_its_line_has_ended() {
        assert_eq!(pid_after("x child=123\nmore", "child"), Some(123));
        assert_eq!(pid_after("child=12", "child"), None);
        assert_eq!(pid_after("nothing", "child"), None);
    }
}
