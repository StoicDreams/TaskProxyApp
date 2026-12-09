//! The tunnel's own network stack (smoltcp): the IP packets the tunnel carries become TCP connections and DNS lookups
//! made from the address the server gave this client, so nothing on the computer changes. Like the client, it has no
//! socket or clock of its own: packets go in and out, and the time is given.

use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{tcp, udp};
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr, IpEndpoint};
use std::collections::{HashMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddrV4};

/// The least MTU: the datagram every IPv4 host must take (RFC 791).
const LEAST_MTU: usize = 576;

/// Each TCP connection's buffers, each way.
const TCP_BUFFER: usize = 256 * 1024;

/// The tunnel as a network device: packets from the server waiting to be read, packets to send to it.
#[derive(Default)]
pub struct Tun {
    pub incoming: VecDeque<Vec<u8>>,
    pub outgoing: VecDeque<Vec<u8>>,
    pub mtu: usize,
}

pub struct Rx(Vec<u8>);
pub struct Tx<'a>(&'a mut VecDeque<Vec<u8>>);

impl RxToken for Rx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut buf = vec![0u8; len];
        let r = f(&mut buf);
        self.0.push_back(buf);
        r
    }
}

impl Device for Tun {
    type RxToken<'a> = Rx;
    type TxToken<'a> = Tx<'a>;

    fn receive(&mut self, _: smoltcp::time::Instant) -> Option<(Rx, Tx<'_>)> {
        let packet = self.incoming.pop_front()?;
        Some((Rx(packet), Tx(&mut self.outgoing)))
    }

    fn transmit(&mut self, _: smoltcp::time::Instant) -> Option<Tx<'_>> {
        Some(Tx(&mut self.outgoing))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = self.mtu;
        caps
    }
}

/// A connection's id in the stack.
pub type StreamId = u64;

/// A DNS lookup's id.
pub type LookupId = u16;

/// The stack.
pub struct Stack {
    pub tun: Tun,
    iface: Interface,
    sockets: SocketSet<'static>,
    streams: HashMap<StreamId, SocketHandle>,
    /// Connections dropped while still open, kept until they've said goodbye.
    closing: Vec<SocketHandle>,
    next_stream: StreamId,
    next_port: u16,
    dns: Option<SocketHandle>,
    lookups: HashMap<LookupId, (Ipv4Addr, Vec<u8>, bool)>,
    answers: HashMap<LookupId, Vec<u8>>,
    next_lookup: LookupId,
    /// The tests' server's DNS service.
    #[cfg(test)]
    served: Option<SocketHandle>,
}

/// smoltcp's time from milliseconds since the stack started.
pub fn at(ms: u64) -> smoltcp::time::Instant {
    smoltcp::time::Instant::from_millis(ms as i64)
}

impl Stack {
    /// A stack at `address` in a subnet of `prefix` bits, reaching the rest through `gateway`.
    /// Refused for an address that isn't one host's (broadcast or multicast): the server gives it, and the network
    /// stack panics on one.
    pub fn new(address: Ipv4Addr, prefix: u8, gateway: Option<Ipv4Addr>, mtu: u16, now_ms: u64) -> Result<Stack, String> {
        if address.is_broadcast() || address.is_multicast() {
            return Err(format!("The server gave this client the address {address}, which isn't one host's."));
        }
        // (At least what every IPv4 host takes: the server pushes the MTU, and one too small for a packet's headers
        // (`tun-mtu 0`) panicked smoltcp working out how much a TCP segment carries)
        let mut tun = Tun { mtu: usize::from(mtu).max(LEAST_MTU), ..Tun::default() };
        let mut config = Config::new(HardwareAddress::Ip);
        config.random_seed = rand::random();
        let mut iface = Interface::new(config, &mut tun, at(now_ms));
        iface.update_ip_addrs(|addrs| {
            let _ = addrs.push(IpCidr::new(IpAddress::Ipv4(address), prefix.min(32)));
        });
        let gateway = gateway.filter(|g| *g != address).unwrap_or_else(|| {
            // (Any other address of the subnet: on an IP tunnel the next hop is never looked up)
            let network = u32::from(address) & if prefix == 0 { 0 } else { u32::MAX << (32 - prefix.min(32)) };
            let first = Ipv4Addr::from(network + 1);
            if first == address { Ipv4Addr::from(network + 2) } else { first }
        });
        let _ = iface.routes_mut().add_default_ipv4_route(gateway);
        Ok(Stack {
            tun,
            iface,
            sockets: SocketSet::new(Vec::new()),
            streams: HashMap::new(),
            closing: Vec::new(),
            next_stream: 1,
            next_port: 49152 + rand::random::<u16>() % 8000,
            dns: None,
            lookups: HashMap::new(),
            answers: HashMap::new(),
            next_lookup: rand::random(),
            #[cfg(test)]
            served: None,
        })
    }

    fn port(&mut self) -> u16 {
        let port = self.next_port;
        self.next_port = if port >= 65000 { 49152 } else { port + 1 };
        port
    }

    /// Opens a TCP connection to `to`.
    pub fn connect(&mut self, to: SocketAddrV4) -> Result<StreamId, String> {
        let mut socket = tcp::Socket::new(tcp::SocketBuffer::new(vec![0; TCP_BUFFER]), tcp::SocketBuffer::new(vec![0; TCP_BUFFER]));
        socket.set_nagle_enabled(false);
        let local = self.port();
        socket.connect(self.iface.context(), (IpAddress::Ipv4(*to.ip()), to.port()), local).map_err(|e| format!("{to} can't be reached through the VPN: {e}"))?;
        let handle = self.sockets.add(socket);
        let id = self.next_stream;
        self.next_stream += 1;
        self.streams.insert(id, handle);
        Ok(id)
    }

    /// Listens for one TCP connection on `port` (for the tests' server).
    #[cfg(test)]
    pub fn listen(&mut self, port: u16) -> StreamId {
        let mut socket = tcp::Socket::new(tcp::SocketBuffer::new(vec![0; TCP_BUFFER]), tcp::SocketBuffer::new(vec![0; TCP_BUFFER]));
        let _ = socket.listen(port);
        let handle = self.sockets.add(socket);
        let id = self.next_stream;
        self.next_stream += 1;
        self.streams.insert(id, handle);
        id
    }

    /// Whether connection `id` is open (connected, or still connecting).
    pub fn state(&self, id: StreamId) -> Option<tcp::State> {
        self.streams.get(&id).map(|h| self.sockets.get::<tcp::Socket>(*h).state())
    }

    /// Writes what connection `id` takes of `data`, returning how much.
    pub fn write(&mut self, id: StreamId, data: &[u8]) -> usize {
        let Some(handle) = self.streams.get(&id) else { return 0 };
        let socket = self.sockets.get_mut::<tcp::Socket>(*handle);
        if !socket.can_send() {
            return 0;
        }
        socket.send_slice(data).unwrap_or(0)
    }

    /// Reads what connection `id` received; None once it can receive no more.
    pub fn read(&mut self, id: StreamId, most: usize) -> Option<Vec<u8>> {
        let handle = self.streams.get(&id)?;
        let socket = self.sockets.get_mut::<tcp::Socket>(*handle);
        if socket.can_recv() {
            let mut buf = vec![0u8; most.min(socket.recv_queue()).max(1)];
            let n = socket.recv_slice(&mut buf).unwrap_or(0);
            buf.truncate(n);
            return Some(buf);
        }
        if !socket.may_recv() && !matches!(socket.state(), tcp::State::SynSent | tcp::State::SynReceived | tcp::State::Listen) {
            return None;
        }
        Some(Vec::new())
    }

    /// Whether connection `id` is connected (or was refused or ended: false).
    pub fn connected(&self, id: StreamId) -> bool {
        self.state(id).is_some_and(|s| matches!(s, tcp::State::Established | tcp::State::CloseWait))
    }

    /// Whether connection `id` will never connect or carry more.
    pub fn gone(&self, id: StreamId) -> bool {
        self.state(id).is_none_or(|s| matches!(s, tcp::State::Closed | tcp::State::TimeWait))
    }

    /// Ends the writing side of connection `id`.
    pub fn close(&mut self, id: StreamId) {
        if let Some(handle) = self.streams.get(&id) {
            self.sockets.get_mut::<tcp::Socket>(*handle).close();
        }
    }

    /// Drops connection `id`, ending it first when it's still open (kept until it has).
    pub fn remove(&mut self, id: StreamId) {
        if let Some(handle) = self.streams.remove(&id) {
            let socket = self.sockets.get_mut::<tcp::Socket>(handle);
            if socket.is_active() {
                socket.close();
                self.closing.push(handle);
            } else {
                self.sockets.remove(handle);
            }
        }
    }

    /// Asks `server` (a DNS server inside the tunnel) for `name`'s addresses.
    pub fn lookup(&mut self, server: Ipv4Addr, name: &str) -> Result<LookupId, String> {
        if self.dns.is_none() {
            let mut socket = udp::Socket::new(udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 16], vec![0; 16 * 1024]), udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 16], vec![0; 16 * 1024]));
            let port = self.port();
            socket.bind(port).map_err(|e| e.to_string())?;
            self.dns = Some(self.sockets.add(socket));
        }
        let id = self.next_lookup;
        self.next_lookup = self.next_lookup.wrapping_add(1);
        let query = super::dns::query(id, name)?;
        self.lookups.insert(id, (server, query, false));
        Ok(id)
    }

    /// A lookup's answer, once it came (asked again with `lookup_again` until then).
    pub fn take_answer(&mut self, id: LookupId) -> Option<Result<Vec<Ipv4Addr>, String>> {
        let bytes = self.answers.remove(&id)?;
        self.lookups.remove(&id);
        Some(super::dns::answer(&bytes, id))
    }

    pub fn forget_lookup(&mut self, id: LookupId) {
        self.lookups.remove(&id);
        self.answers.remove(&id);
    }

    /// A packet from the tunnel.
    pub fn receive(&mut self, packet: Vec<u8>) {
        self.tun.incoming.push_back(packet);
    }

    /// Packets to send through the tunnel.
    pub fn take_outgoing(&mut self) -> Vec<Vec<u8>> {
        self.tun.outgoing.drain(..).collect()
    }

    /// Lets the stack do what's due at `now_ms`.
    pub fn poll(&mut self, now_ms: u64) {
        if let Some(handle) = self.dns {
            let socket = self.sockets.get_mut::<udp::Socket>(handle);
            for (_, (server, query, sent)) in self.lookups.iter_mut().filter(|(_, l)| !l.2) {
                if socket.send_slice(query, IpEndpoint::new(IpAddress::Ipv4(*server), 53)).is_ok() {
                    *sent = true;
                }
            }
        }
        self.iface.poll(at(now_ms), &mut self.tun, &mut self.sockets);
        if let Some(handle) = self.dns {
            let socket = self.sockets.get_mut::<udp::Socket>(handle);
            let mut buf = vec![0u8; 4096];
            while let Ok((n, _)) = socket.recv_slice(&mut buf) {
                if n >= 2 {
                    let id = u16::from_be_bytes([buf[0], buf[1]]);
                    if self.lookups.contains_key(&id) {
                        self.answers.insert(id, buf[..n].to_vec());
                    }
                }
            }
        }
        // (What the poll sent may make more due, such as a window opened)
        self.iface.poll(at(now_ms), &mut self.tun, &mut self.sockets);
        let sockets = &mut self.sockets;
        self.closing.retain(|handle| {
            let done = matches!(sockets.get::<tcp::Socket>(*handle).state(), tcp::State::Closed | tcp::State::TimeWait);
            if done {
                sockets.remove(*handle);
            }
            !done
        });
    }

    /// How long until the stack next has something to do, in milliseconds.
    pub fn poll_delay(&mut self, now_ms: u64) -> Option<u64> {
        self.iface.poll_delay(at(now_ms), &self.sockets).map(|d| d.total_millis())
    }

    /// Takes `address` too (for the tests' server, which answers for hosts behind it).
    #[cfg(test)]
    pub fn add_address(&mut self, address: Ipv4Addr, prefix: u8) {
        self.iface.update_ip_addrs(|addrs| {
            let _ = addrs.push(IpCidr::new(IpAddress::Ipv4(address), prefix));
        });
    }

    /// Answers DNS queries on port 53 with `names` (for the tests' server).
    #[cfg(test)]
    pub fn serve_dns(&mut self, names: &[(String, Ipv4Addr)]) {
        let handle = *self.served.get_or_insert_with(|| {
            let mut socket = udp::Socket::new(udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 16], vec![0; 16 * 1024]), udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 16], vec![0; 16 * 1024]));
            socket.bind(53).unwrap();
            self.sockets.add(socket)
        });
        let socket = self.sockets.get_mut::<udp::Socket>(handle);
        let mut buf = vec![0u8; 4096];
        while let Ok((n, meta)) = socket.recv_slice(&mut buf) {
            let query = buf[..n].to_vec();
            let name = super::dns::name_of(&query);
            let found: Vec<Ipv4Addr> = names.iter().filter(|(n, _)| *n == name).map(|(_, a)| *a).collect();
            let _ = socket.send_slice(&super::dns::reply(&query, &found), meta.endpoint);
        }
    }

    /// Keeps a connection listening on `port` while others are taken (for the tests' server).
    #[cfg(test)]
    pub fn listening(&self, port: u16) -> bool {
        self.streams.values().any(|h| {
            let s = self.sockets.get::<tcp::Socket>(*h);
            s.state() == tcp::State::Listen && s.listen_endpoint().port == port
        })
    }

    /// The connections open, by id (for the tests' server).
    #[cfg(test)]
    pub fn streams(&self) -> Vec<StreamId> {
        self.streams.keys().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two stacks wired to each other: what one sends, the other receives.
    fn pass(a: &mut Stack, b: &mut Stack, ms: u64) {
        for _ in 0..20 {
            a.poll(ms);
            b.poll(ms);
            let to_b = a.take_outgoing();
            let to_a = b.take_outgoing();
            if to_a.is_empty() && to_b.is_empty() {
                break;
            }
            to_b.into_iter().for_each(|p| b.receive(p));
            to_a.into_iter().for_each(|p| a.receive(p));
        }
    }

    /// An address the server gives that isn't one host's is refused, never a panic in the network stack (which
    /// takes only a host's address) or in working out its gateway.
    #[test]
    fn an_address_that_isnt_one_hosts_is_refused() {
        for address in [Ipv4Addr::BROADCAST, Ipv4Addr::new(224, 0, 0, 1), Ipv4Addr::new(239, 1, 2, 3)] {
            assert!(Stack::new(address, 32, None, 1400, 0).is_err(), "{address}");
        }
        assert!(Stack::new(Ipv4Addr::new(255, 255, 255, 254), 32, None, 1400, 0).is_ok());
    }

    /// A pushed MTU too small for a packet's headers (`tun-mtu 0`) is taken as the least every IPv4 host takes, never
    /// a panic working out how much a packet can carry.
    #[test]
    fn an_mtu_too_small_for_a_packet_is_raised_to_the_least_there_is() {
        for mtu in [0, 20, 40, 60] {
            let mut client = Stack::new(Ipv4Addr::new(10, 8, 0, 2), 24, None, mtu, 0).unwrap();
            let mut server = Stack::new(Ipv4Addr::new(10, 8, 0, 1), 24, None, 1400, 0).unwrap();
            let listening = server.listen(5432);
            let stream = client.connect(SocketAddrV4::new(Ipv4Addr::new(10, 8, 0, 1), 5432)).unwrap();
            pass(&mut client, &mut server, 1);
            assert!(client.connected(stream) && server.connected(listening), "{mtu}");
            assert_eq!(client.write(stream, &[7u8; 3000]), 3000);
            pass(&mut client, &mut server, 2);
            assert_eq!(server.read(listening, 10_000).map(|r| r.len()), Some(3000), "{mtu}");
        }
    }

    #[test]
    fn a_connection_carries_bytes_both_ways_and_ends() {
        let mut client = Stack::new(Ipv4Addr::new(10, 8, 0, 2), 24, None, 1400, 0).unwrap();
        let mut server = Stack::new(Ipv4Addr::new(10, 8, 0, 1), 24, None, 1400, 0).unwrap();
        let listening = server.listen(5432);
        let stream = client.connect(SocketAddrV4::new(Ipv4Addr::new(10, 8, 0, 1), 5432)).unwrap();
        pass(&mut client, &mut server, 1);
        assert!(client.connected(stream));
        assert!(server.connected(listening));
        assert_eq!(client.write(stream, b"hello"), 5);
        pass(&mut client, &mut server, 2);
        assert_eq!(server.read(listening, 100), Some(b"hello".to_vec()));
        server.write(listening, b"back");
        pass(&mut client, &mut server, 3);
        assert_eq!(client.read(stream, 100), Some(b"back".to_vec()));
        assert_eq!(client.read(stream, 100), Some(Vec::new()), "nothing more yet");
        server.close(listening);
        pass(&mut client, &mut server, 4);
        assert_eq!(client.read(stream, 100), None, "the other side ended");
        client.remove(stream);
        assert!(client.streams().is_empty());
    }

    #[test]
    fn a_connection_beyond_the_subnet_goes_to_the_gateway_and_a_closed_port_is_refused() {
        let mut client = Stack::new(Ipv4Addr::new(192, 168, 128, 34), 27, Some(Ipv4Addr::new(192, 168, 128, 1)), 1400, 0).unwrap();
        let stream = client.connect(SocketAddrV4::new(Ipv4Addr::new(10, 0, 4, 5), 1433)).unwrap();
        client.poll(1);
        let sent = client.take_outgoing();
        assert_eq!(sent.len(), 1, "a SYN, sent into the tunnel");
        assert_eq!(&sent[0][16..20], &[10, 0, 4, 5]);
        // A server stack at that address with nothing listening refuses it
        let mut server = Stack::new(Ipv4Addr::new(10, 0, 4, 5), 16, None, 1400, 0).unwrap();
        sent.into_iter().for_each(|p| server.receive(p));
        server.poll(2);
        server.take_outgoing().into_iter().for_each(|p| client.receive(p));
        client.poll(3);
        assert!(client.gone(stream));
    }
}
