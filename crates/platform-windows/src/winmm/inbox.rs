//! Receiving: what a WinMM input hands over, made into the messages the
//! listener's sink takes, and which sources the listener keeps open under
//! which keys.

use core_engine::backend::MidiPortInfo;
use core_engine::input::{Rematch, SourceKey, source_keys};

/// The longest SysEx (F0 to F7) gathered from a source: 64 KiB. Longer
/// ones are dropped and counted, as on the Mac and Linux.
pub const MAX_SOURCE_SYSEX: usize = 64 * 1024;

/// The bytes of a short message as `MIM_DATA` hands it over (status in the
/// low byte), and how many there are by its status. `None` for a data byte
/// where the status goes, or a SysEx status.
pub fn unpack_short(dw: u32) -> Option<([u8; 3], usize)> {
    let [status, a, b, _] = dw.to_le_bytes();
    let len = match status {
        0x00..=0x7F | 0xF0 | 0xF7 => return None,
        0xC0..=0xDF | 0xF1 | 0xF3 => 2,
        0x80..=0xEF | 0xF2 => 3,
        _ => 1,
    };
    Some(([status, a, b], len))
}

/// A message's host time: the input's start, `start_ns`, plus its stamp
/// in milliseconds since then; never later than `now_ns`, when it was read.
/// For a WinMM timestamp (a callback function's `dwParam2`); the listener's
/// `CALLBACK_THREAD` messages carry none and are stamped when read.
pub fn stamp_ns(start_ns: u64, ms: u32, now_ns: u64) -> u64 {
    start_ns
        .saturating_add(u64::from(ms) * 1_000_000)
        .min(now_ns)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Between messages.
    Idle,
    /// Gathering one.
    Open,
    /// One that was too long, until it ends or another begins.
    Discarding,
}

/// One source's SysEx, gathered from the buffers WinMM fills. Its buffer
/// is allocated once, at [`MAX_SOURCE_SYSEX`], and never grows.
#[derive(Debug)]
pub struct SysexBuf {
    buf: Vec<u8>,
    state: State,
    /// The last push handed a message on: the next one starts afresh.
    done: bool,
    dropped: u64,
}

impl SysexBuf {
    /// Empty, with its buffer.
    pub fn new() -> SysexBuf {
        SysexBuf {
            buf: Vec::with_capacity(MAX_SOURCE_SYSEX),
            state: State::Idle,
            done: false,
            dropped: 0,
        }
    }

    /// Adds what one buffer held; the whole message, F0 to F7, once it
    /// ends. A message longer than [`MAX_SOURCE_SYSEX`] is dropped and
    /// counted; bytes after an F7 in the same buffer are not looked at
    /// (WinMM hands one message per buffer).
    pub fn push(&mut self, chunk: &[u8]) -> Option<&[u8]> {
        if std::mem::take(&mut self.done) {
            self.buf.clear();
        }
        for &b in chunk {
            match b {
                0xF0 => {
                    // A new message: one that did not end is given up.
                    self.buf.clear();
                    self.buf.push(0xF0);
                    self.state = State::Open;
                }
                0xF7 => {
                    let open = self.state == State::Open;
                    self.state = State::Idle;
                    if open {
                        self.buf.push(0xF7);
                        self.done = true;
                        return Some(&self.buf);
                    }
                    self.buf.clear();
                }
                // Real-time messages may come inside a SysEx.
                0xF8..=0xFF => {}
                // Any other status ends it unfinished.
                0x80..=0xF6 => {
                    self.buf.clear();
                    self.state = State::Idle;
                }
                _ if self.state != State::Open => {}
                // The F7 still to come counts toward the bound.
                _ if self.buf.len() + 2 > MAX_SOURCE_SYSEX => {
                    self.buf.clear();
                    self.state = State::Discarding;
                    self.dropped += 1;
                }
                _ => self.buf.push(b),
            }
        }
        None
    }

    /// How many messages it dropped for their length.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Its buffer's size, which never changes.
    pub fn capacity(&self) -> usize {
        self.buf.capacity()
    }
}

impl Default for SysexBuf {
    fn default() -> SysexBuf {
        SysexBuf::new()
    }
}

/// A source as the listener knows it: by its name, because WinMM's device
/// numbers shift when a device goes, and which of the sources with that
/// name it is (0: the first).
pub type SourceId = (String, usize);

/// The ids of the sources `present`, in their order.
pub fn source_ids(present: &[MidiPortInfo]) -> Vec<SourceId> {
    let mut ids: Vec<SourceId> = Vec::with_capacity(present.len());
    for p in present {
        let nth = ids.iter().filter(|(n, _)| *n == p.name).count();
        ids.push((p.name.clone(), nth));
    }
    ids
}

/// What a reconnect does, from the sources present and those connected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rekeyed {
    /// The present sources' ids, in their order.
    pub ids: Vec<SourceId>,
    /// Their keys ([`source_keys`]).
    pub keys: Vec<SourceKey>,
    /// What the look found; `added` is the caller's.
    pub found: Rematch,
    /// The present sources to open (new), by index into `ids`.
    pub open: Vec<usize>,
    /// The connected sources to close (gone), by index into `connected`.
    pub close: Vec<usize>,
}

impl Rekeyed {
    /// The sources connected once every open has worked: those kept and
    /// those opened, in the present order, under their keys.
    pub fn connected(&self) -> Vec<(SourceId, SourceKey)> {
        self.ids
            .iter()
            .cloned()
            .zip(self.keys.iter().copied())
            .collect()
    }
}

/// Matches the sources `present` with those `connected`: a source present
/// under an id connected stays open and takes its new key (with `keep`,
/// its old one where the new lacks its short name: [`source_keys`]); one
/// not connected opens; one connected and not present closes.
pub fn rekey(present: &[MidiPortInfo], connected: &[(SourceId, SourceKey)], keep: bool) -> Rekeyed {
    let ids = source_ids(present);
    let (keys, found) = source_keys(&ids, present, connected, keep);
    let open = (ids.iter().enumerate())
        .filter(|(_, id)| !connected.iter().any(|(c, _)| c == *id))
        .map(|(i, _)| i)
        .collect();
    let close = (connected.iter().enumerate())
        .filter(|(_, (c, _))| !ids.contains(c))
        .map(|(i, _)| i)
        .collect();
    Rekeyed {
        ids,
        keys,
        found,
        open,
        close,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::winmm::names::port_info;
    use core_engine::input::{SourceKey, port_key};

    #[test]
    fn short_messages_unpack_by_status() {
        assert_eq!(unpack_short(0x0040_3C90), Some(([0x90, 0x3C, 0x40], 3)));
        assert_eq!(unpack_short(0x0000_05C0).map(|m| m.1), Some(2));
        assert_eq!(unpack_short(0x0000_00F8).map(|m| m.1), Some(1));
        assert_eq!(unpack_short(0x0000_0040), None);
        assert_eq!(unpack_short(0x0000_00F0), None);
        assert_eq!(unpack_short(0x0000_05F3).map(|m| m.1), Some(2));
        assert_eq!(unpack_short(0x0001_02F2).map(|m| m.1), Some(3));
        assert_eq!(stamp_ns(1_000, 2, 10_000_000), 2_001_000);
        assert_eq!(stamp_ns(1_000, 50, 10_000_000), 10_000_000);
    }

    #[test]
    fn a_sysex_in_pieces_is_one_message() {
        let mut s = SysexBuf::new();
        assert_eq!(s.push(&[0xF0, 1, 2]), None);
        assert_eq!(s.push(&[3]), None);
        assert_eq!(s.push(&[4, 0xF7]), Some(&[0xF0, 1, 2, 3, 4, 0xF7][..]));
        assert_eq!(s.push(&[0xF0, 9, 0xF7]), Some(&[0xF0, 9, 0xF7][..]));
        // Pieces with no start are no message.
        assert_eq!(s.push(&[5, 0xF7]), None);
        assert_eq!(s.dropped(), 0);
    }

    #[test]
    fn sysex_longer_than_the_limit_is_dropped_and_counted() {
        let mut s = SysexBuf::new();
        let cap = s.capacity();
        assert!(cap >= MAX_SOURCE_SYSEX);
        let body = vec![0x11u8; 1024];
        assert_eq!(s.push(&[0xF0]), None);
        for _ in 0..MAX_SOURCE_SYSEX / 1024 {
            assert_eq!(s.push(&body), None);
        }
        assert_eq!(s.push(&[0xF7]), None);
        assert_eq!(s.dropped(), 1);
        // It never grew, and the next message arrives.
        assert_eq!(s.capacity(), cap);
        assert_eq!(s.push(&[0xF0, 1, 0xF7]), Some(&[0xF0, 1, 0xF7][..]));
        // The longest that fits, F0 and F7 counted.
        let mut most = vec![0xF0];
        most.extend(std::iter::repeat_n(0x22, MAX_SOURCE_SYSEX - 2));
        most.push(0xF7);
        assert_eq!(s.push(&most).map(<[u8]>::len), Some(MAX_SOURCE_SYSEX));
        assert_eq!(s.dropped(), 1);
    }

    fn infos(names: &[&str]) -> Vec<core_engine::backend::MidiPortInfo> {
        names.iter().map(|n| port_info(n)).collect()
    }

    /// WinMM device numbers shift when a device goes, so sources go by
    /// name. "Keys" goes, and comes back as "2- Keys" (another "Keys" took
    /// the name meanwhile): a lane saved with "Keys" hears it under its
    /// short name. When the other comes next to it, `keep` leaves it its
    /// key while a pass runs.
    #[test]
    fn a_returning_source_keeps_its_key() {
        let keys = port_key("Keys");
        let first = rekey(&infos(&["Keys"]), &[], false);
        let connected: Vec<(SourceId, SourceKey)> = first.connected();
        assert_eq!(connected[0].1.port, keys);
        // Gone.
        let gone = rekey(&infos(&[]), &connected, true);
        assert_eq!((gone.found.gone, gone.close.len()), (1, 1));
        let connected = gone.connected();
        assert!(connected.is_empty());
        // Back as "2- Keys": its short name is its own, and a lane saved
        // with "Keys" hears it.
        let back = rekey(&infos(&["2- Keys"]), &connected, true);
        assert_eq!(back.open, [0]);
        let connected = back.connected();
        let key = connected[0].1;
        assert!(key.is(keys));
        // A new "Keys" next to it: under `keep` it stays under its key.
        let both = infos(&["Keys", "2- Keys"]);
        let kept = rekey(&both, &connected, true);
        assert!(kept.found.kept);
        assert_eq!(kept.open, [0], "only the new one opens");
        assert!(kept.close.is_empty());
        assert_eq!(kept.keys[1], key);
        assert_eq!(kept.keys[0].port, keys);
        // Without `keep`, it is matched again: "Keys" is the new one's.
        let again = rekey(&both, &connected, false);
        assert!(!again.found.kept);
        assert!(!again.keys[1].is(keys));
        assert!(again.keys[0].is(keys));
        assert_eq!(again.open, [0]);
    }

    /// Two devices with one name are told apart by their order.
    #[test]
    fn identical_names_are_two_sources() {
        let r = rekey(&infos(&["Pad", "Pad"]), &[], false);
        assert_eq!(r.ids, [("Pad".to_string(), 0), ("Pad".to_string(), 1)]);
        assert_eq!(r.open, [0, 1]);
        let connected = r.connected();
        let one = rekey(&infos(&["Pad"]), &connected, false);
        assert_eq!(one.close, [1]);
        assert!(one.open.is_empty());
        assert_eq!(one.found.gone, 1);
    }
}
