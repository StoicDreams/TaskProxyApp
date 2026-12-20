//! This computer connecting to another of the account's computers, exactly as a browser on www.taskproxy.com does
//! (the Remote Connections Protocol page's Computer to Computer): a signed offer through api.myfi.ws, the other
//! computer's signed answer checked against the key remembered for it, then WebRTC, where this side offers and
//! opens the data channel, and the same messages a browser sends.
//!
//! - `Offerer` is the WebRTC side: it binds sockets as the answering side does (`webrtc::bind`), offers the
//!   `taskproxy` data channel, and runs the connection, frames and all (`protocol.rs`).
//! - `offer_and_wait` makes and sends the offer and reads the answer (`Signal` is api.myfi.ws, or a test's).
//! - `Link` is a connection that said hello: `request` sends a command and waits for its reply, and events are
//!   passed to the listener it was started with.

use super::keys::{self, SigningKey};
use super::protocol::{Assembler, MAX_COMPUTER_MESSAGE, VERSION, split};
use super::signal::{self, Status};
use super::webrtc::{self, CHANNEL, Net, Packet, Servers};
use crate::app::BoxFuture;
use crate::prelude::*;
use std::collections::VecDeque;
use std::net::IpAddr;
use std::sync::atomic::AtomicU64;
use std::time::Instant;
use str0m::change::{SdpAnswer, SdpPendingOffer};
use str0m::channel::ChannelId;
use str0m::net::{Protocol, Receive};
use str0m::{Event, IceConnectionState, Input, Output, Rtc};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;

/// How long the other computer has, from the offer, to answer and for the data channel to open, as a browser
/// allows.
pub(crate) const OPEN_WITHIN: Duration = Duration::from_secs(30);
/// How often the answer is asked for while the other computer hasn't given one.
const ASK_EVERY: Duration = Duration::from_secs(1);
/// A browser pings every 15 seconds, and so does this side.
const PING_EVERY: Duration = Duration::from_secs(15);
/// A connection not heard from for this long is gone.
const SILENT_FOR: Duration = Duration::from_secs(45);
/// Frames waiting for room in the data channel. While this many wait, no more messages are taken to send.
const MAX_WAITING_FRAMES: usize = 256;
/// How soon to try again when the data channel had no room for a frame.
const RETRY_WRITE: Duration = Duration::from_millis(5);

/// The offering side of a WebRTC connection, over real UDP: this computer, or a browser in the tests.
pub(crate) struct Offerer {
    rtc: Rtc,
    net: Net,
    incoming: mpsc::Receiver<Packet>,
    readers: Vec<tokio::task::JoinHandle<()>>,
    assembler: Assembler,
    data: Option<ChannelId>,
    pending: Option<SdpPendingOffer>,
    /// Frames waiting for room in the data channel.
    waiting: VecDeque<Vec<u8>>,
    heard: Instant,
    pinged: Instant,
    ping: u64,
    /// Pings, and gives up on a connection gone silent, as a long-lived connection should (not a test's).
    keep_alive: bool,
    /// How far it got, for what to say when the channel doesn't open: packets from the other side, and whether
    /// they agreed on a route.
    reached: webrtc::Reached,
}

impl Drop for Offerer {
    fn drop(&mut self) {
        self.rtc.disconnect();
        for reader in &self.readers {
            reader.abort();
        }
    }
}

impl Offerer {
    /// Offers a data channel named `label`, from a socket on each of `addresses`, each one's public address from
    /// the STUN server, and the TURN server's relayed address (`servers`). Returns the offerer and its offer's SDP.
    pub(crate) async fn new(
        label: &str,
        addresses: &[IpAddr],
        servers: &Servers,
    ) -> Result<(Self, String), String> {
        let mut rtc = Rtc::builder()
            .set_stats_interval(None)
            .build(Instant::now());
        let net = webrtc::bind(&mut rtc, addresses, servers).await?;
        let mut change = rtc.sdp_api();
        change.add_channel(label.into());
        let (offer, pending) = change
            .apply()
            .ok_or_else(|| String::from("The connection's offer could not be made."))?;
        let (incoming, readers) = webrtc::read_packets(&net);
        let offerer = Self {
            rtc,
            net,
            incoming,
            readers,
            // (What's read here is the other computer's, never a browser's)
            assembler: Assembler::new(MAX_COMPUTER_MESSAGE),
            data: None,
            pending: Some(pending),
            waiting: VecDeque::new(),
            heard: Instant::now(),
            pinged: Instant::now(),
            ping: 0,
            keep_alive: false,
            reached: webrtc::Reached::default(),
        };
        Ok((offerer, offer.to_sdp_string()))
    }

    /// Takes the other side's answer.
    pub(crate) fn accept(&mut self, answer: &str) -> Result<(), String> {
        let answer = SdpAnswer::from_sdp_string(answer)
            .map_err(|err| format!("The other computer's answer could not be read: {}", err))?;
        let pending = self
            .pending
            .take()
            .ok_or_else(|| String::from("The answer came twice."))?;
        self.rtc
            .sdp_api()
            .accept_answer(pending, answer)
            .map_err(|err| format!("The other computer's answer could not be taken: {}", err))
    }

    /// Queues a message, split into frames, to send once the channel has room.
    pub(crate) fn send(&mut self, message: &Value) {
        self.waiting.extend(split(message.to_string().as_bytes()));
    }

    /// Runs the connection until `until` is true of a message from the other side (None when the channel opens),
    /// `within` passes (false), or the connection ends (an error saying why). Messages from `outgoing` are sent as
    /// they come, once the channel is open.
    pub(crate) async fn run(
        &mut self,
        within: Option<Duration>,
        mut outgoing: Option<&mut UnboundedReceiver<Value>>,
        mut until: impl FnMut(&mut Self, Option<Value>) -> bool,
    ) -> Result<bool, String> {
        let started = Instant::now();
        loop {
            if within.is_some_and(|within| started.elapsed() >= within) {
                return Ok(false);
            }
            if let Some(id) = self.data {
                webrtc::write_waiting(&mut self.rtc, id, &mut self.waiting)?;
            }
            // Everything str0m has to send or say, until it next needs time to pass.
            let wait = loop {
                match self.rtc.poll_output().map_err(|err| err.to_string())? {
                    Output::Timeout(at) => break at,
                    Output::Transmit(transmit) => webrtc::transmit(&self.net, &transmit).await,
                    Output::Event(Event::ChannelOpen(id, _)) if self.data.is_none() => {
                        self.reached.channel = true;
                        self.data = Some(id);
                        self.heard = Instant::now();
                        self.pinged = Instant::now();
                        if until(self, None) {
                            return Ok(true);
                        }
                    }
                    Output::Event(Event::ChannelData(data)) => {
                        if Some(data.id) != self.data {
                            continue;
                        }
                        self.heard = Instant::now();
                        if !data.binary {
                            return Err(String::from("The other side sent text where a frame belongs."));
                        }
                        if let Some(bytes) = self.assembler.push(&data.data)? {
                            let message = serde_json::from_slice(&bytes).map_err(|_| {
                                String::from("The other side sent a message that isn't one.")
                            })?;
                            if until(self, Some(message)) {
                                return Ok(true);
                            }
                        }
                    }
                    Output::Event(Event::ChannelClose(id)) if Some(id) == self.data => {
                        return Err(String::from("The other computer closed the connection."));
                    }
                    Output::Event(Event::IceConnectionStateChange(IceConnectionState::Disconnected)) => {
                        return Err(String::from("The other computer's network went away."));
                    }
                    Output::Event(Event::IceConnectionStateChange(IceConnectionState::Connected | IceConnectionState::Completed)) => {
                        self.reached.route = true;
                    }
                    Output::Event(_) => {}
                }
            };
            if self.keep_alive && self.data.is_some() {
                if self.heard.elapsed() > SILENT_FOR {
                    return Err(String::from("The other computer stopped answering."));
                }
                if self.pinged.elapsed() >= PING_EVERY {
                    self.ping += 1;
                    self.pinged = Instant::now();
                    let ping = serde_json::json!({ "ping": self.ping });
                    self.send(&ping);
                }
            }
            let longest = if self.waiting.is_empty() { Duration::from_secs(1) } else { RETRY_WRITE };
            let sleep_until = tokio::time::Instant::from_std(wait.min(Instant::now() + longest));
            let takes = self.data.is_some() && self.waiting.len() < MAX_WAITING_FRAMES;
            let next_out = async {
                match outgoing.as_mut() {
                    Some(outgoing) if takes => outgoing.recv().await,
                    _ => std::future::pending().await,
                }
            };
            tokio::select! {
                packet = self.incoming.recv() => {
                    let Some((bytes, from, local)) = packet else {
                        return Err(String::from("The network sockets closed."));
                    };
                    self.reached.packets += 1;
                    if let Ok(receive) = Receive::new(Protocol::Udp, from, local, &bytes) {
                        self.rtc
                            .handle_input(Input::Receive(Instant::now(), receive))
                            .map_err(|err| err.to_string())?;
                    }
                }
                message = next_out => {
                    let Some(message) = message else {
                        return Err(String::from("This computer ended the connection."));
                    };
                    self.send(&message);
                }
                _ = tokio::time::sleep_until(sleep_until) => {
                    self.rtc
                        .handle_input(Input::Timeout(Instant::now()))
                        .map_err(|err| err.to_string())?;
                }
            }
        }
    }

    /// Waits for the channel to open, then says hello with this protocol's version, and waits for the answer.
    pub(crate) async fn hello(&mut self) -> Result<(), String> {
        let mut answer = None;
        let done = self
            .run(Some(OPEN_WITHIN), None, |offerer, message| match message {
                None => {
                    offerer.send(&serde_json::json!({ "hello": { "version": VERSION } }));
                    false
                }
                Some(message) if message.get("hello").is_some() => {
                    answer = Some(Ok(()));
                    true
                }
                Some(message) if message.get("reload").is_some() => {
                    answer = Some(Err(String::from(
                        "The other computer's Task Proxy is another version. Update both to the same version.",
                    )));
                    true
                }
                Some(_) => false,
            })
            .await?;
        match answer {
            Some(answer) if done => answer,
            _ => Err(webrtc::not_opened(self.reached, "the other computer")),
        }
    }
}

/// Another of the account's computers, as api.myfi.ws lists it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PeerInfo {
    pub desktop_id: String,
    pub name: String,
    pub public_key: String,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub last_seen: Value,
}

/// How a computer reaches another: api.myfi.ws, or a test's stand-in.
pub(crate) trait Signal: Send + Sync + 'static {
    /// The account's other computers with Remote Connections on.
    fn peers(&self) -> BoxFuture<'_, Result<Vec<PeerInfo>, String>>;
    /// Sends an offer to the computer `desktop_id`, and returns the connection request's id.
    fn connect(&self, desktop_id: String, offer: String) -> BoxFuture<'_, Result<String, String>>;
    /// The other computer's answer, once, or None while it hasn't answered.
    fn answer(&self, connection_id: String) -> BoxFuture<'_, Result<Option<String>, String>>;
    /// The STUN server to find this computer's public addresses with, and the TURN server to relay through.
    fn servers(&self) -> BoxFuture<'_, Servers>;
    /// The addresses to offer sockets on.
    fn addresses(&self) -> Vec<IpAddr>;
}

/// api.myfi.ws, signed in as this app.
pub(crate) struct ApiSignal(pub crate::services::myfi::MyFiApi);

impl Signal for ApiSignal {
    fn peers(&self) -> BoxFuture<'_, Result<Vec<PeerInfo>, String>> {
        Box::pin(async move { super::service::peers(&self.0).await.map_err(|err| err.to_string()) })
    }
    fn connect(&self, desktop_id: String, offer: String) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move {
            super::service::connect_peer(&self.0, &desktop_id, &offer)
                .await
                .map_err(|err| err.to_string())
        })
    }
    fn answer(&self, connection_id: String) -> BoxFuture<'_, Result<Option<String>, String>> {
        Box::pin(async move {
            super::service::peer_answer(&self.0, &connection_id)
                .await
                .map_err(|err| err.to_string())
        })
    }
    fn servers(&self) -> BoxFuture<'_, Servers> {
        Box::pin(async move {
            match super::service::ice_servers(&self.0).await {
                Ok(servers) => servers.resolve().await,
                Err(_) => Servers::default(),
            }
        })
    }
    fn addresses(&self) -> Vec<IpAddr> {
        webrtc::local_addresses()
    }
}

/// What an offer came to.
pub(crate) enum Outcome {
    /// The other computer approved this one: the connection, which said hello.
    Connected(Box<Offerer>),
    /// The other computer kept the request for someone there to approve, after checking this computer's code.
    Approval,
    /// The other computer refused this one.
    Refused,
}

/// Offers a connection to the computer `desktop_id`, signed with `key` as this computer named `name`, and waits for
/// its answer, which must be signed with `peer_key`, the key remembered for it. An approved connection is opened and
/// says hello before it is returned.
pub(crate) async fn offer_and_wait(
    signal: &dyn Signal,
    key: &SigningKey,
    name: &str,
    desktop_id: &str,
    peer_key: &str,
) -> Result<Outcome, String> {
    let servers = signal.servers().await;
    let (mut offerer, sdp) = Offerer::new(CHANNEL, &signal.addresses(), &servers).await?;
    let offer = signal::make_offer(key, desktop_id, name, super::now_ms(), &sdp)?;
    let connection = signal.connect(desktop_id.to_string(), offer).await?;
    let started = Instant::now();
    let answer = loop {
        if let Some(answer) = signal.answer(connection.clone()).await? {
            break answer;
        }
        if started.elapsed() > OPEN_WITHIN {
            return Err(String::from(
                "The other computer didn't answer. It may be asleep, or its Task Proxy closed.",
            ));
        }
        sleep(ASK_EVERY).await;
    };
    match signal::read_answer(&answer, &connection, &keys::sha256_hex(&sdp), peer_key)? {
        (Status::Ok, Some(answer)) => {
            offerer.accept(&answer)?;
            offerer.hello().await?;
            Ok(Outcome::Connected(Box::new(offerer)))
        }
        (Status::Approval, _) => Ok(Outcome::Approval),
        _ => Ok(Outcome::Refused),
    }
}

type Replies = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

/// A connection to another computer that said hello: commands go out with `request`, and its events reach the
/// listener it started with.
pub(crate) struct Link {
    outgoing: UnboundedSender<Value>,
    replies: Replies,
    next: AtomicU64,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Link {
    /// Runs `offerer`'s connection in the background: replies go to their requests, events to `event`, and once it
    /// ends, `closed` is told why.
    pub(crate) fn start(
        mut offerer: Offerer,
        event: impl Fn(&str, &Value) + Send + Sync + 'static,
        closed: impl FnOnce(String) + Send + 'static,
    ) -> Link {
        let (outgoing, mut receiver) = mpsc::unbounded_channel::<Value>();
        let replies: Replies = Arc::default();
        let held = replies.clone();
        let task = crate::app::spawn(async move {
            offerer.keep_alive = true;
            let ended = offerer
                .run(None, Some(&mut receiver), |_, message| {
                    if let Some(message) = message {
                        route(&held, &event, message);
                    }
                    false
                })
                .await;
            let reason = match ended {
                Err(reason) => reason,
                Ok(_) => String::from("The connection ended."),
            };
            if let Ok(mut waiting) = held.lock() {
                for (_, reply) in waiting.drain() {
                    let _ = reply.send(Err(reason.clone()));
                }
            }
            closed(reason);
        });
        Link { outgoing, replies, next: AtomicU64::new(0), task }
    }

    /// Sends `cmd` with `args`, carrying `via` (the computers it passed through, this one last), and waits for its
    /// reply.
    pub(crate) async fn request(&self, cmd: &str, args: Value, via: Vec<String>) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (reply, answer) = oneshot::channel();
        self.replies
            .lock()
            .map_err(|err| err.to_string())?
            .insert(id, reply);
        let mut message = serde_json::json!({ "id": id, "cmd": cmd, "args": args });
        if !via.is_empty() {
            message["via"] = serde_json::json!(via);
        }
        if self.outgoing.send(message).is_err() {
            if let Ok(mut replies) = self.replies.lock() {
                replies.remove(&id);
            }
            return Err(String::from("The connection to the other computer ended."));
        }
        answer
            .await
            .map_err(|_| String::from("The connection to the other computer ended."))?
    }

    /// Whether the connection still runs.
    pub(crate) fn is_open(&self) -> bool {
        !self.task.is_finished()
    }
}

/// A message from the other computer: a reply to its request, or an event. Pongs need nothing.
fn route(replies: &Replies, event: &impl Fn(&str, &Value), message: Value) {
    if let Some(name) = message.get("event").and_then(Value::as_str) {
        event(name, message.get("payload").unwrap_or(&Value::Null));
        return;
    }
    let Some(id) = message.get("id").and_then(Value::as_u64) else {
        return;
    };
    let Some(reply) = replies.lock().ok().and_then(|mut replies| replies.remove(&id)) else {
        return;
    };
    let result = if message.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(message.get("value").cloned().unwrap_or(Value::Null))
    } else {
        Err(message
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("The other computer refused it.")
            .to_string())
    };
    let _ = reply.send(result);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::remote::Remote;
    use crate::remote::service::{self, Answering, ConnectionRequest};
    use serde_json::json;
    use std::net::Ipv4Addr;

    /// api.myfi.ws for two computers in one test: the computer `desk` (its app) answers each offer as it is sent,
    /// over loopback, as it would on its next check for requests.
    pub(crate) struct TwoComputers {
        pub desk: AppCtx,
        pub desktop_id: String,
        pub answers: Arc<Mutex<HashMap<String, String>>>,
        pub listed: Vec<PeerInfo>,
        next: AtomicU64,
    }

    impl TwoComputers {
        pub(crate) fn new(desk: AppCtx, desktop_id: &str, name: &str) -> Self {
            let key = desk.state::<Remote>().store.lock().unwrap().signing_key().unwrap().public_key();
            TwoComputers {
                desk,
                desktop_id: desktop_id.into(),
                answers: Arc::default(),
                listed: vec![PeerInfo {
                    desktop_id: desktop_id.into(),
                    name: name.into(),
                    public_key: key,
                    active: true,
                    last_seen: Value::Null,
                }],
                next: AtomicU64::new(0),
            }
        }
    }

    /// Where the answering computer's answers go: kept for `answer` to give once.
    struct Kept(Arc<Mutex<HashMap<String, String>>>);

    impl Answering for Kept {
        fn send_answer(&self, connection_id: String, answer: String) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async move {
                self.0.lock().unwrap().insert(connection_id, answer);
                Ok(())
            })
        }
        fn servers(&self) -> BoxFuture<'_, Servers> {
            Box::pin(async { Servers::default() })
        }
        fn addresses(&self) -> Vec<IpAddr> {
            vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]
        }
    }

    impl Signal for TwoComputers {
        fn peers(&self) -> BoxFuture<'_, Result<Vec<PeerInfo>, String>> {
            Box::pin(async move { Ok(self.listed.clone()) })
        }
        fn connect(&self, desktop_id: String, offer: String) -> BoxFuture<'_, Result<String, String>> {
            Box::pin(async move {
                if desktop_id != self.desktop_id {
                    return Err(String::from("That computer isn't on."));
                }
                let connection_id = format!("c-{}", self.next.fetch_add(1, Ordering::SeqCst));
                let request = ConnectionRequest { connection_id: connection_id.clone(), offer };
                service::answer_with(&self.desk, &self.desktop_id, request, &Kept(self.answers.clone())).await;
                Ok(connection_id)
            })
        }
        fn answer(&self, connection_id: String) -> BoxFuture<'_, Result<Option<String>, String>> {
            Box::pin(async move { Ok(self.answers.lock().unwrap().remove(&connection_id)) })
        }
        fn servers(&self) -> BoxFuture<'_, Servers> {
            Box::pin(async { Servers::default() })
        }
        fn addresses(&self) -> Vec<IpAddr> {
            vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]
        }
    }

    /// An app with Remote Connections on, as the computer being connected to.
    pub(crate) fn desk(dir: &std::path::Path) -> AppCtx {
        let (app, _) = crate::app::tests::test_app(dir);
        let mut store = app.state::<Remote>().store.lock().unwrap();
        store.enabled = true;
        store.name = String::from("Studio");
        drop(store);
        app
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_computer_waits_for_approval_then_connects_and_commands_at_its_level() {
        let dir = tempfile::tempdir().unwrap();
        let desk = desk(dir.path());
        let signal = TwoComputers::new(desk.clone(), "desk-1", "Studio");
        let peer_key = signal.listed[0].public_key.clone();
        let laptop = SigningKey::generate().unwrap();

        // First, the other computer keeps the request for approval, as a computer's.
        let first = offer_and_wait(&signal, &laptop, "Laptop", "desk-1", &peer_key).await.unwrap();
        assert!(matches!(first, Outcome::Approval));
        let waiting = service::status(&desk).unwrap().waiting;
        assert_eq!(waiting.len(), 1);
        assert_eq!((waiting[0].name.as_str(), waiting[0].kind), ("Laptop", crate::remote::browsers::Kind::Computer));
        assert_eq!(waiting[0].code, keys::browser_code(&laptop.public_key()).unwrap(), "the code to compare");

        // Approved there, the next offer connects, and commands run at the level given (View).
        service::approve_browser(&desk, &laptop.public_key(), None).await.unwrap();
        let Outcome::Connected(offerer) = offer_and_wait(&signal, &laptop, "Laptop", "desk-1", &peer_key).await.unwrap() else {
            panic!("an approved computer connects");
        };
        let link = Link::start(*offerer, |_, _| {}, |_| {});
        assert_eq!(link.request("get_version", json!({}), Vec::new()).await.unwrap(), json!("2.0.0"));
        let refused = link.request("stop_run", json!({ "terminalId": "t" }), Vec::new()).await.unwrap_err();
        assert!(refused.contains("Raise it to Work"), "{refused}");
        let lists = link.request("remote_browsers", json!({}), Vec::new()).await.unwrap();
        assert_eq!(lists["approved"][0]["level"], "view");
        assert_eq!(lists["approved"][0]["current"], true);
        // A command that went round to the computer it started from is refused there.
        let desk_key = peer_key.clone();
        let looped = link.request("get_version", json!({}), vec![laptop.public_key(), desk_key]).await.unwrap_err();
        assert!(looped.contains("loop"), "{looped}");
        assert!(service::status(&desk).unwrap().approved.iter().any(|b| b.connected));
        assert!(link.is_open());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_answer_signed_by_another_key_never_connects() {
        let dir = tempfile::tempdir().unwrap();
        let desk = desk(dir.path());
        let signal = TwoComputers::new(desk.clone(), "desk-1", "Studio");
        let laptop = SigningKey::generate().unwrap();
        desk.state::<Remote>().store.lock().unwrap().approve_kind(&laptop.public_key(), "Laptop", crate::remote::browsers::Kind::Computer, 1);
        // This computer remembers another key for it than the one it signs with now.
        let remembered = SigningKey::generate().unwrap().public_key();
        let err = offer_and_wait(&signal, &laptop, "Laptop", "desk-1", &remembered).await.err().unwrap();
        assert!(err.contains("remembers"), "{err}");
    }

    /// An offer from a computer that signed it another way (another version of Task Proxy) is refused, and the
    /// computer refusing it says why in its alerts (2026-12-09: neither computer said why).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_offer_is_said_with_its_reason_on_the_computer_refusing_it() {
        let dir = tempfile::tempdir().unwrap();
        let (desk, host) = crate::app::tests::test_app(dir.path());
        desk.state::<Remote>().store.lock().unwrap().enabled = true;
        let laptop = SigningKey::generate().unwrap();
        // Signed as a computer's, sent without saying it's one, as another version could
        let offer = signal::make_offer(&laptop, "desk-1", "Laptop", crate::remote::now_ms(), "v=0 sdp").unwrap();
        let mut offer: Value = serde_json::from_str(&offer).unwrap();
        offer.as_object_mut().unwrap().remove("kind");
        let answers = Arc::default();
        let request = ConnectionRequest { connection_id: String::from("c-1"), offer: offer.to_string() };
        service::answer_with(&desk, "desk-1", request, &Kept(Arc::clone(&answers))).await;
        assert!(answers.lock().unwrap().contains_key("c-1"), "answered, refused");
        let events = host.events.lock().unwrap();
        let notice = events.iter().filter(|e| e.0 == service::CHANGED).find_map(|e| e.1["notice"]["text"].as_str().map(String::from)).expect("a notice");
        assert!(notice.contains("signature") && notice.contains("same version of Task Proxy"), "{notice}");
    }

    #[test]
    fn replies_go_to_their_requests_and_events_to_the_listener() {
        let replies: Replies = Arc::default();
        let (reply, mut answer) = oneshot::channel();
        replies.lock().unwrap().insert(3, reply);
        let seen = Mutex::new(Vec::new());
        let listener = |name: &str, payload: &Value| seen.lock().unwrap().push((name.to_string(), payload.clone()));
        route(&replies, &listener, json!({ "event": "run-changed", "payload": { "id": "t" }, "seq": 1 }));
        route(&replies, &listener, json!({ "pong": 1 }));
        route(&replies, &listener, json!({ "id": 3, "ok": false, "error": "No." }));
        assert_eq!(answer.try_recv().unwrap(), Err(String::from("No.")));
        assert_eq!(seen.lock().unwrap().clone(), vec![(String::from("run-changed"), json!({ "id": "t" }))]);
        assert!(replies.lock().unwrap().is_empty());
    }

    /// The other computer's reply larger than a browser may send, such as a large screen's frame, is read whole: it
    /// ended the connection.
    #[tokio::test]
    async fn a_reply_larger_than_a_browsers_message_is_read() {
        let (mut offerer, _) = Offerer::new(CHANNEL, &[IpAddr::V4(Ipv4Addr::LOCALHOST)], &Servers::default()).await.unwrap();
        let reply = json!({ "id": 1, "ok": true, "value": "x".repeat(crate::remote::protocol::MAX_BROWSER_MESSAGE + 1024) });
        let mut whole = None;
        for frame in split(reply.to_string().as_bytes()) {
            whole = offerer.assembler.push(&frame).unwrap();
        }
        assert_eq!(serde_json::from_slice::<Value>(&whole.expect("the whole reply")).unwrap(), reply);
    }
}
