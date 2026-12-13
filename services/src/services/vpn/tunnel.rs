//! The tunnel running: the client's packets over UDP or TCP to the server, the network stack inside it, and the
//! connections and lookups asked of it, on a task of its own. Port forwards (`forward`) listen on this computer's
//! loopback and carry each connection through it. Nothing on the computer is changed: no adapter, route or DNS.

use super::messages::Pushed;
use super::profile::{Profile, Proto};
use super::session::{Client, Event, Settings};
use super::stack::{LookupId, Stack, StreamId};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot, watch};

/// How long a connection through the tunnel may take to open, and a lookup to be answered.
const OPEN_WAIT: Duration = Duration::from_secs(15);
const LOOKUP_AGAIN: Duration = Duration::from_secs(2);
const LOOKUP_WAIT: Duration = Duration::from_secs(8);
/// Bytes waiting to go into the stack before the tunnel stops taking more from connections.
const MOST_PENDING: usize = 4 * 1024 * 1024;

/// Where the tunnel is.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Connecting,
    Connected(Pushed),
    /// The server asks for a one-time code.
    Challenge(super::messages::Challenge),
    /// It ended, or never connected: why.
    Ended(String),
}

/// The tunnel's state, watched by whoever needs it.
#[derive(Clone, Debug)]
pub struct Status {
    pub phase: Phase,
    /// When it connected.
    pub since: Option<std::time::SystemTime>,
}

enum Command {
    Open(SocketAddrV4, oneshot::Sender<Result<Stream, String>>),
    Lookup(String, oneshot::Sender<Result<Vec<Ipv4Addr>, String>>),
    Close,
}

enum Piece {
    Data(StreamId, Vec<u8>),
    Close(StreamId),
}

/// A connection through the tunnel: bytes to send, and bytes received (None at its end).
pub struct Stream {
    id: StreamId,
    send: mpsc::Sender<Piece>,
    receive: mpsc::Receiver<Vec<u8>>,
    wake: Arc<tokio::sync::Notify>,
}

impl Stream {
    /// Splits it into its two halves for pumping each way.
    pub fn split(self) -> (StreamWriter, StreamReader) {
        (StreamWriter { id: self.id, send: self.send, wake: self.wake.clone() }, StreamReader { receive: self.receive, wake: self.wake })
    }
}

pub struct StreamWriter {
    id: StreamId,
    send: mpsc::Sender<Piece>,
    wake: Arc<tokio::sync::Notify>,
}

impl StreamWriter {
    pub async fn write(&self, data: Vec<u8>) -> Result<(), String> {
        self.send.send(Piece::Data(self.id, data)).await.map_err(|_| String::from("The VPN ended."))?;
        self.wake.notify_one();
        Ok(())
    }

    pub async fn shutdown(&self) {
        let _ = self.send.send(Piece::Close(self.id)).await;
        self.wake.notify_one();
    }
}

impl Drop for StreamWriter {
    fn drop(&mut self) {
        let _ = self.send.try_send(Piece::Close(self.id));
        self.wake.notify_one();
    }
}

pub struct StreamReader {
    receive: mpsc::Receiver<Vec<u8>>,
    wake: Arc<tokio::sync::Notify>,
}

impl StreamReader {
    pub async fn read(&mut self) -> Option<Vec<u8>> {
        let got = self.receive.recv().await;
        self.wake.notify_one();
        got
    }
}

/// A running tunnel's handle.
#[derive(Clone)]
pub struct Tunnel {
    commands: mpsc::UnboundedSender<Command>,
    status: watch::Receiver<Status>,
    wake: Arc<tokio::sync::Notify>,
    /// When something last went through it.
    used: Arc<Mutex<Instant>>,
}

/// How the client reaches the server.
enum Transport {
    Udp(tokio::net::UdpSocket),
    Tcp(tokio::net::TcpStream, super::wire::Unframe, Vec<Vec<u8>>),
}

impl Transport {
    async fn recv(&mut self) -> Result<Vec<Vec<u8>>, String> {
        match self {
            Transport::Udp(socket) => {
                let mut buf = vec![0u8; 65536];
                let n = socket.recv(&mut buf).await.map_err(|e| format!("The VPN server can't be reached: {e}"))?;
                buf.truncate(n);
                Ok(vec![buf])
            }
            Transport::Tcp(stream, unframe, ready) => {
                if !ready.is_empty() {
                    return Ok(std::mem::take(ready));
                }
                let mut buf = vec![0u8; 65536];
                let n = stream.read(&mut buf).await.map_err(|e| format!("The VPN server's connection broke: {e}"))?;
                if n == 0 {
                    return Err(String::from("The VPN server closed the connection."));
                }
                Ok(unframe.push(&buf[..n]))
            }
        }
    }

    async fn send(&mut self, packet: &[u8]) -> Result<(), String> {
        match self {
            Transport::Udp(socket) => socket.send(packet).await.map(|_| ()).map_err(|e| format!("The VPN server can't be reached: {e}")),
            Transport::Tcp(stream, ..) => stream.write_all(&super::wire::frame(packet)).await.map_err(|e| format!("The VPN server's connection broke: {e}")),
        }
    }
}

/// A name for each lookup under a server that asks for random ones (`remote-random-hostname`).
pub fn random_name(host: &str) -> String {
    if host.parse::<std::net::IpAddr>().is_ok() {
        return host.to_string();
    }
    let bytes: [u8; 6] = rand::random();
    format!("{}.{host}", hex::encode(bytes))
}

/// A connection being opened: who's told, what they get, and when it was asked.
type Opening = (oneshot::Sender<Result<Stream, String>>, Stream, Instant);

/// What the tunnel's task keeps for one connection.
struct Side {
    /// Bytes for the app; None once the other end finished sending (the app reads its end).
    to_app: Option<mpsc::Sender<Vec<u8>>>,
    /// Bytes waiting for room in the stack.
    pending: Vec<u8>,
    /// The app finished writing: close once pending is sent.
    closing: bool,
    /// The app is told once it's connected.
    opened: Option<Opening>,
    /// The app dropped its reading end.
    app_gone: bool,
}

struct Lookup {
    name: String,
    reply: oneshot::Sender<Result<Vec<Ipv4Addr>, String>>,
    id: Option<LookupId>,
    asked: Instant,
    started: Instant,
    servers: Vec<Ipv4Addr>,
}

impl Tunnel {
    /// Connects to the profile's server with `settings`, on a task of its own.
    pub fn start(os: Arc<dyn crate::os::Os>, profile: Profile, settings: Settings) -> Tunnel {
        let (commands, commands_in) = mpsc::unbounded_channel();
        let (status_out, status) = watch::channel(Status { phase: Phase::Connecting, since: None });
        let wake = Arc::new(tokio::sync::Notify::new());
        let used = Arc::new(Mutex::new(Instant::now()));
        let tunnel = Tunnel { commands, status, wake: wake.clone(), used: used.clone() };
        tokio::spawn(async move {
            let ended = match connect(&*os, &profile).await {
                Ok(transport) => run(transport, settings, commands_in, &status_out, wake, used).await,
                Err(err) => err,
            };
            status_out.send_modify(|s| {
                if !matches!(s.phase, Phase::Challenge(_)) {
                    s.phase = Phase::Ended(ended);
                }
            });
        });
        tunnel
    }

    pub fn status(&self) -> Status {
        self.status.borrow().clone()
    }

    /// A receiver that's told of each change.
    pub fn watch(&self) -> watch::Receiver<Status> {
        self.status.clone()
    }

    pub fn is_over(&self) -> bool {
        matches!(self.status.borrow().phase, Phase::Ended(_) | Phase::Challenge(_))
    }

    /// Waits until it connects, or doesn't (why not).
    pub async fn connected(&self) -> Result<Pushed, String> {
        let mut watch = self.status.clone();
        loop {
            let phase = watch.borrow_and_update().phase.clone();
            match phase {
                Phase::Connected(pushed) => return Ok(pushed),
                Phase::Connecting => {}
                Phase::Challenge(challenge) => return Err(format!("The VPN asks for a code: {}", challenge.text)),
                Phase::Ended(why) => return Err(why),
            }
            if watch.changed().await.is_err() {
                return Err(String::from("The VPN ended."));
            }
        }
    }

    /// When something last went through.
    pub fn last_used(&self) -> Instant {
        self.used.lock().map(|u| *u).unwrap_or_else(|_| Instant::now())
    }

    pub fn mark_used(&self) {
        if let Ok(mut used) = self.used.lock() {
            *used = Instant::now();
        }
    }

    /// Opens a TCP connection to `to` through the tunnel.
    pub async fn open(&self, to: SocketAddrV4) -> Result<Stream, String> {
        let (reply, answer) = oneshot::channel();
        self.commands.send(Command::Open(to, reply)).map_err(|_| String::from("The VPN isn't connected."))?;
        self.wake.notify_one();
        self.mark_used();
        answer.await.map_err(|_| String::from("The VPN ended."))?
    }

    /// Looks `name` up with the VPN's DNS servers, inside the tunnel.
    pub async fn lookup(&self, name: &str) -> Result<Vec<Ipv4Addr>, String> {
        let (reply, answer) = oneshot::channel();
        self.commands.send(Command::Lookup(name.to_string(), reply)).map_err(|_| String::from("The VPN isn't connected."))?;
        self.wake.notify_one();
        answer.await.map_err(|_| String::from("The VPN ended."))?
    }

    /// `host` as an address: itself when it's one, else looked up through the tunnel.
    pub async fn address_of(&self, host: &str) -> Result<Ipv4Addr, String> {
        if let Ok(address) = host.parse::<Ipv4Addr>() {
            return Ok(address);
        }
        self.lookup(host).await?.first().copied().ok_or_else(|| format!("{host} has no address."))
    }

    /// Ends it, telling the server.
    pub fn close(&self) {
        let _ = self.commands.send(Command::Close);
        self.wake.notify_one();
    }
}

/// Reaches the first of the profile's servers that answers.
async fn connect(os: &dyn crate::os::Os, profile: &Profile) -> Result<Transport, String> {
    let mut last = String::from("The profile names no server.");
    for remote in &profile.remotes {
        let host = if profile.random_hostname { random_name(&remote.host) } else { remote.host.clone() };
        match remote.proto {
            Proto::Udp => match os.udp_connect(&host, remote.port).await {
                Ok(socket) => return Ok(Transport::Udp(socket)),
                Err(err) => last = err,
            },
            Proto::Tcp => match os.tcp_connect(&host, remote.port, OPEN_WAIT).await {
                Ok(stream) => {
                    let _ = stream.set_nodelay(true);
                    return Ok(Transport::Tcp(stream, super::wire::Unframe::default(), Vec::new()));
                }
                Err(err) => last = err,
            },
        }
    }
    Err(last)
}

/// The tunnel's work, until it ends: why it ended.
async fn run(mut transport: Transport, settings: Settings, mut commands: mpsc::UnboundedReceiver<Command>, status: &watch::Sender<Status>, wake: Arc<tokio::sync::Notify>, used: Arc<Mutex<Instant>>) -> String {
    let started = Instant::now();
    let ms = |now: Instant| now.saturating_duration_since(started).as_millis() as u64;
    let mut client = match Client::new(settings, started) {
        Ok(client) => client,
        Err(err) => return err,
    };
    let (piece_out, mut pieces) = mpsc::channel::<Piece>(256);
    let mut stack: Option<Stack> = None;
    let mut sides: HashMap<StreamId, Side> = HashMap::new();
    let mut lookups: Vec<Lookup> = Vec::new();
    let mut waiting_opens: Vec<(SocketAddrV4, oneshot::Sender<Result<Stream, String>>)> = Vec::new();
    let mut closing = false;
    loop {
        let now = Instant::now();
        // Between the client, the stack and the connections
        for event in client.take_events() {
            match event {
                Event::Connected(pushed) => {
                    let Some(address) = pushed.address else { return String::from("The server gave this client no address (ifconfig).") };
                    match Stack::new(address, pushed.prefix, pushed.gateway, pushed.mtu.unwrap_or(1500).min(1400), ms(now)) {
                        Ok(made) => stack = Some(made),
                        Err(why) => return why,
                    }
                    status.send_modify(|s| {
                        s.phase = Phase::Connected(pushed.clone());
                        s.since = Some(std::time::SystemTime::now());
                    });
                }
                Event::Rekeyed => {}
                Event::Challenge(challenge) => {
                    status.send_modify(|s| s.phase = Phase::Challenge(challenge.clone()));
                    return String::from("The server asks for a one-time code.");
                }
                Event::Ended(why) => return why,
            }
        }
        let mut moved = false;
        if let Some(stack) = stack.as_mut() {
            for packet in client.take_ip() {
                moved = true;
                stack.receive(packet);
            }
            for (to, reply) in waiting_opens.drain(..) {
                open_stream(stack, &mut sides, to, reply, &piece_out, &wake, now);
            }
            // Bytes from the app into the stack
            for (id, side) in sides.iter_mut() {
                if !side.pending.is_empty() {
                    let n = stack.write(*id, &side.pending);
                    side.pending.drain(..n);
                }
                if side.closing && side.pending.is_empty() {
                    stack.close(*id);
                    side.closing = false;
                }
            }
            stack.poll(ms(now));
            // Bytes from the stack to the app, connections opened or refused
            let mut done = Vec::new();
            for (id, side) in sides.iter_mut() {
                if let Some((_, _, asked)) = &side.opened {
                    if stack.connected(*id) {
                        if let Some((reply, stream, _)) = side.opened.take() {
                            let _ = reply.send(Ok(stream));
                        }
                    } else if stack.gone(*id) || now >= *asked + OPEN_WAIT {
                        if let Some((reply, _, _)) = side.opened.take() {
                            let _ = reply.send(Err(String::from("The connection through the VPN was refused or didn't answer.")));
                        }
                        done.push(*id);
                        continue;
                    }
                    continue;
                }
                while let Some(to_app) = side.to_app.as_ref() {
                    if to_app.is_closed() {
                        side.app_gone = true;
                        break;
                    }
                    if to_app.capacity() == 0 {
                        break;
                    }
                    match stack.read(*id, 32 * 1024) {
                        Some(data) if data.is_empty() => break,
                        Some(data) => {
                            let _ = to_app.try_send(data);
                        }
                        None => side.to_app = None,
                    }
                }
                if side.app_gone || (side.to_app.is_none() && stack.gone(*id)) {
                    done.push(*id);
                }
            }
            for id in done {
                sides.remove(&id);
                stack.remove(id);
            }
            // Lookups
            lookups.retain_mut(|lookup| {
                let Some(id) = lookup.id else { return true };
                if let Some(answer) = stack.take_answer(id) {
                    let reply = std::mem::replace(&mut lookup.reply, oneshot::channel().0);
                    let _ = reply.send(answer);
                    return false;
                }
                if now >= lookup.started + LOOKUP_WAIT {
                    stack.forget_lookup(id);
                    let reply = std::mem::replace(&mut lookup.reply, oneshot::channel().0);
                    let _ = reply.send(Err(String::from("The VPN's DNS server didn't answer.")));
                    return false;
                }
                if now >= lookup.asked + LOOKUP_AGAIN {
                    // (Asked again, of the next DNS server when there's one)
                    stack.forget_lookup(id);
                    lookup.servers.rotate_left(1);
                    lookup.id = None;
                    lookup.asked = now;
                }
                true
            });
            // (A name that can't be asked for, such as `db..corp`, is answered at once: left unasked, it waited for
            // good, as did whatever was connecting to it)
            lookups.retain_mut(|lookup| {
                if lookup.id.is_some() {
                    return true;
                }
                let why = match lookup.servers.first().map(|server| stack.lookup(*server, &lookup.name)) {
                    Some(Ok(id)) => {
                        lookup.id = Some(id);
                        return true;
                    }
                    Some(Err(why)) => why,
                    None => String::from("The VPN gave no DNS server to look names up with."),
                };
                let reply = std::mem::replace(&mut lookup.reply, oneshot::channel().0);
                let _ = reply.send(Err(why));
                false
            });
            if lookups.iter().any(|l| l.id.is_some()) {
                stack.poll(ms(now));
            }
            for packet in stack.take_outgoing() {
                moved = true;
                client.send_ip(&packet, now);
            }
        }
        if moved && let Ok(mut used) = used.lock() {
            *used = now;
        }
        for packet in client.take_outgoing() {
            if let Err(err) = transport.send(&packet).await {
                return err;
            }
        }
        if closing {
            return String::from("Disconnected.");
        }
        if client.is_ended() {
            return String::from("The VPN was disconnected.");
        }
        // Wait for what comes next
        let mut deadline = client.next_timeout().unwrap_or(now + Duration::from_secs(1)).min(now + Duration::from_secs(1));
        if let Some(stack) = stack.as_mut()
            && let Some(delay) = stack.poll_delay(ms(now))
        {
            deadline = deadline.min(now + Duration::from_millis(delay));
        }
        let pending: usize = sides.values().map(|s| s.pending.len()).sum();
        tokio::select! {
            received = transport.recv() => match received {
                Ok(packets) => {
                    let now = Instant::now();
                    for packet in packets {
                        client.receive(&packet, now);
                    }
                }
                Err(err) => return err,
            },
            command = commands.recv() => match command {
                Some(Command::Open(to, reply)) => match stack.as_mut() {
                    Some(stack) => open_stream(stack, &mut sides, to, reply, &piece_out, &wake, Instant::now()),
                    None => waiting_opens.push((to, reply)),
                },
                Some(Command::Lookup(name, reply)) => {
                    let servers = client.pushed().map(|p| p.dns.clone()).unwrap_or_default();
                    if servers.is_empty() {
                        let _ = reply.send(Err(String::from("The VPN gave no DNS server to look names up with.")));
                    } else {
                        let now = Instant::now();
                        lookups.push(Lookup { name, reply, id: None, asked: now, started: now, servers });
                    }
                }
                Some(Command::Close) | None => {
                    client.close(Instant::now());
                    closing = true;
                }
            },
            piece = pieces.recv(), if pending < MOST_PENDING => match piece {
                Some(Piece::Data(id, data)) => {
                    if let Some(side) = sides.get_mut(&id) {
                        side.pending.extend_from_slice(&data);
                    }
                }
                Some(Piece::Close(id)) => {
                    if let Some(side) = sides.get_mut(&id) {
                        side.closing = true;
                    }
                }
                None => {}
            },
            _ = wake.notified() => {}
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {}
        }
        client.tick(Instant::now());
    }
}

fn open_stream(stack: &mut Stack, sides: &mut HashMap<StreamId, Side>, to: SocketAddrV4, reply: oneshot::Sender<Result<Stream, String>>, pieces: &mpsc::Sender<Piece>, wake: &Arc<tokio::sync::Notify>, now: Instant) {
    match stack.connect(to) {
        Ok(id) => {
            let (to_app, receive) = mpsc::channel(64);
            let stream = Stream { id, send: pieces.clone(), receive, wake: wake.clone() };
            sides.insert(id, Side { to_app: Some(to_app), pending: Vec::new(), closing: false, opened: Some((reply, stream, now)), app_gone: false });
        }
        Err(err) => {
            let _ = reply.send(Err(err));
        }
    }
}

/// A port forward: a listener on this computer's loopback whose connections go to `host:port` through the tunnel.
pub struct Forward {
    pub port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Forward {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Listens on `127.0.0.1:local` (0: any free port) and carries each connection to `host:port` through `tunnel`.
pub async fn forward(tunnel: Tunnel, local: u16, host: String, port: u16) -> Result<Forward, String> {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, local)).await.map_err(|e| format!("Port {local} on this computer can't be used: {e}"))?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?.port();
    let task = tokio::spawn(async move {
        let mut over = tunnel.watch();
        loop {
            let accepted = tokio::select! {
                accepted = listener.accept() => accepted,
                changed = over.changed() => {
                    if changed.is_err() || tunnel.is_over() {
                        return;
                    }
                    continue;
                }
            };
            let Ok((socket, _)) = accepted else {
                // (No more connections can be taken for now, such as with no file left to open: asked again after
                // a pause, not at once for as long as it lasts)
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            };
            let (tunnel, host) = (tunnel.clone(), host.clone());
            tokio::spawn(async move {
                let _ = socket.set_nodelay(true);
                let target = match tunnel.address_of(&host).await {
                    Ok(address) => SocketAddrV4::new(address, port),
                    Err(_) => return,
                };
                let Ok(stream) = tunnel.open(target).await else { return };
                pipe(socket, stream, tunnel).await;
            });
        }
    });
    Ok(Forward { port: bound, task })
}

/// Carries bytes between a local connection and one through the tunnel until both ends finish.
async fn pipe(socket: tokio::net::TcpStream, stream: Stream, tunnel: Tunnel) {
    let (mut local_read, mut local_write) = socket.into_split();
    let (writer, mut reader) = stream.split();
    let up_tunnel = tunnel.clone();
    let up = async move {
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match local_read.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    up_tunnel.mark_used();
                    if writer.write(buf[..n].to_vec()).await.is_err() {
                        break;
                    }
                }
            }
        }
        writer.shutdown().await;
    };
    let down = async move {
        while let Some(data) = reader.read().await {
            tunnel.mark_used();
            if local_write.write_all(&data).await.is_err() {
                break;
            }
        }
        let _ = local_write.shutdown().await;
    };
    tokio::join!(up, down);
}

/// Whether a tunnel unused since `last_used` should close at `now`, after `idle` (zero: never).
pub fn idle_over(last_used: Instant, now: Instant, idle: Duration) -> bool {
    !idle.is_zero() && now.saturating_duration_since(last_used) >= idle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_random_name_goes_under_the_servers_and_an_address_stays_itself() {
        let name = random_name("cvpn-endpoint-1.prod.clientvpn.us-east-1.amazonaws.com");
        let (label, rest) = name.split_once('.').unwrap();
        assert_eq!(label.len(), 12);
        assert!(label.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(rest, "cvpn-endpoint-1.prod.clientvpn.us-east-1.amazonaws.com");
        assert_ne!(random_name("a.example"), random_name("a.example"));
        assert_eq!(random_name("127.0.0.1"), "127.0.0.1");
    }

    #[test]
    fn a_tunnel_closes_once_idle_for_its_time_and_never_with_none() {
        let start = Instant::now();
        let idle = Duration::from_secs(15 * 60);
        assert!(!idle_over(start, start + Duration::from_secs(14 * 60), idle));
        assert!(idle_over(start, start + idle, idle));
        assert!(!idle_over(start, start + Duration::from_secs(1_000_000), Duration::ZERO));
    }
}
