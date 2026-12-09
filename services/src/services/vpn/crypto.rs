//! OpenVPN's cryptography, as plain functions: tls-crypt's wrapping of the control channel (AES-256-CTR and
//! HMAC-SHA256 with a static key), key method 2's PRF (TLS 1.0's, MD5 and SHA-1), the data channel's keys and its
//! AES-256-GCM packets, and the replay window both use.

use aes_gcm::aead::{AeadInOut, Nonce, Tag};
use ctr::cipher::{KeyIvInit, StreamCipher};
use hmac::Mac;

type HmacSha256 = hmac::Hmac<sha2::Sha256>;
type Aes256Ctr = ctr::Ctr128BE<aes::Aes256>;

/// One key of a `key2`: the cipher's part and the HMAC's (64 bytes each, used from the start).
#[derive(Clone)]
pub struct Key {
    pub cipher: [u8; 64],
    pub hmac: [u8; 64],
}

/// OpenVPN's `key2`: two keys, one for each direction, read from 256 bytes.
pub fn key2(bytes: &[u8]) -> Result<[Key; 2], String> {
    if bytes.len() < 256 {
        return Err(String::from("A key block has 256 bytes."));
    }
    let key = |at: usize| {
        let mut k = Key { cipher: [0; 64], hmac: [0; 64] };
        k.cipher.copy_from_slice(&bytes[at..at + 64]);
        k.hmac.copy_from_slice(&bytes[at + 64..at + 128]);
        k
    };
    Ok([key(0), key(128)])
}

/// Which of a `key2`'s keys each side sends with: (sending, receiving). `normal` sends with the first, as a
/// tls-crypt server and a data channel's client do.
fn directed(keys: [Key; 2], normal: bool) -> (Key, Key) {
    let [first, second] = keys;
    if normal { (first, second) } else { (second, first) }
}

/// Packet ids seen: the highest, and which of the 64 before it, so a packet replayed or too old is refused.
#[derive(Clone, Debug, Default)]
pub struct ReplayWindow {
    highest: u64,
    seen: u64,
}

impl ReplayWindow {
    /// Whether `id` is new; marks it seen when it is.
    pub fn accept(&mut self, id: u64) -> bool {
        if id == 0 {
            return false;
        }
        if id > self.highest {
            let shift = id - self.highest;
            self.seen = if shift >= 64 { 0 } else { self.seen << shift };
            self.seen |= 1;
            self.highest = id;
            return true;
        }
        let back = self.highest - id;
        if back >= 64 || self.seen & (1 << back) != 0 {
            return false;
        }
        self.seen |= 1 << back;
        true
    }
}

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = <HmacSha256 as hmac::KeyInit>::new_from_slice(key).expect("HMAC takes any key");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

/// Constant-time comparison.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The size of tls-crypt's header after the opcode and session id: packet id, time, tag.
pub const TLS_CRYPT_OVERHEAD: usize = 4 + 4 + 32;

/// tls-crypt: the control channel's packets encrypted and authenticated with the profile's static key.
pub struct TlsCrypt {
    send: Key,
    receive: Key,
    next_id: u32,
    replay: ReplayWindow,
    replay_time: u32,
}

impl TlsCrypt {
    /// The client's side (`server` false) or the server's of the static key's 256 bytes.
    pub fn new(key: &[u8], server: bool) -> Result<TlsCrypt, String> {
        let (send, receive) = directed(key2(key)?, server);
        Ok(TlsCrypt { send, receive, next_id: 1, replay: ReplayWindow::default(), replay_time: 0 })
    }

    /// A packet: `head` (its opcode byte and session id, sent in the clear), then packet id and time, the tag, and
    /// `inner` encrypted.
    pub fn wrap(&mut self, head: &[u8], inner: &[u8], now_secs: u32) -> Vec<u8> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let mut header = head.to_vec();
        header.extend_from_slice(&id.to_be_bytes());
        header.extend_from_slice(&now_secs.to_be_bytes());
        let tag = hmac_sha256(&self.send.hmac[..32], &[&header, inner]);
        let mut body = inner.to_vec();
        let mut cipher = Aes256Ctr::new_from_slices(&self.send.cipher[..32], &tag[..16]).expect("a 32-byte key and a 16-byte IV");
        cipher.apply_keystream(&mut body);
        let mut packet = header;
        packet.extend_from_slice(&tag);
        packet.extend_from_slice(&body);
        packet
    }

    /// A packet's `inner` read back, once its tag checks and it's no replay; `head_len` is its opcode byte and
    /// session id's length (9).
    pub fn unwrap(&mut self, packet: &[u8], head_len: usize) -> Result<Vec<u8>, String> {
        if packet.len() < head_len + TLS_CRYPT_OVERHEAD {
            return Err(String::from("A control packet too short for tls-crypt."));
        }
        let header = &packet[..head_len + 8];
        let tag = &packet[head_len + 8..head_len + 40];
        let mut body = packet[head_len + 40..].to_vec();
        let mut cipher = Aes256Ctr::new_from_slices(&self.receive.cipher[..32], &tag[..16]).expect("a 32-byte key and a 16-byte IV");
        cipher.apply_keystream(&mut body);
        let expected = hmac_sha256(&self.receive.hmac[..32], &[header, &body]);
        if !same(&expected, tag) {
            return Err(String::from("A control packet's tls-crypt tag didn't check: the profile's tls-crypt key may not be the server's."));
        }
        let id = u32::from_be_bytes(header[head_len..head_len + 4].try_into().unwrap_or_default());
        let time = u32::from_be_bytes(header[head_len + 4..head_len + 8].try_into().unwrap_or_default());
        if time > self.replay_time {
            // (A sender started again: its ids start again)
            self.replay = ReplayWindow::default();
            self.replay_time = time;
        }
        if time < self.replay_time || !self.replay.accept(id as u64) {
            return Err(String::from("A control packet was replayed."));
        }
        Ok(body)
    }
}

/// HMAC-MD5 and HMAC-SHA1 for the PRF.
fn mac_md5(key: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut m = <hmac::SimpleHmac<md5::Md5> as hmac::KeyInit>::new_from_slice(key).expect("HMAC takes any key");
    for p in parts {
        m.update(p);
    }
    m.finalize().into_bytes().to_vec()
}

fn mac_sha1(key: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut m = <hmac::SimpleHmac<sha1::Sha1> as hmac::KeyInit>::new_from_slice(key).expect("HMAC takes any key");
    for p in parts {
        m.update(p);
    }
    m.finalize().into_bytes().to_vec()
}

/// TLS's P_hash, XORed into `out`.
fn p_hash(mac: fn(&[u8], &[&[u8]]) -> Vec<u8>, secret: &[u8], seed: &[u8], out: &mut [u8]) {
    let mut a = mac(secret, &[seed]);
    let mut at = 0;
    while at < out.len() {
        let block = mac(secret, &[&a, seed]);
        for (o, b) in out[at..].iter_mut().zip(&block) {
            *o ^= b;
        }
        at += block.len();
        a = mac(secret, &[&a]);
    }
}

/// TLS 1.0's PRF, which key method 2 derives its keys with: P_MD5 over the secret's first half, XORed with P_SHA1
/// over its second.
pub fn prf(secret: &[u8], label: &str, seed: &[u8], len: usize) -> Vec<u8> {
    let half = secret.len().div_ceil(2);
    let (s1, s2) = (&secret[..half], &secret[secret.len() - half..]);
    let mut full_seed = label.as_bytes().to_vec();
    full_seed.extend_from_slice(seed);
    let mut out = vec![0u8; len];
    p_hash(mac_md5, s1, &full_seed, &mut out);
    p_hash(mac_sha1, s2, &full_seed, &mut out);
    out
}

/// What each side sends in key method 2 to make the keys from.
#[derive(Clone, Debug, PartialEq)]
pub struct KeySource {
    /// Only the client's.
    pub pre_master: [u8; 48],
    pub random1: [u8; 32],
    pub random2: [u8; 32],
}

/// The data channel's 256-byte key block by OpenVPN's PRF: the client's and server's key sources and session ids.
pub fn prf_key_block(client: &KeySource, server: &KeySource, client_sid: &[u8; 8], server_sid: &[u8; 8]) -> Vec<u8> {
    let master = prf(&client.pre_master, "OpenVPN master secret", &[client.random1.as_slice(), &server.random1].concat(), 48);
    let seed = [client.random2.as_slice(), &server.random2, client_sid, server_sid].concat();
    prf(&master, "OpenVPN key expansion", &seed, 256)
}

/// The label OpenVPN exports the data channel's keys from TLS with (tls-ekm).
pub const EKM_LABEL: &[u8] = b"EXPORTER-OpenVPN-datakeys";

/// The data channel's ping, sent through it when nothing else was for a while.
pub const PING: [u8; 16] = [0x2a, 0x18, 0x7b, 0xf3, 0x64, 0x1e, 0xb4, 0xcb, 0x07, 0xed, 0x2d, 0x0a, 0x98, 0x1f, 0xc7, 0x48];

/// One direction of the data channel: AES-256-GCM with its implicit IV (from the key's HMAC part).
struct Direction {
    cipher: aes_gcm::Aes256Gcm,
    implicit: [u8; 8],
}

impl Direction {
    fn new(key: &Key) -> Direction {
        let mut implicit = [0u8; 8];
        implicit.copy_from_slice(&key.hmac[..8]);
        Direction { cipher: <aes_gcm::Aes256Gcm as aes_gcm::aead::KeyInit>::new_from_slice(&key.cipher[..32]).expect("32 bytes"), implicit }
    }

    fn nonce(&self, id: u32) -> [u8; 12] {
        let mut nonce = [0u8; 12];
        nonce[..4].copy_from_slice(&id.to_be_bytes());
        nonce[4..].copy_from_slice(&self.implicit);
        nonce
    }
}

/// The data channel's opcodes.
pub const P_DATA_V1: u8 = 6;
pub const P_DATA_V2: u8 = 9;

/// A data channel key: sending and receiving, the packet ids sent and seen.
pub struct DataKeys {
    send: Direction,
    receive: Direction,
    next_id: u32,
    replay: ReplayWindow,
}

impl DataKeys {
    /// The client's (`server` false) or server's keys from a 256-byte key block.
    pub fn new(block: &[u8], server: bool) -> Result<DataKeys, String> {
        let (send, receive) = directed(key2(block)?, !server);
        Ok(DataKeys { send: Direction::new(&send), receive: Direction::new(&receive), next_id: 1, replay: ReplayWindow::default() })
    }

    /// A data packet: P_DATA_V2 with the peer id when there is one (else P_DATA_V1), packet id, tag, and `plain`
    /// encrypted.
    pub fn seal(&mut self, key_id: u8, peer_id: Option<u32>, plain: &[u8]) -> Result<Vec<u8>, String> {
        let id = self.next_id;
        if id == u32::MAX {
            return Err(String::from("The data channel's key has sent all it may: it needs a new key."));
        }
        self.next_id += 1;
        let mut packet = Vec::with_capacity(plain.len() + 24);
        match peer_id {
            Some(peer) => {
                packet.push((P_DATA_V2 << 3) | (key_id & 7));
                packet.extend_from_slice(&peer.to_be_bytes()[1..]);
            }
            None => packet.push((P_DATA_V1 << 3) | (key_id & 7)),
        }
        packet.extend_from_slice(&id.to_be_bytes());
        // (P_DATA_V2's opcode and peer id are authenticated with the packet id; P_DATA_V1's opcode isn't)
        let aad = if peer_id.is_some() { packet.clone() } else { id.to_be_bytes().to_vec() };
        let mut body = plain.to_vec();
        let tag = self.send.cipher.encrypt_inout_detached(&Nonce::<aes_gcm::Aes256Gcm>::from(self.send.nonce(id)), &aad, body.as_mut_slice().into()).map_err(|_| String::from("A data packet couldn't be encrypted."))?;
        packet.extend_from_slice(&tag);
        packet.extend_from_slice(&body);
        Ok(packet)
    }

    /// A data packet's contents, once its tag checks and it's no replay.
    pub fn open(&mut self, packet: &[u8]) -> Result<Vec<u8>, String> {
        let v2 = packet.first().map(|b| b >> 3) == Some(P_DATA_V2);
        let head = if v2 { 4 } else { 1 };
        if packet.len() < head + 4 + 16 {
            return Err(String::from("A data packet too short."));
        }
        let id_bytes = &packet[head..head + 4];
        let id = u32::from_be_bytes(id_bytes.try_into().unwrap_or_default());
        let aad = if v2 { &packet[..head + 4] } else { id_bytes };
        let tag = &packet[head + 4..head + 20];
        let mut body = packet[head + 20..].to_vec();
        self.receive
            .cipher
            .decrypt_inout_detached(&Nonce::<aes_gcm::Aes256Gcm>::from(self.receive.nonce(id)), aad, body.as_mut_slice().into(), &Tag::<aes_gcm::Aes256Gcm>::try_from(tag).map_err(|_| String::from("A data packet too short."))?)
            .map_err(|_| String::from("A data packet's tag didn't check."))?;
        if !self.replay.accept(id as u64) {
            return Err(String::from("A data packet was replayed."));
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Vec<u8> {
        (0..256u32).map(|i| (i * 13 + 1) as u8).collect()
    }

    #[test]
    fn tls_crypt_wraps_for_the_other_side_only_and_refuses_replays_and_changes() {
        let mut client = TlsCrypt::new(&key(), false).unwrap();
        let mut server = TlsCrypt::new(&key(), true).unwrap();
        let head = [0x38u8, 1, 2, 3, 4, 5, 6, 7, 8];
        let packet = client.wrap(&head, b"hello server", 1000);
        assert_eq!(&packet[..9], &head);
        assert_eq!(&packet[9..13], &1u32.to_be_bytes(), "the first packet id is 1");
        assert!(!packet.windows(5).any(|w| w == b"hello"), "the contents are encrypted");
        assert_eq!(server.unwrap(&packet, 9).unwrap(), b"hello server");
        assert!(server.unwrap(&packet, 9).unwrap_err().contains("replayed"));
        let mut changed = client.wrap(&head, b"second", 1000);
        let last = changed.len() - 1;
        changed[last] ^= 1;
        assert!(server.unwrap(&changed, 9).unwrap_err().contains("didn't check"));
        // A packet from its own side's key doesn't open
        let mut other_client = TlsCrypt::new(&key(), false).unwrap();
        let own = other_client.wrap(&head, b"x", 1000);
        assert!(client.unwrap(&own, 9).is_err());
        let back = server.wrap(&head, b"hello client", 1001);
        assert_eq!(client.unwrap(&back, 9).unwrap(), b"hello client");
    }

    #[test]
    fn the_replay_window_takes_late_packets_once_and_refuses_ones_too_old() {
        let mut w = ReplayWindow::default();
        assert!(w.accept(5));
        assert!(w.accept(3));
        assert!(!w.accept(3));
        assert!(w.accept(100));
        assert!(!w.accept(30), "more than 64 behind");
        assert!(w.accept(99));
        assert!(!w.accept(0));
    }

    /// TLS 1.0's PRF against its published test vector (secret 0xab × 48, label "PRF Testvector", seed 0xcd × 64).
    #[test]
    fn the_prf_is_tls_1_0s() {
        let out = prf(&[0xab; 48], "PRF Testvector", &[0xcd; 64], 104);
        assert_eq!(
            hex::encode(out),
            "d3d4d1e349b5d515044666d51de32bab258cb521b6b053463e354832fd976754443bcf9a296519bc289abcbc1187e4ebd31e602353776c408aafb74cbc85eff69255f9788faa184cbb957a9819d84a5d7eb006eb459d3ae8de9810454b8b2d8f1afbc655a8c9a013"
        );
    }

    #[test]
    fn both_sides_make_the_same_key_block_from_their_sources() {
        let client = KeySource { pre_master: [1; 48], random1: [2; 32], random2: [3; 32] };
        let server = KeySource { pre_master: [0; 48], random1: [4; 32], random2: [5; 32] };
        let a = prf_key_block(&client, &server, &[6; 8], &[7; 8]);
        assert_eq!(a.len(), 256);
        assert_eq!(a, prf_key_block(&client, &server, &[6; 8], &[7; 8]));
        assert_ne!(a, prf_key_block(&client, &server, &[7; 8], &[6; 8]));
    }

    #[test]
    fn data_packets_go_from_client_to_server_and_back_with_the_peer_id() {
        let block = key();
        let mut client = DataKeys::new(&block, false).unwrap();
        let mut server = DataKeys::new(&block, true).unwrap();
        let packet = client.seal(0, Some(0x00_0a_0b_0c), b"an ip packet").unwrap();
        assert_eq!(packet[0] >> 3, P_DATA_V2);
        assert_eq!(&packet[1..4], &[0x0a, 0x0b, 0x0c]);
        assert_eq!(&packet[4..8], &1u32.to_be_bytes());
        assert_eq!(server.open(&packet).unwrap(), b"an ip packet");
        assert!(server.open(&packet).unwrap_err().contains("replayed"));
        let mut changed = client.seal(0, Some(1), b"x").unwrap();
        changed[2] ^= 1;
        assert!(server.open(&changed).is_err(), "the peer id is authenticated");
        let v1 = server.seal(1, None, b"back").unwrap();
        assert_eq!(v1[0], (P_DATA_V1 << 3) | 1);
        assert_eq!(client.open(&v1).unwrap(), b"back");
    }
}
