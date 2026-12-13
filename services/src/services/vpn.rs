//! A project's VPN, inside Task Proxy: an OpenVPN client of its own (for AWS Client VPN's profiles and plain OpenVPN
//! servers shaped like them) whose tunnel only Task Proxy's own connections use, through a network stack in the
//! process. No adapter is added, and no route or DNS changes on the computer, so it needs no admin rights.
//!
//! - The profile (`.ovpn`, with its certificates and keys) is imported through the desktop's file dialog and kept
//!   encrypted in the data folder (`vpn-<project hash>.enc`), never in the project's files. The rest (the username,
//!   the variable holding the password or asking each time, port forwards, minutes idle) is the project's `_vpn`
//!   value on this computer.
//! - It connects on demand (a query to a database the VPN reaches, a port forward, or Connect) and disconnects after
//!   its idle minutes or with Disconnect. Its state goes out as `vpn-changed`.
//! - Database queries use it when its routes reach the database (`through`), by a port forward of their own.
//! - Port forwards listen on `127.0.0.1:<port>` for other tools on this computer.
//!
//! Every command is the desktop's own: a browser can't connect, import or change it.

mod certs;
mod crypto;
mod dns;
mod messages;
mod profile;
mod reliable;
mod session;
mod stack;
mod tunnel;
mod wire;
#[cfg(test)]
mod test_server;

use crate::app::AppCtx;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::Mutex;
use std::time::Duration;
pub use tunnel::idle_over;
use tunnel::{Forward, Phase, Tunnel};

/// The project value keeping the VPN's settings.
pub const SETTINGS_KEY: &str = "_vpn";
/// The event sent as the VPN's state changes: its status (as `vpn_status` answers).
pub const CHANGED: &str = "vpn-changed";
/// Minutes unused before it disconnects, unless set.
pub const IDLE_MINUTES: u64 = 15;
/// The largest file read as a profile, in bytes.
const MOST_PROFILE: u64 = 1024 * 1024;

/// A port forward: `127.0.0.1:localPort` leads to `host:port` through the VPN.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PortForward {
    pub id: String,
    pub name: String,
    pub local_port: u16,
    pub host: String,
    pub port: u16,
}

/// A project's VPN settings on this computer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VpnSettings {
    /// The imported profile's file name (the profile itself is kept encrypted apart).
    pub profile_name: String,
    pub username: String,
    /// The variable holding the password (a secret), by name; empty: asked each time.
    pub password: String,
    /// Minutes unused before it disconnects (0: never).
    pub idle_minutes: u64,
    pub forwards: Vec<PortForward>,
    /// What the server pushed last time: its routes, whether everything goes through it, its DNS domains, and the
    /// names looked up through it, so a query knows to connect before it's connected.
    pub routes: Vec<String>,
    pub everything: bool,
    pub domains: Vec<String>,
    pub names: Vec<String>,
}

impl Default for VpnSettings {
    fn default() -> Self {
        VpnSettings { profile_name: String::new(), username: String::new(), password: String::new(), idle_minutes: IDLE_MINUTES, forwards: Vec::new(), routes: Vec::new(), everything: false, domains: Vec::new(), names: Vec::new() }
    }
}

/// A connected (or connecting) project's tunnel.
struct Live {
    tunnel: Tunnel,
    /// The project's port forwards, by id.
    forwards: Vec<(String, Forward)>,
    /// Forwards made for Task Proxy's own connections, by host and port.
    through: HashMap<(String, u16), Forward>,
    /// Problems with forwards, by id.
    forward_errors: HashMap<String, String>,
    watcher: tokio::task::JoinHandle<()>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.tunnel.close();
        self.watcher.abort();
    }
}

/// Each project's VPN on this computer, by the project's folder.
#[derive(Default)]
pub struct VpnState {
    live: Mutex<HashMap<String, Live>>,
    /// The last way each project's tunnel ended, kept after it's gone.
    ended: Mutex<HashMap<String, String>>,
    /// A one-time code the server asked for, by project.
    challenges: Mutex<HashMap<String, messages::Challenge>>,
}

fn profile_file(project: &str) -> String {
    format!("vpn-{}.enc", crate::services::projects::project_id(project))
}

fn open_project(app: &AppCtx) -> Result<String, String> {
    let path = app.state::<crate::datatypes::CurrentProject>().lock().map_err(|e| e.to_string())?.path.clone();
    if path.is_empty() {
        return Err(String::from("Open a project first."));
    }
    Ok(path)
}

/// The open project's VPN settings.
pub fn settings(app: &AppCtx) -> VpnSettings {
    let project = app.state::<crate::datatypes::CurrentProject>();
    let Ok(project) = project.lock() else { return VpnSettings::default() };
    project.data.get(SETTINGS_KEY).cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

/// Changes the open project's settings (only while `project` is the one open).
fn change_settings(app: &AppCtx, project: &str, change: impl FnOnce(&mut VpnSettings)) -> Result<(), String> {
    // (Checked under the project's lock, by change_project_value: checked first and changed after, another project
    // could be opened between, and get this one's settings)
    crate::services::shared_data::change_project_value(app, project, SETTINGS_KEY, "vpn", |kept| {
        let mut settings: VpnSettings = kept.cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        change(&mut settings);
        serde_json::to_value(settings).ok()
    })
    .map(|_| ())
}

async fn read_profile_text(app: &AppCtx, project: &str) -> Result<Option<String>, String> {
    let bytes = crate::appdata::get_data_from_local_storage(app, &profile_file(project)).await?;
    if bytes.is_empty() {
        return Ok(None);
    }
    let text: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    Ok(text["profile"].as_str().map(String::from))
}

/// Writes `kept` as `project`'s profile file once every save of it begun before has landed, so an import and a
/// removal (or two imports) never land out of order, the older one left on disk.
async fn save_profile(app: &AppCtx, project: &str, kept: Value) -> Result<String, String> {
    let file = profile_file(project);
    crate::appdata::in_save_order(app, &file, crate::appdata::save_json_to_local_storage("VPN profile", app, kept.to_string(), &file)).await
}

/// Keeps `text` as the open project's profile, once it reads as one Task Proxy can use.
pub async fn import_text(app: &AppCtx, name: &str, text: &str) -> Result<Value, String> {
    let project = open_project(app)?;
    let read = profile::read(text)?;
    certs::client_config(&read)?;
    save_profile(app, &project, json!({ "profile": text })).await?;
    disconnect_project(app, &project);
    let name = name.to_string();
    change_settings(app, &project, |s| {
        s.profile_name = name;
        s.routes.clear();
        s.domains.clear();
        s.names.clear();
        s.everything = false;
    })?;
    vpn_status(app).await
}

/// Imports a profile chosen in the desktop's file dialog.
pub async fn vpn_import(app: &AppCtx) -> Result<Value, String> {
    open_project(app)?;
    let Some(path) = app.host().pick_file(String::from("Import a VPN profile"), (String::from("OpenVPN profile"), vec![String::from("ovpn"), String::from("conf")])).await else {
        return vpn_status(app).await;
    };
    // (Its size asked before it's read: a file chosen by mistake may be gigabytes)
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MOST_PROFILE) {
        return Err(String::from("That file is too large to be a VPN profile."));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{} can't be read: {e}", path.display()))?;
    if text.len() as u64 > MOST_PROFILE {
        return Err(String::from("That file is too large to be a VPN profile."));
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    import_text(app, &name, &text).await
}

/// Forgets the open project's profile, disconnecting first.
pub async fn vpn_remove_profile(app: &AppCtx) -> Result<Value, String> {
    let project = open_project(app)?;
    disconnect_project(app, &project);
    save_profile(app, &project, json!({})).await?;
    change_settings(app, &project, |s| {
        s.profile_name.clear();
        s.routes.clear();
    })?;
    vpn_status(app).await
}

/// Saves the open project's username, password variable, idle minutes and port forwards. A forward's local port
/// must be free of the others'.
pub async fn vpn_save(app: &AppCtx, given: VpnSettings) -> Result<Value, String> {
    let project = open_project(app)?;
    let mut ports = std::collections::HashSet::new();
    for f in &given.forwards {
        if f.host.trim().is_empty() || f.port == 0 {
            return Err(format!("The forward {} needs a host and port.", f.name));
        }
        if f.local_port != 0 && !ports.insert(f.local_port) {
            return Err(format!("Port {} is used by two forwards.", f.local_port));
        }
    }
    change_settings(app, &project, |s| {
        s.username = given.username.trim().to_string();
        s.password = given.password;
        s.idle_minutes = given.idle_minutes;
        s.forwards = given.forwards;
    })?;
    // (Connected: the forwards follow at once)
    restart_forwards(app, &project).await;
    vpn_status(app).await
}

/// A variable's value of the open project's, or the global ones, by name (any case, `VPN_PASSWORD` matching
/// `vpnPassword`).
fn value_named(app: &AppCtx, name: &str) -> Option<String> {
    let plain = |n: &str| n.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect::<String>();
    let want = plain(name);
    let find = |map: &HashMap<String, Value>| map.iter().find(|(k, _)| !k.starts_with('_') && !crate::services::secrets::is_app_key(k) && plain(k) == want).and_then(|(_, v)| v.as_str().map(String::from));
    let project = app.state::<crate::datatypes::CurrentProject>().lock().ok().map(|p| p.data.clone()).unwrap_or_default();
    let global = app.state::<crate::datatypes::SharedAppData>().lock().ok().map(|a| a.data.clone()).unwrap_or_default();
    find(&project).or_else(|| find(&global))
}

/// The client's settings: the profile, the username, and the password from its variable or as given, with a
/// one-time code when the profile or server asks for one.
fn client_settings(app: &AppCtx, project: &str, read: &profile::Profile, password: Option<String>, code: Option<String>) -> Result<session::Settings, String> {
    let settings = settings(app);
    let challenge = app.state::<VpnState>().challenges.lock().ok().and_then(|mut c| c.remove(project));
    let credentials = if !read.auth_user_pass {
        None
    } else if let Some(challenge) = challenge {
        let code = code.filter(|c| !c.trim().is_empty()).ok_or_else(|| format!("The VPN asks for a code: {}", challenge.text))?;
        use base64::Engine;
        let user = base64::engine::general_purpose::STANDARD.decode(&challenge.user_b64).ok().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_else(|| settings.username.clone());
        Some((user, messages::challenge_response(&challenge, code.trim())))
    } else {
        if settings.username.is_empty() {
            return Err(String::from("Set the VPN's username first."));
        }
        let password = match password.filter(|p| !p.is_empty()) {
            Some(p) => p,
            None if settings.password.is_empty() => return Err(String::from("The VPN asks for its password each time: connect it on the VPN page.")),
            None => value_named(app, &settings.password).ok_or_else(|| format!("The VPN's password variable {} has no value here: set it in Variables.", settings.password))?,
        };
        crate::services::secrets::remember_filled([password.clone()]);
        let password = match &read.static_challenge {
            Some(prompt) => {
                let code = code.filter(|c| !c.trim().is_empty()).ok_or_else(|| format!("The VPN asks for a one-time code ({prompt}): connect it on the VPN page."))?;
                messages::static_response(&password, code.trim())
            }
            None => password,
        };
        Some((settings.username.clone(), password))
    };
    let host = read.remotes.first().map(|r| r.host.clone()).unwrap_or_default();
    Ok(session::Settings {
        tls: certs::client_config(read)?,
        server_name: certs::server_name(&host),
        tls_crypt: read.tls_crypt.clone(),
        tcp: read.remotes.first().is_some_and(|r| r.proto == profile::Proto::Tcp),
        credentials,
        reneg_sec: read.reneg_sec,
        version: app.host().version(),
    })
}

fn disconnect_project(app: &AppCtx, project: &str) {
    let removed = app.state::<VpnState>().live.lock().ok().and_then(|mut live| live.remove(project));
    if removed.is_some()
        && let Ok(mut ended) = app.state::<VpnState>().ended.lock()
    {
        ended.insert(project.to_string(), String::from("Disconnected."));
    }
    drop(removed);
}

/// The live tunnel of `project` when it isn't over.
fn live_tunnel(app: &AppCtx, project: &str) -> Option<Tunnel> {
    let live = app.state::<VpnState>().live.lock().ok()?;
    live.get(project).filter(|l| !l.tunnel.is_over()).map(|l| l.tunnel.clone())
}

/// Connects the open project's VPN (or waits for the connection under way), answering its status once it's
/// connected or failed. `password` is used when the password is asked each time; `code` when a one-time code is.
pub async fn vpn_connect(app: &AppCtx, password: Option<String>, code: Option<String>) -> Result<Value, String> {
    let project = open_project(app)?;
    connect(app, &project, password, code).await?;
    vpn_status(app).await
}

async fn connect(app: &AppCtx, project: &str, password: Option<String>, code: Option<String>) -> Result<Tunnel, String> {
    let tunnel = match live_tunnel(app, project) {
        Some(tunnel) => tunnel,
        None => {
            let text = read_profile_text(app, project).await?.ok_or("Import the project's VPN profile first.")?;
            let read = profile::read(&text)?;
            let client = client_settings(app, project, &read, password, code)?;
            let tunnel = Tunnel::start(crate::os::of(app), read, client);
            let watcher = watch(app.clone(), project.to_string(), tunnel.clone());
            let live = Live { tunnel: tunnel.clone(), forwards: Vec::new(), through: HashMap::new(), forward_errors: HashMap::new(), watcher };
            if let Ok(mut all) = app.state::<VpnState>().live.lock() {
                all.insert(project.to_string(), live);
            }
            if let Ok(mut ended) = app.state::<VpnState>().ended.lock() {
                ended.remove(project);
            }
            send_status(app);
            tunnel
        }
    };
    tunnel.connected().await?;
    Ok(tunnel)
}

/// Follows a tunnel: its forwards started once connected, what it pushed remembered, its end said, and it closed
/// once idle for the project's minutes.
fn watch(app: AppCtx, project: String, tunnel: Tunnel) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut changes = tunnel.watch();
        let mut was_connected = false;
        loop {
            let status = changes.borrow_and_update().clone();
            match &status.phase {
                Phase::Connected(pushed) if !was_connected => {
                    was_connected = true;
                    let (routes, everything, domains) = (pushed.routes.iter().map(|r| r.text()).collect::<Vec<_>>(), pushed.everything, pushed.domains.clone());
                    let _ = change_settings(&app, &project, |s| {
                        s.routes = routes;
                        s.everything = everything;
                        s.domains = domains;
                    });
                    restart_forwards(&app, &project).await;
                }
                Phase::Challenge(challenge) => {
                    if let Ok(mut c) = app.state::<VpnState>().challenges.lock() {
                        c.insert(project.clone(), challenge.clone());
                    }
                    end_live(&app, &project, format!("The VPN asks for a code: {}", challenge.text));
                    return;
                }
                Phase::Ended(why) => {
                    if was_connected {
                        app.host().notify("VPN disconnected", why);
                    }
                    end_live(&app, &project, why.clone());
                    return;
                }
                _ => {}
            }
            send_status(&app);
            let idle = idle_for(settings_of(&app, &project).idle_minutes);
            let check = if idle.is_zero() { Duration::from_secs(3600) } else { Duration::from_secs(30) };
            tokio::select! {
                changed = changes.changed() => {
                    if changed.is_err() {
                        end_live(&app, &project, String::from("The VPN ended."));
                        return;
                    }
                }
                _ = tokio::time::sleep(check) => {
                    if was_connected && idle_over(tunnel.last_used(), std::time::Instant::now(), idle) {
                        tunnel.close();
                        end_live(&app, &project, format!("Disconnected after {} minutes unused.", idle.as_secs() / 60));
                        return;
                    }
                }
            }
        }
    })
}

/// How long unused before the VPN disconnects, from the minutes set (any number: one too large to count in seconds is
/// waited for as long as can be counted, never an overflow).
fn idle_for(minutes: u64) -> Duration {
    Duration::from_secs(minutes.saturating_mul(60))
}

/// The settings of `project` when it's the one open, else the defaults.
fn settings_of(app: &AppCtx, project: &str) -> VpnSettings {
    if open_project(app).ok().as_deref() == Some(project) { settings(app) } else { VpnSettings::default() }
}

fn end_live(app: &AppCtx, project: &str, why: String) {
    if let Ok(mut ended) = app.state::<VpnState>().ended.lock() {
        ended.insert(project.to_string(), why);
    }
    let removed = app.state::<VpnState>().live.lock().ok().and_then(|mut live| live.remove(project));
    if let Some(mut live) = removed {
        // (Its watcher is the task running this: not aborted from inside)
        live.watcher = tokio::spawn(async {});
    }
    send_status(app);
}

/// Starts the project's port forwards again (after a change, or on connecting).
async fn restart_forwards(app: &AppCtx, project: &str) {
    let Some(tunnel) = live_tunnel(app, project) else { return };
    if !matches!(tunnel.status().phase, Phase::Connected(_)) {
        return;
    }
    let wanted = settings_of(app, project).forwards;
    // (The old listeners go first, so a forward keeps its port)
    if let Ok(mut all) = app.state::<VpnState>().live.lock()
        && let Some(live) = all.get_mut(project)
    {
        live.forwards.clear();
        live.forward_errors.clear();
    }
    let mut started = Vec::new();
    let mut errors = HashMap::new();
    for f in wanted {
        match tunnel::forward(tunnel.clone(), f.local_port, f.host.clone(), f.port).await {
            Ok(forward) => started.push((f.id.clone(), forward)),
            Err(err) => {
                errors.insert(f.id.clone(), err);
            }
        }
    }
    if let Ok(mut all) = app.state::<VpnState>().live.lock()
        && let Some(live) = all.get_mut(project)
    {
        live.forwards = started;
        live.forward_errors = errors;
    }
    send_status(app);
}

/// Disconnects the open project's VPN.
pub async fn vpn_disconnect(app: &AppCtx) -> Result<Value, String> {
    let project = open_project(app)?;
    disconnect_project(app, &project);
    send_status(app);
    vpn_status(app).await
}

fn send_status(app: &AppCtx) {
    let status = status_now(app);
    crate::events::send(app, CHANGED, status);
}

/// The open project's VPN: its profile, settings, and state.
pub async fn vpn_status(app: &AppCtx) -> Result<Value, String> {
    let project = open_project(app)?;
    let mut status = status_now(app);
    let profile = read_profile_text(app, &project).await.ok().flatten().and_then(|text| profile::read(&text).ok());
    status["profile"] = match profile {
        Some(p) => json!({
            "summary": p.summary(),
            "server": p.remotes.first().map(|r| format!("{}:{}", r.host, r.port)),
            "proto": p.remotes.first().map(|r| r.proto.name()),
            "signsIn": p.auth_user_pass,
            "asksCode": p.static_challenge.clone(),
        }),
        None => Value::Null,
    };
    Ok(status)
}

/// The open project's VPN state as it is now (without reading the profile).
fn status_now(app: &AppCtx) -> Value {
    let Ok(project) = open_project(app) else { return json!({ "state": "off" }) };
    let settings = settings(app);
    let state = app.state::<VpnState>();
    let challenge = state.challenges.lock().ok().and_then(|c| c.get(&project).map(|c| c.text.clone()));
    let live = state.live.lock().ok();
    let live = live.as_ref().and_then(|l| l.get(&project));
    let mut out = json!({ "project": project, "settings": settings, "state": "off", "challenge": challenge });
    match live {
        Some(live) => {
            let status = live.tunnel.status();
            let forwards: Vec<Value> = settings
                .forwards
                .iter()
                .map(|f| {
                    let port = live.forwards.iter().find(|(id, _)| *id == f.id).map(|(_, fw)| fw.port);
                    json!({ "id": f.id, "port": port, "error": live.forward_errors.get(&f.id) })
                })
                .collect();
            out["forwards"] = Value::Array(forwards);
            out["since"] = json!(status.since.map(|s| chrono::DateTime::<chrono::Utc>::from(s).to_rfc3339()));
            match status.phase {
                Phase::Connecting => out["state"] = json!("connecting"),
                Phase::Connected(p) => {
                    out["state"] = json!("connected");
                    out["address"] = json!(p.address.map(|a| format!("{a}/{}", p.prefix)));
                    out["routes"] = json!(p.routes.iter().map(|r| r.text()).collect::<Vec<_>>());
                    out["everything"] = json!(p.everything);
                    out["dns"] = json!(p.dns.iter().map(|d| d.to_string()).collect::<Vec<_>>());
                    out["domains"] = json!(p.domains);
                    out["ignored"] = json!(p.ignored);
                }
                Phase::Challenge(c) => {
                    out["state"] = json!("code");
                    out["challenge"] = json!(c.text);
                }
                Phase::Ended(why) => {
                    out["state"] = json!("off");
                    out["message"] = json!(why);
                }
            }
        }
        None => {
            if let Some(why) = state.ended.lock().ok().and_then(|e| e.get(&project).cloned()) {
                out["message"] = json!(why);
            }
            if challenge.is_some() {
                out["state"] = json!("code");
            }
        }
    }
    out
}

/// Whether `route` text (`10.0.0.0/16`) covers `address`.
fn route_covers(route: &str, address: Ipv4Addr) -> bool {
    let Some((network, prefix)) = route.split_once('/') else { return false };
    match (network.parse::<Ipv4Addr>(), prefix.parse::<u8>()) {
        (Ok(network), Ok(prefix)) => messages::Route { network, prefix }.covers(address),
        _ => false,
    }
}

/// Whether `host` is this computer's own.
fn is_local(host: &str) -> bool {
    let host = host.trim().trim_matches(['[', ']']).to_ascii_lowercase();
    host.is_empty() || host == "localhost" || host.ends_with(".localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback() || a.is_unspecified())
}

/// Whether, before connecting, the VPN looks like the way to `host`: its routes last time, a name it looked up or
/// one under its DNS domains; or, never connected yet, any host that isn't this computer's.
pub fn looks_routed(settings: &VpnSettings, host: &str) -> bool {
    if is_local(host) {
        return false;
    }
    if settings.routes.is_empty() && !settings.everything {
        return true;
    }
    let host = host.trim().to_ascii_lowercase();
    match host.parse::<Ipv4Addr>() {
        Ok(address) => settings.everything || settings.routes.iter().any(|r| route_covers(r, address)),
        Err(_) => settings.everything || settings.names.contains(&host) || settings.domains.iter().any(|d| host == d.to_ascii_lowercase() || host.ends_with(&format!(".{}", d.to_ascii_lowercase()))),
    }
}

/// Where Task Proxy's own connection to `host:port` should go: through the open project's VPN when it has one and
/// its routes reach the host (connecting it first when needed), by a port forward on this computer's loopback;
/// None to go directly.
pub async fn through(app: &AppCtx, host: &str, port: u16) -> Result<Option<(String, u16)>, String> {
    let Ok(project) = open_project(app) else { return Ok(None) };
    let settings = settings(app);
    if settings.profile_name.is_empty() || is_local(host) {
        return Ok(None);
    }
    let tunnel = match live_tunnel(app, &project) {
        Some(tunnel) => {
            tunnel.connected().await?;
            tunnel
        }
        None if looks_routed(&settings, host) => connect(app, &project, None, None).await?,
        None => return Ok(None),
    };
    let Phase::Connected(pushed) = tunnel.status().phase else { return Ok(None) };
    let host = host.trim().to_string();
    let address = match host.parse::<Ipv4Addr>() {
        Ok(address) => address,
        Err(_) => match tunnel.lookup(&host).await {
            Ok(found) => {
                let Some(address) = found.first().copied() else { return Ok(None) };
                let lower = host.to_ascii_lowercase();
                if pushed.covers(address) && !settings.names.contains(&lower) {
                    let _ = change_settings(app, &project, |s| s.names.push(lower));
                }
                address
            }
            // (A name the VPN's DNS doesn't know is the computer's own to find)
            Err(_) => return Ok(None),
        },
    };
    if !pushed.covers(address) {
        return Ok(None);
    }
    tunnel.mark_used();
    let key = (host.clone(), port);
    if let Some(port) = app.state::<VpnState>().live.lock().ok().and_then(|l| l.get(&project).and_then(|live| live.through.get(&key).map(|f| f.port))) {
        return Ok(Some((String::from("127.0.0.1"), port)));
    }
    let forward = tunnel::forward(tunnel, 0, address.to_string(), port).await?;
    let local = forward.port;
    if let Ok(mut all) = app.state::<VpnState>().live.lock()
        && let Some(live) = all.get_mut(&project)
    {
        live.through.insert(key, forward);
    }
    Ok(Some((String::from("127.0.0.1"), local)))
}

/// Disconnects every project's VPN, as the app closes.
pub fn close_all(app: &AppCtx) {
    if let Ok(mut live) = app.state::<VpnState>().live.lock() {
        live.clear();
    }
}

#[cfg(test)]
mod tests;
