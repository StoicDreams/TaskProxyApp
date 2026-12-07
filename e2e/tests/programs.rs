//! Programs started on the real computer: in a pseudo-terminal, piped, as one tree, and run for their output.
#![cfg(unix)]

use taskproxy::os::Exit;
use taskproxy_e2e::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt};

fn shell(command: &str) -> Spec {
    Spec::new("sh")
        .args(["-c", command])
        .start_env(StartEnv::Own)
        .env("TERM", "xterm-256color")
}

/// Runs a shell command in a pseudo-terminal, typing `input`, and collects what it writes and how it ended.
fn run_in_pty(command: &str, input: Option<&str>) -> (String, Option<Exit>) {
    let os = this_computer();
    let dir = tempfile::tempdir().unwrap();
    let started = os
        .start_pty(&shell(command).cwd(dir.path()), TerminalSize { cols: 100, rows: 20 })
        .unwrap();
    let chunks = read_on_a_thread(started.reader);
    let mut writer = started.writer;
    if let Some(input) = input {
        writer.write_all(input.as_bytes()).unwrap();
    }
    let exit = started.process.wait();
    // Closing the terminal ends what's left of its output
    drop(started.terminal);
    drop(writer);
    // (Read to its end)
    let text = text_until(&chunks, |_| false);
    (text, exit)
}

use std::io::Write;

/// Whether process `pid` ignores SIGHUP, from the signals Linux says it ignores; elsewhere, that it's still running.
fn ignores_hangup(pid: i32) -> bool {
    if !cfg!(target_os = "linux") {
        return is_alive(pid);
    }
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .is_some_and(|mask| mask & (1 << (libc::SIGHUP - 1)) != 0)
}

#[test]
fn a_pty_program_sees_a_terminal_and_its_colors_arrive_unchanged() {
    let (output, exit) = run_in_pty(
        "if [ -t 1 ]; then echo tty; fi; echo \"$TERM\"; printf '\\033[32mgreen\\033[0m\\r\\033[1A'",
        None,
    );
    assert!(output.contains("tty"), "{output:?}");
    assert!(output.contains("xterm-256color"), "{output:?}");
    assert!(output.contains("\x1b[32mgreen\x1b[0m\r\x1b[1A"), "{output:?}");
    assert_eq!(exit, Some(Exit { code: Some(0) }));
}

#[test]
fn a_pty_program_reads_typed_input_and_reports_its_exit_code() {
    let (output, exit) = run_in_pty("read answer; echo \"got $answer\"; exit 3", Some("yes\r"));
    assert!(output.contains("got yes"), "{output:?}");
    assert_eq!(exit, Some(Exit { code: Some(3) }));
}

#[test]
fn a_pty_program_is_told_its_size_and_when_it_changes() {
    let os = this_computer();
    let started = os
        .start_pty(&shell("stty size; read _; stty size"), TerminalSize { cols: 90, rows: 25 })
        .unwrap();
    let chunks = read_on_a_thread(started.reader);
    let first = text_until(&chunks, |text| text.contains("25 90"));
    started.terminal.resize(TerminalSize { cols: 150, rows: 40 }).unwrap();
    let mut writer = started.writer;
    writer.write_all(b"\r").unwrap();
    let rest = text_until(&chunks, |text| text.contains("40 150"));
    assert!(first.contains("25 90") && rest.contains("40 150"), "{first:?} {rest:?}");
    started.process.wait();
}

#[test]
fn programs_a_pty_program_starts_keep_running_after_it_finishes() {
    let os = this_computer();
    let started = os
        .start_pty(&shell("sleep 60 & echo \"child=$!\""), TerminalSize { cols: 100, rows: 20 })
        .unwrap();
    let chunks = read_on_a_thread(started.reader);
    let text = text_until(&chunks, |text| pid_after(text, "child").is_some());
    let child = pid_after(&text, "child").unwrap();
    assert_eq!(started.process.wait(), Some(Exit { code: Some(0) }));
    // As a terminal window the script opened would, the child outlives the script: it ignores the hangup the
    // terminal's end sends.
    drop(started.terminal);
    let alive = is_alive(child);
    let ignores_hangup = ignores_hangup(child);
    end(child);
    assert!(alive, "The script's child process was stopped when the script finished");
    assert!(ignores_hangup, "The script's child process would end with its terminal");
}

#[test]
fn stopping_a_pty_program_also_stops_its_children() {
    let os = this_computer();
    let started = os
        .start_pty(&shell("sleep 60 & echo \"child=$!\"; wait"), TerminalSize { cols: 100, rows: 20 })
        .unwrap();
    let chunks = read_on_a_thread(started.reader);
    let text = text_until(&chunks, |text| pid_after(text, "child").is_some());
    let child = pid_after(&text, "child").unwrap();
    assert!(is_alive(child));
    let mut killer = started.process.killer();
    killer();
    started.process.wait();
    wait_for_end(child);
}

#[tokio::test]
async fn ending_a_piped_program_in_its_own_group_ends_its_children() {
    let os = this_computer();
    let mut started = os
        .start(&shell("sleep 60 & echo $!; wait").piped_out().own_group().end_on_drop())
        .unwrap();
    let mut stdout = tokio::io::BufReader::new(started.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).await.unwrap();
    let child: i32 = line.trim().parse().unwrap();
    assert!(is_alive(child));
    started.process.end_tree();
    started.process.wait().await.unwrap();
    wait_for_end(child);
}

#[tokio::test]
async fn ending_a_tree_early_ends_every_process_it_started() {
    let os = this_computer();
    let mut started = os.start(&shell("sleep 60 & echo $!; wait").piped_out().tree()).unwrap();
    let mut stdout = tokio::io::BufReader::new(started.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).await.unwrap();
    assert!(line.trim().parse::<u32>().is_ok());
    drop(started.process);
    // The sleep holds the output open while it runs, so the output ends only once both processes have.
    let mut rest = String::new();
    tokio::time::timeout(GUARD, stdout.read_to_string(&mut rest))
        .await
        .expect("A process the command started is still running")
        .unwrap();
}

#[tokio::test]
async fn a_tree_that_ended_well_still_ends_what_it_left_running() {
    let os = this_computer();
    // The sleep keeps the error output open, and its own output goes nowhere, so the command itself ends.
    let mut started = os
        .start(&shell("sleep 60 >/dev/null & echo $!").piped_out().piped_err().tree())
        .unwrap();
    let mut stdout = tokio::io::BufReader::new(started.stdout.take().unwrap());
    let mut stderr = started.stderr.take().unwrap();
    let mut line = String::new();
    stdout.read_line(&mut line).await.unwrap();
    assert!(line.trim().parse::<u32>().is_ok());
    assert!(started.process.wait().await.unwrap().success());
    let mut rest = Vec::new();
    tokio::time::timeout(GUARD, stderr.read_to_end(&mut rest))
        .await
        .expect("A process the command left running is still running")
        .unwrap();
}

#[test]
fn a_program_run_for_its_output_is_ended_when_it_takes_too_long() {
    let os = this_computer();
    let slow = os
        .run(&shell("sleep 5; echo late"), Some(std::time::Duration::from_millis(200)))
        .unwrap();
    assert_eq!(slow.exit, None);
    let quick = os.run(&shell("echo done; echo oops >&2; exit 4"), None).unwrap();
    assert_eq!(
        (quick.exit, quick.stdout.as_slice(), quick.stderr.as_slice()),
        (Some(Exit { code: Some(4) }), &b"done\n"[..], &b"oops\n"[..])
    );
    assert!(os.run(&Spec::new("/nonexistent/taskproxy"), None).is_err());
}

#[test]
fn powershell_is_found() {
    assert!(this_computer().find_pwsh().is_some(), "pwsh isn't installed");
}
