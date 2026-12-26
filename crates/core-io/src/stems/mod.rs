//! Importing a folder of exported stems (audio and MIDI) as a project: this
//! part reads the folder, groups its files into tracks, and works out the
//! project's tempo and meter maps from the MIDI files' own.

mod downbeat;
mod folder;
mod grid;

use std::path::PathBuf;

pub use downbeat::{Onset, guess};
pub use folder::{group, list, read, role_of};
pub use grid::{
    FIT_LIMIT, GRID_LIMIT, Grid, MAX_BEATS, MapOf, beat_times, choose, max_error, shift_for,
    shift_meter, smooth,
};

/// What a stem is, in the order its track goes in; `Ord` is that order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    /// The lead vocal.
    Vocals,
    /// Backing, background or harmony vocals, a choir.
    BackingVocals,
    /// A drum kit or a part of one.
    Drums,
    /// Percussion.
    Percussion,
    /// Bass.
    Bass,
    /// Guitar.
    Guitar,
    /// Keys, piano, organ.
    Keyboards,
    /// Synths, pads, arps, leads.
    Synths,
    /// Strings.
    Strings,
    /// Brass and horns.
    Brass,
    /// None of the others.
    Other,
    /// Effects.
    Fx,
    /// The whole song mixed down; always last.
    FullMix,
}

/// The files `list` found, sorted by name ignoring case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundFiles {
    /// The audio files at the top level, one format of each stem.
    pub audio: Vec<PathBuf>,
    /// The `.mid` and `.midi` files, to eight folders deep.
    pub midi: Vec<PathBuf>,
    /// What was passed over, as paths relative to the folder.
    pub skipped: Vec<String>,
}

/// One track's files: an audio file, a MIDI file, or both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StemGroup {
    /// The track's name; unique in its folder ignoring case, never empty.
    pub name: String,
    /// What the stem is.
    pub role: Role,
    /// Its audio file.
    pub audio: Option<PathBuf>,
    /// Its MIDI file.
    pub midi: Option<PathBuf>,
}

/// A folder of stems, grouped and in track order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StemsFolder {
    /// The song's name.
    pub song: String,
    /// The tracks, by role and then by file name; the full mix is last.
    pub groups: Vec<StemGroup>,
    /// What was passed over, as paths relative to the folder.
    pub skipped: Vec<String>,
}

/// Said when a folder has no stems.
pub const NO_STEMS: &str = "There are no stems in this folder.";
/// Said when a folder holds more than is sensible to read.
pub const TOO_MANY: &str = "This folder holds too many files.";
