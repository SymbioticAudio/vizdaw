//! Sending: VizDAW's virtual source and the destinations it plays.
//!
//! `MidiOut::send` is wait-free: it pushes packets into an `rtrb` ring of
//! [`MIDI_RING_CAPACITY`], a SysEx as several, all or none. The sender's
//! thread drains every ring each millisecond ([`Lanes::drain`]) through
//! the client's queue: everything goes through the queue, at an absolute
//! real time, so that the kernel keeps the order (preflight F5). A
//! destination is subscribed to, one output port of ours each, and
//! subscribed again when it comes back ([`Lanes::keep_subscribed`]).

use crate::seq::api::{Addr, PortKind, SendError, SeqApi};
use crate::seq::event::{SeqEvent, destinations, from_bytes, listed, port_info};
use core_engine::BackendError;
use core_engine::backend::{MidiOut, MidiPortInfo};
use core_engine::ports::match_port;
use rtrb::{Consumer, Producer, RingBuffer};
use std::time::Duration;

/// Packets per output ring.
pub const MIDI_RING_CAPACITY: usize = 4096;
/// The longest SysEx event sent: a message is joined into events of at
/// most this many bytes (preflight F6).
pub const SYSEX_EVENT_BYTES: usize = 256;
/// How long closing waits at most for the last event scheduled: closing
/// the client throws its queue away.
pub const CLOSE_WAIT: Duration = Duration::from_millis(500);
/// How often the destinations' subscriptions are looked at, ns.
const RESUBSCRIBE_NS: u64 = 1_000_000_000;
/// More than one tick of the queue's timer, ns: an event stamped now has
/// gone by then.
const TICK_NS: u64 = 2_000_000;
/// How long the silence may take, past the wait: each of its events is
/// tried again until it is taken or this has passed.
const SILENCE_WAIT_NS: u64 = 100_000_000;
const MS: Duration = Duration::from_millis(1);

/// Packet kinds: a short message of `len` bytes, or one 6-byte piece of a
/// SysEx with its status.
const KIND_SHORT: u8 = 0x20;
const KIND_SYSEX: u8 = 0x30;
const SYSEX_COMPLETE: u8 = 0;
const SYSEX_START: u8 = 1;
const SYSEX_CONTINUE: u8 = 2;
const SYSEX_END: u8 = 3;
/// SysEx packets in one event: their bytes, F0 and F7 fit
/// [`SYSEX_EVENT_BYTES`].
const PACKETS_PER_EVENT: usize = (SYSEX_EVENT_BYTES - 2) / 6;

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

/// The wait-free side of an output.
pub struct RingMidiOut {
    tx: Producer<Packet>,
}

impl MidiOut for RingMidiOut {
    /// `false`: the ring is full (for a SysEx: has no room for all of it),
    /// and nothing was queued. // RT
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

/// What one port of ours has sent, whichever ring it came from.
#[derive(Debug, Default, Clone, Copy)]
struct Sent {
    /// The last event: its host time (now, when it was past) and its queue
    /// time. Kept per port, so that two tracks playing one synth keep the
    /// drain's order for equal stamps.
    last: Option<(u64, u64)>,
    /// The latest queue time of any event.
    latest_at: u64,
}

/// One ring, and the output (an index into [`Lanes`]' outputs) it goes
/// out of.
struct Lane {
    rx: Consumer<Packet>,
    out: usize,
}

impl Lane {
    /// Sends what the ring holds, in order, from our port `own` until the
    /// client's pool is full.
    fn drain(
        &mut self,
        seq: &mut (impl SeqApi + ?Sized),
        own: i32,
        sent: &mut Sent,
        now: u64,
        queue_now: u64,
    ) {
        while let Ok(first) = self.rx.peek() {
            let first = *first;
            let (event, count) = if first.kind == KIND_SHORT {
                match from_bytes(first.bytes()) {
                    Some(e) => (e, 1),
                    None => {
                        let _ = self.rx.pop();
                        continue;
                    }
                }
            } else {
                self.sysex_event()
            };
            // A past stamp goes at the queue's now, through the queue too;
            // an event no earlier than the last one sent is never put
            // before it, however the two clocks were read (F5).
            let host = first.host_ns.max(now);
            let mut at = queue_now.saturating_add(host - now);
            if let Some((last_host, last_at)) = sent.last
                && host >= last_host
            {
                at = at.max(last_at);
            }
            match seq.send(own, at, &event) {
                Ok(()) => {
                    sent.last = Some((host, at));
                    sent.latest_at = sent.latest_at.max(at);
                }
                Err(SendError::Again) => return,
                Err(SendError::Failed(_)) => {}
            }
            if let Ok(chunk) = self.rx.read_chunk(count) {
                chunk.commit_all();
            }
        }
    }

    /// The SysEx event that the packets at the front of the ring make, and
    /// how many they are: up to the message's end, at most
    /// [`SYSEX_EVENT_BYTES`].
    fn sysex_event(&mut self) -> (SeqEvent, usize) {
        let n = self.rx.slots().min(PACKETS_PER_EVENT);
        let mut bytes = Vec::with_capacity(SYSEX_EVENT_BYTES);
        let mut count = 0;
        if let Ok(chunk) = self.rx.read_chunk(n) {
            let (a, b) = chunk.as_slices();
            for p in a.iter().chain(b) {
                if p.kind & 0xF0 != KIND_SYSEX || (count > 0 && p.starts()) {
                    break;
                }
                if p.starts() {
                    bytes.push(0xF0);
                }
                bytes.extend_from_slice(p.bytes());
                count += 1;
                if p.ends() {
                    bytes.push(0xF7);
                    break;
                }
            }
        }
        (SeqEvent::Sysex(bytes), count.max(1))
    }
}

/// A port of ours that sends: the virtual source, or the output to one
/// destination.
struct Output {
    own: i32,
    /// The virtual source's name.
    name: String,
    /// The destination it is subscribed to.
    to: Option<(Addr, MidiPortInfo)>,
    sent: Sent,
}

/// Every output and every ring of one client: what its sender's thread
/// drains.
#[derive(Default)]
pub struct Lanes {
    outputs: Vec<Output>,
    lanes: Vec<Lane>,
    /// When the subscriptions were last looked at.
    checked_ns: Option<u64>,
}

impl Lanes {
    /// No output yet.
    pub fn new() -> Lanes {
        Lanes::default()
    }

    fn add_lane(&mut self, out: usize) -> RingMidiOut {
        let (tx, rx) = RingBuffer::new(MIDI_RING_CAPACITY);
        self.lanes.push(Lane { rx, out });
        RingMidiOut { tx }
    }

    /// The index of the output that `found` picks, made with `make` when
    /// there is none.
    fn output(
        &mut self,
        found: impl Fn(&Output) -> bool,
        make: impl FnOnce() -> Result<Output, BackendError>,
    ) -> Result<usize, BackendError> {
        if let Some(i) = self.outputs.iter().position(found) {
            return Ok(i);
        }
        self.outputs.push(make()?);
        Ok(self.outputs.len() - 1)
    }

    /// A ring to VizDAW's virtual source `name`, made on first use.
    pub fn open_virtual_source(
        &mut self,
        seq: &mut (impl SeqApi + ?Sized),
        name: &str,
    ) -> Result<RingMidiOut, BackendError> {
        let out = self.output(
            |o| o.to.is_none() && o.name == name,
            || {
                Ok(Output {
                    own: seq.make_port(name, PortKind::VirtualSource)?,
                    name: name.to_string(),
                    to: None,
                    sent: Sent::default(),
                })
            },
        )?;
        Ok(self.add_lane(out))
    }

    /// A ring to the destination that `port`'s name means
    /// ([`match_port`]; of several with that full name, the first),
    /// through the one output port of ours that is subscribed to it.
    /// `own`: VizDAW's own clients, which are no destinations.
    pub fn open_destination(
        &mut self,
        seq: &mut (impl SeqApi + ?Sized),
        port: &MidiPortInfo,
        own: &[i32],
    ) -> Result<RingMidiOut, BackendError> {
        let all = destinations(&seq.ports(), own);
        let infos: Vec<MidiPortInfo> = all.iter().map(|(_, p)| p.clone()).collect();
        let index = match_port(&port.name, &infos).index();
        let to = index
            .and_then(|i| all.get(i))
            .ok_or(BackendError::NoDevice)?;
        let out = self.output(
            |o| o.to.as_ref() == Some(to),
            || {
                Ok(Output {
                    own: seq.make_port("VizDAW Output", PortKind::Output)?,
                    name: String::new(),
                    to: Some(to.clone()),
                    sent: Sent::default(),
                })
            },
        )?;
        let own = self.outputs.get(out).map_or(0, |o| o.own);
        // A hardware port drops what it gets while nobody is subscribed.
        seq.connect_to(own, to.0)?;
        Ok(self.add_lane(out))
    }

    /// Sends what every ring holds, through the client's queue. A ring
    /// whose port answers `Again` keeps its packet at the front until the
    /// next drain; the others go on. Reads the queue's time once. `now_ns`:
    /// the host time now.
    pub fn drain(&mut self, seq: &mut (impl SeqApi + ?Sized), now_ns: u64) {
        let queue_now = seq.queue_ns();
        for lane in &mut self.lanes {
            if let Some(o) = self.outputs.get_mut(lane.out) {
                lane.drain(seq, o.own, &mut o.sent, now_ns, queue_now);
            }
        }
    }

    /// Subscribes again to each destination that is there under its name
    /// but has lost its subscription (unplugged and plugged in again under
    /// the same address: the kernel ended it). At most once a second.
    pub fn keep_subscribed(&mut self, seq: &mut (impl SeqApi + ?Sized), now_ns: u64, own: &[i32]) {
        if self
            .checked_ns
            .is_some_and(|t| now_ns < t.saturating_add(RESUBSCRIBE_NS))
        {
            return;
        }
        self.checked_ns = Some(now_ns);
        let ports = seq.ports();
        for out in &self.outputs {
            let Some((addr, info)) = &out.to else {
                continue;
            };
            let back = ports
                .iter()
                .any(|p| p.addr() == *addr && listed(p, own, false) && port_info(p) == *info);
            if back
                && let Ok(subscribed) = seq.subscribed_to(out.own)
                && !subscribed.contains(addr)
            {
                let _ = seq.connect_to(out.own, *addr);
            }
        }
    }

    /// Before the client closes: drains, waits for the last event scheduled
    /// (at most [`CLOSE_WAIT`]). What is still ahead then is removed from
    /// the queue (a note-on in it would sound after the silence, and its
    /// note-off would go with the queue at the close). Then All Notes Off
    /// and sustain off on the 16 channels of every output, each tried again
    /// while the pool is full, and a wait until the queue has played them.
    pub fn shutdown(
        &mut self,
        seq: &mut (impl SeqApi + ?Sized),
        now: impl Fn() -> u64,
        mut sleep: impl FnMut(Duration),
    ) {
        let deadline = now().saturating_add(CLOSE_WAIT.as_nanos() as u64);
        loop {
            self.drain(seq, now());
            if self.lanes.iter().all(|l| l.rx.is_empty()) || now() >= deadline {
                break;
            }
            sleep(MS);
        }
        let last = self.outputs.iter().map(|o| o.sent.latest_at).max();
        let last = last.unwrap_or(0);
        while seq.queue_ns() < last && now() < deadline {
            sleep(MS);
        }
        if seq.queue_ns() < last {
            seq.drop_output();
        }
        let at = seq.queue_ns();
        let until = now().saturating_add(SILENCE_WAIT_NS);
        let mut owns: Vec<i32> = self.outputs.iter().map(|o| o.own).collect();
        owns.dedup();
        for own in owns {
            for channel in 0..16u8 {
                for (param, value) in [(123, 0), (64, 0)] {
                    let e = SeqEvent::Short {
                        kind: crate::seq::event::kind::CONTROLLER,
                        channel,
                        param,
                        value,
                    };
                    while seq.send(own, at, &e) == Err(SendError::Again) && now() < until {
                        sleep(MS);
                    }
                }
            }
        }
        while seq.queue_ns() <= at.saturating_add(TICK_NS) && now() < until {
            sleep(MS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seq::api::fake::FakeSeq;
    use core_engine::backend::{MidiOut, MidiPortInfo};

    const MS: u64 = 1_000_000;

    fn named(name: &str) -> MidiPortInfo {
        MidiPortInfo {
            name: name.into(),
            short: String::new(),
            unique_id: None,
        }
    }

    fn note(kind: u8, pitch: u32) -> SeqEvent {
        SeqEvent::Short {
            kind,
            channel: 0,
            param: pitch,
            value: if kind == 6 { 100 } else { 0 },
        }
    }

    /// A sequencer with a synth at 20:0, the virtual source and an output
    /// to the synth.
    fn setup() -> (FakeSeq, Lanes, RingMidiOut, RingMidiOut) {
        let mut seq = FakeSeq::new();
        seq.plug(20, 0, ("Synth", "Synth Port 0"), "w");
        let mut lanes = Lanes::new();
        let a = lanes.open_virtual_source(&mut seq, "VizDAW Out").unwrap();
        let b = lanes
            .open_destination(&mut seq, &named("Synth Port 0"), &[])
            .unwrap();
        (seq, lanes, a, b)
    }

    #[test]
    fn a_stamp_is_scheduled_on_the_queue() {
        let (mut seq, mut lanes, mut a, _) = setup();
        let now = seq.clock.now();
        assert!(a.send(now + 20 * MS, &[0x90, 60, 100]));
        assert!(a.send(now - 5 * MS, &[0x80, 60, 0]));
        assert!(a.send(0, &[0x90, 61, 100]));
        lanes.drain(&mut seq, now);
        let q = seq.queue_at(now);
        // Ahead by as much as the stamp is; what is past, at the queue's
        // now, but no earlier than what was sent before it.
        assert_eq!(
            seq.sent_from(0),
            [
                (q + 20 * MS, note(6, 60)),
                (q, note(7, 60)),
                (q, note(6, 61))
            ]
        );
    }

    #[test]
    fn a_busy_port_keeps_its_order_and_loses_nothing() {
        let (mut seq, mut lanes, mut a, mut b) = setup();
        seq.busy.push((0, 10));
        let start = seq.clock.now();
        assert!(a.send(start + 5 * MS, &[0x90, 60, 100]));
        assert!(a.send(start + 5 * MS, &[0x80, 60, 0]));
        for i in 0..10u8 {
            let now = seq.clock.now();
            assert!(b.send(now, &[0xB0, 1, i]));
            lanes.drain(&mut seq, now);
            assert!(seq.sent_from(0).is_empty(), "drain {i}");
            // The other ring is not held up.
            let got = seq.sent_from(1);
            assert_eq!(got.len(), usize::from(i) + 1, "drain {i}");
            assert_eq!(got.last().map(|(at, _)| *at), Some(seq.queue_at(now)));
            seq.clock.advance(MS);
        }
        let now = seq.clock.now();
        lanes.drain(&mut seq, now);
        let got = seq.sent_from(0);
        assert_eq!(
            got.iter().map(|(_, e)| e.clone()).collect::<Vec<_>>(),
            [note(6, 60), note(7, 60)]
        );
        assert!(got[0].0 <= got[1].0, "{got:?}");
    }

    #[test]
    fn equal_stamps_keep_their_order_across_drains() {
        let (mut seq, mut lanes, mut a, _) = setup();
        let now = seq.clock.now();
        assert!(a.send(now + 10 * MS, &[0x90, 60, 100]));
        lanes.drain(&mut seq, now);
        // The queue reads a little behind at the next drain.
        seq.skew = -300_000;
        seq.clock.advance(MS / 2);
        assert!(a.send(now + 10 * MS, &[0x80, 60, 0]));
        let now = seq.clock.now();
        lanes.drain(&mut seq, now);
        let got = seq.sent_from(0);
        assert_eq!(got.len(), 2);
        assert!(got[0].0 <= got[1].0, "{got:?}");
    }

    #[test]
    fn a_late_message_does_not_pass_a_due_one() {
        let (mut seq, mut lanes, mut a, _) = setup();
        let t = seq.clock.now();
        assert!(a.send(t + MS, &[0x90, 60, 100]));
        lanes.drain(&mut seq, t);
        // The note-on is due, maybe still in the queue until its next
        // tick; the note-off comes late, and the queue reads behind.
        seq.clock.set(t + 2 * MS);
        seq.skew = -1_500_000;
        assert!(a.send(t + 3 * MS / 2, &[0x80, 60, 0]));
        lanes.drain(&mut seq, t + 2 * MS);
        let got = seq.sent_from(0);
        assert_eq!(got.len(), 2);
        assert_eq!(got[1].1, note(7, 60));
        assert!(got[0].0 <= got[1].0, "{got:?}");
    }

    #[test]
    fn a_full_ring_refuses_and_says_so() {
        let (mut seq, mut lanes, mut a, _) = setup();
        let now = seq.clock.now();
        for i in 0..MIDI_RING_CAPACITY {
            assert!(a.send(now, &[0xB0, 1, (i % 128) as u8]), "message {i}");
        }
        assert!(!a.send(now, &[0x80, 60, 0]));
        lanes.drain(&mut seq, now);
        assert_eq!(seq.sent_from(0).len(), MIDI_RING_CAPACITY);
        // A SysEx goes whole or not at all: ten packets where nine fit.
        for _ in 0..MIDI_RING_CAPACITY - 9 {
            assert!(a.send(now, &[0xB0, 1, 0]));
        }
        let sysex: Vec<u8> = [0xF0].into_iter().chain([0x11; 60]).chain([0xF7]).collect();
        assert!(!a.send(now, &sysex));
        lanes.drain(&mut seq, now);
        let got = seq.sent_from(0);
        assert_eq!(got.len(), 2 * MIDI_RING_CAPACITY - 9);
        assert!(got.iter().all(|(_, e)| matches!(e, SeqEvent::Short { .. })));
        assert!(a.send(now, &sysex));
        lanes.drain(&mut seq, now);
        assert_eq!(seq.sent_from(0).last().unwrap().1, SeqEvent::Sysex(sysex));
    }

    #[test]
    fn a_long_sysex_goes_in_pieces_of_256_bytes_at_most() {
        let (mut seq, mut lanes, mut a, _) = setup();
        let now = seq.clock.now();
        let sysex: Vec<u8> = [0xF0]
            .into_iter()
            .chain((0..1000).map(|i| (i % 128) as u8))
            .chain([0xF7])
            .collect();
        assert!(a.send(now + MS, &sysex));
        lanes.drain(&mut seq, now);
        let got = seq.sent_from(0);
        assert!(got.len() >= 4, "{}", got.len());
        let mut joined = Vec::new();
        for (at, e) in &got {
            let SeqEvent::Sysex(b) = e else {
                panic!("{e:?}")
            };
            assert!(b.len() <= 256, "{}", b.len());
            assert_eq!(*at, seq.queue_at(now + MS));
            joined.extend_from_slice(b);
        }
        assert_eq!(joined, sysex);
    }

    #[test]
    fn closing_waits_for_the_last_event_then_silences() {
        let (mut seq, mut lanes, mut a, mut b) = setup();
        let start = seq.clock.now();
        assert!(a.send(start + 100 * MS, &[0x90, 60, 100]));
        assert!(b.send(start, &[0x91, 62, 100]));
        seq.busy.push((1, 3));
        let clock = seq.clock.clone();
        lanes.shutdown(
            &mut seq,
            || clock.now(),
            |d| clock.advance(d.as_nanos() as u64),
        );
        let last = seq.queue_at(start + 100 * MS);
        for own in [0, 1] {
            let got = seq.sent_from(own);
            assert_eq!(got.len(), 1 + 32, "port {own}: {got:?}");
            let mut silence: Vec<(u8, u32, i32)> = Vec::new();
            for (at, e) in &got[1..] {
                assert!(*at >= last, "port {own}: {at} before {last}");
                let SeqEvent::Short {
                    kind: 10,
                    channel,
                    param,
                    value,
                } = e
                else {
                    panic!("{e:?}")
                };
                silence.push((*channel, *param, *value));
            }
            for ch in 0..16u8 {
                assert!(silence.contains(&(ch, 123, 0)), "all notes off {ch}");
                assert!(silence.contains(&(ch, 64, 0)), "sustain off {ch}");
            }
            // The client closes only after the queue has played them.
            let latest = got.iter().map(|(at, _)| *at).max().unwrap();
            assert!(seq.queue_ns() > latest, "port {own}");
        }
        assert!(clock.now() - start < 200 * MS, "{}", clock.now() - start);
    }

    /// Each of our ports `owns` got All Notes Off and sustain off on the 16
    /// channels at one time, and nothing else of ours is left in the queue
    /// at or after it.
    fn silenced(seq: &FakeSeq, owns: &[i32]) {
        for &own in owns {
            let silence = |e: &SeqEvent| {
                matches!(
                    e,
                    SeqEvent::Short {
                        kind: 10,
                        param: 123 | 64,
                        value: 0,
                        ..
                    }
                )
            };
            let got = seq.sent_from(own);
            let ats: Vec<u64> = got
                .iter()
                .filter(|(_, e)| silence(e))
                .map(|(at, _)| *at)
                .collect();
            assert_eq!(ats.len(), 32, "port {own}: {got:?}");
            let at = ats[0];
            assert!(ats.iter().all(|a| *a == at), "port {own}: {ats:?}");
            for ch in 0..16u8 {
                for param in [123, 64] {
                    let e = SeqEvent::Short {
                        kind: 10,
                        channel: ch,
                        param,
                        value: 0,
                    };
                    assert!(got.contains(&(at, e)), "port {own}: {ch} {param}");
                }
            }
            let left: Vec<_> = got
                .iter()
                .filter(|(t, e)| !silence(e) && *t >= at)
                .collect();
            assert!(
                left.is_empty(),
                "port {own}: left after the silence: {left:?}"
            );
        }
    }

    #[test]
    fn closing_waits_half_a_second_at_most() {
        let (mut seq, mut lanes, mut a, _) = setup();
        let start = seq.clock.now();
        assert!(a.send(start + 2_000 * MS, &[0x90, 60, 100]));
        lanes.drain(&mut seq, start);
        // The pool answers `Again` from now on, the wait included.
        seq.busy = vec![(0, usize::MAX), (1, usize::MAX)];
        let clock = seq.clock.clone();
        lanes.shutdown(
            &mut seq,
            || clock.now(),
            |d| clock.advance(d.as_nanos() as u64),
        );
        let waited = clock.now() - start;
        assert!((500 * MS..550 * MS).contains(&waited), "{waited}");
        // The note still ahead is taken out of the queue, not played after
        // the silence.
        assert_eq!(seq.dropped.len(), 1);
        silenced(&seq, &[0, 1]);
        assert!(
            seq.sent_from(0)
                .iter()
                .all(|(at, _)| *at < seq.queue_at(start + 600 * MS))
        );
    }

    #[test]
    fn closing_while_the_rings_are_fed_leaves_nothing_after_the_silence() {
        let (mut seq, mut lanes, mut a, mut b) = setup();
        let start = seq.clock.now();
        // The synth's port answers `Again` throughout: its ring never
        // empties, and the wait runs out.
        seq.busy.push((1, usize::MAX));
        assert!(b.send(start, &[0x91, 62, 100]));
        let (now, fed) = (seq.clock.clone(), seq.clock.clone());
        // The engine goes on playing 50 ms ahead while closing waits.
        let sleep = move |d: Duration| {
            fed.advance(d.as_nanos() as u64);
            let t = fed.now();
            a.send(t + 50 * MS, &[0x90, 60, 100]);
            a.send(t + 60 * MS, &[0x80, 60, 0]);
        };
        lanes.shutdown(&mut seq, || now.now(), sleep);
        assert!(!seq.dropped.is_empty());
        silenced(&seq, &[0, 1]);
        let waited = now.now() - start;
        assert!(waited < 550 * MS, "{waited}");
    }

    #[test]
    fn the_silence_waits_for_a_full_pool() {
        let (mut seq, mut lanes, mut a, _) = setup();
        let start = seq.clock.now();
        assert!(a.send(start, &[0x90, 60, 100]));
        lanes.drain(&mut seq, start);
        seq.clock.advance(10 * MS);
        // Nothing ahead to remove, but the pool is full for a while.
        seq.busy = vec![(0, 5), (1, 5)];
        let clock = seq.clock.clone();
        lanes.shutdown(
            &mut seq,
            || clock.now(),
            |d| clock.advance(d.as_nanos() as u64),
        );
        assert!(seq.dropped.is_empty());
        silenced(&seq, &[0, 1]);
    }

    #[test]
    fn two_tracks_to_one_synth_keep_their_order() {
        let mut seq = FakeSeq::new();
        seq.plug(20, 0, ("Synth", "Synth Port 0"), "w");
        let mut lanes = Lanes::new();
        let info = named("Synth Port 0");
        let mut one = lanes.open_destination(&mut seq, &info, &[]).unwrap();
        let mut two = lanes.open_destination(&mut seq, &info, &[]).unwrap();
        let now = seq.clock.now();
        // One track lets a note go and the other plays it, at one time,
        // in two drains; the queue reads a little behind at the second.
        assert!(one.send(now + 10 * MS, &[0x80, 60, 0]));
        lanes.drain(&mut seq, now);
        seq.skew = -300_000;
        seq.clock.advance(MS / 2);
        assert!(two.send(now + 10 * MS, &[0x90, 60, 100]));
        let now = seq.clock.now();
        lanes.drain(&mut seq, now);
        let got = seq.sent_from(0);
        assert_eq!(got.len(), 2);
        assert_eq!((&got[0].1, &got[1].1), (&note(7, 60), &note(6, 60)));
        assert!(got[0].0 <= got[1].0, "{got:?}");
    }

    #[test]
    fn a_destination_goes_by_its_full_name_and_has_one_port_of_ours() {
        let mut seq = FakeSeq::new();
        seq.plug(20, 0, ("Keyboard", "Keyboard MIDI 1"), "rw");
        seq.plug(24, 0, ("Keyboard", "Keyboard MIDI 1"), "rw");
        let mut lanes = Lanes::new();
        let info = named("Keyboard MIDI 1");
        let _one = lanes.open_destination(&mut seq, &info, &[]).unwrap();
        let _two = lanes.open_destination(&mut seq, &info, &[]).unwrap();
        // The first of the two, subscribed once, through one port.
        assert_eq!(seq.to, [(0, (20, 0))]);
        assert_eq!(seq.ports.iter().filter(|p| p.client == 128).count(), 1);
        assert_eq!(
            lanes
                .open_destination(&mut seq, &named("Nothing"), &[])
                .err(),
            Some(BackendError::NoDevice)
        );
        // Ours is not a destination, nor is one only an older build's
        // short name would mean on another system.
        assert!(
            lanes
                .open_destination(&mut seq, &named("VizDAW Out"), &[128])
                .is_err()
        );
    }

    #[test]
    fn a_destination_that_comes_back_is_subscribed_again() {
        let (mut seq, mut lanes, _, _) = setup();
        let t = seq.clock.now();
        assert_eq!(seq.to, [(1, (20, 0))]);
        seq.unplug((20, 0));
        lanes.keep_subscribed(&mut seq, t, &[]);
        assert!(seq.to.is_empty());
        seq.plug(20, 0, ("Synth", "Synth Port 0"), "w");
        // At most once a second.
        lanes.keep_subscribed(&mut seq, t + 500 * MS, &[]);
        assert!(seq.to.is_empty());
        lanes.keep_subscribed(&mut seq, t + 1_000 * MS, &[]);
        assert_eq!(seq.to, [(1, (20, 0))]);
        // Another device under the number is not the one asked for.
        seq.unplug((20, 0));
        seq.plug(20, 0, ("Drums", "Drums In"), "w");
        lanes.keep_subscribed(&mut seq, t + 2_000 * MS, &[]);
        assert!(seq.to.is_empty());
    }
}
