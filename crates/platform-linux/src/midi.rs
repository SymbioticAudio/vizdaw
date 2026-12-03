//! MIDI by `platform_macos::midi`'s names, through the ALSA sequencer.
//!
//! [`MidiSystem`] is one client with VizDAW's virtual source and an output
//! port per destination, drained by a sender thread through the client's
//! queue ([`Lanes`]). [`SourceListener`] is one client with an input port
//! subscribed to the sources, read by a listener thread ([`Connections`]).
//! The lists come from a short client of their own: on Linux a list needs
//! one.

use crate::seq::api::{
    AlsaSeq, PortKind, ReadError, SeqApi, SeqInput, SeqPort, Waited, Waiter, Wake, own_clients,
    ports_now,
};
use crate::seq::event::{RawEvent, destinations, sources};
use crate::seq::listener::{Connections, Receiver};
use crate::seq::out::Lanes;
use core_engine::BackendError;
use core_engine::backend::{MidiBackend, MidiOut, MidiPortInfo};
use core_engine::input::{Rematch, SourceKey};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

pub use crate::clock::now_ns;
pub use crate::seq::listener::{MAX_SOURCE_SYSEX, SourceSink};
pub use crate::seq::out::MIDI_RING_CAPACITY;

/// How often the sender drains its rings.
const DRAIN_EVERY: Duration = Duration::from_millis(1);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The ports now; none without a sequencer.
fn ports() -> Vec<SeqPort> {
    ports_now().unwrap_or_default()
}

/// The destinations the app lists, with their references: the port's
/// address (`client * 256 + port`, as its unique ID). A device plugged in
/// again under the same address keeps it; the sender subscribes to it
/// again (preflight F4).
pub fn list_destination_refs() -> Vec<(u32, MidiPortInfo)> {
    let found = destinations(&ports(), &own_clients());
    let refs = found
        .into_iter()
        .map(|((c, p), info)| ((c * 256 + p) as u32, info));
    refs.collect()
}

/// The destinations the app lists (named, not VizDAW's own).
pub fn list_destinations() -> Vec<MidiPortInfo> {
    let found = destinations(&ports(), &own_clients());
    found.into_iter().map(|(_, info)| info).collect()
}

/// The sources a MIDI track's input picker offers: named, and not
/// VizDAW's own.
pub fn list_sources() -> Vec<MidiPortInfo> {
    let found = sources(&ports(), &own_clients());
    let named = found.into_iter().map(|(_, info)| info);
    named.filter(|info| !info.name.is_empty()).collect()
}

/// A sending client: its ports and rings, used by the control side (to
/// open) and the sender thread (to drain), each for a short time.
struct Outputs {
    seq: AlsaSeq,
    lanes: Lanes,
}

struct Sending {
    outputs: Mutex<Outputs>,
    stop: AtomicBool,
}

/// One sequencer client and the sender thread for every output it opened:
/// VizDAW's virtual source and the destinations it plays.
///
/// Dropping it ends the thread after a last drain, a wait for what is
/// scheduled (at most half a second; what is still ahead then is thrown
/// away), and All Notes Off and sustain off on every output
/// ([`Lanes::shutdown`]); then the client closes. Its owner drops it after
/// the engine's sinks have stopped pushing (the host stops the output
/// before it drops the engine), so the wait sees every event.
pub struct MidiSystem {
    sending: Arc<Sending>,
    client: i32,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for MidiSystem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MidiSystem")
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}

impl MidiSystem {
    /// Opens client `name` and starts its sender thread.
    pub fn new(name: &str) -> Result<MidiSystem, BackendError> {
        let seq = AlsaSeq::open(name)?;
        let client = seq.client();
        let sending = Arc::new(Sending {
            outputs: Mutex::new(Outputs {
                seq,
                lanes: Lanes::new(),
            }),
            stop: AtomicBool::new(false),
        });
        let s = Arc::clone(&sending);
        let thread = std::thread::Builder::new()
            .name("vizdaw-midi-out".into())
            .spawn(move || send_loop(&s))
            .map_err(|_| BackendError::Os {
                call: "spawn MIDI sender",
                status: -1,
            })?;
        Ok(MidiSystem {
            sending,
            client,
            thread: Some(thread),
        })
    }
}

/// Drains every ring each millisecond and keeps the destinations
/// subscribed; at the stop, closes the outputs.
fn send_loop(s: &Sending) {
    while !s.stop.load(Ordering::Acquire) {
        {
            let mut outputs = lock(&s.outputs);
            let Outputs { seq, lanes } = &mut *outputs;
            let now = now_ns();
            lanes.drain(seq, now);
            lanes.keep_subscribed(seq, now, &own_clients());
        }
        std::thread::sleep(DRAIN_EVERY);
    }
    let mut outputs = lock(&s.outputs);
    let Outputs { seq, lanes } = &mut *outputs;
    lanes.shutdown(seq, now_ns, std::thread::sleep);
}

impl MidiBackend for MidiSystem {
    fn destinations(&self) -> Vec<MidiPortInfo> {
        let ports = lock(&self.sending.outputs).seq.ports();
        let found = destinations(&ports, &own_clients());
        found.into_iter().map(|(_, info)| info).collect()
    }

    fn open_virtual_source(&mut self, name: &str) -> Result<Box<dyn MidiOut>, BackendError> {
        let mut outputs = lock(&self.sending.outputs);
        let Outputs { seq, lanes } = &mut *outputs;
        Ok(Box::new(lanes.open_virtual_source(seq, name)?))
    }

    fn open_destination(&mut self, port: &MidiPortInfo) -> Result<Box<dyn MidiOut>, BackendError> {
        let own = own_clients();
        let mut outputs = lock(&self.sending.outputs);
        let Outputs { seq, lanes } = &mut *outputs;
        Ok(Box::new(lanes.open_destination(seq, port, &own)?))
    }
}

impl Drop for MidiSystem {
    fn drop(&mut self) {
        self.sending.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // The client closes with the last reference to `sending`.
    }
}

/// Listens to the MIDI sources for recording, note input and the
/// surfaces, telling them apart ([`SourceKey`]) and keeping each message's
/// time. Like the Mac's it has a client of its own, skips VizDAW's own
/// sources, and keeps that client and its input port for its whole life;
/// sources that come later are connected by [`SourceListener::reconnect`].
///
/// Its thread waits in `poll` on the client and a [`Wake`]; the sink is
/// called there, inside `catch_unwind`, and must not block.
pub struct SourceListener {
    seq: Arc<Mutex<AlsaSeq>>,
    connections: Connections,
    wake: Arc<Wake>,
    thread: Option<JoinHandle<()>>,
}

impl SourceListener {
    /// Opens client `name` and connects it to every source present now
    /// except VizDAW's own.
    pub fn connect_all(name: &str, sink: SourceSink) -> Result<SourceListener, BackendError> {
        SourceListener::connect(name, sink, false)
    }

    /// Like [`SourceListener::connect_all`] but listening only to VizDAW's
    /// own sources (tests only: a test plays into the listener without
    /// connecting any real device).
    #[doc(hidden)]
    pub fn connect_own_only(name: &str, sink: SourceSink) -> Result<SourceListener, BackendError> {
        SourceListener::connect(name, sink, true)
    }

    fn connect(
        name: &str,
        sink: SourceSink,
        own_only: bool,
    ) -> Result<SourceListener, BackendError> {
        let mut seq = AlsaSeq::open(name)?;
        let port = seq.make_port("VizDAW Record In", PortKind::Input)?;
        let fds = seq.poll_fds();
        if fds.is_empty() {
            return Err(BackendError::Os {
                call: "snd_seq_poll_descriptors",
                status: -libc::EINVAL,
            });
        }
        let connections = Connections::new(port, own_only, sink);
        let receiver = connections.receiver();
        let wake = Arc::new(Wake::new()?);
        let waiter = Waiter::new(fds, Arc::clone(&wake));
        let seq = Arc::new(Mutex::new(seq));
        let s = Arc::clone(&seq);
        let thread = std::thread::Builder::new()
            .name("vizdaw-midi-in".into())
            .spawn(move || listen(&s, &receiver, waiter))
            .map_err(|_| BackendError::Os {
                call: "spawn MIDI listener",
                status: -1,
            })?;
        let mut l = SourceListener {
            seq,
            connections,
            wake,
            thread: Some(thread),
        };
        l.reconnect();
        Ok(l)
    }

    /// Connects the sources that appeared since the last connect (and lets
    /// go of the ones gone, also those unplugged and plugged in again) on
    /// the same client and port; the ones still present under the same key
    /// stay connected untouched. Returns how many it connected.
    pub fn reconnect(&mut self) -> usize {
        self.reconnect_keeping(false).added
    }

    /// [`SourceListener::reconnect`]; with `keep` the sources connected
    /// already stay under their keys (`source_keys`).
    pub fn reconnect_keeping(&mut self, keep: bool) -> Rematch {
        let own = own_clients();
        let mut seq = lock(&self.seq);
        self.connections.reconnect(&mut *seq, &own, keep)
    }

    /// The sources it listens to.
    pub fn sources(&self) -> &[MidiPortInfo] {
        self.connections.sources()
    }

    /// Their keys, in the same order.
    pub fn keys(&self) -> Vec<SourceKey> {
        self.connections.keys()
    }

    /// How many received messages it dropped: SysEx longer than
    /// [`MAX_SOURCE_SYSEX`], and what an overflow of the input pool cost.
    pub fn dropped(&self) -> u64 {
        self.connections.dropped()
    }
}

/// Wake-ups in a row with input waiting and nothing read before the
/// listener throws the input away (about 10 ms, a millisecond apart).
const STALLED_WAKES: u32 = 10;

/// The client as the receiver reads it: counts what a wake-up read, and
/// with `lost` first says once that events were lost.
struct Reading<'a> {
    seq: &'a mut AlsaSeq,
    read: usize,
    lost: bool,
}

impl SeqInput for Reading<'_> {
    fn read(&mut self) -> Result<RawEvent<'_>, ReadError> {
        if std::mem::take(&mut self.lost) {
            return Err(ReadError::Overflow);
        }
        let r = self.seq.read();
        if r.is_ok() || r == Err(ReadError::Overflow) {
            self.read += 1;
        }
        r
    }
}

/// The listener's thread: at each wake-up reads both clocks once and
/// hands on every event that waits. A wake ends it; so does a sequencer
/// that went, with one line.
///
/// Input that waits but cannot be read (every read answers `-EAGAIN`: an
/// event longer than alsa-lib's buffer, which `INPUT_BUFFER_BYTES` should
/// make impossible) is not spun on: the thread sleeps a millisecond
/// between such wake-ups, and after [`STALLED_WAKES`] of them throws away
/// what waits (`snd_seq_drop_input`, all of it: alsa-lib can drop no
/// single event), counts it as one overflow and goes on listening.
fn listen(seq: &Mutex<AlsaSeq>, receiver: &Receiver, mut waiter: Waiter) {
    let mut stalled = 0;
    loop {
        let gone = match waiter.wait() {
            Waited::Woken => return,
            Waited::Failed(e) => {
                eprintln!("VizDAW: MIDI input stopped: {}", lock(seq).error_text(e));
                return;
            }
            Waited::Ready { gone } => gone,
        };
        let mut seq = lock(seq);
        let queue_now = seq.queue_ns();
        let now = now_ns();
        let mut input = Reading {
            seq: &mut seq,
            read: 0,
            lost: false,
        };
        if let Err(e) = receiver.receive(&mut input, now, queue_now) {
            eprintln!("VizDAW: MIDI input stopped: {}", seq.error_text(e));
            return;
        }
        if gone {
            eprintln!("VizDAW: MIDI input stopped: the sequencer closed");
            return;
        }
        stalled = if input.read > 0 { 0 } else { stalled + 1 };
        if stalled >= STALLED_WAKES {
            seq.drop_input();
            let mut lost = Reading {
                seq: &mut seq,
                read: 0,
                lost: true,
            };
            let _ = receiver.receive(&mut lost, now, queue_now);
            eprintln!("VizDAW: MIDI input that could not be read was thrown away");
            stalled = 0;
        } else if stalled > 0 {
            drop(seq);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Drop for SourceListener {
    fn drop(&mut self) {
        self.wake.wake();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // The client closes with the last reference to `seq`.
    }
}
