//! Turning Remote Connections on and off, asking api.myfi.ws for connection requests, answering them, and the
//! Settings panel's commands.
//!
//! While Remote Connections is on, this computer asks `POST remote/desktop/connections` every 5 seconds, which also
//! shows it as active on www.taskproxy.com. Each request is a browser's signed offer. It is checked (`signal.rs`),
//! its browser looked up (`browsers.rs`), and answered with a signed `ok`, `approval` or `refused`. An `ok` answer
//! carries this computer's WebRTC answer, and the connection is then served directly (`webrtc.rs`).

use super::browsers::{self, Decision, Level, no_such_browser};
use super::dispatch::Caller;
use super::protocol::BrowserMessage;
use super::signal::{self, Offer, Status};
use super::{Remote, audit, keys, now_ms, webrtc};
use crate::prelude::*;
use crate::services::myfi::{self, MyFiApi};
use reqwest::Method;

/// How often to ask for connection requests. The API shows a computer as active for 30 seconds after each.
const POLL: Duration = Duration::from_secs(5);
/// The event the Remote Connections panel and the header's indicator follow.
pub(crate) const CHANGED: &str = "remote-changed";
const SIGN_IN_FIRST: &str =
    "Sign in to your Stoic Dreams account first, from the account button at the top.";

/// Whether api.myfi.ws can be reached, as the panel shows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Reachability {
    pub reachable: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApprovedStatus {
    pub key: String,
    pub name: String,
    pub code: String,
    pub added: u64,
    pub level: Level,
    /// A browser, or another of the account's computers.
    pub kind: browsers::Kind,
    pub connected: bool,
    /// How it reached this computer while connected, such as Direct (same network).
    pub route: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WaitingStatus {
    pub key: String,
    pub name: String,
    pub code: String,
    pub asked: u64,
    pub kind: browsers::Kind,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RefusedStatus {
    pub key: String,
    pub name: String,
    pub code: String,
    pub refused: u64,
}

/// Everything the Remote Connections panel shows.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteStatus {
    pub enabled: bool,
    /// What this computer is called on www.taskproxy.com, or its host name before one is chosen.
    pub name: String,
    pub desktop_id: Option<String>,
    pub reachability: Reachability,
    pub approved: Vec<ApprovedStatus>,
    pub waiting: Vec<WaitingStatus>,
    /// Browsers refused in the last 10 minutes, which can be allowed to ask again.
    pub refused: Vec<RefusedStatus>,
    /// Whether the computer is kept from sleeping while Remote Connections is on.
    pub keep_awake: bool,
    /// Whether it is kept awake right now, and why not when that failed.
    pub awake: bool,
    pub awake_error: Option<String>,
}

/// Something the window shows in the Alerts panel, as well as a desktop notification.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Notice {
    pub text: String,
    pub severity: &'static str,
}

fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, String> {
    mutex.lock().map_err(|err| err.to_string())
}

/// A connection request from api.myfi.ws: a browser's offer, given once.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConnectionRequest {
    pub connection_id: String,
    pub offer: String,
}

#[derive(Debug, PartialEq)]
pub(crate) enum ApiError {
    /// Remote Connections is off for this computer on api.myfi.ws, for example because its sign-in ended.
    Off,
    /// api.myfi.ws couldn't be reached, or answered with something else.
    Failed(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::Off => f.write_str("Remote Connections is off for this computer."),
            ApiError::Failed(reason) => f.write_str(reason),
        }
    }
}

fn failed(status: u16, text: &str, general: &str) -> ApiError {
    let text = text.trim();
    ApiError::Failed(if text.is_empty() {
        format!("{} (api.myfi.ws answered {}.)", general, status)
    } else {
        text.to_string()
    })
}

fn unexpected() -> ApiError {
    ApiError::Failed(String::from(
        "api.myfi.ws answered with something unexpected.",
    ))
}

/// `POST remote/desktop`: turns Remote Connections on for this computer, or renames it. Returns its id.
pub(crate) async fn register(
    api: &MyFiApi,
    name: &str,
    public_key: &str,
) -> Result<String, ApiError> {
    let body = serde_json::json!({ "name": name, "publicKey": public_key });
    let (status, text) = api
        .send(Method::POST, "remote/desktop", Some(body))
        .await
        .map_err(ApiError::Failed)?;
    match status {
        200 => serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|json| json.get("desktopId")?.as_str().map(String::from))
            .filter(|id| !id.is_empty())
            .ok_or_else(unexpected),
        401 => Err(ApiError::Failed(String::from(SIGN_IN_FIRST))),
        _ => Err(failed(
            status,
            &text,
            "Remote Connections could not be turned on.",
        )),
    }
}

/// `POST remote/desktop/connections`: the browsers waiting to connect, each given once.
pub(crate) async fn connections(api: &MyFiApi) -> Result<Vec<ConnectionRequest>, ApiError> {
    let (status, text) = api
        .send(
            Method::POST,
            "remote/desktop/connections",
            Some(serde_json::json!({})),
        )
        .await
        .map_err(ApiError::Failed)?;
    match status {
        200 => serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|json| serde_json::from_value(json.get("connections")?.clone()).ok())
            .ok_or_else(unexpected),
        // The sign-in ended, or Remote Connections was turned off for this computer from www.taskproxy.com.
        401 | 404 => Err(ApiError::Off),
        _ => Err(failed(
            status,
            &text,
            "Connection requests could not be read.",
        )),
    }
}

/// `POST remote/desktop/answer`: this computer's answer to a connection request.
pub(crate) async fn send_answer(
    api: &MyFiApi,
    connection_id: &str,
    answer: &str,
) -> Result<(), ApiError> {
    let body = serde_json::json!({ "connectionId": connection_id, "answer": answer });
    let (status, text) = api
        .send(Method::POST, "remote/desktop/answer", Some(body))
        .await
        .map_err(ApiError::Failed)?;
    match status {
        200 => Ok(()),
        _ => Err(failed(status, &text, "The answer could not be sent.")),
    }
}

/// `DELETE remote/desktop`: turns Remote Connections off for this computer. The API finds the computer by the
/// app's sign-in, and needs the field all the same.
pub(crate) async fn unregister(api: &MyFiApi, desktop_id: &str) -> Result<(), ApiError> {
    let body = serde_json::json!({ "desktopId": desktop_id });
    let (status, text) = api
        .send(Method::DELETE, "remote/desktop", Some(body))
        .await
        .map_err(ApiError::Failed)?;
    match status {
        200 => Ok(()),
        _ => Err(failed(
            status,
            &text,
            "Remote Connections could not be turned off.",
        )),
    }
}

/// `GET remote/servers`: the STUN servers, each as `host:port`, and the TURN servers with their credentials. Read
/// before each connection, since the list and the relay's credentials change.
pub(crate) async fn ice_servers(api: &MyFiApi) -> Result<webrtc::IceServers, ApiError> {
    let (status, text) = api
        .send(Method::GET, "remote/servers", None)
        .await
        .map_err(ApiError::Failed)?;
    match status {
        200 => serde_json::from_str::<Value>(&text)
            .map(|json| webrtc::IceServers::read(&json))
            .map_err(|_| unexpected()),
        _ => Err(failed(status, &text, "The server list could not be read.")),
    }
}

/// `GET remote/desktop/peers`: the account's other computers with Remote Connections on, never this one.
pub(crate) async fn peers(api: &MyFiApi) -> Result<Vec<super::client::PeerInfo>, ApiError> {
    let (status, text) = api
        .send(Method::GET, "remote/desktop/peers", None)
        .await
        .map_err(ApiError::Failed)?;
    match status {
        200 => serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|json| serde_json::from_value(json.get("desktops")?.clone()).ok())
            .ok_or_else(unexpected),
        401 => Err(ApiError::Failed(String::from(SIGN_IN_FIRST))),
        _ => Err(failed(status, &text, "Your other computers could not be listed.")),
    }
}

/// `POST remote/desktop/connect`: sends this computer's offer to the computer `desktop_id`, and returns the
/// connection request's id.
pub(crate) async fn connect_peer(api: &MyFiApi, desktop_id: &str, offer: &str) -> Result<String, ApiError> {
    let body = serde_json::json!({ "desktopId": desktop_id, "offer": offer });
    let (status, text) = api
        .send(Method::POST, "remote/desktop/connect", Some(body))
        .await
        .map_err(ApiError::Failed)?;
    match status {
        200 => serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|json| json.get("connectionId")?.as_str().map(String::from))
            .filter(|id| !id.is_empty())
            .ok_or_else(unexpected),
        401 => Err(ApiError::Failed(String::from(SIGN_IN_FIRST))),
        404 => Err(ApiError::Failed(String::from(
            "That computer isn't on: its Remote Connections is off, or it isn't on your account.",
        ))),
        429 => Err(ApiError::Failed(String::from(
            "Too many requests are waiting for that computer. Try again in a few minutes.",
        ))),
        _ => Err(failed(status, &text, "The connection request could not be sent.")),
    }
}

/// `GET remote/desktop/connect`: the other computer's answer, given once, or None while it hasn't answered.
pub(crate) async fn peer_answer(api: &MyFiApi, connection_id: &str) -> Result<Option<String>, ApiError> {
    // (An id as the API gives them: letters, digits and hyphens, so nothing else reaches the address)
    if connection_id.is_empty() || !connection_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(unexpected());
    }
    let (status, text) = api
        .send(Method::GET, &format!("remote/desktop/connect?connectionId={connection_id}"), None)
        .await
        .map_err(ApiError::Failed)?;
    match status {
        200 => serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|json| json.get("answer")?.as_str().map(String::from))
            .map(Some)
            .ok_or_else(unexpected),
        202 => Ok(None),
        404 => Err(ApiError::Failed(String::from("The connection request ended before the other computer answered."))),
        _ => Err(failed(status, &text, "The other computer's answer could not be read.")),
    }
}

/// A computer's name as www.taskproxy.com lists it: one line of 1 to 100 characters, without the characters MyFi
/// refuses in names.
pub(crate) fn computer_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(String::from("Name this computer in 1 to 100 characters."));
    }
    if name
        .chars()
        .any(|c| c.is_control() || "<>\"&`{}".contains(c))
    {
        return Err(String::from(
            "A computer's name can't have < > \" & ` { } in it.",
        ));
    }
    Ok(name.to_string())
}

fn host_name(app: &AppCtx) -> String {
    myfi::computer_name(crate::os::of(app).host_name())
}

/// What this computer is called: the name chosen for Remote Connections, or its host name.
pub(crate) fn this_computer_name(app: &AppCtx) -> String {
    let name = app.state::<Remote>().store.lock().map(|store| store.name.clone()).unwrap_or_default();
    if name.trim().is_empty() { host_name(app) } else { name }
}

/// What the panel shows now.
pub(crate) fn status(app: &AppCtx) -> Result<RemoteStatus, String> {
    let remote = app.state::<Remote>();
    let store = lock(&remote.store)?.clone();
    let (waiting, refused) = {
        let mut waiting = lock(&remote.waiting)?;
        (waiting.list(now_ms()), waiting.refused(now_ms()))
    };
    let routes = remote.routes();
    let code = |key: &str| keys::browser_code(key).unwrap_or_default();
    Ok(RemoteStatus {
        enabled: store.enabled,
        name: if store.name.is_empty() {
            host_name(app)
        } else {
            store.name.clone()
        },
        desktop_id: store.desktop_id.clone(),
        reachability: lock(&remote.reachability)?.clone(),
        approved: store
            .approved
            .iter()
            .map(|browser| ApprovedStatus {
                key: browser.key.clone(),
                name: browser.name.clone(),
                code: code(&browser.key),
                added: browser.added,
                level: browser.level,
                kind: browser.kind,
                connected: routes.contains_key(&browser.key),
                route: routes
                    .get(&browser.key)
                    .filter(|route| !route.is_empty())
                    .cloned(),
            })
            .collect(),
        waiting: waiting
            .iter()
            .map(|request| WaitingStatus {
                key: request.key.clone(),
                name: request.name.clone(),
                code: code(&request.key),
                asked: request.asked,
                kind: request.kind,
            })
            .collect(),
        refused: refused
            .iter()
            .map(|browser| RefusedStatus {
                key: browser.key.clone(),
                name: browser.name.clone(),
                code: code(&browser.key),
                refused: browser.refused,
            })
            .collect(),
        keep_awake: !store.allow_sleep,
        awake: lock(&remote.awake)?.is_some(),
        awake_error: lock(&remote.awake_error)?.clone(),
    })
}

/// Keeps the computer awake while Remote Connections is on and that is wanted, and lets it sleep otherwise.
fn apply_awake(app: &AppCtx) {
    let remote = app.state::<Remote>();
    let wanted = remote
        .store
        .lock()
        .is_ok_and(|store| store.enabled && !store.allow_sleep);
    let Ok(mut awake) = remote.awake.lock() else {
        return;
    };
    if !wanted {
        awake.take();
        if let Ok(mut error) = remote.awake_error.lock() {
            *error = None;
        }
        return;
    }
    if awake.is_some() {
        return;
    }
    let held = crate::os::of(app).keep_awake();
    if let Ok(mut error) = remote.awake_error.lock() {
        *error = held.as_ref().err().cloned();
    }
    *awake = held.ok();
}

/// Tells the window that something the panel shows changed, with a notice to raise if there is one.
/// Names this computer `name` for Remote Connections, on or off (a recording's, never this computer's own name).
#[cfg(feature = "test-support")]
pub(crate) fn play_name(app: &AppCtx, name: &str) -> Result<(), String> {
    lock(&app.state::<Remote>().store)?.name = name.to_string();
    changed(app, None);
    Ok(())
}

/// Shows Remote Connections on, without registering anywhere: for recordings and tests.
#[cfg(feature = "test-support")]
pub(crate) fn play_on(app: &AppCtx) -> Result<(), String> {
    lock(&app.state::<Remote>().store)?.enabled = true;
    changed(app, None);
    Ok(())
}

/// A browser named `name` asks to connect for the first time, and is added, as a played one would be (see
/// `shell_view::testing::play_browser_asking`).
#[cfg(feature = "test-support")]
pub(crate) fn play_browser_asking(app: &AppCtx, name: &str) -> Result<(), String> {
    let key = keys::SigningKey::generate()?.public_key();
    let remote = app.state::<Remote>();
    let offer = Offer { sdp: String::new(), key, name: name.to_string(), time: now_ms(), kind: browsers::Kind::Browser };
    lock(&remote.waiting)?.decide(&mut *lock(&remote.store)?, &offer, now_ms());
    changed(app, None);
    Ok(())
}

/// Tells the window and connected browsers the lists changed, with no notice.
pub(crate) fn changed_now(app: &AppCtx) {
    changed(app, None);
}

fn changed(app: &AppCtx, notice: Option<Notice>) {
    if let Some(notice) = &notice {
        app.host()
            .notify("Task Proxy Remote Connections", &notice.text);
    }
    // Connected browsers redraw their lists too. A notice is for the computer's own screen.
    crate::events::send_redacted(
        app,
        CHANGED,
        serde_json::json!({ "notice": notice }),
        || Some(serde_json::json!({ "notice": null })),
    );
}

/// Saves Remote Connections' settings as they are now, once every save of them begun before has been written: each
/// copying the settings and writing on its own, an older copy written last brought back a browser just removed, or
/// the level one had before it was lowered, at the next start.
async fn save(app: &AppCtx) -> Result<(), String> {
    crate::appdata::in_save_order(app, browsers::FILE, async {
        let store = lock(&app.state::<Remote>().store)?.clone();
        browsers::save(app, &store).await
    })
    .await
}

/// Saves Remote Connections' settings, as after remembering another computer's key (`peers.rs`).
pub(crate) async fn save_store(app: &AppCtx) -> Result<(), String> {
    save(app).await
}

/// Turns Remote Connections on under `name`, or renames this computer when it is already on. The signing key is
/// made the first time. Browsers approved before keep working.
pub(crate) async fn turn_on(app: &AppCtx, name: &str) -> Result<(), String> {
    let name = computer_name(name)?;
    // A recording's MyFi: on without registering (nothing reaches api.myfi.ws)
    if let Some(account) = myfi::played() {
        account.ok_or_else(|| String::from(SIGN_IN_FIRST))?;
        {
            let remote = app.state::<Remote>();
            let mut store = lock(&remote.store)?;
            store.signing_key()?;
            store.enabled = true;
            store.name = name;
            store.desktop_id = Some(String::from("recording"));
        }
        save(app).await?;
        changed(app, None);
        return Ok(());
    }
    let api = myfi::signed_in_api()
        .await
        .ok_or_else(|| String::from(SIGN_IN_FIRST))?;
    let key = {
        let remote = app.state::<Remote>();
        let mut store = lock(&remote.store)?;
        if store.unread {
            return Err(String::from(
                "Remote Connections' saved settings couldn't be read, so it can't be turned on. Restart Task Proxy to try again.",
            ));
        }
        store.signing_key()?
    };
    // The key is saved before it is sent, so the one browsers remember is never lost to a failed save.
    save(app).await?;
    let desktop_id = register(&api, &name, &key.public_key())
        .await
        .map_err(|err| err.to_string())?;
    myfi::keep_cookies(&api).await;
    {
        let remote = app.state::<Remote>();
        let mut store = lock(&remote.store)?;
        store.enabled = true;
        store.name = name;
        store.desktop_id = Some(desktop_id.clone());
    }
    save(app).await?;
    apply_awake(app);
    start_polling(app, api, desktop_id);
    changed(app, None);
    Ok(())
}

/// Stops asking for requests and ends every connection and every browser's screens, as turning off and signing out do.
fn stop(app: &AppCtx, abort_poller: bool) {
    let remote = app.state::<Remote>();
    if let Ok(mut poller) = remote.poller.lock()
        && let Some(poller) = poller.take()
        && abort_poller
    {
        poller.abort();
    }
    if let Ok(mut store) = remote.store.lock() {
        store.enabled = false;
        store.desktop_id = None;
    }
    if let Ok(mut waiting) = remote.waiting.lock() {
        waiting.clear();
    }
    remote.disconnect_all();
    if let Ok(mut reachability) = remote.reachability.lock() {
        *reachability = Reachability::default();
    }
    // Off, so the computer may sleep again
    if let Ok(mut awake) = remote.awake.lock() {
        awake.take();
    }
    if let Ok(mut error) = remote.awake_error.lock() {
        *error = None;
    }
    // (A screen's commands are refused once off, so nothing is left for one to do)
    super::screens::close_all(app);
}

/// Turns Remote Connections off: stops asking for requests, ends every connection, and removes this computer from
/// api.myfi.ws so browsers no longer list it. Approved browsers and this computer's key are kept for next time.
pub(crate) async fn turn_off(app: &AppCtx) -> Result<(), String> {
    let remote = app.state::<Remote>();
    let desktop_id = lock(&remote.store)?.desktop_id.clone();
    stop(app, true);
    if let Some(desktop_id) = desktop_id
        && let Some(api) = myfi::signed_in_api().await
    {
        // Off here either way. If the API can't be reached, the computer stops showing as active within 30 seconds.
        let _ = unregister(&api, &desktop_id).await;
        myfi::keep_cookies(&api).await;
    }
    save(app).await?;
    changed(app, None);
    Ok(())
}

/// The app signed out of MyFi, which removes this computer from api.myfi.ws: Remote Connections turns off here too.
pub(crate) async fn signed_out(app: &AppCtx) {
    let Some(remote) = app.try_state::<Remote>() else {
        return;
    };
    if !remote.store.lock().is_ok_and(|store| store.enabled) {
        return;
    }
    stop(app, true);
    let _ = save(app).await;
    changed(app, None);
}

/// Starts asking for requests again at startup, if Remote Connections was on. Signed out, it turns off.
pub(crate) async fn resume(app: AppCtx) {
    let (enabled, desktop_id) = match app.state::<Remote>().store.lock() {
        Ok(store) => (store.enabled, store.desktop_id.clone()),
        Err(_) => return,
    };
    if !enabled {
        return;
    }
    let (Some(api), Some(desktop_id)) = (myfi::signed_in_api().await, desktop_id) else {
        went_off(&app, false).await;
        return;
    };
    apply_awake(&app);
    start_polling(&app, api, desktop_id);
    changed(&app, None);
}

fn start_polling(app: &AppCtx, api: MyFiApi, desktop_id: String) {
    let remote = app.state::<Remote>();
    let Ok(mut poller) = remote.poller.lock() else {
        return;
    };
    if let Some(old) = poller.take() {
        old.abort();
    }
    let app = app.clone();
    *poller = Some(crate::app::spawn(async move {
        poll(app, Arc::new(api), desktop_id).await;
    }));
}

/// How many connection requests are answered at once.
const MOST_ANSWERED_AT_ONCE: usize = 16;

/// Asks for connection requests until Remote Connections is turned off.
async fn poll(app: AppCtx, api: Arc<MyFiApi>, desktop_id: String) {
    let answering = Arc::new(tokio::sync::Semaphore::new(MOST_ANSWERED_AT_ONCE));
    loop {
        let reachability = match connections(&api).await {
            Ok(requests) => {
                for request in requests {
                    // Each is answered on its own, so one that waits for the STUN server doesn't hold up the rest.
                    // (Past the most at once, the next waits for one to be answered)
                    let Ok(place) = answering.clone().acquire_owned().await else { return };
                    let (app, api, desktop_id) = (app.clone(), api.clone(), desktop_id.clone());
                    crate::app::spawn(async move {
                        let _place = place;
                        answer_request(&app, &api, &desktop_id, request).await;
                    });
                }
                Reachability {
                    reachable: true,
                    error: None,
                }
            }
            Err(ApiError::Off) => {
                went_off(&app, true).await;
                return;
            }
            Err(ApiError::Failed(reason)) => Reachability {
                reachable: false,
                error: Some(reason),
            },
        };
        // The API renews its cookie as it is used, and what it set last is what the next start needs.
        myfi::keep_cookies(&api).await;
        let changed_now = app
            .state::<Remote>()
            .reachability
            .lock()
            .is_ok_and(|mut current| {
                let differs = *current != reachability;
                *current = reachability;
                differs
            });
        if changed_now {
            changed(&app, None);
        }
        sleep(POLL).await;
    }
}

/// api.myfi.ws no longer has this computer, for example because the app's sign-in ended: Remote Connections turns
/// off here too. `from_poller` when this runs inside the loop that asks for requests, which then ends by itself.
async fn went_off(app: &AppCtx, from_poller: bool) {
    stop(app, !from_poller);
    let _ = save(app).await;
    changed(
        app,
        Some(Notice {
            text: String::from(
                "Remote Connections turned off: this computer is no longer signed in for it. Sign in and turn it on again in Settings.",
            ),
            severity: "warning",
        }),
    );
}

/// What to answer a connection request, before any WebRTC: the status, the offer when it was read, and the hash of
/// its SDP for the answer's signature.
pub(crate) struct Checked {
    pub decision: Decision,
    pub offer: Option<Offer>,
    pub offer_sdp_hash: String,
    /// Why it was refused, for the log.
    pub refusal: Option<&'static str>,
}

/// Checks a request's offer and looks its browser up.
pub(crate) fn check_request(
    store: &mut browsers::Store,
    waiting: &mut browsers::Waiting,
    offer: &str,
    desktop_id: &str,
    now: u64,
) -> Checked {
    match signal::read_offer(offer, desktop_id, now) {
        Ok(offer) => {
            let decision = waiting.decide(store, &offer, now);
            Checked {
                decision,
                offer_sdp_hash: offer.sdp_hash(),
                refusal: (decision == Decision::Refused)
                    .then_some("This browser was refused, or too many are waiting."),
                offer: Some(offer),
            }
        }
        Err(refusal) => Checked {
            decision: Decision::Refused,
            offer: None,
            offer_sdp_hash: refusal.sdp_hash,
            refusal: Some(refusal.reason),
        },
    }
}

/// Where this computer's answers go and what it offers in them: api.myfi.ws, or a test's stand-in.
pub(crate) trait Answering: Send + Sync {
    fn send_answer(&self, connection_id: String, answer: String) -> crate::app::BoxFuture<'_, Result<(), String>>;
    /// The STUN and TURN servers, read for each connection. Without them, the connection still works on the same
    /// network.
    fn servers(&self) -> crate::app::BoxFuture<'_, webrtc::Servers>;
    fn addresses(&self) -> Vec<std::net::IpAddr>;
}

struct ApiAnswering<'a>(&'a MyFiApi);

impl Answering for ApiAnswering<'_> {
    fn send_answer(&self, connection_id: String, answer: String) -> crate::app::BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { send_answer(self.0, &connection_id, &answer).await.map_err(|err| err.to_string()) })
    }
    fn servers(&self) -> crate::app::BoxFuture<'_, webrtc::Servers> {
        Box::pin(async move {
            match ice_servers(self.0).await {
                Ok(servers) => servers.resolve().await,
                Err(_) => webrtc::Servers::default(),
            }
        })
    }
    fn addresses(&self) -> Vec<std::net::IpAddr> {
        webrtc::local_addresses()
    }
}

/// What this computer says when it refused a request that failed its checks: why, and what usually causes it.
fn refusal_notice(reason: &str) -> String {
    let reason = reason.trim_end_matches('.');
    format!(
        "Remote Connections refused a request to connect to this computer: {reason}. If it was one of your computers, check that both run the same version of Task Proxy and that their clocks are right."
    )
}

/// Answers one connection request, and serves the connection when its browser is approved.
async fn answer_request(app: &AppCtx, api: &MyFiApi, desktop_id: &str, request: ConnectionRequest) {
    answer_with(app, desktop_id, request, &ApiAnswering(api)).await;
}

/// Answers one connection request through `answering`, and serves the connection when its browser (or computer) is
/// approved.
pub(crate) async fn answer_with(app: &AppCtx, desktop_id: &str, request: ConnectionRequest, answering: &dyn Answering) {
    let remote = app.state::<Remote>();
    let checked = {
        let (Ok(mut store), Ok(mut waiting)) = (remote.store.lock(), remote.waiting.lock()) else {
            return;
        };
        if !store.enabled {
            return;
        }
        check_request(&mut store, &mut waiting, &request.offer, desktop_id, now_ms())
    };
    // A browser asking for the first time was added: kept, so it connects again without asking
    if checked.decision == Decision::Added
        && let Err(reason) = save(app).await
    {
        remote.record("", "A browser", "connect", Err(reason));
        return;
    }
    let Ok(key) = lock(&remote.store).and_then(|mut store| store.signing_key()) else {
        return;
    };
    let (browser_key, browser_name) = checked
        .offer
        .as_ref()
        .map(|offer| (offer.key.clone(), offer.name.clone()))
        .unwrap_or_else(|| (String::new(), String::from("Unknown browser")));
    let reply = |status: Status, sdp: Option<String>| {
        let answer = signal::answer(
            &key,
            &request.connection_id,
            status,
            &checked.offer_sdp_hash,
            sdp.as_deref(),
        );
        let connection_id = request.connection_id.clone();
        async move {
            match answer {
                Ok(answer) => answering.send_answer(connection_id, answer).await,
                Err(err) => Err(err),
            }
        }
    };
    // (An offer that failed its checks, as opposed to one from a browser refused here on purpose)
    let failed_check = checked.offer.is_none();
    let (level, offer) = match (checked.decision, checked.offer) {
        (Decision::Connect(level), Some(offer)) => (level, offer),
        (Decision::Added, Some(offer)) => (Level::Commit, offer),
        (Decision::Approval { new }, offer) => {
            let _ = reply(Status::Approval, None).await;
            if new {
                let _ = offer;
                changed(
                    app,
                    Some(Notice {
                        text: format!(
                            "Your computer {browser_name} is asking to connect to this computer. To let it, turn on Allow for it in Tools, Account, Remote Connections, under Your Computers."
                        ),
                        severity: "info",
                    }),
                );
            }
            return;
        }
        _ => {
            let reason = checked.refusal.unwrap_or("Refused.");
            remote.record(&browser_key, &browser_name, "connect", Err(reason.to_string()));
            let _ = reply(Status::Refused, None).await;
            // Said here too, since the one asking is only told it was refused (2026-12-09: two computers on
            // different versions refused each other, and neither said why)
            if failed_check {
                changed(app, Some(Notice { text: refusal_notice(reason), severity: "warning" }));
            }
            return;
        }
    };
    let servers = answering.servers().await;
    let answered = match webrtc::answer_offer(&offer.sdp, &answering.addresses(), &servers).await {
        Ok(answered) => answered,
        Err(reason) => {
            let notice = refusal_notice(&format!("{}'s connection couldn't be set up: {reason}", offer.name));
            remote.record(&browser_key, &browser_name, "connect", Err(reason));
            let _ = reply(Status::Refused, None).await;
            changed(app, Some(Notice { text: notice, severity: "warning" }));
            return;
        }
    };
    if let Err(reason) = reply(Status::Ok, Some(answered.answer.clone())).await {
        remote.record(&browser_key, &browser_name, "connect", Err(reason));
        return;
    }
    let hooks = AppHooks {
        app: app.clone(),
        caller: Caller {
            key: offer.key,
            name: offer.name,
            level,
        },
    };
    crate::app::spawn(webrtc::serve(answered, hooks));
}

/// A connection's place in the app: the gateway, the approved browser's record, the log, and the panel.
struct AppHooks {
    app: AppCtx,
    caller: Caller,
}

impl webrtc::Hooks for AppHooks {
    fn open(&mut self, route: &str) -> (u64, super::Outgoing) {
        let remote = self.app.state::<Remote>();
        // The browser as it is now, since it may have been removed or its level changed since its offer, and
        // Remote Connections may have been turned off while it connected. The store stays locked until the
        // connection is in place, so a removal or Turn Off either comes first, and this refuses, or comes after,
        // and ends this connection with the rest.
        let opened = remote.store.lock().ok().and_then(|store| {
            let browser = store.find(&self.caller.key).filter(|_| store.enabled)?;
            self.caller.level = browser.level;
            Some(remote.open(self.caller.clone()))
        });
        let Some((id, outgoing)) = opened else {
            // What it is sent ends at once, which ends the connection.
            return (0, super::Outgoing::ended());
        };
        remote.set_route(id, route);
        remote.record(&self.caller.key, &self.caller.name, "connect", Ok(()));
        changed(
            &self.app,
            Some(Notice {
                text: format!("{} connected: {}.", self.caller.name, route),
                severity: "info",
            }),
        );
        (id, outgoing)
    }

    fn message(&mut self, id: u64, message: BrowserMessage) {
        super::receive(&self.app, id, message);
    }

    fn closed(&mut self, id: Option<u64>, reason: &str) {
        let remote = self.app.state::<Remote>();
        match id {
            Some(id) => {
                remote.close(id);
                remote.record(&self.caller.key, &self.caller.name, "disconnect", Ok(()));
            }
            None => {
                remote.record(&self.caller.key, &self.caller.name, "connect", Err(reason.into()));
                // Said on this computer too, when one of the account's computers couldn't connect (2026-12-18: only
                // the one connecting said so)
                if self.other() == "the other computer" {
                    changed(&self.app, Some(Notice { text: format!("{} couldn't connect to this computer. {reason}", self.caller.name), severity: "warning" }));
                    return;
                }
            }
        }
        changed(&self.app, None);
    }

    fn other(&self) -> &'static str {
        let computer = lock(&self.app.state::<Remote>().store)
            .ok()
            .and_then(|store| store.find(&self.caller.key).map(|known| known.kind == browsers::Kind::Computer))
            .unwrap_or(false);
        if computer { "the other computer" } else { "the browser" }
    }
}

/// The approved and waiting browsers as `remote_browsers` gives them. `current` is the key of the browser asking.
pub(crate) fn browser_lists(app: &AppCtx, current: Option<&str>) -> Result<Value, String> {
    let remote = app.state::<Remote>();
    let store = lock(&remote.store)?;
    let waiting = lock(&remote.waiting)?.list(now_ms());
    Ok(browsers::lists(&store, &waiting, current))
}

/// Approves a waiting browser, and returns the lists after it. `by` is the connected browser that approved it, or
/// None for this computer's own window.
pub(crate) async fn approve_browser(
    app: &AppCtx,
    key: &str,
    by: Option<&Caller>,
) -> Result<Value, String> {
    let remote = app.state::<Remote>();
    let now = now_ms();
    let request = lock(&remote.waiting)?.take(key, now).ok_or_else(|| {
        String::from("That browser is no longer waiting. Ask it to connect again.")
    })?;
    lock(&remote.store)?.approve_kind(&request.key, &request.name, request.kind, now);
    remote.record(&request.key, &request.name, "approved", Ok(()));
    save(app).await?;
    changed(
        app,
        by.map(|by| Notice {
            text: format!("{} approved {} to connect.", by.name, request.name),
            severity: "info",
        }),
    );
    browser_lists(app, by.map(|by| by.key.as_str()))
}

/// A browser can't remove one that may do more than it can, so a View browser can't lock out the browsers that can
/// work or commit. It can always remove itself, and the computer can remove any.
fn may_remove(by: Option<&Caller>, browser: &super::browsers::Approved) -> Result<(), String> {
    match by {
        Some(by) if browser.key != by.key && browser.level > by.level => Err(format!(
            "{} can do more than this browser, so only the computer or a browser at its level can remove it.",
            browser.name
        )),
        _ => Ok(()),
    }
}

/// Removes an approved browser, which ends its connection, or refuses a waiting one. Returns the lists after it.
pub(crate) async fn remove_browser(
    app: &AppCtx,
    key: &str,
    by: Option<&Caller>,
) -> Result<Value, String> {
    let remote = app.state::<Remote>();
    let removed = {
        let mut store = lock(&remote.store)?;
        let browser = store.find(key).cloned();
        if let Some(browser) = &browser {
            may_remove(by, browser)?;
        }
        store.remove(key);
        browser
    };
    match &removed {
        Some(browser) => {
            // A browser removed stays out for 10 minutes, as it would be added again the next time it asked
            if browser.kind == browsers::Kind::Browser {
                lock(&remote.waiting)?.block(key, &browser.name, now_ms());
            }
            remote.disconnect_browser(key);
            // (Its screens' commands are refused from now on, so nothing is left for them to do)
            super::screens::close_browser(app, key);
            remote.record(key, &browser.name, "removed", Ok(()));
            save(app).await?;
        }
        None => {
            if !lock(&remote.waiting)?.refuse(key, now_ms()) {
                return Err(no_such_browser());
            }
        }
    }
    changed(
        app,
        by.zip(removed.as_ref()).map(|(by, browser)| Notice {
            text: format!(
                "{} removed {} from this computer's browsers.",
                by.name, browser.name
            ),
            severity: "info",
        }),
    );
    browser_lists(app, by.map(|by| by.key.as_str()))
}

/// What the Remote Connections panel shows.
pub(crate) async fn remote_status(app: AppCtx) -> Result<RemoteStatus, String> {
    status(&app)
}

/// Turns Remote Connections on under a name for this computer, renames it when it is already on, or turns it off.
pub(crate) async fn remote_set_enabled(
    app: AppCtx,
    enabled: bool,
    name: Option<String>,
) -> Result<RemoteStatus, String> {
    if enabled {
        turn_on(&app, &name.unwrap_or_default()).await?;
    } else {
        turn_off(&app).await?;
    }
    status(&app)
}

/// Lets a refused browser ask to connect again. Its next request waits for approval as a new browser's does.
pub(crate) async fn remote_browser_allow(app: AppCtx, key: String) -> Result<RemoteStatus, String> {
    if !lock(&app.state::<Remote>().waiting)?.allow(&key) {
        return Err(no_such_browser());
    }
    changed(&app, None);
    status(&app)
}

/// Changes what an approved browser may do. A lowered level applies to its next command.
pub(crate) async fn remote_browser_level(
    app: AppCtx,
    key: String,
    level: Level,
) -> Result<RemoteStatus, String> {
    let remote = app.state::<Remote>();
    lock(&remote.store)?.set_level(&key, level)?;
    remote.set_level(&key, level);
    save(&app).await?;
    changed(&app, None);
    status(&app)
}

/// Ends a browser's connections now. It stays approved, so it can connect again.
pub(crate) async fn remote_browser_disconnect(
    app: AppCtx,
    key: String,
) -> Result<RemoteStatus, String> {
    app.state::<Remote>().disconnect_browser(&key);
    changed(&app, None);
    status(&app)
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteSettings {
    pub keep_awake: bool,
}

/// Whether the computer is kept awake while Remote Connections is on.
pub(crate) async fn remote_settings(
    app: AppCtx,
    settings: RemoteSettings,
) -> Result<RemoteStatus, String> {
    let remote = app.state::<Remote>();
    lock(&remote.store)?.allow_sleep = !settings.keep_awake;
    apply_awake(&app);
    save(&app).await?;
    changed(&app, None);
    status(&app)
}

/// The latest things browsers did, newest first, for the panel's Activity.
pub(crate) async fn remote_log(app: AppCtx) -> Result<Vec<audit::Entry>, String> {
    let mut entries = lock(&app.state::<Remote>().log)?.latest();
    entries.truncate(200);
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::super::browsers::{Approved, Level as BrowserLevel};

    #[test]
    fn a_browser_removes_only_browsers_that_can_do_no_more_than_it() {
        let browser = |key: &str, level| Approved {
            key: key.into(),
            name: key.into(),
            added: 0,
            level,
            kind: super::super::browsers::Kind::Browser,
        };
        let caller = |key: &str, level| Caller {
            key: key.into(),
            name: key.into(),
            level,
        };
        let viewer = caller("phone", BrowserLevel::View);
        assert!(may_remove(Some(&viewer), &browser("laptop", BrowserLevel::Commit)).is_err());
        assert!(may_remove(Some(&viewer), &browser("tablet", BrowserLevel::View)).is_ok());
        assert!(may_remove(Some(&viewer), &browser("phone", BrowserLevel::View)).is_ok());
        assert!(
            may_remove(
                Some(&caller("laptop", BrowserLevel::Commit)),
                &browser("tablet", BrowserLevel::Work)
            )
            .is_ok()
        );
        assert!(may_remove(None, &browser("laptop", BrowserLevel::Commit)).is_ok());
    }

    use super::*;

    /// Screens that only number what's opened and remember what's closed.
    #[derive(Default)]
    struct Closing {
        opened: std::sync::atomic::AtomicU64,
        closed: Mutex<Vec<u64>>,
    }

    impl super::super::screens::Screens for Closing {
        fn open(&self, _app: AppCtx, _size: [f32; 2], _ppp: f32) -> Result<u64, String> {
            Ok(self.opened.fetch_add(1, Ordering::SeqCst) + 1)
        }
        fn input(&self, _id: u64, _input: Value) -> Result<(), String> {
            Ok(())
        }
        fn frame(&self, _id: u64, since: u64) -> crate::app::BoxFuture<'_, Result<super::super::screens::ScreenFrame, String>> {
            Box::pin(async move { Ok(super::super::screens::ScreenFrame { seq: since, frame: None, asks: Vec::new() }) })
        }
        fn close(&self, id: u64) {
            self.closed.lock().unwrap().push(id);
        }
        fn frame_version(&self) -> u8 {
            3
        }
    }

    /// A browser removed has its screens closed at once, rather than left running here until nobody asked for their
    /// frames for a minute, and turning Remote Connections off closes every browser's.
    #[tokio::test]
    async fn removing_a_browser_closes_its_screens_and_turning_off_closes_them_all() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        {
            let mut store = app.state::<Remote>().store.lock().unwrap();
            store.enabled = true;
            store.approve("phone", "Firefox on Android", 1);
            store.approve("tablet", "Safari on iPad", 1);
        }
        let screens = Arc::new(Closing::default());
        super::super::screens::serve(&app, screens.clone());
        let open = |key: &str| {
            let caller = super::super::screens::approved_caller(&app, key).unwrap();
            let opened = super::super::screens::open(&app, &crate::commands::Sender::Browser(caller), 800.0, 600.0, 1.0).unwrap();
            opened["id"].as_u64().unwrap()
        };
        let (phone, tablet) = (open("phone"), open("tablet"));
        remove_browser(&app, "phone", None).await.unwrap();
        assert_eq!(*screens.closed.lock().unwrap(), [phone]);
        turn_off(&app).await.unwrap();
        assert_eq!(*screens.closed.lock().unwrap(), [phone, tablet]);
    }

    /// Saving Remote Connections' settings waits for a save of them begun before and still writing, then writes them
    /// as they are by then: a browser removed meanwhile came back at the next start when the older copy landed last.
    #[tokio::test]
    async fn settings_saved_land_after_an_older_save_so_a_removed_browser_stays_removed() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        app.state::<Remote>().store.lock().unwrap().approve("phone", "Firefox on Android", 1);
        let old = app.state::<Remote>().store.lock().unwrap().clone();
        let older = {
            let app = app.clone();
            async move { browsers::save(&app, &old).await.unwrap() }
        };
        app.state::<Remote>().store.lock().unwrap().remove("phone");
        let saved = {
            let app = app.clone();
            async move { save(&app).await }
        };
        crate::appdata::tests::lands_after_an_older_save(&app, browsers::FILE, older, saved).await.unwrap();
        assert!(browsers::load(&app).await.unwrap().approved.is_empty());
    }

    /// A recording's MyFi: signed out, Remote Connections won't turn on; signed in, it turns on without registering
    /// anywhere, and a played browser asking is added at once, with everything.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_played_myfi_turns_remote_connections_on_and_a_played_browser_asks_to_connect() {
        let _turn = myfi::play_turn().await;
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(dir.path());
        myfi::play(None);
        assert_eq!(turn_on(&app, "Workstation").await.unwrap_err(), SIGN_IN_FIRST);
        myfi::play(Some(myfi::MyFiAccount { id: 1, display_name: String::from("Sam Rivera") }));
        play_name(&app, "Workstation").unwrap();
        assert_eq!(status(&app).unwrap().name, "Workstation");
        turn_on(&app, "Sam's Workstation").await.unwrap();
        let on = status(&app).unwrap();
        assert!(on.enabled);
        assert_eq!(on.name, "Sam's Workstation");
        play_browser_asking(&app, "Chrome on Pixel 8").unwrap();
        let after = status(&app).unwrap();
        assert!(after.waiting.is_empty());
        assert_eq!(after.approved.iter().map(|b| (b.name.as_str(), b.level)).collect::<Vec<_>>(), [("Chrome on Pixel 8", Level::Commit)]);
    }
    use crate::remote::keys::{SigningKey, fixed};
    use crate::remote::signal::tests::{DESK, signed_offer};
    use crate::services::myfi::tests::{Answer, body_of, fake_api};

    const COOKIE: &str = "__Host-myfi-session=token-1";

    fn api(base: &str) -> MyFiApi {
        MyFiApi::signed_in(base, &[String::from(COOKIE)]).unwrap()
    }

    #[tokio::test]
    async fn turning_on_sends_the_name_and_public_key_and_returns_the_computers_id() {
        let (base, received) = fake_api(vec![
            (
                200,
                r#"{"desktopId":"3160d8e4-e8dd-43c7-a397-43b17ef46cbc"}"#,
            ),
            (401, ""),
            (400, "Name the computer in 1 to 100 characters"),
            (200, "{}"),
        ]);
        let api = api(&base);
        assert_eq!(
            register(&api, "Desk", fixed::PUBLIC_KEY).await.unwrap(),
            DESK
        );
        let request = received.recv().unwrap();
        assert_eq!(request.line, "POST /remote/desktop HTTP/1.1");
        assert_eq!(request.headers["cookie"], COOKIE);
        assert!(request.headers.contains_key("x-app"));
        assert_eq!(
            body_of(&request),
            serde_json::json!({ "name": "Desk", "publicKey": fixed::PUBLIC_KEY })
        );
        assert_eq!(
            register(&api, "Desk", fixed::PUBLIC_KEY).await.unwrap_err(),
            ApiError::Failed(SIGN_IN_FIRST.into())
        );
        assert_eq!(
            register(&api, "Desk", fixed::PUBLIC_KEY).await.unwrap_err(),
            ApiError::Failed("Name the computer in 1 to 100 characters".into())
        );
        assert_eq!(
            register(&api, "Desk", fixed::PUBLIC_KEY).await.unwrap_err(),
            unexpected()
        );
    }

    #[tokio::test]
    async fn connection_requests_are_read_and_404_means_it_is_off() {
        let (base, received) = fake_api(vec![
            (
                200,
                r#"{"connections":[{"connectionId":"c-1","offer":"{\"v\":1}"},{"connectionId":"c-2","offer":"x"}]}"#,
            ),
            (200, r#"{"connections":[]}"#),
            (404, "Remote Connections is off for this computer."),
            (401, ""),
            (500, ""),
        ]);
        let api = api(&base);
        assert_eq!(
            connections(&api).await.unwrap(),
            vec![
                ConnectionRequest {
                    connection_id: "c-1".into(),
                    offer: r#"{"v":1}"#.into()
                },
                ConnectionRequest {
                    connection_id: "c-2".into(),
                    offer: "x".into()
                },
            ]
        );
        let request = received.recv().unwrap();
        assert_eq!(request.line, "POST /remote/desktop/connections HTTP/1.1");
        assert_eq!(request.headers["cookie"], COOKIE);
        assert_eq!(body_of(&request), serde_json::json!({}));
        assert_eq!(connections(&api).await.unwrap(), vec![]);
        assert_eq!(connections(&api).await.unwrap_err(), ApiError::Off);
        assert_eq!(connections(&api).await.unwrap_err(), ApiError::Off);
        assert_eq!(
            connections(&api).await.unwrap_err(),
            ApiError::Failed(
                "Connection requests could not be read. (api.myfi.ws answered 500.)".into()
            )
        );
    }

    #[tokio::test]
    async fn not_reaching_the_api_is_not_the_same_as_off() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        assert!(matches!(
            connections(&api(&base)).await.unwrap_err(),
            ApiError::Failed(reason) if reason.starts_with("Could not reach api.myfi.ws")
        ));
    }

    #[tokio::test]
    async fn answers_turning_off_and_the_server_list_go_where_the_api_takes_them() {
        let (base, received) = fake_api(vec![
            Answer::from((200, "")),
            Answer::from((404, "This connection request has ended.")),
            Answer::from((200, "Remote Connections is off for this computer.")),
            Answer::from((200, r#"{"iceServers":[{"urls":"stun:api.myfi.ws:3478"},{"urls":"turn:api.myfi.ws:3478?transport=udp","username":"1766300000:42","credential":"c2Vj"}]}"#)),
        ]);
        let api = api(&base);
        send_answer(&api, "c-1", r#"{"v":1,"status":"refused"}"#)
            .await
            .unwrap();
        let request = received.recv().unwrap();
        assert_eq!(request.line, "POST /remote/desktop/answer HTTP/1.1");
        assert_eq!(
            body_of(&request),
            serde_json::json!({ "connectionId": "c-1", "answer": r#"{"v":1,"status":"refused"}"# })
        );
        assert_eq!(
            send_answer(&api, "c-1", "x").await.unwrap_err(),
            ApiError::Failed("This connection request has ended.".into())
        );
        received.recv().unwrap();

        unregister(&api, DESK).await.unwrap();
        let request = received.recv().unwrap();
        assert_eq!(request.line, "DELETE /remote/desktop HTTP/1.1");
        assert_eq!(body_of(&request), serde_json::json!({ "desktopId": DESK }));

        let servers = ice_servers(&api).await.unwrap();
        assert_eq!(servers.stun, vec!["api.myfi.ws:3478"]);
        assert_eq!(servers.turn.len(), 1);
        assert_eq!(
            (servers.turn[0].host_port.as_str(), servers.turn[0].username.as_str(), servers.turn[0].credential.as_str()),
            ("api.myfi.ws:3478", "1766300000:42", "c2Vj")
        );
        let request = received.recv().unwrap();
        assert_eq!(request.line, "GET /remote/servers HTTP/1.1");
        assert_eq!(request.headers["cookie"], COOKIE);
    }

    #[test]
    fn a_request_is_refused_added_kept_for_allowing_or_connected() {
        let mut store = browsers::Store::default();
        let mut waiting = browsers::Waiting::default();
        let browser = SigningKey::generate().unwrap();
        let now = 1_795_000_000_000;
        let offer = signed_offer(&browser, DESK, "Firefox", now, "v=0\r\n").to_string();

        // An offer that fails a check is refused, and its browser is not kept.
        let bad = check_request(&mut store, &mut waiting, "{}", DESK, now);
        assert_eq!(bad.decision, Decision::Refused);
        assert_eq!(bad.refusal, Some("The offer is missing something."));
        assert_eq!(bad.offer_sdp_hash, "");
        let elsewhere = check_request(&mut store, &mut waiting, &offer, "another-computer", now);
        assert_eq!(elsewhere.decision, Decision::Refused);
        assert_eq!(elsewhere.offer_sdp_hash, keys::sha256_hex("v=0\r\n"));
        let stale = check_request(&mut store, &mut waiting, &offer, DESK, now + 121_000);
        assert_eq!(stale.decision, Decision::Refused);
        assert!(waiting.list(now).is_empty());

        // A browser this computer hasn't seen is added, with everything, and connects from then on.
        let first = check_request(&mut store, &mut waiting, &offer, DESK, now);
        assert_eq!(first.decision, Decision::Added);
        assert!(first.refusal.is_none());
        assert!(waiting.list(now).is_empty());
        let next = check_request(&mut store, &mut waiting, &offer, DESK, now + 3000);
        assert_eq!(next.decision, Decision::Connect(Level::Commit));
        assert_eq!(next.offer.unwrap().key, browser.public_key());

        // A computer not allowed is kept, so its row says it's asking. Refused, it is refused.
        let computer = SigningKey::generate().unwrap();
        let computer_offer = crate::remote::signal::make_offer(&computer, DESK, "Studio", now, "v=0\r\n").unwrap();
        assert_eq!(
            check_request(&mut store, &mut waiting, &computer_offer, DESK, now).decision,
            Decision::Approval { new: true }
        );
        assert_eq!(waiting.list(now).len(), 1);
        waiting.refuse(&computer.public_key(), now);
        let refused = check_request(&mut store, &mut waiting, &computer_offer, DESK, now);
        assert_eq!(refused.decision, Decision::Refused);
        assert!(refused.refusal.is_some());
        store.remove(&browser.public_key());
        waiting.block(&browser.public_key(), "Firefox", now);
        let refused = check_request(&mut store, &mut waiting, &offer, DESK, now);
        assert_eq!(refused.decision, Decision::Refused);
        assert!(refused.refusal.is_some());
    }

    #[test]
    fn computer_names_are_1_to_100_plain_characters() {
        assert_eq!(computer_name("  Desk PC  ").unwrap(), "Desk PC");
        assert!(computer_name("   ").is_err());
        assert!(computer_name(&"x".repeat(101)).is_err());
        assert_eq!(
            computer_name(&"é".repeat(100)).unwrap().chars().count(),
            100
        );
        assert!(computer_name("<b>Desk</b>").unwrap_err().contains("< >"));
        assert!(computer_name("Desk\nPC").is_err());
    }
}
