//! The Windows [`SinkFactory`]: WinMM for named MIDI destinations (no virtual
//! source), and the Built-in Synth.

use crate::midi::{MidiSystem, VIRTUAL_NOT_ON_WINDOWS, list_destinations};
use core_engine::BackendError;
use core_engine::backend::{MidiBackend, MidiPortInfo};
use core_engine::engine::SinkFactory;
use core_engine::render::Sink;
use core_engine::schedule::{TargetIdx, TargetKind};

/// Creates platform sinks; the MIDI sender is started on first use.
#[derive(Debug, Default)]
pub struct WindowsSinks {
    midi: Option<MidiSystem>,
}

impl WindowsSinks {
    /// No MIDI sender yet.
    pub fn new() -> WindowsSinks {
        WindowsSinks::default()
    }

    fn midi(&mut self) -> Result<&mut MidiSystem, BackendError> {
        if self.midi.is_none() {
            self.midi = Some(MidiSystem::new("VizDAW")?);
        }
        self.midi.as_mut().ok_or(BackendError::NoDevice)
    }
}

impl SinkFactory for WindowsSinks {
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
                return Err(BackendError::Unavailable(VIRTUAL_NOT_ON_WINDOWS.into()));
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
        let mut sinks = WindowsSinks::new();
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
        // No MIDI sender was started for it.
        assert!(sinks.midi.is_none());
    }

    #[test]
    fn the_virtual_source_is_not_available_on_windows() {
        let mut sinks = WindowsSinks::new();
        let made = sinks.make(TargetIdx(0), &TargetKind::MidiVirtualSource, 48_000.0, 256);
        match made {
            Err(BackendError::Unavailable(why)) => assert_eq!(why, VIRTUAL_NOT_ON_WINDOWS),
            other => panic!("not unavailable: {other:?}"),
        }
        assert!(sinks.midi.is_none());
    }
}
