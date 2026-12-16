//! Live input (sub-project 5 spec §6.6; §6.8's hook): MIDI from sources to
//! armed lanes' destinations (thru) and to the recorder, and audio input
//! monitoring through a lane's output path. The control side describes
//! what each lane listens to ([`InputSpec`]); the engine resolves it into
//! [`InputRoutes`] at its next load, and the renderer applies them each
//! block. // RT where marked

use crate::backend::MidiPortInfo;
use crate::midi1::Midi1Msg;
use crate::schedule::TargetIdx;
use core_model::ids::{DestId, LaneId, OutputPathId};
use core_model::lane::MonitorMode;
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// MIDI messages the input queue holds until the renderer takes them.
pub const MIDI_IN_CAPACITY: usize = 4096;
/// Messages the renderer takes from the queue per block at most.
pub const MIDI_IN_PER_BLOCK: usize = 1024;
/// The most audio lanes monitored at once.
pub const MAX_MONITOR_ROUTES: usize = 64;

/// How lanes name a MIDI source to the real-time side: FNV-1a of its
/// name, in 31 bits (so that two keys and a flag fit a callback's value:
/// [`SourceKey::to_bits`]).
pub fn port_key(name: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in name.as_bytes() {
        h ^= u32::from(*b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h & KEY
}

/// The bits a [`port_key`] uses.
const KEY: u32 = u32::MAX >> 1;
/// [`SourceKey::to_bits`]'s flag: the second key is `shared`, not `short`.
const SHARED: u64 = 1 << 63;

/// The names a source's messages go by: lanes, surfaces and learned
/// controls may have saved either (`crate::ports`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SourceKey {
    /// [`port_key`] of its full name.
    pub port: u32,
    /// [`port_key`] of its short name, when a saved short name means this
    /// source and no other.
    pub short: Option<u32>,
    /// [`port_key`] of its short name, when other sources have it too: a
    /// saved one then means none of them, but a surface or a learned
    /// control saved so still keeps their messages out of the lanes.
    pub shared: Option<u32>,
}

impl SourceKey {
    /// The key of source `i` among `ports`, those present.
    pub fn of(i: usize, ports: &[MidiPortInfo]) -> SourceKey {
        SourceKey {
            port: port_key(ports.get(i).map_or("", |p| p.name.as_str())),
            short: crate::ports::short_name(i, ports).map(port_key),
            shared: crate::ports::shared_name(i, ports).map(port_key),
        }
    }

    /// Whether the source goes by the name with key `saved`. // RT
    pub fn is(self, saved: u32) -> bool {
        self.port == saved || self.short == Some(saved)
    }

    /// The keys in one value, as a callback carries them (0: no short
    /// name's; it is never both `short` and `shared`).
    pub fn to_bits(self) -> u64 {
        let (second, flag) = match (self.short, self.shared) {
            (None, Some(s)) => (s, SHARED),
            (s, _) => (s.unwrap_or(0), 0),
        };
        flag | u64::from(second & KEY) << 32 | u64::from(self.port)
    }

    /// The key [`SourceKey::to_bits`] made. // RT
    pub fn from_bits(bits: u64) -> SourceKey {
        let second = Some((bits >> 32) as u32 & KEY).filter(|s| *s != 0);
        let shared = bits & SHARED != 0;
        SourceKey {
            port: bits as u32,
            short: second.filter(|_| !shared),
            shared: second.filter(|_| shared),
        }
    }
}

impl From<u32> for SourceKey {
    /// A source known by one name only.
    fn from(port: u32) -> SourceKey {
        SourceKey {
            port,
            short: None,
            shared: None,
        }
    }
}

/// What a reconnect changes, given the sources connected and the ones
/// present now: the indices into `connected` to disconnect (gone, or
/// renamed so their key changed) and into `present` to connect (new, or
/// renamed). A source present under the same name stays connected as it
/// is, so it is never connected twice (pre-flight M7).
pub fn plan_reconnect<I: PartialEq>(
    connected: &[(I, SourceKey)],
    present: &[(I, SourceKey)],
) -> (Vec<usize>, Vec<usize>) {
    let gone = connected
        .iter()
        .enumerate()
        .filter(|(_, c)| !present.contains(c))
        .map(|(i, _)| i)
        .collect();
    let new = present
        .iter()
        .enumerate()
        .filter(|(_, p)| !connected.contains(p))
        .map(|(i, _)| i)
        .collect();
    (gone, new)
}

/// What a look at the sources found, next to their keys ([`source_keys`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rematch {
    /// How many sources were connected.
    pub added: usize,
    /// How many connected ones are no longer there.
    pub gone: usize,
    /// A source was left its old key: the match is to be made again.
    pub kept: bool,
}

/// The keys of the sources `ports` (present, with their `ids`). With `keep`
/// (a pass runs, or a note played thru is held) a source `connected`
/// already stays under its key where the new one lacks its short name,
/// whatever ports came since: else a track saved with that name would stop
/// hearing it, its note-offs too. A short name that has become its own is
/// given at once: the full name still matches, so it cuts nothing off, and
/// a track saved with it may be the next pass's. One renamed, or another
/// under a reused ID, gets its own. `added` is left to the caller.
pub fn source_keys<I: PartialEq>(
    ids: &[I],
    ports: &[MidiPortInfo],
    connected: &[(I, SourceKey)],
    keep: bool,
) -> (Vec<SourceKey>, Rematch) {
    let mut found = Rematch {
        gone: connected.iter().filter(|(c, _)| !ids.contains(c)).count(),
        ..Rematch::default()
    };
    let keys = ids.iter().enumerate().map(|(i, id)| {
        let new = SourceKey::of(i, ports);
        let old = connected.iter().find(|(c, _)| c == id).map(|(_, k)| *k);
        let loses = |k: &SourceKey| k.short.is_some() && k.short != new.short;
        match old.filter(|k| keep && k.port == new.port && loses(k)) {
            Some(k) => {
                found.kept = true;
                k
            }
            None => new,
        }
    });
    (keys.collect(), found)
}

/// The keys and sustain pedals held down on the sources, from the messages
/// that went to the engine. One bit per channel and note, whichever source
/// it came from. Its methods neither wait nor allocate.
#[derive(Debug)]
pub struct HeldKeys {
    /// Two words per channel: its notes 0–63 and 64–127.
    notes: [AtomicU64; 32],
    /// One bit per channel.
    pedals: AtomicU64,
}

impl HeldKeys {
    /// Nothing held.
    pub const fn new() -> HeldKeys {
        HeldKeys {
            notes: [const { AtomicU64::new(0) }; 32],
            pedals: AtomicU64::new(0),
        }
    }

    /// Notes what `msg` presses or lets go. // RT
    pub fn observe(&self, msg: &Midi1Msg) {
        let &[status, a, b] = msg.as_slice() else {
            return;
        };
        let ch = usize::from(status & 0x0F);
        let set = |word: &AtomicU64, bit: u8, on: bool| {
            let bit = 1u64 << (bit & 63);
            if on {
                word.fetch_or(bit, Ordering::Relaxed);
            } else {
                word.fetch_and(!bit, Ordering::Relaxed);
            }
        };
        match status & 0xF0 {
            0x80 | 0x90 => {
                if let Some(w) = self.notes.get(2 * ch + usize::from(a >> 6 & 1)) {
                    set(w, a, status & 0xF0 == 0x90 && b > 0);
                }
            }
            0xB0 => match a {
                64 => set(&self.pedals, ch as u8, b >= 64),
                121 => set(&self.pedals, ch as u8, false),
                // All sound off, all notes off and the mode changes.
                120 | 123..=127 => {
                    for w in self.notes.iter().skip(2 * ch).take(2) {
                        w.store(0, Ordering::Relaxed);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// Whether a key or a pedal is down.
    pub fn any(&self) -> bool {
        let mut words = self.notes.iter().chain(std::iter::once(&self.pedals));
        words.any(|w| w.load(Ordering::Relaxed) != 0)
    }

    /// Forgets them (a source went away with its keys down).
    pub fn clear(&self) {
        for w in self.notes.iter().chain(std::iter::once(&self.pedals)) {
            w.store(0, Ordering::Relaxed);
        }
    }
}

impl Default for HeldKeys {
    fn default() -> HeldKeys {
        HeldKeys::new()
    }
}

/// A MIDI channel message from a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiIn {
    /// The source.
    pub port: SourceKey,
    /// When it arrived, in host nanoseconds; 0: now (an injected message,
    /// placed at the block that takes it; plan 5c Ruling 8).
    pub host_ns: u64,
    /// The message.
    pub msg: Midi1Msg,
}

/// The channel message `bytes` holds (`80`–`EF` status, with its data
/// bytes), if it is one.
pub fn channel_message(bytes: &[u8]) -> Option<Midi1Msg> {
    let (&status, rest) = bytes.split_first()?;
    let len = match status & 0xF0 {
        0x80 | 0x90 | 0xA0 | 0xB0 | 0xE0 => 2,
        0xC0 | 0xD0 => 1,
        _ => return None,
    };
    if rest.len() != len || rest.iter().any(|b| *b > 0x7F) {
        return None;
    }
    Some(match rest {
        [a] => Midi1Msg::two(status, *a),
        [a, b] => Midi1Msg::three(status, *a, *b),
        _ => return None,
    })
}

/// Feeds the renderer's MIDI input queue from any thread (CoreMIDI's
/// callback, the control channel). Cheap to clone. Sending never blocks
/// (pre-flight M8: CoreMIDI calls it on a high-priority thread): when
/// another sender holds the queue, the message is dropped and counted like
/// one that found the queue full. The renderer's end takes no lock.
#[derive(Clone)]
pub struct MidiSender {
    tx: Arc<Mutex<Producer<MidiIn>>>,
    dropped: Arc<AtomicU64>,
}

impl std::fmt::Debug for MidiSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MidiSender")
    }
}

impl MidiSender {
    /// Queues `ev` without blocking; false when the queue is full or
    /// another sender holds it (it is dropped and counted).
    pub fn send(&self, ev: MidiIn) -> bool {
        let ok = match self.tx.try_lock() {
            Ok(mut tx) => tx.push(ev).is_ok(),
            // A sender panicked while pushing: the producer itself is
            // still sound (`push` either wrote the slot or did not).
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner().push(ev).is_ok(),
            Err(std::sync::TryLockError::WouldBlock) => false,
        };
        if !ok {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        ok
    }

    /// Messages dropped so far because the queue was full or busy (for
    /// diagnostics).
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// The MIDI input queue: the sender and the renderer's end.
pub(crate) fn midi_queue() -> (MidiSender, Consumer<MidiIn>) {
    let (tx, rx) = RingBuffer::new(MIDI_IN_CAPACITY);
    (
        MidiSender {
            tx: Arc::new(Mutex::new(tx)),
            dropped: Arc::new(AtomicU64::new(0)),
        },
        rx,
    )
}

/// What a MIDI lane listens to, before targets are resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiInputSpec {
    /// The lane.
    pub lane: LaneId,
    /// The source ([`port_key`]); `None`: every source.
    pub port: Option<u32>,
    /// The channel 0–15; `None`: every channel.
    pub channel: Option<u8>,
    /// Where thru goes (the lane's destination).
    pub dest: Option<DestId>,
    /// Thru is on. The control side decides: spec §6.6 plays thru on an
    /// armed lane unless its monitor is Off (`armed && monitor != Off`);
    /// plan 5c Ruling 9 also lets a lane monitored Input listen unarmed.
    /// The engine plays thru whenever this is set.
    pub thru: bool,
    /// The lane is armed: it records while a tap rolls.
    pub armed: bool,
    /// The lane's input effect chain (spec §6.8; plan 5g-1).
    pub fx: Vec<core_model::input_fx::InputFx>,
    /// What the chain acts on (MIDI effects plan, Task 5). On playback,
    /// live input is heard through the lane's one playback chain
    /// ([`MidiRoute::playback`]) and recorded dry, with `fx`'s Input
    /// Quantize still applied.
    pub acts_on: core_model::lane::FxActsOn,
    /// The lane's MPE input (plan 5g-2): its zone's channels are decoded
    /// into per-note messages before the chain, and `channel` is ignored.
    pub mpe: Option<core_model::mpe::MpeConfig>,
}

/// One audio lane's monitoring (spec §6.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRoute {
    /// The lane: while it records with its input heard, its own regions
    /// are silent (plan 5d-1 Ruling 6).
    pub lane: LaneId,
    /// The output path whose strip hears it.
    pub path: OutputPathId,
    /// The device channel heard left.
    pub left: u16,
    /// The device channel heard right (the same one for a mono input).
    pub right: u16,
    /// When it is heard.
    pub mode: MonitorMode,
    /// The lane is armed.
    pub armed: bool,
}

impl MonitorRoute {
    /// Whether the input is heard now: Input always, Off never, Auto
    /// while armed and either stopped or recording inside the record range
    /// (spec §6.6). // RT
    pub fn heard(&self, playing: bool, recording_in_range: bool) -> bool {
        match self.mode {
            MonitorMode::Input => true,
            MonitorMode::Off => false,
            MonitorMode::Auto => self.armed && (!playing || recording_in_range),
        }
    }
}

/// What every lane listens to (the control side's request).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputSpec {
    /// MIDI lanes.
    pub midi: Vec<MidiInputSpec>,
    /// Monitored audio lanes (at most [`MAX_MONITOR_ROUTES`]).
    pub monitor: Vec<MonitorRoute>,
}

/// One MIDI lane's resolved route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiRoute {
    /// The request.
    pub spec: MidiInputSpec,
    /// The targets thru plays on (two for a built-in synth routed both
    /// ways).
    pub targets: [Option<TargetIdx>; 2],
    /// The channel thru plays on: the destination's, or its MPE zone's
    /// manager channel (plan 5g-2 P1).
    pub dest_channel: u8,
    /// The destination is a muted external one: thru drops its note-ons
    /// and note-offs (plan 5g-1b); recording is unaffected.
    pub mute_notes: bool,
    /// The lane's input chain (plan 5g-1).
    pub chain: crate::input_fx::InputChain,
    /// The lane's MPE decoder (plan 5g-2), from `spec.mpe`.
    pub decoder: Option<crate::mpe::MpeDecoder>,
    /// The destination's MPE output (plan 5g-2): thru goes through the
    /// route's encoder in [`InputRoutes::encoders`].
    pub mpe_out: Option<core_model::mpe::MpeConfig>,
    /// A playback-mode lane's chain in [`InputRoutes::playback`] (MIDI
    /// effects plan, Task 5): live input is heard through that one chain,
    /// shared with the lane's recorded notes, and `chain` holds only the
    /// lane's Input Quantize, so the recorder gets what was played.
    pub playback: Option<usize>,
}

impl MidiRoute {
    /// Whether `ev` is for this lane: with MPE input, a channel of the
    /// decoder's zone (the lane's channel is ignored; plan 5g-2 Ruling 2).
    /// // RT
    pub fn matches(&self, ev: &MidiIn) -> bool {
        let ch = ev.msg.bytes[0] & 0x0F;
        self.spec.port.is_none_or(|p| ev.port.is(p))
            && match &self.decoder {
                Some(d) => d.accepts(ch),
                None => self.spec.channel.is_none_or(|c| c == ch),
            }
    }

    /// Whether this new route takes over `old`'s chain state (plan 5g-1
    /// Ruling 5): the same lane, what its chain acts on and whether it
    /// shares a playback chain (MIDI effects plan, Task 5), source, channel, destination, thru,
    /// mute, targets, chain and MPE output; the arm may differ. With MPE
    /// input on both, the new setting must be the old decoder's live one
    /// (an MCM's write-back carries; plan 5g-2 Ruling 4) or its stored one
    /// unchanged (a reload before the write-back keeps the MCM's live
    /// setting; final review m1); a new route
    /// without MPE input and with every channel carries an old one an
    /// MCM turned off (which takes every channel too), so a narrower
    /// filter flushes instead of leaving notes it no longer hears. // RT
    pub fn carries(&self, old: &MidiRoute) -> bool {
        let decoders = match (&self.decoder, &old.decoder) {
            (Some(n), Some(o)) => o.config() == Some(n.initial()) || o.initial() == n.initial(),
            (None, Some(o)) => o.config().is_none() && self.spec.channel.is_none(),
            (Some(_), None) => false,
            (None, None) => true,
        };
        let (a, b) = (&self.spec, &old.spec);
        a.lane == b.lane
            && a.acts_on == b.acts_on
            && self.playback.is_some() == old.playback.is_some()
            && a.port == b.port
            && a.channel == b.channel
            && a.dest == b.dest
            && a.thru == b.thru
            && self.targets == old.targets
            && self.dest_channel == old.dest_channel
            && self.mute_notes == old.mute_notes
            && self.chain == old.chain
            && self.mpe_out == old.mpe_out
            && decoders
    }
}

/// One lane whose MIDI effects act on playback (MIDI effects plan, Task
/// 4): its chain, fed the lane's [`crate::schedule::FxLane`] events (matched
/// by lane id) as the transport plays them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackRoute {
    /// The lane.
    pub lane: LaneId,
    /// The lane's effect chain.
    pub chain: crate::input_fx::InputChain,
    /// The encoder of an MPE destination's output, built on the control
    /// thread like [`InputRoutes::encoders`].
    pub encoder: Option<crate::mpe::MpeEncoder>,
    /// The lane's next event in its `FxLane` (the renderer's).
    pub(crate) cursor: usize,
}

impl PlaybackRoute {
    /// A route for `lane` with its cursor at the start. Allocates nothing
    /// itself; control thread.
    pub fn new(
        lane: LaneId,
        chain: crate::input_fx::InputChain,
        encoder: Option<crate::mpe::MpeEncoder>,
    ) -> PlaybackRoute {
        PlaybackRoute {
            lane,
            chain,
            encoder,
            cursor: 0,
        }
    }
}

/// The renderer's live input routes, published at every load.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputRoutes {
    /// MIDI lanes.
    pub midi: Box<[MidiRoute]>,
    /// Per `midi` route, its MPE output's encoder (plan 5g-2 P6): built
    /// on the control thread at each load, moved into the next routes when
    /// the route is carried.
    pub encoders: Box<[Option<crate::mpe::MpeEncoder>]>,
    /// Monitored audio lanes.
    pub monitor: Box<[MonitorRoute]>,
    /// Lanes whose effects act on playback, one per
    /// [`crate::schedule::Schedule::fx_lanes`] entry, addressed by index.
    pub playback: Box<[PlaybackRoute]>,
}

/// `msg` on channel `ch`. // RT
pub fn on_channel(msg: Midi1Msg, ch: u8) -> Midi1Msg {
    let mut m = msg;
    m.bytes[0] = (m.bytes[0] & 0xF0) | (ch & 0x0F);
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn ev(pitch: u8) -> MidiIn {
        MidiIn {
            port: port_key("Keys").into(),
            host_ns: 0,
            msg: Midi1Msg::three(0x90, pitch, 100),
        }
    }

    /// Pre-flight M8: a sender that finds the queue held by another drops
    /// the message and counts it instead of waiting.
    #[test]
    fn a_held_queue_drops_and_counts_instead_of_blocking() {
        let (tx, mut rx) = midi_queue();
        let holder = tx.clone();
        let (locked_tx, locked_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let t = std::thread::spawn(move || {
            let _guard = holder.tx.lock().unwrap();
            locked_tx.send(()).unwrap();
            let _ = release_rx.recv();
        });
        locked_rx.recv().unwrap();
        let started = Instant::now();
        assert!(!tx.send(ev(60)));
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(tx.dropped(), 1);
        release_tx.send(()).unwrap();
        t.join().unwrap();
        // Free again: queued, nothing more counted.
        assert!(tx.send(ev(61)));
        assert_eq!(tx.dropped(), 1);
        assert_eq!(rx.pop().map(|e| e.msg.bytes[1]), Ok(61));
    }

    #[test]
    fn a_full_queue_drops_and_counts() {
        let (tx, _rx) = midi_queue();
        for _ in 0..MIDI_IN_CAPACITY {
            assert!(tx.send(ev(60)));
        }
        assert!(!tx.send(ev(60)));
        assert!(!tx.clone().send(ev(60)));
        assert_eq!(tx.dropped(), 2);
    }

    /// Pre-flight M7: a reconnect connects only what is new (or renamed:
    /// its key changed) and drops only what is gone; a source present
    /// under the same name is left alone, never connected twice.
    #[test]
    fn a_reconnect_touches_only_new_gone_or_renamed_sources() {
        let e = |r: u32, n: &str| (r, port_key(n).into());
        let connected = [e(1, "A"), e(2, "B"), e(3, "C")];
        let present = [e(1, "A"), e(3, "C renamed"), e(4, "D")];
        let (gone, new) = plan_reconnect(&connected, &present);
        assert_eq!(gone, [1, 2]);
        assert_eq!(new, [1, 2]);
        assert_eq!(plan_reconnect(&present, &present), (vec![], vec![]));
        assert_eq!(plan_reconnect(&[], &present).1, [0, 1, 2]);
    }
}
