//! One WASAPI period: the capture side's FIFO and the render of what the
//! event asked for, in pieces the renderer takes, with no COM.

use core_engine::backend::{BlockTime, InputBlock, MAX_INPUT_CHANNELS};
use core_engine::devices::audible_ns;
use core_engine::render::Faults;
use core_engine::seam::Render;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// What the render event asks for, and when it is heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    /// The performance counter at the buffer's first frame, in nanoseconds.
    pub qpc_ns: u64,
    /// The frames to fill.
    pub frames: u32,
    /// The stream's rate.
    pub rate: u32,
    /// The frames between the buffer and the speaker.
    pub playback_latency: u32,
    /// The frames between the microphone and the capture buffer.
    pub capture_latency: u32,
    /// WASAPI reported a gap (`AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY`).
    pub discontinuity: bool,
}

/// The newest captured frames, from the capture buffers to the render
/// period. It is used on one thread: the stream's.
#[derive(Debug)]
pub struct InputFifo {
    channels: usize,
    capacity: usize,
    /// `capacity` frames, interleaved, as a ring.
    samples: Box<[f32]>,
    /// The ring index of the oldest frame.
    head: usize,
    /// The frames held.
    len: usize,
    /// A push dropped frames since the last [`InputFifo::take_overflow`].
    overflowed: bool,
    /// Primed by [`InputFifo::prefill`]: from then on a pop that finds too
    /// few frames is an underflow.
    primed: bool,
    /// A pop lacked frames since the last [`InputFifo::take_underflow`].
    underflowed: bool,
}

impl InputFifo {
    /// A FIFO of `channels` that holds `capacity_frames`.
    pub fn new(channels: usize, capacity_frames: usize) -> InputFifo {
        let channels = channels.max(1);
        let capacity = capacity_frames.max(1);
        InputFifo {
            channels,
            capacity,
            samples: vec![0.0; channels * capacity].into_boxed_slice(),
            head: 0,
            len: 0,
            overflowed: false,
            primed: false,
            underflowed: false,
        }
    }

    /// Empties the FIFO, then holds `frames` frames of silence (at most its
    /// capacity), so that the first pops have a cushion against the capture
    /// side's packets arriving later or bigger than the render periods.
    /// From here on a pop that finds too few frames is an underflow. // RT
    pub fn prefill(&mut self, frames: usize) {
        self.head = 0;
        self.len = frames.min(self.capacity);
        let held = self.len * self.channels;
        if let Some(silence) = self.samples.get_mut(..held) {
            silence.fill(0.0);
        }
        self.primed = true;
        self.underflowed = false;
    }

    /// The channels of a frame.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Appends whole frames; `silent` stores zeros instead of `samples`.
    /// When they don't fit the oldest frames go and it returns `false`. // RT
    pub fn push_interleaved(&mut self, samples: &[f32], silent: bool) -> bool {
        let frames = samples.len() / self.channels;
        // Only the newest `capacity` frames can stay.
        let skip = frames.saturating_sub(self.capacity);
        let kept = frames - skip;
        let fits = self.len + kept <= self.capacity && skip == 0;
        if !fits {
            let drop = (self.len + kept)
                .saturating_sub(self.capacity)
                .min(self.len);
            self.head = (self.head + drop) % self.capacity;
            self.len -= drop;
            self.overflowed = true;
        }
        let from = skip * self.channels;
        let new = samples.get(from..).unwrap_or_default();
        for frame in new.chunks_exact(self.channels) {
            let at = ((self.head + self.len) % self.capacity) * self.channels;
            if let Some(slot) = self.samples.get_mut(at..at + self.channels) {
                for (to, from) in slot.iter_mut().zip(frame) {
                    *to = if silent { 0.0 } else { *from };
                }
            }
            self.len += 1;
        }
        fits
    }

    /// Takes `frames` frames into `dest`, one slice per channel, and fills
    /// what the FIFO lacked with zeros. Returns the frames it had. // RT
    pub fn pop_planar(&mut self, dest: &mut [&mut [f32]], frames: usize) -> usize {
        let have = frames.min(self.len);
        if have < frames && self.primed {
            self.underflowed = true;
        }
        for (c, channel) in dest.iter_mut().enumerate() {
            for (k, x) in channel.iter_mut().take(frames).enumerate() {
                *x = if k < have && c < self.channels {
                    let at = ((self.head + k) % self.capacity) * self.channels + c;
                    self.samples.get(at).copied().unwrap_or(0.0)
                } else {
                    0.0
                };
            }
        }
        self.head = (self.head + have) % self.capacity;
        self.len -= have;
        have
    }

    /// Whether a push dropped frames since the last call. // RT
    pub fn take_overflow(&mut self) -> bool {
        std::mem::take(&mut self.overflowed)
    }

    /// Whether a pop after [`InputFifo::prefill`] lacked frames since the
    /// last call. // RT
    pub fn take_underflow(&mut self) -> bool {
        std::mem::take(&mut self.underflowed)
    }
}

/// What the render thread owns while the stream runs.
pub struct PeriodContext<R> {
    renderer: R,
    /// The size of each buffer below, and the most that is rendered at once.
    max_frames: u32,
    /// Left and right.
    outputs: [Box<[f32]>; 2],
    /// One for each input channel.
    inputs: Box<[Box<[f32]>]>,
    /// After a panic: silent for good.
    poisoned: bool,
}

impl<R: Render> PeriodContext<R> {
    /// With buffers for `inputs` channels (at most `MAX_INPUT_CHANNELS`).
    pub fn new(renderer: R, inputs: usize) -> PeriodContext<R> {
        let max_frames = renderer.max_frames().max(1);
        let buffer = || vec![0.0; max_frames as usize].into_boxed_slice();
        PeriodContext {
            renderer,
            max_frames,
            outputs: [buffer(), buffer()],
            inputs: (0..inputs.min(MAX_INPUT_CHANNELS))
                .map(|_| buffer())
                .collect(),
            poisoned: false,
        }
    }

    /// The renderer, off the audio thread.
    pub fn into_renderer(self) -> R {
        self.renderer
    }
}

/// Renders one period into `out` (interleaved stereo, `p.frames * 2`
/// samples), taking the input from `input`. A context that has panicked, or
/// does so now, gives silence. // RT
pub fn render_period<R: Render>(
    ctx: &mut PeriodContext<R>,
    p: &Period,
    out: &mut [f32],
    input: &mut InputFifo,
) {
    out.fill(0.0);
    if p.discontinuity {
        ctx.renderer.raise(Faults::XRUN);
    }
    if input.take_overflow() {
        ctx.renderer.raise(Faults::XRUN);
    }
    if p.frames == 0 || ctx.poisoned {
        return;
    }
    let ok = catch_unwind(AssertUnwindSafe(|| render(ctx, p, out, input))).is_ok();
    // The input ran dry in this period: its missing frames were zeros.
    if input.take_underflow() {
        ctx.renderer.raise(Faults::XRUN);
    }
    if !ok {
        // Never unwind out of the render thread: go silent for good.
        ctx.poisoned = true;
        ctx.renderer.raise(Faults::PANIC);
        out.fill(0.0);
    }
}

/// The period in pieces of at most what the renderer takes. // RT
fn render<R: Render>(
    ctx: &mut PeriodContext<R>,
    p: &Period,
    out: &mut [f32],
    input: &mut InputFifo,
) {
    let sample_rate = match p.rate {
        0 => ctx.renderer.sample_rate(),
        rate => f64::from(rate),
    };
    let inputs = ctx.inputs.len();
    let delay = i64::from(p.playback_latency) + i64::from(p.capture_latency);
    let mut done = 0;
    while done < p.frames {
        let frames = (p.frames - done).min(ctx.max_frames);
        let n = frames as usize;
        {
            let mut theirs = ctx.inputs.iter_mut();
            let mut dest: [&mut [f32]; MAX_INPUT_CHANNELS] = std::array::from_fn(|_| {
                let own = theirs.next().and_then(|b| b.get_mut(..n));
                own.unwrap_or_default()
            });
            input.pop_planar(dest.get_mut(..inputs).unwrap_or_default(), n);
        }
        let mut channels: [&[f32]; MAX_INPUT_CHANNELS] = [&[]; MAX_INPUT_CHANNELS];
        for (own, channel) in ctx.inputs.iter().zip(&mut channels) {
            *channel = own.get(..n).unwrap_or_default();
        }
        let [left, right] = &mut ctx.outputs;
        let mut own = [left, right].map(|o| o.get_mut(..n).unwrap_or_default());
        ctx.renderer.render(
            &mut own,
            frames,
            BlockTime {
                // MIDI leaves at the time this block is heard.
                host_time_ns: audible_ns(
                    p.qpc_ns,
                    p.playback_latency.saturating_add(done),
                    sample_rate,
                ),
                sample_rate,
            },
            InputBlock {
                channels: channels.get(..inputs).unwrap_or(&[]),
                delay_frames: delay,
            },
        );
        let [l, r] = &own;
        let pairs = out.chunks_exact_mut(2).skip(done as usize).take(n);
        for ((pair, l), r) in pairs.zip(l.iter()).zip(r.iter()) {
            if let [pl, pr] = pair {
                *pl = *l;
                *pr = *r;
            }
        }
        done += frames;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[derive(Clone, Debug, PartialEq)]
    struct Call {
        frames: u32,
        time_ns: u64,
        delay: i64,
        first_input: Vec<f32>,
    }

    struct Fake {
        max: u32,
        at: u32,
        calls: Vec<Call>,
        panics: bool,
        faults: Arc<AtomicU32>,
        renders: u32,
    }

    impl Fake {
        fn new(max: u32) -> (Fake, Arc<AtomicU32>) {
            let faults = Arc::new(AtomicU32::new(0));
            let fake = Fake {
                max,
                at: 0,
                calls: Vec::new(),
                panics: false,
                faults: faults.clone(),
                renders: 0,
            };
            (fake, faults)
        }
    }

    impl Render for Fake {
        fn sample_rate(&self) -> f64 {
            48_000.0
        }
        fn max_frames(&self) -> u32 {
            self.max
        }
        fn raise(&self, f: Faults) {
            self.faults.fetch_or(f.0, Ordering::Relaxed);
        }
        fn render(
            &mut self,
            out: &mut [&mut [f32]],
            frames: u32,
            time: BlockTime,
            input: InputBlock<'_>,
        ) {
            self.renders += 1;
            assert!(!self.panics, "the test's panic");
            let [l, r] = out else {
                return;
            };
            for (k, (l, r)) in (0..frames).zip(l.iter_mut().zip(r.iter_mut())) {
                *l = (self.at + k) as f32;
                *r = -((self.at + k) as f32);
            }
            self.at += frames;
            self.calls.push(Call {
                frames,
                time_ns: time.host_time_ns,
                delay: input.delay_frames,
                first_input: input
                    .channels
                    .first()
                    .map(|c| c.to_vec())
                    .unwrap_or_default(),
            });
        }
    }

    fn period(frames: u32) -> Period {
        Period {
            qpc_ns: 1_000_000_000,
            frames,
            rate: 48_000,
            playback_latency: 96,
            capture_latency: 48,
            discontinuity: false,
        }
    }

    #[test]
    fn the_fifo_keeps_the_newest_and_pads_with_silence() {
        let mut fifo = InputFifo::new(2, 4);
        assert!(fifo.push_interleaved(&[1.0, 10.0, 2.0, 20.0, 3.0, 30.0], false));
        assert!(!fifo.push_interleaved(&[4.0, 40.0, 5.0, 50.0, 6.0, 60.0], false));
        assert!(fifo.take_overflow());
        assert!(!fifo.take_overflow());
        let (mut a, mut b) = ([9.0; 6], [9.0; 6]);
        let got = fifo.pop_planar(&mut [&mut a, &mut b], 6);
        assert_eq!(got, 4);
        assert_eq!(a, [3.0, 4.0, 5.0, 6.0, 0.0, 0.0]);
        assert_eq!(b, [30.0, 40.0, 50.0, 60.0, 0.0, 0.0]);
        assert_eq!(fifo.channels(), 2);
    }

    #[test]
    fn a_push_longer_than_the_fifo_keeps_its_end_and_a_silent_one_is_zeros() {
        let mut fifo = InputFifo::new(1, 3);
        assert!(!fifo.push_interleaved(&[1.0, 2.0, 3.0, 4.0, 5.0], false));
        let mut a = [9.0; 3];
        assert_eq!(fifo.pop_planar(&mut [&mut a], 3), 3);
        assert_eq!(a, [3.0, 4.0, 5.0]);
        assert!(fifo.push_interleaved(&[7.0, 7.0], true));
        assert_eq!(fifo.pop_planar(&mut [&mut a], 3), 2);
        assert_eq!(a, [0.0; 3]);
    }

    #[test]
    fn a_period_is_rendered_in_pieces_and_deinterleaved() {
        let (fake, _) = Fake::new(256);
        let mut ctx = PeriodContext::new(fake, 1);
        let mut fifo = InputFifo::new(1, 2048);
        let tone: Vec<f32> = (0..700).map(|k| k as f32).collect();
        assert!(fifo.push_interleaved(&tone, false));
        let mut out = vec![9.0; 1400];
        render_period(&mut ctx, &period(700), &mut out, &mut fifo);
        for k in 0..700 {
            assert_eq!(out[2 * k], k as f32);
            assert_eq!(out[2 * k + 1], -(k as f32));
        }
        let fake = ctx.into_renderer();
        let frames: Vec<u32> = fake.calls.iter().map(|c| c.frames).collect();
        assert_eq!(frames, [256, 256, 188]);
        for (k, call) in (0u64..).zip(&fake.calls) {
            let at = 1_000_000_000 + (96 + k * 256) * 1_000_000_000 / 48_000;
            assert!(call.time_ns.abs_diff(at) <= 1, "{}", call.time_ns);
            assert_eq!(call.delay, 144);
            assert_eq!(call.first_input[0], (k * 256) as f32);
        }
    }

    #[test]
    fn a_discontinuity_is_an_xrun() {
        let (fake, faults) = Fake::new(64);
        let mut ctx = PeriodContext::new(fake, 0);
        let mut fifo = InputFifo::new(1, 16);
        let mut out = [0.0; 128];
        render_period(&mut ctx, &period(64), &mut out, &mut fifo);
        assert_eq!(faults.load(Ordering::Relaxed), 0);
        let gap = Period {
            discontinuity: true,
            ..period(64)
        };
        render_period(&mut ctx, &gap, &mut out, &mut fifo);
        assert_eq!(faults.load(Ordering::Relaxed), Faults::XRUN.0);
        // An input overflow is one, too.
        faults.store(0, Ordering::Relaxed);
        assert!(!fifo.push_interleaved(&[0.0; 20], false));
        render_period(&mut ctx, &period(64), &mut out, &mut fifo);
        assert_eq!(faults.load(Ordering::Relaxed), Faults::XRUN.0);
        render_period(&mut ctx, &period(64), &mut out, &mut fifo);
        assert_eq!(ctx.into_renderer().renders, 4);
    }

    #[test]
    fn a_prefilled_fifo_gives_its_silence_then_the_data_without_a_gap() {
        let mut fifo = InputFifo::new(2, 16);
        // Stale frames go: the prefill starts from empty.
        assert!(fifo.push_interleaved(&[5.0; 6], false));
        fifo.prefill(3);
        assert!(fifo.push_interleaved(&[1.0, 10.0, 2.0, 20.0, 3.0, 30.0], false));
        let (mut a, mut b) = ([9.0; 4], [9.0; 4]);
        assert_eq!(fifo.pop_planar(&mut [&mut a, &mut b], 4), 4);
        assert_eq!(a, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(b, [0.0, 0.0, 0.0, 10.0]);
        assert!(fifo.push_interleaved(&[4.0, 40.0], false));
        assert_eq!(fifo.pop_planar(&mut [&mut a, &mut b], 3), 3);
        assert_eq!(a[..3], [2.0, 3.0, 4.0]);
        assert_eq!(b[..3], [20.0, 30.0, 40.0]);
        assert!(!fifo.take_underflow(), "no gap");
        // Too much prefill is the capacity.
        fifo.prefill(100);
        assert_eq!(fifo.pop_planar(&mut [&mut a, &mut b], 4), 4);
    }

    #[test]
    fn an_underflow_after_priming_is_an_xrun() {
        let (fake, faults) = Fake::new(64);
        let mut ctx = PeriodContext::new(fake, 1);
        let mut fifo = InputFifo::new(1, 256);
        let mut out = [0.0; 128];
        // Not primed (the stream has no prefill yet): a short pop says nothing.
        render_period(&mut ctx, &period(64), &mut out, &mut fifo);
        assert_eq!(faults.load(Ordering::Relaxed), 0);
        // While the prefill lasts, nothing either.
        fifo.prefill(128);
        render_period(&mut ctx, &period(64), &mut out, &mut fifo);
        assert!(fifo.push_interleaved(&[1.0; 64], false));
        render_period(&mut ctx, &period(64), &mut out, &mut fifo);
        render_period(&mut ctx, &period(64), &mut out, &mut fifo);
        assert_eq!(faults.load(Ordering::Relaxed), 0);
        // Then the input runs dry: an xrun, once per period it happens.
        render_period(&mut ctx, &period(64), &mut out, &mut fifo);
        assert_eq!(faults.load(Ordering::Relaxed), Faults::XRUN.0);
        faults.store(0, Ordering::Relaxed);
        assert!(fifo.push_interleaved(&[1.0; 64], false));
        render_period(&mut ctx, &period(64), &mut out, &mut fifo);
        assert_eq!(faults.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_panic_is_silence_for_good() {
        let (mut fake, faults) = Fake::new(64);
        fake.panics = true;
        let mut ctx = PeriodContext::new(fake, 0);
        let mut fifo = InputFifo::new(1, 16);
        for _ in 0..3 {
            let mut out = [9.0; 128];
            render_period(&mut ctx, &period(64), &mut out, &mut fifo);
            assert_eq!(out, [0.0; 128]);
        }
        assert_eq!(faults.load(Ordering::Relaxed), Faults::PANIC.0);
        assert_eq!(ctx.into_renderer().renders, 1, "silent for good");
    }
}
