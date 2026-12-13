//! Signing Task Proxy in to a MyFi account (api.myfi.ws).
//!
//! The app never sees a password. It starts a sign-in with the SHA-256 of a secret only it knows, opens
//! www.stoicdreams.com in the user's browser, and shows a code. The user signs in there, checks the code matches,
//! and approves. The app then collects its sign-in with the secret, and the API sets the session cookie.
//!
//! The session is only ever in that cookie. The app keeps its cookies as a browser does, in `ApiCookies`, sends them
//! with every call, and saves them in the OS keychain. It never reads or checks the session in them, and the window
//! gets the account's id and name, never the cookies. Apps belong to client companies, so MyFi gives them no more
//! than that, never the user's email.
use crate::prelude::*;
use std::sync::LazyLock;
use std::time::Instant;

const API: &str = "https://api.myfi.ws";
/// Task Proxy's app key, sent as x-app: the key myfi.ws gave the Task Proxy app added to the Stoic Dreams company on its
/// Apps page, as any company adds its apps. It ships inside the app, so it names the app and is not a secret.
/// Until it is set, api.myfi.ws answers "Unknown app" and signing in can't start.
const APP_KEY: &str = "b961e1fc-0e9b-471f-9c25-44ea6cfdb044";
const SIGNIN_PAGE: &str = "https://www.stoicdreams.com/signin";
/// The API names a request by its agent's first word when there is no Origin, as from here: agent:taskproxy.
const USER_AGENT: &str = "TaskProxy";
const KEYCHAIN_SERVICE_NAME: &str = "com.task-proxy.app";
const KEYCHAIN_SESSION: &str = "myfi_session";
/// How often to ask whether the user has approved the sign-in yet.
const POLL: Duration = Duration::from_secs(2);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MyFiAccount {
    pub id: i64,
    pub display_name: String,
}

/// The signed-in account, and whether it comes from what was saved because api.myfi.ws could not be reached.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MyFiStatus {
    #[serde(flatten)]
    pub account: MyFiAccount,
    pub offline: bool,
}

/// What the window shows while it waits: the code to check, and the page to approve it on.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SignInStarted {
    pub code: String,
    pub url: String,
    /// Whether the browser opened the page. When it didn't, the dialog shows the address to open.
    pub opened: bool,
}

/// What the keychain holds: the API's cookies, and the account, which is shown while api.myfi.ws can't be reached.
/// A sign-in saved before the session moved to a cookie has no cookies, so it reads as signed out.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct StoredSignIn {
    cookies: Vec<String>,
    account: Option<MyFiAccount>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Started {
    pub request: String,
    pub code: String,
    pub expires_in: u64,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Collected {
    /// Not approved yet.
    Waiting,
    /// Approved: the API set the session cookie, which the client now keeps.
    SignedIn,
    /// Refused, expired, or started by another app, with the API's reason.
    Ended(String),
}

/// A sign-in waiting for approval. The secret stays here, so only this app can collect the session.
struct Pending {
    id: u64,
    request: String,
    secret: String,
    expires: Instant,
}

/// The sign-in waiting for the user's approval. Starting another replaces it, and the one waiting stops.
#[derive(Default)]
pub(crate) struct SignIns {
    pending: Mutex<Option<Pending>>,
    next: Mutex<u64>,
}

static SIGN_INS: LazyLock<SignIns> = LazyLock::new(SignIns::default);

/// What stands in for api.myfi.ws in the native app's recordings, which must never reach it: turned on only by
/// `shell_view::testing::play_myfi`, it gives the account signed in to, a sign-in whose code is shown at once and
/// that waits for `testing::approve_myfi`, and lets Remote Connections turn on without registering.
#[derive(Default)]
struct Played {
    on: bool,
    account: Option<MyFiAccount>,
    approved: bool,
}

static PLAYED: std::sync::Mutex<Played> = std::sync::Mutex::new(Played { on: false, account: None, approved: false });

/// The code a played sign-in shows.
const PLAYED_CODE: &str = "K7Q-42M";

/// Whether MyFi is played, and its account when one is signed in.
pub(crate) fn played() -> Option<Option<MyFiAccount>> {
    PLAYED.lock().ok().filter(|p| p.on).map(|p| p.account.clone())
}

/// Plays MyFi from now on, signed in to `account` or signed out (see `shell_view::testing::play_myfi`).
#[cfg(feature = "test-support")]
pub(crate) fn play(account: Option<MyFiAccount>) {
    if let Ok(mut played) = PLAYED.lock() {
        *played = Played { on: true, account, approved: false };
    }
}

/// Held by each test that plays MyFi, or needs it not played, which is the whole process's (`play_turn`).
#[cfg(test)]
static PLAY_TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A test's turn with MyFi, which is the whole process's: no other test plays it while this is held, it isn't played
/// when the turn begins, and it's left not played when the turn ends (a test that played it left it so for every test
/// after, which then never reached the sign-in they meant to check). A recording plays it for its whole process.
#[cfg(test)]
pub(crate) struct PlayTurn(#[allow(dead_code)] tokio::sync::MutexGuard<'static, ()>);

#[cfg(test)]
impl Drop for PlayTurn {
    fn drop(&mut self) {
        unplay();
    }
}

/// Waits for this test's turn with MyFi (`PlayTurn`).
#[cfg(test)]
pub(crate) async fn play_turn() -> PlayTurn {
    let turn = PLAY_TESTS.lock().await;
    unplay();
    PlayTurn(turn)
}

/// MyFi no longer played.
#[cfg(test)]
fn unplay() {
    if let Ok(mut played) = PLAYED.lock() {
        *played = Played::default();
    }
}

/// Approves the played sign-in waiting, signing in to `account`.
#[cfg(feature = "test-support")]
pub(crate) fn approve_played(account: MyFiAccount) {
    if let Ok(mut played) = PLAYED.lock() {
        played.account = Some(account);
        played.approved = true;
    }
}

impl SignIns {
    /// Starts waiting for a request the API made, which lasts `lasts`. Returns its id.
    pub(crate) fn begin(
        &self,
        request: String,
        secret: String,
        lasts: Duration,
    ) -> Result<u64, String> {
        let id = {
            let mut next = self.next.lock().map_err(|_| "Failed to acquire lock")?;
            *next += 1;
            *next
        };
        *self.pending.lock().map_err(|_| "Failed to acquire lock")? = Some(Pending {
            id,
            request,
            secret,
            expires: Instant::now() + lasts,
        });
        Ok(id)
    }

    /// Stops waiting. The request is left to expire.
    pub(crate) fn cancel(&self) -> Result<(), String> {
        *self.pending.lock().map_err(|_| "Failed to acquire lock")? = None;
        Ok(())
    }

    /// Waits for the user to approve the sign-in, asking the API every `poll`. True once signed in, when `api` holds
    /// the session cookie. False when it was cancelled or replaced by a new sign-in. A refusal or expiry is an error
    /// with the reason.
    pub(crate) async fn wait(&self, api: &MyFiApi, poll: Duration) -> Result<bool, String> {
        let Some(id) = self
            .pending
            .lock()
            .map_err(|_| "Failed to acquire lock")?
            .as_ref()
            .map(|p| p.id)
        else {
            return Ok(false);
        };
        let take = || {
            if let Ok(mut pending) = self.pending.lock()
                && pending.as_ref().map(|p| p.id) == Some(id)
            {
                *pending = None;
            }
        };
        loop {
            let (request, secret, expired) = {
                let pending = self.pending.lock().map_err(|_| "Failed to acquire lock")?;
                match pending.as_ref() {
                    Some(p) if p.id == id => (
                        p.request.clone(),
                        p.secret.clone(),
                        Instant::now() >= p.expires,
                    ),
                    _ => return Ok(false),
                }
            };
            if expired {
                take();
                return Err(String::from("The sign-in expired. Start signing in again."));
            }
            // Not reaching the API is often brief, so it keeps asking until the request expires.
            match api.collect(&request, &secret).await {
                Ok(Collected::Waiting) | Err(_) => sleep(poll).await,
                Ok(Collected::Ended(reason)) => {
                    take();
                    return Err(reason);
                }
                Ok(Collected::SignedIn) => {
                    // A sign-in cancelled while the API answered is not kept.
                    let current = self
                        .pending
                        .lock()
                        .map_err(|_| "Failed to acquire lock")?
                        .as_ref()
                        .map(|p| p.id);
                    if current != Some(id) {
                        return Ok(false);
                    }
                    take();
                    return Ok(true);
                }
            }
        }
    }
}

/// The cookies api.myfi.ws sets, kept as a browser keeps a site's cookies: each as the `name=value` the API sent,
/// sent back with every call, until the API replaces it or ends it with `Max-Age=0`. The session is one of them.
/// Nothing here reads or checks what a cookie holds.
#[derive(Default)]
pub(crate) struct ApiCookies {
    pairs: Mutex<std::collections::BTreeMap<String, String>>,
}

impl ApiCookies {
    fn from_saved(saved: &[String]) -> Self {
        let pairs = saved
            .iter()
            .filter_map(|pair| Some((pair.split_once('=')?.0.trim().to_string(), pair.clone())))
            .collect();
        Self {
            pairs: Mutex::new(pairs),
        }
    }

    fn saved(&self) -> Vec<String> {
        self.pairs
            .lock()
            .map(|pairs| pairs.values().cloned().collect())
            .unwrap_or_default()
    }
}

impl reqwest::cookie::CookieStore for ApiCookies {
    fn set_cookies(
        &self,
        cookie_headers: &mut dyn Iterator<Item = &reqwest::header::HeaderValue>,
        _url: &reqwest::Url,
    ) {
        let Ok(mut pairs) = self.pairs.lock() else {
            return;
        };
        for header in cookie_headers {
            let Ok(text) = header.to_str() else {
                continue;
            };
            let mut parts = text.split(';');
            let pair = parts.next().unwrap_or_default().trim();
            let Some((name, _)) = pair.split_once('=') else {
                continue;
            };
            let ended = parts.any(|attribute| {
                attribute
                    .trim()
                    .to_ascii_lowercase()
                    .strip_prefix("max-age=")
                    .is_some_and(|age| age.trim().parse::<i64>().is_ok_and(|age| age <= 0))
            });
            if ended {
                pairs.remove(name.trim());
            } else {
                pairs.insert(name.trim().to_string(), pair.to_string());
            }
        }
    }

    fn cookies(&self, _url: &reqwest::Url) -> Option<reqwest::header::HeaderValue> {
        let pairs = self.pairs.lock().ok()?;
        if pairs.is_empty() {
            return None;
        }
        let joined = pairs.values().cloned().collect::<Vec<_>>().join("; ");
        reqwest::header::HeaderValue::from_str(&joined).ok()
    }
}

/// api.myfi.ws, as the app uses it, with the cookies it set. The address can change for tests.
pub(crate) struct MyFiApi {
    base: String,
    client: reqwest::Client,
    cookies: Arc<ApiCookies>,
    /// The cookies as they were last saved, so a client that lives on, as Remote Connections' does, saves them
    /// again only when the API changed them.
    kept: Mutex<Vec<String>>,
}

impl MyFiApi {
    /// A client with no cookies, as before signing in.
    pub fn new(base: &str) -> Result<Self, String> {
        Self::with_cookies(base, ApiCookies::default())
    }

    /// A client with the cookies saved when it last signed in.
    pub fn signed_in(base: &str, saved: &[String]) -> Result<Self, String> {
        Self::with_cookies(base, ApiCookies::from_saved(saved))
    }

    fn with_cookies(base: &str, cookies: ApiCookies) -> Result<Self, String> {
        // The updater sets this up the same way, and whichever runs first installs it.
        crate::common::use_tls();
        let cookies = Arc::new(cookies);
        let kept = Mutex::new(cookies.saved());
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(15))
            // (The API never sends its callers elsewhere, and the cookies kept go with every request this client
            // makes, wherever to: a redirect followed would carry the session to the address it named)
            .redirect(reqwest::redirect::Policy::none())
            .cookie_provider(cookies.clone())
            .build()
            .map_err(|err| err.to_string())?;
        Ok(Self {
            base: base.trim_end_matches('/').to_string(),
            client,
            cookies,
            kept,
        })
    }

    /// The cookies to save, when the API changed them since they were last saved. Cookies the API ended are not
    /// saved over a sign-in: signing out forgets them.
    pub(crate) fn changed_cookies(&self) -> Option<Vec<String>> {
        let now = self.cookies.saved();
        let mut kept = self.kept.lock().ok()?;
        if now.is_empty() || *kept == now {
            return None;
        }
        *kept = now.clone();
        Some(now)
    }

    /// The cookies to save, so the next start is still signed in.
    pub fn saved_cookies(&self) -> Vec<String> {
        self.cookies.saved()
    }

    /// The status and text of a response. Only failing to reach the API is an error.
    pub(crate) async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(u16, String), String> {
        let mut request = self
            .client
            .request(method, format!("{}/{}", self.base, path))
            .header("x-app", APP_KEY);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request
            .send()
            .await
            .map_err(|err| format!("Could not reach api.myfi.ws: {}", err))?;
        let status = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        Ok((status, text))
    }

    pub async fn start(&self, challenge: &str, name: &str) -> Result<Started, String> {
        let body = serde_json::json!({ "challenge": challenge, "name": name });
        let (status, text) = self
            .send(reqwest::Method::POST, "user/signin/app/start", Some(body))
            .await?;
        if status != 200 {
            return Err(failure(status, &text, "Signing in could not start."));
        }
        serde_json::from_str(&text)
            .map_err(|_| String::from("api.myfi.ws answered with something unexpected."))
    }

    pub async fn collect(&self, request: &str, secret: &str) -> Result<Collected, String> {
        let body = serde_json::json!({ "request": request, "secret": secret });
        let (status, text) = self
            .send(reqwest::Method::POST, "user/signin/app/collect", Some(body))
            .await?;
        Ok(match status {
            202 => Collected::Waiting,
            // Signed in means the API set a cookie, which the session is in.
            200 if !self.saved_cookies().is_empty() => Collected::SignedIn,
            200 => Collected::Ended(String::from(
                "api.myfi.ws answered with something unexpected.",
            )),
            _ => Collected::Ended(failure(status, &text, "The sign-in ended.")),
        })
    }

    /// The account the app is signed in to, or None when the API no longer accepts its session.
    pub async fn account(&self) -> Result<Option<MyFiAccount>, String> {
        let (status, text) = self.send(reqwest::Method::GET, "app/account", None).await?;
        match status {
            200 => serde_json::from_str(&text)
                .map(Some)
                .map_err(|_| String::from("api.myfi.ws answered with something unexpected.")),
            401 => Ok(None),
            _ => Err(failure(status, &text, "Your account could not be read.")),
        }
    }

    /// Sends feedback, as the web app's Feedback dialog posts it, signed in or not. What the API answered.
    pub async fn feedback(&self, message: &str) -> Result<String, String> {
        let body = serde_json::json!({ "message": message });
        let (status, text) = self.send(reqwest::Method::POST, "feedback/new", Some(body)).await?;
        if (200..300).contains(&status) {
            Ok(text)
        } else {
            Err(failure(status, &text, "Your feedback could not be sent."))
        }
    }

    pub async fn sign_out(&self) -> Result<(), String> {
        let (status, text) = self
            .send(
                reqwest::Method::POST,
                "user/signout",
                Some(serde_json::json!({})),
            )
            .await?;
        if status == 200 {
            Ok(())
        } else {
            Err(failure(status, &text, "Signing out failed."))
        }
    }
}

/// The API's reason, or a general one when it gave none.
fn failure(status: u16, text: &str, general: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        format!("{} (api.myfi.ws answered {}.)", general, status)
    } else {
        text.to_string()
    }
}

/// A random secret, and its SHA-256 as 64 lowercase hex characters, as the API checks it.
pub(crate) fn new_secret() -> (String, String) {
    use rand::RngExt;
    let bytes: [u8; 32] = rand::rng().random();
    let secret = hex::encode(bytes);
    let challenge = hex::encode(Sha256::digest(secret.as_bytes()));
    (secret, challenge)
}

/// The computer's name as the account lists it: one line of at most 100 characters, without the characters MyFi
/// refuses in names.
pub(crate) fn computer_name(host: Option<String>) -> String {
    let cleaned: String = host
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control() && !"<>\"&`{}".contains(*c))
        .take(100)
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        String::from("Task Proxy computer")
    } else {
        cleaned.to_string()
    }
}

/// The page that approves a request. The request comes from the API, so it is checked before going in an address.
pub(crate) fn sign_in_page_url(request: &str) -> Result<String, String> {
    let request = Uuid::parse_str(request)
        .map_err(|_| String::from("api.myfi.ws answered with something unexpected."))?;
    Ok(format!("{}?app=taskproxy&request={}", SIGNIN_PAGE, request))
}

/// The sign-in kept in the keychain, through this computer (`os::process`: in tests a played one, whose keychain is
/// empty, so a test is always signed out unless it plays MyFi).
async fn read_stored() -> Option<StoredSignIn> {
    task::spawn_blocking(|| {
        let password = crate::os::process()
            .secret(KEYCHAIN_SERVICE_NAME, KEYCHAIN_SESSION)
            .ok()??;
        serde_json::from_str(&password).ok()
    })
    .await
    .ok()
    .flatten()
}

async fn write_stored(stored: StoredSignIn) -> Result<(), String> {
    task::spawn_blocking(move || {
        let json = serde_json::to_string(&stored).map_err(|err| err.to_string())?;
        crate::os::process()
            .set_secret(KEYCHAIN_SERVICE_NAME, KEYCHAIN_SESSION, &json)
            .map_err(|err| format!("Your sign-in could not be saved in the keychain: {}", err))
    })
    .await
    .map_err(|err| err.to_string())?
}

async fn delete_stored() {
    let _ = task::spawn_blocking(|| {
        crate::os::process().delete_secret(KEYCHAIN_SERVICE_NAME, KEYCHAIN_SESSION);
    })
    .await;
}

/// api.myfi.ws. A test's computer has no network, so there it's refused (`os::played_by_default`): tests play MyFi
/// instead (`shell_view::testing::play_myfi`).
pub(crate) fn api() -> Result<MyFiApi, String> {
    if crate::os::played_by_default() {
        return Err(String::from("A test's computer has no network, so api.myfi.ws isn't asked."));
    }
    MyFiApi::new(API)
}

/// api.myfi.ws with the cookies saved at sign-in, or None when the app is signed out.
pub(crate) async fn signed_in_api() -> Option<MyFiApi> {
    let stored = read_stored().await?;
    if stored.cookies.is_empty() {
        return None;
    }
    MyFiApi::signed_in(API, &stored.cookies).ok()
}

/// Saves the cookies `api` holds when the API renewed them, so the next start is still signed in. Nothing is
/// saved once the app has signed out.
pub(crate) async fn keep_cookies(api: &MyFiApi) {
    let Some(cookies) = api.changed_cookies() else {
        return;
    };
    if let Some(mut stored) = read_stored().await {
        stored.cookies = cookies;
        let _ = write_stored(stored).await;
    }
}

/// The signed-in account, or None when signed out. A session the API no longer accepts is forgotten.
pub(crate) async fn myfi_account() -> Result<Option<MyFiStatus>, String> {
    if let Some(account) = played() {
        return Ok(account.map(|account| MyFiStatus { account, offline: false }));
    }
    let Some(mut stored) = read_stored().await else {
        return Ok(None);
    };
    let api = MyFiApi::signed_in(API, &stored.cookies)?;
    match api.account().await {
        Ok(Some(account)) => {
            // The API renews the cookie as it is used, so what it set last is what is kept.
            let cookies = api.saved_cookies();
            if stored.account.as_ref() != Some(&account) || stored.cookies != cookies {
                stored.account = Some(account.clone());
                stored.cookies = cookies;
                let _ = write_stored(stored).await;
            }
            Ok(Some(MyFiStatus {
                account,
                offline: false,
            }))
        }
        Ok(None) => {
            delete_stored().await;
            Ok(None)
        }
        Err(_) => Ok(stored.account.map(|account| MyFiStatus {
            account,
            offline: true,
        })),
    }
}

/// Sends feedback to Stoic Dreams, with the account signed in to when there is one.
pub(crate) async fn send_feedback(message: String) -> Result<String, String> {
    let message = message.trim();
    if message.is_empty() {
        return Err(String::from("Please provide a message."));
    }
    match signed_in_api().await {
        Some(api) => {
            let sent = api.feedback(message).await;
            keep_cookies(&api).await;
            sent
        }
        None => api()?.feedback(message).await,
    }
}

/// Starts signing in, opens the approval page in the user's browser, and returns the code it should show.
pub(crate) async fn myfi_sign_in_start() -> Result<SignInStarted, String> {
    if played().is_some() {
        if let Ok(mut played) = PLAYED.lock() {
            played.approved = false;
        }
        return Ok(SignInStarted { code: String::from(PLAYED_CODE), url: String::from("https://www.stoicdreams.com/"), opened: true });
    }
    let (secret, challenge) = new_secret();
    let name = computer_name(crate::os::process().host_name());
    let started = api()?.start(&challenge, &name).await?;
    let url = sign_in_page_url(&started.request)?;
    SIGN_INS.begin(
        started.request,
        secret,
        Duration::from_secs(started.expires_in.min(3600)),
    )?;
    // The dialog shows the page's address when the browser doesn't open, so that is not the end of it.
    let opened = crate::services::browser::open_in_browser(crate::os::process(), &url)
        .await
        .is_ok();
    Ok(SignInStarted {
        code: started.code,
        url,
        opened,
    })
}

/// Waits for the user to approve the sign-in, then saves the cookies the API set. None when it was cancelled or
/// replaced by a new sign-in. A refusal or expiry is an error with the reason.
pub(crate) async fn myfi_sign_in_wait() -> Result<Option<MyFiStatus>, String> {
    if played().is_some() {
        loop {
            if let Some(account) = PLAYED.lock().ok().filter(|p| p.approved).and_then(|p| p.account.clone()) {
                return Ok(Some(MyFiStatus { account, offline: false }));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    let api = api()?;
    if !SIGN_INS.wait(&api, POLL).await? {
        return Ok(None);
    }
    let account = api.account().await;
    write_stored(StoredSignIn {
        cookies: api.saved_cookies(),
        account: account.clone().ok().flatten(),
    })
    .await?;
    approved_as(account).map(Some)
}

/// What a sign-in approved comes to, from the account read after it. One that couldn't be read is an error saying so,
/// never None, which the window takes for a sign-in cancelled and says nothing (2026-12-09: a failed read after an
/// approval closed the dialog as if nothing happened, though the sign-in was saved).
fn approved_as(account: Result<Option<MyFiAccount>, String>) -> Result<MyFiStatus, String> {
    match account {
        Ok(Some(account)) => Ok(MyFiStatus { account, offline: false }),
        Ok(None) => Err(String::from("The sign-in was approved, but MyFi didn't accept it. Sign in again.")),
        Err(err) => Err(format!("You're signed in, but your account couldn't be read yet: {err} It shows here once it can be read.")),
    }
}

/// Stops waiting for a sign-in. The request is left to expire.
pub(crate) async fn myfi_sign_in_cancel() -> Result<(), String> {
    SIGN_INS.cancel()
}

/// Ends the session with the API, when it can be reached, and forgets the cookies here either way. Signing out
/// removes this computer from the account's Remote Connections, so that turns off first.
pub(crate) async fn myfi_sign_out(app: AppCtx) -> Result<(), String> {
    crate::remote::service::signed_out(&app).await;
    if let Some(stored) = read_stored().await
        && let Ok(api) = MyFiApi::signed_in(API, &stored.cookies)
    {
        let _ = api.sign_out().await;
    }
    delete_stored().await;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A recording's MyFi: the account it's given, and a sign-in that shows its code at once and ends when it's
    /// approved, with nothing sent to api.myfi.ws.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_played_myfi_signs_in_once_approved_without_reaching_the_api() {
        let _turn = play_turn().await;
        play(None);
        assert_eq!(myfi_account().await.unwrap(), None);
        let started = myfi_sign_in_start().await.unwrap();
        assert_eq!(started.code, PLAYED_CODE);
        let waiting = tokio::spawn(myfi_sign_in_wait());
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        approve_played(MyFiAccount { id: 1, display_name: String::from("Sam Rivera") });
        let signed_in = waiting.await.unwrap().unwrap().unwrap();
        assert_eq!((signed_in.account.display_name.as_str(), signed_in.offline), ("Sam Rivera", false));
        assert_eq!(myfi_account().await.unwrap().map(|s| s.account.display_name), Some(String::from("Sam Rivera")));
    }
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// CI runs this before every release, so Task Proxy never ships without its key, as it once did: every sign-in
    /// then failed with "Unknown app".
    #[test]
    fn the_app_key_is_set() {
        let key = uuid::Uuid::parse_str(APP_KEY).expect("APP_KEY is a UUID");
        assert!(
            !key.is_nil(),
            "set APP_KEY to the key from the Stoic Dreams company's Apps page"
        );
    }

    /// A request the fake API received: its first line, headers in lowercase, and body.
    #[derive(Debug)]
    pub(crate) struct Received {
        pub line: String,
        pub headers: HashMap<String, String>,
        pub body: String,
    }

    /// One answer from the fake API: its status (0 to close the connection without one), body, and a Set-Cookie header
    /// when it sets one.
    pub(crate) struct Answer(u16, String, Option<String>);

    impl From<(u16, &str)> for Answer {
        fn from((status, body): (u16, &str)) -> Self {
            Answer(status, body.into(), None)
        }
    }

    impl From<(u16, &str, &str)> for Answer {
        fn from((status, body, cookie): (u16, &str, &str)) -> Self {
            Answer(status, body.into(), Some(cookie.into()))
        }
    }

    /// An API that answers each connection with the next of `answers`, and reports what it received.
    pub(crate) fn fake_api<A: Into<Answer>>(answers: Vec<A>) -> (String, mpsc::Receiver<Received>) {
        let answers: Vec<Answer> = answers.into_iter().map(Into::into).collect();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            for Answer(status, body, cookie) in answers {
                let Ok((stream, _)) = listener.accept() else {
                    return;
                };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let mut headers = HashMap::new();
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    let header = header.trim_end();
                    if header.is_empty() {
                        break;
                    }
                    if let Some((name, value)) = header.split_once(':') {
                        headers.insert(name.trim().to_lowercase(), value.trim().to_string());
                    }
                }
                let length = headers
                    .get("content-length")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let mut bytes = vec![0; length];
                reader.read_exact(&mut bytes).unwrap();
                let _ = sender.send(Received {
                    line: line.trim_end().to_string(),
                    headers,
                    body: String::from_utf8(bytes).unwrap(),
                });
                // (Status 0: the connection is closed without an answer, as when the API can't be reached)
                if status == 0 {
                    continue;
                }
                let mut stream = stream;
                let set_cookie = cookie
                    .map(|cookie| format!("Set-Cookie: {}\r\n", cookie))
                    .unwrap_or_default();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {} X\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                    status,
                    set_cookie,
                    body.len(),
                    body
                );
            }
        });
        (base, receiver)
    }

    pub(crate) fn body_of(received: &Received) -> Value {
        serde_json::from_str(&received.body).unwrap()
    }

    /// An answer that sends the app to another address is never followed: the session's cookies would go there.
    #[tokio::test]
    async fn a_redirect_is_never_followed_with_the_session() {
        let (elsewhere, heard_elsewhere) = fake_api(vec![(200, r#"{"id":7,"displayName":"Someone"}"#)]);
        let moved = format!("moved=1\r\nLocation: {elsewhere}/app/account");
        let (base, received) = fake_api(vec![Answer::from((302, "", moved.as_str()))]);
        let api = MyFiApi::signed_in(&base, &[String::from("__Host-myfi-session=token-1")]).unwrap();
        let answered = api.account().await;
        assert!(answered.unwrap_err().contains("302"), "the redirect is the answer, and not an account");
        assert_eq!(received.recv().unwrap().headers["cookie"], "__Host-myfi-session=token-1");
        assert!(heard_elsewhere.try_recv().is_err(), "nothing was sent to the address it named");
    }

    #[tokio::test]
    async fn start_names_the_app_and_sends_the_challenge_and_computer() {
        let (base, received) = fake_api(vec![(
            200,
            r#"{"request":"3160d8e4-e8dd-43c7-a397-43b17ef46cbc","code":"M7A-JQF","expiresIn":600}"#,
        )]);
        let started = MyFiApi::new(&base)
            .unwrap()
            .start("ab".repeat(32).as_str(), "Desk")
            .await
            .unwrap();
        assert_eq!(started.code, "M7A-JQF");
        assert_eq!(started.expires_in, 600);
        let request = received.recv().unwrap();
        assert_eq!(request.line, "POST /user/signin/app/start HTTP/1.1");
        assert_eq!(request.headers["x-app"], APP_KEY);
        assert_eq!(request.headers["user-agent"], "TaskProxy");
        assert!(!request.headers.contains_key("cookie"));
        assert!(!request.headers.contains_key("x-auth"));
        assert_eq!(
            body_of(&request),
            serde_json::json!({ "challenge": "ab".repeat(32), "name": "Desk" })
        );
    }

    #[tokio::test]
    async fn feedback_is_posted_as_the_web_dialog_posts_it_and_a_refusal_is_said() {
        let (base, received) = fake_api(vec![(200, "Thank you!"), (400, "Too long")]);
        let api = MyFiApi::new(&base).unwrap();
        assert_eq!(api.feedback("Nice app").await.unwrap(), "Thank you!");
        let request = received.recv().unwrap();
        assert_eq!(request.line, "POST /feedback/new HTTP/1.1");
        assert_eq!(body_of(&request), serde_json::json!({ "message": "Nice app" }));
        assert!(api.feedback("x").await.unwrap_err().contains("Too long"));
    }

    #[tokio::test]
    async fn start_passes_on_the_reason_it_was_refused() {
        let (base, _received) = fake_api(vec![
            (429, "Too many sign-ins were started from here."),
            (500, ""),
        ]);
        let api = MyFiApi::new(&base).unwrap();
        assert_eq!(
            api.start("c", "Desk").await.unwrap_err(),
            "Too many sign-ins were started from here."
        );
        assert_eq!(
            api.start("c", "Desk").await.unwrap_err(),
            "Signing in could not start. (api.myfi.ws answered 500.)"
        );
    }

    #[tokio::test]
    async fn collect_waits_then_keeps_the_session_cookie_the_api_sets() {
        let (base, received) = fake_api(vec![
            Answer::from((202, "Waiting for approval")),
            Answer::from(SIGNED_IN),
        ]);
        let api = MyFiApi::new(&base).unwrap();
        assert_eq!(
            api.collect("req", "secret").await.unwrap(),
            Collected::Waiting
        );
        assert!(api.saved_cookies().is_empty());
        assert_eq!(
            api.collect("req", "secret").await.unwrap(),
            Collected::SignedIn
        );
        // Kept as the API sent it, without its attributes, to send back and to save.
        assert_eq!(
            api.saved_cookies(),
            vec![String::from("__Host-myfi-session=token-1")]
        );
        let first = received.recv().unwrap();
        assert_eq!(first.line, "POST /user/signin/app/collect HTTP/1.1");
        assert_eq!(
            body_of(&first),
            serde_json::json!({ "request": "req", "secret": "secret" })
        );
    }

    #[tokio::test]
    async fn collect_without_a_cookie_is_not_signed_in() {
        let (base, _received) = fake_api(vec![(200, r#"{"expiresIn":7776000}"#)]);
        assert!(matches!(
            MyFiApi::new(&base)
                .unwrap()
                .collect("r", "s")
                .await
                .unwrap(),
            Collected::Ended(_)
        ));
    }

    #[tokio::test]
    async fn collect_ends_with_the_reason_for_a_refusal_or_expiry() {
        let (base, _received) = fake_api(vec![
            (
                400,
                "This sign-in has expired or was refused. Start signing in again.",
            ),
            (403, "This sign-in was started by another app."),
        ]);
        let api = MyFiApi::new(&base).unwrap();
        assert_eq!(
            api.collect("r", "s").await.unwrap(),
            Collected::Ended(String::from(
                "This sign-in has expired or was refused. Start signing in again."
            ))
        );
        assert_eq!(
            api.collect("r", "s").await.unwrap(),
            Collected::Ended(String::from("This sign-in was started by another app."))
        );
    }

    #[tokio::test]
    async fn account_sends_the_saved_cookie_and_keeps_the_one_the_api_renews() {
        let (base, received) = fake_api(vec![
            Answer::from((
                200,
                r#"{"id":1,"displayName":"Test User"}"#,
                "__Host-myfi-session=token-2; Path=/; Secure; HttpOnly; Max-Age=1800",
            )),
            Answer::from((401, "")),
        ]);
        let api =
            MyFiApi::signed_in(&base, &[String::from("__Host-myfi-session=token-1")]).unwrap();
        let account = api.account().await.unwrap().unwrap();
        assert_eq!(
            account,
            MyFiAccount {
                id: 1,
                display_name: String::from("Test User")
            }
        );
        let request = received.recv().unwrap();
        assert_eq!(request.line, "GET /app/account HTTP/1.1");
        assert_eq!(request.headers["cookie"], "__Host-myfi-session=token-1");
        assert_eq!(request.headers["x-app"], APP_KEY);
        assert!(!request.headers.contains_key("x-auth"));
        assert_eq!(
            api.saved_cookies(),
            vec![String::from("__Host-myfi-session=token-2")]
        );
        // A session the API refuses means signed out, not an error, and the next call sends the renewed cookie.
        assert_eq!(api.account().await.unwrap(), None);
        assert_eq!(
            received.recv().unwrap().headers["cookie"],
            "__Host-myfi-session=token-2"
        );
    }

    #[tokio::test]
    async fn sign_out_sends_the_cookie_and_a_cookie_the_api_ends_is_dropped() {
        let (base, received) = fake_api(vec![Answer::from((
            200,
            "Signout Successful",
            "__Host-myfi-session=gone; Max-Age=0",
        ))]);
        let api =
            MyFiApi::signed_in(&base, &[String::from("__Host-myfi-session=token-1")]).unwrap();
        api.sign_out().await.unwrap();
        let request = received.recv().unwrap();
        assert_eq!(request.line, "POST /user/signout HTTP/1.1");
        assert_eq!(request.headers["cookie"], "__Host-myfi-session=token-1");
        assert!(api.saved_cookies().is_empty());
    }

    #[tokio::test]
    async fn renewed_cookies_are_given_to_save_once_and_ended_ones_never() {
        let (base, _received) = fake_api(vec![
            Answer::from((200, "{}")),
            Answer::from((
                200,
                "{}",
                "__Host-myfi-session=token-2; Path=/; Secure; HttpOnly; Max-Age=1800",
            )),
            Answer::from((200, "", "__Host-myfi-session=gone; Max-Age=0")),
        ]);
        let api =
            MyFiApi::signed_in(&base, &[String::from("__Host-myfi-session=token-1")]).unwrap();
        api.send(reqwest::Method::GET, "x", None).await.unwrap();
        assert_eq!(api.changed_cookies(), None, "nothing changed");
        api.send(reqwest::Method::GET, "x", None).await.unwrap();
        assert_eq!(
            api.changed_cookies(),
            Some(vec![String::from("__Host-myfi-session=token-2")])
        );
        assert_eq!(api.changed_cookies(), None, "saved once");
        api.send(reqwest::Method::GET, "x", None).await.unwrap();
        assert_eq!(api.changed_cookies(), None, "ended cookies are not saved");
    }

    #[tokio::test]
    async fn not_reaching_the_api_is_an_error() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let err = MyFiApi::new(&base).unwrap().account().await.unwrap_err();
        assert!(err.starts_with("Could not reach api.myfi.ws"), "{}", err);
    }

    #[test]
    fn the_challenge_is_the_secrets_sha256_in_hex() {
        let (secret, challenge) = new_secret();
        assert_eq!(secret.len(), 64);
        assert_eq!(challenge.len(), 64);
        assert!(
            challenge
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_eq!(challenge, hex::encode(Sha256::digest(secret.as_bytes())));
        assert_ne!(new_secret().0, secret);
    }

    #[test]
    fn computer_names_are_one_plain_line_of_at_most_100_characters() {
        assert_eq!(computer_name(Some(String::from("  desk-01  "))), "desk-01");
        assert_eq!(
            computer_name(Some(String::from("<b>Desk</b> & \"co\"\n"))),
            "bDesk/b  co"
        );
        assert_eq!(computer_name(Some("x".repeat(150))).len(), 100);
        assert_eq!(computer_name(None), "Task Proxy computer");
        assert_eq!(
            computer_name(Some(String::from("<>"))),
            "Task Proxy computer"
        );
    }

    #[test]
    fn an_approved_sign_in_whose_account_cant_be_read_says_so() {
        let account = MyFiAccount { id: 1, display_name: String::from("Sam Rivera") };
        assert_eq!(approved_as(Ok(Some(account.clone()))), Ok(MyFiStatus { account, offline: false }));
        let unread = approved_as(Err(String::from("api.myfi.ws couldn't be reached."))).unwrap_err();
        assert!(unread.contains("signed in") && unread.contains("couldn't be reached"), "{unread}");
        assert!(approved_as(Ok(None)).unwrap_err().contains("Sign in again"));
    }

    #[test]
    fn the_approval_page_takes_only_a_request_id() {
        assert_eq!(
            sign_in_page_url("3160d8e4-e8dd-43c7-a397-43b17ef46cbc").unwrap(),
            "https://www.stoicdreams.com/signin?app=taskproxy&request=3160d8e4-e8dd-43c7-a397-43b17ef46cbc"
        );
        assert!(sign_in_page_url("x&domain=evil.example").is_err());
    }

    const COOKIE: &str = "__Host-myfi-session=token-1; Path=/; Secure; SameSite=None; HttpOnly; Max-Age=1800; Partitioned";
    const SIGNED_IN: (u16, &str, &str) = (200, r#"{"expiresIn":7776000}"#, COOKIE);
    const FAST: Duration = Duration::from_millis(10);

    /// Once the fake API has been asked: the wait has begun.
    async fn asked(received: mpsc::Receiver<Received>) {
        let got = tokio::task::spawn_blocking(move || received.recv_timeout(Duration::from_secs(60))).await.unwrap();
        assert!(got.is_ok(), "the API was never asked");
    }

    fn unreachable_api() -> MyFiApi {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        MyFiApi::new(&base).unwrap()
    }

    #[tokio::test]
    async fn waiting_signs_in_once_the_user_approves() {
        let (base, received) = fake_api(vec![
            Answer::from((202, "Waiting")),
            Answer::from((202, "Waiting")),
            Answer::from(SIGNED_IN),
        ]);
        let sign_ins = SignIns::default();
        sign_ins
            .begin("req".into(), "secret".into(), Duration::from_secs(60))
            .unwrap();
        let api = MyFiApi::new(&base).unwrap();
        assert!(sign_ins.wait(&api, FAST).await.unwrap());
        assert_eq!(
            api.saved_cookies(),
            vec![String::from("__Host-myfi-session=token-1")]
        );
        assert_eq!(received.try_iter().count(), 3, "it asked until approved");
        assert!(
            !sign_ins
                .wait(&MyFiApi::new(&base).unwrap(), FAST)
                .await
                .unwrap(),
            "a sign-in is used once"
        );
    }

    #[tokio::test]
    async fn waiting_ends_with_the_reason_it_was_refused() {
        let (base, _received) =
            fake_api(vec![(202, "Waiting"), (400, "This sign-in was refused.")]);
        let sign_ins = SignIns::default();
        sign_ins
            .begin("req".into(), "secret".into(), Duration::from_secs(60))
            .unwrap();
        let err = sign_ins
            .wait(&MyFiApi::new(&base).unwrap(), FAST)
            .await
            .unwrap_err();
        assert_eq!(err, "This sign-in was refused.");
        assert!(!sign_ins.wait(&unreachable_api(), FAST).await.unwrap());
    }

    /// Not reaching the API doesn't end the wait: it keeps asking until it's approved (here, after two asks that got
    /// no answer).
    #[tokio::test]
    async fn waiting_keeps_asking_while_the_api_cannot_be_reached() {
        let (base, received) = fake_api(vec![Answer::from((0, "")), Answer::from((0, "")), Answer::from(SIGNED_IN)]);
        let sign_ins = SignIns::default();
        sign_ins.begin("req".into(), "secret".into(), Duration::from_secs(60)).unwrap();
        assert!(sign_ins.wait(&MyFiApi::new(&base).unwrap(), FAST).await.unwrap());
        assert_eq!(received.try_iter().count(), 3, "asked until it was answered");
    }

    /// A sign-in past its time ends as expired, even while the API can't be reached (it timed a real wait of its own).
    #[tokio::test]
    async fn a_sign_in_expires_even_while_the_api_cannot_be_reached() {
        let sign_ins = SignIns::default();
        sign_ins.begin("req".into(), "secret".into(), Duration::ZERO).unwrap();
        let err = sign_ins.wait(&unreachable_api(), FAST).await.unwrap_err();
        assert!(err.contains("expired"), "{}", err);
        assert!(!sign_ins.wait(&unreachable_api(), FAST).await.unwrap(), "and is gone");
    }

    #[tokio::test]
    async fn cancelling_stops_the_wait_with_nothing_signed_in() {
        let sign_ins = Arc::new(SignIns::default());
        sign_ins
            .begin("req".into(), "secret".into(), Duration::from_secs(60))
            .unwrap();
        let (base, received) = fake_api(vec![Answer::from((202, "Waiting"))]);
        let waiting = {
            let sign_ins = sign_ins.clone();
            tokio::spawn(async move { sign_ins.wait(&MyFiApi::new(&base).unwrap(), FAST).await })
        };
        asked(received).await;
        sign_ins.cancel().unwrap();
        assert!(!waiting.await.unwrap().unwrap());
    }

    #[tokio::test]
    async fn a_new_sign_in_replaces_the_one_waiting() {
        let sign_ins = Arc::new(SignIns::default());
        sign_ins
            .begin("first".into(), "s1".into(), Duration::from_secs(60))
            .unwrap();
        let (first, received) = fake_api(vec![Answer::from((202, "Waiting"))]);
        let waiting = {
            let sign_ins = sign_ins.clone();
            tokio::spawn(async move { sign_ins.wait(&MyFiApi::new(&first).unwrap(), FAST).await })
        };
        asked(received).await;
        sign_ins
            .begin("second".into(), "s2".into(), Duration::from_secs(60))
            .unwrap();
        assert!(!waiting.await.unwrap().unwrap(), "the first wait stops");
        // The new one is still there to wait for.
        let (base, received) = fake_api(vec![Answer::from(SIGNED_IN)]);
        assert!(
            sign_ins
                .wait(&MyFiApi::new(&base).unwrap(), FAST)
                .await
                .unwrap()
        );
        assert_eq!(body_of(&received.recv().unwrap())["request"], "second");
    }

    #[tokio::test]
    async fn waiting_with_no_sign_in_started_returns_at_once() {
        assert!(
            !SignIns::default()
                .wait(&unreachable_api(), FAST)
                .await
                .unwrap()
        );
    }
}
