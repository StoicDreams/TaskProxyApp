//! A small OpenVPN server for the tests, built from the client's own pieces: the reset handshake, tls-crypt, TLS with
//! a test certificate authority, key method 2 with a username and password checked, PUSH_REPLY, the AES-256-GCM data
//! channel, and new keys when either side asks. Behind it, a network stack of its own answers TCP with an echo and
//! DNS with names given. It runs on this computer's loopback, over UDP.

use super::crypto::{DataKeys, EKM_LABEL, KeySource, TlsCrypt, prf_key_block};
use super::messages::{self, ClientHello, ServerHello};
use super::reliable::Reliable;
use super::stack::Stack;
use super::wire::{self, Control, Wrap};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// How the tests' server is set up.
#[derive(Clone)]
pub struct Setup {
    pub tls: Arc<rustls::ServerConfig>,
    pub tls_crypt: Option<Vec<u8>>,
    pub username: String,
    pub password: String,
    /// Keys from TLS's exporter (pushed as `key-derivation tls-ekm`), else OpenVPN's PRF.
    pub ekm: bool,
    pub push: String,
    pub peer_id: u32,
}

struct Key {
    id: u8,
    reliable: Reliable,
    tls: rustls::ServerConnection,
    plain: Vec<u8>,
    client: Option<ClientHello>,
    random: (KeySource, bool),
    data: Option<DataKeys>,
}

/// What the tests can see of the server.
#[derive(Default)]
pub struct Seen {
    pub credentials: Vec<(String, String)>,
    pub peer_info: Vec<String>,
    pub exited: bool,
    pub refused: usize,
    pub keys_made: usize,
}

pub struct Server {
    setup: Setup,
    wrap: Wrap,
    local_sid: [u8; 8],
    remote_sid: Option<[u8; 8]>,
    keys: Vec<Key>,
    primary: Option<u8>,
    pub outgoing: VecDeque<Vec<u8>>,
    pub ip: VecDeque<Vec<u8>>,
    pub seen: Arc<Mutex<Seen>>,
    next_key_id: u8,
    /// Its key method 2 answer is sent in two control packets, its second part after the first is sent.
    pub split_hello: bool,
    /// The second part, waiting for the first to go.
    hello_rest: Option<(usize, Vec<u8>)>,
}

impl Server {
    pub fn new(setup: Setup) -> Server {
        let wrap = match &setup.tls_crypt {
            Some(key) => Wrap::Crypt(Box::new(TlsCrypt::new(key, true).unwrap())),
            None => Wrap::Plain,
        };
        Server { setup, wrap, local_sid: rand::random(), remote_sid: None, keys: Vec::new(), primary: None, outgoing: VecDeque::new(), ip: VecDeque::new(), seen: Arc::default(), next_key_id: 1, split_hello: false, hello_rest: None }
    }

    fn new_key(&self, id: u8, opcode: u8) -> Key {
        let mut reliable = Reliable::default();
        reliable.queue(opcode, Vec::new());
        Key {
            id,
            reliable,
            tls: rustls::ServerConnection::new(self.setup.tls.clone()).unwrap(),
            plain: Vec::new(),
            client: None,
            random: (KeySource { pre_master: [0; 48], random1: rand::random(), random2: rand::random() }, false),
            data: None,
        }
    }

    pub fn receive(&mut self, packet: &[u8], now: Instant) {
        let opcode = packet[0] >> 3;
        let key_id = packet[0] & 7;
        if opcode == super::crypto::P_DATA_V1 || opcode == super::crypto::P_DATA_V2 {
            if let Some(data) = self.keys.iter_mut().find(|k| k.id == key_id).and_then(|k| k.data.as_mut())
                && let Ok(plain) = data.open(packet)
                && plain != super::crypto::PING
            {
                self.ip.push_back(plain);
            }
            return;
        }
        let Ok(control) = Control::decode(packet, &mut self.wrap) else { return };
        match self.remote_sid {
            None if control.opcode == wire::P_CONTROL_HARD_RESET_CLIENT_V2 => {
                self.remote_sid = Some(control.session);
                let key = self.new_key(0, wire::P_CONTROL_HARD_RESET_SERVER_V2);
                self.keys.push(key);
            }
            Some(sid) if sid == control.session => {}
            _ => return,
        }
        if control.opcode == wire::P_CONTROL_SOFT_RESET_V1 && !self.keys.iter().any(|k| k.id == key_id) {
            let key = self.new_key(key_id, wire::P_CONTROL_SOFT_RESET_V1);
            self.keys.push(key);
        }
        let Some(at) = self.keys.iter().position(|k| k.id == key_id) else { return };
        let key = &mut self.keys[at];
        key.reliable.acked(&control.acks);
        if let Some(id) = control.packet_id {
            key.reliable.received(id, control.opcode, control.payload);
        }
        for (opcode, payload) in key.reliable.take_in_order() {
            if opcode == wire::P_CONTROL_V1 {
                let mut rest = payload.as_slice();
                while !rest.is_empty() {
                    if key.tls.read_tls(&mut rest).is_err() {
                        break;
                    }
                    if key.tls.process_new_packets().is_err() {
                        return;
                    }
                }
                let mut buf = [0u8; 4096];
                while let Ok(n) = key.tls.reader().read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    key.plain.extend_from_slice(&buf[..n]);
                }
            }
        }
        self.progress(at);
        self.flush(now);
        if let Some((at, rest)) = self.hello_rest.take() {
            let _ = self.keys[at].tls.writer().write_all(&rest);
            self.flush(now);
        }
    }

    fn progress(&mut self, at: usize) {
        if self.keys[at].client.is_none() && !self.keys[at].plain.is_empty() {
            let Ok(hello) = ClientHello::decode(&self.keys[at].plain) else { return };
            self.keys[at].plain.clear();
            let mut seen = self.seen.lock().unwrap();
            seen.peer_info.push(hello.peer_info.clone());
            let given = hello.credentials.clone().unwrap_or_default();
            seen.credentials.push(given.clone());
            let token_ok = self.setup.push.contains(&format!("auth-token {}", given.1));
            if given.0 != self.setup.username || (given.1 != self.setup.password && !token_ok) {
                seen.refused += 1;
                drop(seen);
                let _ = self.keys[at].tls.writer().write_all(&ServerHello { random1: [0; 32], random2: [0; 32], options: String::from("V4") }.encode());
                let _ = self.keys[at].tls.writer().write_all(b"AUTH_FAILED\0");
                return;
            }
            drop(seen);
            let key = &mut self.keys[at];
            let hello_back = ServerHello { random1: key.random.0.random1, random2: key.random.0.random2, options: String::from("V4,dev-type tun,link-mtu 1549,tun-mtu 1500,proto UDPv4,cipher AES-256-GCM,auth [null-digest],keysize 256,key-method 2,tls-server") };
            let encoded = hello_back.encode();
            if self.split_hello {
                let _ = key.tls.writer().write_all(&encoded[..20]);
                self.hello_rest = Some((at, encoded[20..].to_vec()));
            } else {
                let _ = key.tls.writer().write_all(&encoded);
            }
            let key = &mut self.keys[at];
            key.client = Some(hello);
            if key.id != 0 {
                self.make_keys(at);
            }
        }
        while let Some((message, used)) = messages::take_message(&self.keys[at].plain) {
            self.keys[at].plain.drain(..used);
            if message == "PUSH_REQUEST" && self.keys[at].data.is_none() {
                let push = format!("PUSH_REPLY,{},peer-id {},cipher AES-256-GCM{}\0", self.setup.push, self.setup.peer_id, if self.setup.ekm { ",key-derivation tls-ekm" } else { "" });
                let _ = self.keys[at].tls.writer().write_all(push.as_bytes());
                self.make_keys(at);
            } else if message == "EXIT" {
                self.seen.lock().unwrap().exited = true;
            }
        }
    }

    fn make_keys(&mut self, at: usize) {
        let client_sid = self.remote_sid.unwrap_or_default();
        let key = &mut self.keys[at];
        let Some(client) = key.client.as_ref() else { return };
        let block = if self.setup.ekm {
            key.tls.export_keying_material(vec![0u8; 256], EKM_LABEL, None).unwrap()
        } else {
            prf_key_block(&client.source, &key.random.0, &client_sid, &self.local_sid)
        };
        key.data = Some(DataKeys::new(&block, true).unwrap());
        self.primary = Some(key.id);
        self.seen.lock().unwrap().keys_made += 1;
    }

    /// Asks the client for new keys.
    pub fn renew(&mut self, now: Instant) {
        let id = self.next_key_id;
        self.next_key_id += 1;
        let key = self.new_key(id, wire::P_CONTROL_SOFT_RESET_V1);
        self.keys.push(key);
        self.flush(now);
    }

    /// Sends a text message on the control channel (RESTART, HALT, ...).
    pub fn say(&mut self, message: &str, now: Instant) {
        if let Some(key) = self.keys.iter_mut().find(|k| Some(k.id) == self.primary) {
            let _ = key.tls.writer().write_all(format!("{message}\0").as_bytes());
        }
        self.flush(now);
    }

    pub fn send_ip(&mut self, packet: &[u8]) {
        let peer = self.setup.peer_id;
        if let Some(key) = self.keys.iter_mut().find(|k| Some(k.id) == self.primary)
            && let Some(data) = key.data.as_mut()
        {
            self.outgoing.push_back(data.seal(key.id, Some(peer), packet).unwrap());
        }
    }

    pub fn flush(&mut self, now: Instant) {
        for key in self.keys.iter_mut() {
            let mut out = Vec::new();
            while key.tls.wants_write() {
                if key.tls.write_tls(&mut out).is_err() {
                    break;
                }
            }
            for chunk in out.chunks(1100) {
                key.reliable.queue(wire::P_CONTROL_V1, chunk.to_vec());
            }
        }
        let Server { keys, wrap, outgoing, local_sid, remote_sid, .. } = self;
        for key in keys.iter_mut() {
            for (id, opcode, payload) in key.reliable.due(now) {
                let acks = key.reliable.take_acks(4);
                let control = Control { opcode, key_id: key.id, session: *local_sid, remote_session: (!acks.is_empty()).then(|| remote_sid.unwrap_or_default()), acks, packet_id: Some(id), payload };
                outgoing.push_back(control.encode(wrap, 1));
            }
            while key.reliable.owes_acks() {
                let acks = key.reliable.take_acks(wire::MOST_ACKS);
                let control = Control { opcode: wire::P_ACK_V1, key_id: key.id, session: *local_sid, acks, remote_session: *remote_sid, packet_id: None, payload: Vec::new() };
                outgoing.push_back(control.encode(wrap, 1));
            }
        }
    }
}

/// The server's TLS settings for a certificate and key.
pub fn server_tls(pki: &super::certs::tests::TestPki, client_ca: bool) -> Arc<rustls::ServerConfig> {
    crate::common::use_tls();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let builder = rustls::ServerConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions().unwrap();
    let builder = if client_ca {
        let mut roots = rustls::RootCertStore::empty();
        for c in super::certs::certificates(&pki.ca_pem).unwrap() {
            roots.add(c).unwrap();
        }
        builder.with_client_cert_verifier(rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider).build().unwrap())
    } else {
        builder.with_no_client_auth()
    };
    Arc::new(builder.with_single_cert(vec![pki.server_cert.clone()], pki.server_key.clone_key()).unwrap())
}

/// Messages the test asks the running server to act on.
pub enum Ask {
    Renew,
    Say(String),
}

/// The server running on loopback UDP, with its echo (TCP port `ECHO_PORT` at `ECHO`) and DNS (`names`).
pub struct Running {
    pub port: u16,
    pub seen: Arc<Mutex<Seen>>,
    pub ask: tokio::sync::mpsc::UnboundedSender<Ask>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The echo's address and port, inside the tunnel.
pub const ECHO: Ipv4Addr = Ipv4Addr::new(10, 20, 0, 5);
pub const ECHO_PORT: u16 = 5432;

/// How the tests' server is reached: UDP, or one TCP connection with each packet after its length.
enum Link {
    Udp(tokio::net::UdpSocket, Option<std::net::SocketAddr>),
    Tcp(tokio::net::TcpListener, Option<tokio::net::TcpStream>, super::wire::Unframe),
}

impl Link {
    async fn send(&mut self, packet: &[u8]) {
        use tokio::io::AsyncWriteExt;
        match self {
            Link::Udp(socket, Some(peer)) => {
                let _ = socket.send_to(packet, *peer).await;
            }
            Link::Tcp(_, Some(stream), _) => {
                let _ = stream.write_all(&super::wire::frame(packet)).await;
            }
            _ => {}
        }
    }

    async fn receive(&mut self, buf: &mut [u8]) -> Vec<Vec<u8>> {
        use tokio::io::AsyncReadExt;
        match self {
            Link::Udp(socket, peer) => match socket.recv_from(buf).await {
                Ok((n, from)) => {
                    *peer = Some(from);
                    vec![buf[..n].to_vec()]
                }
                Err(_) => Vec::new(),
            },
            Link::Tcp(listener, stream @ None, _) => {
                if let Ok((accepted, _)) = listener.accept().await {
                    *stream = Some(accepted);
                }
                Vec::new()
            }
            Link::Tcp(_, Some(stream), unframe) => match stream.read(buf).await {
                Ok(n) if n > 0 => unframe.push(&buf[..n]),
                _ => std::future::pending().await,
            },
        }
    }
}

/// The server on loopback UDP.
pub async fn run(setup: Setup, names: Vec<(String, Ipv4Addr)>) -> Running {
    let socket = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = socket.local_addr().unwrap().port();
    serve(Link::Udp(socket, None), port, setup, names)
}

/// The server on loopback TCP.
pub async fn run_tcp(setup: Setup, names: Vec<(String, Ipv4Addr)>) -> Running {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    serve(Link::Tcp(listener, None, super::wire::Unframe::default()), port, setup, names)
}

fn serve(mut link: Link, port: u16, setup: Setup, names: Vec<(String, Ipv4Addr)>) -> Running {
    let mut server = Server::new(setup);
    let seen = server.seen.clone();
    let (ask, mut asked) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        let started = Instant::now();
        let ms = |now: Instant| now.duration_since(started).as_millis() as u64;
        let mut stack = Stack::new(Ipv4Addr::new(10, 8, 0, 1), 24, None, 1400, 0).expect("a host's address");
        // (The echo's own address too, behind the server)
        stack.add_address(ECHO, 16);
        let mut buf = vec![0u8; 65536];
        loop {
            let now = Instant::now();
            for packet in server.ip.drain(..) {
                stack.receive(packet);
            }
            if !stack.listening(ECHO_PORT) {
                stack.listen(ECHO_PORT);
            }
            stack.poll(ms(now));
            stack.serve_dns(&names);
            for id in stack.streams() {
                match stack.read(id, 65536) {
                    Some(data) if !data.is_empty() => {
                        stack.write(id, &data);
                    }
                    Some(_) => {}
                    None => {
                        stack.close(id);
                        if stack.gone(id) {
                            stack.remove(id);
                        }
                    }
                }
            }
            stack.poll(ms(now));
            for packet in stack.take_outgoing() {
                server.send_ip(&packet);
            }
            server.flush(now);
            let outgoing: Vec<Vec<u8>> = server.outgoing.drain(..).collect();
            for packet in outgoing {
                link.send(&packet).await;
            }
            let delay = stack.poll_delay(ms(now)).unwrap_or(1000).min(1000);
            tokio::select! {
                got = link.receive(&mut buf) => {
                    for packet in got {
                        server.receive(&packet, Instant::now());
                    }
                }
                a = asked.recv() => match a {
                    Some(Ask::Renew) => server.renew(Instant::now()),
                    Some(Ask::Say(text)) => server.say(&text, Instant::now()),
                    None => {}
                },
                _ = tokio::time::sleep(std::time::Duration::from_millis(delay)) => {}
            }
        }
    });
    Running { port, seen, ask, task }
}
