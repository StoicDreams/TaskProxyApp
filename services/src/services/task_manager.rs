//! The Task Manager: the user's own processes on Linux, macOS, and Windows, with which ones run from a terminal,
//! which outlived what started them, the ports they listen on, and the project folder they run in, so a process
//! left behind by a terminal or editor can be found and stopped.
//!
//! It costs nothing until the drawer opens: the process list is kept only while it is open, and dropped when it
//! closes. Each refresh reads only what changes (CPU, memory, status), and names, commands, and folders once per
//! process. Ports take longer to read, so they are read at most every few seconds.
use crate::os::{Os, ProcessRecord, ProcessSnapshot, Processes};
use crate::prelude::*;
use std::collections::HashSet;
use std::time::Instant;
use sysinfo::{
    MemoryRefreshKind, Pid, ProcessRefreshKind, ProcessesToUpdate, Signal, System, UpdateKind,
};

/// Shells, by name without `.exe`. A process started from one of these was started from a terminal.
const SHELLS: [&str; 16] = [
    "bash",
    "zsh",
    "fish",
    "sh",
    "dash",
    "ash",
    "ksh",
    "mksh",
    "tcsh",
    "csh",
    "nu",
    "elvish",
    "xonsh",
    "pwsh",
    "powershell",
    "cmd",
];
/// Reading ports looks at every process's open sockets, so a list this recent is reused.
const PORTS_MAX_AGE: Duration = Duration::from_secs(5);
/// Commands can be very long, such as a compiler's, and the list only needs to show and search them.
const COMMAND_LIMIT: usize = 4000;

/// The Task Manager's state while its drawer is open, and a made-up list shown in place of the computer's
/// (`show_processes`, for recordings: never set in the app).
#[derive(Default, Clone)]
pub(crate) struct TaskManagerState(
    Arc<Mutex<Option<Box<dyn Processes>>>>,
    Arc<Mutex<Option<ProcessList>>>,
);

/// This computer's processes, read with sysinfo, and the ports they listen on with listeners (`Os::processes`).
pub(crate) struct SystemProcesses {
    system: System,
    ports: HashMap<u32, Vec<u16>>,
    ports_at: Option<Instant>,
}

impl SystemProcesses {
    pub(crate) fn read() -> Result<Self, String> {
        let mut system =
            System::new().map_err(|err| format!("The process list cannot be read: {}", err))?;
        refresh(&mut system);
        // CPU use is measured between two readings, so the first list already has it.
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
        Ok(Self {
            system,
            ports: HashMap::new(),
            ports_at: None,
        })
    }

    fn refresh_ports(&mut self) {
        if self.ports_at.is_some_and(|at| at.elapsed() < PORTS_MAX_AGE) {
            return;
        }
        self.ports.clear();
        if let Ok(listeners) = listeners::get_all() {
            for listener in listeners {
                if listener.protocol != listeners::Protocol::TCP
                    || listener.state != listeners::SocketState::Listen
                {
                    continue;
                }
                let ports = self.ports.entry(listener.process.pid).or_default();
                let port = listener.socket.port();
                if !ports.contains(&port) {
                    ports.push(port);
                }
            }
        }
        self.ports
            .values_mut()
            .for_each(|ports| ports.sort_unstable());
        self.ports_at = Some(Instant::now());
    }
}

impl Processes for SystemProcesses {
    fn refresh(&mut self, ports: bool) -> ProcessSnapshot {
        refresh(&mut self.system);
        if ports {
            self.refresh_ports();
        }
        let system = &self.system;
        ProcessSnapshot {
            processes: system
                .processes()
                .iter()
                .map(|(pid, process)| ProcessRecord {
                    pid: pid.as_u32(),
                    parent: process.parent().map(Pid::as_u32),
                    session: process.session_id().map(Pid::as_u32),
                    name: process.name().to_string_lossy().into_owned(),
                    cmd: process.cmd().to_vec(),
                    exe: process
                        .exe()
                        .map(|path| path.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    cwd: process
                        .cwd()
                        .map(|path| path.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    started: process.start_time(),
                    cpu: process.cpu_usage(),
                    memory: process.memory(),
                    status: process.status().to_string(),
                    user: process.user_id().map(|user| user.to_string()),
                })
                .collect(),
            cpu_count: system.cpus().len(),
            cpu: system.global_cpu_usage(),
            memory_total: system.total_memory(),
            memory_used: system.used_memory(),
            me: std::process::id(),
            ports: if ports { self.ports.clone() } else { HashMap::new() },
        }
    }

    fn stop(&mut self, pid: u32, force: bool) -> bool {
        let Some(process) = self.system.process(Pid::from_u32(pid)) else {
            return false;
        };
        if force {
            process.kill()
        } else {
            match process.kill_with(Signal::Term) {
                Some(done) => done,
                None => ask_to_close(pid),
            }
        }
    }
}

/// Reads what changes for every process, and what does not only for processes new since the last reading.
fn refresh(system: &mut System) {
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .without_tasks()
            .with_cpu()
            .with_memory()
            .with_user(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cwd(UpdateKind::OnlyIfNotSet),
    );
    system.refresh_cpu_usage();
    system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
}

/// One process as the Task Manager shows it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProcessInfo {
    pid: u32,
    /// None when it has no parent, or its parent has exited.
    parent: Option<u32>,
    name: String,
    command: String,
    exe: String,
    folder: String,
    /// Seconds since 1970, which with the pid names this process and no later one given the same pid.
    started: u64,
    /// Percent of the whole machine, so every process together comes to at most 100.
    cpu: f32,
    memory: u64,
    status: String,
    ports: Vec<u16>,
    /// Started from a shell, as in a terminal or an editor's terminal.
    terminal: bool,
    /// Outlived the process that started it, and was handed to the system.
    orphan: bool,
    /// Task Proxy itself, or started by it, such as a script.
    task_proxy: bool,
    /// The saved project whose folder it runs in.
    project: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProcessList {
    processes: Vec<ProcessInfo>,
    cpu_count: usize,
    /// The whole machine's CPU use, in percent.
    cpu: f32,
    memory_total: u64,
    memory_used: u64,
    /// Whether `ports` were read, which only happens when asked for.
    ports_read: bool,
}

/// What the classification needs of a process, apart from sysinfo so it can be tested.
#[derive(Clone, Debug)]
struct Node {
    parent: Option<u32>,
    session: Option<u32>,
    name: String,
    started: u64,
}

type Tree = HashMap<u32, Node>;

/// A process's name without `.exe` or a login shell's leading `-`, in lower case.
fn plain_name(name: &str) -> String {
    let name = name.trim_start_matches('-').to_lowercase();
    name.strip_suffix(".exe")
        .map(str::to_string)
        .unwrap_or(name)
}

fn is_shell(name: &str) -> bool {
    SHELLS.contains(&plain_name(name).as_str())
}

/// The parent, unless it has exited. A parent that started after its child is another process given the same pid.
fn live_parent(tree: &Tree, pid: u32) -> Option<u32> {
    let node = tree.get(&pid)?;
    let parent = node.parent?;
    let found = tree.get(&parent)?;
    (parent != pid && found.started <= node.started).then_some(parent)
}

/// The process's parent, its parent, and so on.
fn ancestors(tree: &Tree, pid: u32) -> Vec<u32> {
    let mut found = Vec::new();
    let mut at = pid;
    while let Some(parent) = live_parent(tree, at) {
        if found.contains(&parent) || parent == pid {
            break;
        }
        found.push(parent);
        at = parent;
    }
    found
}

/// Whether the process belongs to a terminal's session: its leader is a shell, or has exited, as when a terminal
/// is closed. Unix only, since Windows has no sessions.
fn in_terminal_session(tree: &Tree, pid: u32) -> bool {
    let Some(session) = tree.get(&pid).and_then(|node| node.session) else {
        return false;
    };
    if session == pid || session == 0 {
        return false;
    }
    match tree.get(&session) {
        Some(leader) => is_shell(&leader.name),
        None => true,
    }
}

/// Whether a process was started from a terminal: a shell is among its parents, or it is in a terminal's session.
/// A shell itself counts only when another shell started it, so the terminal's own shells stay out.
fn from_terminal(tree: &Tree, pid: u32) -> bool {
    ancestors(tree, pid)
        .iter()
        .any(|parent| tree.get(parent).is_some_and(|node| is_shell(&node.name)))
        || in_terminal_session(tree, pid)
}

/// Whether a process outlived what started it. On Linux and macOS the system adopts it, so its parent is no longer
/// in its terminal's session. On Windows its parent has exited.
fn is_orphan(tree: &Tree, pid: u32) -> bool {
    if cfg!(windows) {
        return tree.get(&pid).is_some_and(|node| node.parent.is_some())
            && live_parent(tree, pid).is_none();
    }
    if !in_terminal_session(tree, pid) {
        return false;
    }
    let session = tree.get(&pid).and_then(|node| node.session);
    match live_parent(tree, pid) {
        Some(parent) => tree.get(&parent).and_then(|node| node.session) != session,
        None => true,
    }
}

/// The processes below this one, the deepest first, so stopping them in order never leaves one without its parent
/// for long. `skip` and anything below it are left out.
fn descendants(tree: &Tree, pid: u32, skip: &HashSet<u32>) -> Vec<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for &child in tree.keys() {
        if let Some(parent) = live_parent(tree, child) {
            children.entry(parent).or_default().push(child);
        }
    }
    let mut found = Vec::new();
    let mut seen = HashSet::from([pid]);
    fn visit(
        at: u32,
        children: &HashMap<u32, Vec<u32>>,
        skip: &HashSet<u32>,
        seen: &mut HashSet<u32>,
        found: &mut Vec<u32>,
    ) {
        for &child in children.get(&at).into_iter().flatten() {
            if skip.contains(&child) || !seen.insert(child) {
                continue;
            }
            visit(child, children, skip, seen, found);
            found.push(child);
        }
    }
    visit(pid, &children, skip, &mut seen, &mut found);
    found
}

/// The saved project a folder is in: the deepest one, when projects are inside each other.
fn project_for(folder: &str, projects: &[Project]) -> Option<String> {
    if folder.is_empty() {
        return None;
    }
    let normalize = |path: &str| path.replace('\\', "/").trim_end_matches('/').to_string();
    let folder = normalize(folder);
    projects
        .iter()
        .filter(|project| {
            let root = normalize(&project.path);
            !root.is_empty() && (folder == root || folder.starts_with(&format!("{}/", root)))
        })
        .max_by_key(|project| project.path.len())
        .map(|project| project.name.clone())
}

/// A command line as it would be typed, with arguments that hold spaces quoted, cut short when very long.
fn join_command(args: &[std::ffi::OsString]) -> String {
    let mut command = String::new();
    for arg in args {
        let arg = arg.to_string_lossy();
        if !command.is_empty() {
            command.push(' ');
        }
        if arg.is_empty() || arg.contains(char::is_whitespace) {
            command.push('"');
            command.push_str(&arg);
            command.push('"');
        } else {
            command.push_str(&arg);
        }
        if command.len() > COMMAND_LIMIT {
            let mut end = COMMAND_LIMIT;
            while !command.is_char_boundary(end) {
                end -= 1;
            }
            command.truncate(end);
            command.push('…');
            break;
        }
    }
    command
}

fn tree_of(snapshot: &ProcessSnapshot) -> Tree {
    snapshot
        .processes
        .iter()
        .map(|process| {
            (
                process.pid,
                Node {
                    parent: process.parent,
                    session: process.session,
                    name: process.name.clone(),
                    started: process.started,
                },
            )
        })
        .collect()
}

/// Task Proxy's own process, and the processes it runs in, which the Task Manager never stops.
fn protected(tree: &Tree, me: u32) -> (u32, HashSet<u32>) {
    let mut set: HashSet<u32> = ancestors(tree, me).into_iter().collect();
    set.insert(me);
    (me, set)
}

/// The user's own processes, the only ones listed or stopped.
fn current_user(snapshot: &ProcessSnapshot) -> Option<String> {
    snapshot
        .processes
        .iter()
        .find(|process| process.pid == snapshot.me)
        .and_then(|process| process.user.clone())
}

fn list(snapshot: &ProcessSnapshot, projects: &[Project], with_ports: bool) -> ProcessList {
    let tree = tree_of(snapshot);
    let user = current_user(snapshot);
    let (me, _) = protected(&tree, snapshot.me);
    let cpu_count = snapshot.cpu_count.max(1);
    let processes = snapshot
        .processes
        .iter()
        .filter(|process| user.is_none() || process.user == user)
        .map(|process| {
            let pid = process.pid;
            ProcessInfo {
                pid,
                parent: live_parent(&tree, pid),
                name: process.name.clone(),
                command: join_command(&process.cmd),
                exe: process.exe.clone(),
                project: project_for(&process.cwd, projects),
                folder: process.cwd.clone(),
                started: process.started,
                cpu: process.cpu / cpu_count as f32,
                memory: process.memory,
                status: process.status.clone(),
                ports: if with_ports {
                    snapshot.ports.get(&pid).cloned().unwrap_or_default()
                } else {
                    Vec::new()
                },
                terminal: from_terminal(&tree, pid),
                orphan: is_orphan(&tree, pid),
                task_proxy: pid == me || ancestors(&tree, pid).contains(&me),
            }
        })
        .collect();
    ProcessList {
        processes,
        cpu_count,
        cpu: snapshot.cpu,
        memory_total: snapshot.memory_total,
        memory_used: snapshot.memory_used,
        ports_read: with_ports,
    }
}

/// Lists the user's processes. Ports are read only when `ports` is set, since that takes longer.
pub(crate) async fn list_processes(
    os: Arc<dyn Os>,
    state: &TaskManagerState,
    projects: &SharedProjects,
    ports: bool,
) -> Result<ProcessList, String> {
    if let Some(shown) = state.1.lock().ok().and_then(|s| s.clone()) {
        return Ok(shown);
    }
    let known = projects
        .lock()
        .map_err(|err| format!("State failure: {}", err))?
        .clone();
    let state = state.clone();
    task::spawn_blocking(move || {
        let mut guard = state
            .0
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        if guard.is_none() {
            *guard = Some(os.processes()?);
        }
        let processes = guard.as_mut().ok_or("The process list cannot be read.")?;
        Ok(list(&processes.refresh(ports), &known, ports))
    })
    .await
    .map_err(|err| err.to_string())?
}

/// The Task Manager's list on this computer, for the end-to-end tests (`crate::e2e`).
#[cfg(feature = "e2e")]
pub(crate) async fn list_for_e2e(ports: bool) -> Result<Value, String> {
    let projects: SharedProjects = Default::default();
    let list = list_processes(crate::os::process(), &TaskManagerState::default(), &projects, ports).await?;
    serde_json::to_value(list).map_err(|err| err.to_string())
}

/// Stops a process from the Task Manager on this computer, for the end-to-end tests (`crate::e2e`).
#[cfg(feature = "e2e")]
pub(crate) async fn stop_for_e2e(pid: u32, started: u64, children: bool, force: bool) -> Result<String, String> {
    stop_process(crate::os::process(), &TaskManagerState::default(), pid, started, children, force).await
}

/// Shows `list` (the Task Manager's form) in this app's Task Manager in place of the computer's processes, which are
/// then stopped in it (see `shell_view::testing::show_processes`).
#[cfg(feature = "test-support")]
pub(crate) fn show_processes(state: &TaskManagerState, list: serde_json::Value) -> Result<(), String> {
    let list: ProcessList = serde_json::from_value(list).map_err(|err| err.to_string())?;
    *state.1.lock().map_err(|err| err.to_string())? = Some(list);
    Ok(())
}

/// Lets go of the process list when the Task Manager closes, so it costs nothing while closed.
pub(crate) fn close_task_manager(state: &TaskManagerState) -> Result<(), String> {
    state
        .0
        .lock()
        .map_err(|err| format!("State failure: {}", err))?
        .take();
    Ok(())
}

/// Stops a process, and with `children` everything it started, deepest first. `started` must match, so a process
/// that ended and whose pid was given to another is never stopped by mistake. Without `force` each is asked to
/// stop, as Ctrl+C or closing its window would: SIGTERM on Linux and macOS, and on Windows a request to close,
/// which a console program cannot take, so it must be forced. With `force` each is ended at once.
fn stop(
    processes: &mut dyn Processes,
    pid: u32,
    started: u64,
    children: bool,
    force: bool,
) -> Result<String, String> {
    let snapshot = processes.refresh(false);
    let tree = tree_of(&snapshot);
    let (_, protect) = protected(&tree, snapshot.me);
    let user = current_user(&snapshot);
    let find = |pid: u32| snapshot.processes.iter().find(|process| process.pid == pid);
    let process = find(pid)
        .filter(|process| process.started == started)
        .ok_or("That process has already ended.")?;
    if user.is_some() && process.user != user {
        return Err("Only your own processes can be stopped.".into());
    }
    if protect.contains(&pid) {
        return Err(
            "Task Proxy runs in that process, so it cannot stop it. Close Task Proxy instead."
                .into(),
        );
    }
    let name = process.name.clone();
    let mut targets = if children {
        descendants(&tree, pid, &protect)
    } else {
        Vec::new()
    };
    targets.retain(|child| find(*child).is_some_and(|process| user.is_none() || process.user == user));
    targets.push(pid);
    let mut failed = Vec::new();
    for target in &targets {
        if find(*target).is_none() {
            continue;
        }
        if !processes.stop(*target, force) {
            failed.push(*target);
        }
    }
    let others = targets.len() - 1;
    let what = match others {
        0 => format!("{} ({})", name, pid),
        1 => format!("{} ({}) and 1 process it started", name, pid),
        _ => format!("{} ({}) and {} processes it started", name, pid, others),
    };
    if failed.contains(&pid) || failed.len() == targets.len() {
        return Err(if force {
            format!("{} could not be closed.", what)
        } else if cfg!(windows) {
            format!(
                "{} did not accept a request to close, as console programs cannot. Use Force close.",
                what
            )
        } else {
            format!("{} could not be asked to stop. Use Force close.", what)
        });
    }
    let verb = if force { "Closed" } else { "Asked to stop" };
    if failed.is_empty() {
        Ok(format!("{} {}.", verb, what))
    } else {
        Ok(format!(
            "{} {}, except {} that could not be reached.",
            verb,
            what,
            failed.len()
        ))
    }
}

/// Asks a Windows process to close, as closing its window does.
#[cfg(windows)]
fn ask_to_close(pid: u32) -> bool {
    crate::os::ThisComputer::default()
        .run(
            &crate::os::Spec::new("taskkill").args(["/PID", &pid.to_string()]),
            Some(Duration::from_secs(10)),
        )
        .is_ok_and(|ran| ran.success())
}

#[cfg(not(windows))]
fn ask_to_close(_pid: u32) -> bool {
    false
}

pub(crate) async fn stop_process(
    os: Arc<dyn Os>,
    state: &TaskManagerState,
    pid: u32,
    started: u64,
    children: bool,
    force: bool,
) -> Result<String, String> {
    // (A made-up list's processes are stopped in it, never on the computer)
    if let Ok(mut shown) = state.1.lock()
        && let Some(list) = shown.as_mut()
    {
        list.processes.retain(|p| !(p.pid == pid && p.started == started) && !(children && p.parent == Some(pid)));
        let _ = force;
        return Ok(String::from("Stopped."));
    }
    let state = state.clone();
    task::spawn_blocking(move || {
        let mut guard = state
            .0
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        if guard.is_none() {
            *guard = Some(os.processes()?);
        }
        let processes = guard.as_mut().ok_or("The process list cannot be read.")?;
        stop(processes.as_mut(), pid, started, children, force)
    })
    .await
    .map_err(|err| err.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(parent: Option<u32>, session: Option<u32>, name: &str, started: u64) -> Node {
        Node {
            parent,
            session,
            name: name.into(),
            started,
        }
    }

    /// systemd (1), a user's service manager (100), an editor (200) with a terminal shell (300) running cargo (400),
    /// which started trunk (500). A daemon (600) started its own session.
    fn sample() -> Tree {
        HashMap::from([
            (1, node(None, Some(1), "systemd", 0)),
            (100, node(Some(1), Some(100), "systemd", 10)),
            (200, node(Some(100), Some(200), "zed", 20)),
            (300, node(Some(200), Some(300), "bash", 30)),
            (400, node(Some(300), Some(300), "cargo", 40)),
            (500, node(Some(400), Some(300), "trunk", 50)),
            (600, node(Some(100), Some(600), "pipewire", 15)),
        ])
    }

    #[test]
    fn processes_started_from_a_shell_are_from_a_terminal_and_the_shell_and_editor_are_not() {
        let tree = sample();
        assert!(from_terminal(&tree, 400));
        assert!(from_terminal(&tree, 500));
        assert!(!from_terminal(&tree, 300), "the terminal's own shell");
        assert!(!from_terminal(&tree, 200));
        assert!(!from_terminal(&tree, 600));
        assert!(
            is_shell("-bash")
                && is_shell("pwsh.exe")
                && is_shell("PowerShell.EXE")
                && !is_shell("bashful")
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn a_process_whose_parent_exited_is_an_orphan_still_from_its_terminal() {
        let mut tree = sample();
        assert!(!is_orphan(&tree, 500));
        // cargo exits, and the user's service manager adopts trunk, which keeps its terminal's session.
        tree.remove(&400);
        tree.get_mut(&500).unwrap().parent = Some(100);
        assert!(is_orphan(&tree, 500));
        assert!(
            from_terminal(&tree, 500),
            "its session is still the terminal's"
        );
        // The terminal closes too, and its session leader is gone.
        tree.remove(&300);
        assert!(is_orphan(&tree, 500));
        assert!(from_terminal(&tree, 500));
        // A daemon in its own session is never an orphan.
        assert!(!is_orphan(&tree, 600));
    }

    #[test]
    fn a_parent_that_started_after_its_child_is_another_process_with_the_same_pid() {
        let mut tree = sample();
        tree.insert(400, node(Some(1), Some(400), "reused", 99));
        assert_eq!(live_parent(&tree, 500), None);
        assert_eq!(ancestors(&tree, 500), Vec::<u32>::new());
        assert_eq!(ancestors(&sample(), 500), vec![400, 300, 200, 100, 1]);
    }

    #[test]
    fn descendants_come_deepest_first_and_leave_out_protected_processes() {
        let tree = sample();
        assert_eq!(descendants(&tree, 300, &HashSet::new()), vec![500, 400]);
        assert_eq!(
            descendants(&tree, 300, &HashSet::from([400])),
            Vec::<u32>::new()
        );
        assert_eq!(descendants(&tree, 500, &HashSet::new()), Vec::<u32>::new());
        // A loop in the parents never repeats.
        let mut looped = sample();
        looped.get_mut(&300).unwrap().parent = Some(500);
        assert_eq!(descendants(&looped, 300, &HashSet::new()).len(), 2);
    }

    #[test]
    fn a_folder_belongs_to_the_deepest_project_it_is_in() {
        let projects = vec![
            Project {
                name: "Outer".into(),
                path: "/work".into(),
            },
            Project {
                name: "Inner".into(),
                path: "/work/app/".into(),
            },
            Project {
                name: "Win".into(),
                path: "C:\\code\\site".into(),
            },
        ];
        assert_eq!(
            project_for("/work/app/src", &projects).as_deref(),
            Some("Inner")
        );
        assert_eq!(
            project_for("/work/other", &projects).as_deref(),
            Some("Outer")
        );
        assert_eq!(project_for("/work", &projects).as_deref(), Some("Outer"));
        assert_eq!(project_for("/workshop", &projects), None);
        assert_eq!(
            project_for("C:\\code\\site\\web", &projects).as_deref(),
            Some("Win")
        );
        assert_eq!(project_for("", &projects), None);
    }

    #[test]
    fn commands_quote_arguments_with_spaces_and_are_cut_short() {
        let args: Vec<std::ffi::OsString> = ["trunk", "serve", "--dist", "my dist", ""]
            .iter()
            .map(Into::into)
            .collect();
        assert_eq!(join_command(&args), r#"trunk serve --dist "my dist" """#);
        let long: Vec<std::ffi::OsString> = vec!["é".repeat(5000).into()];
        let joined = join_command(&long);
        assert!(joined.len() <= COMMAND_LIMIT + 3 && joined.ends_with('…'));
    }

    /// A process for a played list.
    fn record(pid: u32, parent: Option<u32>, session: u32, name: &str, user: &str) -> ProcessRecord {
        ProcessRecord {
            pid,
            parent,
            session: Some(session),
            name: name.into(),
            cmd: vec![name.into()],
            cwd: String::from("/work/app"),
            started: u64::from(pid),
            cpu: 50.0,
            memory: 1024,
            status: String::from("Run"),
            user: Some(user.into()),
            ..ProcessRecord::default()
        }
    }

    /// Task Proxy (700) started by the user's service manager (100), a terminal's shell (300) running cargo (400) with
    /// trunk (500), and another user's process (800).
    fn snapshot() -> ProcessSnapshot {
        ProcessSnapshot {
            processes: vec![
                record(100, None, 100, "systemd", "me"),
                record(300, Some(100), 300, "bash", "me"),
                record(400, Some(300), 300, "cargo", "me"),
                record(500, Some(400), 300, "trunk", "me"),
                record(700, Some(100), 100, "taskproxy", "me"),
                record(710, Some(700), 710, "pwsh", "me"),
                record(800, Some(100), 800, "sshd", "root"),
            ],
            cpu_count: 4,
            cpu: 12.5,
            memory_total: 1 << 30,
            memory_used: 1 << 29,
            me: 700,
            ports: HashMap::from([(500, vec![8080])]),
        }
    }

    #[test]
    fn the_list_has_only_the_users_processes_with_task_proxys_own_marked() {
        let projects = vec![Project {
            name: "App".into(),
            path: "/work/app".into(),
        }];
        let listed = list(&snapshot(), &projects, true);
        let find = |pid: u32| listed.processes.iter().find(|p| p.pid == pid).cloned();
        assert!(find(800).is_none(), "another user's");
        assert!(find(700).unwrap().task_proxy && find(710).unwrap().task_proxy);
        assert!(!find(400).unwrap().task_proxy);
        assert!(find(400).unwrap().terminal);
        assert_eq!(find(500).unwrap().ports, vec![8080]);
        assert_eq!(find(500).unwrap().cpu, 12.5, "a share of the whole machine");
        assert_eq!(find(500).unwrap().project.as_deref(), Some("App"));
        assert_eq!((listed.cpu_count, listed.memory_total), (4, 1 << 30));
        let without = list(&snapshot(), &projects, false);
        assert!(without.processes.iter().all(|p| p.ports.is_empty()) && !without.ports_read);
    }

    #[tokio::test]
    async fn stopping_with_children_ends_the_whole_tree_deepest_first_and_never_this_process() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let played = crate::os::play(&app);
        played.set_processes(snapshot());
        let os = crate::os::of(&app);
        let state = app.state::<TaskManagerState>();
        let stop_it = |pid: u32, started: u64, children: bool, force: bool| {
            stop_process(os.clone(), state, pid, started, children, force)
        };
        assert!(stop_it(300, 301, true, false).await.unwrap_err().contains("already ended"));
        assert!(stop_it(800, 800, false, true).await.unwrap_err().contains("your own"));
        assert!(stop_it(700, 700, false, true).await.unwrap_err().contains("Task Proxy runs in that process"));
        assert!(played.stopped().is_empty());
        let message = stop_it(300, 300, true, false).await.unwrap();
        assert_eq!(message, "Asked to stop bash (300) and 2 processes it started.");
        assert_eq!(played.stopped(), vec![(500, false), (400, false), (300, false)]);
        let listed = list_processes(os.clone(), state, app.state(), false).await.unwrap();
        assert!(listed.processes.iter().all(|p| ![300, 400, 500].contains(&p.pid)));
    }

    #[tokio::test]
    async fn force_close_is_said_and_a_process_that_couldnt_be_reached_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let played = crate::os::play(&app);
        played.set_processes(snapshot());
        let os = crate::os::of(&app);
        let state = app.state::<TaskManagerState>();
        let message = stop_process(os.clone(), state, 500, 500, false, true).await.unwrap();
        assert_eq!(message, "Closed trunk (500).");
        assert_eq!(played.stopped(), vec![(500, true)]);
    }
}
