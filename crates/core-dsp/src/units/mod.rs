//! The units. Each file holds one unit's descriptor and its `Effect`.

use crate::Effect;

pub(crate) mod channel_eq;
pub(crate) mod compressor;
pub(crate) mod delay;
pub(crate) mod gate;
pub(crate) mod limiter;
pub(crate) mod modulation;
pub(crate) mod reverb;
pub(crate) mod saturator;
#[cfg(feature = "test-units")]
pub(crate) mod test_gain;
pub(crate) mod utility;

/// A new, unprepared instance of the unit `id`.
pub(crate) fn make(id: &str) -> Option<Box<dyn Effect>> {
    match id {
        "channel-eq" => Some(Box::new(channel_eq::ChannelEq::new())),
        "compressor" => Some(Box::new(compressor::Compressor::new())),
        "delay" => Some(Box::new(delay::Delay::new())),
        "gate" => Some(Box::new(gate::Gate::new())),
        "limiter" => Some(Box::new(limiter::Limiter::new())),
        "modulation" => Some(Box::new(modulation::Modulation::new())),
        "reverb" => Some(Box::new(reverb::Reverb::new())),
        "saturator" => Some(Box::new(saturator::Saturator::new())),
        "utility" => Some(Box::new(utility::Utility::new())),
        #[cfg(feature = "test-units")]
        "test-gain" => Some(Box::new(test_gain::TestGain::new())),
        _ => None,
    }
}
