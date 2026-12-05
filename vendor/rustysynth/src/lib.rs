// VizDAW: a vendored copy of rustysynth 1.3.8 as published on crates.io,
// unchanged except where marked "VizDAW patch":
// - src/oscillator.rs: a looped voice moved back by one loop at most once
//   per sample, so a step longer than the loop (a high key or a wide pitch
//   bend on a short loop) read past the sample data and panicked on the
//   audio thread. The fix wraps the read position into the loop by as many
//   loops as it takes.
// - src/voice_collection.rs, src/voice.rs, src/synthesizer.rs: an exclusive
//   class (hi-hats) let the second zone of one note-on take the voice its
//   first zone had just started, so a stereo pair played one side only.
//   Voices now carry their note-on's number, and only an earlier note's
//   voices in the class end (all of them, not just one).
// The crate's licence is in LICENSE.txt beside this folder's Cargo.toml.

mod error;

mod array_math;
mod binary_reader;
mod four_cc;
mod read_counter;

mod generator;
mod generator_type;
mod instrument;
mod instrument_info;
mod instrument_region;
mod loop_mode;
mod preset;
mod preset_info;
mod preset_region;
mod sample_header;
mod soundfont;
mod soundfont_info;
mod soundfont_math;
mod soundfont_parameters;
mod soundfont_sampledata;
mod soundfont_version;
mod zone;
mod zone_info;

mod bi_quad_filter;
mod channel;
mod envelope_stage;
mod lfo;
mod modulation_envelope;
mod oscillator;
mod region_ex;
mod region_pair;
mod synthesizer;
mod synthesizer_settings;
mod voice;
mod voice_collection;
mod volume_envelope;

mod midifile;
mod midifile_looptype;
mod midifile_sequencer;

mod chorus;
mod reverb;

pub use self::error::MidiFileError;
pub use self::error::SoundFontError;
pub use self::error::SynthesizerError;
pub use self::instrument::Instrument;
pub use self::instrument_region::InstrumentRegion;
pub use self::loop_mode::LoopMode;
pub use self::midifile::MidiFile;
pub use self::midifile_looptype::MidiFileLoopType;
pub use self::midifile_sequencer::MidiFileSequencer;
pub use self::preset::Preset;
pub use self::preset_region::PresetRegion;
pub use self::sample_header::SampleHeader;
pub use self::soundfont::SoundFont;
pub use self::soundfont_info::SoundFontInfo;
pub use self::soundfont_version::SoundFontVersion;
pub use self::synthesizer::Synthesizer;
pub use self::synthesizer_settings::SynthesizerSettings;
