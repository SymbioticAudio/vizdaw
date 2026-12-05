//! Listening: which sources the listener is subscribed to, under which
//! keys, and what it hands on of what they send.
//!
//! [`Connections`] lives on the control side and subscribes; its
//! [`Receiver`] lives on the listener's thread and reads. They share the
//! sources' keys and SysEx buffers, which a reconnect swaps under a lock
//! the receiver waits for: no message is skipped for it (preflight F20).

use crate::seq::api::{Addr, ReadError, SeqApi, SeqInput};
use crate::seq::event::{Body, RawEvent, event_host_ns, sources, to_bytes};
use core_engine::backend::MidiPortInfo;
use core_engine::input::{Rematch, SourceKey, plan_reconnect, source_keys};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The longest SysEx (F0 to F7) gathered from a source: 64 KiB. Longer
/// ones are dropped and counted, as on the Mac; recording keeps channel
/// messages only.
pub const MAX_SOURCE_SYSEX: usize = 64 * 1024;

/// What the listener hands each message to, on its thread: the source's
/// key, its host time in ns and its bytes (a channel message, or a whole
/// SysEx). It must not block.
pub type SourceSink = Box<dyn Fn(SourceKey, u64, &[u8]) + Send + Sync>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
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

/// One source's SysEx, gathered from its pieces. Its buffer is allocated
/// once, at the bound, and never grows.
struct Gather {
    buf: Vec<u8>,
    state: State,
}

impl Gather {
    fn new() -> Gather {
        Gather {
            buf: Vec::with_capacity(MAX_SOURCE_SYSEX),
            state: State::Idle,
        }
    }

    /// Adds a piece; hands on each message it completes. Returns how many
    /// it dropped for their length.
    fn feed(&mut self, piece: &[u8], each: &mut impl FnMut(&[u8])) -> u64 {
        let mut dropped = 0;
        for &b in piece {
            match b {
                0xF0 => {
                    // A new message: one that did not end is given up.
                    self.buf.clear();
                    self.buf.push(0xF0);
                    self.state = State::Open;
                }
                0xF7 => {
                    if self.state == State::Open {
                        self.buf.push(0xF7);
                        each(&self.buf);
                    }
                    self.buf.clear();
                    self.state = State::Idle;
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
                    dropped += 1;
                }
                _ => self.buf.push(b),
            }
        }
        dropped
    }

    /// Pieces were lost (the input pool overflowed): a message being
    /// gathered is given up. Returns 1 if there was one.
    fn cut(&mut self) -> u64 {
        let open = self.state == State::Open;
        self.buf.clear();
        self.state = if open { State::Discarding } else { self.state };
        u64::from(open)
    }
}

/// A source the receiver hears: its address, key and SysEx.
struct Route {
    from: Addr,
    key: SourceKey,
    gather: Arc<Mutex<Gather>>,
}

struct Shared {
    routes: Mutex<Vec<Route>>,
    /// Messages dropped: SysEx over [`MAX_SOURCE_SYSEX`], and what an
    /// overflow of the input pool cost.
    dropped: AtomicU64,
    sink: SourceSink,
}

/// The listener thread's side: reads its client's events and hands them
/// to the sink.
#[derive(Clone)]
pub struct Receiver(Arc<Shared>);

impl Receiver {
    /// Reads every event that waits (one wake-up) and hands on the channel
    /// messages and SysEx of the sources it hears; system messages are
    /// dropped, as on the Mac. `now_ns` and `queue_now_ns`: the host's and
    /// the queue's time, read once for the wake-up. An overflow of the
    /// input pool is counted and reading goes on. `Err`: the errno that
    /// ends the thread.
    pub fn receive(
        &self,
        input: &mut (impl SeqInput + ?Sized),
        now_ns: u64,
        queue_now_ns: u64,
    ) -> Result<(), i32> {
        loop {
            match input.read() {
                Ok(e) => self.deliver(&e, now_ns, queue_now_ns),
                Err(ReadError::Empty) => return Ok(()),
                Err(ReadError::Overflow) => {
                    let cut: u64 = lock(&self.0.routes)
                        .iter()
                        .map(|r| lock(&r.gather).cut())
                        .sum();
                    self.0.dropped.fetch_add(1 + cut, Ordering::Relaxed);
                }
                Err(ReadError::Failed(e)) => return Err(e),
            }
        }
    }

    fn deliver(&self, e: &RawEvent<'_>, now_ns: u64, queue_now_ns: u64) {
        let found = lock(&self.0.routes)
            .iter()
            .find(|r| r.from == e.source)
            .map(|r| (r.key, Arc::clone(&r.gather)));
        let Some((key, gather)) = found else {
            return;
        };
        let host_ns = event_host_ns(now_ns, queue_now_ns, e.time_ns.unwrap_or(queue_now_ns));
        let sink = &self.0.sink;
        let mut each = |bytes: &[u8]| {
            // A panic must not end the listener, nor poison its locks.
            let _ = catch_unwind(AssertUnwindSafe(|| sink(key, host_ns, bytes)));
        };
        match e.body {
            Body::Sysex(piece) => {
                let dropped = lock(&gather).feed(piece, &mut each);
                if dropped > 0 {
                    self.0.dropped.fetch_add(dropped, Ordering::Relaxed);
                }
            }
            Body::Short { .. } => {
                let mut bytes = [0u8; 12];
                let n = to_bytes(e, &mut bytes);
                let mut rest = bytes.get(..n).unwrap_or(&[]);
                // One call per channel message: a 14-bit controller, an RPN
                // or an NRPN is two or four.
                while let Some(&status) = rest.first() {
                    let len = match status & 0xF0 {
                        0xC0 | 0xD0 => 2,
                        0xF0 => break,
                        _ => 3,
                    };
                    let (msg, after) = rest.split_at(len.min(rest.len()));
                    each(msg);
                    rest = after;
                }
            }
        }
    }
}

/// The control side of a listener: the sources its input port is
/// subscribed to, under their keys.
pub struct Connections {
    /// Our input port.
    port: i32,
    /// Tests: our own virtual sources only, never a real device.
    own_only: bool,
    connected: Vec<(Addr, SourceKey)>,
    /// The connected sources' names, in the same order.
    ports: Vec<MidiPortInfo>,
    shared: Arc<Shared>,
}

impl Connections {
    /// Nothing connected yet to input port `port`. With `own_only` it
    /// hears only VizDAW's own sources, else every source but those.
    pub fn new(port: i32, own_only: bool, sink: SourceSink) -> Connections {
        Connections {
            port,
            own_only,
            connected: Vec::new(),
            ports: Vec::new(),
            shared: Arc::new(Shared {
                routes: Mutex::new(Vec::new()),
                dropped: AtomicU64::new(0),
                sink,
            }),
        }
    }

    /// The side for the listener's thread.
    pub fn receiver(&self) -> Receiver {
        Receiver(Arc::clone(&self.shared))
    }

    /// Subscribes to the sources that appeared since the last time and
    /// lets go of those gone, as the Mac's `reconnect_keeping`: with
    /// `keep` the sources connected already stay under their keys
    /// ([`source_keys`]). A source whose subscription the kernel ended (it
    /// went, and maybe came back under the same address) counts as gone
    /// and, if it is there, as new (preflight F4). One renamed keeps its
    /// subscription under its new key. `own`: VizDAW's own clients.
    pub fn reconnect(
        &mut self,
        seq: &mut (impl SeqApi + ?Sized),
        own: &[i32],
        keep: bool,
    ) -> Rematch {
        let mut lost = 0;
        if let Ok(live) = seq.subscribed_from(self.port) {
            let before = self.connected.len();
            self.connected.retain(|(a, _)| live.contains(a));
            lost = before - self.connected.len();
        }
        let ports = seq.ports();
        let present: Vec<(Addr, MidiPortInfo)> = if self.own_only {
            let mine = ports
                .iter()
                .filter(|p| p.source && !p.no_export && own.contains(&p.client));
            mine.map(|p| (p.addr(), crate::seq::event::port_info(p)))
                .collect()
        } else {
            sources(&ports, own)
        };
        let (addrs, infos): (Vec<Addr>, Vec<MidiPortInfo>) = present.into_iter().unzip();
        let (keys, mut found) = source_keys(&addrs, &infos, &self.connected, keep);
        found.gone += lost;
        let now: Vec<(Addr, SourceKey)> = addrs.iter().copied().zip(keys).collect();
        let (gone, new) = plan_reconnect(&self.connected, &now);
        // Still subscribed, maybe under another key.
        let subscribed: Vec<Addr> = self.connected.iter().map(|(a, _)| *a).collect();
        let mut connected: Vec<(Addr, SourceKey)> = (self.connected.iter().enumerate())
            .filter(|(i, _)| !gone.contains(i))
            .map(|(_, c)| *c)
            .collect();
        let wanted: Vec<(Addr, SourceKey)> =
            new.iter().filter_map(|&i| now.get(i).copied()).collect();
        // The receiver knows a new source before its first event can come.
        let all: Vec<(Addr, SourceKey)> = connected.iter().chain(&wanted).copied().collect();
        self.set_routes(&all, Some(&subscribed));
        for (addr, key) in wanted {
            if subscribed.contains(&addr) || seq.connect_from(self.port, addr).is_ok() {
                connected.push((addr, key));
                found.added += 1;
            }
        }
        for addr in subscribed {
            if !connected.iter().any(|(a, _)| *a == addr) {
                seq.disconnect_from(self.port, addr);
            }
        }
        self.set_routes(&connected, None);
        self.connected = connected;
        self.ports = (self.connected.iter())
            .filter_map(|(a, _)| addrs.iter().position(|p| p == a))
            .filter_map(|i| infos.get(i).cloned())
            .collect();
        found
    }

    /// Gives the receiver `routes`. A source routed already keeps the SysEx
    /// it is gathering if it is in `keep` (still subscribed; `None`: all
    /// are); a new one gets its buffer here, not on the listener's thread.
    fn set_routes(&self, routes: &[(Addr, SourceKey)], keep: Option<&[Addr]>) {
        let mut current = lock(&self.shared.routes);
        let old = std::mem::take(&mut *current);
        let kept = |a: &Addr| keep.is_none_or(|k| k.contains(a));
        let mut next: Vec<Route> = Vec::with_capacity(routes.len());
        for &(from, key) in routes {
            let gather = old
                .iter()
                .find(|r| r.from == from && kept(&r.from))
                .map(|r| Arc::clone(&r.gather))
                .unwrap_or_else(|| Arc::new(Mutex::new(Gather::new())));
            next.push(Route { from, key, gather });
        }
        *current = next;
    }

    /// The sources it listens to.
    pub fn sources(&self) -> &[MidiPortInfo] {
        &self.ports
    }

    /// Their keys, in the same order.
    pub fn keys(&self) -> Vec<SourceKey> {
        self.connected.iter().map(|(_, k)| *k).collect()
    }

    /// How many received messages it dropped: SysEx longer than
    /// [`MAX_SOURCE_SYSEX`], and those an overflow of the input pool cost
    /// (one for the overflow, however many it was).
    pub fn dropped(&self) -> u64 {
        self.shared.dropped.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seq::api::fake::{FakeInput, FakeSeq};
    use crate::seq::api::{PortKind, ReadError, SeqApi};
    use crate::seq::event::SeqEvent;
    use core_engine::input::port_key;

    type Got = Arc<Mutex<Vec<(SourceKey, u64, Vec<u8>)>>>;

    fn sink(got: &Got) -> SourceSink {
        let got = Arc::clone(got);
        Box::new(move |k, t, b| got.lock().unwrap().push((k, t, b.to_vec())))
    }

    /// A sequencer with these source ports, and a listener on it.
    fn listening(sources: &[(i32, &str, &str)]) -> (FakeSeq, Connections, Got) {
        let mut seq = FakeSeq::new();
        for (client, c, p) in sources {
            seq.plug(*client, 0, (c, p), "r");
        }
        let own = seq.make_port("VizDAW Record In", PortKind::Input).unwrap();
        let got = Got::default();
        let mut c = Connections::new(own, false, sink(&got));
        c.reconnect(&mut seq, &[], false);
        (seq, c, got)
    }

    fn take(got: &Got) -> Vec<Vec<u8>> {
        got.lock().unwrap().drain(..).map(|(_, _, b)| b).collect()
    }

    fn short(kind: u8, channel: u8, param: u32, value: i32) -> SeqEvent {
        SeqEvent::Short {
            kind,
            channel,
            param,
            value,
        }
    }

    fn sysex(b: &[u8]) -> SeqEvent {
        SeqEvent::Sysex(b.to_vec())
    }

    #[test]
    fn a_sysex_in_three_pieces_is_one_message() {
        let (_, c, got) = listening(&[(20, "Keyboard", "Keyboard MIDI 1")]);
        let mut input = FakeInput::default();
        input.push((20, 0), 400, sysex(&[0xF0, 1, 2]));
        input.push((20, 0), 410, sysex(&[3, 4]));
        input.push((20, 0), 420, sysex(&[5, 0xF7]));
        assert_eq!(c.receiver().receive(&mut input, 1_000, 500), Ok(()));
        let got = got.lock().unwrap().clone();
        assert_eq!(
            got,
            [(
                SourceKey::from(port_key("Keyboard MIDI 1")),
                920,
                vec![0xF0, 1, 2, 3, 4, 5, 0xF7]
            )]
        );
    }

    #[test]
    fn an_oversized_sysex_is_dropped_and_the_next_arrives() {
        let (_, c, got) = listening(&[(20, "Keyboard", "Keyboard MIDI 1")]);
        let rx = c.receiver();
        let mut input = FakeInput::default();
        let piece = [0x11u8; 256];
        input.push((20, 0), 1, sysex(&[0xF0]));
        for _ in 0..(MAX_SOURCE_SYSEX / 256 + 2) {
            input.push((20, 0), 1, sysex(&piece));
        }
        input.push((20, 0), 1, sysex(&[0xF7]));
        input.push((20, 0), 1, short(6, 0, 60, 64));
        input.push((20, 0), 1, sysex(&[0xF0, 1, 2, 3, 0xF7]));
        assert_eq!(rx.receive(&mut input, 1_000, 500), Ok(()));
        assert_eq!(take(&got), [vec![0x90, 60, 64], vec![0xF0, 1, 2, 3, 0xF7]]);
        assert_eq!(c.dropped(), 1);
        // One cut short by the next: the next arrives. One exactly at the
        // bound, F0 and F7 with it, arrives whole.
        input.push((20, 0), 1, sysex(&[0xF0]));
        for _ in 0..(MAX_SOURCE_SYSEX / 256 + 2) {
            input.push((20, 0), 1, sysex(&piece));
        }
        input.push((20, 0), 1, sysex(&[0xF0, 9, 0xF7]));
        let full: Vec<u8> = [0xF0]
            .into_iter()
            .chain(std::iter::repeat_n(0x22, MAX_SOURCE_SYSEX - 2))
            .chain([0xF7])
            .collect();
        input.push((20, 0), 1, sysex(&full));
        assert_eq!(rx.receive(&mut input, 1_000, 500), Ok(()));
        assert_eq!(take(&got), [vec![0xF0, 9, 0xF7], full]);
        assert_eq!(c.dropped(), 2);
    }

    #[test]
    fn sysex_is_gathered_per_source() {
        let (_, c, got) = listening(&[(20, "Faders", "Faders 1"), (24, "Pads", "Pads 1")]);
        let mut input = FakeInput::default();
        input.push((20, 0), 1, sysex(&[0xF0, 1]));
        input.push((24, 0), 1, sysex(&[0xF0, 7]));
        input.push((20, 0), 1, sysex(&[2, 0xF7]));
        input.push((24, 0), 1, sysex(&[8, 0xF7]));
        assert_eq!(c.receiver().receive(&mut input, 1_000, 500), Ok(()));
        let got = got.lock().unwrap().clone();
        let keys = |n| SourceKey::from(port_key(n));
        assert_eq!(
            got.into_iter().map(|(k, _, b)| (k, b)).collect::<Vec<_>>(),
            [
                (keys("Faders 1"), vec![0xF0, 1, 2, 0xF7]),
                (keys("Pads 1"), vec![0xF0, 7, 8, 0xF7]),
            ]
        );
    }

    #[test]
    fn a_burst_that_overflows_goes_on() {
        let (_, c, got) = listening(&[(20, "Keyboard", "Keyboard MIDI 1")]);
        let mut input = FakeInput::default();
        input.push((20, 0), 1, short(6, 0, 60, 64));
        input.push((20, 0), 1, sysex(&[0xF0, 1, 2]));
        // Events were lost here, maybe the SysEx's middle.
        input.fail(ReadError::Overflow);
        input.push((20, 0), 1, sysex(&[5, 0xF7]));
        input.push((20, 0), 1, short(7, 0, 60, 0));
        let rx = c.receiver();
        assert_eq!(rx.receive(&mut input, 1_000, 500), Ok(()));
        assert_eq!(take(&got), [vec![0x90, 60, 64], vec![0x80, 60, 0]]);
        assert_eq!(c.dropped(), 2, "the overflow and the SysEx it cut");
        // The sequencer gone: the thread ends.
        input.fail(ReadError::Failed(-19));
        input.push((20, 0), 1, short(6, 0, 61, 64));
        assert_eq!(rx.receive(&mut input, 1_000, 500), Err(-19));
        assert!(take(&got).is_empty());
    }

    #[test]
    fn the_sink_gets_channel_messages_and_sysex_only() {
        let (_, c, got) = listening(&[(20, "Keyboard", "Keyboard MIDI 1")]);
        let mut input = FakeInput::default();
        for e in [
            short(36, 0, 0, 0),
            short(20, 0, 0, 100),
            short(42, 0, 0, 0),
            short(66, 0, 0, 0),
            short(11, 3, 0, 12),
            short(14, 1, 7, 0x1234),
            short(13, 0, 0, 0),
        ] {
            input.push((20, 0), 1, e);
        }
        // From a port it does not listen to.
        input.push((30, 0), 1, short(6, 0, 60, 64));
        assert_eq!(c.receiver().receive(&mut input, 1_000, 500), Ok(()));
        assert_eq!(
            take(&got),
            [
                vec![0xC3, 12],
                vec![0xB1, 7, 0x24],
                vec![0xB1, 39, 0x34],
                vec![0xE0, 0, 64],
            ]
        );
    }

    #[test]
    fn a_panic_in_the_sink_loses_only_its_message() {
        let mut seq = FakeSeq::new();
        seq.plug(20, 0, ("Keyboard", "Keyboard MIDI 1"), "r");
        let got = Got::default();
        let inner = sink(&got);
        let c = {
            let mut c = Connections::new(
                0,
                false,
                Box::new(move |k, t, b| {
                    assert_ne!(b, [0xF0, 1, 0xF7], "a sink that panics");
                    inner(k, t, b)
                }),
            );
            c.reconnect(&mut seq, &[], false);
            c
        };
        let mut input = FakeInput::default();
        input.push((20, 0), 1, sysex(&[0xF0, 1, 0xF7]));
        input.push((20, 0), 1, sysex(&[0xF0, 2, 0xF7]));
        assert_eq!(c.receiver().receive(&mut input, 1_000, 500), Ok(()));
        assert_eq!(take(&got), [vec![0xF0, 2, 0xF7]]);
    }

    #[test]
    fn two_equal_keyboards_share_a_key() {
        let (seq, c, got) = listening(&[
            (20, "Keyboard", "Keyboard MIDI 1"),
            (24, "Keyboard", "Keyboard MIDI 1"),
        ]);
        assert_eq!(seq.from, [(0, (20, 0)), (0, (24, 0))]);
        let key = SourceKey::from(port_key("Keyboard MIDI 1"));
        assert_eq!(c.keys(), [key, key]);
        let names: Vec<&str> = c.sources().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Keyboard MIDI 1", "Keyboard MIDI 1"]);
        let mut input = FakeInput::default();
        input.push((20, 0), 1, short(6, 0, 60, 64));
        input.push((24, 0), 1, short(6, 0, 61, 64));
        assert_eq!(c.receiver().receive(&mut input, 1_000, 500), Ok(()));
        let keys: Vec<SourceKey> = got.lock().unwrap().iter().map(|(k, _, _)| *k).collect();
        assert_eq!(keys, [key, key]);
    }

    #[test]
    fn a_reconnect_keeps_keys_while_a_note_is_held() {
        let (mut seq, mut c, got) = listening(&[(20, "Keyboard", "Keyboard MIDI 1")]);
        let key = SourceKey::from(port_key("Keyboard MIDI 1"));
        // A note is held; another keyboard of the same name comes.
        seq.plug(24, 0, ("Keyboard", "Keyboard MIDI 1"), "r");
        let found = c.reconnect(&mut seq, &[], true);
        assert_eq!((found.added, found.gone), (1, 0));
        assert_eq!(c.keys(), [key, key]);
        assert_eq!(seq.calls, ["from 0 (20, 0)", "from 0 (24, 0)"]);
        // The first one goes, and its number comes back as another device:
        // its own key, and the note held on the first is let go.
        seq.unplug((20, 0));
        seq.plug(20, 0, ("Pads", "Pads 1"), "r");
        let found = c.reconnect(&mut seq, &[], true);
        assert_eq!((found.added, found.gone), (1, 1));
        let pads = SourceKey::from(port_key("Pads 1"));
        assert_eq!(c.keys(), [key, pads]);
        let mut input = FakeInput::default();
        input.push((20, 0), 1, short(6, 0, 60, 64));
        assert_eq!(c.receiver().receive(&mut input, 1_000, 500), Ok(()));
        assert_eq!(got.lock().unwrap()[0].0, pads);
    }

    #[test]
    fn a_replug_under_the_same_number_is_connected_again() {
        let (mut seq, mut c, got) = listening(&[(20, "Keyboard", "Keyboard MIDI 1")]);
        // Unplugged in the middle of a SysEx.
        let mut input = FakeInput::default();
        input.push((20, 0), 1, sysex(&[0xF0, 1]));
        assert_eq!(c.receiver().receive(&mut input, 1_000, 500), Ok(()));
        seq.unplug((20, 0));
        seq.plug(20, 0, ("Keyboard", "Keyboard MIDI 1"), "r");
        let found = c.reconnect(&mut seq, &[], false);
        assert_eq!((found.added, found.gone), (1, 1));
        // What comes after the replug does not end the old one.
        input.push((20, 0), 1, sysex(&[2, 0xF7]));
        assert_eq!(c.receiver().receive(&mut input, 1_000, 500), Ok(()));
        assert!(take(&got).is_empty());
        assert_eq!(seq.from, [(0, (20, 0))]);
        assert_eq!(seq.calls, ["from 0 (20, 0)", "from 0 (20, 0)"]);
        // Nothing changed: nothing to do.
        let found = c.reconnect(&mut seq, &[], false);
        assert_eq!((found.added, found.gone), (0, 0));
        assert_eq!(seq.calls.len(), 2);
        // A query that fails changes nothing either.
        seq.queries_fail = true;
        let found = c.reconnect(&mut seq, &[], false);
        assert_eq!((found.added, found.gone), (0, 0));
        assert_eq!(seq.calls.len(), 2);
    }

    #[test]
    fn a_source_that_goes_is_let_go() {
        let (mut seq, mut c, _) =
            listening(&[(20, "Keyboard", "Keyboard MIDI 1"), (24, "Pads", "Pads 1")]);
        // Renamed: the same subscription under its new key.
        seq.ports[0].port_name = "Keyboard MIDI 2".into();
        // Gone from the list (a port another program hid) but still
        // subscribed: unsubscribed.
        seq.ports[1].no_export = true;
        let found = c.reconnect(&mut seq, &[], false);
        assert_eq!((found.added, found.gone), (1, 1));
        assert_eq!(c.keys(), [SourceKey::from(port_key("Keyboard MIDI 2"))]);
        assert_eq!(
            seq.calls,
            ["from 0 (20, 0)", "from 0 (24, 0)", "off 0 (24, 0)"]
        );
        assert_eq!(seq.from, [(0, (20, 0))]);
    }

    #[test]
    fn own_only_hears_only_our_own_sources() {
        let mut seq = FakeSeq::new();
        seq.plug(20, 0, ("Keyboard", "Keyboard MIDI 1"), "r");
        let out = seq
            .make_port("VizDAW Out", PortKind::VirtualSource)
            .unwrap();
        let own = seq.make_port("VizDAW Record In", PortKind::Input).unwrap();
        let mut c = Connections::new(own, true, Box::new(|_, _, _| {}));
        let me = [seq.client()];
        assert_eq!(c.reconnect(&mut seq, &me, false).added, 1);
        assert_eq!(seq.from, [(own, (128, out))]);
        let mut c = Connections::new(own, false, Box::new(|_, _, _| {}));
        c.reconnect(&mut seq, &me, false);
        assert_eq!(c.sources().len(), 1);
        assert_eq!(c.sources()[0].name, "Keyboard MIDI 1");
    }
}
