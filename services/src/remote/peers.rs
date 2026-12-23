//! The account's other computers this one connects to (Computer to Computer): listed from api.myfi.ws, each
//! connection's state, and the commands sent to them. A connection is made as a browser's is (`client.rs`), so the
//! other computer approves this one after checking its code, and decides what it may do with the same levels. This
//! computer gets nothing on it beyond what it was given there, and the other gets nothing here unless this computer
//! approves it in turn.
//!
//! The key each computer first answered with is remembered with the approved browsers (`browsers::KnownPeer`); an
//! answer signed with another is refused, and a computer whose listed key changed isn't connected to until the new
//! key is trusted (`peer_trust_key`).
//!
//! The Settings panel's commands are `peer_list`, `peer_connect`, `peer_disconnect`, `peer_forget`,
//! `peer_trust_key`, and `peer_request`, which sends one command on (with `via`, so commands can't go round in a
//! loop). Changes are `peer-changed` events, and the other computer's own events reach this one's screens as
//! `peer-event` (`{peer, event, payload}`), as Terminals follows a run there.

use super::browsers::Level;
use super::client::{self, Link, Outcome, PeerInfo, Signal};
use super::keys;
use crate::prelude::*;
use crate::services::myfi;

/// The event the Your Computers card follows.
pub(crate) const CHANGED: &str = "peer-changed";
/// Another computer's event, passed on as `{peer, event, payload}`.
pub(crate) const EVENT: &str = "peer-event";
/// How often an offer is made again while the other computer waits for approval, as a browser asks.
const ASK_AGAIN: Duration = Duration::from_secs(3);
/// How long this computer keeps asking for approval.
const APPROVAL_FOR: Duration = Duration::from_secs(10 * 60);

/// A connection's state, as the card shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub(crate) enum State {
    Off,
    Connecting,
    /// Not allowed at the other computer yet: it keeps asking, and connects once that computer allows this one.
    Approval,
    /// Connected, and what the other computer lets this one do (None until it said).
    Connected { level: Option<Level> },
    Refused,
    /// The computer's key isn't the one remembered for it: nothing is sent until the new key is trusted.
    KeyChanged,
    /// It ended or couldn't connect, and why.
    Failed { reason: String },
}

/// A played computer's answers to commands, in place of a connection (`testing::play_peer`).
pub(crate) type Played = Arc<dyn Fn(&str, &Value) -> Result<Value, String> + Send + Sync>;

enum Connection {
    Real(Arc<Link>),
    Played(Played),
}

struct Peer {
    name: String,
    state: State,
    connection: Option<Connection>,
    task: Option<tokio::task::JoinHandle<()>>,
    /// Bumped with each connect, so a connection that ended can't change a newer one's state.
    generation: u64,
}

/// The computers this one connects to, and api.myfi.ws (or what stands in for it).
#[derive(Default)]
pub(crate) struct Peers {
    peers: Mutex<HashMap<String, Peer>>,
    listed: Mutex<Vec<PeerInfo>>,
    signal: Mutex<Option<Arc<dyn Signal>>>,
    played: Mutex<HashMap<String, (PeerInfo, Level, Played)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, String> {
    mutex.lock().map_err(|err| err.to_string())
}

fn peers(app: &AppCtx) -> &Peers {
    app.state::<Peers>()
}

fn changed(app: &AppCtx, notice: Option<(&str, &str)>) {
    if let Some((text, _)) = notice {
        app.host().notify("Task Proxy Remote Connections", text);
    }
    crate::events::send(
        app,
        CHANGED,
        serde_json::json!({ "notice": notice.map(|(text, severity)| serde_json::json!({ "text": text, "severity": severity })) }),
    );
}

/// api.myfi.ws, signed in, or what stands in for it.
async fn signal(app: &AppCtx) -> Result<Arc<dyn Signal>, String> {
    if let Some(signal) = lock(&peers(app).signal)?.clone() {
        return Ok(signal);
    }
    // A recording's MyFi never reaches api.myfi.ws: it lists only played computers.
    if myfi::played().is_some() {
        return Ok(Arc::new(NoPeers));
    }
    let api = myfi::signed_in_api().await.ok_or_else(|| {
        String::from("Sign in to your Stoic Dreams account first, from the account button at the top.")
    })?;
    Ok(Arc::new(client::ApiSignal(api)))
}

/// A played MyFi's account, with no other computers (`testing::play_peer` plays them).
struct NoPeers;

impl Signal for NoPeers {
    fn peers(&self) -> crate::app::BoxFuture<'_, Result<Vec<PeerInfo>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn connect(&self, _desktop_id: String, _offer: String) -> crate::app::BoxFuture<'_, Result<String, String>> {
        Box::pin(async { Err(String::from("That computer isn't on.")) })
    }
    fn answer(&self, _connection_id: String) -> crate::app::BoxFuture<'_, Result<Option<String>, String>> {
        Box::pin(async { Err(String::from("That computer isn't on.")) })
    }
    fn servers(&self) -> crate::app::BoxFuture<'_, super::webrtc::Servers> {
        Box::pin(async { super::webrtc::Servers::default() })
    }
    fn addresses(&self) -> Vec<std::net::IpAddr> {
        Vec::new()
    }
}

/// Uses `signal` in place of api.myfi.ws, for tests.
#[cfg(all(test, feature = "test-support"))]
pub(crate) fn use_signal(app: &AppCtx, signal: Arc<dyn Signal>) {
    if let Ok(mut current) = peers(app).signal.lock() {
        *current = Some(signal);
    }
}

fn set_state(app: &AppCtx, desktop_id: &str, generation: u64, state: State) {
    if let Ok(mut peers) = lock(&peers(app).peers)
        && let Some(peer) = peers.get_mut(desktop_id)
        && peer.generation == generation
    {
        if !matches!(state, State::Connected { .. }) {
            peer.connection = None;
        }
        peer.state = state;
    }
    changed(app, None);
}

/// This computer's key and name, as it offers itself, while Remote Connections is on.
fn me(app: &AppCtx) -> Result<(keys::SigningKey, String), String> {
    let remote = app.state::<super::Remote>();
    let mut store = lock(&remote.store)?;
    if !store.enabled {
        return Err(String::from(
            "Turn on Remote Connections first: your other computers know this one by it.",
        ));
    }
    Ok((store.signing_key()?, store.name.clone()))
}

/// The computer `desktop_id` as listed, asking api.myfi.ws again when it isn't.
async fn listed(app: &AppCtx, desktop_id: &str) -> Result<PeerInfo, String> {
    if let Some((info, ..)) = lock(&peers(app).played)?.get(desktop_id) {
        return Ok(info.clone());
    }
    let known = lock(&peers(app).listed)?.iter().find(|peer| peer.desktop_id == desktop_id).cloned();
    if let Some(info) = known {
        return Ok(info);
    }
    let list = signal(app).await?.peers().await?;
    *lock(&peers(app).listed)? = list.clone();
    list.into_iter()
        .find(|peer| peer.desktop_id == desktop_id)
        .ok_or_else(|| String::from("That computer isn't on your account, or its Remote Connections is off."))
}

/// The account's other computers, and this computer's state with each: `{code, computers: [{desktopId, name,
/// active, lastSeen, state, level?, reason?, keyChanged, code?}]}`. A `code` is of a computer's key: this one's own,
/// and each other's as it's listed, compared with what that computer shows before it's allowed.
pub(crate) async fn peer_list(app: AppCtx) -> Result<Value, String> {
    let code = {
        let mut store = lock(&app.state::<super::Remote>().store)?;
        store.signing_key().ok().and_then(|key| keys::computer_code(&key.public_key()))
    };
    let played: Vec<PeerInfo> = lock(&peers(&app).played)?.values().map(|(info, ..)| info.clone()).collect();
    let mut list = if played.is_empty() {
        let list = signal(&app).await?.peers().await?;
        *lock(&peers(&app).listed)? = list.clone();
        list
    } else {
        played
    };
    list.sort_by_key(|peer| peer.name.to_lowercase());
    let remembered = lock(&app.state::<super::Remote>().store)?.peers.clone();
    // The computers allowed to connect to this one, and those asking to
    let asking = lock(&app.state::<super::Remote>().waiting)?.list(super::now_ms());
    let allowed: Vec<String> = lock(&app.state::<super::Remote>().store)?
        .approved
        .iter()
        .filter(|approved| approved.kind == super::browsers::Kind::Computer)
        .map(|approved| approved.key.clone())
        .collect();
    let states = lock(&peers(&app).peers)?;
    let computers: Vec<Value> = list
        .iter()
        .map(|info| {
            let state = states.get(&info.desktop_id).map(|peer| peer.state.clone()).unwrap_or(State::Off);
            let key_changed = remembered
                .iter()
                .any(|peer| peer.desktop_id == info.desktop_id && peer.key != info.public_key);
            let mut shown = serde_json::json!({
                "desktopId": info.desktop_id,
                "name": info.name,
                "active": info.active,
                "lastSeen": info.last_seen,
                "keyChanged": key_changed,
            });
            if let (Some(shown), Ok(Value::Object(state))) = (shown.as_object_mut(), serde_json::to_value(&state)) {
                shown.extend(state);
            }
            // Whether it may connect to this one, is asking to, and when variables last synced with it
            let known = !info.public_key.is_empty();
            shown["code"] = Value::from(keys::computer_code(&info.public_key));
            shown["allowed"] = Value::from(known && allowed.contains(&info.public_key));
            shown["asking"] = Value::from(known && asking.iter().any(|request| request.key == info.public_key));
            if known && let Some(synced) = super::variable_sync::last_synced(&app, &info.public_key) {
                shown["lastSynced"] = serde_json::json!(synced);
            }
            shown
        })
        .collect();
    Ok(serde_json::json!({ "code": code, "computers": computers }))
}

/// Refuses `info`'s key when it isn't the one whose `code` was shown (none: nothing was).
fn same_code(info: &PeerInfo, code: Option<&str>) -> Result<(), String> {
    if code.is_some_and(|code| keys::computer_code(&info.public_key).as_deref() != Some(code)) {
        return Err(format!("{}'s key changed since its code was shown. Choose Refresh, and compare the new code.", info.name));
    }
    Ok(())
}

/// Allows the computer `desktop_id` to connect to this one, with everything, and to sync variables with it (`on`), by
/// the key it's listed with (remembered from then on); or stops allowing it, which ends its connections here and
/// its syncing. Returns the list after it.
///
/// `code` is the key's code that was shown and agreed to: a key listed with another since isn't allowed.
pub(crate) async fn peer_allow(app: AppCtx, desktop_id: String, on: bool, code: Option<String>) -> Result<Value, String> {
    let info = listed(&app, &desktop_id).await?;
    if on {
        same_code(&info, code.as_deref())?;
    }
    let remote = app.state::<super::Remote>();
    let key = {
        let mut store = lock(&remote.store)?;
        match store.peer(&desktop_id).map(|peer| peer.key.clone()) {
            Some(key) => key,
            None if info.public_key.is_empty() => return Err(format!("{} can't be allowed: it isn't listed with a key.", info.name)),
            None => {
                store.remember_peer(&desktop_id, &info.name, &info.public_key);
                info.public_key.clone()
            }
        }
    };
    if on {
        if key != info.public_key {
            return Err(format!("{}'s key changed since this computer first knew it, so it wasn't allowed. If you reinstalled Task Proxy there, choose Trust New Key first.", info.name));
        }
        {
            let mut store = lock(&remote.store)?;
            store.approve_kind(&key, &info.name, super::browsers::Kind::Computer, super::now_ms());
            store.set_level(&key, Level::Commit)?;
        }
        remote.set_level(&key, Level::Commit);
        // (No longer asking: it may connect)
        let _ = lock(&remote.waiting)?.take(&key, super::now_ms());
        super::service::save_store(&app).await?;
    } else {
        if lock(&remote.store)?.find(&key).is_some() {
            super::service::remove_browser(&app, &key, None).await?;
        }
        super::service::save_store(&app).await?;
    }
    // Syncing follows it; the connection's change stands, and is shown, whatever this says
    let synced = super::variable_sync::last_synced(&app, &key).is_some();
    let sync = if synced == on { Ok(Value::Null) } else { super::variable_sync::sync_computer(app.clone(), key, on).await };
    super::service::changed_now(&app);
    changed(&app, None);
    match sync {
        Ok(_) => peer_list(app).await,
        Err(err) if on => Err(format!("{} may connect to this computer now, but variables won't sync with it: {err}", info.name)),
        Err(err) => Err(format!("{} can't connect to this computer now, but it's still listed for syncing variables: {err}", info.name)),
    }
}

/// Syncs variables with the computer `desktop_id` now, connecting to it first when it isn't connected. Returns
/// `{synced}`: false when it isn't approved for sync on both sides.
pub(crate) async fn peer_sync(app: AppCtx, desktop_id: String) -> Result<Value, String> {
    if !connected(&app).iter().any(|(id, _)| *id == desktop_id) {
        peer_connect(app.clone(), desktop_id.clone()).await?;
        let started = std::time::Instant::now();
        loop {
            let state = lock(&peers(&app).peers)?.get(&desktop_id).map(|peer| peer.state.clone());
            match state {
                Some(State::Connected { .. }) => break,
                Some(State::Connecting) | None if started.elapsed() < client::OPEN_WITHIN * 2 => sleep(Duration::from_millis(200)).await,
                Some(State::Approval) => {
                    let name = listed(&app, &desktop_id).await.map(|info| info.name).unwrap_or_default();
                    return Err(format!("{name} hasn't allowed this computer yet. Turn on Allow for this computer there, and it connects and syncs."));
                }
                Some(State::Failed { reason }) => return Err(reason),
                Some(State::Refused) => return Err(String::from("That computer refused this one.")),
                Some(State::KeyChanged) => return Err(String::from("That computer's key changed. Trust its new key first.")),
                _ => return Err(String::from("That computer didn't connect.")),
            }
        }
    }
    let synced = super::variable_sync::sync_with(&app, &desktop_id).await?;
    if !synced {
        return Err(String::from("Variables don't sync with that computer: turn on Allow for it here and for this computer there."));
    }
    Ok(serde_json::json!({ "synced": true }))
}

/// Connects to the computer `desktop_id`. It runs in the background: the state changes as it goes (`peer-changed`).
pub(crate) async fn peer_connect(app: AppCtx, desktop_id: String) -> Result<Value, String> {
    let info = listed(&app, &desktop_id).await?;
    let generation = {
        let mut map = lock(&peers(&app).peers)?;
        let peer = map.entry(desktop_id.clone()).or_insert_with(|| Peer {
            name: info.name.clone(),
            state: State::Off,
            connection: None,
            task: None,
            generation: 0,
        });
        if let Some(task) = peer.task.take() {
            task.abort();
        }
        peer.connection = None;
        peer.name = info.name.clone();
        peer.generation += 1;
        peer.state = State::Connecting;
        peer.generation
    };
    // A played computer connects at once, at the level it was played with.
    let played = lock(&peers(&app).played)?.get(&desktop_id).map(|(_, level, played)| (*level, played.clone()));
    if let Some((level, played)) = played {
        if let Some(peer) = lock(&peers(&app).peers)?.get_mut(&desktop_id) {
            peer.connection = Some(Connection::Played(played));
            peer.state = State::Connected { level: Some(level) };
        }
        changed(&app, None);
        return Ok(Value::Null);
    }
    let (key, name) = match me(&app) {
        Ok(me) => me,
        Err(err) => {
            set_state(&app, &desktop_id, generation, State::Off);
            return Err(err);
        }
    };
    // The key it first answered with is the one it must keep answering with.
    let remembered = {
        let remote = app.state::<super::Remote>();
        let mut store = lock(&remote.store)?;
        match store.peer(&desktop_id).map(|peer| peer.key.clone()) {
            Some(key) => key,
            None => {
                store.remember_peer(&desktop_id, &info.name, &info.public_key);
                info.public_key.clone()
            }
        }
    };
    // (Not connecting after all: said so, rather than left showing Connecting for good)
    if let Err(reason) = super::service::save_store(&app).await {
        set_state(&app, &desktop_id, generation, State::Failed { reason: reason.clone() });
        return Err(reason);
    }
    if remembered != info.public_key {
        set_state(&app, &desktop_id, generation, State::KeyChanged);
        changed(
            &app,
            Some((
                &format!(
                    "{}'s key changed, so Task Proxy didn't connect to it. If you reinstalled Task Proxy there, trust its new key in Tools, Account, under Remote Connections.",
                    info.name
                ),
                "warning",
            )),
        );
        return Ok(Value::Null);
    }
    let signal = match signal(&app).await {
        Ok(signal) => signal,
        Err(reason) => {
            set_state(&app, &desktop_id, generation, State::Failed { reason: reason.clone() });
            return Err(reason);
        }
    };
    changed(&app, None);
    let task = {
        let app = app.clone();
        let desktop_id = desktop_id.clone();
        crate::app::spawn(async move {
            connect(&app, signal.as_ref(), &key, &name, &desktop_id, &remembered, generation).await;
        })
    };
    if let Some(peer) = lock(&peers(&app).peers)?.get_mut(&desktop_id)
        && peer.generation == generation
    {
        peer.task = Some(task);
    }
    Ok(Value::Null)
}

/// Offers until the other computer approves this one (or 10 minutes pass), then keeps the connection.
async fn connect(
    app: &AppCtx,
    signal: &dyn Signal,
    key: &keys::SigningKey,
    name: &str,
    desktop_id: &str,
    peer_key: &str,
    generation: u64,
) {
    let started = std::time::Instant::now();
    loop {
        match client::offer_and_wait(signal, key, name, desktop_id, peer_key).await {
            Ok(Outcome::Approval) if started.elapsed() < APPROVAL_FOR => {
                let first = lock(&peers(app).peers)
                    .ok()
                    .and_then(|peers| peers.get(desktop_id).map(|peer| peer.state != State::Approval))
                    .unwrap_or(false);
                if first {
                    set_state(app, desktop_id, generation, State::Approval);
                }
                sleep(ASK_AGAIN).await;
            }
            Ok(Outcome::Approval) => {
                let reason = String::from("Nobody approved this computer there in 10 minutes. Connect again to ask again.");
                set_state(app, desktop_id, generation, State::Failed { reason });
                return;
            }
            Ok(Outcome::Refused) => {
                set_state(app, desktop_id, generation, State::Refused);
                return;
            }
            Err(reason) => {
                set_state(app, desktop_id, generation, State::Failed { reason });
                return;
            }
            Ok(Outcome::Connected(offerer)) => {
                let link = Arc::new(start_link(app, desktop_id, generation, *offerer));
                let level = level_of(&link).await;
                if let Ok(mut peers) = lock(&peers(app).peers)
                    && let Some(peer) = peers.get_mut(desktop_id)
                    && peer.generation == generation
                {
                    peer.connection = Some(Connection::Real(link));
                    peer.state = State::Connected { level };
                }
                changed(app, None);
                // Synced variables catch up with it, when it is approved for sync.
                super::variable_sync::peer_ready(app, desktop_id);
                return;
            }
        }
    }
}

fn start_link(app: &AppCtx, desktop_id: &str, generation: u64, offerer: client::Offerer) -> Link {
    let (events_app, closed_app) = (app.clone(), app.clone());
    let (events_peer, closed_peer) = (desktop_id.to_string(), desktop_id.to_string());
    Link::start(
        offerer,
        move |event, payload| {
            if event == super::variable_sync::AVAILABLE {
                super::variable_sync::peer_ready(&events_app, &events_peer);
                return;
            }
            crate::events::send(
                &events_app,
                EVENT,
                serde_json::json!({ "peer": events_peer, "event": event, "payload": payload }),
            );
        },
        move |reason| set_state(&closed_app, &closed_peer, generation, State::Failed { reason }),
    )
}

/// What the other computer lets this one do: its level in that computer's approved list.
async fn level_of(link: &Link) -> Option<Level> {
    let lists = link.request("remote_browsers", serde_json::json!({}), Vec::new()).await.ok()?;
    lists["approved"]
        .as_array()?
        .iter()
        .find(|entry| entry["current"] == true)
        .and_then(|entry| serde_json::from_value(entry["level"].clone()).ok())
}

/// Ends the connection to `desktop_id`. Its key stays remembered.
pub(crate) async fn peer_disconnect(app: AppCtx, desktop_id: String) -> Result<Value, String> {
    if let Some(peer) = lock(&peers(&app).peers)?.get_mut(&desktop_id) {
        if let Some(task) = peer.task.take() {
            task.abort();
        }
        peer.connection = None;
        peer.generation += 1;
        peer.state = State::Off;
    }
    changed(&app, None);
    Ok(Value::Null)
}

/// Ends the connection to `desktop_id`, and forgets the key remembered for it.
pub(crate) async fn peer_forget(app: AppCtx, desktop_id: String) -> Result<Value, String> {
    peer_disconnect(app.clone(), desktop_id.clone()).await?;
    lock(&app.state::<super::Remote>().store)?.forget_peer(&desktop_id);
    super::service::save_store(&app).await?;
    lock(&peers(&app).peers)?.remove(&desktop_id);
    changed(&app, None);
    Ok(Value::Null)
}

/// Trusts the key `desktop_id` is listed with now, in place of the one remembered, and connects.
pub(crate) async fn peer_trust_key(app: AppCtx, desktop_id: String, code: Option<String>) -> Result<Value, String> {
    lock(&peers(&app).listed)?.retain(|peer| peer.desktop_id != desktop_id);
    let info = listed(&app, &desktop_id).await?;
    same_code(&info, code.as_deref())?;
    lock(&app.state::<super::Remote>().store)?.remember_peer(&desktop_id, &info.name, &info.public_key);
    super::service::save_store(&app).await?;
    peer_connect(app, desktop_id).await
}

/// Sends `cmd` with `args` to the connected computer `peer`, and returns its reply. A command sent while this computer
/// handles one it was sent itself carries the computers that one passed through, then this one (`via`).
pub(crate) async fn peer_request(app: &AppCtx, peer: &str, cmd: &str, args: Value) -> Result<Value, String> {
    let (name, connection) = {
        let peers = lock(&peers(app).peers)?;
        let found = peers.get(peer);
        let connection = found.and_then(|found| match &found.connection {
            Some(Connection::Real(link)) => Some(Connection::Real(link.clone())),
            Some(Connection::Played(played)) => Some(Connection::Played(played.clone())),
            None => None,
        });
        (found.map(|found| found.name.clone()).unwrap_or_else(|| String::from("That computer")), connection)
    };
    match connection {
        // (On a thread of its own, as a reply comes over the network, so a played computer that takes its time
        // holds up nothing here)
        Some(Connection::Played(played)) => {
            let cmd = cmd.to_string();
            crate::app::spawn_blocking(move || played(&cmd, &args)).await.map_err(|err| err.to_string())?
        }
        Some(Connection::Real(link)) => link.request(cmd, args, via_for(app)).await,
        None => Err(format!("{name} isn't connected. Connect to it in Tools, Account, under Remote Connections.")),
    }
}

/// What a command sent on now carries as `via`: the computers the command being handled passed through, then this
/// one.
fn via_for(app: &AppCtx) -> Vec<String> {
    let mut via = super::dispatch::origin();
    if let Some(own) = super::dispatch::own_key(app) {
        via.push(own);
    }
    via
}

/// The computers connected now, by id, with their names.
pub(crate) fn connected(app: &AppCtx) -> Vec<(String, String)> {
    let Ok(peers) = lock(&peers(app).peers) else { return Vec::new() };
    let mut list: Vec<(String, String)> = peers
        .iter()
        .filter(|(_, peer)| {
            matches!(peer.state, State::Connected { .. })
                && match &peer.connection {
                    Some(Connection::Real(link)) => link.is_open(),
                    Some(Connection::Played(_)) => true,
                    None => false,
                }
        })
        .map(|(id, peer)| (id.clone(), peer.name.clone()))
        .collect();
    list.sort_by(|a, b| a.1.cmp(&b.1));
    list
}

/// A remote's address as projects are matched by: without its scheme, user, `.git` ending, or the case of its host,
/// with the scp form's `:` as a `/`, so `git@github.com:Owner/App.git` and `https://github.com/Owner/App` match.
pub(crate) fn remote_key(url: &str) -> String {
    let url = crate::plugins::runtime::without_userinfo(url.trim());
    let (host, path) = match url.split_once("://") {
        // (A port, as in host:22/path, isn't part of where the repo is)
        Some((_, rest)) => {
            let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
            (authority.split(':').next().unwrap_or(authority).to_string(), path.to_string())
        }
        // The scp form, host:path
        None => match url.split_once(':') {
            Some((host, path)) => (host.to_string(), path.to_string()),
            None => (url.clone(), String::new()),
        },
    };
    let path = path.trim_end_matches('/').trim_end_matches(".git").to_string();
    let host = host.to_lowercase();
    format!("{}/{}", host, path.trim_start_matches('/'))
}

/// Every saved project with its git remotes (without user names or passwords), whether it's the one open, and its
/// folder, for another computer to find the project it has too (`remote_projects`).
pub(crate) fn remote_projects(app: &AppCtx) -> Result<Value, String> {
    let saved = lock(app.state::<SharedProjects>())?.clone();
    let open = lock(app.state::<CurrentProject>())?.path.replace('\\', "/");
    let projects: Vec<Value> = saved
        .iter()
        .map(|project| {
            let path = project.path.replace('\\', "/");
            let remotes: Vec<String> = crate::plugins::runtime::git_repos(Path::new(&project.path), None)
                .into_iter()
                .flat_map(|repo| repo.remotes.into_iter().map(|remote| remote.url))
                .collect();
            serde_json::json!({ "name": project.name, "path": path, "open": !open.is_empty() && open == path, "remotes": remotes })
        })
        .collect();
    Ok(serde_json::json!({ "projects": projects }))
}

/// The open project's remotes, as `remote_key`s.
fn open_project_keys(app: &AppCtx) -> Result<Vec<String>, String> {
    let open = lock(app.state::<CurrentProject>())?.path.clone();
    if open.is_empty() {
        return Ok(Vec::new());
    }
    Ok(crate::plugins::runtime::git_repos(Path::new(&open), None)
        .into_iter()
        .flat_map(|repo| repo.remotes.into_iter().map(|remote| remote_key(&remote.url)))
        .collect())
}

/// The project in `projects` (`remote_projects`' answer) that shares a remote with `keys`, the open one first.
pub(crate) fn matching_project(keys: &[String], projects: &Value) -> Option<Value> {
    let shares = |project: &&Value| {
        project["remotes"]
            .as_array()
            .is_some_and(|remotes| remotes.iter().filter_map(Value::as_str).any(|url| keys.contains(&remote_key(url))))
    };
    let list = projects["projects"].as_array()?;
    list.iter()
        .filter(shares)
        .find(|project| project["open"] == true)
        .or_else(|| list.iter().find(shares))
        .cloned()
}

/// The connected computers that have the open project too, by a shared git remote: `[{peer, name, project: {name,
/// path, open}}]`, for "Run on".
pub(crate) async fn peer_matches(app: AppCtx) -> Result<Value, String> {
    let keys = open_project_keys(&app)?;
    let mut matches = Vec::new();
    if keys.is_empty() {
        return Ok(Value::Array(matches));
    }
    for (peer, name) in connected(&app) {
        let Ok(projects) = peer_request(&app, &peer, "remote_projects", serde_json::json!({})).await else {
            continue;
        };
        if let Some(project) = matching_project(&keys, &projects) {
            matches.push(serde_json::json!({
                "peer": peer,
                "name": name,
                "project": { "name": project["name"], "path": project["path"], "open": project["open"] },
            }));
        }
    }
    Ok(Value::Array(matches))
}

#[cfg(any(test, feature = "test-support"))]
/// Plays the computer `name` (id `desktop_id`) on the account, connecting at once at `level` (whether or not Remote
/// Connections is on, since nothing is offered) and answering commands
/// with `answer` (`shell_view::testing::play_peer`). Nothing reaches api.myfi.ws or the network.
pub(crate) fn play(app: &AppCtx, desktop_id: &str, name: &str, level: Level, answer: Played) -> Result<(), String> {
    let info = PeerInfo {
        desktop_id: desktop_id.into(),
        name: name.into(),
        // (A key of its own, as a listed computer has, so it can be allowed)
        public_key: keys::SigningKey::generate()?.public_key(),
        active: true,
        last_seen: Value::Null,
    };
    lock(&peers(app).played)?.insert(desktop_id.into(), (info, level, answer));
    changed(app, None);
    Ok(())
}

#[cfg(feature = "test-support")]
/// Plays one of a played computer's events, as its connection passes them on.
pub(crate) fn play_event(app: &AppCtx, desktop_id: &str, event: &str, payload: Value) {
    crate::events::send(app, EVENT, serde_json::json!({ "peer": desktop_id, "event": event, "payload": payload }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn remotes_match_whichever_way_they_are_written() {
        let same = [
            "https://github.com/StoicDreams/App.git",
            "https://user:token@GitHub.com/StoicDreams/App",
            "git@github.com:StoicDreams/App.git",
            "ssh://git@github.com:22/StoicDreams/App.git",
        ];
        for url in same {
            assert_eq!(remote_key(url), "github.com/StoicDreams/App", "{url}");
        }
        assert_ne!(remote_key("https://github.com/StoicDreams/Other"), remote_key(same[0]));
    }

    #[test]
    fn the_open_project_with_a_shared_remote_is_matched_first() {
        let keys = vec![remote_key("git@github.com:o/app.git")];
        let projects = json!({ "projects": [
            { "name": "Other", "path": "/x", "open": true, "remotes": ["https://github.com/o/other"] },
            { "name": "App copy", "path": "/a2", "open": false, "remotes": ["https://github.com/o/app"] },
            { "name": "App", "path": "/a", "open": true, "remotes": ["https://github.com/o/app"] },
        ] });
        assert_eq!(matching_project(&keys, &projects).unwrap()["path"], "/a");
        let closed = json!({ "projects": [{ "name": "App", "path": "/a", "open": false, "remotes": ["https://github.com/o/app.git"] }] });
        assert_eq!(matching_project(&keys, &closed).unwrap()["open"], false);
        assert!(matching_project(&keys, &json!({ "projects": [] })).is_none());
    }

    #[tokio::test]
    async fn a_saved_projects_remotes_are_listed_without_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("app");
        let repository = git2::Repository::init(&repo).unwrap();
        repository.remote("origin", "https://user:secret@github.com/o/app.git").unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        app.state::<SharedProjects>().lock().unwrap().push(Project::new("App", &repo.to_string_lossy()));
        let listed = remote_projects(&app).unwrap();
        assert_eq!(listed["projects"][0]["name"], "App");
        assert_eq!(listed["projects"][0]["remotes"], json!(["https://github.com/o/app.git"]));
        assert_eq!(listed["projects"][0]["open"], false);
        assert!(!listed.to_string().contains("secret"));
    }

    /// Your Computers says which computers may connect here, and which are asking to; Allow lets one connect with
    /// everything and sync variables, by the key it's listed with, and turning it off undoes both (2026-12-18:
    /// computers were approved by comparing codes, and approved for sync apart).
    #[tokio::test]
    async fn allowing_a_computer_lets_it_connect_and_sync_and_it_shows_in_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        super::super::variable_sync::load(&app).await;
        let remote = app.state::<super::super::Remote>();
        remote.store.lock().unwrap().enabled = true;
        let key = keys::SigningKey::generate().unwrap().public_key();
        play(&app, "d1", "Studio", Level::Work, Arc::new(|_, _| Ok(Value::Null))).unwrap();
        play(&app, "d2", "Laptop", Level::Work, Arc::new(|_, _| Ok(Value::Null))).unwrap();
        lock(&peers(&app).played).unwrap().get_mut("d1").unwrap().0.public_key = key.clone();
        let offer = super::super::signal::Offer { sdp: String::new(), key: key.clone(), name: String::from("Studio"), time: 1, kind: super::super::browsers::Kind::Computer };
        let mut store = remote.store.lock().unwrap().clone();
        remote.waiting.lock().unwrap().decide(&mut store, &offer, super::super::now_ms());
        let listed = peer_list(app.clone()).await.unwrap();
        let (laptop, studio) = (&listed["computers"][0], &listed["computers"][1]);
        assert_eq!((studio["name"].clone(), studio["asking"].clone(), studio["allowed"].clone()), (json!("Studio"), json!(true), json!(false)));
        assert_eq!((laptop["asking"].clone(), laptop["allowed"].clone()), (json!(false), json!(false)));
        assert_eq!(studio["code"], json!(keys::computer_code(&key).unwrap()), "the code Studio shows as its own");

        // (A key listed in place of the one whose code was shown isn't allowed)
        let other = keys::computer_code(&keys::SigningKey::generate().unwrap().public_key());
        assert!(peer_allow(app.clone(), String::from("d1"), true, other).await.unwrap_err().contains("compare the new code"));
        assert!(remote.store.lock().unwrap().find(&key).is_none());
        let listed = peer_allow(app.clone(), String::from("d1"), true, studio["code"].as_str().map(String::from)).await.unwrap();
        assert_eq!((listed["computers"][1]["asking"].clone(), listed["computers"][1]["allowed"].clone()), (json!(false), json!(true)));
        assert_eq!(listed["computers"][1]["lastSynced"], Value::Null, "approved for sync, never synced");
        assert_eq!(remote.store.lock().unwrap().find(&key).map(|a| (a.level, a.kind)), Some((Level::Commit, super::super::browsers::Kind::Computer)));
        let mut store = remote.store.lock().unwrap().clone();
        assert_eq!(remote.waiting.lock().unwrap().decide(&mut store, &offer, super::super::now_ms()), super::super::browsers::Decision::Connect(Level::Commit));
        assert!(super::super::variable_sync::require_sync_computer(&app, &key).is_ok());

        let listed = peer_allow(app.clone(), String::from("d1"), false, None).await.unwrap();
        assert_eq!(listed["computers"][1]["allowed"], false);
        assert!(listed["computers"][1].get("lastSynced").is_none());
        assert!(remote.store.lock().unwrap().find(&key).is_none());
        assert!(super::super::variable_sync::require_sync_computer(&app, &key).is_err());
    }

    #[tokio::test]
    async fn a_played_computer_connects_and_answers_commands() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        app.state::<super::super::Remote>().store.lock().unwrap().enabled = true;
        play(&app, "d1", "Studio", Level::Work, Arc::new(|cmd, args| Ok(json!({ "ran": cmd, "args": args })))).unwrap();
        let listed = peer_list(app.clone()).await.unwrap();
        assert_eq!(listed["computers"][0]["name"], "Studio");
        assert_eq!(listed["computers"][0]["state"], "off");
        assert!(peer_request(&app, "d1", "get_runs", json!({})).await.unwrap_err().contains("isn't connected"));
        peer_connect(app.clone(), String::from("d1")).await.unwrap();
        let listed = peer_list(app.clone()).await.unwrap();
        assert_eq!((listed["computers"][0]["state"].clone(), listed["computers"][0]["level"].clone()), (json!("connected"), json!("work")));
        assert_eq!(peer_request(&app, "d1", "get_runs", json!({ "a": 1 })).await.unwrap(), json!({ "ran": "get_runs", "args": { "a": 1 } }));
        assert_eq!(connected(&app), vec![(String::from("d1"), String::from("Studio"))]);
        peer_disconnect(app.clone(), String::from("d1")).await.unwrap();
        assert!(connected(&app).is_empty());
    }

    #[tokio::test]
    async fn a_command_sent_on_names_where_the_one_handled_came_from_then_this_computer() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let own = super::super::dispatch::own_key(&app).unwrap();
        assert_eq!(via_for(&app), vec![own.clone()], "the desktop's own command starts with this computer");
        let handled = super::super::dispatch::with_origin(vec![String::from("computer-a")], async { via_for(&app) }).await;
        assert_eq!(handled, vec![String::from("computer-a"), own]);
    }

    /// A connection that couldn't begin (here: the computer's key couldn't be remembered, the settings unread) says
    /// why, rather than showing Connecting for good with nothing going on.
    #[tokio::test]
    async fn a_connection_that_could_not_begin_says_why_instead_of_connecting_for_good() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        {
            let mut store = app.state::<super::super::Remote>().store.lock().unwrap();
            store.enabled = true;
            store.unread = true;
        }
        peers(&app).listed.lock().unwrap().push(PeerInfo {
            desktop_id: String::from("d1"),
            name: String::from("Studio"),
            public_key: String::from("studio-key"),
            active: true,
            last_seen: Value::Null,
        });
        let refused = peer_connect(app.clone(), String::from("d1")).await.unwrap_err();
        assert!(refused.contains("couldn't be read"), "{refused}");
        let state = peers(&app).peers.lock().unwrap().get("d1").map(|peer| peer.state.clone());
        assert_eq!(state, Some(State::Failed { reason: refused }));
    }

    /// A connection begun while this app isn't signed in to MyFi says why, rather than showing Connecting for good.
    #[tokio::test]
    async fn a_connection_without_a_sign_in_says_why_instead_of_connecting_for_good() {
        // (MyFi not played, and nobody plays it meanwhile: this test's computer has no sign-in kept)
        let _turn = myfi::play_turn().await;
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        app.state::<super::super::Remote>().store.lock().unwrap().enabled = true;
        peers(&app).listed.lock().unwrap().push(PeerInfo {
            desktop_id: String::from("d1"),
            name: String::from("Studio"),
            public_key: String::from("studio-key"),
            active: true,
            last_seen: Value::Null,
        });
        let refused = peer_connect(app.clone(), String::from("d1")).await.unwrap_err();
        assert!(refused.contains("Sign in"), "{refused}");
        let state = peers(&app).peers.lock().unwrap().get("d1").map(|peer| peer.state.clone());
        assert_eq!(state, Some(State::Failed { reason: refused }));
    }

    #[tokio::test]
    async fn connecting_needs_remote_connections_on() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        assert!(me(&app).err().unwrap().contains("Turn on Remote Connections"));
        app.state::<super::super::Remote>().store.lock().unwrap().enabled = true;
        assert!(me(&app).is_ok());
    }

    #[cfg(feature = "test-support")]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_computer_whose_listed_key_changed_is_not_connected_to_until_trusted() {
        use crate::remote::client::tests::{TwoComputers, desk};
        let dir = tempfile::tempdir().unwrap();
        let desk = desk(&dir.path().join("desk"));
        let (laptop, _) = crate::app::tests::test_app(&dir.path().join("laptop"));
        {
            let mut store = laptop.state::<super::super::Remote>().store.lock().unwrap();
            store.enabled = true;
            store.name = String::from("Laptop");
            // It connected to the desk before, when it had another key.
            store.remember_peer("desk-1", "Studio", "an-older-key");
        }
        use_signal(&laptop, Arc::new(TwoComputers::new(desk.clone(), "desk-1", "Studio")));
        let listed = peer_list(laptop.clone()).await.unwrap();
        assert_eq!(listed["computers"][0]["keyChanged"], true);
        peer_connect(laptop.clone(), String::from("desk-1")).await.unwrap();
        assert_eq!(peer_list(laptop.clone()).await.unwrap()["computers"][0]["state"], "keyChanged");
        assert!(super::super::service::status(&desk).unwrap().waiting.is_empty(), "nothing was offered");

        // Trusted, it offers, and waits for approval there with this computer's code.
        peer_trust_key(laptop.clone(), String::from("desk-1"), None).await.unwrap();
        let waiting = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let waiting = super::super::service::status(&desk).unwrap().waiting;
                if !waiting.is_empty() {
                    break waiting;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the desk is asked");
        let own = laptop.state::<super::super::Remote>().store.lock().unwrap().signing_key().unwrap().public_key();
        assert_eq!(waiting[0].code, keys::browser_code(&own).unwrap());
        assert_eq!(peer_list(laptop.clone()).await.unwrap()["code"], json!(keys::computer_code(&own).unwrap()));
        assert!(!peer_list(laptop.clone()).await.unwrap()["computers"][0]["keyChanged"].as_bool().unwrap());
        peer_disconnect(laptop, String::from("desk-1")).await.unwrap();
    }
}
