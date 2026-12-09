//! OpenVPN's control packets on the wire: opcode and key id, session id, the acks, the remote session id, the message's
//! packet id and its payload, plain or wrapped by tls-crypt. And, over TCP, each packet framed by its length.

use super::crypto::TlsCrypt;

pub const P_CONTROL_HARD_RESET_CLIENT_V1: u8 = 1;
pub const P_CONTROL_HARD_RESET_SERVER_V1: u8 = 2;
pub const P_CONTROL_SOFT_RESET_V1: u8 = 3;
pub const P_CONTROL_V1: u8 = 4;
pub const P_ACK_V1: u8 = 5;
pub const P_CONTROL_HARD_RESET_CLIENT_V2: u8 = 7;
pub const P_CONTROL_HARD_RESET_SERVER_V2: u8 = 8;
pub const P_CONTROL_HARD_RESET_CLIENT_V3: u8 = 10;

/// Whether `opcode` is a control channel's (not data).
pub fn is_control(opcode: u8) -> bool {
    matches!(opcode, P_CONTROL_HARD_RESET_CLIENT_V1 | P_CONTROL_HARD_RESET_SERVER_V1 | P_CONTROL_SOFT_RESET_V1 | P_CONTROL_V1 | P_ACK_V1 | P_CONTROL_HARD_RESET_CLIENT_V2 | P_CONTROL_HARD_RESET_SERVER_V2 | P_CONTROL_HARD_RESET_CLIENT_V3)
}

/// The most acks one packet carries.
pub const MOST_ACKS: usize = 8;

/// A control packet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    pub opcode: u8,
    pub key_id: u8,
    pub session: [u8; 8],
    pub acks: Vec<u32>,
    /// The other side's session id, sent with acks.
    pub remote_session: Option<[u8; 8]>,
    /// The message's packet id (none for P_ACK_V1).
    pub packet_id: Option<u32>,
    pub payload: Vec<u8>,
}

/// How control packets are wrapped: not at all, or with tls-crypt.
pub enum Wrap {
    Plain,
    Crypt(Box<TlsCrypt>),
}

impl Control {
    /// What follows the session id, before wrapping.
    fn inner(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.payload.len() + 48);
        out.push(self.acks.len() as u8);
        for ack in &self.acks {
            out.extend_from_slice(&ack.to_be_bytes());
        }
        if !self.acks.is_empty() {
            out.extend_from_slice(&self.remote_session.unwrap_or_default());
        }
        if let Some(id) = self.packet_id {
            out.extend_from_slice(&id.to_be_bytes());
        }
        out.extend_from_slice(&self.payload);
        out
    }

    /// The packet as sent.
    pub fn encode(&self, wrap: &mut Wrap, now_secs: u32) -> Vec<u8> {
        let mut head = vec![(self.opcode << 3) | (self.key_id & 7)];
        head.extend_from_slice(&self.session);
        match wrap {
            Wrap::Plain => {
                head.extend_from_slice(&self.inner());
                head
            }
            Wrap::Crypt(crypt) => crypt.wrap(&head, &self.inner(), now_secs),
        }
    }

    /// A packet received read.
    pub fn decode(packet: &[u8], wrap: &mut Wrap) -> Result<Control, String> {
        if packet.len() < 9 {
            return Err(String::from("A control packet too short."));
        }
        let opcode = packet[0] >> 3;
        let key_id = packet[0] & 7;
        if !is_control(opcode) {
            return Err(format!("Opcode {opcode} isn't a control packet's."));
        }
        let mut session = [0u8; 8];
        session.copy_from_slice(&packet[1..9]);
        let inner = match wrap {
            Wrap::Plain => packet[9..].to_vec(),
            Wrap::Crypt(crypt) => crypt.unwrap(packet, 9)?,
        };
        let mut at = 0;
        let take = |at: &mut usize, n: usize| -> Result<&[u8], String> {
            let slice = inner.get(*at..*at + n).ok_or_else(|| String::from("A control packet ends early."))?;
            *at += n;
            Ok(slice)
        };
        let count = take(&mut at, 1)?[0] as usize;
        if count > MOST_ACKS {
            return Err(String::from("A control packet with too many acks."));
        }
        let mut acks = Vec::with_capacity(count);
        for _ in 0..count {
            acks.push(u32::from_be_bytes(take(&mut at, 4)?.try_into().unwrap_or_default()));
        }
        let remote_session = if count > 0 {
            let mut sid = [0u8; 8];
            sid.copy_from_slice(take(&mut at, 8)?);
            Some(sid)
        } else {
            None
        };
        let packet_id = if opcode == P_ACK_V1 { None } else { Some(u32::from_be_bytes(take(&mut at, 4)?.try_into().unwrap_or_default())) };
        let payload = inner[at..].to_vec();
        Ok(Control { opcode, key_id, session, acks, remote_session, packet_id, payload })
    }
}

/// TCP's framing: each packet after its length (two bytes, big-endian).
pub fn frame(packet: &[u8]) -> Vec<u8> {
    let mut out = (packet.len() as u16).to_be_bytes().to_vec();
    out.extend_from_slice(packet);
    out
}

/// Packets read from TCP's stream as they come whole, the rest kept for the next read.
#[derive(Default)]
pub struct Unframe {
    kept: Vec<u8>,
}

impl Unframe {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        self.kept.extend_from_slice(bytes);
        let mut out = Vec::new();
        loop {
            if self.kept.len() < 2 {
                break;
            }
            let len = u16::from_be_bytes([self.kept[0], self.kept[1]]) as usize;
            if self.kept.len() < 2 + len {
                break;
            }
            out.push(self.kept[2..2 + len].to_vec());
            self.kept.drain(..2 + len);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Control {
        Control { opcode: P_CONTROL_V1, key_id: 2, session: [1, 2, 3, 4, 5, 6, 7, 8], acks: vec![4, 5], remote_session: Some([9; 8]), packet_id: Some(7), payload: b"tls bytes".to_vec() }
    }

    #[test]
    fn a_plain_control_packet_is_laid_out_as_openvpn_lays_it_out() {
        let packet = sample().encode(&mut Wrap::Plain, 0);
        let mut expected = vec![(4 << 3) | 2, 1, 2, 3, 4, 5, 6, 7, 8, 2, 0, 0, 0, 4, 0, 0, 0, 5];
        expected.extend_from_slice(&[9; 8]);
        expected.extend_from_slice(&[0, 0, 0, 7]);
        expected.extend_from_slice(b"tls bytes");
        assert_eq!(packet, expected);
        assert_eq!(Control::decode(&packet, &mut Wrap::Plain).unwrap(), sample());
    }

    #[test]
    fn an_ack_has_no_packet_id_and_a_reset_no_remote_session() {
        let ack = Control { opcode: P_ACK_V1, key_id: 0, session: [1; 8], acks: vec![0], remote_session: Some([2; 8]), packet_id: None, payload: Vec::new() };
        let packet = ack.encode(&mut Wrap::Plain, 0);
        assert_eq!(packet.len(), 1 + 8 + 1 + 4 + 8);
        assert_eq!(Control::decode(&packet, &mut Wrap::Plain).unwrap(), ack);
        let reset = Control { opcode: P_CONTROL_HARD_RESET_CLIENT_V2, key_id: 0, session: [1; 8], acks: Vec::new(), remote_session: None, packet_id: Some(0), payload: Vec::new() };
        let packet = reset.encode(&mut Wrap::Plain, 0);
        assert_eq!(packet, [vec![7 << 3], vec![1; 8], vec![0], vec![0; 4]].concat());
    }

    #[test]
    fn a_wrapped_packet_opens_on_the_other_side_only() {
        let key: Vec<u8> = (0..=255).collect();
        let mut client = Wrap::Crypt(Box::new(TlsCrypt::new(&key, false).unwrap()));
        let mut server = Wrap::Crypt(Box::new(TlsCrypt::new(&key, true).unwrap()));
        let packet = sample().encode(&mut client, 50);
        assert_eq!(packet.len(), 9 + 40 + sample().inner().len());
        assert_eq!(Control::decode(&packet, &mut server).unwrap(), sample());
        assert!(Control::decode(&packet, &mut Wrap::Plain).is_err() || Control::decode(&packet, &mut Wrap::Plain).unwrap() != sample());
    }

    #[test]
    fn short_and_strange_packets_are_refused() {
        assert!(Control::decode(&[0x20], &mut Wrap::Plain).is_err());
        assert!(Control::decode(&[9 << 3, 0, 0, 0, 0, 0, 0, 0, 0, 0], &mut Wrap::Plain).unwrap_err().contains("isn't a control"));
        assert!(Control::decode(&[4 << 3, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0], &mut Wrap::Plain).unwrap_err().contains("ends early"));
    }

    #[test]
    fn tcp_frames_come_whole_however_the_stream_splits_them() {
        let stream = [frame(b"first"), frame(b""), frame(b"third packet")].concat();
        let mut reader = Unframe::default();
        let mut got = Vec::new();
        for byte in &stream {
            got.extend(reader.push(&[*byte]));
        }
        assert_eq!(got, vec![b"first".to_vec(), Vec::new(), b"third packet".to_vec()]);
    }
}
