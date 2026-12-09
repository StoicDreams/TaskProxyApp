//! OpenVPN's reliability layer for one key's control messages: each message gets a packet id, is sent again until
//! acked (two seconds, then doubling), and messages received are acked and handed on in order, once each.

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

/// How long before a message not acked is sent again, at first, and at most.
const FIRST_RESEND: Duration = Duration::from_secs(2);
const MOST_RESEND: Duration = Duration::from_secs(16);
/// How many messages may be out unacked at once.
const WINDOW: usize = 8;
/// How far ahead of the next expected id a message is kept.
const AHEAD: u32 = 32;

#[derive(Clone, Debug)]
struct Outgoing {
    id: u32,
    opcode: u8,
    payload: Vec<u8>,
    /// When it's next due (None: not sent yet).
    due: Option<Instant>,
    wait: Duration,
}

/// One key's reliability layer.
#[derive(Default, Debug)]
pub struct Reliable {
    next_id: u32,
    out: VecDeque<Outgoing>,
    expected: u32,
    received: BTreeMap<u32, (u8, Vec<u8>)>,
    acks: Vec<u32>,
}

impl Reliable {
    /// Queues a message, returning its packet id.
    pub fn queue(&mut self, opcode: u8, payload: Vec<u8>) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.out.push_back(Outgoing { id, opcode, payload, due: None, wait: FIRST_RESEND });
        id
    }

    /// The other side acked these.
    pub fn acked(&mut self, ids: &[u32]) {
        self.out.retain(|o| !ids.contains(&o.id));
    }

    /// A message received: acked whether or not it was seen before, kept when it's new.
    pub fn received(&mut self, id: u32, opcode: u8, payload: Vec<u8>) {
        if !self.acks.contains(&id) {
            self.acks.push(id);
        }
        if id >= self.expected && id < self.expected.saturating_add(AHEAD) {
            self.received.entry(id).or_insert((opcode, payload));
        }
    }

    /// The messages received in order, each once.
    pub fn take_in_order(&mut self) -> Vec<(u8, Vec<u8>)> {
        let mut out = Vec::new();
        while let Some(message) = self.received.remove(&self.expected) {
            out.push(message);
            self.expected += 1;
        }
        out
    }

    /// Acks owed, up to `most`.
    pub fn take_acks(&mut self, most: usize) -> Vec<u32> {
        let n = self.acks.len().min(most);
        self.acks.drain(..n).collect()
    }

    pub fn owes_acks(&self) -> bool {
        !self.acks.is_empty()
    }

    /// The messages to send now: ones not sent yet within the window, and ones whose wait ran out.
    pub fn due(&mut self, now: Instant) -> Vec<(u32, u8, Vec<u8>)> {
        let mut out = Vec::new();
        for o in self.out.iter_mut().take(WINDOW) {
            if o.due.is_none_or(|due| due <= now) {
                if o.due.is_some() {
                    o.wait = (o.wait * 2).min(MOST_RESEND);
                }
                o.due = Some(now + o.wait);
                out.push((o.id, o.opcode, o.payload.clone()));
            }
        }
        out
    }

    /// When a message is next due to be sent again.
    pub fn next_due(&self) -> Option<Instant> {
        self.out.iter().take(WINDOW).filter_map(|o| o.due).min()
    }

    /// Whether every message sent was acked.
    pub fn all_acked(&self) -> bool {
        self.out.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_sent_again_until_acked_waiting_longer_each_time() {
        let now = Instant::now();
        let mut r = Reliable::default();
        assert_eq!(r.queue(4, b"a".to_vec()), 0);
        assert_eq!(r.queue(4, b"b".to_vec()), 1);
        assert_eq!(r.due(now).len(), 2);
        assert!(r.due(now).is_empty(), "not again before its wait");
        assert_eq!(r.next_due(), Some(now + Duration::from_secs(2)));
        r.acked(&[0]);
        let again = r.due(now + Duration::from_secs(2));
        assert_eq!(again.iter().map(|m| m.0).collect::<Vec<_>>(), vec![1]);
        assert_eq!(r.next_due(), Some(now + Duration::from_secs(6)), "then four seconds");
        r.acked(&[1]);
        assert!(r.all_acked());
        assert_eq!(r.next_due(), None);
    }

    #[test]
    fn only_a_windows_worth_is_out_at_once() {
        let now = Instant::now();
        let mut r = Reliable::default();
        for i in 0..12 {
            r.queue(4, vec![i]);
        }
        assert_eq!(r.due(now).len(), 8);
        r.acked(&[0, 1, 2]);
        assert_eq!(r.due(now).iter().map(|m| m.0).collect::<Vec<_>>(), vec![8, 9, 10]);
    }

    #[test]
    fn messages_received_come_out_in_order_once_and_every_copy_is_acked() {
        let mut r = Reliable::default();
        r.received(1, 4, b"second".to_vec());
        assert!(r.take_in_order().is_empty(), "waits for the first");
        r.received(0, 8, b"first".to_vec());
        r.received(0, 8, b"first".to_vec());
        assert_eq!(r.take_in_order(), vec![(8, b"first".to_vec()), (4, b"second".to_vec())]);
        r.received(1, 4, b"second".to_vec());
        assert!(r.take_in_order().is_empty(), "a copy isn't handed on again");
        assert_eq!(r.take_acks(8), vec![1, 0], "but acked again");
        assert!(!r.owes_acks());
    }
}
