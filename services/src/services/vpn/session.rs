//! The OpenVPN client's state, without sockets or clocks of its own: packets received go in (`receive`), packets to
//! send come out (`take_outgoing`), IP packets go through the tunnel both ways (`send_ip`, `take_ip`), and time
//! passes only when the caller says (`tick` with the time now, `next_timeout`), so its tests decide every moment.
//!
//! What it does, as AWS Client VPN needs: the reset handshake, TLS over the control channel (with tls-crypt when the
//! profile has it), key method 2 with the username and password, PUSH_REQUEST and PUSH_REPLY, the AES-256-GCM data
//! channel with its keys from TLS's exporter (tls-ekm) or OpenVPN's PRF, pings, ping-restart, new keys when either
//! side asks (soft reset), and the server's AUTH_FAILED (with challenges), RESTART and HALT.

use super::crypto::{DataKeys, EKM_LABEL, KeySource, PING, TlsCrypt, prf_key_block};
use super::messages::{self, Challenge, ClientHello, Pushed, ServerHello};
use super::reliable::Reliable;
use super::wire::{self, Control, Wrap};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The most TLS bytes in one control packet (OpenVPN's tls-mtu is 1250 for the whole packet).
const MOST_CONTROL: usize = 1100;
/// How long a handshake may take (OpenVPN's hand-window).
const HAND_WINDOW: Duration = Duration::from_secs(60);
/// How long an old key still opens packets after a new one is ready (OpenVPN's transition window).
const TRANSITION: Duration = Duration::from_secs(60);
/// How often PUSH_REQUEST is asked again until the server answers.
const PUSH_AGAIN: Duration = Duration::from_secs(5);
/// Pings and the silence that ends a session, unless the server pushes its own.
const PING_EVERY: Duration = Duration::from_secs(10);
const PING_RESTART: Duration = Duration::from_secs(120);
/// The most of a message the server hasn't ended yet that is kept (OpenVPN's own messages are at most 2,048 bytes):
/// a server sending text with no end is ended, not kept in memory for as long as it sends.
const MOST_MESSAGE: usize = 16 * 1024;
/// The longest wait a pushed or configured number of seconds is taken as: the server and the profile can say any
/// number, and a time that far past now can't be held (adding it panicked).
const MOST_SECONDS: u64 = 10 * 365 * 24 * 60 * 60;

/// `secs` seconds (a `ping`, `ping-restart` or `reneg-sec`), at most `MOST_SECONDS`.
fn seconds(secs: u64) -> Duration {
    Duration::from_secs(secs.min(MOST_SECONDS))
}

/// What the client needs from the profile and the person.
#[derive(Clone)]
pub struct Settings {
    pub tls: Arc<rustls::ClientConfig>,
    pub server_name: rustls::pki_types::ServerName<'static>,
    pub tls_crypt: Option<Vec<u8>>,
    pub tcp: bool,
    /// The username and password (with a one-time code already in it, when there's one).
    pub credentials: Option<(String, String)>,
    /// Seconds between new keys this side asks for (0: never).
    pub reneg_sec: u64,
    /// The app's version, for the peer info.
    pub version: String,
}

/// What happened, for the caller to say.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The tunnel is up, with what the server pushed.
    Connected(Pushed),
    /// New keys are in use.
    Rekeyed,
    /// The server needs a one-time code: connect again with the answer.
    Challenge(Challenge),
    /// It didn't connect, or the session ended: why.
    Ended(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Our reset sent, waiting for the server's (and for ours to be acked).
    Reset,
    /// The TLS handshake.
    Tls,
    /// Our key method 2 message sent, waiting for the server's.
    Hello,
    /// Keys made (or, for the first key, waiting for PUSH_REPLY).
    Ready,
}

struct KeyState {
    id: u8,
    reliable: Reliable,
    tls: rustls::ClientConnection,
    source: KeySource,
    stage: Stage,
    peer_reset: bool,
    /// What TLS gave so far, not yet read.
    plain: Vec<u8>,
    server: Option<ServerHello>,
    data: Option<DataKeys>,
    born: Instant,
    /// When an old key stops opening packets.
    retire_at: Option<Instant>,
}

/// The client.
pub struct Client {
    settings: Settings,
    wrap: Wrap,
    local_sid: [u8; 8],
    remote_sid: Option<[u8; 8]>,
    keys: Vec<KeyState>,
    /// The key data is sent with.
    primary: Option<u8>,
    next_key_id: u8,
    partial: Pushed,
    pushed: Option<Pushed>,
    push_asked: Option<Instant>,
    started: Instant,
    wall_start: u32,
    last_in: Instant,
    last_out: Instant,
    outgoing: VecDeque<Vec<u8>>,
    ip: VecDeque<Vec<u8>>,
    events: VecDeque<Event>,
    ended: bool,
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    rand::fill(&mut bytes[..]);
    bytes
}

impl Client {
    /// A client starting now: its first packet (the reset) is ready to send.
    pub fn new(settings: Settings, now: Instant) -> Result<Client, String> {
        let wrap = match &settings.tls_crypt {
            Some(key) => Wrap::Crypt(Box::new(TlsCrypt::new(key, false)?)),
            None => Wrap::Plain,
        };
        let wall_start = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(1);
        let mut client = Client {
            settings,
            wrap,
            local_sid: random(),
            remote_sid: None,
            keys: Vec::new(),
            primary: None,
            next_key_id: 1,
            partial: Pushed::default(),
            pushed: None,
            push_asked: None,
            started: now,
            wall_start,
            last_in: now,
            last_out: now,
            outgoing: VecDeque::new(),
            ip: VecDeque::new(),
            events: VecDeque::new(),
            ended: false,
        };
        let key = client.new_key(0, now)?;
        client.keys.push(key);
        client.keys[0].reliable.queue(wire::P_CONTROL_HARD_RESET_CLIENT_V2, Vec::new());
        client.flush(now);
        Ok(client)
    }

    fn new_key(&self, id: u8, now: Instant) -> Result<KeyState, String> {
        let tls = rustls::ClientConnection::new(self.settings.tls.clone(), self.settings.server_name.clone()).map_err(|e| e.to_string())?;
        Ok(KeyState {
            id,
            reliable: Reliable::default(),
            tls,
            source: KeySource { pre_master: random(), random1: random(), random2: random() },
            stage: Stage::Reset,
            peer_reset: false,
            plain: Vec::new(),
            server: None,
            data: None,
            born: now,
            retire_at: None,
        })
    }

    /// What the server pushed, once connected.
    pub fn pushed(&self) -> Option<&Pushed> {
        self.pushed.as_ref()
    }

    pub fn is_connected(&self) -> bool {
        self.pushed.is_some() && !self.ended
    }

    pub fn is_ended(&self) -> bool {
        self.ended
    }

    pub fn take_outgoing(&mut self) -> Vec<Vec<u8>> {
        self.outgoing.drain(..).collect()
    }

    pub fn take_ip(&mut self) -> Vec<Vec<u8>> {
        self.ip.drain(..).collect()
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        self.events.drain(..).collect()
    }

    fn end(&mut self, why: String) {
        if !self.ended {
            self.ended = true;
            self.events.push_back(Event::Ended(why));
        }
    }

    fn net_time(&self, now: Instant) -> u32 {
        self.wall_start.wrapping_add(now.saturating_duration_since(self.started).as_secs() as u32)
    }

    /// A packet from the server.
    pub fn receive(&mut self, packet: &[u8], now: Instant) {
        if self.ended || packet.is_empty() {
            return;
        }
        let opcode = packet[0] >> 3;
        let key_id = packet[0] & 7;
        if opcode == super::crypto::P_DATA_V1 || opcode == super::crypto::P_DATA_V2 {
            let Some(key) = self.keys.iter_mut().find(|k| k.id == key_id) else { return };
            let Some(data) = key.data.as_mut() else { return };
            let Ok(plain) = data.open(packet) else { return };
            self.last_in = now;
            let compression = self.pushed.as_ref().map(|p| p.compression).unwrap_or_default();
            if plain == PING {
                return;
            }
            if let Some(ip) = compression.unframe(&plain) {
                self.ip.push_back(ip);
            }
            return;
        }
        let Ok(control) = Control::decode(packet, &mut self.wrap) else { return };
        if let Some(remote) = self.remote_sid {
            if control.session != remote {
                return;
            }
        } else if control.opcode == wire::P_CONTROL_HARD_RESET_SERVER_V2 {
            self.remote_sid = Some(control.session);
        } else {
            return;
        }
        if control.remote_session.is_some_and(|sid| sid != self.local_sid) {
            return;
        }
        self.last_in = now;
        // A new key the server asks for
        if control.opcode == wire::P_CONTROL_SOFT_RESET_V1 && !self.keys.iter().any(|k| k.id == key_id) {
            match self.new_key(key_id, now) {
                Ok(mut key) => {
                    key.reliable.queue(wire::P_CONTROL_SOFT_RESET_V1, Vec::new());
                    self.keys.push(key);
                }
                Err(err) => return self.end(err),
            }
        }
        let Some(at) = self.keys.iter().position(|k| k.id == key_id) else { return };
        let key = &mut self.keys[at];
        key.reliable.acked(&control.acks);
        if let Some(id) = control.packet_id {
            key.reliable.received(id, control.opcode, control.payload);
        }
        for (opcode, payload) in key.reliable.take_in_order() {
            match opcode {
                wire::P_CONTROL_HARD_RESET_SERVER_V2 | wire::P_CONTROL_SOFT_RESET_V1 => key.peer_reset = true,
                wire::P_CONTROL_V1 => {
                    let mut rest = payload.as_slice();
                    while !rest.is_empty() {
                        if key.tls.read_tls(&mut rest).is_err() {
                            break;
                        }
                        if let Err(err) = key.tls.process_new_packets() {
                            let why = format!("TLS with the server failed: {err}");
                            self.end(why);
                            return;
                        }
                    }
                    let mut buf = [0u8; 4096];
                    loop {
                        match key.tls.reader().read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => key.plain.extend_from_slice(&buf[..n]),
                        }
                    }
                }
                _ => {}
            }
        }
        self.progress(at, now);
        self.flush(now);
    }

    /// Moves key `at` along as far as what it received allows.
    fn progress(&mut self, at: usize, now: Instant) {
        let first = at == 0 && self.keys[at].id == 0 && self.pushed.is_none();
        let key = &mut self.keys[at];
        if key.stage == Stage::Reset && key.peer_reset && key.reliable.all_acked() {
            key.stage = Stage::Tls;
        }
        if key.stage == Stage::Tls && !key.tls.is_handshaking() {
            let credentials = match (&self.pushed, &self.settings.credentials) {
                // (A new key signs in again: with the session's token when the server gave one)
                (Some(Pushed { auth_token: Some(token), auth_token_user, .. }), Some((user, _))) => Some((auth_token_user.clone().unwrap_or_else(|| user.clone()), token.clone())),
                (_, c) => c.clone(),
            };
            let hello = ClientHello { source: key.source.clone(), options: messages::options_string(self.settings.tcp), credentials, peer_info: messages::peer_info(&self.settings.version) };
            let _ = key.tls.writer().write_all(&hello.encode());
            key.stage = Stage::Hello;
        }
        if key.stage == Stage::Hello && key.server.is_none() {
            match ServerHello::decode(&key.plain) {
                Ok(Some((hello, used))) => {
                    key.plain.drain(..used);
                    key.server = Some(hello);
                    key.stage = Stage::Ready;
                    if first {
                        let _ = key.tls.writer().write_all(b"PUSH_REQUEST\0");
                        self.push_asked = Some(now);
                    } else if let Err(err) = self.make_keys(at, now) {
                        return self.end(err);
                    }
                }
                Ok(None) => {}
                Err(err) => return self.end(err),
            }
        }
        // (Text messages follow the server's answer: before it's whole, its zero bytes aren't messages' ends, and
        // taking them as such ate the start of an answer that came in two parts)
        if self.keys[at].server.is_none() {
            if self.keys[at].plain.len() > MOST_MESSAGE {
                self.end(String::from("The VPN server sent a message too long to be one of OpenVPN's, so the session ended."));
            }
            return;
        }
        // Text messages
        while let Some((message, used)) = messages::take_message(&self.keys[at].plain) {
            self.keys[at].plain.drain(..used);
            self.message(at, &message, now);
            if self.ended {
                return;
            }
        }
        if self.keys[at].plain.len() > MOST_MESSAGE {
            self.end(String::from("The VPN server sent a message too long to be one of OpenVPN's, so the session ended."));
        }
    }

    fn message(&mut self, at: usize, message: &str, now: Instant) {
        if message.starts_with("PUSH_REPLY") {
            if self.pushed.is_some() {
                return;
            }
            match self.partial.read(message) {
                Ok(true) => {}
                Ok(false) => {
                    let pushed = std::mem::take(&mut self.partial);
                    if let Some(cipher) = &pushed.cipher
                        && cipher != "AES-256-GCM"
                    {
                        return self.end(format!("The server chose the cipher {cipher}; Task Proxy's data channel is AES-256-GCM."));
                    }
                    self.pushed = Some(pushed.clone());
                    if let Err(err) = self.make_keys(at, now) {
                        return self.end(err);
                    }
                    self.events.push_back(Event::Connected(pushed));
                }
                Err(err) => self.end(err),
            }
        } else if message.starts_with("AUTH_FAILED") {
            if let Some(challenge) = messages::challenge_of(message) {
                self.events.push_back(Event::Challenge(challenge));
                self.ended = true;
                return;
            }
            let reason = message.strip_prefix("AUTH_FAILED").unwrap_or_default().trim_start_matches(',').trim();
            self.end(if reason.is_empty() { String::from("The server refused the username or password.") } else { format!("The server refused the username or password: {reason}") });
        } else if message.starts_with("RESTART") {
            self.end(String::from("The server ended the session and asked to connect again."));
        } else if message.starts_with("HALT") {
            self.end(String::from("The server ended the session."));
        }
        // (AUTH_PENDING, INFO and the rest: nothing to do)
    }

    /// Key `at`'s data keys, from TLS's exporter or OpenVPN's PRF, and it becomes the one data is sent with.
    fn make_keys(&mut self, at: usize, now: Instant) -> Result<(), String> {
        let ekm = self.pushed.as_ref().is_some_and(|p| p.ekm);
        let remote = self.remote_sid.unwrap_or_default();
        let key = &mut self.keys[at];
        let block = if ekm {
            key.tls.export_keying_material(vec![0u8; 256], EKM_LABEL, None).map_err(|e| format!("TLS couldn't give the data channel's keys: {e}"))?
        } else {
            let server = key.server.as_ref().ok_or("No key method 2 answer.")?;
            let server_source = KeySource { pre_master: [0; 48], random1: server.random1, random2: server.random2 };
            prf_key_block(&key.source, &server_source, &self.local_sid, &remote)
        };
        key.data = Some(DataKeys::new(&block, false)?);
        let id = key.id;
        let renewed = self.primary.is_some();
        for other in self.keys.iter_mut().filter(|k| k.id != id && k.retire_at.is_none()) {
            other.retire_at = Some(now + TRANSITION);
        }
        self.primary = Some(id);
        if renewed {
            self.events.push_back(Event::Rekeyed);
        }
        Ok(())
    }

    /// An IP packet into the tunnel.
    pub fn send_ip(&mut self, packet: &[u8], now: Instant) {
        if !self.is_connected() {
            return;
        }
        let compression = self.pushed.as_ref().map(|p| p.compression).unwrap_or_default();
        self.send_data(&compression.frame(packet), now);
    }

    fn send_data(&mut self, plain: &[u8], now: Instant) {
        let peer_id = self.pushed.as_ref().and_then(|p| p.peer_id);
        let Some(primary) = self.primary else { return };
        let Some(key) = self.keys.iter_mut().find(|k| k.id == primary) else { return };
        let Some(data) = key.data.as_mut() else { return };
        if let Ok(packet) = data.seal(primary, peer_id, plain) {
            self.outgoing.push_back(packet);
            self.last_out = now;
        }
    }

    /// Control packets due: messages (with acks they carry), and acks alone.
    fn flush(&mut self, now: Instant) {
        // TLS's output into messages
        for key in self.keys.iter_mut() {
            if key.stage == Stage::Reset {
                continue;
            }
            let mut tls_out = Vec::new();
            while key.tls.wants_write() {
                if key.tls.write_tls(&mut tls_out).is_err() {
                    break;
                }
            }
            for chunk in tls_out.chunks(MOST_CONTROL) {
                key.reliable.queue(wire::P_CONTROL_V1, chunk.to_vec());
            }
        }
        let time = self.net_time(now);
        let Client { keys, wrap, outgoing, local_sid, remote_sid, .. } = self;
        for key in keys.iter_mut() {
            for (id, opcode, payload) in key.reliable.due(now) {
                let acks = if remote_sid.is_some() { key.reliable.take_acks(4) } else { Vec::new() };
                let control = Control { opcode, key_id: key.id, session: *local_sid, remote_session: (!acks.is_empty()).then(|| remote_sid.unwrap_or_default()), acks, packet_id: Some(id), payload };
                outgoing.push_back(control.encode(wrap, time));
            }
            while key.reliable.owes_acks() && remote_sid.is_some() {
                let acks = key.reliable.take_acks(wire::MOST_ACKS);
                let control = Control { opcode: wire::P_ACK_V1, key_id: key.id, session: *local_sid, acks, remote_session: *remote_sid, packet_id: None, payload: Vec::new() };
                outgoing.push_back(control.encode(wrap, time));
            }
        }
    }

    /// When `tick` next has something to do.
    pub fn next_timeout(&self) -> Option<Instant> {
        if self.ended {
            return None;
        }
        let mut times: Vec<Instant> = self.keys.iter().filter_map(|k| k.reliable.next_due()).collect();
        times.extend(self.keys.iter().filter_map(|k| k.retire_at));
        match &self.pushed {
            None => {
                times.push(self.started + HAND_WINDOW);
                if let Some(asked) = self.push_asked {
                    times.push(asked + PUSH_AGAIN);
                }
            }
            Some(pushed) => {
                times.push(self.last_out + pushed.ping.map(seconds).unwrap_or(PING_EVERY));
                times.push(self.last_in + pushed.ping_restart.map(seconds).unwrap_or(PING_RESTART));
                let renewing = self.keys.iter().any(|k| k.data.is_none());
                if let Some(born) = self.keys.iter().find(|k| Some(k.id) == self.primary).map(|k| k.born)
                    && self.settings.reneg_sec > 0
                    && !renewing
                {
                    times.push(born + seconds(self.settings.reneg_sec));
                }
                for key in self.keys.iter().filter(|k| k.data.is_none()) {
                    times.push(key.born + HAND_WINDOW);
                }
            }
        }
        times.into_iter().min()
    }

    /// Time passed: messages sent again, pings, the session ended when the server went quiet, new keys asked for.
    pub fn tick(&mut self, now: Instant) {
        if self.ended {
            return;
        }
        match self.pushed.clone() {
            None => {
                if now >= self.started + HAND_WINDOW {
                    let why = if self.remote_sid.is_none() { "The VPN server didn't answer." } else { "Connecting to the VPN server took too long." };
                    return self.end(String::from(why));
                }
                if let Some(asked) = self.push_asked
                    && now >= asked + PUSH_AGAIN
                    && let Some(key) = self.keys.first_mut()
                {
                    let _ = key.tls.writer().write_all(b"PUSH_REQUEST\0");
                    self.push_asked = Some(now);
                }
            }
            Some(pushed) => {
                let restart = pushed.ping_restart.map(seconds).unwrap_or(PING_RESTART);
                if now >= self.last_in + restart {
                    return self.end(String::from("The VPN server stopped answering, so the session ended."));
                }
                if now >= self.last_out + pushed.ping.map(seconds).unwrap_or(PING_EVERY) {
                    self.send_data(&PING, now);
                }
                // Old keys go; a new key that took too long is given up
                self.keys.retain(|k| k.retire_at.is_none_or(|at| now < at) && (k.data.is_some() || now < k.born + HAND_WINDOW));
                let primary_born = self.keys.iter().find(|k| Some(k.id) == self.primary).map(|k| k.born);
                let renewing = self.keys.iter().any(|k| k.data.is_none());
                if self.settings.reneg_sec > 0 && !renewing && primary_born.is_some_and(|born| now >= born + seconds(self.settings.reneg_sec)) {
                    self.renew(now);
                }
            }
        }
        self.flush(now);
    }

    /// Asks the server for new keys (a soft reset).
    pub fn renew(&mut self, now: Instant) {
        let id = self.next_key_id;
        self.next_key_id = if id >= 7 { 1 } else { id + 1 };
        match self.new_key(id, now) {
            Ok(mut key) => {
                key.reliable.queue(wire::P_CONTROL_SOFT_RESET_V1, Vec::new());
                self.keys.push(key);
                self.flush(now);
            }
            Err(err) => self.end(err),
        }
    }

    /// Tells the server this client is leaving (EXIT), then stops.
    pub fn close(&mut self, now: Instant) {
        if let Some(key) = self.keys.iter_mut().find(|k| Some(k.id) == self.primary) {
            let _ = key.tls.writer().write_all(b"EXIT\0");
        }
        self.flush(now);
        self.ended = true;
    }
}

#[cfg(test)]
mod tests {
    use super::super::certs::tests::{TestPki, pki};
    use super::super::profile::{self, tests::{aws_profile, sample_key}};
    use super::super::test_server::{Server, Setup, server_tls};
    use super::*;

    fn settings(pki: &TestPki, password: &str, reneg_sec: u64) -> Settings {
        let read = profile::read(&aws_profile(&pki.ca_pem, &sample_key())).unwrap();
        Settings {
            tls: super::super::certs::client_config(&read).unwrap(),
            server_name: super::super::certs::server_name(&read.remotes[0].host),
            tls_crypt: read.tls_crypt.clone(),
            tcp: false,
            credentials: Some((String::from("pat"), password.to_string())),
            reneg_sec,
            version: String::from("2.3.0"),
        }
    }

    fn setup(pki: &TestPki, ekm: bool) -> Setup {
        Setup {
            tls: server_tls(pki, false),
            tls_crypt: profile::read(&aws_profile(&pki.ca_pem, &sample_key())).unwrap().tls_crypt,
            username: String::from("pat"),
            password: String::from("right"),
            ekm,
            push: String::from("route 10.20.0.0 255.255.0.0,route-gateway 10.8.0.1,topology subnet,ping 10,ping-restart 120,dhcp-option DNS 10.8.0.1,ifconfig 10.8.0.2 255.255.255.0"),
            peer_id: 3,
        }
    }

    /// Passes packets both ways, in memory, until neither side has more.
    fn pump(client: &mut Client, server: &mut Server, now: Instant) {
        for _ in 0..100 {
            let to_server = client.take_outgoing();
            let to_client: Vec<Vec<u8>> = server.outgoing.drain(..).collect();
            if to_server.is_empty() && to_client.is_empty() {
                return;
            }
            to_server.iter().for_each(|p| server.receive(p, now));
            to_client.iter().for_each(|p| client.receive(p, now));
        }
    }

    fn connected(ekm: bool) -> (Client, Server, Instant, TestPki) {
        let pki = pki("server");
        let now = Instant::now();
        let mut server = Server::new(setup(&pki, ekm));
        let mut client = Client::new(settings(&pki, "right", 0), now).unwrap();
        pump(&mut client, &mut server, now);
        let events = client.take_events();
        assert!(matches!(events.as_slice(), [Event::Connected(_)]), "{events:?}");
        (client, server, now, pki)
    }

    #[test]
    fn it_connects_with_tls_crypt_and_the_prf_and_carries_packets_both_ways() {
        let (mut client, mut server, now, _) = connected(false);
        let pushed = client.pushed().unwrap();
        assert_eq!(pushed.address, Some(std::net::Ipv4Addr::new(10, 8, 0, 2)));
        assert_eq!(pushed.peer_id, Some(3));
        assert!(!pushed.ekm);
        let seen = server.seen.lock().unwrap();
        assert_eq!(seen.credentials, vec![(String::from("pat"), String::from("right"))]);
        assert!(seen.peer_info[0].contains("IV_CIPHERS=AES-256-GCM") && seen.peer_info[0].contains(&format!("IV_PROTO={}", messages::IV_PROTO)));
        drop(seen);
        client.send_ip(b"to the server", now);
        pump(&mut client, &mut server, now);
        assert_eq!(server.ip.pop_front().as_deref(), Some(&b"to the server"[..]));
        server.send_ip(b"to the client");
        pump(&mut client, &mut server, now);
        assert_eq!(client.take_ip(), vec![b"to the client".to_vec()]);
    }

    #[test]
    fn keys_come_from_tlss_exporter_when_the_server_says_so() {
        let (mut client, mut server, now, _) = connected(true);
        assert!(client.pushed().unwrap().ekm);
        client.send_ip(b"ekm", now);
        pump(&mut client, &mut server, now);
        assert_eq!(server.ip.pop_front().as_deref(), Some(&b"ekm"[..]));
    }

    #[test]
    fn a_wrong_password_is_refused_and_said() {
        let pki = pki("server");
        let now = Instant::now();
        let mut server = Server::new(setup(&pki, false));
        let mut client = Client::new(settings(&pki, "wrong", 0), now).unwrap();
        pump(&mut client, &mut server, now);
        let events = client.take_events();
        assert!(matches!(&events[..], [Event::Ended(why)] if why.contains("refused the username or password")), "{events:?}");
        assert!(client.is_ended());
        assert_eq!(server.seen.lock().unwrap().refused, 1);
    }

    #[test]
    fn a_lost_reply_is_asked_again_after_its_wait_and_a_silent_server_gives_up() {
        let pki = pki("server");
        let now = Instant::now();
        let mut server = Server::new(setup(&pki, false));
        let mut client = Client::new(settings(&pki, "right", 0), now).unwrap();
        // The first reset is lost
        assert_eq!(client.take_outgoing().len(), 1);
        assert_eq!(client.next_timeout(), Some(now + Duration::from_secs(2)));
        client.tick(now + Duration::from_secs(1));
        assert!(client.take_outgoing().is_empty(), "not before its wait");
        let later = now + Duration::from_secs(2);
        client.tick(later);
        pump(&mut client, &mut server, later);
        assert!(client.is_connected());
        // A server that never answers
        let mut lonely = Client::new(settings(&pki, "right", 0), now).unwrap();
        lonely.tick(now + HAND_WINDOW);
        assert_eq!(lonely.take_events(), vec![Event::Ended(String::from("The VPN server didn't answer."))]);
    }

    #[test]
    fn pings_go_out_when_quiet_and_a_silent_server_ends_the_session() {
        let (mut client, mut server, now, _) = connected(false);
        client.take_outgoing();
        client.tick(now + Duration::from_secs(9));
        assert!(client.take_outgoing().is_empty());
        client.tick(now + Duration::from_secs(10));
        let ping = client.take_outgoing();
        assert_eq!(ping.len(), 1);
        server.receive(&ping[0], now);
        assert!(server.ip.is_empty(), "a ping isn't a packet");
        client.tick(now + Duration::from_secs(119));
        assert!(client.take_events().is_empty());
        client.tick(now + Duration::from_secs(120));
        assert_eq!(client.take_events(), vec![Event::Ended(String::from("The VPN server stopped answering, so the session ended."))]);
    }

    #[test]
    fn new_keys_are_made_when_the_server_asks_and_when_the_client_does() {
        let (mut client, mut server, now, _) = connected(false);
        server.renew(now);
        pump(&mut client, &mut server, now);
        assert_eq!(client.take_events(), vec![Event::Rekeyed]);
        assert_eq!(server.seen.lock().unwrap().credentials.len(), 2, "it signed in again");
        client.send_ip(b"new key", now);
        pump(&mut client, &mut server, now);
        assert_eq!(server.ip.pop_front().as_deref(), Some(&b"new key"[..]));
        // Asked by the client after reneg-sec
        let pki = pki("server");
        let mut server = Server::new(setup(&pki, true));
        let mut client = Client::new(settings(&pki, "right", 30), now).unwrap();
        pump(&mut client, &mut server, now);
        client.take_events();
        let later = now + Duration::from_secs(30);
        client.tick(later);
        pump(&mut client, &mut server, later);
        assert_eq!(client.take_events(), vec![Event::Rekeyed]);
        server.send_ip(b"after");
        pump(&mut client, &mut server, later);
        assert_eq!(client.take_ip(), vec![b"after".to_vec()]);
        // The old key goes after its transition (and, reneg-sec on, the next new key is asked for)
        assert!(client.keys.iter().any(|k| k.id == 0));
        client.tick(later + TRANSITION);
        assert!(!client.keys.iter().any(|k| k.id == 0));
        assert_eq!(client.primary, Some(1));
    }

    #[test]
    fn the_server_ending_the_session_and_asking_for_a_code_are_said() {
        let (mut client, mut server, now, _) = connected(false);
        server.say("RESTART", now);
        pump(&mut client, &mut server, now);
        assert_eq!(client.take_events(), vec![Event::Ended(String::from("The server ended the session and asked to connect again."))]);
        let (mut client, _, now, _) = connected(false);
        client.message(0, "AUTH_FAILED,CRV1:R,E:state1:ZXJpaw==:Enter your code", now);
        assert!(matches!(&client.take_events()[..], [Event::Challenge(c)] if c.text == "Enter your code"));
        assert!(client.is_ended());
    }

    /// A server pushing a ping (or a profile a reneg-sec) larger than any time can be held is waited for as long as
    /// can be, never a panic adding it to now.
    #[test]
    fn a_ping_or_renewal_too_long_to_wait_for_is_waited_for_as_long_as_can_be() {
        let pki = pki("server");
        let now = Instant::now();
        let mut set = setup(&pki, false);
        set.push = set.push.replace("ping 10,ping-restart 120", &format!("ping {0},ping-restart {0}", u64::MAX));
        let mut server = Server::new(set);
        let mut client = Client::new(settings(&pki, "right", u64::MAX), now).unwrap();
        pump(&mut client, &mut server, now);
        assert!(client.is_connected());
        assert!(client.next_timeout().is_some());
        client.tick(now + Duration::from_secs(1));
        assert!(!client.is_ended());
    }

    /// A server sending text that never ends is ended, not kept in memory for as long as it sends; a long message
    /// that does end is read.
    #[test]
    fn a_message_with_no_end_ends_the_session() {
        let (mut client, mut server, now, _) = connected(false);
        server.say(&format!("INFO,{}", "x".repeat(MOST_MESSAGE / 2)), now);
        pump(&mut client, &mut server, now);
        assert!(client.take_events().is_empty() && client.is_connected(), "a long message that ends is only read");
        server.say(&"x".repeat(MOST_MESSAGE * 64), now);
        pump(&mut client, &mut server, now);
        let events = client.take_events();
        assert!(matches!(&events[..], [Event::Ended(why)] if why.contains("too long")), "{events:?}");
        // (A packet's records may add up to what TLS holds unread, two records' worth, past the limit before it's seen)
        assert!(client.keys.iter().all(|k| k.plain.len() < MOST_MESSAGE * 4), "kept {:?}", client.keys.iter().map(|k| k.plain.len()).collect::<Vec<_>>());
    }

    /// The server's key method 2 answer arriving in two parts is read whole once it's all there: its zero bytes are
    /// never taken for text messages' ends before then.
    #[test]
    fn an_answer_in_two_parts_is_read_whole() {
        let pki = pki("server");
        let now = Instant::now();
        let mut server = Server::new(setup(&pki, false));
        server.split_hello = true;
        let mut client = Client::new(settings(&pki, "right", 0), now).unwrap();
        pump(&mut client, &mut server, now);
        let events = client.take_events();
        assert!(matches!(events.as_slice(), [Event::Connected(_)]), "{events:?}");
        client.send_ip(b"after a split answer", now);
        pump(&mut client, &mut server, now);
        assert_eq!(server.ip.pop_front().as_deref(), Some(&b"after a split answer"[..]));
    }

    #[test]
    fn closing_tells_the_server() {
        let (mut client, mut server, now, _) = connected(false);
        client.close(now);
        pump(&mut client, &mut server, now);
        assert!(server.seen.lock().unwrap().exited);
    }
}
