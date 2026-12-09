//! What OpenVPN sends inside TLS: key method 2's messages (key sources, options, username and password, peer info),
//! then text messages ending in a zero byte: PUSH_REQUEST, PUSH_REPLY and its options, AUTH_FAILED, RESTART, HALT.

use super::crypto::KeySource;
use std::net::Ipv4Addr;

/// What the client tells the server about itself (`IV_PROTO`): data v2 (2), pushes without asking (4), keys from TLS's
/// exporter (8), exit notices on the control channel (128).
pub const IV_PROTO: u32 = 2 | 4 | 8 | 128;

/// The client's key method 2 message.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientHello {
    pub source: KeySource,
    pub options: String,
    /// The username and password, when the server asks for them.
    pub credentials: Option<(String, String)>,
    pub peer_info: String,
}

fn put_string(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&((text.len() + 1) as u16).to_be_bytes());
    out.extend_from_slice(text.as_bytes());
    out.push(0);
}

/// A string as OpenVPN reads one: its length (with the zero byte), then the text; None at the end.
fn take_string(bytes: &[u8], at: &mut usize) -> Option<String> {
    let len = u16::from_be_bytes([*bytes.get(*at)?, *bytes.get(*at + 1)?]) as usize;
    let text = bytes.get(*at + 2..*at + 2 + len)?;
    *at += 2 + len;
    let text = text.strip_suffix(&[0]).unwrap_or(text);
    Some(String::from_utf8_lossy(text).into_owned())
}

impl ClientHello {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![0, 0, 0, 0, 2];
        out.extend_from_slice(&self.source.pre_master);
        out.extend_from_slice(&self.source.random1);
        out.extend_from_slice(&self.source.random2);
        put_string(&mut out, &self.options);
        match &self.credentials {
            Some((user, pass)) => {
                put_string(&mut out, user);
                put_string(&mut out, pass);
            }
            None => out.extend_from_slice(&[0, 0, 0, 0]),
        }
        put_string(&mut out, &self.peer_info);
        out
    }

    /// The server's reading of it (for the tests' server).
    #[cfg(test)]
    pub fn decode(bytes: &[u8]) -> Result<ClientHello, String> {
        if bytes.len() < 5 + 112 || bytes[..4] != [0, 0, 0, 0] || bytes[4] != 2 {
            return Err(String::from("Not a key method 2 message."));
        }
        let mut source = KeySource { pre_master: [0; 48], random1: [0; 32], random2: [0; 32] };
        source.pre_master.copy_from_slice(&bytes[5..53]);
        source.random1.copy_from_slice(&bytes[53..85]);
        source.random2.copy_from_slice(&bytes[85..117]);
        let mut at = 117;
        let options = take_string(bytes, &mut at).ok_or("No options.")?;
        let user = take_string(bytes, &mut at).unwrap_or_default();
        let pass = take_string(bytes, &mut at).unwrap_or_default();
        let peer_info = take_string(bytes, &mut at).unwrap_or_default();
        let credentials = (!user.is_empty() || !pass.is_empty()).then_some((user, pass));
        Ok(ClientHello { source, options, credentials, peer_info })
    }
}

/// The server's key method 2 message: its random parts and options.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerHello {
    pub random1: [u8; 32],
    pub random2: [u8; 32],
    pub options: String,
}

impl ServerHello {
    #[cfg(test)]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![0, 0, 0, 0, 2];
        out.extend_from_slice(&self.random1);
        out.extend_from_slice(&self.random2);
        put_string(&mut out, &self.options);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out
    }

    /// Reads it, and how many bytes it took (what follows is text messages).
    pub fn decode(bytes: &[u8]) -> Result<Option<(ServerHello, usize)>, String> {
        if bytes.len() < 5 + 64 + 2 {
            return Ok(None);
        }
        if bytes[..4] != [0, 0, 0, 0] || bytes[4] != 2 {
            return Err(String::from("The server didn't answer with key method 2."));
        }
        let mut random1 = [0u8; 32];
        let mut random2 = [0u8; 32];
        random1.copy_from_slice(&bytes[5..37]);
        random2.copy_from_slice(&bytes[37..69]);
        let mut at = 69;
        let Some(options) = take_string(bytes, &mut at) else { return Ok(None) };
        // (Then the server's empty username and password, and its peer info, which may be empty: each read when
        // there, since the message comes whole in one write)
        for _ in 0..2 {
            if bytes.get(at..at + 2) == Some(&[0, 0]) {
                at += 2;
            }
        }
        if bytes.get(at..at + 2) == Some(&[0, 0]) {
            at += 2;
        } else if bytes.get(at + 2..at + 5) == Some(b"IV_") {
            let mut more = at;
            if take_string(bytes, &mut more).is_some() {
                at = more;
            }
        }
        Ok(Some((ServerHello { random1, random2, options }, at)))
    }
}

/// The options string the client sends (servers only compare it, and say when it differs).
pub fn options_string(tcp: bool) -> String {
    format!(
        "V4,dev-type tun,link-mtu 1549,tun-mtu 1500,proto {},cipher AES-256-GCM,auth [null-digest],keysize 256,key-method 2,tls-client",
        if tcp { "TCPv4_CLIENT" } else { "UDPv4" }
    )
}

/// What the client says it is and can do.
pub fn peer_info(version: &str) -> String {
    let platform = if cfg!(windows) {
        "win"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    };
    format!("IV_VER=2.6.12\nIV_PLAT={platform}\nIV_PROTO={IV_PROTO}\nIV_NCP=2\nIV_CIPHERS=AES-256-GCM\nIV_MTU=1600\nIV_TCPNL=1\nIV_GUI_VER=TaskProxy_{version}\n")
}

/// The password with a one-time code, as `static-challenge` sends them.
pub fn static_response(password: &str, code: &str) -> String {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    format!("SCRV1:{}:{}", b64.encode(password), b64.encode(code))
}

/// A route the server pushed: a network and its prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Route {
    pub network: Ipv4Addr,
    pub prefix: u8,
}

impl Route {
    pub fn covers(&self, address: Ipv4Addr) -> bool {
        let mask = if self.prefix == 0 { 0 } else { u32::MAX << (32 - self.prefix.min(32)) };
        u32::from(address) & mask == u32::from(self.network) & mask
    }

    pub fn text(&self) -> String {
        format!("{}/{}", self.network, self.prefix)
    }
}

/// A netmask's prefix length.
pub fn prefix_of(mask: Ipv4Addr) -> u8 {
    u32::from(mask).leading_ones() as u8
}

/// What the server pushed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pushed {
    /// This client's address in the tunnel, and its subnet's prefix.
    pub address: Option<Ipv4Addr>,
    pub prefix: u8,
    /// The gateway inside the tunnel (`route-gateway`, or `ifconfig`'s peer).
    pub gateway: Option<Ipv4Addr>,
    pub routes: Vec<Route>,
    /// Everything goes through the tunnel (`redirect-gateway`).
    pub everything: bool,
    pub dns: Vec<Ipv4Addr>,
    pub domains: Vec<String>,
    pub peer_id: Option<u32>,
    pub cipher: Option<String>,
    pub ping: Option<u64>,
    pub ping_restart: Option<u64>,
    /// Keys from TLS's exporter (`key-derivation tls-ekm`, or `protocol-flags ... tls-ekm`).
    pub ekm: bool,
    pub auth_token: Option<String>,
    pub auth_token_user: Option<String>,
    /// How data packets are framed for compression: none, `comp-lzo` (a byte first) or `compress` (a byte swapped).
    pub compression: Compression,
    pub mtu: Option<u16>,
    /// Options pushed that this client ignores, for the status.
    pub ignored: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compression {
    #[default]
    None,
    /// `comp-lzo no` and the like: 0xfa before each packet.
    Lzo,
    /// `compress` (stub): 0xfb in place of the first byte, which goes last.
    Stub,
    /// `compress stub-v2`: nothing added, unless the packet's first byte is 0x50.
    StubV2,
}

impl Compression {
    /// A packet framed to send.
    pub fn frame(self, packet: &[u8]) -> Vec<u8> {
        match self {
            Compression::None => packet.to_vec(),
            Compression::Lzo => [&[0xfa], packet].concat(),
            Compression::Stub => match packet.split_first() {
                Some((first, rest)) => [&[0xfb], rest, &[*first]].concat(),
                None => vec![0xfb],
            },
            Compression::StubV2 if packet.first() == Some(&0x50) => [&[0x50, 0x00], packet].concat(),
            Compression::StubV2 => packet.to_vec(),
        }
    }

    /// A packet received unframed; None when it's compressed (which this client doesn't do).
    pub fn unframe(self, packet: &[u8]) -> Option<Vec<u8>> {
        match self {
            Compression::None => Some(packet.to_vec()),
            Compression::Lzo => match packet.split_first() {
                Some((0xfa, rest)) => Some(rest.to_vec()),
                _ => None,
            },
            Compression::Stub => match packet.split_first() {
                Some((0xfb, rest)) => match rest.split_last() {
                    Some((last, middle)) => Some([&[*last], middle].concat()),
                    None => Some(Vec::new()),
                },
                Some((0xfa, rest)) => Some(rest.to_vec()),
                _ => None,
            },
            Compression::StubV2 => match packet {
                [0x50, 0x00, rest @ ..] => Some(rest.to_vec()),
                [0x50, ..] => None,
                _ => Some(packet.to_vec()),
            },
        }
    }
}

impl Pushed {
    /// Reads one PUSH_REPLY's options into what's pushed so far; true when more parts follow (`push-continuation 2`).
    pub fn read(&mut self, reply: &str) -> Result<bool, String> {
        let body = reply.strip_prefix("PUSH_REPLY").ok_or("Not a PUSH_REPLY.")?;
        let mut more = false;
        let ip = |text: &str| text.parse::<Ipv4Addr>().map_err(|_| format!("{text} isn't an IPv4 address."));
        let mut topology_subnet = false;
        let mut ifconfig: Option<(Ipv4Addr, Ipv4Addr)> = None;
        for option in body.split(',').map(str::trim).filter(|o| !o.is_empty()) {
            let w = super::profile::words(option);
            let arg = |i: usize| w.get(i).map(String::as_str).unwrap_or_default();
            match w.first().map(String::as_str).unwrap_or_default() {
                "ifconfig" => ifconfig = Some((ip(arg(1))?, ip(arg(2))?)),
                "topology" => topology_subnet = arg(1) == "subnet",
                "route-gateway" => self.gateway = Some(ip(arg(1))?),
                "route" => {
                    let network = ip(arg(1))?;
                    let mask = if arg(2).is_empty() || arg(2) == "default" { Ipv4Addr::BROADCAST } else { ip(arg(2))? };
                    self.routes.push(Route { network, prefix: prefix_of(mask) });
                }
                "redirect-gateway" | "redirect-private" if w[0] == "redirect-gateway" => self.everything = true,
                "dhcp-option" => match arg(1).to_ascii_uppercase().as_str() {
                    "DNS" => self.dns.push(ip(arg(2))?),
                    "DOMAIN" | "DOMAIN-SEARCH" => self.domains.push(arg(2).to_string()),
                    _ => self.ignored.push(option.to_string()),
                },
                // (OpenVPN 2.6's form: dns server <n> address <ip> ...)
                "dns" if arg(1) == "server" && arg(3) == "address" => {
                    for a in w.iter().skip(4) {
                        if let Ok(address) = a.split(':').next().unwrap_or_default().parse::<Ipv4Addr>() {
                            self.dns.push(address);
                        }
                    }
                }
                "dns" if arg(1) == "search-domains" => self.domains.extend(w.iter().skip(2).cloned()),
                "peer-id" => self.peer_id = Some(arg(1).parse().map_err(|_| format!("peer-id {}", arg(1)))?),
                "cipher" => self.cipher = Some(arg(1).to_ascii_uppercase()),
                "ping" => self.ping = arg(1).parse().ok(),
                "ping-restart" => self.ping_restart = arg(1).parse().ok(),
                "key-derivation" => self.ekm = arg(1) == "tls-ekm",
                "protocol-flags" => {
                    if w.iter().any(|f| f == "tls-ekm") {
                        self.ekm = true;
                    }
                }
                "auth-token" => self.auth_token = Some(arg(1).to_string()),
                "auth-token-user" => {
                    use base64::Engine;
                    self.auth_token_user = base64::engine::general_purpose::STANDARD.decode(arg(1)).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
                }
                "comp-lzo" => self.compression = Compression::Lzo,
                "compress" => self.compression = if arg(1) == "stub-v2" { Compression::StubV2 } else if arg(1).is_empty() || arg(1) == "stub" { Compression::Stub } else { return Err(format!("The server compresses ({option}), which Task Proxy doesn't do.")) },
                "tun-mtu" => self.mtu = arg(1).parse().ok(),
                "push-continuation" => more = arg(1) == "2",
                "route-ipv6" | "ifconfig-ipv6" | "tun-ipv6" | "block-ipv6" | "explicit-exit-notify" | "inactive" | "ping-timer-rem" | "persist-tun" | "persist-key" | "route-delay" | "register-dns" | "block-outside-dns" => {
                    self.ignored.push(option.to_string())
                }
                _ => self.ignored.push(option.to_string()),
            }
        }
        if let Some((local, other)) = ifconfig {
            self.address = Some(local);
            let subnet = topology_subnet || prefix_of(other) >= 8 && u32::from(other).leading_ones() + u32::from(other).trailing_zeros() == 32 && u32::from(other) >> 24 == 255;
            if subnet {
                self.prefix = prefix_of(other);
            } else {
                // (net30 and p2p: the other is the peer, the tunnel's gateway)
                self.prefix = 32;
                self.gateway.get_or_insert(other);
            }
        }
        Ok(more)
    }

    /// Whether `address` goes through the tunnel: a pushed route covers it, its subnet holds it, or everything does.
    pub fn covers(&self, address: Ipv4Addr) -> bool {
        if address.is_loopback() {
            return false;
        }
        self.everything
            || self.routes.iter().any(|r| r.covers(address))
            || self.address.is_some_and(|own| self.prefix < 32 && Route { network: own, prefix: self.prefix }.covers(address))
    }
}

/// A text message read: up to its zero byte, and how many bytes it took.
pub fn take_message(bytes: &[u8]) -> Option<(String, usize)> {
    let end = bytes.iter().position(|b| *b == 0)?;
    Some((String::from_utf8_lossy(&bytes[..end]).into_owned(), end + 1))
}

/// A dynamic challenge (`AUTH_FAILED,CRV1:flags:state:user:text`): its state id, the username in base64, its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Challenge {
    pub state: String,
    pub user_b64: String,
    pub text: String,
}

pub fn challenge_of(message: &str) -> Option<Challenge> {
    let rest = message.strip_prefix("AUTH_FAILED,CRV1:")?;
    let mut parts = rest.splitn(4, ':');
    let _flags = parts.next()?;
    Some(Challenge { state: parts.next()?.to_string(), user_b64: parts.next()?.to_string(), text: parts.next()?.to_string() })
}

/// The password answering a dynamic challenge.
pub fn challenge_response(challenge: &Challenge, code: &str) -> String {
    format!("CRV1::{}::{}", challenge.state, code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_client_hello_is_laid_out_as_key_method_2_and_reads_back() {
        let hello = ClientHello {
            source: KeySource { pre_master: [1; 48], random1: [2; 32], random2: [3; 32] },
            options: options_string(false),
            credentials: Some((String::from("erik"), String::from("pass"))),
            peer_info: peer_info("2.3.0"),
        };
        let bytes = hello.encode();
        assert_eq!(&bytes[..5], &[0, 0, 0, 0, 2]);
        assert_eq!(&bytes[5..53], &[1; 48]);
        let options_at = 117;
        assert_eq!(u16::from_be_bytes([bytes[options_at], bytes[options_at + 1]]) as usize, options_string(false).len() + 1);
        assert!(bytes.windows(6).any(|w| w == b"erik\0\0"));
        assert_eq!(ClientHello::decode(&bytes).unwrap(), hello);
        let no_auth = ClientHello { credentials: None, ..hello };
        assert_eq!(ClientHello::decode(&no_auth.encode()).unwrap().credentials, None);
    }

    #[test]
    fn the_server_hello_is_read_once_whole_with_what_follows_left() {
        let hello = ServerHello { random1: [4; 32], random2: [5; 32], options: String::from("V4,dev-type tun") };
        let mut bytes = hello.encode();
        assert_eq!(ServerHello::decode(&bytes[..40]).unwrap(), None);
        // (A server's peer info after its empty username and password is read too)
        let mut with_info = bytes.clone();
        with_info.extend_from_slice(&[0, 11]);
        with_info.extend_from_slice(b"IV_PROTO=2\0");
        assert_eq!(ServerHello::decode(&with_info).unwrap().unwrap().1, with_info.len());
        bytes.extend_from_slice(b"PUSH_REPLY,ping 10\0");
        let (read, used) = ServerHello::decode(&bytes).unwrap().unwrap();
        assert_eq!(read, hello);
        assert_eq!(take_message(&bytes[used..]).unwrap().0, "PUSH_REPLY,ping 10");
        assert!(ServerHello::decode(&[1; 80]).is_err());
    }

    #[test]
    fn a_push_reply_like_aws_client_vpns_is_read() {
        let mut pushed = Pushed::default();
        let more = pushed
            .read("PUSH_REPLY,route 10.0.0.0 255.255.0.0,route 172.31.0.0 255.255.0.0,route-gateway 192.168.128.1,topology subnet,ping 1,ping-restart 20,dhcp-option DNS 10.0.0.2,dhcp-option DOMAIN corp.example,ifconfig 192.168.128.34 255.255.255.224,peer-id 7,cipher AES-256-GCM,protocol-flags cc-exit tls-ekm dyn-tls-crypt,auth-token SESS_ABC,push-continuation 1")
            .unwrap();
        assert!(!more);
        assert_eq!(pushed.address, Some(Ipv4Addr::new(192, 168, 128, 34)));
        assert_eq!(pushed.prefix, 27);
        assert_eq!(pushed.gateway, Some(Ipv4Addr::new(192, 168, 128, 1)));
        assert_eq!(pushed.routes, vec![Route { network: Ipv4Addr::new(10, 0, 0, 0), prefix: 16 }, Route { network: Ipv4Addr::new(172, 31, 0, 0), prefix: 16 }]);
        assert_eq!(pushed.dns, vec![Ipv4Addr::new(10, 0, 0, 2)]);
        assert_eq!(pushed.domains, vec![String::from("corp.example")]);
        assert_eq!((pushed.peer_id, pushed.ping, pushed.ping_restart), (Some(7), Some(1), Some(20)));
        assert!(pushed.ekm);
        assert_eq!(pushed.auth_token.as_deref(), Some("SESS_ABC"));
        assert!(pushed.covers(Ipv4Addr::new(10, 0, 4, 5)));
        assert!(pushed.covers(Ipv4Addr::new(192, 168, 128, 40)), "its own subnet");
        assert!(!pushed.covers(Ipv4Addr::new(8, 8, 8, 8)));
        assert!(!pushed.covers(Ipv4Addr::LOCALHOST));
    }

    #[test]
    fn a_push_in_parts_net30_and_redirect_gateway_are_read() {
        let mut pushed = Pushed::default();
        assert!(pushed.read("PUSH_REPLY,route 10.8.0.1,push-continuation 2").unwrap());
        assert!(!pushed.read("PUSH_REPLY,ifconfig 10.8.0.6 10.8.0.5,redirect-gateway def1,key-derivation tls-ekm,comp-lzo no").unwrap());
        assert_eq!(pushed.prefix, 32);
        assert_eq!(pushed.gateway, Some(Ipv4Addr::new(10, 8, 0, 5)));
        assert_eq!(pushed.routes[0].prefix, 32);
        assert!(pushed.everything && pushed.ekm);
        assert!(pushed.covers(Ipv4Addr::new(8, 8, 8, 8)));
        assert_eq!(pushed.compression, Compression::Lzo);
        assert!(Pushed::default().read("PUSH_REPLY,compress lz4").unwrap_err().contains("compresses"));
        assert!(Pushed::default().read("AUTH_FAILED").is_err());
    }

    #[test]
    fn compression_framing_goes_both_ways() {
        for c in [Compression::None, Compression::Lzo, Compression::Stub, Compression::StubV2] {
            for packet in [vec![0x45, 1, 2, 3], vec![0x50, 9], vec![]] {
                assert_eq!(c.unframe(&c.frame(&packet)), Some(packet.clone()), "{c:?}");
            }
        }
        assert_eq!(Compression::Lzo.unframe(&[0x66, 1]), None, "a compressed packet");
    }

    #[test]
    fn challenges_and_their_answers_are_written_as_openvpn_writes_them() {
        assert_eq!(static_response("pw", "123456"), "SCRV1:cHc=:MTIzNDU2");
        let c = challenge_of("AUTH_FAILED,CRV1:R,E:Om01u7Fh4LrGBS7uh0SWmzwabUiGiW6l:Y3Ix:Please enter token PIN").unwrap();
        assert_eq!(c.state, "Om01u7Fh4LrGBS7uh0SWmzwabUiGiW6l");
        assert_eq!(c.text, "Please enter token PIN");
        assert_eq!(challenge_response(&c, "999"), "CRV1::Om01u7Fh4LrGBS7uh0SWmzwabUiGiW6l::999");
        assert_eq!(challenge_of("AUTH_FAILED"), None);
    }
}
