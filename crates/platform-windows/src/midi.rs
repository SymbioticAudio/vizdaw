//! MIDI by `platform_linux::midi`'s names, through WinMM.
//!
//! [`MidiSystem`] opens an output per destination played (`CALLBACK_NULL`)
//! and drains the engine's rings into them from its `"vizdaw-midi-out"`
//! thread, each millisecond, with the system timer at 1 ms. [`SourceListener`]
//! opens every input (`CALLBACK_THREAD`) to its `"vizdaw-midi-in"` thread,
//! whose message loop hands what comes to the sink. Sources go by name
//! (`core_engine::input::source_keys`): WinMM's device numbers shift when
//! a device goes. WinMM has no virtual ports: VizDAW's own source and the
//! test listener answer [`VIRTUAL_NOT_ON_WINDOWS`].

use crate::winmm::api::{self, TimerPeriod, WinmmIn, WinmmOut};
use crate::winmm::inbox::{SourceId, SysexBuf, rekey, unpack_short};
use crate::winmm::names::port_info;
use crate::winmm::outbox::{LaneOut, drain_all, lane, shutdown};
use core_engine::BackendError;
use core_engine::backend::{MidiBackend, MidiOut, MidiPortInfo};
use core_engine::input::{Rematch, SourceKey, port_key};
use core_engine::ports::match_port;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::Media::{
    MM_MIM_CLOSE, MM_MIM_DATA, MM_MIM_ERROR, MM_MIM_LONGDATA, MM_MIM_LONGERROR,
};

pub use crate::clock::now_ns;
pub use crate::winmm::inbox::MAX_SOURCE_SYSEX;
pub use crate::winmm::outbox::MIDI_RING_CAPACITY;

/// What VizDAW's own source (and a listener of only its own) answers.
pub const VIRTUAL_NOT_ON_WINDOWS: &str = "virtual MIDI ports are not available on Windows yet";

/// What the listener hands each message to, on its thread: the source's
/// key, its host time in ns and its bytes (a channel message, or a whole
/// SysEx). It must not block.
pub type SourceSink = Box<dyn Fn(SourceKey, u64, &[u8]) + Send + Sync>;

/// How often the sender drains its rings.
const DRAIN_EVERY: Duration = Duration::from_millis(1);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The named ports of a device list, with their device numbers.
fn named(names: Vec<String>) -> Vec<(u32, MidiPortInfo)> {
    (0u32..)
        .zip(names)
        .filter(|(_, n)| !n.is_empty())
        .map(|(i, n)| (i, port_info(&n)))
        .collect()
}

/// The destinations the app lists, with their references: [`port_key`] of
/// the name (WinMM has no lasting number of its own).
pub fn list_destination_refs() -> Vec<(u32, MidiPortInfo)> {
    let found = named(api::output_names()).into_iter();
    found
        .map(|(_, info)| (port_key(&info.name), info))
        .collect()
}

/// The destinations the app lists (named).
pub fn list_destinations() -> Vec<MidiPortInfo> {
    let found = named(api::output_names()).into_iter();
    found.map(|(_, info)| info).collect()
}

/// The sources a MIDI track's input picker offers (named).
pub fn list_sources() -> Vec<MidiPortInfo> {
    let found = named(api::input_names()).into_iter();
    found.map(|(_, info)| info).collect()
}

/// The open outputs, by name, and the rings drained into each.
#[derive(Default)]
struct Outputs {
    names: Vec<String>,
    outs: Vec<(WinmmOut, Vec<LaneOut>)>,
}

struct Sending {
    outputs: Mutex<Outputs>,
    stop: AtomicBool,
}

/// The outputs VizDAW plays and the sender thread that drains into them.
///
/// Dropping it ends the thread after a wait for what is due (at most half
/// a second; what is still ahead then is thrown away), All Notes Off and
/// sustain off on every output; then the outputs close (Linux's order).
/// Its owner drops it after the engine's sinks have stopped pushing.
pub struct MidiSystem {
    sending: Arc<Sending>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for MidiSystem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let outputs = lock(&self.sending.outputs).names.clone();
        f.debug_struct("MidiSystem")
            .field("outputs", &outputs)
            .finish_non_exhaustive()
    }
}

impl MidiSystem {
    /// Starts the sender thread. `_name` is the client name the other
    /// systems give: WinMM has none.
    pub fn new(_name: &str) -> Result<MidiSystem, BackendError> {
        let sending = Arc::new(Sending {
            outputs: Mutex::new(Outputs::default()),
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
            thread: Some(thread),
        })
    }
}

/// Drains every ring each millisecond, with the system timer at 1 ms; at
/// the stop, waits for what is due, silences and closes the outputs.
fn send_loop(s: &Sending) {
    let _period = TimerPeriod::one_ms();
    while !s.stop.load(Ordering::Acquire) {
        drain_all(&mut lock(&s.outputs).outs, now_ns());
        std::thread::sleep(DRAIN_EVERY);
    }
    let mut outputs = lock(&s.outputs);
    shutdown(&mut outputs.outs, now_ns, std::thread::sleep);
    // Each output closes as it goes.
    outputs.outs.clear();
    outputs.names.clear();
}

impl MidiBackend for MidiSystem {
    fn destinations(&self) -> Vec<MidiPortInfo> {
        list_destinations()
    }

    fn open_virtual_source(&mut self, _name: &str) -> Result<Box<dyn MidiOut>, BackendError> {
        Err(BackendError::Unavailable(VIRTUAL_NOT_ON_WINDOWS.into()))
    }

    /// A ring to the destination that `port`'s name means ([`match_port`],
    /// with WinMM's cut names), through the one output open to it.
    fn open_destination(&mut self, port: &MidiPortInfo) -> Result<Box<dyn MidiOut>, BackendError> {
        let all = named(api::output_names());
        let infos: Vec<MidiPortInfo> = all.iter().map(|(_, p)| p.clone()).collect();
        let index = match_port(&port.name, &infos).index();
        let (device, info) = index
            .and_then(|i| all.get(i))
            .ok_or(BackendError::NoDevice)?;
        let mut outputs = lock(&self.sending.outputs);
        let i = match outputs.names.iter().position(|n| *n == info.name) {
            Some(i) => i,
            None => {
                let out = WinmmOut::open(*device)?;
                outputs.names.push(info.name.clone());
                outputs.outs.push((out, Vec::new()));
                outputs.outs.len() - 1
            }
        };
        let (tx, rx) = lane(MIDI_RING_CAPACITY);
        let (_, lanes) = outputs.outs.get_mut(i).ok_or(BackendError::NoDevice)?;
        lanes.push(rx);
        Ok(Box::new(tx))
    }
}

impl Drop for MidiSystem {
    fn drop(&mut self) {
        self.sending.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// An open source the listener hears.
struct Route {
    id: SourceId,
    key: SourceKey,
    input: WinmmIn,
    sysex: SysexBuf,
    /// WinMM closed it (the device went): it is let go at the next
    /// reconnect.
    closed: bool,
}

struct Shared {
    /// The open sources. Every WinMM call on an input is made under this
    /// lock, so a buffer is never added back while its input closes.
    routes: Mutex<Vec<Route>>,
    /// Messages dropped: SysEx over [`MAX_SOURCE_SYSEX`], and those WinMM
    /// called invalid.
    dropped: AtomicU64,
    sink: SourceSink,
}

/// Listens to the MIDI sources for recording, note input and the
/// surfaces, telling them apart ([`SourceKey`]) and keeping each message's
/// time. Sources that come later are opened by
/// [`SourceListener::reconnect`].
///
/// Its thread waits in `GetMessageW`; the sink is called there, inside
/// `catch_unwind`, and must not block.
pub struct SourceListener {
    shared: Arc<Shared>,
    /// The listener thread's id, which the inputs post to.
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
    /// The open sources' names and keys, in the same order.
    ports: Vec<MidiPortInfo>,
    keys: Vec<SourceKey>,
}

impl std::fmt::Debug for SourceListener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceListener")
            .field("ports", &self.ports)
            .finish_non_exhaustive()
    }
}

impl SourceListener {
    /// Starts the listener's thread and opens every source present now.
    /// `_name`: the client name the other systems give; WinMM has none.
    pub fn connect_all(_name: &str, sink: SourceSink) -> Result<SourceListener, BackendError> {
        let shared = Arc::new(Shared {
            routes: Mutex::new(Vec::new()),
            dropped: AtomicU64::new(0),
            sink,
        });
        let (tid_tx, tid_rx) = std::sync::mpsc::channel();
        let s = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("vizdaw-midi-in".into())
            .spawn(move || {
                // The queue first: the inputs post to it from their open.
                api::make_queue();
                let _ = tid_tx.send(api::current_thread());
                listen(&s);
            })
            .map_err(|_| BackendError::Os {
                call: "spawn MIDI listener",
                status: -1,
            })?;
        let Ok(thread_id) = tid_rx.recv() else {
            let _ = thread.join();
            return Err(BackendError::Os {
                call: "start MIDI listener",
                status: -1,
            });
        };
        let mut l = SourceListener {
            shared,
            thread_id,
            thread: Some(thread),
            ports: Vec::new(),
            keys: Vec::new(),
        };
        l.reconnect();
        Ok(l)
    }

    /// Tests elsewhere play into VizDAW's own virtual source: WinMM has
    /// none.
    #[doc(hidden)]
    pub fn connect_own_only(
        _name: &str,
        _sink: SourceSink,
    ) -> Result<SourceListener, BackendError> {
        Err(BackendError::Unavailable(VIRTUAL_NOT_ON_WINDOWS.into()))
    }

    /// Opens the sources that appeared since the last time (and lets go of
    /// those gone, and of those WinMM closed when their device went); the
    /// ones still present under the same name stay open untouched. Returns
    /// how many it opened.
    pub fn reconnect(&mut self) -> usize {
        self.reconnect_keeping(false).added
    }

    /// [`SourceListener::reconnect`]; with `keep` the sources open already
    /// stay under their keys (`source_keys`).
    pub fn reconnect_keeping(&mut self, keep: bool) -> Rematch {
        let present = named(api::input_names());
        let infos: Vec<MidiPortInfo> = present.iter().map(|(_, p)| p.clone()).collect();
        let mut routes = lock(&self.shared.routes);
        let before = routes.len();
        routes.retain(|r| !r.closed);
        let lost = before - routes.len();
        let connected: Vec<(SourceId, SourceKey)> =
            routes.iter().map(|r| (r.id.clone(), r.key)).collect();
        let plan = rekey(&infos, &connected, keep);
        let mut found = plan.found;
        found.gone += lost;
        let gone: Vec<&SourceId> = (plan.close.iter())
            .filter_map(|&i| connected.get(i).map(|(id, _)| id))
            .collect();
        // Each closes as it is dropped, under the lock.
        routes.retain(|r| !gone.contains(&&r.id));
        let at = |id: &SourceId| plan.ids.iter().position(|p| p == id);
        for r in routes.iter_mut() {
            if let Some(key) = at(&r.id).and_then(|i| plan.keys.get(i)) {
                r.key = *key;
            }
        }
        for &i in &plan.open {
            let (Some((device, info)), Some(id), Some(key)) =
                (present.get(i), plan.ids.get(i), plan.keys.get(i))
            else {
                continue;
            };
            // Under the lock: the listener finds the route for the first
            // message the input posts.
            match WinmmIn::open(*device, self.thread_id) {
                Ok(input) => {
                    routes.push(Route {
                        id: id.clone(),
                        key: *key,
                        input,
                        sysex: SysexBuf::new(),
                        closed: false,
                    });
                    found.added += 1;
                }
                Err(e) => eprintln!("VizDAW: MIDI input {} did not open: {e}", info.name),
            }
        }
        routes.sort_by_key(|r| at(&r.id).unwrap_or(usize::MAX));
        self.ports = (routes.iter())
            .filter_map(|r| at(&r.id).and_then(|i| infos.get(i).cloned()))
            .collect();
        self.keys = routes.iter().map(|r| r.key).collect();
        found
    }

    /// The sources it listens to.
    pub fn sources(&self) -> &[MidiPortInfo] {
        &self.ports
    }

    /// Their keys, in the same order.
    pub fn keys(&self) -> Vec<SourceKey> {
        self.keys.clone()
    }

    /// How many received messages it dropped: SysEx longer than
    /// [`MAX_SOURCE_SYSEX`], and those WinMM called invalid.
    pub fn dropped(&self) -> u64 {
        self.shared.dropped.load(Ordering::Relaxed)
    }
}

/// The listener's thread: hands on what each input posts until `WM_QUIT`.
/// Channel messages and SysEx go to the sink; system messages are dropped,
/// as on the Mac and Linux. A message of an input no longer open is not
/// touched.
fn listen(shared: &Shared) {
    while let Some(m) = api::next_message() {
        // The message's host time is when this thread reads it, on the QPC
        // clock. `CALLBACK_THREAD` messages carry no WinMM timestamp (only a
        // callback function gets one), and `MSG.time` is `GetTickCount`'s,
        // which steps in system ticks (~15.6 ms): stamped from it, notes
        // would land up to a tick early by a varying amount.
        let at = now_ns();
        let mut routes = lock(&shared.routes);
        let Some(r) = routes.iter_mut().find(|r| r.input.handle() == m.wparam) else {
            continue;
        };
        let key = r.key;
        let deliver = |bytes: &[u8]| {
            // A panic must not end the listener, nor poison its lock.
            let _ = catch_unwind(AssertUnwindSafe(|| (shared.sink)(key, at, bytes)));
        };
        match m.message {
            MM_MIM_DATA => {
                if let Some((bytes, n)) = unpack_short(m.lparam as u32)
                    && matches!(bytes, [0x80..=0xEF, ..])
                {
                    deliver(bytes.get(..n).unwrap_or(&[]));
                }
            }
            MM_MIM_LONGDATA => {
                let before = r.sysex.dropped();
                let sysex = &mut r.sysex;
                r.input.take_long(m.lparam, |chunk| {
                    if let Some(msg) = sysex.push(chunk) {
                        deliver(msg);
                    }
                });
                let more = r.sysex.dropped() - before;
                shared.dropped.fetch_add(more, Ordering::Relaxed);
            }
            MM_MIM_ERROR => {
                shared.dropped.fetch_add(1, Ordering::Relaxed);
            }
            MM_MIM_LONGERROR => {
                shared.dropped.fetch_add(1, Ordering::Relaxed);
                r.input.take_long(m.lparam, |_| {});
            }
            MM_MIM_CLOSE => r.closed = true,
            _ => {}
        }
    }
}

impl Drop for SourceListener {
    fn drop(&mut self) {
        // Every input closes first (stopped, reset, its buffers
        // unprepared), under the lock; what they post after is ignored.
        lock(&self.shared.routes).clear();
        if let Some(t) = self.thread.take() {
            // A full queue refuses the post: it is tried again until the
            // thread has read enough to take it.
            while !api::post_quit(self.thread_id) && !t.is_finished() {
                std::thread::sleep(Duration::from_millis(1));
            }
            let _ = t.join();
        }
    }
}
