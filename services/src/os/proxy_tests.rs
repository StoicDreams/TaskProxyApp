//! Scripts run by Proxy Terminal inside Task Proxy, on a played computer.

use super::*;
use crate::os::Played;
use crate::services::script_shell::PROXY_TERMINAL_ARG;

/// A computer whose programs are only those named, found by name. One run with its output captured says `captured`.
struct Computer(Vec<&'static str>);

impl System for Computer {
    fn find(&self, name: &str, _: &str, _: &Path) -> Option<String> {
        self.0.contains(&name).then(|| name.to_string())
    }
    fn run(&self, spawn: &Spawn, _: Input, stdout: Output, _: Output) -> io::Result<i32> {
        if let Output::Pipe(mut pipe) = stdout {
            writeln!(pipe, "captured {}", spawn.args.join(" "))?;
        }
        Ok(0)
    }
    fn start(&self, _: &Spawn, _: bool, _: proxsh::system::StartIo) -> io::Result<Box<dyn proxsh::system::Running>> {
        Err(io::Error::other("no programs"))
    }
    fn affinity(&self, _: u32) -> io::Result<u64> {
        Ok(1)
    }
    fn set_affinity(&self, pid: u32, _: u64) -> io::Result<()> {
        panic!("{pid} limited")
    }
    fn now_ms(&self) -> i64 {
        RealSystem.now_ms()
    }
    fn local_offset(&self, _: i64) -> i32 {
        0
    }
    fn pid(&self) -> u32 {
        77
    }
    fn processes(&self) -> io::Result<Vec<proxsh::system::ProcessInfo>> {
        Ok(vec![proxsh::system::ProcessInfo { id: 77, name: "taskproxy".into(), ..Default::default() }])
    }
    fn stop(&self, pid: u32) -> io::Result<()> {
        panic!("{pid} stopped")
    }
    fn listeners(&self) -> io::Result<Vec<proxsh::system::Listener>> {
        Ok(Vec::new())
    }
    fn addresses(&self) -> io::Result<Vec<proxsh::system::NetAddress>> {
        Ok(Vec::new())
    }
    fn os(&self) -> &'static str {
        "linux"
    }
}

fn spec(script: &str) -> Spec {
    Spec::new(crate::os::played::OWN_PROGRAM).args([PROXY_TERMINAL_ARG, "-NoProfile", "-Command", script]).cwd(std::env::temp_dir())
}

/// A script on a screen, its output read as it comes.
struct OnScreen {
    keys: Box<dyn Write + Send>,
    terminal: Box<dyn Terminal>,
    process: Option<Box<dyn PtyProcess>>,
    shown: Arc<Mutex<Vec<u8>>>,
    reading: std::thread::JoinHandle<()>,
}

impl OnScreen {
    fn start(os: &Played, script: &str) -> Self {
        Self::start_as(os, &spec(script), false)
    }

    fn start_as(os: &Played, spec: &Spec, follow_cursor: bool) -> Self {
        let computer = Arc::new(Computer(vec!["ask", "draw", "wait"]));
        let env = vec![("PATH".into(), "/bin".into()), ("GIVEN".into(), "to the script".into())];
        let started = start_pty(Arc::new(os.clone()), Some(computer), spec, env, TerminalSize { cols: 40, rows: 10 }, follow_cursor).unwrap();
        let shown = Arc::new(Mutex::new(Vec::new()));
        let (mut reader, kept) = (started.reader, shown.clone());
        let reading = std::thread::spawn(move || {
            let mut buffer = [0u8; 1024];
            while let Ok(count @ 1..) = reader.read(&mut buffer) {
                locked(&kept).extend_from_slice(&buffer[..count]);
            }
        });
        OnScreen { keys: started.writer, terminal: started.terminal, process: Some(started.process), shown, reading }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&locked(&self.shown)).into_owned()
    }

    fn until(&self, text: &str) {
        let start = Instant::now();
        while !self.text().contains(text) {
            assert!(start.elapsed() < Duration::from_secs(30), "never showed {text:?}: {:?}", self.text());
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn end(mut self) -> (String, Option<i32>) {
        let exit = self.process.take().unwrap().wait().unwrap();
        self.reading.join().unwrap();
        (String::from_utf8_lossy(&locked(&self.shown)).into_owned(), exit.code)
    }
}

/// A script runs in Task Proxy with no program started for it, its lines ended as a terminal's are, with its
/// environment and exit code (2026-12-27: Windows without PowerShell had no console to run one in).
#[test]
fn a_script_runs_inside_task_proxy() {
    let os = Played::new();
    let (text, code) = OnScreen::start(&os, "Write-Host 'one'; Write-Host $env:GIVEN; exit 3").end();
    assert_eq!((text.as_str(), code), ("one\r\nto the script\r\n", Some(3)));
    assert!(os.calls().is_empty());
}

/// What a script asks is typed on its screen, shown as it's typed (Backspace taking back), a secret's not.
#[test]
fn a_script_asks_on_its_screen() {
    let os = Played::new();
    let mut run = OnScreen::start(&os, "$n = Read-Host 'Name'; $p = Read-Host 'Pass' -MaskInput; Write-Host \"[$n][$p]\"");
    run.until("Name: ");
    // (An arrow key is no part of the line)
    run.keys.write_all("Zoé\u{7f}e\x1b[D\r".as_bytes()).unwrap();
    run.until("Pass: ");
    run.keys.write_all(b"hush\r").unwrap();
    let (text, code) = run.end();
    assert!(text.ends_with("[Zoe][hush]\r\n"), "{text:?}");
    assert_eq!((text.matches("hush").count(), code), (1, Some(0)));
}

/// A program a script runs has a terminal of its own on the screen, which what's typed goes to, at its size, limited
/// as Settings says; one whose output the script keeps doesn't.
#[test]
fn a_program_runs_on_the_scripts_screen() {
    let os = Played::new();
    os.program("ask", |mut call| {
        call.print("really? ");
        let mut byte = [0u8; 1];
        call.stdin.read_exact(&mut byte).unwrap();
        call.print(if byte[0] == b'y' { "yes\r\n" } else { "no\r\n" });
        5
    });
    let limits = ScriptPerformance { threads: 1, ..Default::default() };
    let mut run = OnScreen::start_as(&os, &spec("ask now; Write-Host \"code $LASTEXITCODE\"; $kept = draw x; Write-Host \"<$kept>\"").limits(Some(limits)), false);
    run.until("really? ");
    run.terminal.resize(TerminalSize { cols: 90, rows: 20 }).unwrap();
    run.keys.write_all(b"y").unwrap();
    let (text, _) = run.end();
    assert_eq!(text, "really? yes\r\ncode 5\r\n<captured x>\r\n");
    let call = os.calls_of("ask").pop().unwrap();
    assert!(call.terminal && call.args == ["now"] && call.var("GIVEN") == Some("to the script"), "{call:?}");
    assert_eq!(os.limits(), [(call.pid, limits)]);
    assert_eq!(os.sizes_of(call.pid).last(), Some(&TerminalSize { cols: 90, rows: 20 }));
}

/// Windows' pseudo-terminals ask where the cursor is as a program starts, and draw from there: answered with where the
/// script's own output left it, and not shown.
#[test]
fn a_program_is_told_where_the_cursor_is() {
    let os = Played::new();
    os.program("draw", |mut call| {
        call.print("\x1b[6n");
        let mut answer = Vec::new();
        let mut byte = [0u8; 1];
        while byte[0] != b'R' {
            call.stdin.read_exact(&mut byte).unwrap();
            answer.push(byte[0]);
        }
        call.print(&String::from_utf8_lossy(&answer[2..]));
        0
    });
    let (text, _) = OnScreen::start_as(&os, &spec("Write-Host 'one'; Write-Host -NoNewline 'four'; draw"), true).end();
    assert_eq!(text, "one\r\nfour2;5R");
}

/// Stop ends a script wherever it is: waiting, asking, in a loop, or in a program, which is ended with it.
#[test]
fn a_stopped_script_ends_with_what_it_runs() {
    for script in ["Write-Host 'on'; Start-Sleep 600", "Write-Host 'on'; Read-Host", "Write-Host 'on'; while ($true) { }", "Write-Host 'on'; wait"] {
        let os = Played::new();
        os.program("wait", |mut call| {
            call.print("waiting");
            call.wait_until_ended();
            0
        });
        let run = OnScreen::start(&os, &format!("{script}; Write-Host 'never'"));
        run.until(if script.ends_with("wait") { "waiting" } else { "on" });
        run.process.as_ref().unwrap().killer()();
        let (text, code) = run.end();
        assert_eq!((text.contains("never"), code), (false, None), "{script}: {text:?}");
        assert!(os.calls().iter().all(|call| !os.is_running(call.pid)), "{script}");
    }
}

/// Ctrl+C stops the script between what it runs too.
#[test]
fn ctrl_c_stops_a_script() {
    let os = Played::new();
    let mut run = OnScreen::start(&os, "Write-Host 'on'; Start-Sleep 600; Write-Host 'never'");
    run.until("on");
    run.keys.write_all(&[3]).unwrap();
    let (text, code) = run.end();
    assert!(!text.contains("never") && code != Some(0), "{text:?}");
}

/// `$PID` is Task Proxy's: a script stopping itself by it ends alone, and limiting itself doesn't limit Task Proxy.
#[test]
fn a_script_that_stops_itself_leaves_task_proxy_running() {
    let os = Played::new();
    let (text, code) = OnScreen::start(&os, "(Get-Process -Id $PID).ProcessorAffinity = 1; Write-Host 'on'; Stop-Process -Id $PID; Write-Host 'never'").end();
    assert_eq!((text.starts_with("on\r\n"), text.contains("never"), code), (true, false, None), "{text:?}");
}

/// A piped run reads its input, keeps its errors apart, and asks for nothing when it has no input.
#[test]
fn a_piped_script_reads_its_input_and_keeps_its_errors_apart() {
    let os = Played::new();
    let start = |spec: &Spec| start_piped(Arc::new(os.clone()), Some(Arc::new(Computer(Vec::new()))), spec, Vec::new()).unwrap();
    let mut run = start(&spec("$a = Read-Host; Write-Host \"[$a]\"; [Console]::Error.WriteLine('bad'); exit 2").piped_in().piped_out().piped_err());
    run.stdin.take().unwrap().write_all(b"typed\r\nmore\n").unwrap();
    let (mut out, mut err) = (String::new(), String::new());
    run.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    run.stderr.take().unwrap().read_to_string(&mut err).unwrap();
    assert_eq!((out.as_str(), err.as_str()), ("[typed]\n", "bad\n"));
    assert_eq!(BlockingProcess::wait(&mut run.process).unwrap().code, Some(2));
    // (Dropped before it ends, one that ends when dropped does)
    let run = start(&spec("Start-Sleep 600").tree());
    let ended = run.process.run.ended.clone();
    drop(run);
    assert_eq!(ended.wait(Some(Duration::from_secs(30))), Some(Exit { code: None }));
}

/// Only Task Proxy's own program with `--proxy-terminal` first runs here, and not in a window of its own.
#[test]
fn only_proxy_terminal_runs_here() {
    let own = Some(crate::os::played::OWN_PROGRAM);
    assert!(asked(&spec("x"), own));
    assert!(!asked(&spec("x").new_console(), own));
    assert!(!asked(&spec("x"), Some("other")) && !asked(&Spec::new("taskproxy").arg("--other"), own));
}

#[test]
fn an_environments_later_values_replace_the_first() {
    let start = || vec![("Path".to_string(), "a".to_string()), ("GONE".to_string(), "x".to_string())];
    let changes = [("PATH".to_string(), Some("b".to_string())), ("GONE".to_string(), None)];
    assert_eq!(environment(start(), &changes, true), [("PATH".to_string(), "b".to_string())]);
    assert_eq!(environment(start(), &changes, false).len(), 2);
}
