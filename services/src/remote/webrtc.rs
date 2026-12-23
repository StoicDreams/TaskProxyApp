//! This computer's side of a WebRTC connection to a browser, with `str0m`.
//!
//! `str0m` does no I/O itself. This binds one UDP socket for each of the computer's local addresses, so it knows
//! which address each packet arrived on, asks the STUN server what public address each socket has, gets a relayed
//! address from the TURN server (`turn.rs`) for when the two sides can't reach each other directly, offers all of
//! those addresses in its answer, and runs the connection: packets in and out, timers, and the data channel.
//!
//! There is one offer and one answer, with no later exchange of addresses, so every address goes into the answer's
//! SDP. Each message on the data channel is a frame of the protocol in `protocol.rs`. WebRTC encrypts the
//! connection, and the signed offer and answer (`signal.rs`) tie its certificates to the two keys.

use super::Outgoing;
use super::protocol::{Assembler, BrowserMessage, MAX_BROWSER_MESSAGE, split};
use super::{stun, turn};
use crate::prelude::*;
use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::time::Instant;
use str0m::change::SdpOffer;
use str0m::channel::ChannelId;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

/// The data channel a browser opens.
pub(crate) const CHANNEL: &str = "taskproxy";
/// How long a browser has, from its offer, for the data channel to open. The browser gives up after the same time.
const OPEN_WITHIN: Duration = Duration::from_secs(30);
/// A browser pings every 15 seconds, so one not heard from for this long is gone.
const SILENT_FOR: Duration = Duration::from_secs(45);
pub(crate) const MAX_DATAGRAM: usize = 2000;
/// Frames waiting for room in the data channel. While this many wait, no more messages are taken to send.
const MAX_WAITING_FRAMES: usize = 256;
/// How soon to try again when the data channel had no room for a frame.
const RETRY_WRITE: Duration = Duration::from_millis(5);

/// What a connection does in the app, so the loop can run without a window in tests.
pub(crate) trait Hooks: Send + 'static {
    /// The data channel opened. Returns the connection's id, and what to send the browser.
    fn open(&mut self, route: &str) -> (u64, Outgoing);
    /// A message from the browser.
    fn message(&mut self, id: u64, message: BrowserMessage);
    /// The connection ended. `id` is None when the channel never opened.
    fn closed(&mut self, id: Option<u64>, reason: &str);
    /// What is connecting, as said in why it didn't: "the browser", or "the other computer".
    fn other(&self) -> &'static str {
        "the browser"
    }
}

/// The computer's own addresses: every interface's IPv4 address except loopback. A browser on the same network or
/// VPN reaches these directly, and each one's public address comes from the STUN server.
pub(crate) fn local_addresses() -> Vec<IpAddr> {
    let Ok(networks) = sysinfo::Networks::new_with_refreshed_list() else {
        return Vec::new();
    };
    let mut addresses: Vec<IpAddr> = networks
        .values()
        .flat_map(|data| data.ip_networks().iter().map(|network| network.addr))
        .filter(|addr| matches!(addr, IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_unspecified() && !v4.is_link_local()))
        .collect();
    addresses.sort();
    addresses.dedup();
    addresses
}

/// How far a connection got before it opened, or didn't: packets from the other side, whether the two agreed on a
/// route, and whether the data channel opened.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Reached {
    pub packets: usize,
    pub route: bool,
    pub channel: bool,
}

/// Why a connection with `other` ("the other computer", "the browser") didn't open, from how far it got (2026-12-18:
/// two computers on one network failed with only "the two networks may not allow a direct connection", whatever
/// stopped them).
pub(crate) fn not_opened(reached: Reached, other: &str) -> String {
    let mut chars = other.chars();
    let other_cap = chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default();
    if reached.packets == 0 {
        format!("Nothing from {other} reached this computer. A firewall on one side is most likely blocking it: on a Mac, allow Task Proxy in System Settings, Network, Firewall; on Windows, in Windows Defender Firewall; on Linux, let firewalld or ufw accept UDP for it. Between different networks, one of them may not allow a direct connection, and the relay through api.myfi.ws couldn't be reached either.")
    } else if !reached.route {
        format!("This computer and {other} heard each other but found no way through in both directions. A firewall on one side may let only its own traffic out: allow Task Proxy in it.")
    } else if !reached.channel {
        format!("This computer and {other} reached each other, but the connection couldn't be secured. Update Task Proxy, and try again.")
    } else {
        format!("{other_cap} connected but didn't answer. Update Task Proxy on both sides, and try again.")
    }
}

/// The servers `GET remote/servers` lists, as read: STUN servers as `host:port`, and TURN servers with their
/// credentials.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct IceServers {
    pub stun: Vec<String>,
    pub turn: Vec<turn::Url>,
}

impl IceServers {
    pub(crate) fn read(ice_servers: &Value) -> Self {
        IceServers { stun: stun::servers(ice_servers), turn: turn::servers(ice_servers) }
    }

    /// The first STUN and TURN server each that has an IPv4 address.
    pub(crate) async fn resolve(&self) -> Servers {
        let (stun, turn) = join!(stun::resolve(&self.stun), turn::resolve(&self.turn));
        Servers { stun, turn }
    }
}

/// The servers a connection uses, found by address: the STUN server that tells each socket its public address, and
/// the TURN server that relays. Without either, a connection still works on the same network.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Servers {
    pub stun: Option<SocketAddr>,
    pub turn: Option<turn::Server>,
}

/// A connection's sockets: one on each local address, and the relay's when the TURN server gave one.
pub(crate) struct Net {
    /// Each with its own address, which every packet sent is matched with.
    pub sockets: Vec<(SocketAddr, Arc<UdpSocket>)>,
    pub relay: Option<Arc<turn::Relay>>,
}

/// A connection this computer answered, waiting for the browser to reach it.
pub(crate) struct Answered {
    rtc: Rtc,
    net: Net,
    /// The other side's relayed addresses, from its offer, to say when the connection goes through its relay.
    their_relays: Vec<SocketAddr>,
    /// The answer's SDP to send the browser.
    pub answer: String,
}

/// Binds a socket on each of `addresses` and offers it on `rtc`, beside each the public address the STUN server
/// sees it at, and the TURN server's relayed address. Each socket asks the STUN server once, all at the same time
/// and while the relay is asked for, so the answer waits for the slowest one only. The side offering (`client.rs`)
/// and the side answering use it alike.
pub(crate) async fn bind(
    rtc: &mut Rtc,
    addresses: &[IpAddr],
    servers: &Servers,
) -> Result<Net, String> {
    if addresses.is_empty() {
        return Err(String::from(
            "This computer has no network address another can reach.",
        ));
    }
    let mut sockets = Vec::new();
    for address in addresses {
        let Ok(socket) = UdpSocket::bind(SocketAddr::new(*address, 0)).await else {
            continue;
        };
        let Ok(local) = socket.local_addr() else {
            continue;
        };
        if let Ok(candidate) = Candidate::host(local, "udp") {
            rtc.add_local_candidate(candidate);
            sockets.push((local, Arc::new(socket)));
        }
    }
    if sockets.is_empty() {
        return Err(String::from(
            "No network address on this computer could take a connection.",
        ));
    }
    // A relay that can't be had within the same wait is left out: the connection may still go directly.
    let allocating = servers
        .turn
        .clone()
        .map(|server| tokio::spawn(async move { turn::allocate(&server, stun::WAIT).await }));
    if let Some(server) = servers.stun {
        // Every socket asks at the same time, so the answer waits for the slowest one, not for each in turn.
        let asking: Vec<_> = sockets
            .iter()
            .map(|(local, socket)| {
                let (local, socket) = (*local, socket.clone());
                tokio::spawn(async move {
                    let public = stun::public_address(&socket, server, stun::WAIT).await?;
                    Some((public, local))
                })
            })
            .collect();
        for asked in asking {
            // A socket whose public address is its own has no router in the way, and is offered already.
            if let Ok(Some((public, local))) = asked.await
                && public != local
                && let Ok(candidate) = Candidate::server_reflexive(public, local, "udp")
            {
                rtc.add_local_candidate(candidate);
            }
        }
    }
    let mut relay = None;
    if let Some(allocating) = allocating
        && let Ok(Some(allocated)) = allocating.await
        && let Some(local) = allocated.local()
        && let Ok(candidate) = Candidate::relayed(allocated.relayed(), local, "udp")
    {
        rtc.add_local_candidate(candidate);
        relay = Some(allocated);
    }
    Ok(Net { sockets, relay })
}

/// The relayed addresses (`typ relay`) among an SDP's candidates.
pub(crate) fn relay_addresses(sdp: &str) -> Vec<SocketAddr> {
    sdp.lines()
        .filter_map(|line| line.trim().strip_prefix("a=candidate:"))
        .filter_map(|candidate| {
            let parts: Vec<&str> = candidate.split_whitespace().collect();
            let at = parts.iter().position(|part| *part == "typ")?;
            if parts.get(at + 1) != Some(&"relay") {
                return None;
            }
            let ip: IpAddr = parts.get(4)?.parse().ok()?;
            Some(SocketAddr::new(ip, parts.get(5)?.parse().ok()?))
        })
        .collect()
}

/// Reads every socket's packets into one channel, with the local address each arrived on. What the relay's server
/// passes on from a peer arrives as from that peer, on the relayed address. The readers end when aborted, or when
/// the channel's receiver is dropped.
pub(crate) fn read_packets(net: &Net) -> (mpsc::Receiver<Packet>, Vec<tokio::task::JoinHandle<()>>) {
    let (packets, incoming) = mpsc::channel::<Packet>(256);
    let mut readers = Vec::new();
    if let Some(relay) = &net.relay {
        let relay = relay.clone();
        let packets = packets.clone();
        readers.push(tokio::spawn(async move {
            let mut buffer = vec![0u8; MAX_DATAGRAM];
            while let Ok((len, from)) = relay.socket().recv_from(&mut buffer).await {
                if from != relay.server() {
                    continue;
                }
                if let Some((bytes, peer)) = relay.receive(&buffer[..len]).await
                    && packets.send((bytes, peer, relay.relayed())).await.is_err()
                {
                    return;
                }
            }
        }));
    }
    for (local, socket) in &net.sockets {
        let (local, socket) = (*local, socket.clone());
        let packets = packets.clone();
        readers.push(tokio::spawn(async move {
            let mut buffer = vec![0u8; MAX_DATAGRAM];
            while let Ok((len, from)) = socket.recv_from(&mut buffer).await {
                if packets
                    .send((buffer[..len].to_vec(), from, local))
                    .await
                    .is_err()
                {
                    return;
                }
            }
        }));
    }
    (incoming, readers)
}

/// Sends what str0m transmits from the socket it names, or through the relay when it names the relayed address.
pub(crate) async fn transmit(net: &Net, transmit: &str0m::net::Transmit) {
    if let Some(relay) = net.relay.as_ref().filter(|relay| relay.relayed() == transmit.source) {
        relay.send(transmit.destination, &transmit.contents).await;
    } else if let Some((_, socket)) = net
        .sockets
        .iter()
        .find(|(local, _)| *local == transmit.source)
    {
        let _ = socket
            .send_to(&transmit.contents, transmit.destination)
            .await;
    }
}

/// Answers a browser's offer, offering a socket on each of `addresses`, beside each the public address the STUN
/// server sees it at, and the TURN server's relayed address (`bind`).
pub(crate) async fn answer_offer(
    offer: &str,
    addresses: &[IpAddr],
    servers: &Servers,
) -> Result<Answered, String> {
    if addresses.is_empty() {
        return Err(String::from(
            "This computer has no network address a browser can reach.",
        ));
    }
    let their_relays = relay_addresses(offer);
    let offer = SdpOffer::from_sdp_string(offer)
        .map_err(|err| format!("The browser's offer could not be read: {}", err))?;
    let mut rtc = Rtc::builder()
        .set_stats_interval(None)
        .build(Instant::now());
    let net = bind(&mut rtc, addresses, servers).await?;
    let answer = rtc
        .sdp_api()
        .accept_offer(offer)
        .map_err(|err| format!("The browser's offer could not be answered: {}", err))?;
    Ok(Answered {
        rtc,
        net,
        their_relays,
        answer: answer.to_sdp_string(),
    })
}

/// How a connection reached this computer, shown with its browser: through this computer's relay (`own`, its
/// relayed address and server's name) when it sends from there, through the other side's when it sends to one of
/// `theirs`, or directly.
pub(crate) fn route(
    local: SocketAddr,
    remote: SocketAddr,
    own: Option<(SocketAddr, &str)>,
    theirs: &[SocketAddr],
) -> String {
    if let Some((_, host)) = own.filter(|(relayed, _)| *relayed == local) {
        format!("Relayed ({host})")
    } else if theirs.contains(&remote) {
        String::from("Relayed")
    } else if is_local(local.ip()) && is_local(remote.ip()) {
        String::from("Direct (same network)")
    } else {
        String::from("Direct (internet)")
    }
}

/// An address on a private network: a home or office network, a VPN such as Tailscale, or this computer.
pub(crate) fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                // 100.64.0.0/10, which Tailscale and carrier-grade NAT use.
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(ip) => {
            let first = ip.segments()[0];
            ip.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// A packet that arrived: its bytes, who sent it, and the local address it arrived on.
pub(crate) type Packet = (Vec<u8>, SocketAddr, SocketAddr);

/// Writes the frames waiting to the data channel, for as long as it has room. A frame it has no room for stays
/// first in line, since frames must arrive in order.
pub(crate) fn write_waiting(
    rtc: &mut Rtc,
    id: ChannelId,
    waiting: &mut VecDeque<Vec<u8>>,
) -> Result<(), String> {
    while let Some(frame) = waiting.front() {
        let mut data_channel = rtc
            .channel(id)
            .ok_or_else(|| String::from("The data channel closed."))?;
        if !data_channel
            .write(true, frame)
            .map_err(|err| err.to_string())?
        {
            break;
        }
        waiting.pop_front();
    }
    Ok(())
}

/// Runs a connection until it ends: the browser leaves or goes silent, this computer drops it, or it never opens.
pub(crate) async fn serve(answered: Answered, mut hooks: impl Hooks) {
    let Answered {
        mut rtc,
        net,
        their_relays,
        ..
    } = answered;
    let (mut incoming, readers) = read_packets(&net);

    let started = Instant::now();
    let mut reached = Reached::default();
    let mut heard = Instant::now();
    let mut open: Option<(u64, Outgoing, ChannelId)> = None;
    let mut remote_addr: Option<(SocketAddr, SocketAddr)> = None;
    let mut assembler = Assembler::new(MAX_BROWSER_MESSAGE);
    let mut waiting: VecDeque<Vec<u8>> = VecDeque::new();
    let reason = loop {
        if let Some((_, _, id)) = &open
            && let Err(reason) = write_waiting(&mut rtc, *id, &mut waiting)
        {
            break reason;
        }
        // Everything str0m has to send or say, until it next needs time to pass.
        let wait_until = loop {
            match rtc.poll_output() {
                Ok(Output::Timeout(at)) => break Ok(at),
                Ok(Output::Transmit(transmit)) => {
                    if open.is_none() {
                        remote_addr = Some((transmit.source, transmit.destination));
                    }
                    self::transmit(&net, &transmit).await;
                }
                Ok(Output::Event(Event::ChannelOpen(id, label)))
                    if open.is_none() && label == CHANNEL =>
                {
                    let own = net.relay.as_ref().map(|relay| (relay.relayed(), relay.host()));
                    let route = remote_addr
                        .map(|(local, remote)| route(local, remote, own, &their_relays))
                        .unwrap_or_else(|| String::from("Direct (same network)"));
                    reached.channel = true;
                    let (connection, outgoing) = hooks.open(&route);
                    heard = Instant::now();
                    open = Some((connection, outgoing, id));
                }
                Ok(Output::Event(Event::ChannelData(data))) => {
                    let Some((connection, _, id)) = &open else {
                        continue;
                    };
                    if data.id != *id {
                        continue;
                    }
                    heard = Instant::now();
                    if !data.binary {
                        break Err(String::from("The browser sent text where a frame belongs."));
                    }
                    match assembler.push(&data.data) {
                        Ok(Some(bytes)) => match serde_json::from_slice::<BrowserMessage>(&bytes) {
                            Ok(message) => hooks.message(*connection, message),
                            Err(_) => {
                                break Err(String::from(
                                    "The browser sent a message that isn't one.",
                                ));
                            }
                        },
                        Ok(None) => {}
                        Err(err) => break Err(err),
                    }
                }
                Ok(Output::Event(Event::ChannelClose(id)))
                    if open.as_ref().is_some_and(|(_, _, open)| *open == id) =>
                {
                    break Err(String::from("The browser closed the connection."));
                }
                Ok(Output::Event(Event::IceConnectionStateChange(
                    IceConnectionState::Disconnected,
                ))) => {
                    break Err(String::from("The browser's network went away."));
                }
                Ok(Output::Event(Event::IceConnectionStateChange(
                    IceConnectionState::Connected | IceConnectionState::Completed,
                ))) => reached.route = true,
                Ok(Output::Event(_)) => {}
                Err(err) => break Err(err.to_string()),
            }
        };
        let wait_until = match wait_until {
            Ok(at) => at,
            Err(reason) => break reason,
        };
        if open.is_none() && started.elapsed() > OPEN_WITHIN {
            break not_opened(reached, hooks.other());
        }
        if open.is_some() && heard.elapsed() > SILENT_FOR {
            break String::from("The browser stopped answering.");
        }
        // Frames still waiting are tried again shortly, once str0m has sent what it holds.
        let longest = if waiting.is_empty() {
            Duration::from_secs(1)
        } else {
            RETRY_WRITE
        };
        let sleep_until = tokio::time::Instant::from_std(wait_until.min(Instant::now() + longest));
        let has_room = waiting.len() < MAX_WAITING_FRAMES;
        // (Nothing more is taken from it while too much waits: whether it ended is asked instead, so a browser removed
        // is let go of also while it takes nothing it's sent)
        if !has_room && open.as_ref().is_some_and(|(_, outgoing, _)| outgoing.closed()) {
            break String::from("This computer ended the connection.");
        }
        let outgoing = async {
            match open.as_mut() {
                Some((_, outgoing, _)) if has_room => outgoing.recv().await,
                _ => std::future::pending().await,
            }
        };
        tokio::select! {
            packet = incoming.recv() => {
                let Some((bytes, from, local)) = packet else {
                    break String::from("The network sockets closed.");
                };
                reached.packets += 1;
                if let Ok(receive) = Receive::new(Protocol::Udp, from, local, &bytes) {
                    let _ = rtc.handle_input(Input::Receive(Instant::now(), receive));
                }
            }
            message = outgoing => {
                let Some(message) = message else {
                    break String::from("This computer ended the connection.");
                };
                match serde_json::to_vec(&message) {
                    Ok(bytes) => waiting.extend(split(&bytes)),
                    Err(err) => break err.to_string(),
                }
            }
            _ = tokio::time::sleep_until(sleep_until) => {
                let _ = rtc.handle_input(Input::Timeout(Instant::now()));
            }
        }
    };
    rtc.disconnect();
    for reader in readers {
        reader.abort();
    }
    hooks.closed(open.map(|(id, ..)| id), &reason);
}

#[cfg(test)]
mod tests {
    /// Each way a connection fails to open says what got through, and what to check (2026-12-18).
    #[test]
    fn a_connection_that_didnt_open_says_how_far_it_got() {
        let none = not_opened(Reached::default(), "the other computer");
        assert!(none.starts_with("Nothing from the other computer reached this computer.") && none.contains("Firewall"), "{none}");
        assert!(not_opened(Reached { packets: 3, ..Default::default() }, "the browser").contains("heard each other"));
        assert!(not_opened(Reached { packets: 3, route: true, channel: false }, "the browser").contains("couldn't be secured"));
        assert!(not_opened(Reached { packets: 3, route: true, channel: true }, "the browser").starts_with("The browser connected but didn't answer."));
    }

    use super::*;
    use crate::remote::Remote;
    use crate::remote::browsers::Level;
    use crate::remote::client::Offerer;
    use crate::remote::dispatch::Caller;
    use crate::remote::protocol::VERSION;
    use serde_json::json;
    use std::net::Ipv4Addr;
    use tokio::sync::mpsc::UnboundedSender;

    const BIG: usize = 3 * 1024 * 1024;

    /// The app's side of a connection, with commands answered by the test instead of dispatched.
    struct TestHooks {
        remote: Arc<Remote>,
        caller: Caller,
        events: UnboundedSender<String>,
    }

    impl Hooks for TestHooks {
        fn open(&mut self, route: &str) -> (u64, Outgoing) {
            let _ = self.events.send(format!("open {}", route));
            self.remote.open(self.caller.clone())
        }
        fn message(&mut self, id: u64, message: BrowserMessage) {
            if let Some(command) = self.remote.handle(id, message) {
                let answer = match command.cmd.as_str() {
                    // As large as a file the app sends, in many frames.
                    "big" => json!("x".repeat(BIG)),
                    "echo" => command.args.clone(),
                    cmd => json!(format!("ran {}", cmd)),
                };
                self.remote.finish(id, &command, Ok(answer));
            }
        }
        fn closed(&mut self, id: Option<u64>, reason: &str) {
            if let Some(id) = id {
                self.remote.close(id);
            }
            let _ = self.events.send(format!("closed {}", reason));
        }
    }

    fn hooks(remote: &Arc<Remote>, events: UnboundedSender<String>) -> TestHooks {
        TestHooks {
            remote: remote.clone(),
            caller: Caller {
                key: "browser-key".into(),
                name: "Firefox".into(),
                level: Level::Work,
            },
            events,
        }
    }

    /// A browser's side: a WebRTC peer, as a page on www.taskproxy.com is, over real UDP on this computer. It offers
    /// as another computer connecting to this one does (`client.rs`).
    async fn browser(label: &str) -> (Offerer, String) {
        Offerer::new(label, &[IpAddr::V4(Ipv4Addr::LOCALHOST)], &Servers::default()).await.unwrap()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_browser_connects_over_webrtc_and_runs_commands_in_frames() {
        let (mut browser, offer) = browser(CHANNEL).await;
        let answered = answer_offer(&offer, &[IpAddr::V4(Ipv4Addr::LOCALHOST)], &Servers::default())
            .await
            .unwrap();
        browser.accept(&answered.answer).unwrap();

        let remote = Arc::new(Remote::default());
        let (events, mut seen) = mpsc::unbounded_channel();
        let desk = tokio::spawn(serve(answered, hooks(&remote, events)));

        // Once the channel opens, the browser says hello and runs commands, each message split into frames.
        let sent = "é".repeat(40_000);
        let mut replies = Vec::new();
        let done = browser
            .run(Some(Duration::from_secs(60)), None, |browser, message| {
                match message {
                    None => {
                        browser.send(&json!({ "hello": { "version": VERSION } }));
                        browser.send(&json!({ "id": 1, "cmd": "get_runs", "args": {} }));
                        browser.send(&json!({ "id": 2, "cmd": "echo", "args": { "text": sent } }));
                        browser.send(&json!({ "id": 3, "cmd": "big" }));
                        browser.send(&json!({ "ping": 5 }));
                    }
                    Some(message) => replies.push(message),
                }
                replies.len() == 5
            })
            .await
            .unwrap_or(false);
        assert!(done, "the browser heard back {} times", replies.len());
        assert_eq!(replies[0], json!({ "hello": { "version": 3 } }));
        assert_eq!(
            replies[1],
            json!({ "id": 1, "ok": true, "value": "ran get_runs" })
        );
        assert_eq!(
            replies[2],
            json!({ "id": 2, "ok": true, "value": { "text": sent } }),
            "a message of several frames arrives whole"
        );
        assert_eq!(replies[3]["id"], 3);
        assert_eq!(
            replies[3]["value"].as_str().map(str::len),
            Some(BIG),
            "a reply far larger than the channel's buffer arrives whole and in order"
        );
        assert_eq!(replies[4], json!({ "pong": 5 }));
        assert_eq!(seen.recv().await.unwrap(), "open Direct (same network)");
        assert!(remote.has_connections());
        assert_eq!(remote.log.lock().unwrap().latest().len(), 3);

        // Removing the browser ends its connection.
        remote.disconnect_browser("browser-key");
        let closed = tokio::time::timeout(Duration::from_secs(60), seen.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(closed, "closed This computer ended the connection.");
        desk.await.unwrap();
        assert!(!remote.has_connections());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_channel_by_another_name_is_not_served() {
        let (mut browser, offer) = browser("something-else").await;
        let answered = answer_offer(&offer, &[IpAddr::V4(Ipv4Addr::LOCALHOST)], &Servers::default())
            .await
            .unwrap();
        browser.accept(&answered.answer).unwrap();
        let remote = Arc::new(Remote::default());
        let (events, mut seen) = mpsc::unbounded_channel();
        let desk = tokio::spawn(serve(answered, hooks(&remote, events)));
        // The browser's channel opens on its side only once this computer acknowledged it (DCEP's ACK), which it
        // sends after judging the channel: so by then this computer has passed it over. With no connection opened,
        // nothing it sends there can ever be answered: only an opened connection's messages are written.
        let opened = browser
            .run(Some(OPEN_WITHIN), None, |browser, message| {
                if message.is_none() {
                    browser.send(&json!({ "hello": { "version": VERSION } }));
                }
                true
            })
            .await
            .unwrap_or(false);
        assert!(opened);
        assert!(seen.try_recv().is_err(), "the app was never told of it");
        assert!(!remote.has_connections());
        desk.abort();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_answer_with_a_swapped_dtls_fingerprint_never_connects() {
        // Someone between the two swaps this computer's fingerprint for their own. The answer's signature covers
        // its SDP, so a browser refuses this before connecting, and even without that its DTLS refuses this
        // computer's real certificate.
        let (mut browser, offer) = browser(CHANNEL).await;
        let answered = answer_offer(&offer, &[IpAddr::V4(Ipv4Addr::LOCALHOST)], &Servers::default())
            .await
            .unwrap();
        let swapped = answered
            .answer
            .lines()
            .map(|line| match line.strip_prefix("a=fingerprint:sha-256 ") {
                Some(fingerprint) => format!(
                    "a=fingerprint:sha-256 {}",
                    fingerprint.chars().rev().collect::<String>()
                ),
                None => line.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\r\n")
            + "\r\n";
        assert_ne!(
            swapped, answered.answer,
            "the answer has a fingerprint to swap"
        );
        browser.accept(&swapped).unwrap();
        let (events, _seen) = mpsc::unbounded_channel();
        let desk = tokio::spawn(serve(answered, hooks(&Arc::new(Remote::default()), events)));
        // The browser's DTLS refuses this computer's certificate, and its connection ends saying so: the data channel
        // never opened.
        let ended = browser.run(Some(OPEN_WITHIN), None, |_, _| true).await;
        assert!(matches!(&ended, Err(err) if err.contains("fingerprint")), "{ended:?}");
        desk.abort();
    }

    /// A data channel offer from Chromium, as www.taskproxy.com's page makes it. Browsers name their local addresses
    /// with random `.local` hostnames rather than the address itself, and may have none at all.
    const CHROMIUM_OFFER: &str = "v=0\r\no=- 391879584622361032 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
        a=group:BUNDLE 0\r\na=extmap-allow-mixed\r\na=msid-semantic: WMS\r\n\
        m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 0.0.0.0\r\n\
        a=ice-ufrag:RFpp\r\na=ice-pwd:4uqvs2DiTAWhcFeHjTPu9sHz\r\na=ice-options:trickle\r\n\
        a=fingerprint:sha-256 C0:7B:00:5C:E4:3F:FD:71:D2:AC:8E:13:53:30:99:6A:69:6C:BF:CC:1A:98:CA:72:89:28:3F:61:7B:FE:71:06\r\n\
        a=setup:actpass\r\na=mid:0\r\na=sctp-port:5000\r\na=max-message-size:262144\r\n";

    #[tokio::test]
    async fn a_browsers_offer_is_answered_with_this_computers_addresses() {
        let answered = answer_offer(CHROMIUM_OFFER, &[IpAddr::V4(Ipv4Addr::LOCALHOST)], &Servers::default())
            .await
            .expect("an offer with no addresses of its own");
        assert!(
            answered.answer.contains("a=candidate:"),
            "{}",
            answered.answer
        );
        assert!(answered.answer.contains("typ host"));
        assert!(!answered.answer.contains("typ srflx"));
        assert!(answered.answer.contains("a=fingerprint:sha-256 "));
        assert!(
            answered.answer.len() < 16 * 1024,
            "the answer fits what the API takes"
        );
    }

    #[tokio::test]
    async fn a_browsers_offer_naming_its_address_by_mdns_or_stun_is_answered() {
        let offer = CHROMIUM_OFFER.replace(
            "a=ice-options:trickle\r\n",
            "a=ice-options:trickle\r\n\
             a=candidate:3651283711 1 udp 2113937151 0a4e46b0-1f0e-4a4e-9a49-58c6d3e2a1b7.local 54321 typ host generation 0 network-cost 999\r\n\
             a=candidate:842163049 1 udp 1677729535 203.0.113.9 61234 typ srflx raddr 0.0.0.0 rport 0 generation 0 network-cost 999\r\n\
             a=end-of-candidates\r\n",
        );
        answer_offer(&offer, &[IpAddr::V4(Ipv4Addr::LOCALHOST)], &Servers::default())
            .await
            .expect("an offer with a .local candidate and a public one");
    }

    /// A STUN server that tells every socket it is seen at `public`, as one behind a router would be, and counts
    /// what it was asked.
    async fn stun_server(public: SocketAddr) -> (SocketAddr, Arc<std::sync::atomic::AtomicUsize>) {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = socket.local_addr().unwrap();
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = asked.clone();
        tokio::spawn(async move {
            let mut buffer = [0u8; 512];
            while let Ok((len, from)) = socket.recv_from(&mut buffer).await {
                assert_eq!(len, 20, "a plain Binding request");
                count.fetch_add(1, Ordering::SeqCst);
                let transaction: [u8; 12] = buffer[8..20].try_into().unwrap();
                let _ = socket
                    .send_to(&stun::tests::response(&transaction, public, &[]), from)
                    .await;
            }
        });
        (address, asked)
    }

    #[tokio::test]
    async fn the_public_address_from_stun_is_offered_beside_the_local_one() {
        let public: SocketAddr = "203.0.113.7:40000".parse().unwrap();
        let (server, asked) = stun_server(public).await;
        let answered = answer_offer(
            CHROMIUM_OFFER,
            &[IpAddr::V4(Ipv4Addr::LOCALHOST)],
            &Servers { stun: Some(server), ..Default::default() },
        )
        .await
        .unwrap();
        let candidates: Vec<&str> = answered
            .answer
            .lines()
            .filter(|line| line.starts_with("a=candidate:"))
            .collect();
        assert_eq!(candidates.len(), 2, "{:?}", candidates);
        let local = answered.net.sockets[0].0;
        assert!(
            candidates.iter().any(|line| line.contains("typ host")
                && line.contains(&format!(" 127.0.0.1 {} ", local.port()))),
            "{:?}",
            candidates
        );
        assert!(
            candidates
                .iter()
                .any(|line| line.contains("typ srflx") && line.contains(" 203.0.113.7 40000 ")),
            "{:?}",
            candidates
        );
        assert_eq!(
            asked.load(Ordering::SeqCst),
            1,
            "each socket asks the server once"
        );
    }

    #[tokio::test]
    async fn a_socket_with_no_router_in_the_way_or_no_stun_answer_offers_its_local_address_alone() {
        // The server sees the socket at its own address.
        let server = stun::tests::fake_server().await;
        let answered = answer_offer(
            CHROMIUM_OFFER,
            &[IpAddr::V4(Ipv4Addr::LOCALHOST)],
            &Servers { stun: Some(server), ..Default::default() },
        )
        .await
        .unwrap();
        assert!(!answered.answer.contains("typ srflx"));
        assert!(answered.answer.contains("typ host"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_connection_still_opens_after_its_socket_asked_stun() {
        // The socket that asked the STUN server is the one the connection then runs on.
        let (server, _asked) = stun_server("203.0.113.7:40000".parse().unwrap()).await;
        let (mut browser, offer) = browser(CHANNEL).await;
        let answered = answer_offer(&offer, &[IpAddr::V4(Ipv4Addr::LOCALHOST)], &Servers { stun: Some(server), ..Default::default() })
            .await
            .unwrap();
        browser.accept(&answered.answer).unwrap();
        let remote = Arc::new(Remote::default());
        let (events, _seen) = mpsc::unbounded_channel();
        let desk = tokio::spawn(serve(answered, hooks(&remote, events)));
        let mut reply = None;
        let done = browser
            .run(Some(Duration::from_secs(60)), None, |browser, message| {
                match message {
                    None => browser.send(&json!({ "hello": { "version": VERSION } })),
                    Some(message) => reply = Some(message),
                }
                reply.is_some()
            })
            .await
            .unwrap_or(false);
        assert!(done);
        assert_eq!(reply, Some(json!({ "hello": { "version": 3 } })));
        desk.abort();
    }

    #[tokio::test]
    async fn an_answer_offers_the_relayed_address_the_turn_server_gave() {
        let (turn, log) = turn::tests::fake_server(false).await;
        let servers = Servers { stun: None, turn: Some(turn) };
        let answered = answer_offer(CHROMIUM_OFFER, &[IpAddr::V4(Ipv4Addr::LOCALHOST)], &servers).await.unwrap();
        let relayed = answered.net.relay.as_ref().expect("a relay").relayed();
        assert!(
            answered.answer.lines().any(|line| line.starts_with("a=candidate:")
                && line.contains(&format!(" 127.0.0.1 {} typ relay", relayed.port()))),
            "{}",
            answered.answer
        );
        assert!(answered.answer.contains("typ host"), "the local address is still offered");
        assert_eq!(log.lock().unwrap().clone(), vec!["401", "allocate"]);
    }

    #[tokio::test]
    async fn a_turn_server_that_does_not_answer_leaves_the_relay_out() {
        let silent = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let (mut turn, _) = turn::tests::fake_server(false).await;
        turn.address = silent.local_addr().unwrap();
        let servers = Servers { stun: None, turn: Some(turn) };
        let answered = answer_offer(CHROMIUM_OFFER, &[IpAddr::V4(Ipv4Addr::LOCALHOST)], &servers).await.unwrap();
        assert!(answered.net.relay.is_none());
        assert!(!answered.answer.contains("typ relay"));
        assert!(answered.answer.contains("typ host"));
    }

    /// `sdp` with its host candidates left out, as if the other side can't reach this side's own addresses.
    fn without_hosts(sdp: &str) -> String {
        sdp.split("\r\n").filter(|line| !line.contains("typ host")).collect::<Vec<_>>().join("\r\n")
    }

    /// `sdp` with its host candidate moved to a port nothing reads, as a browser hiding its own address behind a
    /// `.local` name is to a computer that can't look it up.
    async fn unreachable_host(sdp: &str) -> (String, UdpSocket) {
        let silent = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = silent.local_addr().unwrap().port();
        let moved = sdp
            .split("\r\n")
            .map(|line| match line.strip_prefix("a=candidate:") {
                Some(candidate) if line.contains("typ host") => {
                    let mut parts: Vec<String> = candidate.split(' ').map(String::from).collect();
                    parts[5] = port.to_string();
                    format!("a=candidate:{}", parts.join(" "))
                }
                _ => line.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\r\n");
        assert_ne!(moved, sdp, "the SDP has a host candidate to move");
        (moved, silent)
    }

    /// The computer's firewall drops the browser's packets and the browser's address can't be reached from the
    /// computer (2026-12-19), so the only way through is the computer's relay: the browser sends to the relayed
    /// address, and the computer answers through the TURN server.
    #[tokio::test(flavor = "current_thread")]
    async fn a_browser_reaches_this_computer_only_through_its_relay() {
        let (turn, log) = turn::tests::fake_server(false).await;
        let (mut browser, offer) = browser(CHANNEL).await;
        let (offer, _silent) = unreachable_host(&offer).await;
        let servers = Servers { stun: None, turn: Some(turn) };
        let answered = answer_offer(&offer, &[IpAddr::V4(Ipv4Addr::LOCALHOST)], &servers).await.unwrap();
        browser.accept(&without_hosts(&answered.answer)).unwrap();
        let remote = Arc::new(Remote::default());
        let (events, mut seen) = mpsc::unbounded_channel();
        let desk = tokio::spawn(serve(answered, hooks(&remote, events)));
        let mut replies = Vec::new();
        let done = browser
            .run(Some(Duration::from_secs(60)), None, |browser, message| {
                match message {
                    None => {
                        browser.send(&json!({ "hello": { "version": VERSION } }));
                        browser.send(&json!({ "id": 1, "cmd": "echo", "args": { "through": "the relay" } }));
                    }
                    Some(message) => replies.push(message),
                }
                replies.len() == 2
            })
            .await
            .unwrap_or(false);
        assert!(done, "the browser heard back {} times", replies.len());
        assert_eq!(replies[1], json!({ "id": 1, "ok": true, "value": { "through": "the relay" } }));
        assert_eq!(seen.recv().await.unwrap(), "open Relayed (relay.example)");
        let log = log.lock().unwrap().clone();
        assert!(log.contains(&String::from("permission 127.0.0.1")), "{log:?}");
        assert!(log.contains(&String::from("send")) && log.contains(&String::from("data")), "{log:?}");
        desk.abort();
    }

    /// The same for the side offering: another computer connecting from behind a relay to one that can't reach it.
    #[tokio::test(flavor = "current_thread")]
    async fn a_computer_connects_to_another_only_through_its_own_relay() {
        let (turn, log) = turn::tests::fake_server(false).await;
        let servers = Servers { stun: None, turn: Some(turn) };
        let (mut laptop, offer) = Offerer::new(CHANNEL, &[IpAddr::V4(Ipv4Addr::LOCALHOST)], &servers).await.unwrap();
        let answered = answer_offer(&without_hosts(&offer), &[IpAddr::V4(Ipv4Addr::LOCALHOST)], &Servers::default())
            .await
            .unwrap();
        let (answer, _silent) = unreachable_host(&answered.answer).await;
        laptop.accept(&answer).unwrap();
        let remote = Arc::new(Remote::default());
        let (events, mut seen) = mpsc::unbounded_channel();
        let desk = tokio::spawn(serve(answered, hooks(&remote, events)));
        let mut reply = None;
        let done = laptop
            .run(Some(Duration::from_secs(60)), None, |laptop, message| {
                match message {
                    None => laptop.send(&json!({ "hello": { "version": VERSION } })),
                    Some(message) => reply = Some(message),
                }
                reply.is_some()
            })
            .await
            .unwrap_or(false);
        assert!(done);
        assert_eq!(reply, Some(json!({ "hello": { "version": 3 } })));
        assert_eq!(seen.recv().await.unwrap(), "open Relayed", "the other side's relay, named in its offer");
        assert!(log.lock().unwrap().contains(&String::from("data")));
        desk.abort();
    }

    #[test]
    fn a_route_is_the_same_network_only_when_both_ends_are_private() {
        let at = |text: &str| text.parse::<SocketAddr>().unwrap();
        assert_eq!(
            route(at("192.168.1.5:1000"), at("192.168.1.9:2000"), None, &[]),
            "Direct (same network)"
        );
        assert_eq!(
            route(at("100.64.3.1:1000"), at("100.101.2.3:2000"), None, &[]),
            "Direct (same network)"
        );
        assert_eq!(
            route(at("192.168.1.5:1000"), at("203.0.113.9:2000"), None, &[]),
            "Direct (internet)"
        );
    }

    #[test]
    fn a_route_through_either_sides_relay_says_relayed() {
        let at = |text: &str| text.parse::<SocketAddr>().unwrap();
        let own = Some((at("198.51.100.4:50000"), "api.myfi.ws"));
        assert_eq!(
            route(at("198.51.100.4:50000"), at("203.0.113.9:2000"), own, &[]),
            "Relayed (api.myfi.ws)"
        );
        assert_eq!(
            route(at("192.168.1.5:1000"), at("203.0.113.9:2000"), own, &[at("203.0.113.9:2000")]),
            "Relayed",
            "sent to the other side's relayed address"
        );
        assert_eq!(
            route(at("192.168.1.5:1000"), at("192.168.1.9:2000"), own, &[at("203.0.113.9:2000")]),
            "Direct (same network)"
        );
        let offer = "a=candidate:1 1 udp 2113937151 192.168.1.9 5000 typ host\r\n\
            a=candidate:2 1 udp 16777215 203.0.113.9 2000 typ relay raddr 0.0.0.0 rport 0\r\n";
        assert_eq!(relay_addresses(offer), vec![at("203.0.113.9:2000")]);
    }
}
