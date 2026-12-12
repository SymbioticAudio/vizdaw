//! Sending: the rings between the engine and WinMM's outputs.
//!
//! [`LaneIn`] is the engine's side, wait-free: `MidiOut::send` pushes
//! packets into an `rtrb` ring of [`MIDI_RING_CAPACITY`], a SysEx as
//! several, all or none. [`LaneOut`] is the sender thread's side: each
//! millisecond it sends what is due through a [`Wire`] (`midiOutShortMsg`
//! and `midiOutLongMsg` on Windows). WinMM has no schedule of its own, so a
//! message leaves when it is due, within the drain's millisecond.

use core_engine::backend::MidiOut;
use rtrb::{Consumer, Producer, RingBuffer};
use std::time::Duration;

/// Packets per output ring.
pub const MIDI_RING_CAPACITY: usize = 4096;
/// How long closing waits at most for what is due.
pub const CLOSE_WAIT: Duration = Duration::from_millis(500);
/// What a lane's SysEx buffer holds at first; it grows (on the sender's
/// thread) for a longer one.
const SYSEX_BYTES: usize = 1024;

/// Packet kinds: a short message of `len` bytes, or one 6-byte piece of a
/// SysEx with its place in it.
const KIND_SHORT: u8 = 0x20;
const KIND_SYSEX: u8 = 0x30;
const SYSEX_COMPLETE: u8 = 0;
const SYSEX_START: u8 = 1;
const SYSEX_CONTINUE: u8 = 2;
const SYSEX_END: u8 = 3;

/// One ring entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Packet {
    host_ns: u64,
    kind: u8,
    len: u8,
    data: [u8; 6],
}

impl Packet {
    fn bytes(&self) -> &[u8] {
        self.data.get(..usize::from(self.len)).unwrap_or(&[])
    }

    fn starts(&self) -> bool {
        matches!(self.kind & 0x0F, SYSEX_COMPLETE | SYSEX_START)
    }

    fn ends(&self) -> bool {
        matches!(self.kind & 0x0F, SYSEX_COMPLETE | SYSEX_END)
    }
}

/// What sends to one WinMM output.
pub trait Wire {
    /// Sends a short message packed as `midiOutShortMsg` takes it;
    /// `false`: refused (the device went, or an error).
    fn short(&mut self, msg: u32) -> bool;
    /// Sends a SysEx (or a piece of one), F0 to F7; `false`: refused.
    fn long(&mut self, bytes: &[u8]) -> bool;
}

/// A ring to one output: the engine's side and the sender's.
pub fn lane(capacity: usize) -> (LaneIn, LaneOut) {
    let (tx, rx) = RingBuffer::new(capacity);
    let out = LaneOut {
        rx,
        sysex: Vec::with_capacity(SYSEX_BYTES),
        dropped: 0,
    };
    (LaneIn { tx }, out)
}

/// The engine's side of a ring: wait-free.
pub struct LaneIn {
    tx: Producer<Packet>,
}

impl MidiOut for LaneIn {
    /// `false`: the ring is full (for a SysEx: has no room for all of it),
    /// and nothing was queued. Bytes that are no message (no status) are
    /// taken and never sent. // RT
    fn send(&mut self, host_time_ns: u64, msg: &[u8]) -> bool {
        match msg {
            [0xF0, rest @ ..] => {
                let payload = match rest {
                    [body @ .., 0xF7] => body,
                    body => body,
                };
                let n = payload.len().div_ceil(6).max(1);
                let Ok(chunk) = self.tx.write_chunk_uninit(n) else {
                    return false;
                };
                let mut pieces = payload.chunks(6);
                let packets = (0..n).map(|i| {
                    let piece = pieces.next().unwrap_or(&[]);
                    let status = match (n, i) {
                        (1, _) => SYSEX_COMPLETE,
                        (_, 0) => SYSEX_START,
                        (_, i) if i + 1 == n => SYSEX_END,
                        _ => SYSEX_CONTINUE,
                    };
                    let mut data = [0u8; 6];
                    for (d, s) in data.iter_mut().zip(piece) {
                        *d = *s & 0x7F;
                    }
                    Packet {
                        host_ns: host_time_ns,
                        kind: KIND_SYSEX | status,
                        len: piece.len() as u8,
                        data,
                    }
                });
                chunk.fill_from_iter(packets);
                true
            }
            [status, ..] if *status >= 0x80 => {
                let mut data = [0u8; 6];
                for (d, s) in data.iter_mut().zip(msg.iter().take(3)) {
                    *d = *s;
                }
                let p = Packet {
                    host_ns: host_time_ns,
                    kind: KIND_SHORT,
                    len: msg.len().min(3) as u8,
                    data,
                };
                self.tx.push(p).is_ok()
            }
            _ => true,
        }
    }
}

/// A short message as `midiOutShortMsg` takes it: status in the low byte,
/// then the data bytes. `None` for no status, a SysEx, or more than three
/// bytes.
pub fn pack_short(bytes: &[u8]) -> Option<u32> {
    match bytes {
        [status, ..] if *status < 0x80 || *status == 0xF0 || *status == 0xF7 => None,
        [_] | [_, _] | [_, _, _] => Some(
            bytes
                .iter()
                .rev()
                .fold(0u32, |dw, b| dw << 8 | u32::from(*b)),
        ),
        _ => None,
    }
}

/// The sender's side of a ring.
pub struct LaneOut {
    rx: Consumer<Packet>,
    /// One SysEx, gathered from its packets; allocated once.
    sysex: Vec<u8>,
    dropped: u64,
}

impl LaneOut {
    /// Sends, in order, every message due by `now_ns`; what is later waits
    /// behind the first one not due. A send the wire refuses is dropped and
    /// counted, and draining goes on. Returns how many it sent.
    pub fn drain(&mut self, now_ns: u64, wire: &mut dyn Wire) -> usize {
        let mut sent = 0;
        while let Ok(first) = self.rx.peek() {
            let first = *first;
            if first.host_ns > now_ns {
                break;
            }
            let ok = if first.kind == KIND_SHORT {
                let _ = self.rx.pop();
                match pack_short(first.bytes()) {
                    Some(dw) => wire.short(dw),
                    None => continue,
                }
            } else {
                match self.gather() {
                    Some(bytes) => wire.long(bytes),
                    None => continue,
                }
            };
            if ok {
                sent += 1;
            } else {
                self.dropped += 1;
            }
        }
        sent
    }

    /// Takes the SysEx at the front of the ring: its packets up to its end
    /// (all are there: they were pushed together), joined F0 to F7. `None`
    /// for a piece with no start, which is skipped.
    fn gather(&mut self) -> Option<&[u8]> {
        self.sysex.clear();
        let mut count = 0;
        if let Ok(chunk) = self.rx.read_chunk(self.rx.slots()) {
            let (a, b) = chunk.as_slices();
            for p in a.iter().chain(b) {
                if p.kind & 0xF0 != KIND_SYSEX || (count > 0 && p.starts()) {
                    break;
                }
                count += 1;
                if count == 1 && !p.starts() {
                    break;
                }
                if p.starts() {
                    self.sysex.push(0xF0);
                }
                self.sysex.extend_from_slice(p.bytes());
                if p.ends() {
                    break;
                }
            }
        }
        if let Ok(chunk) = self.rx.read_chunk(count.max(1)) {
            chunk.commit_all();
        }
        let whole = count > 0 && self.sysex.first() == Some(&0xF0);
        if !whole {
            return None;
        }
        self.sysex.push(0xF7);
        Some(&self.sysex)
    }

    /// All Notes Off (CC 123) and sustain off (CC 64 = 0) on the 16
    /// channels, straight away.
    pub fn silence(&mut self, wire: &mut dyn Wire) {
        for channel in 0..16u32 {
            for cc in [123u32, 64] {
                wire.short(0xB0 | channel | cc << 8);
            }
        }
    }

    /// How many messages the wire refused.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Whether nothing waits.
    pub fn is_empty(&self) -> bool {
        self.rx.is_empty()
    }
}

/// Sends what every lane of every output has due, `now_ns`.
pub fn drain_all<W: Wire>(outputs: &mut [(W, Vec<LaneOut>)], now_ns: u64) {
    for (wire, lanes) in outputs {
        for lane in lanes {
            lane.drain(now_ns, wire);
        }
    }
}

/// Before the outputs close: drains as things fall due until every lane is
/// empty, for at most [`CLOSE_WAIT`] (what is still ahead then is thrown
/// away); then All Notes Off and sustain off on every output.
pub fn shutdown<W: Wire>(
    outputs: &mut [(W, Vec<LaneOut>)],
    now: impl Fn() -> u64,
    mut sleep: impl FnMut(Duration),
) {
    let deadline = now().saturating_add(CLOSE_WAIT.as_nanos() as u64);
    loop {
        drain_all(outputs, now());
        let empty = outputs.iter().all(|(_, l)| l.iter().all(LaneOut::is_empty));
        if empty || now() >= deadline {
            break;
        }
        sleep(Duration::from_millis(1));
    }
    for (wire, lanes) in outputs {
        if let Some(lane) = lanes.first_mut() {
            lane.silence(wire);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_engine::backend::MidiOut;

    /// A wire that keeps what it sent, or refuses all of it.
    #[derive(Default)]
    struct Fake {
        refuse: bool,
        sent: Vec<Vec<u8>>,
    }

    impl Wire for Fake {
        fn short(&mut self, msg: u32) -> bool {
            if !self.refuse {
                let b = msg.to_le_bytes();
                self.sent.push(b[..3].to_vec());
            }
            !self.refuse
        }

        fn long(&mut self, bytes: &[u8]) -> bool {
            if !self.refuse {
                self.sent.push(bytes.to_vec());
            }
            !self.refuse
        }
    }

    #[test]
    fn due_messages_leave_in_order_and_later_ones_wait() {
        let (mut tx, mut rx) = lane(16);
        assert!(tx.send(10, &[0x90, 60, 100]));
        assert!(tx.send(20, &[0x80, 60, 0]));
        assert!(tx.send(30, &[0xB0, 1, 2]));
        let mut wire = Fake::default();
        assert_eq!(rx.drain(20, &mut wire), 2);
        assert_eq!(wire.sent, [vec![0x90, 60, 100], vec![0x80, 60, 0]]);
        assert_eq!(rx.drain(29, &mut wire), 0);
        assert_eq!(rx.drain(30, &mut wire), 1);
        assert_eq!(wire.sent[2], [0xB0, 1, 2]);
        assert_eq!(rx.dropped(), 0);
    }

    #[test]
    fn a_sysex_is_all_or_none() {
        let (mut tx, mut rx) = lane(2);
        let sysex: Vec<u8> = [0xF0].into_iter().chain([0x11; 18]).chain([0xF7]).collect();
        assert_eq!(sysex.len(), 20);
        assert!(!tx.send(0, &sysex), "three pieces, room for two");
        assert!(tx.send(0, &[0x90, 60, 100]));
        let mut wire = Fake::default();
        assert_eq!(rx.drain(0, &mut wire), 1);
        assert_eq!(wire.sent, [vec![0x90, 60, 100]]);
        // With room it goes whole, F0 to F7, in one long message.
        let (mut tx, mut rx) = lane(8);
        assert!(tx.send(0, &sysex));
        assert!(tx.send(0, &[0xF0, 0x7E, 0xF7]));
        let mut wire = Fake::default();
        assert_eq!(rx.drain(0, &mut wire), 2);
        assert_eq!(wire.sent, [sysex, vec![0xF0, 0x7E, 0xF7]]);
    }

    #[test]
    fn a_destination_that_fails_drops_and_the_lane_moves_on() {
        let (mut tx, mut rx) = lane(4);
        assert!(tx.send(0, &[0x90, 60, 100]));
        assert!(tx.send(0, &[0xF0, 1, 2, 3, 4, 5, 6, 7, 8, 0xF7]));
        assert!(tx.send(0, &[0x80, 60, 0]));
        assert!(!tx.send(0, &[0xB0, 1, 0]), "full");
        let mut unplugged = Fake {
            refuse: true,
            ..Fake::default()
        };
        assert_eq!(rx.drain(5, &mut unplugged), 0);
        assert_eq!(rx.dropped(), 3);
        // The ring is empty: the next push is taken.
        for _ in 0..4 {
            assert!(tx.send(6, &[0xB0, 1, 0]));
        }
        let mut back = Fake::default();
        assert_eq!(rx.drain(6, &mut back), 4);
        assert_eq!(rx.dropped(), 3);
    }

    #[test]
    fn silence_is_all_notes_off_and_sustain_off_on_every_channel() {
        let (_, mut rx) = lane(4);
        let mut wire = Fake::default();
        rx.silence(&mut wire);
        assert_eq!(wire.sent.len(), 32);
        for ch in 0..16u8 {
            assert!(wire.sent.contains(&vec![0xB0 | ch, 123, 0]), "{ch}");
            assert!(wire.sent.contains(&vec![0xB0 | ch, 64, 0]), "{ch}");
        }
    }

    #[test]
    fn short_messages_pack_little_end_first() {
        assert_eq!(pack_short(&[0x90, 0x3C, 0x40]), Some(0x0040_3C90));
        assert_eq!(pack_short(&[0xC0, 5]), Some(0x0000_05C0));
        assert_eq!(pack_short(&[0xF8]), Some(0xF8));
        assert_eq!(pack_short(&[0x40, 1]), None);
        assert_eq!(pack_short(&[]), None);
        assert_eq!(pack_short(&[0xF0, 1, 0xF7]), None);
        assert_eq!(pack_short(&[0x90, 1, 2, 3]), None);
    }

    #[test]
    fn data_bytes_alone_are_not_sent() {
        let (mut tx, mut rx) = lane(4);
        assert!(tx.send(0, &[0x40, 1]));
        assert!(tx.send(0, &[]));
        let mut wire = Fake::default();
        assert_eq!(rx.drain(0, &mut wire), 0);
        assert!(wire.sent.is_empty());
    }

    #[test]
    fn closing_waits_for_what_is_due_then_silences() {
        let (mut a, la) = lane(16);
        let (mut b, lb) = lane(16);
        assert!(a.send(100 * MS, &[0x90, 60, 100]));
        assert!(b.send(0, &[0x91, 62, 100]));
        // Far ahead: thrown away when the wait runs out.
        assert!(b.send(2_000 * MS, &[0x81, 62, 0]));
        let mut outs = vec![(Fake::default(), vec![la]), (Fake::default(), vec![lb])];
        let clock = std::cell::Cell::new(0u64);
        shutdown(
            &mut outs,
            || clock.get(),
            |d| clock.set(clock.get() + d.as_nanos() as u64),
        );
        let waited = clock.get();
        assert!((500 * MS..510 * MS).contains(&waited), "{waited}");
        for (wire, _) in &outs {
            assert_eq!(wire.sent.len(), 1 + 32, "{:?}", wire.sent);
            assert!(wire.sent[1..].iter().all(|m| m[0] & 0xF0 == 0xB0));
        }
        assert_eq!(outs[0].0.sent[0], [0x90, 60, 100]);
        assert_eq!(outs[1].0.sent[0], [0x91, 62, 100]);
    }

    #[test]
    fn closing_with_nothing_ahead_does_not_wait() {
        let (mut a, la) = lane(16);
        assert!(a.send(0, &[0x90, 60, 100]));
        let mut outs = vec![(Fake::default(), vec![la])];
        let clock = std::cell::Cell::new(0u64);
        shutdown(
            &mut outs,
            || clock.get(),
            |d| clock.set(clock.get() + d.as_nanos() as u64),
        );
        assert_eq!(clock.get(), 0);
        assert_eq!(outs[0].0.sent.len(), 33);
    }

    const MS: u64 = 1_000_000;
}
