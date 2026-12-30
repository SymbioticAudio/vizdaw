//! A looper as its panel needs it (looper design, "The panel"): what the
//! song and the session know. What the loops are doing right now is the
//! loop store's [`LooperView`].

use crate::edit::MonitorModeRow;
use core_model::ids::LaneId;
use core_model::looper::{LoopStopAt, LoopUnit};

pub use core_host::builtin::looper::LooperView;

/// One looper of the song.
#[derive(Debug, Clone, PartialEq)]
pub struct LooperRow {
    /// Loop 1 and Loop 2.
    pub loops: [LooperLoopRow; 2],
    /// Take Turns: one loop plays at a time.
    pub take_turns: bool,
    /// When a stopped loop falls silent.
    pub stop_at: LoopStopAt,
    /// With Song: the song's Play and Stop also start and stop the loops.
    pub with_song: bool,
    /// The song's tempo where it is now.
    pub bpm: f64,
    /// The rate [`LooperView`]'s frames are counted at; 0 while no engine
    /// runs.
    pub sample_rate: f64,
    /// The track whose input the strip would hear; none for a strip
    /// without one, such as a bus.
    pub input: Option<LooperInputRow>,
    /// That track has an input, and it does not reach the strip now.
    pub not_hearing: bool,
    /// The strip mixes live and played-back sound, so the looper would be
    /// better on the input's own strip.
    pub own_strip: bool,
}

/// One loop of a looper.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LooperLoopRow {
    /// The length setting's unit.
    pub unit: LoopUnit,
    /// The set number of bars or beats; 0 is Auto.
    pub count: u16,
    /// The beats in a bar: the loop's own once it is recorded, the song's
    /// where it is now before that.
    pub beats_per_bar: u16,
    /// The recorded length in beats with Half off; none for a free loop
    /// and for an empty one.
    pub beats: Option<u32>,
    /// Level in dB.
    pub level_db: f32,
    /// Plays backward.
    pub reverse: bool,
    /// Plays at half speed, an octave down.
    pub half: bool,
    /// How many layers it has, undone ones included.
    pub layers: u16,
    /// How many of them sound.
    pub shown: u16,
    /// Its recording ended because the looper's memory is full.
    pub full: bool,
    /// The file of a layer is missing.
    pub missing: bool,
    /// Why a layer's file could not be written, as a sentence.
    pub file_error: Option<String>,
}

/// What To Track made of a loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToTrackReport {
    /// 0 is Loop 1.
    pub loop_: u8,
    /// The new tracks, from the top.
    pub tracks: Vec<LaneId>,
    /// One track for each layer.
    pub split: bool,
    /// The copies on each track.
    pub copies: usize,
    /// Whether they fill the song's loop range.
    pub in_range: bool,
    /// Effects after the looper on its strip are not on the tracks.
    pub effects_not_copied: bool,
}

/// The track a looper listens to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LooperInputRow {
    /// Its sequence.
    pub seq: u64,
    /// The track.
    pub lane: u64,
    /// When its input is heard.
    pub monitoring: MonitorModeRow,
}
