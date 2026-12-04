//! The Linux [`SinkFactory`]: the ALSA sequencer for the virtual source and
//! named destinations, and the Built-in Synth.

use crate::midi::{MidiSystem, list_destinations};
use core_engine::BackendError;
use core_engine::backend::{MidiBackend, MidiPortInfo};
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
            // The SoundFont player (host track H5). Without a font, or with
            // one it refuses, the error says why in the user's words and the
            // tracks that play it are unroutable.
            TargetKind::BuiltinSynth => {
                Sink::Instrument(core_synth::instrument(sample_rate, max_frames)?)
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Holds whether or not `VIZDAW_SOUNDFONT` names a font: the Built-in
    /// Synth is core-synth's player, or its error is the font's problem.
    #[test]
    fn the_builtin_synth_is_the_soundfont_player() {
        let mut sinks = LinuxSinks::new();
        let made = sinks.make(TargetIdx(0), &TargetKind::BuiltinSynth, 48_000.0, 256);
        match made {
            Ok(Sink::Instrument(_)) => assert_eq!(core_synth::font_problem(), None),
            Err(BackendError::Sounds(why)) => {
                assert_eq!(Some(why.clone()), core_synth::font_problem());
                if std::env::var_os(core_synth::FONT_ENV).is_none_or(|v| v.is_empty()) {
                    assert_eq!(why, core_synth::NO_FONT);
                }
            }
            other => panic!("not the Built-in Synth: {other:?}"),
        }
        // No MIDI client was opened for it.
        assert!(sinks.midi.is_none());
    }
}
