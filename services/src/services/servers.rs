//! A project's saved servers and the commands run on them often (restarting a service, clearing a cache, checking
//! disk space), listed in `.taskproxy/servers.json` and committed with it, so the team shares them. Each command runs
//! as a button: ssh in a terminal of its own in Terminals (`server_run`), so its output is kept with the project's
//! runs and a password or `sudo` can be answered there. Only a trusted project's saved commands run.

use crate::app::AppCtx;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where a project lists its servers.
pub const SERVERS_FILE: &str = ".taskproxy/servers.json";

/// A command saved for a server.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ServerAction {
    pub name: String,
    /// Run by the server's shell as written.
    pub command: String,
}

/// A server reached over SSH.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Server {
    pub id: String,
    pub name: String,
    pub host: String,
    pub user: String,
    pub port: Option<u16>,
    /// The key file's path, `{VARIABLES}` filled from the project's and global values; empty for the user's agent
    /// and their own SSH settings.
    pub key: String,
    pub actions: Vec<ServerAction>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Servers {
    pub servers: Vec<Server>,
}

/// The open project's servers (none listed: none).
pub fn servers_list(app: &AppCtx) -> Result<Servers, String> {
    servers_read(app).map(|read| read.value)
}

/// The open project's servers with the hash of the file they were read from, which a save is sent with.
pub fn servers_read(app: &AppCtx) -> Result<super::whole_files::Read<Servers>, String> {
    let (value, hash) = super::whole_files::read_json(&super::logs::root(app)?, SERVERS_FILE)?;
    Ok(super::whole_files::Read { value, hash })
}

/// Saves the open project's servers: each named, with an id of its own, a host ssh takes, and named commands, unless
/// the file changed since `base` was read (`whole_files`). The new hash.
pub fn servers_save(app: &AppCtx, servers: Servers, base: &super::whole_files::Base) -> Result<String, String> {
    let mut ids = std::collections::HashSet::new();
    for server in &servers.servers {
        if server.id.trim().is_empty() || !ids.insert(server.id.clone()) {
            return Err(String::from("Each server needs an id of its own."));
        }
        if server.name.trim().is_empty() {
            return Err(String::from("Each server needs a name."));
        }
        if !super::logs::valid_host(&server.host) {
            return Err(format!("{} needs a server: a host name or address.", server.name));
        }
        if server.user.starts_with('-') || server.user.contains(['@', ' ']) {
            return Err(format!("{}'s user name can't hold spaces or @, or start with -.", server.name));
        }
        if let Some(bad) = server.actions.iter().find(|a| a.name.trim().is_empty() || a.command.trim().is_empty()) {
            let which = if bad.name.trim().is_empty() { String::new() } else { format!(" ({})", bad.name.trim()) };
            return Err(format!("Each of {}'s commands needs a name and what it runs{which}.", server.name));
        }
        // (A command is run by its name: 2026-12-09, two of one name ran the first whichever was clicked)
        let mut names = std::collections::HashSet::new();
        if let Some(twice) = server.actions.iter().find(|a| !names.insert(a.name.trim())) {
            return Err(format!("{} has two commands named {}: each needs a name of its own.", server.name, twice.name.trim()));
        }
    }
    super::whole_files::save_json(&super::logs::root(app)?, SERVERS_FILE, &servers, base)
}

/// `text` as a PowerShell string that stays as written: single quotes, a quote in it doubled.
fn pwsh_quoted(text: &str) -> String {
    crate::common::powershell_quoted(text)
}

/// The PowerShell that runs `action` on `server` with ssh (a terminal for it, `-t`, so a password or `sudo` can be
/// answered in Terminals), its key filled from `values`.
pub fn ssh_script(server: &Server, action: &ServerAction, key: Option<&str>) -> String {
    let mut args = vec![String::from("-o"), String::from("ConnectTimeout=15"), String::from("-t")];
    if let Some(port) = server.port {
        args.push(String::from("-p"));
        args.push(port.to_string());
    }
    if let Some(key) = key.filter(|k| !k.is_empty()) {
        args.push(String::from("-i"));
        args.push(pwsh_quoted(key));
    }
    let target = if server.user.is_empty() { server.host.clone() } else { format!("{}@{}", server.user, server.host) };
    args.push(String::from("--"));
    args.push(pwsh_quoted(&target));
    args.push(pwsh_quoted(&action.command));
    format!("& ssh {}\nexit $LASTEXITCODE", args.join(" "))
}

/// The terminal a server's command runs in: `Server: Command`.
pub fn terminal_of(server: &Server, action: &ServerAction) -> String {
    format!("{}: {}", server.name.trim(), action.name.trim())
}

/// Runs saved command `action` (its name) of server `server` (its id) in Terminals, in a trusted project only.
pub(crate) async fn server_run(app: AppCtx, server: String, action: String) -> Result<crate::services::runs::RunInfo, String> {
    let servers = servers_list(&app)?;
    let found = servers.servers.into_iter().find(|s| s.id == server).ok_or_else(|| String::from("That server isn't saved in this project."))?;
    let act = found.actions.iter().find(|a| a.name == action).cloned().ok_or_else(|| format!("{} has no saved command {action}.", found.name))?;
    // (The file can be written outside the app: which of two of one name is meant isn't known, so neither runs)
    if found.actions.iter().filter(|a| a.name.trim() == action.trim()).count() > 1 {
        return Err(format!("{} has two commands named {}: each needs a name of its own.", found.name, action.trim()));
    }
    if !super::logs::valid_host(&found.host) {
        return Err(format!("{} needs a server: a host name or address.", found.name));
    }
    let key = (!found.key.trim().is_empty()).then(|| {
        let (project, global) = crate::shell_view::variable_values(&app);
        let values: Vec<(String, Value)> = project.into_iter().chain(global).collect();
        let key = super::logs::fill(found.key.trim(), &values);
        let home = crate::os::of(&app).home();
        super::logs::local_path(std::path::Path::new(""), home.as_deref(), &key).to_string_lossy().to_string()
    });
    let target = super::runs::run_target(app.state(), app.state(), None)?;
    super::runs::require_trusted(&app, &target)?;
    let script = ssh_script(&found, &act, key.as_deref());
    let request = super::runs::RunRequest {
        terminal_id: terminal_of(&found, &act),
        display_script: Some(script.clone()),
        script_content: script,
        args: Vec::new(),
        in_separate_window: false,
        is_page_script: true,
        cols: None,
        rows: None,
        content_only: true,
        language: Default::default(),
    };
    super::runs::start_now(&app, &target, &request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datatypes::{CurrentProject, SharedAppData};

    fn server() -> Server {
        Server {
            id: String::from("web1"),
            name: String::from("Web 1"),
            host: String::from("web1.example.com"),
            user: String::from("deploy"),
            port: Some(2222),
            key: String::new(),
            actions: vec![ServerAction { name: String::from("Disk"), command: String::from("df -h / && echo 'it''s fine'") }],
        }
    }

    #[test]
    fn a_command_is_sent_to_the_server_as_written() {
        let s = server();
        let script = ssh_script(&s, &s.actions[0], Some("/home/sam/.ssh/web's.pem"));
        assert_eq!(script, "& ssh -o ConnectTimeout=15 -t -p 2222 -i '/home/sam/.ssh/web''s.pem' -- 'deploy@web1.example.com' 'df -h / && echo ''it''''s fine'''\nexit $LASTEXITCODE");
        let plain = Server { user: String::new(), port: None, ..server() };
        assert!(ssh_script(&plain, &plain.actions[0], None).starts_with("& ssh -o ConnectTimeout=15 -t -- 'web1.example.com' "));
        assert_eq!(terminal_of(&s, &s.actions[0]), "Web 1: Disk");
    }

    async fn project(dir: &std::path::Path) -> AppCtx {
        let (app, _) = crate::app::tests::test_app(dir);
        let root = dir.join("repo");
        std::fs::create_dir_all(&root).unwrap();
        app.state::<CurrentProject>().lock().unwrap().path = root.to_string_lossy().to_string();
        app
    }

    #[tokio::test]
    async fn servers_are_saved_with_the_project_and_bad_ones_refused() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path()).await;
        assert_eq!(servers_list(&app).unwrap(), Servers::default());
        let servers = Servers { servers: vec![server()] };
        servers_save(&app, servers.clone(), &crate::services::whole_files::Base::unchecked()).unwrap();
        assert!(dir.path().join("repo").join(SERVERS_FILE).is_file());
        assert_eq!(servers_list(&app).unwrap(), servers);
        let bad = |s: Server| servers_save(&app, Servers { servers: vec![s] }, &crate::services::whole_files::Base::unchecked()).unwrap_err();
        assert!(bad(Server { host: String::from("-oProxyCommand=x"), ..server() }).contains("needs a server"));
        assert!(bad(Server { user: String::from("-l root"), ..server() }).contains("user name"));
        assert!(bad(Server { name: String::new(), ..server() }).contains("needs a name"));
        let empty = Server { actions: vec![ServerAction { name: String::from("Restart"), command: String::new() }], ..server() };
        assert_eq!(bad(empty), "Each of Web 1's commands needs a name and what it runs (Restart).");
        assert!(bad(Server { actions: vec![ServerAction { name: String::new(), command: String::from("ls") }], ..server() }).ends_with("what it runs."));
        let twice = servers_save(&app, Servers { servers: vec![server(), server()] }, &crate::services::whole_files::Base::unchecked()).unwrap_err();
        assert!(twice.contains("id of its own"));
    }

    /// (2026-12-09) Two commands of one server named the same are refused when saved, and neither runs when the file
    /// was written with them outside the app.
    #[tokio::test]
    async fn two_commands_of_one_name_are_refused_and_never_run() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path()).await;
        let actions = vec![
            ServerAction { name: String::from("Clear"), command: String::from("rm -rf /tmp/cache") },
            ServerAction { name: String::from("Clear "), command: String::from("rm -rf /var/data") },
        ];
        let both = Server { actions: actions.clone(), ..server() };
        assert_eq!(servers_save(&app, Servers { servers: vec![both.clone()] }, &crate::services::whole_files::Base::unchecked()).unwrap_err(), "Web 1 has two commands named Clear: each needs a name of its own.");
        assert!(!dir.path().join("repo").join(SERVERS_FILE).exists(), "nothing saved");
        let written = Server { actions: vec![actions[0].clone(), actions[0].clone()], ..server() };
        std::fs::create_dir_all(dir.path().join("repo/.taskproxy")).unwrap();
        std::fs::write(dir.path().join("repo").join(SERVERS_FILE), serde_json::to_string(&Servers { servers: vec![written] }).unwrap()).unwrap();
        let err = server_run(app.clone(), String::from("web1"), String::from("Clear")).await.unwrap_err();
        assert_eq!(err, "Web 1 has two commands named Clear: each needs a name of its own.");
    }

    /// A saved command runs only in a trusted project, and only one saved there.
    #[tokio::test]
    async fn only_a_trusted_projects_saved_commands_run() {
        let dir = tempfile::tempdir().unwrap();
        let app = project(dir.path()).await;
        servers_save(&app, Servers { servers: vec![server()] }, &crate::services::whole_files::Base::unchecked()).unwrap();
        app.state::<SharedAppData>().lock().unwrap().is_saved = true;
        assert!(server_run(app.clone(), String::from("web1"), String::from("Reboot")).await.unwrap_err().contains("no saved command Reboot"));
        assert!(server_run(app.clone(), String::from("other"), String::from("Disk")).await.unwrap_err().contains("isn't saved"));
        assert!(server_run(app.clone(), String::from("web1"), String::from("Disk")).await.unwrap_err().starts_with("Trust "));
    }
}
