//! The looper as a built-in effect (looper design, "How it is built"): the
//! loop engine of `core_dsp` in a plug-in slot, with a [`LoopStore`] that
//! keeps the loops while the effect is restarted, moved or removed.
//!
//! - `store`: the loops of one slot, for the main thread.
//! - `processor`: the running effect. `board`: what it shows.
//! - `sounds`: the layers' audio at the rates it is played at.
//!   `resample`: a layer at another rate.

mod board;
mod processor;
mod resample;
mod sounds;
mod store;

pub use board::LooperView;
pub use resample::layer_at_rate;
pub use sounds::LayerSound;
pub use store::{LayerChunk, LoopStore, StoreEvent, longest_loop, loop_level};

use super::state;
use crate::error::HostError;
use crate::info::{PluginInfo, Tail};
use crate::instance::{AudioProcessor, InstanceEvents, PluginEditor, PluginInstance};
use core_dsp::{Category, UnitDescriptor};
use core_model::mixer::{ParamId, PluginRef};
use processor::LooperProcessor;
use serde_json::json;
use std::sync::Arc;

pub use core_model::looper::LOOPER_ID;

/// Whether the looper can be picked. A song that has one opens either way.
pub const LOOPER_OFFERED: bool = true;

/// The looper as a unit: nothing to automate and no presets.
pub(super) const LOOPER: UnitDescriptor = UnitDescriptor {
    id: LOOPER_ID,
    name: "Looper",
    category: Category::Delay,
    params: &[],
    presets: &[],
    key_input: false,
    state_version: 1,
    max_gain_db: 0.0,
};

/// The reference a slot holding a looper saves.
pub fn looper_ref() -> PluginRef {
    super::reference(&LOOPER)
}

/// One looper slot's effect. The loops are the store's.
#[derive(Debug)]
pub struct LooperInstance {
    store: Arc<LoopStore>,
    info: PluginInfo,
    /// Whether a processor is out.
    active: bool,
    /// That processor has no engine: an earlier one still had it.
    without: bool,
}

impl LooperInstance {
    /// The effect that plays the loops of `store`.
    pub fn new(store: Arc<LoopStore>) -> LooperInstance {
        LooperInstance {
            store,
            info: super::info_of(&LOOPER, 0, Tail::None),
            active: false,
            without: false,
        }
    }
}

impl PluginInstance for LooperInstance {
    fn info(&self) -> &PluginInfo {
        &self.info
    }

    fn activate(
        &mut self,
        sample_rate: f64,
        max_frames: u32,
    ) -> Result<Box<dyn AudioProcessor>, HostError> {
        if self.active {
            return Err(HostError::ActivateFailed("already active".into()));
        }
        let plays = self.store.start(sample_rate, max_frames.max(1) as usize);
        self.active = true;
        self.without = !plays;
        Ok(Box::new(LooperProcessor {
            shared: self.store.shared(),
            plays,
        }))
    }

    fn deactivate(&mut self, processor: Box<dyn AudioProcessor>) {
        // It lets go of the engine.
        drop(processor);
        self.active = false;
        self.without = false;
    }

    fn is_active(&self) -> bool {
        self.active
    }

    /// Which unit it is: the loops are in the song.
    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        let state = json!({ "unit": LOOPER.id, "version": LOOPER.state_version });
        Ok(state.to_string().into_bytes())
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), HostError> {
        state::decode(&LOOPER, data).map(|_| ())
    }

    fn set_params(&mut self, _: &[(ParamId, f64)]) -> Result<(), HostError> {
        Ok(())
    }

    fn param_value(&mut self, _: ParamId) -> Option<f64> {
        None
    }

    fn editor(&mut self) -> Option<&mut dyn PluginEditor> {
        None
    }

    fn idle(&mut self) -> InstanceEvents {
        // The engine is back: a restart takes it. Asked once.
        let restart = self.without && self.store.is_parked();
        self.without &= !restart;
        InstanceEvents {
            restart,
            ..InstanceEvents::default()
        }
    }
}
