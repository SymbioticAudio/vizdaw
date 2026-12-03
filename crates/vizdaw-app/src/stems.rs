//! File › Import Stems Folder…: the sheet's state and what it sends.
//!
//! The sheet is the store's, not a document's, because the import only ever
//! makes a new project, and it opens with no project open. The chosen folder
//! is read off the UI thread
//! ([`DocumentStore::begin_stems_import`](crate::DocumentStore::begin_stems_import);
//! only the newest read lands, a refusal is the alert "Import Failed"), then
//! the sheet shows with every track ticked and bar 1 at the core's guess.
//! Import makes a project at the stems' rate; an import that fails or is
//! cancelled takes it with it.

use std::collections::BTreeSet;

use vizdaw_ffi::{StemTrackRow, StemsImportRequestRow, StemsInfoRow};

// ---- strings ----

/// The sheet's title.
pub const TITLE: &str = "Import Stems Folder";
/// The rows' labels.
pub const SONG: &str = "Song";
pub const TEMPO: &str = "Tempo";
pub const BAR_1: &str = "Bar 1";
/// The unit after the tempo field, when the MIDI gives no tempo.
pub const BPM: &str = "BPM";
/// The buttons that move bar 1.
pub const BEAT_BACK: &str = "\u{25C0} beat";
pub const BEAT_ON: &str = "beat \u{25B6}";
/// Where bar 1 is with a typed tempo.
pub const AUDIO_START: &str = "start of the audio";
/// What a track has.
pub const AUDIO_AND_MIDI: &str = "audio + MIDI";
pub const AUDIO: &str = "audio";
pub const MIDI: &str = "MIDI";
pub const CANCEL: &str = "Cancel";
pub const IMPORT: &str = "Import";

/// What `track` has, beside its tick box; empty for a track whose only file
/// can't be read.
pub fn files_label(track: &StemTrackRow) -> &'static str {
    match (track.audio, track.midi) {
        (true, true) => AUDIO_AND_MIDI,
        (true, false) => AUDIO,
        (false, true) => MIDI,
        (false, false) => "",
    }
}

// ---- the sheet ----

/// The import sheet: the folder as read, and the user's choices.
#[derive(Debug, Clone, PartialEq)]
pub struct StemsSheet {
    path: String,
    info: StemsInfoRow,
    shown: bool,
    /// The beat bar 1's line goes on, an index into the info's
    /// `beat_seconds`.
    pub downbeat: u32,
    /// The typed tempo; only looked at when [`needs_tempo`](Self::needs_tempo).
    pub tempo_text: String,
    /// The names of the tracks that are not ticked.
    pub left_out: BTreeSet<String>,
}

impl StemsSheet {
    /// The sheet for the folder `path`, read as `info`. When `before` was the
    /// same folder with the same tracks, the user's choices are kept. A
    /// downbeat nobody moved is the new guess, and so is a moved one when
    /// the beats are others: its number means another place then.
    pub(crate) fn new(path: String, info: StemsInfoRow, before: Option<StemsSheet>) -> Self {
        let mut sheet = StemsSheet {
            downbeat: info.downbeat,
            tempo_text: String::new(),
            left_out: BTreeSet::new(),
            shown: true,
            path,
            info,
        };
        if let Some(old) = before.filter(|old| sheet.same_tracks(old)) {
            let moved = old.downbeat != old.info.downbeat;
            if moved && old.info.beat_seconds == sheet.info.beat_seconds {
                sheet.downbeat = old.downbeat;
            }
            sheet.tempo_text = old.tempo_text;
            sheet.left_out = old.left_out;
        }
        sheet
    }

    /// Whether `other` shows the same folder with the same tracks, whatever
    /// is wrong with them.
    fn same_tracks(&self, other: &StemsSheet) -> bool {
        fn files(t: &StemTrackRow) -> (&str, bool, bool) {
            (&t.name, t.audio, t.midi)
        }
        self.path == other.path
            && self.info.song == other.info.song
            && self
                .info
                .tracks
                .iter()
                .map(files)
                .eq(other.info.tracks.iter().map(files))
    }

    /// The chosen folder.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The folder as read.
    pub fn info(&self) -> &StemsInfoRow {
        &self.info
    }

    /// Whether the sheet is up.
    pub fn shown(&self) -> bool {
        self.shown
    }

    pub(crate) fn hide(&mut self) {
        self.shown = false;
    }

    /// Whether the track `name` is to be imported.
    pub fn ticked(&self, name: &str) -> bool {
        !self.left_out.contains(name)
    }

    /// Ticks the track `name`, or not.
    pub fn tick(&mut self, name: &str, on: bool) {
        if on {
            self.left_out.remove(name);
        } else {
            self.left_out.insert(name.to_owned());
        }
    }

    /// Whether the MIDI gives no tempo, so the user types one and bar 1 is
    /// the start of the audio.
    pub fn needs_tempo(&self) -> bool {
        self.info.tempo_low.is_none()
    }

    /// The MIDI's tempo: "follows the song (132.8-134.9)".
    pub fn tempo_label(&self) -> Option<String> {
        let low = format!("{:.1}", self.info.tempo_low?);
        let high = format!("{:.1}", self.info.tempo_high?);
        Some(if low == high {
            format!("follows the song ({low})")
        } else {
            format!("follows the song ({low}-{high})")
        })
    }

    /// Where in the audio bar 1's line goes: "7.6 s".
    pub fn bar_label(&self) -> String {
        let beat = usize::try_from(self.downbeat).ok();
        let at = beat.and_then(|b| self.info.beat_seconds.get(b));
        format!("{:.1} s", at.copied().unwrap_or(0.0))
    }

    /// The last of the song's beats (0 when there are none).
    fn last_beat(&self) -> u32 {
        u32::try_from(self.info.beat_seconds.len().saturating_sub(1)).unwrap_or(u32::MAX)
    }

    /// Moves bar 1's line by `by` beats, within the song.
    pub fn move_downbeat(&mut self, by: i32) {
        self.downbeat = self
            .downbeat
            .saturating_add_signed(by)
            .min(self.last_beat());
    }

    /// The typed tempo, when it is one.
    fn typed_tempo(&self) -> Option<f64> {
        let bpm: f64 = self.tempo_text.trim().parse().ok()?;
        (5.0..=999.0).contains(&bpm).then_some(bpm)
    }

    /// Whether Import can go: a track is ticked, none that is ticked has a
    /// problem, and there is a tempo.
    pub fn can_import(&self) -> bool {
        let mut ticked = self
            .info
            .tracks
            .iter()
            .filter(|t| self.ticked(&t.name))
            .peekable();
        ticked.peek().is_some()
            && ticked.all(|t| t.problem.is_none())
            && (!self.needs_tempo() || self.typed_tempo().is_some())
    }

    /// The request Import sends. It says what all the tracks were, so the job
    /// fails if any of them changed since.
    pub fn request(&self) -> StemsImportRequestRow {
        let names = self.info.tracks.iter().map(|t| &t.name);
        let (downbeat, tempo) = if self.needs_tempo() {
            (None, self.typed_tempo())
        } else {
            (Some(self.downbeat), None)
        };
        StemsImportRequestRow {
            path: self.path.clone(),
            downbeat,
            tempo,
            leave_out: names.filter(|n| !self.ticked(n)).cloned().collect(),
            expected: Some(self.info.tracks.clone()),
        }
    }
}
