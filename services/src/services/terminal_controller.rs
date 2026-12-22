use crate::prelude::*;
use crate::services::runs::{self, RunRequest, RunTarget};
use crate::services::page_scripts::ScriptLanguage;
use crate::services::script_shell;
use crate::os::{Os, PtyStarted, Spec, StartEnv, TerminalSize};
use std::io::{Read, Write};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::sync::{mpsc, oneshot};

/// Output is sent to the UI in batches, so chatty scripts do not flood it with events.
const OUTPUT_FLUSH_INTERVAL: Duration = Duration::from_millis(33);
const OUTPUT_BATCH_LIMIT: usize = 256;
/// The most text one batch holds when more output is already waiting than `OUTPUT_BATCH_LIMIT` reads.
const OUTPUT_BATCH_BYTES: usize = 1024 * 1024;
/// How many reads of a script's output wait to be sent on. A script printing faster than its output is sent on waits
/// to print, as it would in any terminal, rather than its output filling memory.
const OUTPUT_QUEUE: usize = 1024;
const OUTPUT_READ_SIZE: usize = 16 * 1024;
const OUTPUT_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
/// Used until Terminals reports the size of its view.
const DEFAULT_COLUMNS: u16 = 120;
const DEFAULT_ROWS: u16 = 30;
/// Piped output has no colors of its own, so error lines are colored the way a terminal shows them.
const PIPED_ERROR_START: &str = "\x1b[31m";
const PIPED_ERROR_END: &str = "\x1b[0m";
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const SEPARATE_WINDOW_CLEANUP_DELAY: Duration = Duration::from_secs(30);
const TEMP_SCRIPT_DIR: &str = "script-tmp";

pub(crate) struct RunningScript {
    /// Which run it is (`RunInfo::run`), so a stop meant for one never reaches the next in its terminal.
    run: u64,
    kill: Option<oneshot::Sender<()>>,
    handle: tokio::task::JoinHandle<()>,
    /// Only scripts running in a pseudo-terminal take input and resize.
    pty: Option<Arc<PtyControl>>,
}

/// The pseudo-terminal's side of a running script. Both are dropped when the script ends, which on
/// Windows is what lets the last of its output be read.
struct PtyControl {
    master: std::sync::Mutex<Option<Box<dyn crate::os::Terminal>>>,
    writer: std::sync::Mutex<Option<Box<dyn Write + Send>>>,
}

impl PtyControl {
    /// Answers a question the terminal was asked, as typed input would reach the script.
    fn answer(&self, reply: &[u8]) {
        if let Ok(mut writer) = self.writer.lock()
            && let Some(writer) = writer.as_mut()
        {
            let _ = writer.write_all(reply).and_then(|_| writer.flush());
        }
    }

    fn close(&self) {
        if let Ok(mut writer) = self.writer.lock() {
            writer.take();
        }
        if let Ok(mut master) = self.master.lock() {
            master.take();
        }
    }
}

pub(crate) type ProcessMap = Arc<tokio::sync::Mutex<HashMap<String, RunningScript>>>;

pub(crate) struct TerminalManager {
    pub processes: ProcessMap,
}

impl Default for TerminalManager {
    fn default() -> Self {
        Self {
            processes: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
        }
    }
}

struct TempFileCleanup(PathBuf);
impl Drop for TempFileCleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[derive(Clone, Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScriptStarted {
    message: String,
    /// Whether the script runs in a pseudo-terminal, so it can take input and redraw its output.
    pub interactive: bool,
    /// What runs it: "PowerShell" or "Proxy Terminal" (`script_shell::Runner::name`).
    pub shell: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PowerShellStatus {
    pub installed: bool,
    pub executable: String,
    pub can_auto_install: bool,
    pub install_command: String,
    pub instructions: String,
}

/// Finds PowerShell: whether it's installed, and its program. This computer remembers it once found, since each look
/// starts programs.
pub(crate) fn resolve_pwsh(os: &dyn Os) -> (bool, String) {
    match os.find_pwsh() {
        Some(program) => (true, program),
        None => (false, String::new()),
    }
}

/// How long `which` may take.
const WHICH_LIMIT: Duration = Duration::from_secs(10);

fn is_command_available(os: &dyn Os, cmd: &str) -> bool {
    let program = if cfg!(windows) { "where" } else { "which" };
    os.run(&Spec::new(program).arg(cmd), Some(WHICH_LIMIT))
        .is_ok_and(|ran| ran.success())
}

fn get_install_info(os: &dyn Os) -> (bool, String, String) {
    install_info(|cmd| is_command_available(os, cmd))
}

/// Whether PowerShell can be installed automatically, the command that does it, and instructions,
/// given which commands are available. Taking the check as a parameter lets tests try each kind of machine.
fn install_info(is_command_available: impl Fn(&str) -> bool) -> (bool, String, String) {
    #[cfg(target_os = "windows")]
    {
        if is_command_available("winget") {
            (true, "winget install --id Microsoft.PowerShell --source winget".to_string(), "We recommend installing PowerShell Core using Winget.\n\nClick the **Install PowerShell** button below to install it automatically.".to_string())
        } else {
            (false, "".to_string(), "Please download and install PowerShell from the [official GitHub releases page](https://github.com/PowerShell/PowerShell/releases).".to_string())
        }
    }
    #[cfg(target_os = "macos")]
    {
        if is_command_available("brew") {
            (true, "brew install --cask powershell".to_string(), "We recommend installing PowerShell using Homebrew.\n\nClick the **Install PowerShell** button below to install it automatically.".to_string())
        } else {
            (false, "".to_string(), "Please download and install the macOS PKG from the [official GitHub releases page](https://github.com/PowerShell/PowerShell/releases) or install Homebrew first.".to_string())
        }
    }
    #[cfg(target_os = "linux")]
    {
        if is_command_available("yay") {
            (true, "yay -S powershell-bin --noconfirm".to_string(), "Since you are on an Arch-based system with `yay`, we can install PowerShell from the AUR.\n\nClick the **Install PowerShell** button below to install it automatically.".to_string())
        } else if is_command_available("paru") {
            (true, "paru -S powershell-bin --noconfirm".to_string(), "Since you are on an Arch-based system with `paru`, we can install PowerShell from the AUR.\n\nClick the **Install PowerShell** button below to install it automatically.".to_string())
        } else if is_command_available("pacman") {
            (false, "".to_string(), "You are on an Arch-based system. Please install an AUR helper like `yay` or `paru`, and then run `yay -S powershell-bin` in your terminal.".to_string())
        } else if is_command_available("apt-get") {
            (false, "".to_string(), "You are on a Debian/Ubuntu-based system. Please run the following command in your terminal manually:\n\n```bash\nsudo apt-get update && sudo apt-get install -y powershell\n```".to_string())
        } else if is_command_available("dnf") {
            (false, "".to_string(), "You are on a Fedora/RHEL-based system. Please run the following command in your terminal manually:\n\n```bash\nsudo dnf install -y powershell\n```".to_string())
        } else {
            (false, "".to_string(), "Please see the [official Microsoft documentation](https://learn.microsoft.com/en-us/powershell/scripting/install/installing-powershell-on-linux) for instructions on how to install PowerShell for your specific Linux distribution.".to_string())
        }
    }
}

pub(crate) async fn get_powershell_status(app: &AppCtx) -> Result<PowerShellStatus, String> {
    let os = crate::os::of(app);
    let ((installed, executable), (can_auto_install, install_command, instructions)) =
        task::spawn_blocking(move || (resolve_pwsh(os.as_ref()), get_install_info(os.as_ref())))
            .await
            .map_err(|e| e.to_string())?;
    Ok(PowerShellStatus {
        installed,
        executable,
        can_auto_install,
        install_command,
        instructions,
    })
}

pub(crate) async fn auto_install_powershell(app: &AppCtx) -> Result<String, String> {
    let os = crate::os::of(app);
    let looking = os.clone();
    let (can_auto_install, command, _) =
        task::spawn_blocking(move || get_install_info(looking.as_ref()))
            .await
            .map_err(|e| e.to_string())?;
    if !can_auto_install || command.is_empty() {
        return Err("Auto-installation is not supported on this system.".into());
    }
    task::spawn_blocking(move || install_with(os.as_ref(), &command, INSTALL_LIMIT))
        .await
        .map_err(|e| e.to_string())?
}

/// How long installing PowerShell may take. An install waiting on something that never comes (a password asked on
/// the terminal the app started from, a package manager's lock) is ended then, so it can't hold the app's runtime,
/// which waits for its blocking work as the app closes.
const INSTALL_LIMIT: Duration = Duration::from_secs(15 * 60);

/// Runs PowerShell's install command, ending it once it has taken `limit`.
fn install_with(os: &dyn Os, command: &str, limit: Duration) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    let (prog, args) = ("cmd", vec!["/c", command]);
    #[cfg(not(target_os = "windows"))]
    let (prog, args) = ("sh", vec!["-c", command]);
    let result = os
        .run(&Spec::new(prog).args(args).tree(), Some(limit))
        .map_err(|e| format!("Failed to run install command: {}", e))?;
    if result.success() {
        Ok("PowerShell installed successfully. Please refresh Terminals.".to_string())
    } else if result.exit.is_none() {
        Err(format!(
            "Installation was stopped after {} minutes without finishing.",
            limit.as_secs() / 60
        ))
    } else {
        Err(format!(
            "Installation failed:\n{}",
            String::from_utf8_lossy(&result.stderr)
        ))
    }
}

pub(crate) fn script_key(project_id: &str, terminal_id: &str) -> String {
    format!("{}\0{}", project_id, terminal_id)
}

/// The id and folder of the project a script runs in: the open one, or another saved project named by its path,
/// such as one a queued commit was made in.
pub(crate) fn script_project(
    (open_id, open_path): (&str, &str),
    known: &[Project],
    wanted: Option<&str>,
) -> Result<(String, String), String> {
    let normalize = |path: &str| path.replace('\\', "/");
    let open = || {
        if open_path.is_empty() {
            Err(String::from("Project not loaded."))
        } else {
            Ok((open_id.to_string(), open_path.to_string()))
        }
    };
    let Some(wanted) = wanted.filter(|wanted| !wanted.is_empty()) else {
        return open();
    };
    if !open_path.is_empty() && normalize(open_path) == normalize(wanted) {
        return open();
    }
    known
        .iter()
        .find(|project| normalize(&project.path) == normalize(wanted))
        .map(|project| (crate::services::projects::project_id(&project.path), project.path.clone()))
        .ok_or_else(|| format!("{} is not one of your projects.", wanted))
}

fn target_project_id(
    project_state: &&CurrentProject,
    project_id: Option<String>,
) -> Result<String, String> {
    match project_id.filter(|id| !id.is_empty()) {
        Some(id) => Ok(id),
        None => current_project_id(project_state),
    }
}

fn current_project_id(project_state: &&CurrentProject) -> Result<String, String> {
    let project = project_state
        .lock()
        .map_err(|err| format!("State failure: {}", err))?;
    Ok(project.id.clone())
}

fn decode_line(bytes: &[u8]) -> String {
    let line = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    String::from_utf8_lossy(line).into_owned()
}

/// Turns one piped output line into terminal text, coloring error lines red.
fn piped_line_text(bytes: &[u8], is_error: bool) -> String {
    let line = decode_line(bytes);
    if is_error {
        format!("{}{}{}\r\n", PIPED_ERROR_START, line, PIPED_ERROR_END)
    } else {
        format!("{}\r\n", line)
    }
}

/// How long a piped line grows before what's come of it is shown as a line, so a script writing no line ends never
/// fills memory.
const PIPED_MOST_LINE: usize = 64 * 1024;

/// How many bytes at the end of `bytes` begin a UTF-8 character that isn't whole yet (0 to 3).
fn unfinished_char(bytes: &[u8]) -> usize {
    for back in 1..=bytes.len().min(3) {
        let byte = bytes[bytes.len() - back];
        if byte & 0b1100_0000 == 0b1000_0000 {
            continue;
        }
        let wants = match byte {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1,
        };
        return if wants > back { back } else { 0 };
    }
    0
}

/// Read piped output by raw bytes, because native tools do not always write valid UTF-8.
async fn pump_piped<R: AsyncRead + Unpin>(
    stream: R,
    is_error: bool,
    output: mpsc::Sender<Vec<u8>>,
) {
    let mut reader = BufReader::new(stream);
    let mut buffer = Vec::new();
    // Whether the last part shown was a line cut at the limit, which already ended its line on the screen
    let mut cut = false;
    loop {
        let room = PIPED_MOST_LINE.saturating_sub(buffer.len()).max(1) as u64;
        let read = (&mut reader).take(room).read_until(b'\n', &mut buffer).await;
        let ended = matches!(read, Ok(0) | Err(_));
        // (A line cut at the limit keeps a character it splits whole for the next part, and a `\r` that may begin
        // its line end)
        let cutting = !ended && !buffer.ends_with(b"\n") && buffer.len() >= PIPED_MOST_LINE;
        let kept = if cutting {
            let carried = if buffer.ends_with(b"\r") { 1 } else { unfinished_char(&buffer) };
            buffer.split_off(buffer.len() - carried)
        } else {
            Vec::new()
        };
        // (The line end of a line cut at the limit was shown with its last part: never an empty line of its own)
        let only_line_end = cut && (buffer == b"\n" || buffer == b"\r\n");
        cut = cutting;
        if !buffer.is_empty()
            && !only_line_end
            && output
                .send(piped_line_text(&buffer, is_error).into_bytes())
                .await
                .is_err()
        {
            break;
        }
        if ended {
            break;
        }
        buffer = kept;
    }
}

/// Ends a script in a pseudo-terminal when the task waiting for it is dropped before it ended (its runtime shutting
/// down, as a failing test's does): the wait runs on the runtime's blocking threads, which its drop waits for, so a
/// script that never ends kept the runtime, and a failing test, from ever ending.
struct EndUnlessWaited(Option<Box<dyn FnMut() + Send + Sync>>);

impl EndUnlessWaited {
    fn end(&mut self) {
        if let Some(mut end) = self.0.take() {
            end();
        }
    }

    /// It ended: never end it again, since its process id may already be another's.
    fn waited(&mut self) {
        self.0 = None;
    }
}

impl Drop for EndUnlessWaited {
    fn drop(&mut self) {
        self.end();
    }
}

/// Reads a pseudo-terminal on its own thread, since its reader blocks.
fn pump_pty(
    mut reader: Box<dyn Read + Send>,
    output: mpsc::Sender<Vec<u8>>,
    control: Arc<PtyControl>,
) {
    std::thread::spawn(move || {
        let mut buffer = vec![0u8; OUTPUT_READ_SIZE];
        let mut startup = StartupCursorQuery::new(cfg!(windows));
        loop {
            match reader.read(&mut buffer) {
                // Linux reports an error rather than end of file once the script and its children exit.
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    let (bytes, answer) = startup.filter(&buffer[..count]);
                    if answer {
                        control.answer(CURSOR_AT_START);
                    }
                    // (Waits while the queue is full: this is a thread of its own)
                    if !bytes.is_empty() && output.blocking_send(bytes).is_err() {
                        break;
                    }
                }
            }
        }
        let rest = startup.finish();
        if !rest.is_empty() {
            let _ = output.blocking_send(rest);
        }
    });
}

/// Where the cursor is when a script starts, as a terminal answers `ESC[6n`.
const CURSOR_AT_START: &[u8] = b"\x1b[1;1R";
const CURSOR_QUERY: &[u8] = b"\x1b[6n";
/// ConPTY asks before anything else, so a query found later is the script's own.
const STARTUP_QUERY_WINDOW: usize = 256;

/// Windows' ConPTY asks the terminal where the cursor is (`ESC[6n`) as a script starts, and lets the
/// script write nothing until it is answered. The terminal view only answers while it shows that
/// terminal live, and never for replayed output, so a script started from a page waited forever. This
/// answers that first question itself and removes it from the output, so the view cannot answer it
/// again into the script's input. Questions the script asks later reach the view as before.
struct StartupCursorQuery {
    watching: bool,
    seen: usize,
    held: Vec<u8>,
}

impl StartupCursorQuery {
    fn new(watching: bool) -> Self {
        Self {
            watching,
            seen: 0,
            held: Vec::new(),
        }
    }

    /// The output to pass on, and whether the startup question was just found and must be answered.
    fn filter(&mut self, bytes: &[u8]) -> (Vec<u8>, bool) {
        if !self.watching {
            return (bytes.to_vec(), false);
        }
        let mut data = std::mem::take(&mut self.held);
        data.extend_from_slice(bytes);
        if let Some(at) = data
            .windows(CURSOR_QUERY.len())
            .position(|w| w == CURSOR_QUERY)
        {
            self.watching = false;
            data.drain(at..at + CURSOR_QUERY.len());
            return (data, true);
        }
        self.seen += bytes.len();
        if self.seen > STARTUP_QUERY_WINDOW {
            self.watching = false;
            return (data, false);
        }
        // Keep an unfinished query, split between reads, until the next read completes it.
        let keep = (1..CURSOR_QUERY.len())
            .rev()
            .find(|&n| data.len() >= n && data.ends_with(&CURSOR_QUERY[..n]))
            .unwrap_or(0);
        self.held = data.split_off(data.len() - keep);
        (data, false)
    }

    /// Output held back when the script ends.
    fn finish(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.held)
    }
}

/// Decodes output that can stop partway through a character. The unfinished end is kept for the next
/// chunk, and bytes that are not UTF-8 become replacement characters.
fn decode_chunk(carry: &mut Vec<u8>, bytes: &[u8]) -> String {
    carry.extend_from_slice(bytes);
    let mut text = String::new();
    loop {
        match std::str::from_utf8(carry) {
            Ok(valid) => {
                text.push_str(valid);
                carry.clear();
                return text;
            }
            Err(error) => {
                let valid = error.valid_up_to();
                text.push_str(std::str::from_utf8(&carry[..valid]).unwrap_or_default());
                match error.error_len() {
                    Some(length) => {
                        text.push('\u{FFFD}');
                        carry.drain(..valid + length);
                    }
                    None => {
                        carry.drain(..valid);
                        return text;
                    }
                }
            }
        }
    }
}

/// Collects output into batches of text, calling `emit` for each: what has arrived, every `OUTPUT_FLUSH_INTERVAL`.
async fn batch_output<F: Fn(String)>(mut chunks: mpsc::Receiver<Vec<u8>>, emit: F) {
    let mut carry = Vec::new();
    let mut batch = Vec::new();
    while chunks.recv_many(&mut batch, OUTPUT_BATCH_LIMIT).await > 0 {
        let mut text = String::new();
        for chunk in batch.drain(..) {
            text.push_str(&decode_chunk(&mut carry, &chunk));
        }
        // (More waiting already goes in this batch, up to its size: a batch of so many reads at most, however small,
        // sent a script's many short lines on far slower than it printed them, the rest waiting in memory)
        while text.len() < OUTPUT_BATCH_BYTES {
            match chunks.try_recv() {
                Ok(chunk) => text.push_str(&decode_chunk(&mut carry, &chunk)),
                Err(_) => break,
            }
        }
        if !text.is_empty() {
            emit(text);
        }
        sleep(OUTPUT_FLUSH_INTERVAL).await;
    }
    if !carry.is_empty() {
        emit(String::from_utf8_lossy(&carry).into_owned());
    }
}

/// Sends a run's output to the run store, which keeps it and passes it to every screen.
async fn emit_output(
    app: AppCtx,
    project_id: String,
    terminal_id: String,
    run: u64,
    chunks: mpsc::Receiver<Vec<u8>>,
) {
    batch_output(chunks, |data| {
        runs::output(&app, &project_id, &terminal_id, run, data);
    })
    .await;
}

fn pty_size(cols: Option<u16>, rows: Option<u16>) -> TerminalSize {
    TerminalSize {
        cols: cols.filter(|c| *c > 0).unwrap_or(DEFAULT_COLUMNS),
        rows: rows.filter(|r| *r > 0).unwrap_or(DEFAULT_ROWS),
    }
}

/// A script's program in a pseudo-terminal, so it behaves as it would in a terminal window: with the computer's own
/// environment rather than an AppImage's, so the script's tools load their own libraries, then a terminal's, then
/// `env` (the user's, with the script's own), which wins.
fn pty_spec(
    os: &dyn Os,
    program: &str,
    args: &[String],
    working_dir: &Path,
    env: &[(String, String)],
) -> Spec {
    Spec::new(program)
        .args(args.iter().cloned())
        .cwd(working_dir)
        .start_env(StartEnv::Own)
        .envs(os.host_env())
        .envs(env.iter().map(|(name, value)| (name.clone(), Some(value.clone()))))
        // Last: the script writes to Task Proxy's terminal, whatever terminal the user's session names (with
        // `TERM=xterm`, PowerShell writes DarkGray as black)
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
}


fn temp_script_dir(app_handle: &AppCtx) -> Result<PathBuf, String> {
    let dir = app_handle
        .data_dir()
        .map_err(|e| e.to_string())?
        .join(TEMP_SCRIPT_DIR);
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create temp script folder: {}", e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

/// Temp scripts can contain injected secrets, so only the current user may read them.
fn write_private_file(path: &Path, contents: &str) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    io::Write::write_all(&mut options.open(path)?, contents.as_bytes())
}

/// Remove temp scripts left behind if the app did not shut down cleanly.
pub(crate) fn remove_stale_temp_scripts(app_handle: &AppCtx) {
    if let Ok(dir) = temp_script_dir(app_handle)
        && let Ok(entries) = fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Text as a POSIX shell single-quoted word, in which the shell expands nothing.
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Text as an AppleScript string literal.
fn applescript_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

// Each comes from the command or from app state, so they cannot be grouped.
#[allow(clippy::too_many_arguments)]
/// Starts the script for run `run`, which the run store has marked running. Its output and its end go to the
/// run store. Use `runs::run_script`, which keeps the store and the queue, rather than this.
pub(crate) async fn spawn_script(
    app_handle: &AppCtx,
    processes: &ProcessMap,
    target: &RunTarget,
    run: u64,
    request: &RunRequest,
    env: &[(String, String)],
) -> Result<ScriptStarted, String> {
    // The user's environment as a new session would have it, read now: PowerShell runs with -NoProfile, and Task
    // Proxy's own was fixed when the desktop session began, so tools installed since (by another script, too) weren't
    // found.
    let os = crate::os::of(app_handle);
    let env = &user_script_env(&os, env).await;
    let terminal_id = request.terminal_id.clone();
    let script_content = &request.script_content;
    let args = request.args.clone();
    let in_separate_window = request.in_separate_window;
    let (cols, rows) = (request.cols, request.rows);
    // Dynamic PowerShell Resolution
    let looking = os.clone();
    let (installed, pwsh) = task::spawn_blocking(move || resolve_pwsh(looking.as_ref()))
        .await
        .map_err(|e| e.to_string())?;
    let pwsh = installed.then_some(pwsh);
    let choice = script_shell::Choice::from_value(&crate::shell_view::app_value(app_handle, script_shell::SETTINGS_KEY));
    let project_id = target.project_id.clone();
    let project_path = target.project_path.clone();
    let key = script_key(&project_id, &terminal_id);
    let state_arc = processes.clone();
    let mut processes = processes.lock().await;
    if processes.contains_key(&key) {
        return Err("Script is already running in this terminal.".into());
    }
    let working_dir = PathBuf::from(&project_path);
    let candidate_path = working_dir.join(&terminal_id);
    // A terminal a script opened by name runs what it was given, even if a file has that name.
    let is_existing_file = terminal_id != "live"
        && !request.content_only
        && safe_relative_path(&terminal_id).is_ok()
        && candidate_path.is_file()
        && ensure_inside_root(&working_dir, &candidate_path).is_ok();

    // Temp scripts can hold secrets, so every way out of here must remove them.
    let mut temp_cleanup = None;
    // (A Proxy Terminal block runs from a `.proxsh` file, which Proxy Terminal reads as its own language)
    let extension = request.language.extension();
    let script_path = if is_existing_file {
        candidate_path
    } else {
        let temp_dir = temp_script_dir(app_handle)?;
        let temp_path = if terminal_id == "live" {
            temp_dir.join(format!("taskproxy_live_{}.{extension}", Uuid::now_v7().simple()))
        } else {
            let safe_name: String = terminal_id
                .chars()
                .map(|c| {
                    if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let file_name = if safe_name.to_lowercase().ends_with(&format!(".{extension}")) {
                safe_name
            } else {
                format!("{safe_name}.{extension}")
            };
            temp_dir.join(format!(
                "taskproxy_tmp_{}_{}",
                Uuid::now_v7().simple(),
                file_name
            ))
        };
        write_private_file(&temp_path, script_content)
            .map_err(|e| format!("Failed to write temp script: {}", e))?;
        temp_cleanup = Some(TempFileCleanup(temp_path.clone()));
        temp_path
    };
    // PowerShell, or Proxy Terminal for what it can translate (asked only when it would run it)
    let script_text = if is_existing_file { fs::read_to_string(&script_path).unwrap_or_default() } else { script_content.clone() };
    let script_dir = script_path.parent().map(Path::to_path_buf);
    let project_dir = working_dir.clone();
    let runner = match request.language {
        // (Proxy Terminal's own language: always Proxy Terminal, never translated, never PowerShell)
        ScriptLanguage::Proxy => script_shell::proxy_terminal(os.own_program())?,
        ScriptLanguage::PowerShell => script_shell::choose(choice, pwsh, os.own_program(), || {
            script_shell::translates(&script_text, if is_existing_file { script_dir.as_deref() } else { None }, &project_dir)
        })?,
    };
    let executable = runner.program().to_string();
    let shell = runner.name().to_string();
    if in_separate_window {
        let pwsh_args = || runner.args(&["-NoExit", "-ExecutionPolicy", "Bypass"], &script_path, &args);
        // The computer's own environment rather than an AppImage's, then the script's, with the user's PATH
        let own_env = || {
            os.host_env()
                .into_iter()
                .chain(env.iter().map(|(name, value)| (name.clone(), Some(value.clone()))))
                .collect::<Vec<_>>()
        };
        let window = |spec: Spec| spec.start_env(StartEnv::Own).cwd(&working_dir);
        let mut tries: Vec<(Spec, &str)> = Vec::new();
        if cfg!(windows) {
            // PowerShell starts in a console of its own, rather than through `cmd /c start`, where cmd would read
            // `&` or `|` in a parameter's value as its own commands.
            tries.push((
                window(Spec::new(&executable).args(pwsh_args()).envs(own_env()).new_console()),
                "Failed to launch terminal window",
            ));
        } else if cfg!(target_os = "macos") {
            // Every part of the shell command is single-quoted, where the shell expands nothing, and the command is
            // then written as an AppleScript string.
            let mut command = format!(
                "cd {} && {}",
                shell_quote(&working_dir.to_string_lossy()),
                shell_quote(&executable),
            );
            for arg in pwsh_args() {
                command.push(' ');
                command.push_str(&shell_quote(&arg));
            }
            let apple_script = format!(
                "tell application \"Terminal\"\n\tactivate\n\tdo script {}\nend tell",
                applescript_string(&command)
            );
            tries.push((
                window(Spec::new("osascript").args(["-e".to_string(), apple_script])),
                "Failed to launch macOS terminal",
            ));
        } else {
            for term in [
                "konsole",
                "x-terminal-emulator",
                "gnome-terminal",
                "alacritty",
                "kitty",
                "xterm",
            ] {
                let run_flag = if term == "gnome-terminal" { "--" } else { "-e" };
                tries.push((
                    window(
                        Spec::new(term)
                            .arg(run_flag)
                            .arg(&executable)
                            .args(pwsh_args())
                            .envs(own_env()),
                    ),
                    "",
                ));
            }
        }
        let mut started = None;
        let mut failure = String::new();
        for (spec, why) in &tries {
            match os.start(spec) {
                Ok(window) => {
                    started = Some(window);
                    break;
                }
                Err(err) if !why.is_empty() => failure = format!("{}: {}", why, err),
                Err(_) => {}
            }
        }
        let Some(mut window) = started else {
            return Err(if failure.is_empty() {
                "Failed to find a supported terminal emulator on Linux (tried konsole, gnome-terminal, etc.).".into()
            } else {
                failure
            });
        };
        if let Some(cleanup) = temp_cleanup.take() {
            tokio::spawn(async move {
                let _ = window.process.wait().await;
                sleep(SEPARATE_WINDOW_CLEANUP_DELAY).await;
                drop(cleanup);
            });
        }
        return Ok(ScriptStarted {
            message: "Script launched in separate OS window.".into(),
            interactive: false,
            shell,
        });
    }
    let (chunk_tx, chunk_rx) = mpsc::channel(OUTPUT_QUEUE);
    let pwsh_args = runner.args(&["-ExecutionPolicy", "Bypass", "-NoProfile"], &script_path, &args);
    // A pseudo-terminal lets scripts redraw progress, show colors, and take input. Scripts still run
    // with piped output if one cannot be opened.
    let pty = match os.start_pty(
        &pty_spec(os.as_ref(), &executable, &pwsh_args, &working_dir, env),
        pty_size(cols, rows),
    ) {
        Ok(process) => Some(process),
        Err(err) => {
            eprintln!("Running {} without a terminal: {}", terminal_id, err);
            None
        }
    };
    let interactive = pty.is_some();
    let app_wait = app_handle.clone();
    let key_wait = key.clone();
    let (kill_tx, kill_rx) = oneshot::channel::<()>();
    let mut flusher = tokio::spawn(emit_output(
        app_handle.clone(),
        project_id.clone(),
        terminal_id.clone(),
        run,
        chunk_rx,
    ));
    let (handle, control) = if let Some(PtyStarted {
        id: child_id,
        reader,
        writer,
        terminal,
        process,
    }) = pty
    {
        let control = Arc::new(PtyControl {
            master: std::sync::Mutex::new(Some(terminal)),
            writer: std::sync::Mutex::new(Some(writer)),
        });
        pump_pty(reader, chunk_tx, control.clone());
        performance::apply_saved(app_handle, child_id);
        let mut killer = EndUnlessWaited(Some(process.killer()));
        let control_wait = control.clone();
        let handle = tokio::spawn(async move {
            let _cleanup = temp_cleanup;
            let mut wait = task::spawn_blocking(move || process.wait());
            let status = tokio::select! {
                status = &mut wait => status.ok().flatten(),
                _ = kill_rx => {
                    killer.end();
                    wait.await.ok().flatten()
                }
            };
            killer.waited();
            // Closing the terminal lets the last output be read, and ends it if children still hold it.
            control_wait.close();
            if tokio::time::timeout(OUTPUT_DRAIN_TIMEOUT, &mut flusher)
                .await
                .is_err()
            {
                flusher.abort();
            }
            state_arc.lock().await.remove(&key_wait);
            let code = status.and_then(|exit| exit.code);
            runs::finished(&app_wait, &project_id, &terminal_id, run, code);
        });
        (handle, Some(control))
    } else {
        let spec = Spec::new(&executable)
            // Nothing can answer a prompt without a terminal, so fail instead of waiting forever. Before `-File`, since
            // everything after the file is the script's own parameters.
            .args(runner.args(&["-NonInteractive", "-ExecutionPolicy", "Bypass", "-NoProfile"], &script_path, &args))
            .envs(env.iter().map(|(name, value)| (name.clone(), Some(value.clone()))))
            .cwd(&working_dir)
            .piped_out()
            .piped_err()
            .own_group()
            .end_on_drop();
        let started = os
            .start(&spec)
            .map_err(|e| format!("Failed to spawn script: {}", e))?;
        let mut process = started.process;
        performance::apply_saved(app_handle, process.id());
        let stdout = started.stdout.ok_or("Failed to capture stdout")?;
        let stderr = started.stderr.ok_or("Failed to capture stderr")?;
        let stdout_reader = tokio::spawn(pump_piped(stdout, false, chunk_tx.clone()));
        let stderr_reader = tokio::spawn(pump_piped(stderr, true, chunk_tx));
        let handle = tokio::spawn(async move {
            let _cleanup = temp_cleanup;
            let status = tokio::select! {
                status = process.wait() => status.ok(),
                _ = kill_rx => {
                    process.end_tree();
                    process.wait().await.ok()
                }
            };
            // Let remaining output arrive first. A leftover child process can hold the pipes open.
            if tokio::time::timeout(OUTPUT_DRAIN_TIMEOUT, &mut flusher)
                .await
                .is_err()
            {
                stdout_reader.abort();
                stderr_reader.abort();
                flusher.abort();
            }
            state_arc.lock().await.remove(&key_wait);
            runs::finished(
                &app_wait,
                &project_id,
                &terminal_id,
                run,
                status.and_then(|exit| exit.code),
            );
        });
        (handle, None)
    };
    processes.insert(
        key,
        RunningScript {
            run,
            kill: Some(kill_tx),
            handle,
            pty: control,
        },
    );
    Ok(ScriptStarted {
        message: "Script started".into(),
        interactive,
        shell,
    })
}

async fn running_pty(processes: &ProcessMap, key: &str) -> Result<Arc<PtyControl>, String> {
    let processes = processes.lock().await;
    let script = processes
        .get(key)
        .ok_or("No running process found for this terminal")?;
    script
        .pty
        .clone()
        .ok_or_else(|| "This script is not running in a terminal, so it cannot take input.".into())
}

/// Sends typed input, including control keys such as Ctrl+C, to a running script.
pub(crate) async fn write_terminal_input(
    app_handle: AppCtx,
    terminal_id: String,
    data: String,
    project_id: Option<String>,
    state: &TerminalManager,
    project_state: &CurrentProject,
) -> Result<(), String> {
    let project_id = target_project_id(&project_state, project_id)?;
    let key = script_key(&project_id, &terminal_id);
    // Ctrl+C stops the script, as the Stop button does, so it counts as failed however it exits.
    let stops = data.contains('\x03');
    send_input(&state.processes, &key, data).await?;
    if stops {
        runs::stopped_by_input(&app_handle, &project_id, &terminal_id);
    }
    Ok(())
}

/// Sends input to the script running under `key`, failing when it does not run in a terminal.
pub(crate) async fn send_input(
    processes: &ProcessMap,
    key: &str,
    data: String,
) -> Result<(), String> {
    let control = running_pty(processes, key).await?;
    task::spawn_blocking(move || {
        let mut writer = control.writer.lock().map_err(|e| e.to_string())?;
        let writer = writer.as_mut().ok_or("The script has finished.")?;
        writer
            .write_all(data.as_bytes())
            .and_then(|_| writer.flush())
            .map_err(|e| format!("Failed to send input: {}", e))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Tells a running script the terminal's new size, so its output wraps and redraws to fit.
pub(crate) async fn resize_terminal(
    terminal_id: String,
    cols: u16,
    rows: u16,
    project_id: Option<String>,
    state: &TerminalManager,
    project_state: &CurrentProject,
) -> Result<(), String> {
    if cols == 0 || rows == 0 {
        return Ok(());
    }
    let key = script_key(
        &target_project_id(&project_state, project_id)?,
        &terminal_id,
    );
    let control = running_pty(&state.processes, &key).await?;
    let master = control.master.lock().map_err(|e| e.to_string())?;
    if let Some(master) = master.as_ref() {
        master
            .resize(pty_size(Some(cols), Some(rows)))?;
    }
    Ok(())
}

fn request_kill(script: &mut RunningScript) {
    if let Some(kill) = script.kill.take() {
        let _ = kill.send(());
    }
}

/// Presses Ctrl+C in the terminal `key` for its run `run`: not when another runs there by now.
pub(crate) async fn interrupt_run(processes: &ProcessMap, key: &str, run: u64) -> Result<(), String> {
    if processes.lock().await.get(key).is_none_or(|script| script.run != run) {
        return Err(String::from("That run has ended."));
    }
    send_input(processes, key, String::from("\x03")).await
}

/// Forces run `run` of the script under `key` to end, with everything it started. Returns whether it was running.
pub(crate) async fn force_stop(processes: &ProcessMap, key: &str, run: u64) -> bool {
    let mut processes = processes.lock().await;
    match processes.get_mut(key).filter(|script| script.run == run) {
        Some(script) => {
            request_kill(script);
            true
        }
        None => false,
    }
}

/// Forces every script running in a project to end.
pub(crate) async fn force_stop_project(processes: &ProcessMap, project_id: &str) {
    let prefix = script_key(project_id, "");
    let mut processes = processes.lock().await;
    for (key, script) in processes.iter_mut() {
        if key.starts_with(&prefix) {
            request_kill(script);
        }
    }
}

/// Stop every script and wait for each to clean up its temp file.
pub(crate) async fn shutdown(processes: ProcessMap) {
    let handles: Vec<tokio::task::JoinHandle<()>> = {
        let mut processes = processes.lock().await;
        processes
            .drain()
            .map(|(_, mut script)| {
                request_kill(&mut script);
                script.handle
            })
            .collect()
    };
    for handle in handles {
        let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, handle).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_macos_window_command_expands_nothing_from_its_parts() {
        let quoted = shell_quote("it's $(rm -rf ~) `x` \\ \"q\"");
        assert_eq!(quoted, "'it'\\''s $(rm -rf ~) `x` \\ \"q\"'");
        assert_eq!(applescript_string("a \"b\" \\c"), "\"a \\\"b\\\" \\\\c\"");
    }

    /// Runs reads through the startup filter, giving what was passed on and how many answers were sent.
    fn startup_filtered(watching: bool, reads: &[&[u8]]) -> (Vec<u8>, usize) {
        let mut startup = StartupCursorQuery::new(watching);
        let (mut passed, mut answers) = (Vec::new(), 0);
        for read in reads {
            let (bytes, answer) = startup.filter(read);
            passed.extend(bytes);
            answers += answer as usize;
        }
        passed.extend(startup.finish());
        (passed, answers)
    }

    #[test]
    fn conpty_startup_question_is_answered_once_and_left_out_of_the_output() {
        let (passed, answers) = startup_filtered(true, &[b"\x1b[?9001h\x1b[6n", b"Hello\x1b[6n"]);
        assert_eq!(answers, 1);
        // A later question is the script's own, so the terminal view answers it.
        assert_eq!(passed, b"\x1b[?9001hHello\x1b[6n");
    }

    #[test]
    fn conpty_startup_question_split_between_reads_is_still_answered() {
        let (passed, answers) = startup_filtered(true, &[b"\x1b[", b"6", b"nok"]);
        assert_eq!((passed.as_slice(), answers), (b"ok".as_slice(), 1));
        let (passed, answers) = startup_filtered(true, &[b"a\x1b"]);
        assert_eq!((passed.as_slice(), answers), (b"a\x1b".as_slice(), 0));
    }

    #[test]
    fn a_question_after_startup_output_or_off_windows_is_left_for_the_view() {
        let long = vec![b'x'; STARTUP_QUERY_WINDOW + 1];
        let (passed, answers) = startup_filtered(true, &[&long, b"\x1b[6n"]);
        assert_eq!(answers, 0);
        assert!(passed.ends_with(b"\x1b[6n"));
        let (passed, answers) = startup_filtered(false, &[b"\x1b[6n"]);
        assert_eq!((passed.as_slice(), answers), (b"\x1b[6n".as_slice(), 0));
    }

    #[test]
    fn a_script_runs_in_the_open_project_or_another_saved_one() {
        let known = vec![
            Project {
                name: "A".into(),
                path: "/a".into(),
            },
            Project {
                name: "B".into(),
                path: "C:\\work\\b".into(),
            },
        ];
        let open = ("open-id", "/a");
        assert_eq!(
            script_project(open, &known, None),
            Ok(("open-id".into(), "/a".into()))
        );
        assert_eq!(
            script_project(open, &known, Some("/a")),
            Ok(("open-id".into(), "/a".into()))
        );
        // Another project runs in its own folder, under the id its terminals are kept by: the id it has when open,
        // which is the same for a path written with backslashes.
        assert_eq!(
            script_project(open, &known, Some("C:/work/b")),
            Ok((get_hash_code("C:/work/b"), "C:\\work\\b".into()))
        );
        assert!(
            script_project(open, &known, Some("/elsewhere"))
                .unwrap_err()
                .contains("not one of your projects")
        );
        assert_eq!(
            script_project(("", ""), &known, None),
            Err("Project not loaded.".into())
        );
    }

    #[tokio::test]
    async fn piped_output_keeps_flowing_after_invalid_utf8() {
        let (tx, mut rx) = mpsc::channel(OUTPUT_QUEUE);
        let input: &[u8] = b"first\r\nbad \xFF byte\nlast";
        pump_piped(input, false, tx).await;
        let mut text = String::new();
        while let Some(chunk) = rx.recv().await {
            text.push_str(&String::from_utf8(chunk).unwrap());
        }
        assert_eq!(text, "first\r\nbad \u{FFFD} byte\r\nlast\r\n");
    }

    /// A script printing no line ends is shown in parts of at most `PIPED_MOST_LINE`, never held whole, and a
    /// character split at the limit comes whole in the next part.
    #[tokio::test]
    async fn a_piped_line_with_no_end_is_shown_in_parts_of_a_bounded_size() {
        let (tx, mut rx) = mpsc::channel(OUTPUT_QUEUE);
        let mut input = vec![b'a'; PIPED_MOST_LINE - 1];
        input.extend_from_slice("✓".as_bytes());
        input.extend(std::iter::repeat_n(b'b', 3 * PIPED_MOST_LINE));
        pump_piped(&input[..], false, tx).await;
        let mut parts = Vec::new();
        while let Some(chunk) = rx.recv().await {
            parts.push(String::from_utf8(chunk).unwrap());
        }
        assert!(parts.len() > 3, "{} parts", parts.len());
        assert!(parts.iter().all(|p| p.len() <= PIPED_MOST_LINE + 2), "each part is cut at the limit");
        let whole: String = parts.iter().map(|p| p.trim_end_matches("\r\n")).collect();
        assert_eq!(whole.as_bytes(), &input[..], "nothing lost, and the split character kept whole");
    }

    /// A line exactly as long as the limit, or cut between its `\r` and `\n`, shows no empty line after it.
    #[tokio::test]
    async fn a_line_cut_at_the_limit_by_its_line_end_shows_no_empty_line() {
        for end in ["\n", "\r\n"] {
            let (tx, mut rx) = mpsc::channel(OUTPUT_QUEUE);
            let at = PIPED_MOST_LINE - end.len() + 1;
            let mut input = vec![b'a'; at];
            input.extend_from_slice(end.as_bytes());
            input.extend_from_slice(b"next\n");
            pump_piped(&input[..], false, tx).await;
            let mut text = String::new();
            while let Some(chunk) = rx.recv().await {
                text.push_str(&String::from_utf8(chunk).unwrap());
            }
            assert_eq!(text, format!("{}\r\nnext\r\n", "a".repeat(at)), "ending {end:?}");
        }
    }

    #[tokio::test]
    async fn piped_error_lines_are_colored_red() {
        let (tx, mut rx) = mpsc::channel(OUTPUT_QUEUE);
        pump_piped(&b"oops\n"[..], true, tx).await;
        let chunk = String::from_utf8(rx.recv().await.unwrap()).unwrap();
        assert_eq!(chunk, "\x1b[31moops\x1b[0m\r\n");
    }

    #[test]
    fn a_character_split_between_chunks_is_kept_whole() {
        let mut carry = Vec::new();
        let bytes = "a✓b".as_bytes();
        // ✓ is three bytes, split after its first.
        assert_eq!(decode_chunk(&mut carry, &bytes[..2]), "a");
        assert_eq!(decode_chunk(&mut carry, &bytes[2..]), "✓b");
        assert!(carry.is_empty());
    }

    #[test]
    fn invalid_bytes_become_replacement_characters_without_stopping_output() {
        let mut carry = Vec::new();
        assert_eq!(
            decode_chunk(&mut carry, b"x\xFFy\xFE"),
            "x\u{FFFD}y\u{FFFD}"
        );
        assert!(carry.is_empty());
    }

    #[tokio::test]
    async fn output_is_batched_and_an_unfinished_character_is_flushed_at_the_end() {
        let (tx, rx) = mpsc::channel(OUTPUT_QUEUE);
        tx.try_send(b"one ".to_vec()).unwrap();
        tx.try_send(b"two".to_vec()).unwrap();
        tx.try_send(vec![0xE2, 0x9C]).unwrap();
        drop(tx);
        let emitted = std::sync::Mutex::new(Vec::new());
        batch_output(rx, |text| emitted.lock().unwrap().push(text)).await;
        assert_eq!(emitted.into_inner().unwrap(), ["one two", "\u{FFFD}"]);
    }

    /// Many short reads already waiting go out as one batch, not one batch for each few hundred of them with a wait
    /// between (a script's many short lines were sent on far slower than it printed them, the rest kept in memory).
    #[tokio::test]
    async fn many_short_reads_already_waiting_go_out_as_one_batch() {
        let (tx, rx) = mpsc::channel(10 * OUTPUT_BATCH_LIMIT);
        for n in 0..10 * OUTPUT_BATCH_LIMIT {
            tx.try_send(format!("{n}\r\n").into_bytes()).unwrap();
        }
        drop(tx);
        let emitted = std::sync::Mutex::new(Vec::new());
        batch_output(rx, |text| emitted.lock().unwrap().push(text)).await;
        let emitted = emitted.into_inner().unwrap();
        assert_eq!(emitted.len(), 1, "one batch");
        assert_eq!(emitted[0].lines().count(), 10 * OUTPUT_BATCH_LIMIT);
        assert!(emitted[0].ends_with(&format!("{}\r\n", 10 * OUTPUT_BATCH_LIMIT - 1)));
    }

    /// A batch holds only so much: more waiting than that goes out in the next.
    #[tokio::test]
    async fn a_batch_holds_only_so_much_of_what_waits() {
        let (tx, rx) = mpsc::channel(OUTPUT_QUEUE);
        let chunk = vec![b'x'; OUTPUT_READ_SIZE];
        let chunks = 2 * OUTPUT_BATCH_LIMIT + OUTPUT_BATCH_BYTES / OUTPUT_READ_SIZE;
        for _ in 0..chunks {
            tx.try_send(chunk.clone()).unwrap();
        }
        drop(tx);
        let emitted = std::sync::Mutex::new(Vec::new());
        batch_output(rx, |text| emitted.lock().unwrap().push(text.len())).await;
        let emitted = emitted.into_inner().unwrap();
        assert!(emitted.len() > 1, "{emitted:?}");
        assert_eq!(emitted.iter().sum::<usize>(), chunks * OUTPUT_READ_SIZE, "nothing lost");
        assert!(emitted.iter().all(|size| *size <= OUTPUT_BATCH_LIMIT * OUTPUT_READ_SIZE + OUTPUT_BATCH_BYTES), "{emitted:?}");
    }

    /// A script printing faster than its output is sent on waits to print, as in any terminal: its lines wait in a
    /// queue of a set length, never in memory without end.
    #[tokio::test]
    async fn a_piped_script_waits_while_its_output_queue_is_full() {
        let (tx, mut rx) = mpsc::channel(2);
        let input = b"one\ntwo\nthree\nfour\n";
        let mut pump = Box::pin(pump_piped(&input[..], false, tx));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(std::future::Future::poll(pump.as_mut(), &mut context).is_pending(), "it waits with two lines queued");
        assert_eq!(rx.len(), 2);
        let reading = tokio::spawn(async move {
            let mut text = String::new();
            while let Some(chunk) = rx.recv().await {
                text.push_str(&String::from_utf8(chunk).unwrap());
            }
            text
        });
        pump.await;
        assert_eq!(reading.await.unwrap(), "one\r\ntwo\r\nthree\r\nfour\r\n");
    }

    #[test]
    fn terminal_size_falls_back_to_a_default() {
        let size = pty_size(None, Some(0));
        assert_eq!((size.cols, size.rows), (DEFAULT_COLUMNS, DEFAULT_ROWS));
        let size = pty_size(Some(200), Some(50));
        assert_eq!((size.cols, size.rows), (200, 50));
    }

    use crate::os::{Call, Played};
    use crate::services::runs::{RunInfo, Runs};

    /// An install that never ends (a password asked on a terminal nobody sees) is ended at its limit instead of
    /// holding a runtime thread forever, which the app's runtime waits for as it closes.
    #[test]
    fn an_install_that_never_ends_is_stopped_at_its_limit() {
        let played = Played::new();
        let shell = if cfg!(windows) { "cmd" } else { "sh" };
        played.program(shell, |call| {
            call.wait_until_ended();
            0
        });
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let installing = played.clone();
        std::thread::spawn(move || {
            let _ = done_tx.send(install_with(&installing, "yay -S powershell-bin", Duration::from_millis(50)));
        });
        let ended = done_rx
            .recv_timeout(Duration::from_secs(60))
            .expect("the install was never stopped");
        assert!(ended.unwrap_err().contains("stopped"));
        // (So what the install started is ended with it)
        assert!(played.calls_of(shell)[0].spec.tree, "run as a tree");
    }

    /// An app on a played computer whose PowerShell plays `pwsh`, and a project folder to run in.
    fn played_app(
        pwsh: impl Fn(Call) -> i32 + Send + Sync + 'static,
    ) -> (AppCtx, Played, RunTarget, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let played = crate::os::play(&app);
        played.pwsh(pwsh);
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let target = RunTarget {
            project_id: String::from("p"),
            project_path: project.to_string_lossy().into_owned(),
            project_name: String::from("Project"),
        };
        (app, played, target, dir)
    }

    fn request(script: &str) -> RunRequest {
        RunRequest {
            terminal_id: String::from("build"),
            script_content: script.into(),
            args: vec![String::from("-Fast")],
            in_separate_window: false,
            is_page_script: false,
            display_script: None,
            cols: Some(100),
            rows: Some(20),
            content_only: true,
            language: Default::default(),
        }
    }

    /// Starts `script` and waits for it to end: its run, as it ended, and everything it wrote.
    async fn run_to_end(app: &AppCtx, target: &RunTarget, script: &str) -> (RunInfo, String) {
        let started = runs::start_now(app, target, &request(script)).await.unwrap();
        ended(app, target, &started).await
    }

    async fn ended(app: &AppCtx, target: &RunTarget, started: &RunInfo) -> (RunInfo, String) {
        let waiting = app
            .state::<Runs>()
            .lock()
            .unwrap()
            .wait(&target.project_id, &started.id, started.run);
        let info = waiting.await.unwrap();
        let output = runs::get_run_output(
            app.state(),
            app.state(),
            started.id.clone(),
            Some(target.project_id.clone()),
            None,
            None,
        )
        .unwrap()
        .map(|output| output.data)
        .unwrap_or_default();
        (info, output)
    }

    /// A script in a terminal is told it's Task Proxy's terminal (xterm-256color, truecolor) even when the user's
    /// session says another terminal: PowerShell given `TERM=xterm` writes DarkGray as black (2026-12-07: Publish's
    /// grey lines drew black on the terminal's dark background).
    #[tokio::test]
    async fn a_script_in_a_terminal_is_told_its_task_proxys_terminal_whatever_the_session_says() {
        let (app, played, target, _dir) = played_app(|mut call| {
            let told = format!("{} {}\r\n", call.var("TERM").unwrap_or_default(), call.var("COLORTERM").unwrap_or_default());
            call.print(&told);
            0
        });
        played.set_session_var("TERM", "xterm");
        played.set_session_var("COLORTERM", "");
        let (info, output) = run_to_end(&app, &target, "Write-Host x -ForegroundColor DarkGray").await;
        assert!(info.interactive);
        assert!(output.contains("xterm-256color truecolor"), "{output:?}");
    }

    #[tokio::test]
    async fn a_script_runs_in_powershell_in_a_terminal_and_its_colors_arrive_unchanged() {
        let (app, played, target, _dir) = played_app(|mut call| {
            let script = fs::read_to_string(call.arg_after("-File").unwrap()).unwrap();
            let tty = if call.size().is_some() { "tty" } else { "piped" };
            let text = format!(
                "{} {} {} {}\r\n",
                script.trim(),
                tty,
                call.var("TERM").unwrap_or_default(),
                call.var("COLORTERM").unwrap_or_default()
            );
            call.print(&text);
            call.print("\x1b[32mgreen\x1b[0m\r\x1b[1A");
            0
        });
        played.set_session_var("TOOL_HOME", "/opt/tool");
        let (info, output) = run_to_end(&app, &target, "Write-Output 'hi'").await;
        assert_eq!(info.exit_code, Some(0));
        assert!(info.interactive);
        assert!(
            output.contains("Write-Output 'hi' tty xterm-256color truecolor"),
            "{output:?}"
        );
        assert!(output.contains("\x1b[32mgreen\x1b[0m\r\x1b[1A"), "{output:?}");
        let call = played
            .calls_of("pwsh")
            .into_iter()
            .find(|call| call.terminal)
            .unwrap();
        let file = call.args[call.args.iter().position(|a| a == "-File").unwrap() + 1].clone();
        assert_eq!(
            call.args,
            ["-ExecutionPolicy", "Bypass", "-NoProfile", "-File", file.as_str(), "-Fast"]
        );
        assert_eq!(call.cwd.as_deref(), Some(Path::new(&target.project_path)));
        assert_eq!(
            call.var("TOOL_HOME"),
            Some("/opt/tool"),
            "the user's environment as a new session has it"
        );
        assert!(!Path::new(&file).exists(), "the script's temp file is removed");
    }

    #[tokio::test]
    async fn a_terminal_script_reads_typed_input_is_told_its_size_and_reports_its_exit_code() {
        let (app, played, target, _dir) = played_app(|mut call| {
            let answer = call.read_line().unwrap_or_default();
            call.print(&format!("got {answer}\r\n"));
            3
        });
        let started = runs::start_now(&app, &target, &request("Read-Host")).await.unwrap();
        let manager = app.state::<TerminalManager>();
        let key = script_key(&target.project_id, &started.id);
        // (Resized while it waits for its input, so it's still running)
        let control = running_pty(&manager.processes, &key).await.unwrap();
        control
            .master
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .resize(pty_size(Some(150), Some(40)))
            .unwrap();
        send_input(&manager.processes, &key, String::from("yes\r"))
            .await
            .unwrap();
        let (info, output) = ended(&app, &target, &started).await;
        assert_eq!(info.exit_code, Some(3));
        assert!(output.contains("got yes"), "{output:?}");
        assert_eq!(
            played.sizes_of(played.calls_of("pwsh").last().unwrap().pid),
            [TerminalSize { cols: 100, rows: 20 }, TerminalSize { cols: 150, rows: 40 }]
        );
    }

    #[tokio::test]
    async fn programs_a_terminal_script_starts_keep_running_after_it_finishes() {
        let (child_tx, child_rx) = std::sync::mpsc::channel();
        let child_tx = Mutex::new(child_tx);
        let (app, played, target, _dir) = played_app(move |call| {
            let _ = child_tx.lock().unwrap().send(call.start_child());
            0
        });
        let (info, _) = run_to_end(&app, &target, "Start-Process server").await;
        assert_eq!(info.exit_code, Some(0));
        assert!(played.is_running(child_rx.recv().unwrap()));
    }

    #[tokio::test]
    async fn stopping_a_terminal_script_also_stops_its_children() {
        let (child_tx, child_rx) = std::sync::mpsc::channel();
        let child_tx = Mutex::new(child_tx);
        let (app, played, target, _dir) = played_app(move |call| {
            let _ = child_tx.lock().unwrap().send(call.start_child());
            call.wait_until_ended();
            0
        });
        let started = runs::start_now(&app, &target, &request("npm run dev")).await.unwrap();
        let child = child_rx.recv().unwrap();
        assert!(played.is_running(child));
        let key = script_key(&target.project_id, &started.id);
        assert!(force_stop(&app.state::<TerminalManager>().processes, &key, started.run).await);
        let (info, _) = ended(&app, &target, &started).await;
        assert_eq!(info.exit_code, None);
        assert!(!played.is_running(child));
    }

    #[tokio::test]
    async fn without_a_terminal_a_script_runs_piped_with_errors_in_red_and_stopping_it_stops_its_children() {
        let (child_tx, child_rx) = std::sync::mpsc::channel();
        let child_tx = Mutex::new(child_tx);
        let (app, played, target, _dir) = played_app(move |mut call| {
            call.print("out\n");
            call.eprint("oops\n");
            if call.args.contains(&String::from("-NonInteractive")) {
                let _ = child_tx.lock().unwrap().send(call.start_child());
                call.wait_until_ended();
            }
            0
        });
        played.without_terminals();
        let started = runs::start_now(&app, &target, &request("dev")).await.unwrap();
        assert!(!started.interactive);
        let child = child_rx.recv().unwrap();
        let key = script_key(&target.project_id, &started.id);
        assert!(
            send_input(&app.state::<TerminalManager>().processes, &key, String::from("x"))
                .await
                .unwrap_err()
                .contains("cannot take input")
        );
        assert!(force_stop(&app.state::<TerminalManager>().processes, &key, started.run).await);
        let (info, output) = ended(&app, &target, &started).await;
        assert_eq!(info.exit_code, None);
        assert!(!played.is_running(child), "its process group was ended");
        assert!(output.contains("out\r\n"), "{output:?}");
        assert!(output.contains("\x1b[31moops\x1b[0m\r\n"), "{output:?}");
    }

    /// `-NonInteractive` is PowerShell's own, so it comes before `-File`: after it, PowerShell handed it to the script
    /// as one of its parameters, and a prompt in a piped script waited forever.
    #[tokio::test]
    async fn without_a_terminal_powershell_itself_is_told_nothing_can_answer_a_prompt() {
        let (app, played, target, _dir) = played_app(|_| 0);
        played.without_terminals();
        let (info, _) = run_to_end(&app, &target, "Read-Host").await;
        assert!(!info.interactive);
        let call = played.calls_of("pwsh").into_iter().find(|call| call.args.contains(&String::from("-File"))).unwrap();
        let file = call.arg_after("-File").unwrap().to_string();
        assert_eq!(call.args, ["-NonInteractive", "-ExecutionPolicy", "Bypass", "-NoProfile", "-File", file.as_str(), "-Fast"]);
    }

    /// A test that fails (here, its runtime dropped) while a played script still runs ends, rather than waiting on
    /// the script forever: the runtime's drop waited for the thread waiting on the script, so a failing test hung.
    #[test]
    fn a_runtime_dropped_while_a_played_script_runs_ends() {
        let (dropped_tx, dropped_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let (started_tx, started_rx) = std::sync::mpsc::channel();
            let started_tx = Mutex::new(started_tx);
            let (app, _played, target, dir) = played_app(move |call| {
                let _ = started_tx.lock().unwrap().send(());
                call.wait_until_ended();
                0
            });
            runtime.block_on(async {
                runs::start_now(&app, &target, &request("npm run dev")).await.unwrap();
                // (The run's own task starts waiting on the script once this one lets it run)
                while started_rx.try_recv().is_err() {
                    tokio::task::yield_now().await;
                }
                for _ in 0..20 {
                    tokio::task::yield_now().await;
                }
            });
            drop(runtime);
            drop((app, dir));
            let _ = dropped_tx.send(());
        });
        assert!(
            dropped_rx.recv_timeout(Duration::from_secs(60)).is_ok(),
            "the runtime never finished dropping while the played script ran"
        );
    }

    /// A computer with no programs, as the played one has none, for Proxy Terminal run in a test.
    struct NoPrograms;

    impl proxsh::system::System for NoPrograms {
        fn find(&self, _: &str, _: &str, _: &Path) -> Option<String> {
            None
        }

        fn run(&self, _: &proxsh::system::Spawn, _: proxsh::system::Input, _: proxsh::system::Output, _: proxsh::system::Output) -> io::Result<i32> {
            Err(io::Error::other("no programs"))
        }

        fn start(&self, _: &proxsh::system::Spawn, _: bool, _: proxsh::system::StartIo) -> io::Result<Box<dyn proxsh::system::Running>> {
            Err(io::Error::other("no programs"))
        }

        fn affinity(&self, _: u32) -> io::Result<u64> {
            Err(io::Error::other("no processes"))
        }

        fn set_affinity(&self, _: u32, _: u64) -> io::Result<()> {
            Err(io::Error::other("no processes"))
        }

        // (A clock that never moves, in UTC: a test never reads this computer's)
        fn now_ms(&self) -> i64 {
            0
        }

        fn local_offset(&self, _: i64) -> i32 {
            0
        }

        fn pid(&self) -> u32 {
            1
        }

        fn processes(&self) -> io::Result<Vec<proxsh::system::ProcessInfo>> {
            Ok(Vec::new())
        }

        fn stop(&self, pid: u32) -> io::Result<()> {
            Err(io::Error::other(format!("no process {pid}")))
        }

        fn listeners(&self) -> io::Result<Vec<proxsh::system::Listener>> {
            Ok(Vec::new())
        }

        fn addresses(&self) -> io::Result<Vec<proxsh::system::NetAddress>> {
            Ok(Vec::new())
        }
    }

    /// Plays Task Proxy's own program as the real one runs with `--proxy-terminal`: Proxy Terminal, here in the test.
    fn play_proxy_terminal(played: &Played) {
        played.program(crate::os::played::OWN_PROGRAM, |call| {
            let args = call.args.clone();
            let out = proxsh::system::SharedWriter::new(call.stdout);
            let config = proxsh::Config {
                system: Arc::new(NoPrograms),
                env: call.env.clone(),
                cwd: call.cwd.clone().unwrap_or_default(),
                stdout: proxsh::Term::Writer(out.clone()),
                stderr: proxsh::Term::Writer(out),
                stdin: false,
                color: false,
            };
            assert_eq!(args.first().map(String::as_str), Some(script_shell::PROXY_TERMINAL_ARG));
            proxsh::cli::run(proxsh::cli::action(&args), config)
        });
    }

    fn choose_shell(app: &AppCtx, choice: &str) {
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.insert(script_shell::SETTINGS_KEY.into(), serde_json::json!(choice));
    }

    /// Without PowerShell, a script runs with Proxy Terminal (Task Proxy's own program), translated, with its
    /// parameters, and Terminals is told so.
    #[tokio::test]
    async fn without_powershell_a_script_runs_with_proxy_terminal() {
        let (app, _, target, _dir) = played_app(|_| 0);
        let bare = crate::os::play(&app);
        play_proxy_terminal(&bare);
        let script = "param([switch]$Fast)\n$items = @('a', 'b') | ForEach-Object { $_.ToUpper() }\nWrite-Host \"fast=$Fast $($items -join ',')\"\nexit 3";
        let (info, output) = run_to_end(&app, &target, script).await;
        assert_eq!(info.shell, "Proxy Terminal");
        assert_eq!(info.exit_code, Some(3));
        assert!(output.contains("fast=True A,B"), "{output:?}");
        let call = bare.calls_of(crate::os::played::OWN_PROGRAM).pop().unwrap();
        assert_eq!(call.args[..3], ["--proxy-terminal", "-ExecutionPolicy", "Bypass"]);
        assert_eq!(call.args.last().map(String::as_str), Some("-Fast"));
        assert!(bare.calls_of("pwsh").is_empty());
    }

    /// Without PowerShell, a script Proxy Terminal can't translate says what it can't, and nothing starts.
    #[tokio::test]
    async fn without_powershell_a_script_proxy_terminal_cant_translate_says_what_it_cant() {
        let (app, _, target, _dir) = played_app(|_| 0);
        let bare = crate::os::play(&app);
        play_proxy_terminal(&bare);
        let refused = runs::start_now(&app, &target, &request("Write-Host 'a'\nGet-AzVM")).await.unwrap_err();
        assert_eq!(refused, "PowerShell isn't installed, and Proxy Terminal can't run this script: line 2: the cmdlet Get-AzVM isn't translated");
        assert!(bare.calls_of(crate::os::played::OWN_PROGRAM).is_empty());
    }

    /// With Proxy Terminal chosen, it runs every script, saying in the terminal what it can't translate (and running that
    /// with PowerShell itself, which the one played here doesn't find: 2026-12-15, nothing said so); with PowerShell chosen, PowerShell runs everything.
    #[tokio::test]
    async fn the_shell_chosen_in_settings_runs_the_script() {
        let (app, played, target, _dir) = played_app(|mut call| {
            call.print("from pwsh\r\n");
            0
        });
        play_proxy_terminal(&played);
        choose_shell(&app, "proxy");
        let (info, output) = run_to_end(&app, &target, "Write-Host 'from proxy'").await;
        assert_eq!((info.shell.as_str(), output.contains("from proxy")), ("Proxy Terminal", true), "{output:?}");
        let (info, output) = run_to_end(&app, &target, "Get-AzVM | Out-Null").await;
        let said = output.contains("Get-AzVM isn't translated") && output.contains("pwsh isn't available to run it instead");
        assert_eq!((info.shell.as_str(), said), ("Proxy Terminal", true), "{output:?}");
        choose_shell(&app, "pwsh");
        let (info, _) = run_to_end(&app, &target, "Write-Host 'x'").await;
        assert_eq!(info.shell, "PowerShell");
    }

    /// A page's ` ```proxsh ` block always runs with Proxy Terminal, from a `.proxsh` file it reads as its own language
    /// (never translated, never PowerShell, even with PowerShell installed and chosen in Settings), in the project's
    /// folder, and Terminals is told so.
    #[tokio::test]
    async fn a_proxsh_block_runs_with_proxy_terminal_from_a_proxsh_file_whatever_settings_chose() {
        let (app, played, target, _dir) = played_app(|mut call| {
            call.print("from pwsh\r\n");
            0
        });
        play_proxy_terminal(&played);
        choose_shell(&app, "pwsh");
        let request = RunRequest {
            args: Vec::new(),
            language: ScriptLanguage::Proxy,
            ..request("let n = 2\nlet items = [1, 2, 3]\necho \"n=$n items=$($items | count)\"\nexit 4")
        };
        let started = runs::start_now(&app, &target, &request).await.unwrap();
        let (info, output) = ended(&app, &target, &started).await;
        assert_eq!((info.shell.as_str(), info.exit_code), ("Proxy Terminal", Some(4)));
        assert!(output.contains("n=2 items=3"), "{output:?}");
        assert!(!output.contains("from pwsh"), "{output:?}");
        let call = played.calls_of(crate::os::played::OWN_PROGRAM).pop().unwrap();
        assert_eq!(call.args.first().map(String::as_str), Some(script_shell::PROXY_TERMINAL_ARG));
        assert!(call.arg_after("-File").is_some_and(|file| file.ends_with(".proxsh")), "{:?}", call.args);
        assert_eq!(call.cwd.as_deref(), Some(Path::new(&target.project_path)));
        assert!(played.calls_of("pwsh").iter().all(|call| call.arg_after("-File").is_none()), "PowerShell never ran it");
    }

    /// A script gets the project's variables marked as environment variables, with their values, over the user's
    /// own; one with no value isn't set.
    #[tokio::test]
    async fn a_script_gets_the_projects_marked_variables() {
        let (app, played, target, _dir) = played_app(|_| 0);
        played.set_session_var("GH_PAT", "the computer's");
        crate::services::project_env::tests::trusted_project(
            &app,
            Path::new(&target.project_path),
            &["GH_USER|text|", "GH_PAT|secret|", "UNSET|text|"],
            &[("GH_USER", serde_json::json!("erik")), ("GH_PAT", serde_json::json!("ghp_1"))],
        );
        run_to_end(&app, &target, "Write-Host 'x'").await;
        let call = played.calls_of("pwsh").into_iter().rfind(|call| call.arg_after("-File").is_some()).unwrap();
        assert_eq!((call.var("GH_USER"), call.var("GH_PAT"), call.var("UNSET")), (Some("erik"), Some("ghp_1"), None));
    }

    #[test]
    fn script_keys_are_separate_per_project() {
        assert_ne!(script_key("a", "build.ps1"), script_key("b", "build.ps1"));
        assert!(script_key("a", "build.ps1").starts_with(&script_key("a", "")));
    }

    #[test]
    fn line_endings_are_removed() {
        assert_eq!(decode_line(b"a\r\n"), "a");
        assert_eq!(decode_line(b"a\n"), "a");
        assert_eq!(decode_line(b"a"), "a");
        assert_eq!(decode_line(b"\n"), "");
    }

    #[test]
    fn a_temp_script_is_removed_when_its_guard_ends() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.ps1");
        write_private_file(&path, "secret").unwrap();
        drop(TempFileCleanup(path.clone()));
        assert!(!path.exists());
    }

    #[test]
    fn an_existing_temp_script_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.ps1");
        write_private_file(&path, "first").unwrap();
        assert!(write_private_file(&path, "second").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "first");
    }

    #[tokio::test]
    async fn shutting_down_stops_scripts_and_empties_the_list() {
        let processes: ProcessMap = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
        let (kill_tx, kill_rx) = oneshot::channel::<()>();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        let handle = tokio::spawn(async move {
            let _ = kill_rx.await;
            let _ = done_tx.send(());
        });
        processes.lock().await.insert(
            script_key("a", "b"),
            RunningScript {
                run: 1,
                kill: Some(kill_tx),
                handle,
                pty: None,
            },
        );
        shutdown(processes.clone()).await;
        assert!(done_rx.await.is_ok());
        assert!(processes.lock().await.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn temp_scripts_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.ps1");
        write_private_file(&path, "secret").unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    const PACKAGE_TOOLS: [&str; 7] = ["winget", "brew", "yay", "paru", "pacman", "apt-get", "dnf"];

    #[test]
    fn install_info_always_has_instructions_and_a_command_only_when_it_can_install() {
        let mut machines: Vec<Vec<&str>> = vec![vec![]];
        machines.extend(PACKAGE_TOOLS.iter().map(|tool| vec![*tool]));
        machines.push(PACKAGE_TOOLS.to_vec());
        for tools in machines {
            let (can_install, command, instructions) = install_info(|cmd| tools.contains(&cmd));
            assert!(!instructions.is_empty(), "no instructions with {:?}", tools);
            assert_eq!(can_install, !command.is_empty(), "with {:?}", tools);
            if can_install {
                assert!(
                    instructions.contains("Install PowerShell"),
                    "with {:?}",
                    tools
                );
            }
        }
    }

    #[test]
    fn with_no_package_tools_powershell_is_installed_by_hand() {
        let (can_install, command, _) = install_info(|_| false);
        assert!(!can_install);
        assert!(command.is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn on_linux_an_aur_helper_installs_powershell_and_yay_is_preferred() {
        let (can_install, command, _) = install_info(|cmd| cmd == "yay" || cmd == "paru");
        assert!(can_install);
        assert_eq!(command, "yay -S powershell-bin --noconfirm");
        let (can_install, command, _) = install_info(|cmd| cmd == "paru");
        assert!(can_install);
        assert!(command.starts_with("paru "));
        let (can_install, _, instructions) = install_info(|cmd| cmd == "pacman");
        assert!(!can_install);
        assert!(instructions.contains("AUR helper"));
        let (can_install, _, instructions) = install_info(|cmd| cmd == "apt-get");
        assert!(!can_install);
        assert!(instructions.contains("apt-get install -y powershell"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn on_windows_winget_installs_powershell() {
        assert!(install_info(|cmd| cmd == "winget").0);
        assert!(!install_info(|_| false).0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn on_macos_homebrew_installs_powershell() {
        assert!(install_info(|cmd| cmd == "brew").0);
        assert!(!install_info(|_| false).0);
    }
}
