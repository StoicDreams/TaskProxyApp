//! Proxy Terminal run inside Task Proxy, with this computer's own programs (`os::proxy`).

use std::io::{Read, Write};
use std::time::Duration;
use taskproxy::os::{Spec, TerminalSize};
use taskproxy_e2e::{Os, this_computer};

fn spec(script: &str) -> Spec {
    let own = this_computer().own_program().unwrap();
    Spec::new(own).args(["--proxy-terminal", "-NoProfile", "-Command", script]).cwd(std::env::temp_dir())
}

/// What `script` shows in a terminal, with `typed` typed as it starts, and its exit code.
fn shown(script: &str, typed: &str) -> (String, Option<i32>) {
    let mut started = this_computer().start_pty(&spec(script), TerminalSize { cols: 80, rows: 24 }).unwrap();
    assert!(started.id.is_none(), "it runs here, not as a program");
    let reading = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = started.reader.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    started.writer.write_all(typed.as_bytes()).unwrap();
    let code = started.process.wait().and_then(|exit| exit.code);
    (reading.join().unwrap(), code)
}

/// A program has a terminal whether all, some or none of its output is the screen's, as in a terminal window: `sudo`
/// asks for a password on it.
#[cfg(unix)]
#[test]
fn programs_have_a_terminal_on_the_scripts_screen() {
    let (text, code) = shown("sh -c 'test -t 0 && test -t 1 && echo all $(stty size)'; $kept = sh -c 'test -t 0 && echo asked > /dev/tty; echo kept'; Write-Host \"<$kept>\"; sh -c 'echo piped' | sh -c 'cat; test -t 1 && echo last'; exit 4", "");
    assert_eq!((text.as_str(), code), ("all 24 80\r\nasked\r\n<kept>\r\npiped\r\nlast\r\n", Some(4)));
}

#[cfg(unix)]
#[test]
fn a_program_reads_what_is_typed() {
    let mut started = this_computer().start_pty(&spec("sh -c 'echo ready; read a; echo got-$a'; $b = sh -c 'echo again > /dev/tty; read b < /dev/tty; echo $b'; Write-Host \"[$b]\""), TerminalSize { cols: 80, rows: 24 }).unwrap();
    let chunks = taskproxy_e2e::read_on_a_thread(started.reader);
    taskproxy_e2e::text_until(&chunks, |text| text.contains("ready"));
    started.writer.write_all(b"one\r").unwrap();
    let text = taskproxy_e2e::text_until(&chunks, |text| text.contains("again"));
    assert!(text.contains("got-one"), "{text:?}");
    started.writer.write_all(b"two\r").unwrap();
    taskproxy_e2e::text_until(&chunks, |text| text.contains("[two]"));
}

/// A piped run's output and input reach its program as they are, and it's ended with the run.
#[tokio::test]
async fn a_piped_command_streams_to_its_program() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let command = if cfg!(windows) { "findstr x" } else { "sh -c cat" };
    let mut started = this_computer().start(&spec(command).piped_in().piped_out().piped_err().tree()).unwrap();
    let mut stdin = started.stdin.take().unwrap();
    let mut lines = tokio::io::BufReader::new(started.stdout.take().unwrap()).lines();
    for line in ["x one", "x two"] {
        stdin.write_all(format!("{line}\n").as_bytes()).await.unwrap();
        stdin.flush().await.unwrap();
        if cfg!(unix) {
            let said = tokio::time::timeout(Duration::from_secs(30), lines.next_line()).await.unwrap().unwrap();
            assert_eq!(said.as_deref(), Some(line));
        }
    }
    started.process.end_tree();
    let exit = tokio::time::timeout(Duration::from_secs(30), started.process.wait()).await.unwrap().unwrap();
    assert_eq!(exit.code, None);
}
