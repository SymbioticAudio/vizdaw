//! The real-time half of a built-in: owns the `core_dsp` effect, applies
//! parameter changes at their frames, passes the key only when a sidechain
//! is routed, and writes what it applied to the shared [`Mirror`]. // RT

use crate::instance::AudioProcessor;
use crate::process::ProcessCtx;
use core_dsp::{Effect, Transport, UnitDescriptor, sanitize_param};
use core_engine::graph::ProcessStatus;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// No preset is waiting.
pub(crate) const NO_PRESET: usize = usize::MAX;

/// What the main thread and the processor share. Atomics only.
pub(crate) struct Mirror {
    /// Every parameter's applied plain value (f64 bits), by index.
    pub(crate) values: Box<[AtomicU64]>,
    /// The values a state load asks for (f64 bits), by index; applied at
    /// the next block's first frame when `load_pending` is set.
    pub(crate) target: Box<[AtomicU64]>,
    /// A state load is waiting in `target`.
    pub(crate) load_pending: AtomicBool,
    /// The gain reduction (f32 bits, 0 or below).
    pub(crate) gain_reduction: AtomicU32,
    /// The latency the effect wants at its current values.
    pub(crate) wanted_latency: AtomicU32,
    /// The preset to apply at the next block's first frame
    /// ([`NO_PRESET`]: none).
    pub(crate) pending_preset: AtomicUsize,
    /// The processor applied a preset or a state since the main thread
    /// last looked.
    pub(crate) applied: AtomicBool,
}

impl Mirror {
    pub(crate) fn new(values: &[f64], latency: u32) -> Mirror {
        let bits = |v: &f64| AtomicU64::new(v.to_bits());
        Mirror {
            values: values.iter().map(bits).collect(),
            target: values.iter().map(bits).collect(),
            load_pending: AtomicBool::new(false),
            gain_reduction: AtomicU32::new(0f32.to_bits()),
            wanted_latency: AtomicU32::new(latency),
            pending_preset: AtomicUsize::new(NO_PRESET),
            applied: AtomicBool::new(false),
        }
    }

    /// Parameter `i`'s applied value.
    pub(crate) fn value(&self, i: usize) -> Option<f64> {
        self.values
            .get(i)
            .map(|a| f64::from_bits(a.load(Ordering::Acquire)))
    }

    /// Parameter `i`'s value once a waiting state load is applied.
    pub(crate) fn target(&self, i: usize) -> Option<f64> {
        self.target
            .get(i)
            .map(|a| f64::from_bits(a.load(Ordering::Acquire)))
    }

    /// The gain reduction in dB.
    pub(crate) fn gain_reduction(&self) -> f32 {
        f32::from_bits(self.gain_reduction.load(Ordering::Acquire))
    }
}

/// A built-in's processor.
pub(crate) struct BuiltinProcessor {
    pub(crate) effect: Box<dyn Effect>,
    pub(crate) desc: &'static UnitDescriptor,
    pub(crate) mirror: Arc<Mirror>,
}

impl BuiltinProcessor {
    /// Sets parameter `i` to `plain` (sanitised) and mirrors it; a
    /// read-only one is left alone. // RT
    fn set(&mut self, i: usize, plain: f64) {
        let Some(spec) = self.desc.params.get(i) else {
            return;
        };
        if spec.read_only {
            return;
        }
        let v = sanitize_param(spec, plain);
        self.effect.set_param(i, v);
        if let Some(a) = self.mirror.values.get(i) {
            a.store(v.to_bits(), Ordering::Release);
        }
        if spec.affects_latency {
            self.mirror
                .wanted_latency
                .store(self.effect.latency(), Ordering::Release);
        }
    }

    /// The index of parameter `id`: ids run from 1 without gaps, so it is
    /// `id − 1` (checked). // RT
    fn index_of(&self, id: u64) -> Option<usize> {
        let i = usize::try_from(id.checked_sub(1)?).ok()?;
        (self.desc.params.get(i).map(|p| u64::from(p.id)) == Some(id)).then_some(i)
    }

    /// A waiting state load, then a waiting preset, at frame 0. // RT
    fn apply_pending(&mut self) {
        if self.mirror.load_pending.swap(false, Ordering::AcqRel) {
            for i in 0..self.desc.params.len() {
                if let Some(v) = self.mirror.target(i) {
                    self.set(i, v);
                }
            }
            self.mirror.applied.store(true, Ordering::Release);
        }
        let preset = self.mirror.pending_preset.swap(NO_PRESET, Ordering::AcqRel);
        if let Some(p) = self.desc.presets.get(preset) {
            for (i, spec) in self.desc.params.iter().enumerate() {
                let v = p
                    .values
                    .iter()
                    .find(|(id, _)| *id == spec.id)
                    .map_or(spec.default, |&(_, v)| v);
                self.set(i, v);
            }
            self.mirror.applied.store(true, Ordering::Release);
        }
    }
}

/// Runs the effect over `from..to` of the output channels, with the key
/// when one is passed. // RT
fn run(
    effect: &mut dyn Effect,
    outputs: &mut [Box<[f32]>],
    key: Option<(&[f32], &[f32])>,
    from: usize,
    to: usize,
    transport: &Transport,
) {
    if to <= from {
        return;
    }
    let [left, right, ..] = outputs else {
        return;
    };
    let (Some(l), Some(r)) = (left.get_mut(from..to), right.get_mut(from..to)) else {
        return;
    };
    let key = key.and_then(|(kl, kr)| Some((kl.get(from..to)?, kr.get(from..to)?)));
    effect.process(l, r, key, transport);
}

impl AudioProcessor for BuiltinProcessor {
    fn process(&mut self, ctx: &mut ProcessCtx<'_>) -> ProcessStatus {
        let n = ctx.frames as usize;
        // In place on the output: the main input copied over (a mono
        // input feeds both sides).
        for (k, out) in ctx.outputs.iter_mut().take(2).enumerate() {
            let src = ctx.input.get(k).or_else(|| ctx.input.first());
            match (out.get_mut(..n), src.and_then(|s| s.get(..n))) {
                (Some(d), Some(s)) => d.copy_from_slice(s),
                (Some(d), None) => d.fill(0.0),
                _ => {}
            }
        }
        self.apply_pending();
        let transport = Transport {
            playing: ctx.transport.playing,
            beats: ctx.transport.beats,
            tempo_bpm: ctx.transport.tempo_bpm,
        };
        // The key only when a sidechain is routed: an unrouted port is a
        // zero-filled buffer the unit must not detect on.
        let routed = ctx.sidechain_routed && self.desc.key_input;
        let key: Option<(&[f32], &[f32])> = match &*ctx.sidechain {
            [kl, kr, ..] if routed => Some((&**kl, &**kr)),
            [k] if routed => Some((&**k, &**k)),
            _ => None,
        };
        let mut at = 0usize;
        for change in ctx.params_in {
            let frame = (change.frame as usize).min(n);
            if frame > at {
                run(
                    self.effect.as_mut(),
                    ctx.outputs,
                    key,
                    at,
                    frame,
                    &transport,
                );
                at = frame;
            }
            if let Some(i) = self.index_of(change.id.0) {
                self.set(i, change.value);
            }
        }
        run(self.effect.as_mut(), ctx.outputs, key, at, n, &transport);
        self.mirror.gain_reduction.store(
            self.effect.gain_reduction_db().min(0.0).to_bits(),
            Ordering::Release,
        );
        ProcessStatus::Ok
    }

    fn reset(&mut self) {
        self.effect.reset();
    }
}
