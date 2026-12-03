//! The Linux [`SinkFactory`]: the ALSA sequencer for the virtual source and
//! named destinations, and the Built-in Synth.

use crate::midi::{MidiSystem, list_destinations};
use core_engine::BackendError;
use core_engine::backend::{InstrumentNode, MidiBackend, MidiPortInfo, StereoBuf};
use core_engine::engine::SinkFactory;
use core_engine::render::Sink;
use core_engine::schedule::{TargetIdx, TargetKind};

/// Name of VizDAW's virtual source.
pub const VIRTUAL_SOURCE_NAME: &str = "VizDAW Out";

/// Creates platform sinks; the MIDI client is created on first use.
#[derive(Debug, Default)]
pub struct LinuxSinks {
    midi: Option<MidiSystem>,
}

impl LinuxSinks {
    /// No MIDI client yet.
    pub fn new() -> LinuxSinks {
        LinuxSinks::default()
    }

    fn midi(&mut self) -> Result<&mut MidiSystem, BackendError> {
        if self.midi.is_none() {
            self.midi = Some(MidiSystem::new("VizDAW")?);
        }
        self.midi.as_mut().ok_or(BackendError::NoDevice)
    }
}

impl SinkFactory for LinuxSinks {
    fn ports(&self) -> Vec<MidiPortInfo> {
        match &self.midi {
            Some(midi) => midi.destinations(),
            None => list_destinations(),
        }
    }

    fn make(
        &mut self,
        _target: TargetIdx,
        kind: &TargetKind,
        sample_rate: f64,
        max_frames: u32,
    ) -> Result<Sink, BackendError> {
        Ok(match kind {
            TargetKind::BuiltinSynth => Sink::Instrument(builtin_synth(sample_rate, max_frames)?),
            TargetKind::MidiVirtualSource => {
                Sink::Midi(self.midi()?.open_virtual_source(VIRTUAL_SOURCE_NAME)?)
            }
            TargetKind::MidiDestination(port) => Sink::Midi(self.midi()?.open_destination(port)?),
            TargetKind::PluginInstrument(id) => {
                return Err(BackendError::NotSupported(format!("plugin instance {id}")));
            }
        })
    }
}

/// The Built-in Synth. Host track H5 puts its SoundFont player here
/// (`core_synth::instrument`); until then it is a silent instrument, not
/// an error, which would mark every track that plays it unroutable.
fn builtin_synth(
    sample_rate: f64,
    max_frames: u32,
) -> Result<Box<dyn InstrumentNode>, BackendError> {
    let _ = (sample_rate, max_frames);
    Ok(Box::new(SilentSynth))
}

/// An instrument that plays nothing.
#[derive(Debug, Default, Clone, Copy)]
pub struct SilentSynth;

impl InstrumentNode for SilentSynth {
    /// // RT
    fn midi(&mut self, _offset: u32, _msg: &[u8]) {}

    /// Silence. // RT
    fn render(&mut self, frames: u32, out: &mut StereoBuf) {
        out.clear(frames);
    }

    /// // RT
    fn reset(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_synth_is_a_silent_instrument() {
        let mut sinks = LinuxSinks::new();
        let made = sinks.make(TargetIdx(0), &TargetKind::BuiltinSynth, 48_000.0, 256);
        let Ok(Sink::Instrument(mut synth)) = made else {
            panic!("not an instrument: {made:?}");
        };
        let mut out = StereoBuf::new(256);
        out.left.fill(0.5);
        out.right.fill(-0.5);
        synth.midi(0, &[0x90, 60, 100]);
        synth.render(256, &mut out);
        assert!(out.left.iter().chain(out.right.iter()).all(|s| *s == 0.0));
        synth.reset();
        // No MIDI client was opened for it.
        assert!(sinks.midi.is_none());
    }
}
