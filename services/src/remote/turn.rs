//! A relayed address from a TURN server (RFC 8656, over UDP), offered beside a connection's own addresses, for when
//! the two sides can't reach each other directly (2026-12-19: a phone's browser on the same Wi-Fi as a computer whose
//! firewall drops UDP from outside, and the browser hiding its own address behind a `.local` name, so neither could
//! send first).
//!
//! The server comes from `GET remote/servers`, with a username and password good for a while. A connection's
//! allocation has its own socket: str0m's packets for the relayed address are wrapped in Send indications to the
//! server, and the server's Data indications are unwrapped into packets that arrived on the relayed address. A
//! permission is made for each address str0m sends to, when it first does and again before it runs out, and the
//! allocation is refreshed before it runs out and let go when the connection ends. What passes through the relay is
//! the connection's own traffic, which DTLS has encrypted between the two sides.

use super::stun;
use crate::prelude::*;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Weak;
use std::time::Instant;
use tokio::net::UdpSocket;

const MAGIC_COOKIE: [u8; 4] = [0x21, 0x12, 0xA4, 0x42];
const HEADER: usize = 20;
const DEFAULT_PORT: u16 = 3478;

const ALLOCATE: u16 = 0x003;
const REFRESH: u16 = 0x004;
const SEND: u16 = 0x006;
const DATA: u16 = 0x007;
const CREATE_PERMISSION: u16 = 0x008;

const REQUEST: u8 = 0b00;
const INDICATION: u8 = 0b01;
const SUCCESS: u8 = 0b10;
const ERROR: u8 = 0b11;

const USERNAME: u16 = 0x0006;
const MESSAGE_INTEGRITY: u16 = 0x0008;
const ERROR_CODE: u16 = 0x0009;
const LIFETIME: u16 = 0x000D;
const XOR_PEER_ADDRESS: u16 = 0x0012;
const DATA_ATTRIBUTE: u16 = 0x0013;
const REALM: u16 = 0x0014;
const NONCE: u16 = 0x0015;
const XOR_RELAYED_ADDRESS: u16 = 0x0016;
const REQUESTED_TRANSPORT: u16 = 0x0019;
const FINGERPRINT: u16 = 0x8028;

/// UDP, as REQUESTED-TRANSPORT names it.
const UDP: u8 = 17;
/// How long an allocation is asked for, in seconds. It is refreshed a minute before it runs out.
const ASK_LIFETIME: u32 = 600;
/// A permission lasts 5 minutes, so one used for longer than this is made again.
const PERMISSION_REFRESH: Duration = Duration::from_secs(4 * 60);
/// How long to wait for one answer before asking again: UDP can lose a request.
const RESEND_AFTER: Duration = Duration::from_millis(500);

/// A TURN server as `GET remote/servers` lists it: where it is, and its username and password.
#[derive(Clone, PartialEq)]
pub(crate) struct Url {
    /// The server's name, as shown in a connection's route.
    pub host: String,
    /// `host:port`, to look up.
    pub host_port: String,
    pub username: String,
    pub credential: String,
}

/// A TURN server found by its address.
#[derive(Clone, PartialEq)]
pub(crate) struct Server {
    pub address: SocketAddr,
    pub host: String,
    pub username: String,
    pub credential: String,
}

// Written by hand so the password never lands in a log.
impl std::fmt::Debug for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Url").field("host_port", &self.host_port).finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server").field("address", &self.address).field("host", &self.host).finish_non_exhaustive()
    }
}

/// The TURN servers in what `GET remote/servers` returns, those over UDP with a username and password: `turn:` URLs
/// with no transport or `?transport=udp`. `turns:` (TLS) and TCP ones are left out, since the relay runs over UDP.
pub(crate) fn servers(ice_servers: &Value) -> Vec<Url> {
    let mut found = Vec::new();
    for server in ice_servers.get("iceServers").and_then(Value::as_array).into_iter().flatten() {
        let (Some(username), Some(credential)) = (
            server.get("username").and_then(Value::as_str),
            server.get("credential").and_then(Value::as_str),
        ) else {
            continue;
        };
        let urls = match server.get("urls") {
            Some(Value::String(url)) => vec![url.as_str()],
            Some(Value::Array(urls)) => urls.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        for url in urls {
            let Some(rest) = url.strip_prefix("turn:") else {
                continue;
            };
            let (host_port, query) = rest.split_once('?').unwrap_or((rest, ""));
            let transport = query
                .split('&')
                .find_map(|pair| pair.strip_prefix("transport="))
                .unwrap_or("udp");
            if host_port.is_empty() || !transport.eq_ignore_ascii_case("udp") {
                continue;
            }
            // An IPv6 address is written in brackets, so only a colon after them starts a port.
            let port = host_port
                .rsplit_once(':')
                .filter(|(_, port)| port.parse::<u16>().is_ok() && !port.contains(']'));
            let (host, host_port) = match port {
                Some((host, _)) => (host.to_string(), host_port.to_string()),
                None => (host_port.to_string(), format!("{}:{}", host_port, DEFAULT_PORT)),
            };
            found.push(Url { host, host_port, username: username.into(), credential: credential.into() });
        }
    }
    found
}

/// The first of `urls` that has an IPv4 address, which is what this computer's sockets use.
pub(crate) async fn resolve(urls: &[Url]) -> Option<Server> {
    for url in urls {
        if let Some(address) = stun::resolve(std::slice::from_ref(&url.host_port)).await {
            return Some(Server {
                address,
                host: url.host.clone(),
                username: url.username.clone(),
                credential: url.credential.clone(),
            });
        }
    }
    None
}

/// The message type for `method` in `class`, with the class's two bits spread through it as STUN does.
fn message_type(method: u16, class: u8) -> u16 {
    let class = class as u16;
    (method & 0x000F) | ((method & 0x0070) << 1) | ((method & 0x0F80) << 2) | ((class & 1) << 4) | ((class & 2) << 7)
}

/// A STUN message being written. The header's length is kept right after each attribute, since MESSAGE-INTEGRITY
/// and FINGERPRINT cover the header as it stands with them.
struct Builder(Vec<u8>);

impl Builder {
    fn new(method: u16, class: u8, transaction: &[u8; 12]) -> Self {
        let mut bytes = message_type(method, class).to_be_bytes().to_vec();
        bytes.extend([0, 0]);
        bytes.extend(MAGIC_COOKIE);
        bytes.extend(transaction);
        Builder(bytes)
    }

    fn set_length(&mut self, extra: usize) {
        let length = (self.0.len() - HEADER + extra) as u16;
        self.0[2..4].copy_from_slice(&length.to_be_bytes());
    }

    fn attribute(mut self, kind: u16, value: &[u8]) -> Self {
        self.0.extend(kind.to_be_bytes());
        self.0.extend((value.len() as u16).to_be_bytes());
        self.0.extend(value);
        // Each attribute is padded to 4 bytes.
        self.0.resize(self.0.len().div_ceil(4) * 4, 0);
        self.set_length(0);
        self
    }

    /// The long-term credentials: USERNAME, REALM and NONCE, then MESSAGE-INTEGRITY over all before it.
    fn credentials(self, auth: &Auth) -> Self {
        self.attribute(USERNAME, auth.username.as_bytes())
            .attribute(REALM, auth.realm.as_bytes())
            .attribute(NONCE, auth.nonce.as_bytes())
            .integrity(&auth.key)
    }

    fn integrity(mut self, key: &[u8]) -> Self {
        self.set_length(24);
        let mac = hmac_sha1(key, &self.0);
        self.attribute(MESSAGE_INTEGRITY, &mac)
    }

    fn fingerprint(mut self) -> Self {
        self.set_length(8);
        let value = crc32(&self.0) ^ 0x5354_554E;
        self.attribute(FINGERPRINT, &value.to_be_bytes())
    }

    fn finish(self) -> Vec<u8> {
        self.0
    }
}

fn hmac_sha1(key: &[u8], bytes: &[u8]) -> [u8; 20] {
    use hmac::Mac;
    let mut mac = <hmac::SimpleHmac<sha1::Sha1> as hmac::KeyInit>::new_from_slice(key).expect("HMAC takes any key");
    mac.update(bytes);
    mac.finalize().into_bytes().into()
}

/// CRC-32 (ISO HDLC), which FINGERPRINT uses.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// An address as XOR-MAPPED-ADDRESS and the TURN attributes like it write it.
fn xor_address(address: SocketAddr, transaction: &[u8; 12]) -> Vec<u8> {
    let mut value = vec![0u8];
    let port = address.port() ^ u16::from_be_bytes([MAGIC_COOKIE[0], MAGIC_COOKIE[1]]);
    let mask = [&MAGIC_COOKIE[..], &transaction[..]].concat();
    match address.ip() {
        IpAddr::V4(ip) => {
            value.push(1);
            value.extend(port.to_be_bytes());
            value.extend(ip.octets().iter().zip(&mask).map(|(byte, m)| byte ^ m));
        }
        IpAddr::V6(ip) => {
            value.push(2);
            value.extend(port.to_be_bytes());
            value.extend(ip.octets().iter().zip(&mask).map(|(byte, m)| byte ^ m));
        }
    }
    value
}

/// A STUN message read: its type, transaction, and attributes, each with where its header starts.
struct Message<'a> {
    kind: u16,
    transaction: [u8; 12],
    bytes: &'a [u8],
    attributes: Vec<(u16, &'a [u8], usize)>,
}

impl<'a> Message<'a> {
    /// None for anything that isn't a whole STUN message, such as ChannelData or a packet cut short.
    fn parse(packet: &'a [u8]) -> Option<Self> {
        if packet.len() < HEADER || packet[0] & 0xC0 != 0 || packet[4..8] != MAGIC_COOKIE {
            return None;
        }
        let length = u16::from_be_bytes([packet[2], packet[3]]) as usize;
        if !length.is_multiple_of(4) {
            return None;
        }
        let bytes = packet.get(..HEADER + length)?;
        let mut attributes = Vec::new();
        let mut at = HEADER;
        while at + 4 <= bytes.len() {
            let kind = u16::from_be_bytes([bytes[at], bytes[at + 1]]);
            let size = u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
            let value = bytes.get(at + 4..at + 4 + size)?;
            attributes.push((kind, value, at));
            at += 4 + size.div_ceil(4) * 4;
        }
        Some(Message {
            kind: u16::from_be_bytes([bytes[0], bytes[1]]),
            transaction: bytes[8..HEADER].try_into().ok()?,
            bytes,
            attributes,
        })
    }

    fn method(&self) -> u16 {
        (self.kind & 0x000F) | ((self.kind >> 1) & 0x0070) | ((self.kind >> 2) & 0x0F80)
    }

    fn class(&self) -> u8 {
        (((self.kind >> 4) & 1) | ((self.kind >> 7) & 2)) as u8
    }

    fn get(&self, kind: u16) -> Option<&'a [u8]> {
        self.attributes.iter().find(|(k, ..)| *k == kind).map(|(_, value, _)| *value)
    }

    fn text(&self, kind: u16) -> Option<String> {
        self.get(kind).and_then(|value| String::from_utf8(value.to_vec()).ok())
    }

    fn address(&self, kind: u16) -> Option<SocketAddr> {
        stun::address(self.get(kind)?, Some(&self.transaction))
    }

    fn lifetime(&self) -> Option<u32> {
        Some(u32::from_be_bytes(self.get(LIFETIME)?.try_into().ok()?))
    }

    fn error_code(&self) -> Option<u16> {
        let value = self.get(ERROR_CODE)?;
        Some((*value.get(2)? & 0x07) as u16 * 100 + *value.get(3)? as u16)
    }

    /// Whether MESSAGE-INTEGRITY is there, and right for `key`. None when it isn't there.
    fn integrity(&self, key: &[u8]) -> Option<bool> {
        let (_, value, at) = self.attributes.iter().find(|(k, ..)| *k == MESSAGE_INTEGRITY)?;
        let mut covered = self.bytes[..*at].to_vec();
        covered[2..4].copy_from_slice(&((*at - HEADER + 24) as u16).to_be_bytes());
        Some(hmac_sha1(key, &covered)[..] == value[..])
    }
}

/// Long-term credentials (RFC 8489, 9.2): the realm and nonce the server gave, and the key from them.
#[derive(Clone)]
struct Auth {
    username: String,
    password: String,
    realm: String,
    nonce: String,
    key: [u8; 16],
}

impl Auth {
    fn new(username: &str, password: &str, realm: String, nonce: String) -> Self {
        let key = long_term_key(username, &realm, password);
        Auth { username: username.into(), password: password.into(), realm, nonce, key }
    }

    /// The server's new nonce (and realm, when it gave one), as a 438 Stale Nonce or a 401 sends.
    fn renew(&mut self, message: &Message) -> bool {
        let Some(nonce) = message.text(NONCE) else {
            return false;
        };
        let realm = message.text(REALM).unwrap_or_else(|| self.realm.clone());
        *self = Auth::new(&self.username, &self.password, realm, nonce);
        true
    }
}

/// MD5(username ":" realm ":" password).
fn long_term_key(username: &str, realm: &str, password: &str) -> [u8; 16] {
    md5::Md5::digest(format!("{username}:{realm}:{password}").as_bytes()).into()
}

fn transaction() -> [u8; 12] {
    use rand::RngExt;
    rand::rng().random()
}

fn allocate_request(transaction: &[u8; 12], auth: Option<&Auth>) -> Vec<u8> {
    let builder = Builder::new(ALLOCATE, REQUEST, transaction)
        .attribute(REQUESTED_TRANSPORT, &[UDP, 0, 0, 0])
        .attribute(LIFETIME, &ASK_LIFETIME.to_be_bytes());
    match auth {
        Some(auth) => builder.credentials(auth),
        None => builder,
    }
    .fingerprint()
    .finish()
}

/// A Send indication: `data` for the server to send on to `peer` from the relayed address.
fn send_indication(transaction: &[u8; 12], peer: SocketAddr, data: &[u8]) -> Vec<u8> {
    Builder::new(SEND, INDICATION, transaction)
        .attribute(XOR_PEER_ADDRESS, &xor_address(peer, transaction))
        .attribute(DATA_ATTRIBUTE, data)
        .finish()
}

/// What a Data indication carries, and the peer it came from. None for any other message.
fn read_data_indication(packet: &[u8]) -> Option<(Vec<u8>, SocketAddr)> {
    let message = Message::parse(packet)?;
    if message.method() != DATA || message.class() != INDICATION {
        return None;
    }
    Some((message.get(DATA_ATTRIBUTE)?.to_vec(), message.address(XOR_PEER_ADDRESS)?))
}

/// Sends `request` to `server` and waits for the response to `transaction`, asking again every half second, until
/// `deadline`.
async fn exchange(
    socket: &UdpSocket,
    server: SocketAddr,
    request: &[u8],
    transaction: &[u8; 12],
    deadline: tokio::time::Instant,
) -> Option<Vec<u8>> {
    let mut buffer = vec![0u8; super::webrtc::MAX_DATAGRAM];
    loop {
        socket.send_to(request, server).await.ok()?;
        let answer = async {
            loop {
                let (len, from) = socket.recv_from(&mut buffer).await.ok()?;
                if from == server && len >= HEADER && buffer[8..HEADER] == transaction[..] {
                    return Some(buffer[..len].to_vec());
                }
            }
        };
        let wait_until = deadline.min(tokio::time::Instant::now() + RESEND_AFTER);
        match tokio::time::timeout_at(wait_until, answer).await {
            Ok(answer) => return answer,
            Err(_) if tokio::time::Instant::now() >= deadline => return None,
            Err(_) => {}
        }
    }
}

/// Asks `server` for an allocation, within `wait`: first without credentials, for the realm and nonce of its 401,
/// then with them, and again with a new nonce when it says the one used is stale (438). None when it can't be had.
pub(crate) async fn allocate(server: &Server, wait: Duration) -> Option<Arc<Relay>> {
    let deadline = tokio::time::Instant::now() + wait;
    let any = match server.address {
        SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    };
    // Bound to every interface, so the route to the server is the system's.
    let socket = UdpSocket::bind(SocketAddr::new(any, 0)).await.ok()?;
    let mut auth: Option<Auth> = None;
    for _ in 0..4 {
        let transaction = transaction();
        let request = allocate_request(&transaction, auth.as_ref());
        let answer = exchange(&socket, server.address, &request, &transaction, deadline).await?;
        let message = Message::parse(&answer)?;
        if message.method() != ALLOCATE {
            return None;
        }
        match (message.class(), auth.as_mut()) {
            (SUCCESS, Some(auth)) => {
                if message.integrity(&auth.key) == Some(false) {
                    return None;
                }
                let relayed = message.address(XOR_RELAYED_ADDRESS)?;
                let lifetime = message.lifetime().unwrap_or(ASK_LIFETIME);
                return Some(Relay::start(Arc::new(socket), server, relayed, auth.clone(), lifetime));
            }
            (ERROR, None) if message.error_code() == Some(401) => {
                let (Some(realm), Some(nonce)) = (message.text(REALM), message.text(NONCE)) else {
                    return None;
                };
                auth = Some(Auth::new(&server.username, &server.credential, realm, nonce));
            }
            (ERROR, Some(auth)) if message.error_code() == Some(438) => {
                if !auth.renew(&message) {
                    return None;
                }
            }
            // A 401 with credentials is a username or password the server doesn't take, and a success without
            // them is a server not asking for any, which the relay this app uses always does.
            _ => return None,
        }
    }
    None
}

/// A request sent after the allocation, kept until its answer so it can be sent again with a new nonce.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pending {
    Refresh(u32),
    Permission(IpAddr),
}

struct State {
    auth: Auth,
    /// When each peer's permission was last asked for.
    permissions: HashMap<IpAddr, Instant>,
    pending: HashMap<[u8; 12], Pending>,
}

/// An allocation on a TURN server: the relayed address offered as a candidate, and the socket its traffic goes
/// through. Dropped, it is let go at the server.
pub(crate) struct Relay {
    socket: Arc<UdpSocket>,
    server: SocketAddr,
    host: String,
    relayed: SocketAddr,
    state: Mutex<State>,
    refresher: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Relay {
    fn start(socket: Arc<UdpSocket>, server: &Server, relayed: SocketAddr, auth: Auth, lifetime: u32) -> Arc<Self> {
        let relay = Arc::new(Relay {
            socket,
            server: server.address,
            host: server.host.clone(),
            relayed,
            state: Mutex::new(State { auth, permissions: HashMap::new(), pending: HashMap::new() }),
            refresher: Mutex::new(None),
        });
        // A minute before it runs out, so a lost Refresh can be sent again in time.
        let every = Duration::from_secs(lifetime.saturating_sub(60).max(30) as u64);
        let weak: Weak<Relay> = Arc::downgrade(&relay);
        let refresher = tokio::spawn(async move {
            loop {
                sleep(every).await;
                let Some(relay) = weak.upgrade() else {
                    return;
                };
                if let Some(request) = relay.request(Pending::Refresh(ASK_LIFETIME)) {
                    let _ = relay.socket.send_to(&request, relay.server).await;
                }
            }
        });
        if let Ok(mut held) = relay.refresher.lock() {
            *held = Some(refresher);
        }
        relay
    }

    /// The address the server relays from, offered as the relayed candidate.
    pub(crate) fn relayed(&self) -> SocketAddr {
        self.relayed
    }

    /// The server's name, as a connection's route shows it.
    pub(crate) fn host(&self) -> &str {
        &self.host
    }

    /// The socket the relay's traffic goes through, read for the server's Data indications and answers.
    pub(crate) fn socket(&self) -> &Arc<UdpSocket> {
        &self.socket
    }

    /// The server's address, the only one the relay's socket takes packets from.
    pub(crate) fn server(&self) -> SocketAddr {
        self.server
    }

    /// The local socket the relay's traffic goes through.
    pub(crate) fn local(&self) -> Option<SocketAddr> {
        self.socket.local_addr().ok()
    }

    /// `pending` written with the current credentials, and kept for its answer.
    fn request(&self, pending: Pending) -> Option<Vec<u8>> {
        let mut state = self.state.lock().ok()?;
        let transaction = transaction();
        state.pending.insert(transaction, pending);
        Some(write_request(&transaction, pending, &state.auth))
    }

    /// Sends `data` to `peer` through the server, asking for a permission for the peer first when it has none, or
    /// one about to run out.
    pub(crate) async fn send(&self, peer: SocketAddr, data: &[u8]) {
        let fresh = self.state.lock().is_ok_and(|mut state| {
            let fresh = state.permissions.get(&peer.ip()).is_some_and(|at| at.elapsed() < PERMISSION_REFRESH);
            if !fresh {
                state.permissions.insert(peer.ip(), Instant::now());
            }
            fresh
        });
        if !fresh && let Some(request) = self.request(Pending::Permission(peer.ip())) {
            let _ = self.socket.send_to(&request, self.server).await;
        }
        let _ = self.socket.send_to(&send_indication(&transaction(), peer, data), self.server).await;
    }

    /// A packet from the server: what a Data indication carries and the peer it came from, or None for an answer
    /// to this relay's own requests, which it takes care of here (a stale nonce is renewed and the request sent
    /// again).
    pub(crate) async fn receive(&self, packet: &[u8]) -> Option<(Vec<u8>, SocketAddr)> {
        if let Some(data) = read_data_indication(packet) {
            return Some(data);
        }
        let message = Message::parse(packet)?;
        let again = {
            let mut state = self.state.lock().ok()?;
            let pending = state.pending.remove(&message.transaction)?;
            if message.class() != ERROR {
                return None;
            }
            match message.error_code() {
                Some(438) if state.auth.renew(&message) => {
                    let transaction = transaction();
                    state.pending.insert(transaction, pending);
                    Some(write_request(&transaction, pending, &state.auth))
                }
                _ => {
                    // Asked for again the next time something is sent there.
                    if let Pending::Permission(ip) = pending {
                        state.permissions.remove(&ip);
                    }
                    None
                }
            }
        };
        if let Some(again) = again {
            let _ = self.socket.send_to(&again, self.server).await;
        }
        None
    }
}

fn write_request(transaction: &[u8; 12], pending: Pending, auth: &Auth) -> Vec<u8> {
    match pending {
        Pending::Refresh(lifetime) => {
            Builder::new(REFRESH, REQUEST, transaction).attribute(LIFETIME, &lifetime.to_be_bytes())
        }
        Pending::Permission(ip) => Builder::new(CREATE_PERMISSION, REQUEST, transaction)
            .attribute(XOR_PEER_ADDRESS, &xor_address(SocketAddr::new(ip, 0), transaction)),
    }
    .credentials(auth)
    .fingerprint()
    .finish()
}

impl Drop for Relay {
    /// Lets the allocation go at once, rather than holding the server's port until it runs out.
    fn drop(&mut self) {
        if let Ok(mut refresher) = self.refresher.lock()
            && let Some(refresher) = refresher.take()
        {
            refresher.abort();
        }
        if let Ok(state) = self.state.lock() {
            let release = write_request(&transaction(), Pending::Refresh(0), &state.auth);
            let _ = self.socket.try_send_to(&release, self.server);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// The address the server saw the client at, which it answers an allocation with.
    const XOR_MAPPED_ADDRESS: u16 = 0x0020;
    pub(crate) const USER: &str = "1766300000:42";
    pub(crate) const PASSWORD: &str = "c2VjcmV0LWZvci10ZXN0cw==";
    const TEST_REALM: &str = "relay.test";

    /// What the fake server was asked, in order: "401", "refused" (signed wrongly), "438", "allocate",
    /// "permission <ip>", "refresh <lifetime>", "send", "data".
    pub(crate) type Log = Arc<Mutex<Vec<String>>>;

    /// A TURN server on this computer for one client: it asks for credentials, and with `stale_once` says the
    /// first nonce used is stale, then relays from a socket of its own to peers with a permission.
    pub(crate) async fn fake_server(stale_once: bool) -> (Server, Log) {
        let socket = Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap());
        let address = socket.local_addr().unwrap();
        let log: Log = Arc::default();
        let seen = log.clone();
        tokio::spawn(async move {
            let key = long_term_key(USER, TEST_REALM, PASSWORD);
            let mut nonce = 1u32;
            let mut stale = stale_once;
            let mut relay: Option<Arc<UdpSocket>> = None;
            let permissions: Arc<Mutex<Vec<IpAddr>>> = Arc::default();
            let mut buffer = vec![0u8; 4096];
            while let Ok((len, client)) = socket.recv_from(&mut buffer).await {
                let packet = buffer[..len].to_vec();
                let Some(message) = Message::parse(&packet) else { continue };
                let note = |text: String| seen.lock().unwrap().push(text);
                let t = message.transaction;
                let reply = |method: u16, class: u8| Builder::new(method, class, &t);
                let error = |method: u16, code: u16, nonce: u32| {
                    reply(method, ERROR)
                        .attribute(ERROR_CODE, &[0, 0, (code / 100) as u8, (code % 100) as u8])
                        .attribute(REALM, TEST_REALM.as_bytes())
                        .attribute(NONCE, format!("nonce-{nonce}").as_bytes())
                        .finish()
                };
                if message.class() == INDICATION && message.method() == SEND {
                    note(String::from("send"));
                    let peer = message.address(XOR_PEER_ADDRESS).unwrap();
                    if let Some(relay) = &relay
                        && permissions.lock().unwrap().contains(&peer.ip())
                    {
                        let _ = relay.send_to(message.get(DATA_ATTRIBUTE).unwrap(), peer).await;
                    }
                    continue;
                }
                if message.class() != REQUEST {
                    continue;
                }
                // Every request needs the credentials and the current nonce.
                let Some(given) = message.text(NONCE) else {
                    note(String::from("401"));
                    let _ = socket.send_to(&error(message.method(), 401, nonce), client).await;
                    continue;
                };
                // A request not signed with the long-term key, or without a right FINGERPRINT, is refused as a
                // real server refuses it.
                let at = packet.len().saturating_sub(8);
                let fingerprinted = message.get(FINGERPRINT).and_then(|value| <[u8; 4]>::try_from(value).ok())
                    == Some((crc32(&packet[..at]) ^ 0x5354_554E).to_be_bytes());
                if message.text(USERNAME).as_deref() != Some(USER) || message.integrity(&key) != Some(true) || !fingerprinted {
                    note(String::from("refused"));
                    let _ = socket.send_to(&error(message.method(), 401, nonce), client).await;
                    continue;
                }
                if stale || given != format!("nonce-{nonce}") {
                    stale = false;
                    nonce += 1;
                    note(String::from("438"));
                    let _ = socket.send_to(&error(message.method(), 438, nonce), client).await;
                    continue;
                }
                let answer = match message.method() {
                    ALLOCATE => {
                        note(String::from("allocate"));
                        let relayed = Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap());
                        let address = relayed.local_addr().unwrap();
                        let (to_client, from_server, permitted, seen) =
                            (socket.clone(), client, permissions.clone(), seen.clone());
                        let reading = relayed.clone();
                        tokio::spawn(async move {
                            let mut buffer = vec![0u8; 4096];
                            while let Ok((len, peer)) = reading.recv_from(&mut buffer).await {
                                if !permitted.lock().unwrap().contains(&peer.ip()) {
                                    continue;
                                }
                                seen.lock().unwrap().push(String::from("data"));
                                let t = transaction();
                                let data = Builder::new(DATA, INDICATION, &t)
                                    .attribute(XOR_PEER_ADDRESS, &xor_address(peer, &t))
                                    .attribute(DATA_ATTRIBUTE, &buffer[..len])
                                    .finish();
                                let _ = to_client.send_to(&data, from_server).await;
                            }
                        });
                        relay = Some(relayed);
                        reply(ALLOCATE, SUCCESS)
                            .attribute(XOR_RELAYED_ADDRESS, &xor_address(address, &t))
                            .attribute(XOR_MAPPED_ADDRESS, &xor_address(client, &t))
                            .attribute(LIFETIME, &ASK_LIFETIME.to_be_bytes())
                    }
                    CREATE_PERMISSION => {
                        let peer = message.address(XOR_PEER_ADDRESS).unwrap();
                        note(format!("permission {}", peer.ip()));
                        permissions.lock().unwrap().push(peer.ip());
                        reply(CREATE_PERMISSION, SUCCESS)
                    }
                    REFRESH => {
                        let lifetime = message.lifetime().unwrap();
                        note(format!("refresh {lifetime}"));
                        reply(REFRESH, SUCCESS).attribute(LIFETIME, &lifetime.to_be_bytes())
                    }
                    _ => continue,
                };
                let _ = socket.send_to(&answer.integrity(&key).fingerprint().finish(), client).await;
            }
        });
        let server = Server {
            address,
            host: String::from("relay.example"),
            username: USER.into(),
            credential: PASSWORD.into(),
        };
        (server, log)
    }

    /// Waits for the fake server to have been asked `what`.
    pub(crate) async fn asked(log: &Log, what: &str) -> bool {
        for _ in 0..200 {
            if log.lock().unwrap().iter().any(|seen| seen == what) {
                return true;
            }
            sleep(Duration::from_millis(10)).await;
        }
        false
    }

    #[test]
    fn turn_servers_over_udp_with_credentials_are_read_from_the_apis_list() {
        let list = json!({ "iceServers": [
            { "urls": "stun:api.myfi.ws:3478" },
            { "urls": "turn:api.myfi.ws:3478?transport=udp", "username": "1766300000:42", "credential": "c2Vj" },
            { "urls": ["turn:relay.example", "turns:relay.example:5349", "turn:relay.example:3478?transport=tcp", "turn:[2001:db8::1]:3479"],
              "username": "u", "credential": "p" },
            { "urls": "turn:no-credentials.example" },
        ] });
        let found: Vec<(String, String, String, String)> = servers(&list)
            .into_iter()
            .map(|url| (url.host, url.host_port, url.username, url.credential))
            .collect();
        let row = |a: &str, b: &str, c: &str, d: &str| (a.to_string(), b.to_string(), c.to_string(), d.to_string());
        assert_eq!(
            found,
            vec![
                row("api.myfi.ws", "api.myfi.ws:3478", "1766300000:42", "c2Vj"),
                row("relay.example", "relay.example:3478", "u", "p"),
                row("[2001:db8::1]", "[2001:db8::1]:3479", "u", "p"),
            ]
        );
        assert!(servers(&json!({})).is_empty());
        // The STUN list is read as before, with no relay in it.
        assert_eq!(stun::servers(&list), vec!["api.myfi.ws:3478"]);
    }

    #[test]
    fn a_servers_password_is_never_in_its_debug_text() {
        let url = &servers(&json!({ "iceServers": [{ "urls": "turn:r.example", "username": "u", "credential": "hidden-pass" }] }))[0];
        assert!(!format!("{url:?}").contains("hidden-pass"));
        let server = Server { address: "127.0.0.1:3478".parse().unwrap(), host: "r".into(), username: "u".into(), credential: "hidden-pass".into() };
        assert!(!format!("{server:?}").contains("hidden-pass"));
    }

    /// RFC 5769, 2.4: a request with long-term authentication, its username and password after SASLprep.
    #[test]
    fn message_integrity_matches_the_rfc_5769_long_term_sample() {
        let expected = hex::decode(concat!(
            "000100602112a44278ad3433c6ad72c029da412e",
            "00060012e3839ee38388e383aae38383e382afe382b90000",
            "0015001c662f2f3439396b39353464364f4c33346f4c39465354767936347341",
            "0014000b6578616d706c652e6f726700",
            "00080014f67024656dd64a3e02b8e0712e85c9a28ca89666",
        ))
        .unwrap();
        let transaction: [u8; 12] = expected[8..20].try_into().unwrap();
        let username = "\u{30DE}\u{30C8}\u{30EA}\u{30C3}\u{30AF}\u{30B9}";
        let key = long_term_key(username, "example.org", "TheMatrIX");
        let written = Builder::new(0x001, REQUEST, &transaction)
            .attribute(USERNAME, username.as_bytes())
            .attribute(NONCE, b"f//499k954d6OL34oL9FSTvy64sA")
            .attribute(REALM, b"example.org")
            .integrity(&key)
            .finish();
        assert_eq!(hex::encode(&written), hex::encode(&expected));
        let read = Message::parse(&expected).unwrap();
        assert_eq!(read.integrity(&key), Some(true));
        assert_eq!(read.integrity(&long_term_key(username, "example.org", "wrong")), Some(false));
    }

    /// RFC 5769, 2.2: its FINGERPRINT is the CRC-32 of all before it, XORed with 0x5354554e.
    #[test]
    fn a_fingerprint_matches_the_rfc_5769_sample_response() {
        let packet = hex::decode(concat!(
            "0101003c2112a442b7e7a701bc34d686fa87dfae",
            "8022000b7465737420766563746f7220",
            "002000080001a147e112a643",
            "000800142b91f599fd9e90c38c7489f92af9ba53f06be7d7",
            "80280004c07d4c96",
        ))
        .unwrap();
        let at = packet.len() - 8;
        assert_eq!(crc32(&packet[..at]) ^ 0x5354_554E, 0xc07d_4c96);
    }

    #[test]
    fn a_send_indication_wraps_a_packet_for_its_peer_and_a_data_indication_unwraps_one() {
        let peer: SocketAddr = "203.0.113.9:61234".parse().unwrap();
        let t = [7u8; 12];
        let sent = send_indication(&t, peer, b"hello peer");
        let message = Message::parse(&sent).unwrap();
        assert_eq!((message.method(), message.class()), (SEND, INDICATION));
        assert_eq!(message.address(XOR_PEER_ADDRESS), Some(peer));
        assert_eq!(message.get(DATA_ATTRIBUTE), Some(&b"hello peer"[..]));
        assert_eq!(message_type(SEND, INDICATION), 0x0016);

        let data = Builder::new(DATA, INDICATION, &t)
            .attribute(XOR_PEER_ADDRESS, &xor_address(peer, &t))
            .attribute(DATA_ATTRIBUTE, b"from the peer")
            .finish();
        assert_eq!(read_data_indication(&data), Some((b"from the peer".to_vec(), peer)));
        // A Send indication, a response, ChannelData, and a packet cut short are not data from a peer.
        assert_eq!(read_data_indication(&sent), None);
        assert_eq!(read_data_indication(&[0x40, 0x00, 0x00, 0x04, 1, 2, 3, 4]), None);
        assert_eq!(read_data_indication(&data[..data.len() - 3]), None);
    }

    #[tokio::test]
    async fn an_allocation_asks_with_credentials_after_the_servers_401() {
        let (server, log) = fake_server(false).await;
        let relay = allocate(&server, Duration::from_secs(30)).await.expect("an allocation");
        assert_eq!(relay.relayed().ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(relay.host(), "relay.example");
        assert_eq!(log.lock().unwrap().clone(), vec!["401", "allocate"]);
    }

    #[tokio::test]
    async fn a_stale_nonce_is_renewed_and_asked_again() {
        let (server, log) = fake_server(true).await;
        let relay = allocate(&server, Duration::from_secs(30)).await.expect("an allocation after the stale nonce");
        assert_eq!(log.lock().unwrap().clone(), vec!["401", "438", "allocate"]);
        // A later request whose nonce went stale is sent again with the server's new one.
        relay.state.lock().unwrap().auth.nonce = String::from("nonce-old");
        let request = relay.request(Pending::Refresh(ASK_LIFETIME)).unwrap();
        relay.socket.send_to(&request, server.address).await.unwrap();
        let mut buffer = vec![0u8; 2048];
        let (len, _) = relay.socket.recv_from(&mut buffer).await.unwrap();
        assert_eq!(Message::parse(&buffer[..len]).unwrap().error_code(), Some(438));
        assert_eq!(relay.receive(&buffer[..len]).await, None, "the stale answer is taken here");
        let (len, _) = relay.socket.recv_from(&mut buffer).await.unwrap();
        assert_eq!(relay.receive(&buffer[..len]).await, None, "and so is the success that follows");
        assert_eq!(log.lock().unwrap().clone(), vec!["401", "438", "allocate", "438", "refresh 600"]);
        assert!(relay.state.lock().unwrap().pending.is_empty());
    }

    #[tokio::test]
    async fn a_wrong_password_or_a_silent_server_gives_no_relay() {
        let (mut server, log) = fake_server(false).await;
        server.credential = String::from("wrong");
        assert!(allocate(&server, Duration::from_secs(30)).await.is_none());
        assert_eq!(log.lock().unwrap().clone(), vec!["401", "refused"]);
        let silent = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        server.address = silent.local_addr().unwrap();
        assert!(allocate(&server, Duration::from_millis(50)).await.is_none());
    }

    #[tokio::test]
    async fn packets_to_a_peer_go_with_a_permission_and_its_answers_come_back_unwrapped() {
        let (server, log) = fake_server(false).await;
        let relay = allocate(&server, Duration::from_secs(30)).await.unwrap();
        let peer = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let peer_address = peer.local_addr().unwrap();
        relay.send(peer_address, b"to the peer").await;
        let mut buffer = vec![0u8; 2048];
        let (len, from) = peer.recv_from(&mut buffer).await.unwrap();
        assert_eq!(&buffer[..len], b"to the peer");
        assert_eq!(from, relay.relayed(), "the peer hears it from the relayed address");
        assert_eq!(log.lock().unwrap().iter().filter(|seen| seen.starts_with("permission")).count(), 1);
        relay.send(peer_address, b"again").await;
        peer.recv_from(&mut buffer).await.unwrap();
        assert_eq!(
            log.lock().unwrap().iter().filter(|seen| seen.starts_with("permission")).count(),
            1,
            "a permission is asked for once while it lasts"
        );

        peer.send_to(b"back to you", relay.relayed()).await.unwrap();
        let unwrapped = loop {
            let (len, _) = relay.socket().recv_from(&mut buffer).await.unwrap();
            if let Some(unwrapped) = relay.receive(&buffer[..len]).await {
                break unwrapped;
            }
        };
        assert_eq!(unwrapped, (b"back to you".to_vec(), peer_address));
    }

    #[tokio::test]
    async fn a_relay_dropped_lets_its_allocation_go() {
        let (server, log) = fake_server(false).await;
        let relay = allocate(&server, Duration::from_secs(30)).await.unwrap();
        drop(relay);
        assert!(asked(&log, "refresh 0").await, "{:?}", log.lock().unwrap());
    }
}
