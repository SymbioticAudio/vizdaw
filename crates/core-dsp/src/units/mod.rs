//! The units. Each file holds one unit's descriptor and its `Effect`.

use crate::Effect;

#[cfg(feature = "test-units")]
pub(crate) mod test_gain;

/// A new, unprepared instance of the unit `id`.
pub(crate) fn make(id: &str) -> Option<Box<dyn Effect>> {
    match id {
        #[cfg(feature = "test-units")]
        "test-gain" => Some(Box::new(test_gain::TestGain::new())),
        _ => None,
    }
}
