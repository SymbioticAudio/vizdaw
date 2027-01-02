//! `core-dsp`: VizDAW's built-in effects, host-neutral (plug-in suite spec
//! §8). Each unit is a static [`UnitDescriptor`] (its parameter table and
//! factory presets) plus an [`Effect`] that processes stereo audio in
//! place. The host adapter in `core-host` wraps an `Effect` as a plug-in.
//!
//! Real-time rules (spec §9): nothing reachable from [`Effect::process`],
//! [`Effect::set_param`], [`Effect::reset`] or [`Effect::gain_reduction_db`]
//! allocates, frees, locks, blocks, logs or does I/O; every buffer is sized
//! in [`Effect::prepare`]. Recursive state is flushed by the code itself
//! ([`dsp::flush`]), since no flush-to-zero mode is set.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic
    )
)]

pub mod curves;
pub mod dsp;
pub mod looper;
mod params;
#[cfg(feature = "testing")]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
pub mod testing;
mod units;

pub use units::delay::DIVISIONS;

pub use params::{
    Category, ParamSpec, Preset, Taper, Unit, UnitDescriptor, preset_values, sanitize_param,
};

/// The host's transport for one block, copied from its block info.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Transport {
    /// Whether the transport is running.
    pub playing: bool,
    /// The song position at the block's first frame, in beats.
    pub beats: f64,
    /// The tempo, in beats per minute.
    pub tempo_bpm: f64,
}

/// One running built-in effect.
pub trait Effect: Send {
    /// The unit's static description.
    fn descriptor(&self) -> &'static UnitDescriptor;
    /// Sizes every buffer for `sample_rate` and blocks of up to
    /// `max_frames`. Control thread; may allocate. Call [`Effect::reset`]
    /// after it.
    fn prepare(&mut self, sample_rate: f64, max_frames: usize);
    /// Clears every state (filters, delay lines, envelopes) and lands every
    /// ramp on its target. Real-time.
    fn reset(&mut self);
    /// Sets the parameter at `index` (its position in the descriptor's
    /// `params`, not its id) to a plain value. Hostile values are
    /// sanitised ([`sanitize_param`]); an unknown index is ignored.
    /// Real-time.
    fn set_param(&mut self, index: usize, plain: f64);
    /// Processes `left` and `right` in place. `key` is the sidechain, passed
    /// only when one is routed. Any length up to `max_frames`. Real-time.
    fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        key: Option<(&[f32], &[f32])>,
        transport: &Transport,
    );
    /// The latency the effect adds, in frames, at its current settings.
    fn latency(&self) -> u32;
    /// The current gain reduction in dB as the unit's read-only row shows
    /// it (0 or below). Real-time.
    fn gain_reduction_db(&self) -> f32 {
        0.0
    }
}

/// Every registered unit, ordered by name.
static REGISTRY: &[&UnitDescriptor] = &[
    &units::channel_eq::DESCRIPTOR,
    &units::compressor::DESCRIPTOR,
    &units::delay::DESCRIPTOR,
    &units::gate::DESCRIPTOR,
    &units::limiter::DESCRIPTOR,
    &units::modulation::DESCRIPTOR,
    &units::reverb::DESCRIPTOR,
    &units::saturator::DESCRIPTOR,
    #[cfg(feature = "test-units")]
    &units::test_gain::DESCRIPTOR,
    &units::utility::DESCRIPTOR,
];

/// Every unit this build has, ordered by name.
///
/// Each descriptor declares, beside its parameters and presets,
/// [`UnitDescriptor::max_gain_db`]: the largest static gain the unit can
/// apply at any setting (stacking boosts added up). A new unit must state
/// it honestly; the conformance fuzz treats output louder than the input
/// peak + `max_gain_db` + 6 dB as a blow-up.
pub fn registry() -> &'static [&'static UnitDescriptor] {
    REGISTRY
}

/// The unit with this id, if this build has it.
pub fn descriptor(id: &str) -> Option<&'static UnitDescriptor> {
    REGISTRY.iter().copied().find(|d| d.id == id)
}

/// A new instance of the unit with this id, not yet prepared.
pub fn make(id: &str) -> Option<Box<dyn Effect>> {
    units::make(id)
}
