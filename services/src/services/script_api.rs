//! What scripts Task Proxy runs can ask of it, such as opening a terminal in Terminals rather than a
//! terminal window of its own.
//!
//! Every script Task Proxy runs gets the `TaskProxy` PowerShell module on `PSModulePath`, the address of a local
//! HTTP listener in `TASKPROXY_URL`, and a key in `TASKPROXY_RUN`. The key belongs to that run (`Grant` in
//! `runs.rs`) and stops working when it ends, so only scripts Task Proxy is running can ask, and only for their own
//! project. The listener is on 127.0.0.1, and a request without a known key is refused before anything else is read.
//! A browser cannot send the key header without a preflight, which this never answers.

use crate::prelude::*;
use crate::services::runs::{self, Grant, RunInfo, RunRequest, Runs};
use crate::services::terminal_controller::TerminalManager;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::OnceLock;

/// The module scripts use, written to the app's data folder at startup.
pub(crate) const MODULE: &str = include_str!("../../resources/powershell/TaskProxy/TaskProxy.psm1");
const MODULE_DIR: &str = "ps-modules";
const KEY_HEADER: &str = "x-taskproxy-run";
const MAX_BODY: usize = 64 * 1024;
/// The most a request's line and headers may be: any program on this computer can connect, and a line read with no
/// end held all it sent in memory.
const MAX_HEAD: usize = 16 * 1024;
const MAX_NAME: usize = 80;
/// How long Replace waits for a terminal's command to stop.
const REPLACE_WAIT: Duration = Duration::from_secs(15);

/// `http://127.0.0.1:<port>`, once the listener has started.
static ADDRESS: OnceLock<String> = OnceLock::new();
/// The folder holding the `TaskProxy` module, for `PSModulePath`.
static MODULES: OnceLock<PathBuf> = OnceLock::new();

/// A new key for a run's script.
pub(crate) fn new_key() -> String {
    use rand::RngExt;
    let bytes: [u8; 24] = rand::rng().random();
    hex::encode(bytes)
}

/// The environment a script gets, so it can reach Task Proxy with `key`. Empty when the listener did not start.
pub(crate) fn script_env(os: &dyn crate::os::Os, key: &str) -> Vec<(String, String)> {
    let (Some(address), Some(modules)) = (ADDRESS.get(), MODULES.get()) else {
        return Vec::new();
    };
    vec![
        ("TASKPROXY_URL".into(), address.clone()),
        ("TASKPROXY_RUN".into(), key.into()),
        (
            "PSModulePath".into(),
            module_path(modules, os.var("PSModulePath").as_deref()),
        ),
    ]
}

/// `PSModulePath` with Task Proxy's modules first.
pub(crate) fn module_path(modules: &Path, existing: Option<&str>) -> String {
    let separator = if cfg!(windows) { ";" } else { ":" };
    let ours = modules.to_string_lossy().into_owned();
    match existing.filter(|existing| !existing.is_empty()) {
        Some(existing) => format!("{}{}{}", ours, separator, existing),
        None => ours,
    }
}

/// A request to open a terminal.
#[derive(Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TerminalRequest {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub working_directory: Option<String>,
    #[serde(default)]
    pub replace: bool,
}

/// Refuses a request that cannot be run, with why.
fn check(request: &TerminalRequest, grant: &Grant) -> Result<(), String> {
    let name = request.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Err(format!(
            "A terminal's name must be 1 to {} characters.",
            MAX_NAME
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(String::from(
            "A terminal's name cannot hold control characters.",
        ));
    }
    if name.eq_ignore_ascii_case("live") {
        return Err(String::from(
            "The live terminal is kept for typed commands.",
        ));
    }
    if name == grant.terminal_id {
        return Err(String::from(
            "A script cannot open a terminal with its own terminal's name.",
        ));
    }
    if request.command.trim().is_empty() {
        return Err(String::from("There is no command to run."));
    }
    Ok(())
}

/// What the terminal runs: the command, in the folder the script asked for.
fn terminal_script(request: &TerminalRequest) -> String {
    match request
        .working_directory
        .as_deref()
        .filter(|folder| !folder.trim().is_empty())
    {
        Some(folder) => format!(
            "Set-Location -LiteralPath {}\n{}\n",
            crate::common::powershell_quoted(folder),
            request.command
        ),
        None => format!("{}\n", request.command),
    }
}

/// Gets a terminal ready to run a new command. When its last command still runs, `replace` stops it, with Ctrl+C
/// and then forced as Stop does, and waits up to `wait` for it to end. Without `replace`, it is left running and
/// the request is refused.
async fn clear_terminal(
    runs: &Runs,
    project_id: &str,
    name: &str,
    replace: bool,
    wait: Duration,
    stop: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let ended = {
        let mut store = runs.lock()?;
        let Some(running) = store.running_run(project_id, name) else {
            return Ok(());
        };
        if !replace {
            return Err(format!(
                "The terminal '{}' is still running. Pass -Replace to stop it first.",
                name
            ));
        }
        store.wait(project_id, name, running.run)
    };
    stop()?;
    match tokio::time::timeout(wait, ended).await {
        Ok(_) => Ok(()),
        Err(_) => Err(format!("The terminal '{}' did not stop.", name)),
    }
}

/// Opens the terminal a script asked for, in the project of the run that asked.
async fn open_terminal(
    app: &AppCtx,
    grant: Grant,
    request: TerminalRequest,
) -> Result<RunInfo, String> {
    check(&request, &grant)?;
    let name = request.name.trim().to_string();
    let project_id = grant.target.project_id.clone();
    let runs = app.state::<Runs>();
    clear_terminal(
        runs,
        &project_id,
        &name,
        request.replace,
        REPLACE_WAIT,
        || {
            runs::stop(
                app,
                runs,
                app.state::<TerminalManager>(),
                &project_id,
                &name,
            )
        },
    )
    .await?;
    let script = terminal_script(&request);
    let run = RunRequest {
        terminal_id: name,
        script_content: script.clone(),
        args: Vec::new(),
        in_separate_window: false,
        is_page_script: false,
        display_script: Some(script),
        cols: None,
        rows: None,
        content_only: true,
        language: Default::default(),
    };
    runs::start_now(app, &grant.target, &run).await
}

struct Reply {
    status: u16,
    reason: &'static str,
    content_type: &'static str,
    body: String,
}

fn reply(status: u16, reason: &'static str, message: impl Into<String>) -> Reply {
    Reply {
        status,
        reason,
        content_type: "text/plain; charset=utf-8",
        body: message.into(),
    }
}

/// Answers one request. `grant_for` looks up a key, and `open` opens a terminal, so tests need no app window.
fn answer(
    method: &str,
    path: &str,
    key: Option<&str>,
    body: &[u8],
    grant_for: impl Fn(&str) -> Option<Grant>,
    open: impl FnOnce(Grant, TerminalRequest) -> Result<RunInfo, String>,
) -> Reply {
    let Some(grant) = key.and_then(&grant_for) else {
        return reply(
            401,
            "Unauthorized",
            "This only answers scripts Task Proxy is running.",
        );
    };
    if path != "/terminal" {
        return reply(404, "Not Found", "Not found");
    }
    if method != "POST" {
        return reply(405, "Method Not Allowed", "Only POST is supported.");
    }
    let request: TerminalRequest = match serde_json::from_slice(body) {
        Ok(request) => request,
        Err(err) => {
            return reply(
                400,
                "Bad Request",
                format!("The request could not be read: {}", err),
            );
        }
    };
    match open(grant, request) {
        Ok(info) => Reply {
            status: 200,
            reason: "OK",
            content_type: "application/json",
            body: serde_json::json!({ "terminal": info.id, "project": info.project_name, "run": info.run })
                .to_string(),
        },
        Err(message) => reply(409, "Conflict", message),
    }
}

/// Reads one request and answers it.
fn serve_connection(
    mut stream: TcpStream,
    grant_for: impl Fn(&str) -> Option<Grant>,
    open: impl FnOnce(Grant, TerminalRequest) -> Result<RunInfo, String>,
) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut head = (&mut reader).take(MAX_HEAD as u64);
    let mut request_line = String::new();
    head.read_line(&mut request_line)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts
        .next()
        .unwrap_or("")
        .split('?')
        .next()
        .unwrap_or("")
        .to_string();
    let mut key = None;
    let mut length = 0usize;
    let mut ended = false;
    loop {
        let mut line = String::new();
        if head.read_line(&mut line)? == 0 {
            break;
        }
        // (A blank line read whole: one cut by the limit after its `\r` isn't the headers' end)
        if line.trim().is_empty() && line.ends_with('\n') {
            ended = true;
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim();
            if name.eq_ignore_ascii_case(KEY_HEADER) {
                key = Some(value.trim().to_string());
            } else if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    // (Cut off by the limit before the blank line that ends the headers: too large)
    let too_long = !ended && head.limit() == 0;
    let response = if too_long {
        reply(431, "Request Header Fields Too Large", "The request's headers are too large.")
    } else if length > MAX_BODY {
        reply(413, "Payload Too Large", "The request is too large.")
    } else {
        // A request without a known key is answered before its body is read.
        let grant = key.as_deref().and_then(&grant_for);
        let mut body = vec![0; length];
        if grant.is_some() {
            reader.read_exact(&mut body)?;
        }
        answer(
            &method,
            &path,
            key.as_deref(),
            &body,
            |_| grant.clone(),
            open,
        )
    };
    let text = format!(
        "HTTP/1.1 {} {}\r\nConnection: close\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\r\n{}",
        response.status,
        response.reason,
        response.content_type,
        response.body.len(),
        response.body
    );
    stream.write_all(text.as_bytes())?;
    stream.flush()?;
    // Closed gracefully: nothing more is sent, and what the client still sends (a refused request's body, never read)
    // is read and dropped before the socket goes. Closed with it unread, the socket resets the connection, and the
    // client could lose the answer before reading it (2026-12-07: a test asking without a key now and then failed
    // with "Connection reset by peer").
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let _ = std::io::copy(&mut reader.take(MAX_BODY as u64), &mut std::io::sink());
    Ok(())
}

/// Writes the module where `PSModulePath` will find it.
fn write_module(app: &AppCtx) -> Result<PathBuf, String> {
    let modules = app
        .data_dir()
        .map_err(|err| err.to_string())?
        .join(MODULE_DIR);
    let folder = modules.join("TaskProxy");
    fs::create_dir_all(&folder)
        .map_err(|err| format!("Failed to create the module folder: {}", err))?;
    fs::write(folder.join("TaskProxy.psm1"), MODULE)
        .map_err(|err| format!("Failed to write the TaskProxy module: {}", err))?;
    Ok(modules)
}

/// Starts the listener on a free port. Without it, scripts run as before, just without the module.
pub(crate) fn start(app: AppCtx) -> Result<(), String> {
    let modules = write_module(&app)?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|err| err.to_string())?;
    let port = listener.local_addr().map_err(|err| err.to_string())?.port();
    let _ = MODULES.set(modules);
    let _ = ADDRESS.set(format!("http://127.0.0.1:{}", port));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let app = app.clone();
            std::thread::spawn(move || {
                let grant_for = |key: &str| {
                    app.state::<Runs>()
                        .lock()
                        .ok()
                        .and_then(|store| store.grant_for(key))
                };
                let open =
                    |grant, request| crate::app::block_on(open_terminal(&app, grant, request));
                let _ = serve_connection(stream, grant_for, open);
            });
        }
    });
    Ok(())
}

/// A terminal a script asked for, as the end-to-end tests' listener heard it.
#[cfg(feature = "e2e")]
pub struct HeardTerminal {
    pub name: String,
    pub command: String,
    pub working_directory: Option<String>,
    pub replace: bool,
}

/// The listener, answering only the key `good` and refusing a terminal named `busy` as still running, for the
/// end-to-end tests that run the module in real PowerShell: its address, and each request let in.
#[cfg(feature = "e2e")]
pub fn listen_for_e2e() -> io::Result<(String, std::sync::mpsc::Receiver<HeardTerminal>)> {
    use crate::services::runs::{RunStatus, RunTarget};
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let address = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let (seen, heard) = std::sync::mpsc::channel();
    let target = RunTarget {
        project_id: "p1".into(),
        project_path: "/repo".into(),
        project_name: "Repo".into(),
    };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (seen, target) = (seen.clone(), target.clone());
            let grant_for = |key: &str| {
                (key == "good").then(|| Grant {
                    target: target.clone(),
                    terminal_id: "e2e".into(),
                    run: 3,
                })
            };
            let _ = serve_connection(stream, grant_for, move |_, request| {
                let refuse = request.name == "busy";
                let info = RunInfo {
                    id: request.name.clone(),
                    name: request.name.clone(),
                    project_id: "p1".into(),
                    project_name: "Repo".into(),
                    project_path: "/repo".into(),
                    status: RunStatus::Running,
                    exit_code: None,
                    stopped: false,
                    started_at: 0,
                    ended_at: None,
                    is_page_script: false,
                    is_live: false,
                    script: String::new(),
                    args: Vec::new(),
                    interactive: true,
                    run: 9,
                    rev: 1,
                    cleared: 0,
                    shell: String::new(),
                };
                let _ = seen.send(HeardTerminal {
                    name: request.name,
                    command: request.command,
                    working_directory: request.working_directory,
                    replace: request.replace,
                });
                if refuse {
                    Err("The terminal 'busy' is still running.".into())
                } else {
                    Ok(info)
                }
            });
        }
    });
    Ok((address, heard))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::runs::{RunStatus, RunTarget};
    use std::sync::mpsc;

    fn grant() -> Grant {
        Grant {
            target: RunTarget {
                project_id: "p1".into(),
                project_path: "/repo".into(),
                project_name: "Repo".into(),
            },
            terminal_id: "opynlocal".into(),
            run: 3,
        }
    }

    fn request(name: &str) -> TerminalRequest {
        TerminalRequest {
            name: name.into(),
            command: "& './run-local-iris.ps1' -nobuild".into(),
            working_directory: None,
            replace: false,
        }
    }

    fn started(name: &str) -> RunInfo {
        RunInfo {
            id: name.into(),
            name: name.into(),
            project_id: "p1".into(),
            project_name: "Repo".into(),
            project_path: "/repo".into(),
            status: RunStatus::Running,
            exit_code: None,
            stopped: false,
            started_at: 0,
            ended_at: None,
            is_page_script: false,
            is_live: false,
            script: String::new(),
            args: Vec::new(),
            interactive: true,
            shell: String::new(),
            run: 9,
            rev: 1,
            cleared: 0,
        }
    }

    fn known(key: &str) -> Option<Grant> {
        (key == "good").then(grant)
    }

    #[test]
    fn a_request_without_a_known_key_is_refused_before_anything_runs() {
        let body = br#"{"name":"iris","command":"x"}"#;
        for key in [None, Some("wrong")] {
            let reply = answer("POST", "/terminal", key, body, known, |_, _| {
                panic!("must not open")
            });
            assert_eq!(reply.status, 401);
        }
    }

    #[test]
    fn only_post_to_terminal_is_answered() {
        let body = br#"{"name":"iris","command":"x"}"#;
        assert_eq!(
            answer(
                "GET",
                "/terminal",
                Some("good"),
                body,
                known,
                |_, _| panic!()
            )
            .status,
            405
        );
        assert_eq!(
            answer("POST", "/other", Some("good"), body, known, |_, _| panic!()).status,
            404
        );
        assert_eq!(
            answer(
                "POST",
                "/terminal",
                Some("good"),
                b"not json",
                known,
                |_, _| panic!()
            )
            .status,
            400
        );
    }

    #[test]
    fn a_terminal_opens_in_the_project_of_the_run_that_asked() {
        let body = br#"{"name":"iris","command":"run it","workingDirectory":"/repo/scripts","replace":true}"#;
        let reply = answer(
            "POST",
            "/terminal",
            Some("good"),
            body,
            known,
            |given, request| {
                assert_eq!(given, grant());
                assert_eq!(request.name, "iris");
                assert!(request.replace);
                Ok(started("iris"))
            },
        );
        assert_eq!(reply.status, 200);
        let json: Value = serde_json::from_str(&reply.body).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "terminal": "iris", "project": "Repo", "run": 9 })
        );
    }

    #[test]
    fn why_a_terminal_could_not_open_is_passed_back() {
        let body = br#"{"name":"iris","command":"x"}"#;
        let reply = answer("POST", "/terminal", Some("good"), body, known, |_, _| {
            Err("It is still running.".into())
        });
        assert_eq!(
            (reply.status, reply.body.as_str()),
            (409, "It is still running.")
        );
    }

    #[test]
    fn names_and_commands_are_checked() {
        assert!(check(&request("iris"), &grant()).is_ok());
        for name in [
            "",
            "   ",
            "live",
            "LIVE",
            "opynlocal",
            "bad\nname",
            &"x".repeat(MAX_NAME + 1),
        ] {
            assert!(check(&request(name), &grant()).is_err(), "{:?}", name);
        }
        let mut empty = request("iris");
        empty.command = "  ".into();
        assert!(check(&empty, &grant()).is_err());
    }

    #[test]
    fn the_command_starts_in_the_folder_asked_for() {
        let mut asked = request("iris");
        assert_eq!(
            terminal_script(&asked),
            "& './run-local-iris.ps1' -nobuild\n"
        );
        asked.working_directory = Some("/home/me/it's here".into());
        assert_eq!(
            terminal_script(&asked),
            "Set-Location -LiteralPath '/home/me/it''s here'\n& './run-local-iris.ps1' -nobuild\n"
        );
    }

    #[test]
    fn task_proxys_modules_come_first_on_the_module_path() {
        let ours = Path::new("/data/ps-modules");
        let separator = if cfg!(windows) { ";" } else { ":" };
        assert_eq!(module_path(ours, None), "/data/ps-modules");
        assert_eq!(
            module_path(ours, Some("/usr/lib")),
            format!("/data/ps-modules{}/usr/lib", separator)
        );
    }

    fn running(runs: &Runs, name: &str) -> u64 {
        let target = grant().target;
        let request = RunRequest {
            terminal_id: name.into(),
            script_content: "dotnet run".into(),
            args: Vec::new(),
            in_separate_window: false,
            is_page_script: false,
            display_script: None,
            cols: None,
            rows: None,
            content_only: true,
            language: Default::default(),
        };
        runs.lock()
            .unwrap()
            .start(&target, &request, false, 0)
            .unwrap();
        runs.lock().unwrap().running_run("p1", name).unwrap().run
    }

    #[tokio::test]
    async fn replace_stops_the_running_command_and_waits_for_it_to_end() {
        let runs = Arc::new(Runs::default());
        let run = running(&runs, "iris");
        let stopper = runs.clone();
        clear_terminal(
            &runs,
            "p1",
            "iris",
            true,
            Duration::from_secs(60),
            move || {
                // The script ends a moment after it is asked to stop, as one does after Ctrl+C.
                tokio::spawn(async move {
                    sleep(Duration::from_millis(200)).await;
                    let mut store = stopper.lock().unwrap();
                    store.mark_stopped("p1", "iris");
                    store.finish("p1", "iris", run, None, 1);
                });
                Ok(())
            },
        )
        .await
        .unwrap();
        assert!(runs.lock().unwrap().running_run("p1", "iris").is_none());
    }

    #[tokio::test]
    async fn without_replace_a_running_terminal_is_left_alone() {
        let runs = Runs::default();
        running(&runs, "iris");
        let refused = clear_terminal(&runs, "p1", "iris", false, Duration::from_secs(1), || {
            panic!("must not stop")
        })
        .await
        .unwrap_err();
        assert!(refused.contains("-Replace"), "{}", refused);
        // A terminal with nothing running needs nothing stopped.
        clear_terminal(&runs, "p1", "admin", false, Duration::from_secs(1), || {
            panic!("must not stop")
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn a_command_that_will_not_stop_is_reported() {
        let runs = Runs::default();
        running(&runs, "iris");
        let failed = clear_terminal(
            &runs,
            "p1",
            "iris",
            true,
            Duration::from_millis(200),
            || Ok(()),
        )
        .await
        .unwrap_err();
        assert_eq!(failed, "The terminal 'iris' did not stop.");
        let refused = clear_terminal(&runs, "p1", "iris", true, Duration::from_secs(1), || {
            Err("no".into())
        })
        .await
        .unwrap_err();
        assert_eq!(refused, "no");
    }

    /// Serves requests on a real port, sending each request that gets in to `seen`.
    fn listen() -> (String, mpsc::Receiver<TerminalRequest>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let (seen, received) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let seen = seen.clone();
                let _ = serve_connection(stream, known, move |_, request| {
                    let refuse = request.name == "busy";
                    let _ = seen.send(request);
                    if refuse {
                        Err("The terminal 'busy' is still running.".into())
                    } else {
                        Ok(started("iris"))
                    }
                });
            }
        });
        (address, received)
    }

    /// Sends what the module's `Start-TaskProxyTerminal` sends: a POST of the terminal asked for, as JSON, with the
    /// run's key in its header. The status and body of the answer.
    fn send_as_the_module(address: &str, key: Option<&str>, body: &str) -> (u16, String) {
        let host = address.trim_start_matches("http://");
        let mut stream = TcpStream::connect(host).unwrap();
        let key_line = key.map(|key| format!("X-TaskProxy-Run: {key}\r\n")).unwrap_or_default();
        write!(
            stream,
            "POST /terminal HTTP/1.1\r\nHost: {host}\r\n{key_line}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let status = answer.split_whitespace().nth(1).unwrap().parse().unwrap();
        let body = answer.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default();
        (status, body)
    }

    /// What `Start-TaskProxyTerminal -Name iris -Command "& 'x.ps1'" -Replace` sends from `/tmp`.
    const ASKED: &str = r#"{"name":"iris","command":"& 'x.ps1'","workingDirectory":"/tmp","replace":true}"#;

    /// A refused request's answer reaches the client even when it reads only after the listener closed: its unread
    /// body is read and dropped first, so the close never resets the connection (2026-12-07: a request without a key
    /// now and then failed with "Connection reset by peer").
    #[test]
    fn a_refused_requests_answer_survives_the_listener_closing_first() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let mut stream = TcpStream::connect(&host).unwrap();
        // (A body larger than the listener reads with the headers, so some of it is still unread when it answers)
        let body = format!(r#"{{"name":"iris","command":"{}"}}"#, "x".repeat(32 * 1024));
        write!(
            stream,
            "POST /terminal HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let (served, _) = listener.accept().unwrap();
        serve_connection(served, |_| None, |_, _| unreachable!("refused before anything opens")).unwrap();
        // (Only now, once the listener's side is closed, is the answer read)
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 401") || answer.starts_with("HTTP/1.1 403"), "{answer}");
    }

    /// Headers past `MAX_HEAD` are refused once read that far, never held whole: any program here can connect.
    #[test]
    fn headers_too_large_are_refused_without_being_read_whole() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let mut stream = TcpStream::connect(&host).unwrap();
        write!(stream, "POST /terminal HTTP/1.1\r\nX-Long: {}", "x".repeat(MAX_HEAD + 4 * 1024)).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let (served, _) = listener.accept().unwrap();
        serve_connection(served, |_| None, |_, _| unreachable!("refused before anything opens")).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 431"), "{answer}");
    }

    /// Headers whose blank line is cut by `MAX_HEAD` after its `\r` are too large too, never read as ended there
    /// (which left the `\n` to be read as the body's first byte).
    #[test]
    fn headers_cut_inside_their_blank_line_are_refused() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let mut stream = TcpStream::connect(&host).unwrap();
        let line = "POST /terminal HTTP/1.1\r\n";
        let filler = MAX_HEAD - line.len() - "X-Long: \r\n".len() - 1;
        let head = format!("{line}X-Long: {}\r\n\r", "x".repeat(filler));
        assert_eq!(head.len(), MAX_HEAD);
        writeln!(stream, "{head}").unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let (served, _) = listener.accept().unwrap();
        serve_connection(served, |_| None, |_, _| unreachable!("refused before anything opens")).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 431"), "{answer}");
    }

    #[test]
    fn the_module_sends_what_the_listener_reads() {
        // The module's own words for the request, which `send_as_the_module` stands in for (its real runs are in e2e)
        for part in [
            "Invoke-RestMethod -Method Post -Uri \"$env:TASKPROXY_URL/terminal\"",
            "'X-TaskProxy-Run' = $env:TASKPROXY_RUN",
            "-ContentType 'application/json'",
            "name             = $Name",
            "command          = $Command",
            "workingDirectory = $WorkingDirectory",
            "replace          = [bool]$Replace",
            "[bool]($env:TASKPROXY_URL -and $env:TASKPROXY_RUN)",
        ] {
            assert!(MODULE.contains(part), "{part}");
        }
        assert!(KEY_HEADER.eq_ignore_ascii_case("X-TaskProxy-Run"));
    }

    #[test]
    fn a_terminal_a_script_asks_for_is_opened_and_its_run_answered() {
        let (address, received) = listen();
        let (status, body) = send_as_the_module(&address, Some("good"), ASKED);
        assert_eq!(status, 200, "{body}");
        let answer: Value = serde_json::from_str(&body).unwrap();
        assert_eq!((answer["terminal"].as_str(), answer["run"].as_u64()), (Some("iris"), Some(9)));
        let request = received.try_recv().unwrap();
        assert_eq!(
            (request.name.as_str(), request.command.as_str(), request.replace, request.working_directory.as_deref()),
            ("iris", "& 'x.ps1'", true, Some("/tmp"))
        );
    }

    #[test]
    fn why_task_proxy_refused_is_answered_for_the_module_to_say() {
        let (address, received) = listen();
        let (status, body) = send_as_the_module(
            &address,
            Some("good"),
            r#"{"name":"busy","command":"x","workingDirectory":"/tmp","replace":false}"#,
        );
        assert_eq!(status, 409);
        assert!(body.contains("still running"), "{body}");
        assert_eq!(received.try_recv().unwrap().name, "busy");
    }

    #[test]
    fn a_request_without_a_runs_key_is_refused_and_nothing_is_opened() {
        let (address, received) = listen();
        for key in [None, Some("wrong")] {
            let (status, body) = send_as_the_module(&address, key, ASKED);
            assert_eq!(status, 401);
            assert!(body.contains("only answers scripts Task Proxy is running"), "{body}");
        }
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn a_script_gets_the_address_its_key_and_the_module_path_from_the_computers() {
        let played = crate::os::Played::new();
        played.set_var("PSModulePath", "/usr/lib/ps");
        let separator = if cfg!(windows) { ";" } else { ":" };
        let env = script_env(&played, "k1");
        if let (Some(address), Some(modules)) = (ADDRESS.get(), MODULES.get()) {
            assert_eq!(
                env,
                vec![
                    ("TASKPROXY_URL".into(), address.clone()),
                    ("TASKPROXY_RUN".into(), "k1".into()),
                    ("PSModulePath".into(), format!("{}{separator}/usr/lib/ps", modules.to_string_lossy())),
                ]
            );
        } else {
            assert!(env.is_empty(), "nothing until the listener started");
        }
    }
}
