//! The bounce engine's sinks off macOS (plan H5, Task 3): the Built-in
//! Synth is the SoundFont player; there are no MIDI ports (a bounce never
//! plays them, and reading the machine's would open its sequencer,
//! preflight F5).

use core_engine::BackendError;
use core_engine::backend::MidiPortInfo;
use core_engine::engine::SinkFactory;
use core_engine::render::Sink;
use core_engine::schedule::{TargetIdx, TargetKind};

/// Makes the Built-in Synth ([`core_synth::instrument`]) and nothing else.
#[derive(Debug, Default, Clone, Copy)]
pub struct SynthSinks;

impl SinkFactory for SynthSinks {
    fn ports(&self) -> Vec<MidiPortInfo> {
        Vec::new()
    }

    fn make(
        &mut self,
        _target: TargetIdx,
        kind: &TargetKind,
        sample_rate: f64,
        max_frames: u32,
    ) -> Result<Sink, BackendError> {
        match kind {
            TargetKind::BuiltinSynth => {
                core_synth::instrument(sample_rate, max_frames).map(Sink::Instrument)
            }
            TargetKind::MidiVirtualSource => {
                Err(BackendError::NotSupported("the virtual MIDI source".into()))
            }
            TargetKind::MidiDestination(port) => Err(BackendError::NotSupported(format!(
                "MIDI port {:?}",
                port.name
            ))),
            TargetKind::PluginInstrument(id) => {
                Err(BackendError::NotSupported(format!("plugin instance {id}")))
            }
        }
    }
}
