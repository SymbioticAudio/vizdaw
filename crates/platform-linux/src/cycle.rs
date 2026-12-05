//! The graph's cycle: the renderer's slot, the time arithmetic and what the
//! cycles say the graph runs at, with no PipeWire under them.

use crate::pipewire::pod::{Latency, LatencyPart};
use core_engine::backend::{BlockTime, InputBlock, MAX_INPUT_CHANNELS};
use core_engine::devices::audible_ns;
use core_engine::render::{Faults, Renderer};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// A cycle's time, from the graph's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// Which clock it is: the driver's.
    pub id: u32,
    /// When the cycle began (`CLOCK_MONOTONIC`).
    pub nsec: u64,
    /// The graph's sample rate.
    pub rate: u32,
    /// The clock's frame at the start of the cycle.
    pub position: u64,
    /// The cycle's frames.
    pub duration: u32,
}

/// What a cycle needs of the renderer: the seam it is tested through.
pub trait Render: Send {
    /// The rate it renders at. // RT
    fn sample_rate(&self) -> f64;
    /// The most frames it takes at once.
    fn max_frames(&self) -> u32;
    /// Sets fault bits. // RT
    fn raise(&self, f: Faults);
    /// Renders one block, as [`Renderer::process_input`]. // RT
    fn render(
        &mut self,
        out: &mut [&mut [f32]],
        frames: u32,
        time: BlockTime,
        input: InputBlock<'_>,
    );
}

impl Render for Renderer {
    fn sample_rate(&self) -> f64 {
        self.config().sample_rate
    }
    fn max_frames(&self) -> u32 {
        self.config().max_frames
    }
    fn raise(&self, f: Faults) {
        Renderer::raise(self, f);
    }
    fn render(
        &mut self,
        out: &mut [&mut [f32]],
        frames: u32,
        time: BlockTime,
        input: InputBlock<'_>,
    ) {
        self.process_input(out, frames, time, input);
    }
}

/// What the cycles own while the stream runs.
pub struct RtContext<R = Renderer> {
    renderer: R,
    /// The size of each buffer below, and the most that is rendered at once.
    max_frames: u32,
    /// Left and right.
    outputs: [Box<[f32]>; 2],
    /// One for each input channel.
    inputs: Box<[Box<[f32]>]>,
    /// After a panic: silent for good.
    poisoned: bool,
    /// The clock and position that the next cycle should have.
    expected: Option<(u32, u64)>,
}

impl<R: Render> RtContext<R> {
    /// With buffers for `inputs` channels (at most `MAX_INPUT_CHANNELS`).
    pub fn new(renderer: R, inputs: usize) -> RtContext<R> {
        let max_frames = renderer.max_frames().max(1);
        let buffer = || vec![0.0; max_frames as usize].into_boxed_slice();
        RtContext {
            renderer,
            max_frames,
            outputs: [buffer(), buffer()],
            inputs: (0..inputs.min(MAX_INPUT_CHANNELS))
                .map(|_| buffer())
                .collect(),
            poisoned: false,
            expected: None,
        }
    }

    /// The renderer, off the audio thread.
    pub fn into_renderer(self) -> R {
        self.renderer
    }
}

/// Nothing is in the slot.
const EMPTY: u32 = 0;
/// A context waits for the next cycle.
const IDLE: u32 = 1;
/// A cycle uses the context.
const RENDERING: u32 = 2;
/// A `put` or a `take` is at work: no cycle may begin to use the context, and
/// one that still does gives it back by `RETURNED`.
const STOPPING: u32 = 3;
/// The context is the `take`'s.
const RETURNED: u32 = 4;
/// A `take` gave up. A cycle may be using the context for ever.
const DEAD: u32 = 5;

/// Where the cycles find the renderer, and `stop` gets it back.
///
/// Every step from one state to another is a compare-exchange, so a late
/// cycle can't put its context over the next one. Once a [`Slot::take`] has
/// given up the slot is dead: it takes no other context and gives none back.
/// What it still holds is freed with it. Its owner drops it only when no
/// cycle can run any more, and not on the audio thread.
pub struct Slot<R = Renderer> {
    state: AtomicU32,
    /// Changed only by who took the state to `STOPPING` or `RETURNED`.
    ctx: AtomicPtr<RtContext<R>>,
}

impl<R> Default for Slot<R> {
    fn default() -> Slot<R> {
        Slot {
            state: AtomicU32::new(EMPTY),
            ctx: AtomicPtr::new(ptr::null_mut()),
        }
    }
}

impl<R> std::fmt::Debug for Slot<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Slot")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl<R> Slot<R> {
    /// Takes the state from `from` to `to`, if it is `from`. // RT
    fn step(&self, from: u32, to: u32) -> bool {
        self.state
            .compare_exchange(from, to, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    }
}

impl<R: Render> Slot<R> {
    /// Gives the cycles a context. One that the slot can't take comes back:
    /// there is another, or the slot is dead.
    pub fn put(&self, mut ctx: Box<RtContext<R>>) -> Result<(), Box<RtContext<R>>> {
        if !self.step(EMPTY, STOPPING) {
            return Err(ctx);
        }
        // The clock ran on while the stream stood still.
        ctx.expected = None;
        self.ctx.store(Box::into_raw(ctx), Ordering::Relaxed);
        self.state.store(IDLE, Ordering::Release);
        Ok(())
    }

    /// Off the audio thread: takes the context back, and waits at most
    /// `limit` for a cycle that uses it. `None`: there was none, or the limit
    /// passed and the slot is dead from now on.
    pub fn take(&self, limit: Duration) -> Option<Box<RtContext<R>>> {
        let start = Instant::now();
        while !self.step(IDLE, RETURNED) {
            if self.step(RENDERING, STOPPING) {
                while self.state.load(Ordering::Acquire) != RETURNED {
                    if start.elapsed() >= limit && self.step(STOPPING, DEAD) {
                        return None;
                    }
                    std::thread::sleep(Duration::from_micros(100));
                }
                break;
            }
            // A cycle may have begun or ended between the two steps.
            if !matches!(self.state.load(Ordering::Relaxed), IDLE | RENDERING) {
                return None;
            }
        }
        let ctx = self.ctx.swap(ptr::null_mut(), Ordering::Relaxed);
        self.state.store(EMPTY, Ordering::Release);
        // SAFETY: from `put`'s `Box::into_raw`, and taken out of the slot once:
        // only the one `take` that took the state to `RETURNED`, or to
        // `STOPPING` and saw `RETURNED`, gets here, and no cycle uses the
        // context in that state.
        (!ctx.is_null()).then(|| unsafe { Box::from_raw(ctx) })
    }

    /// Gives `f` the context, if it is there for a cycle. // RT
    fn with(&self, f: impl FnOnce(&mut RtContext<R>)) {
        if !self.step(IDLE, RENDERING) {
            return;
        }
        // SAFETY: the context is a live box from `put` and, until one of the
        // steps below, only this cycle's: `take` frees it only after one, and
        // drop needs the whole slot.
        if let Some(ctx) = unsafe { self.ctx.load(Ordering::Relaxed).as_mut() } {
            f(ctx);
        }
        if !self.step(RENDERING, IDLE) {
            // `take` waits for it. In a dead slot nobody does.
            self.step(STOPPING, RETURNED);
        }
    }
}

impl<R> Drop for Slot<R> {
    fn drop(&mut self) {
        let ctx = *self.ctx.get_mut();
        if !ctx.is_null() {
            // SAFETY: from `put`'s `Box::into_raw` and not taken back; no
            // cycle can be in it, for the slot is ours alone.
            drop(unsafe { Box::from_raw(ctx) });
        }
    }
}

/// One of our node's ports, by its place among those of its direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Port {
    /// An output: 0 is left, 1 is right.
    Output(usize),
    /// An input channel.
    Input(usize),
}

/// How far our ports are from the devices. It is kept as the ports report it,
/// because a device's is a number of buffers: PipeWire sends nothing when the
/// block changes, so each cycle works out the frames for its own.
#[derive(Debug)]
pub struct Latencies {
    playback: [PortLatency; 2],
    capture: [PortLatency; MAX_INPUT_CHANNELS],
}

impl Default for Latencies {
    fn default() -> Latencies {
        Latencies {
            playback: Default::default(),
            capture: std::array::from_fn(|_| PortLatency::default()),
        }
    }
}

impl Latencies {
    /// Keeps what `port` reports. An output's way to the device is direction
    /// Input, an input's is Output: the other one is left out. With several
    /// links on a port the greatest counts, which is the device's: another
    /// program's link takes less.
    pub fn set(&self, port: Port, latency: &Latency) {
        let (cell, input) = match port {
            Port::Output(k) => (self.playback.get(k), true),
            Port::Input(k) => (self.capture.get(k), false),
        };
        if let Some(cell) = cell.filter(|_| latency.input == input) {
            cell.store(&latency.max);
        }
    }

    /// From a cycle's time until its first frame is heard, in frames. // RT
    pub fn playback(&self, buffer: u32, rate: u32) -> u32 {
        greatest(&self.playback, buffer, rate)
    }

    /// From the capture of a cycle's first input frame until its time, in
    /// frames, over the first `inputs` channels. // RT
    pub fn capture(&self, inputs: usize, buffer: u32, rate: u32) -> u32 {
        let used = self.capture.get(..inputs).unwrap_or(&self.capture);
        greatest(used, buffer, rate)
    }
}

/// The greatest of the ports' latencies in frames. // RT
fn greatest(ports: &[PortLatency], buffer: u32, rate: u32) -> u32 {
    let frames = ports.iter().map(|p| p.load().frames(buffer, rate));
    frames.max().unwrap_or(0)
}

/// A `LatencyPart` that a cycle reads while it may change. The buffers and
/// the frames are one number, so a cycle never sees one old and one new.
#[derive(Debug, Default)]
struct PortLatency {
    /// `quantum`'s bits above `rate`'s.
    quantum_rate: AtomicU64,
    ns: AtomicI64,
}

impl PortLatency {
    fn store(&self, part: &LatencyPart) {
        let quantum = u64::from(part.quantum.to_bits()) << 32;
        let rate = u64::from(part.rate as u32);
        self.quantum_rate.store(quantum | rate, Ordering::Relaxed);
        self.ns.store(part.ns, Ordering::Relaxed);
    }

    /// // RT
    fn load(&self) -> LatencyPart {
        let both = self.quantum_rate.load(Ordering::Relaxed);
        LatencyPart {
            quantum: f32::from_bits((both >> 32) as u32),
            rate: both as u32 as i32,
            ns: self.ns.load(Ordering::Relaxed),
        }
    }
}

/// A device's own part of a latency: without the buffer that
/// `InputInfo::round_trip_frames` adds for each direction.
pub fn device_part(total: u32, buffer: u32) -> u32 {
    total.saturating_sub(buffer)
}

/// What the graph runs at, by its cycles. Before our links are active the
/// filter runs on another driver, at that one's rate and block: those cycles
/// don't count.
#[derive(Debug, Default)]
pub struct Watch {
    linked: AtomicBool,
    /// The last cycle's clock; the cycles' own.
    id: AtomicU32,
    /// From the top: 16 bits for the cycles in a row with one clock, rate and
    /// block, 24 for that rate, 24 for that block.
    seen: AtomicU64,
}

const BITS: u32 = 24;
const MASK: u32 = (1 << BITS) - 1;

impl Watch {
    /// From now on cycles count.
    pub fn links_are_active(&self) {
        self.linked.store(true, Ordering::Relaxed);
    }

    /// Notes a cycle, also one with no renderer. One thread calls it. // RT
    pub fn cycle(&self, clock: &Clock) {
        if !self.linked.load(Ordering::Relaxed) {
            return;
        }
        let (rate, duration) = (clock.rate.min(MASK), clock.duration.min(MASK));
        let now = u64::from(rate) << BITS | u64::from(duration);
        let seen = self.seen.load(Ordering::Relaxed);
        let same_clock = self.id.swap(clock.id, Ordering::Relaxed) == clock.id;
        let count = if rate == 0 || duration == 0 {
            0
        } else if same_clock && seen & ((1 << (2 * BITS)) - 1) == now {
            ((seen >> (2 * BITS)) as u16).saturating_add(1)
        } else {
            1
        };
        self.seen
            .store(u64::from(count) << (2 * BITS) | now, Ordering::Relaxed);
    }

    /// The rate and the block, once the last `cycles` cycles (at least one)
    /// had the same, by the same clock.
    pub fn settled(&self, cycles: u16) -> Option<(u32, u32)> {
        let seen = self.seen.load(Ordering::Relaxed);
        let count = (seen >> (2 * BITS)) as u16;
        let (rate, duration) = ((seen >> BITS) as u32 & MASK, seen as u32 & MASK);
        (count >= cycles.max(1)).then_some((rate, duration))
    }
}

/// Zeroes every output. // RT
pub fn silence(outs: &mut [Option<&mut [f32]>; 2]) {
    for out in outs.iter_mut().flatten() {
        out.fill(0.0);
    }
}

/// One graph cycle. `outs` (left, right) and `ins` are planar, `None` for a
/// port with no buffer. A buffer may be shorter than the cycle: an output is
/// filled to its end, an input is silence from there. With no renderer, or
/// one that has panicked, it is silence. // RT
pub fn run<R: Render>(
    slot: &Slot<R>,
    clock: &Clock,
    lat: &Latencies,
    outs: &mut [Option<&mut [f32]>; 2],
    ins: &[Option<&[f32]>],
) {
    silence(outs);
    if clock.duration == 0 {
        return;
    }
    slot.with(|ctx| {
        if ctx.poisoned {
            return;
        }
        let ok = catch_unwind(AssertUnwindSafe(|| render(ctx, clock, lat, outs, ins))).is_ok();
        if !ok {
            // Never unwind into PipeWire: go silent for good and report.
            ctx.poisoned = true;
            ctx.renderer.raise(Faults::PANIC);
            silence(outs);
        }
    });
}

/// Renders the cycle, in pieces of at most what the renderer takes. // RT
fn render<R: Render>(
    ctx: &mut RtContext<R>,
    clock: &Clock,
    lat: &Latencies,
    outs: &mut [Option<&mut [f32]>; 2],
    ins: &[Option<&[f32]>],
) {
    // Cycles are missing between this one and the last of the same clock.
    let next = clock.position.wrapping_add(u64::from(clock.duration));
    let expected = ctx.expected.replace((clock.id, next));
    if expected.is_some_and(|(id, at)| id == clock.id && at != clock.position) {
        ctx.renderer.raise(Faults::XRUN);
    }
    let sample_rate = match clock.rate {
        0 => ctx.renderer.sample_rate(),
        rate => f64::from(rate),
    };
    let playback = lat.playback(clock.duration, clock.rate);
    let inputs = ctx.inputs.len();
    let capture = lat.capture(inputs, clock.duration, clock.rate);
    let mut done = 0;
    while done < clock.duration {
        let frames = (clock.duration - done).min(ctx.max_frames);
        let (from, n) = (done as usize, frames as usize);
        let mut channels: [&[f32]; MAX_INPUT_CHANNELS] = [&[]; MAX_INPUT_CHANNELS];
        for (k, (own, channel)) in ctx.inputs.iter_mut().zip(&mut channels).enumerate() {
            let theirs = ins.get(k).copied().flatten();
            let mut theirs = theirs.and_then(|i| i.get(from..)).unwrap_or(&[]).iter();
            let own = own.get_mut(..n).unwrap_or_default();
            for x in own.iter_mut() {
                *x = theirs.next().copied().unwrap_or(0.0);
            }
            *channel = own;
        }
        let [left, right] = &mut ctx.outputs;
        let mut own = [left, right].map(|o| o.get_mut(..n).unwrap_or_default());
        ctx.renderer.render(
            &mut own,
            frames,
            BlockTime {
                // MIDI leaves at the time this block is heard.
                host_time_ns: audible_ns(clock.nsec, playback.saturating_add(done), sample_rate),
                sample_rate,
            },
            InputBlock {
                channels: channels.get(..inputs).unwrap_or(&[]),
                delay_frames: i64::from(playback) + i64::from(capture),
            },
        );
        for (out, own) in outs.iter_mut().zip(&own) {
            let out = out.as_deref_mut().and_then(|o| o.get_mut(from..));
            for (x, own) in out.unwrap_or_default().iter_mut().zip(own.iter()) {
                *x = *own;
            }
        }
        done += frames;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipewire::pod::LatencyPart;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use std::thread;

    const RATE: u32 = 48_000;

    /// One call of the renderer.
    #[derive(Debug, Clone, PartialEq)]
    struct Call {
        frames: u32,
        time_ns: u64,
        delay: i64,
        inputs: Vec<Vec<f32>>,
    }

    /// What a test keeps of a fake renderer.
    #[derive(Clone, Default)]
    struct Probe {
        renders: Arc<AtomicUsize>,
        faults: Arc<AtomicU32>,
        xruns: Arc<AtomicUsize>,
        /// The thread that dropped it.
        dropped: Arc<std::sync::Mutex<Option<thread::ThreadId>>>,
        /// While set, `render` does not come back.
        held: Arc<AtomicBool>,
    }

    impl Probe {
        fn renders(&self) -> usize {
            self.renders.load(Ordering::Relaxed)
        }
        fn xruns(&self) -> usize {
            self.xruns.load(Ordering::Relaxed)
        }
        /// Waits until it has rendered (or begun to) `n` times.
        fn wait(&self, n: usize) {
            until(|| self.renders() >= n);
        }
    }

    fn until(done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(20), "a hang");
            thread::yield_now();
        }
    }

    /// Writes the numbers of the frames it has rendered, the left channel's
    /// from 1 and the right's as their negatives.
    struct Fake {
        max_frames: u32,
        at: u32,
        calls: Vec<Call>,
        keep_calls: bool,
        panics: bool,
        probe: Probe,
        /// All equal outside `render`.
        work: [u64; 64],
    }

    impl Fake {
        fn new(max_frames: u32) -> Fake {
            Fake {
                max_frames,
                at: 0,
                calls: Vec::new(),
                keep_calls: true,
                panics: false,
                probe: Probe::default(),
                work: [0; 64],
            }
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            *self.probe.dropped.lock().unwrap() = Some(thread::current().id());
        }
    }

    impl Render for Fake {
        fn sample_rate(&self) -> f64 {
            f64::from(RATE)
        }
        fn max_frames(&self) -> u32 {
            self.max_frames
        }
        fn raise(&self, f: Faults) {
            self.probe.faults.fetch_or(f.0, Ordering::Relaxed);
            if f == Faults::XRUN {
                self.probe.xruns.fetch_add(1, Ordering::Relaxed);
            }
        }
        fn render(
            &mut self,
            out: &mut [&mut [f32]],
            frames: u32,
            time: BlockTime,
            input: InputBlock<'_>,
        ) {
            self.probe.renders.fetch_add(1, Ordering::Relaxed);
            while self.probe.held.load(Ordering::Relaxed) {
                thread::yield_now();
            }
            assert!(!self.panics, "the test's panic");
            let before = self.work[0];
            for w in &mut self.work {
                assert_eq!(*w, before, "two cycles in one renderer");
                *w += 1;
            }
            assert_eq!(out.len(), 2);
            for (ch, sign) in out.iter_mut().zip([1.0, -1.0]) {
                assert_eq!(ch.len(), frames as usize);
                for (k, x) in (1..).zip(ch.iter_mut()) {
                    *x = sign * (self.at + k) as f32;
                }
            }
            self.at += frames;
            if self.keep_calls {
                self.calls.push(Call {
                    frames,
                    time_ns: time.host_time_ns,
                    delay: input.delay_frames,
                    inputs: input.channels.iter().map(|c| c.to_vec()).collect(),
                });
            }
        }
    }

    /// A slot with `fake` in it, taking `inputs` channels.
    fn slot(fake: Fake, inputs: usize) -> Slot<Fake> {
        let slot = Slot::default();
        assert!(slot.put(Box::new(RtContext::new(fake, inputs))).is_ok());
        slot
    }

    /// The renderer out of the slot.
    fn taken(slot: &Slot<Fake>) -> Fake {
        slot.take(Duration::from_secs(5)).unwrap().into_renderer()
    }

    fn clock(position: u64, duration: u32) -> Clock {
        Clock {
            id: 7,
            nsec: 1_000_000_000,
            rate: RATE,
            position,
            duration,
        }
    }

    /// One cycle without input, into buffers of its length full of noise.
    fn cycle(slot: &Slot<Fake>, clock: &Clock, lat: &Latencies) -> [Vec<f32>; 2] {
        let n = clock.duration as usize;
        let (mut l, mut r) = (vec![9.0; n], vec![9.0; n]);
        run(slot, clock, lat, &mut [Some(&mut l), Some(&mut r)], &[]);
        [l, r]
    }

    /// `direction`'s latency, the least and the greatest.
    fn latency(input: bool, min: (f32, i32), max: (f32, i32)) -> Latency {
        let part = |(quantum, rate)| LatencyPart {
            quantum,
            rate,
            ns: 0,
        };
        Latency {
            input,
            min: part(min),
            max: part(max),
        }
    }

    fn both(input: bool, quantum: f32, rate: i32) -> Latency {
        latency(input, (quantum, rate), (quantum, rate))
    }

    /// What a sink and a source with these headrooms report.
    fn device_latencies(sink: i32, source: i32) -> Latencies {
        let lat = Latencies::default();
        for k in 0..2 {
            lat.set(Port::Output(k), &both(true, 1.0, sink));
            lat.set(Port::Input(k), &both(false, 1.0, source));
        }
        lat
    }

    #[test]
    fn latency_is_split_so_the_round_trip_is_right() {
        let lat = device_latencies(48, 32);
        let (playback, capture) = (lat.playback(128, RATE), lat.capture(2, 128, RATE));
        assert_eq!((playback, capture), (176, 160));
        let parts = (device_part(playback, 128), device_part(capture, 128));
        assert_eq!(parts, (48, 32));
        assert_eq!(parts.0 + parts.1 + 2 * 128, 336);
        assert_eq!(device_part(100, 128), 0, "less than a buffer");

        let slot = slot(Fake::new(4096), 2);
        cycle(&slot, &clock(0, 128), &lat);
        let call = taken(&slot).calls.remove(0);
        assert_eq!(call.delay, 336);
        // 176 frames after the cycle's time.
        assert_eq!(call.time_ns, 1_000_000_000 + 3_666_667);
    }

    #[test]
    fn a_new_block_size_moves_the_latency() {
        let lat = device_latencies(48, 32);
        let slot = slot(Fake::new(4096), 1);
        cycle(&slot, &clock(0, 128), &lat);
        assert_eq!(lat.playback(128, RATE), 176);
        // The same pods: PipeWire sends none for a new block size.
        cycle(&slot, &clock(128, 1024), &lat);
        assert_eq!(lat.playback(1024, RATE), 1072);
        let delays: Vec<i64> = taken(&slot).calls.iter().map(|c| c.delay).collect();
        assert_eq!(delays, [2 * 128 + 48 + 32, 2 * 1024 + 48 + 32]);
    }

    #[test]
    fn an_extra_link_does_not_move_the_take() {
        // A recorder on our outputs takes no time: the least is 0.
        let lat = Latencies::default();
        let shared = latency(true, (0.0, 0), (1.0, 48));
        lat.set(Port::Output(0), &shared);
        assert_eq!(lat.playback(128, RATE), 176);
        // The other port has only the recorder, or nothing yet.
        lat.set(Port::Output(1), &both(true, 0.0, 0));
        assert_eq!(lat.playback(128, RATE), 176);
        lat.set(Port::Output(0), &both(true, 0.0, 0));
        lat.set(Port::Output(1), &shared);
        assert_eq!(lat.playback(128, RATE), 176);
        // A port's own direction is not how far it is from the device.
        lat.set(Port::Output(1), &both(false, 5.0, 5));
        lat.set(Port::Input(0), &both(true, 5.0, 5));
        assert_eq!(lat.playback(128, RATE), 176);
        assert_eq!(lat.capture(64, 128, RATE), 0);
        // Only the inputs in use.
        lat.set(Port::Input(1), &both(false, 1.0, 0));
        assert_eq!(lat.capture(1, 128, RATE), 0);
        assert_eq!(lat.capture(2, 128, RATE), 128);
        // There is no such port.
        lat.set(Port::Output(2), &both(true, 9.0, 0));
        lat.set(Port::Input(64), &both(false, 9.0, 0));
        assert_eq!(lat.playback(128, RATE), 176);
        assert_eq!(lat.capture(usize::MAX, 128, RATE), 128);
        // Nanoseconds count too.
        let ns = LatencyPart {
            quantum: 0.0,
            rate: -8,
            ns: 1_000_000,
        };
        let (min, max) = (LatencyPart::default(), ns);
        lat.set(
            Port::Output(1),
            &Latency {
                input: true,
                min,
                max,
            },
        );
        assert_eq!(lat.playback(0, RATE), 40);
    }

    #[test]
    fn a_long_cycle_is_rendered_in_pieces() {
        let lat = device_latencies(0, 0);
        let slot = slot(Fake::new(4096), 1);
        let (mut l, mut r) = (vec![9.0; 10_000], vec![9.0; 10_000]);
        let input: Vec<f32> = (0..10_000).map(|k| k as f32).collect();
        run(
            &slot,
            &clock(0, 10_000),
            &lat,
            &mut [Some(&mut l), Some(&mut r)],
            &[Some(&input)],
        );
        let whole: Vec<f32> = (1..=10_000).map(|k| k as f32).collect();
        assert!(l == whole, "the left output is whole");
        assert!(r.iter().zip(&whole).all(|(r, w)| *r == -w), "and the right");

        let calls = taken(&slot).calls.clone();
        let frames: Vec<u32> = calls.iter().map(|c| c.frames).collect();
        assert_eq!(frames, [4096, 4096, 1808]);
        let first = 1_000_000_000 + 10_000 * 1_000_000_000 / u64::from(RATE);
        for (k, call) in (0u64..).zip(&calls) {
            let at = k * 4096 * 1_000_000_000 / u64::from(RATE);
            assert!(call.time_ns.abs_diff(first + at) <= 1, "{}", call.time_ns);
            assert_eq!(call.delay, 20_000);
            let from = k as usize * 4096;
            let piece = &input[from..from + call.frames as usize];
            assert!(call.inputs[0] == piece, "the input of piece {k}");
        }
        assert_eq!(calls.len(), 3);
    }

    #[test]
    fn a_jump_in_the_clock_is_an_xrun() {
        let lat = Latencies::default();
        let fake = Fake::new(4096);
        let probe = fake.probe.clone();
        let slot = slot(fake, 0);
        cycle(&slot, &clock(0, 128), &lat);
        cycle(&slot, &clock(128, 128), &lat);
        assert_eq!(probe.xruns(), 0);
        cycle(&slot, &clock(384, 128), &lat);
        assert_eq!(probe.xruns(), 1);
        // After it, and through another block size, all is well.
        cycle(&slot, &clock(512, 64), &lat);
        cycle(&slot, &clock(576, 256), &lat);
        assert_eq!((probe.xruns(), probe.renders()), (1, 5));
    }

    #[test]
    fn another_clock_is_not_an_xrun() {
        let lat = Latencies::default();
        let fake = Fake::new(4096);
        let probe = fake.probe.clone();
        let slot = slot(fake, 0);
        cycle(&slot, &clock(0, 128), &lat);
        let sink = |position| Clock {
            id: 8,
            ..clock(position, 128)
        };
        cycle(&slot, &sink(90_000), &lat);
        cycle(&slot, &sink(90_128), &lat);
        assert_eq!(probe.xruns(), 0);
        // Nor is the time between a stop and a start.
        let ctx = slot.take(Duration::ZERO).unwrap();
        assert!(slot.put(ctx).is_ok());
        cycle(&slot, &sink(200_000), &lat);
        assert_eq!(probe.xruns(), 0);
        cycle(&slot, &sink(0), &lat);
        assert_eq!(probe.xruns(), 1, "the check still works");
    }

    #[test]
    fn a_port_without_a_buffer_is_silence() {
        let lat = Latencies::default();
        let slot = slot(Fake::new(4096), 3);
        let (mut l, mut r) = ([9.0; 4], [9.0; 4]);
        run(
            &slot,
            &clock(0, 4),
            &lat,
            &mut [Some(&mut l), Some(&mut r)],
            &[Some(&[1.0; 4]), Some(&[2.0; 4]), Some(&[3.0; 4])],
        );
        // No right output, no second input, a third that isn't there.
        run(
            &slot,
            &clock(4, 4),
            &lat,
            &mut [Some(&mut l), None],
            &[Some(&[4.0; 4]), None],
        );
        assert_eq!(l, [5.0, 6.0, 7.0, 8.0], "the left one is still heard");
        // No output at all, and more inputs than the stream has.
        let more = [Some(&[5.0f32; 4][..]); 4];
        run(&slot, &clock(8, 4), &lat, &mut [None, None], &more);
        let calls = taken(&slot).calls.clone();
        assert_eq!(calls[0].inputs, [[1.0; 4], [2.0; 4], [3.0; 4]]);
        assert_eq!(calls[1].inputs, [[4.0; 4], [0.0; 4], [0.0; 4]]);
        assert_eq!(calls[2].inputs, [[5.0; 4]; 3]);
    }

    #[test]
    fn a_short_buffer_is_filled_to_its_end() {
        let lat = Latencies::default();
        let slot = slot(Fake::new(4), 2);
        // 10 frames in pieces of 4: the left buffer ends inside the second
        // piece, the right one is longer than the cycle.
        let (mut l, mut r) = ([9.0; 8], [9.0; 12]);
        let short = [1.0; 6];
        run(
            &slot,
            &clock(0, 10),
            &lat,
            &mut [Some(&mut l[..6]), Some(&mut r)],
            &[Some(&short), Some(&[2.0; 12])],
        );
        assert_eq!(l, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 9.0, 9.0]);
        assert_eq!(r[..4], [-1.0, -2.0, -3.0, -4.0]);
        assert_eq!(r[8..], [-9.0, -10.0, 0.0, 0.0]);
        let calls = taken(&slot).calls.clone();
        assert_eq!(calls[1].inputs, [[1.0, 1.0, 0.0, 0.0], [2.0; 4]]);
        assert_eq!(calls[2].inputs, [[0.0; 2], [2.0; 2]]);
    }

    #[test]
    fn nothing_to_render_is_silence() {
        let lat = Latencies::default();
        let empty = Slot::<Fake>::default();
        assert_eq!(cycle(&empty, &clock(0, 8), &lat), [[0.0; 8], [0.0; 8]]);
        assert!(empty.take(Duration::ZERO).is_none());

        // An empty `take` hurts nothing. A cycle of no frames renders none.
        let slot = empty;
        assert!(slot.put(Box::new(RtContext::new(Fake::new(0), 0))).is_ok());
        let mut l = [9.0; 4];
        run(&slot, &clock(0, 0), &lat, &mut [Some(&mut l), None], &[]);
        assert_eq!(l, [0.0; 4]);
        // A renderer that takes no frames at all is no endless loop.
        cycle(&slot, &clock(0, 2), &lat);
        assert_eq!(taken(&slot).calls.len(), 2);
    }

    #[test]
    fn a_second_renderer_is_refused() {
        let slot = slot(Fake::new(1), 0);
        let mut second = Fake::new(2);
        second.at = 77;
        let back = slot.put(Box::new(RtContext::new(second, 0))).err().unwrap();
        assert_eq!(back.into_renderer().at, 77);
        assert_eq!(taken(&slot).at, 0);
    }

    /// Calls `f` at the end, also when the test fails: no thread runs on.
    fn at_end<F: Fn()>(f: F) -> impl Drop {
        struct Guard<F: Fn()>(F);
        impl<F: Fn()> Drop for Guard<F> {
            fn drop(&mut self) {
                (self.0)();
            }
        }
        Guard(f)
    }

    #[test]
    fn stop_gets_the_renderer_while_cycles_run() {
        let (slot, lat) = (Slot::<Fake>::default(), Latencies::default());
        let (stop, cycles) = (AtomicBool::new(false), AtomicUsize::new(0));
        thread::scope(|s| {
            let _stop = at_end(|| stop.store(true, Ordering::Relaxed));
            s.spawn(|| {
                let mut position = 0;
                while !stop.load(Ordering::Relaxed) {
                    let [l, _] = cycle(&slot, &clock(position, 64), &lat);
                    // All of one block, or silence.
                    let first = l[0];
                    let step = if first == 0.0 { 0.0 } else { 1.0 };
                    for (k, x) in l.iter().enumerate() {
                        assert_eq!(*x, first + step * k as f32);
                    }
                    position += 64;
                    cycles.fetch_add(1, Ordering::Relaxed);
                }
            });
            for round in 0..200u32 {
                let mut fake = Fake::new(16);
                fake.keep_calls = false;
                fake.work = [u64::from(round); 64];
                let probe = fake.probe.clone();
                let ctx = Box::new(RtContext::new(fake, 2));
                let address = &raw const *ctx;
                assert!(slot.put(ctx).is_ok());
                // Every other round waits for a cycle to be in it.
                if round % 2 == 0 {
                    probe.wait(1 + round as usize % 7);
                }
                let ctx = slot.take(Duration::from_secs(1)).expect("in time");
                assert_eq!(&raw const *ctx, address, "the same renderer");
                let rendered = probe.renders();
                let seen = cycles.load(Ordering::Relaxed);
                until(|| cycles.load(Ordering::Relaxed) >= seen + 3);
                assert_eq!(probe.renders(), rendered, "no cycle after a take");
                let fake = ctx.into_renderer();
                let work = u64::from(round) + rendered as u64;
                assert_eq!(fake.work, [work; 64], "and all that it did");
                assert_eq!(probe.faults.load(Ordering::Relaxed), 0);
            }
        });
    }

    #[test]
    fn a_take_waits_for_the_cycle_to_end() {
        let fake = Fake::new(64);
        let probe = fake.probe.clone();
        probe.held.store(true, Ordering::Relaxed);
        let (slot, lat) = (slot(fake, 0), Latencies::default());
        thread::scope(|s| {
            let _free = at_end(|| probe.held.store(false, Ordering::Relaxed));
            s.spawn(|| cycle(&slot, &clock(0, 64), &lat));
            probe.wait(1);
            s.spawn(|| {
                thread::sleep(Duration::from_millis(20));
                probe.held.store(false, Ordering::Relaxed);
            });
            let fake = taken(&slot);
            assert_eq!((fake.at, fake.work[0]), (64, 1), "the block is whole");
        });
        assert!(slot.put(Box::new(RtContext::new(Fake::new(1), 0))).is_ok());
    }

    #[test]
    fn a_late_cycle_never_replaces_the_next_renderer() {
        let fake = Fake::new(64);
        let probe = fake.probe.clone();
        probe.held.store(true, Ordering::Relaxed);
        let (slot, lat) = (slot(fake, 0), Latencies::default());
        let next = || Box::new(RtContext::new(Fake::new(64), 0));
        thread::scope(|s| {
            let _free = at_end(|| probe.held.store(false, Ordering::Relaxed));
            s.spawn(|| cycle(&slot, &clock(0, 64), &lat));
            probe.wait(1);
            assert!(slot.take(Duration::from_millis(5)).is_none(), "gave up");
            assert!(slot.put(next()).is_err(), "a dead slot takes no other");
            assert!(slot.take(Duration::from_millis(5)).is_none());
        });
        // The late cycle is over. Nothing changes.
        assert!(slot.put(next()).is_err());
        assert!(slot.take(Duration::from_millis(5)).is_none());
        assert_eq!(cycle(&slot, &clock(64, 8), &lat), [[0.0; 8], [0.0; 8]]);
        assert_eq!(probe.renders(), 1);
        // The renderer goes with the slot, off the audio thread.
        assert_eq!(*probe.dropped.lock().unwrap(), None);
        drop(slot);
        let here = thread::current().id();
        assert_eq!(*probe.dropped.lock().unwrap(), Some(here));
    }

    #[test]
    fn a_panic_goes_silent_and_is_reported() {
        let mut fake = Fake::new(8);
        fake.panics = true;
        let probe = fake.probe.clone();
        let (slot, lat) = (slot(fake, 0), Latencies::default());
        for k in 0..3 {
            let heard = cycle(&slot, &clock(k * 8, 8), &lat);
            assert_eq!(heard, [[0.0; 8], [0.0; 8]]);
        }
        assert_eq!(probe.renders(), 1, "silent for good");
        assert_eq!(probe.faults.load(Ordering::Relaxed), Faults::PANIC.0);
        assert!(slot.take(Duration::ZERO).is_some());
    }

    #[test]
    fn a_panic_in_a_later_piece_is_silence_too() {
        struct Second(u32);
        impl Render for Second {
            fn sample_rate(&self) -> f64 {
                48_000.0
            }
            fn max_frames(&self) -> u32 {
                4
            }
            fn raise(&self, _: Faults) {}
            fn render(&mut self, out: &mut [&mut [f32]], _: u32, _: BlockTime, _: InputBlock<'_>) {
                self.0 += 1;
                assert!(self.0 < 2, "the test's panic");
                out[0].fill(1.0);
            }
        }
        let slot = Slot::default();
        assert!(slot.put(Box::new(RtContext::new(Second(0), 0))).is_ok());
        let mut l = [9.0; 8];
        let lat = Latencies::default();
        run(&slot, &clock(0, 8), &lat, &mut [Some(&mut l), None], &[]);
        assert_eq!(l, [0.0; 8]);
    }

    #[test]
    fn only_steady_cycles_after_the_links_count() {
        let watch = Watch::default();
        let see = |id, rate, duration| {
            watch.cycle(&Clock {
                id,
                rate,
                duration,
                ..clock(0, 0)
            });
            watch.settled(3)
        };
        // The driver the filter is on before its links are active.
        for _ in 0..5 {
            assert_eq!(see(1, 44_100, 1024), None);
        }
        watch.links_are_active();
        assert_eq!(watch.settled(0), None, "no cycle yet");
        // It may still be there for a while.
        assert_eq!(see(1, 44_100, 1024), None);
        assert_eq!(see(1, 44_100, 1024), None);
        for (n, id) in [(0, 2), (1, 2), (2, 2)] {
            let settled = see(id, 48_000, 256);
            assert_eq!(settled, (n == 2).then_some((48_000, 256)));
        }
        assert_eq!(watch.settled(4), None);
        assert_eq!(see(2, 48_000, 256), Some((48_000, 256)));
        assert_eq!(watch.settled(4), Some((48_000, 256)));
        // Another block, another rate, another clock: each counts anew.
        for (id, rate, duration) in [(2, 48_000, 512), (2, 96_000, 512), (3, 96_000, 512)] {
            assert_eq!(see(id, rate, duration), None);
            assert_eq!(see(id, rate, duration), None);
            assert_eq!(see(id, rate, duration), Some((rate, duration)));
        }
        // A cycle that says nothing.
        assert_eq!(see(3, 0, 512), None);
        assert_eq!(see(3, 96_000, 0), None);
        // It never counts over the end.
        for _ in 0..70_000 {
            see(3, 96_000, 512);
        }
        assert_eq!(watch.settled(u16::MAX), Some((96_000, 512)));
    }
}
