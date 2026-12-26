//! The main-thread half of a built-in (spec §8): its values, state,
//! presets and the restart a latency change needs.

use super::processor::{BuiltinProcessor, Mirror};
use super::{info_of, state, tail};
use crate::error::HostError;
use crate::info::PluginInfo;
use crate::instance::{AudioProcessor, InstanceEvents, PluginEditor, PluginInstance, Presets};
use core_dsp::{UnitDescriptor, sanitize_param};
use core_model::mixer::ParamId;
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// One built-in effect slot.
pub struct BuiltinInstance {
    desc: &'static UnitDescriptor,
    info: PluginInfo,
    /// Every parameter's value by index while inactive (the mirror holds
    /// them while active).
    values: Vec<f64>,
    /// Shared with the processor while active.
    mirror: Option<Arc<Mirror>>,
    /// The wanted latency a restart was last asked for (asked once).
    restart_asked: Option<u32>,
}

impl std::fmt::Debug for BuiltinInstance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuiltinInstance")
            .field("unit", &self.desc.id)
            .field("active", &self.mirror.is_some())
            .finish_non_exhaustive()
    }
}

impl BuiltinInstance {
    /// A new instance of unit `id` at its defaults; `None` for a unit this
    /// build does not have.
    pub fn new(id: &str) -> Option<BuiltinInstance> {
        let desc = core_dsp::descriptor(id)?;
        let info = super::builtin_info(id)?;
        Some(BuiltinInstance {
            desc,
            info,
            values: desc.params.iter().map(|p| p.default).collect(),
            mirror: None,
            restart_asked: None,
        })
    }

    /// The index of parameter `id`.
    fn index(&self, id: ParamId) -> Option<usize> {
        self.desc
            .params
            .iter()
            .position(|p| u64::from(p.id) == id.0)
    }

    /// Every value as it stands (or will once a waiting load lands).
    fn current(&self) -> Vec<f64> {
        match &self.mirror {
            None => self.values.clone(),
            Some(m) => (0..self.desc.params.len())
                .map(|i| {
                    let v = if m.load_waits() {
                        m.target(i)
                    } else {
                        m.value(i)
                    };
                    v.unwrap_or(0.0)
                })
                .collect(),
        }
    }

    /// The current values with `values` set over them, held to their
    /// ranges.
    fn with_values(&self, values: &[(ParamId, f64)]) -> Vec<f64> {
        let mut next = self.current();
        for (id, v) in values {
            let Some(i) = self.index(*id) else {
                continue;
            };
            let (Some(spec), Some(slot)) = (self.desc.params.get(i), next.get_mut(i)) else {
                continue;
            };
            if !spec.read_only {
                *slot = sanitize_param(spec, *v);
            }
        }
        next
    }

    /// Takes `values` (by index): at once while inactive, else at the
    /// processor's next block.
    fn take(&mut self, values: Vec<f64>) {
        match &self.mirror {
            None => self.values = values,
            Some(m) => {
                for (a, v) in m.target.iter().zip(&values) {
                    a.store(v.to_bits(), Ordering::Release);
                }
                m.ask_load();
                self.values = values;
            }
        }
    }
}

impl PluginInstance for BuiltinInstance {
    fn info(&self) -> &PluginInfo {
        &self.info
    }

    fn activate(
        &mut self,
        sample_rate: f64,
        max_frames: u32,
    ) -> Result<Box<dyn AudioProcessor>, HostError> {
        if self.mirror.is_some() {
            return Err(HostError::ActivateFailed("already active".into()));
        }
        let mut effect = core_dsp::make(self.desc.id)
            .ok_or_else(|| HostError::ActivateFailed(format!("{} is missing", self.desc.name)))?;
        // Values before `prepare`, so one that sizes the processing (the
        // Saturator's Oversampling) is in force from the first block; and
        // again after, for units whose `prepare` derives from them.
        for (i, v) in self.values.iter().enumerate() {
            effect.set_param(i, *v);
        }
        effect.prepare(sample_rate, max_frames.max(1) as usize);
        for (i, v) in self.values.iter().enumerate() {
            effect.set_param(i, *v);
        }
        effect.reset();
        let latency = effect.latency();
        self.info = info_of(
            self.desc,
            latency,
            tail(self.desc, &self.values, sample_rate),
        );
        let mirror = Arc::new(Mirror::new(&self.values, latency));
        self.mirror = Some(mirror.clone());
        self.restart_asked = None;
        Ok(Box::new(BuiltinProcessor {
            effect,
            desc: self.desc,
            mirror,
        }))
    }

    fn deactivate(&mut self, processor: Box<dyn AudioProcessor>) {
        self.values = self.current();
        self.mirror = None;
        drop(processor);
    }

    fn is_active(&self) -> bool {
        self.mirror.is_some()
    }

    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        Ok(state::encode(self.desc, &self.current()))
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), HostError> {
        let values = state::decode(self.desc, data)?;
        self.take(values);
        Ok(())
    }

    fn set_params(&mut self, values: &[(ParamId, f64)]) -> Result<(), HostError> {
        let next = self.with_values(values);
        self.take(next);
        Ok(())
    }

    fn param_value(&mut self, id: ParamId) -> Option<f64> {
        let i = self.index(id)?;
        let spec = self.desc.params.get(i)?;
        if spec.read_only {
            return Some(
                self.mirror
                    .as_ref()
                    .map_or(spec.default, |m| f64::from(m.gain_reduction())),
            );
        }
        self.current().get(i).copied()
    }

    fn editor(&mut self) -> Option<&mut dyn PluginEditor> {
        None
    }

    fn idle(&mut self) -> InstanceEvents {
        let mut ev = InstanceEvents::default();
        if let Some(m) = &self.mirror {
            if m.applied.swap(false, Ordering::AcqRel) {
                ev.params_changed = true;
            }
            let wanted = m.wanted_latency.load(Ordering::Acquire);
            if wanted != self.info.latency && self.restart_asked != Some(wanted) {
                self.restart_asked = Some(wanted);
                ev.restart = true;
                ev.latency_changed = true;
            }
        }
        ev
    }

    fn presets(&mut self) -> Presets {
        self.presets_with(&[])
    }

    fn presets_with(&mut self, coming: &[(ParamId, f64)]) -> Presets {
        let now = self.with_values(coming);
        let current = self.desc.presets.iter().position(|p| {
            core_dsp::preset_values(self.desc, p).iter().all(|(id, v)| {
                self.desc
                    .params
                    .iter()
                    .position(|s| s.id == *id)
                    .and_then(|i| now.get(i))
                    == Some(v)
            })
        });
        Presets {
            names: self
                .desc
                .presets
                .iter()
                .map(|p| p.name.to_owned())
                .collect(),
            current,
        }
    }

    fn load_preset(&mut self, index: usize) -> Result<(), HostError> {
        let Some(p) = self.desc.presets.get(index) else {
            return Err(HostError::StateRejected(format!(
                "{} has no preset {index}",
                self.desc.name
            )));
        };
        // Its values now, not its index: what is set, loaded or saved
        // before the processor's next block starts from them.
        let mut next = self.current();
        for (id, v) in core_dsp::preset_values(self.desc, p) {
            if let Some(slot) = self
                .desc
                .params
                .iter()
                .position(|s| s.id == id)
                .and_then(|i| next.get_mut(i))
            {
                *slot = v;
            }
        }
        self.take(next);
        Ok(())
    }
}
