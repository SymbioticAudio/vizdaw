//! Looper edits (looper design, "Undo in the app"): layers added, undone
//! and cleared, and a looper's settings, on the plug-in slot of a looper
//! ([`crate::looper`]).

use super::Report;
use super::audio::{self, AudioCmd};
use super::bounce::{Before, Made, keep_song_end, passes_end};
use super::media::{NewMedia, add_file};
use super::new_audio_track::{add_audio_track, index_below};
use crate::document::{Document, MediaOrigin, SlotOwner};
use crate::error::{ModelError, Result};
use crate::event::Fade;
use crate::ids::{AnyId, PluginInstanceId, SeqId, StripId};
use crate::looper::{
    LoopLayer, LoopRow, LoopSet, LoopStopAt, LoopUnit, MAX_LAYERS, check, is_looper, next_shown,
};
use crate::mixer::{Output, StripKind};
use crate::mixer_rules::check_routing;
use crate::query::seq_length;
use crate::time::Tick;
use std::sync::Arc;

/// What a finished layer was made as. A loop's first layer gives the row
/// all of it; a later one brings only its `speed` and `reversed`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NewLoop {
    /// The length setting's unit it was recorded with.
    pub unit: LoopUnit,
    /// The set number of bars or beats; 0 is Auto.
    pub count: u16,
    /// As [`LoopRow::beats`].
    pub beats: Option<u32>,
    /// As [`LoopRow::frames_exact`].
    pub frames_exact: f64,
    /// As [`LoopRow::rate`].
    pub rate: f64,
    /// As [`LoopRow::bpm`].
    pub bpm: f64,
    /// As [`LoopRow::beats_per_bar`].
    pub beats_per_bar: u16,
    /// As [`LoopRow::offset_beats`].
    pub offset_beats: f64,
    /// As [`LoopRow::on`].
    pub on: bool,
    /// As [`LoopLayer::speed`].
    pub speed: f32,
    /// As [`LoopLayer::reversed`].
    pub reversed: bool,
}

/// One change to a loop's settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LoopChange {
    /// The length setting, of an empty loop only.
    Length {
        /// Bars, beats or free.
        unit: LoopUnit,
        /// The number of bars or beats; 0 is Auto.
        count: u16,
    },
    /// The level in dB, −144 (−∞) … +12.
    Level(f32),
    /// Backward or not.
    Reverse(bool),
    /// Half speed or not.
    Half(bool),
    /// Where the loop goes; none is the looper's channel.
    Output(Option<Output>),
}

/// One new track that a loop is put on.
#[derive(Debug, Clone, PartialEq)]
pub struct LoopTrack {
    /// The track's name, and its channel's.
    pub name: String,
    /// Its file.
    pub media: NewMedia,
    /// The regions of that file.
    pub copies: Vec<LoopCopy>,
}

/// One copy of a loop on a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopCopy {
    /// Where it begins.
    pub tick: Tick,
    /// Its first frame in the file.
    pub source_offset: u64,
    /// Its length in frames.
    pub length: u64,
}

/// Looper edits. `loop_` is 0 for Loop 1 and 1 for Loop 2.
#[derive(Debug, Clone, PartialEq)]
pub enum LooperCmd {
    /// Add a finished layer and its file, after dropping the undone
    /// layers. The first layer of a loop makes the loop, and the first of
    /// both loops sets the sequence they belong to.
    AddLayer {
        /// The looper.
        slot: PluginInstanceId,
        /// The sequence it was made in.
        seq: SeqId,
        /// Which loop.
        loop_: u8,
        /// Its file.
        media: NewMedia,
        /// What it was made as.
        row: NewLoop,
    },
    /// Show the first `shown` layers (Undo and Redo on a loop's card),
    /// kept between 1 and all of them. Nothing on an empty loop.
    ShowLayers {
        /// The looper.
        slot: PluginInstanceId,
        /// Which loop.
        loop_: u8,
        /// How many layers.
        shown: u16,
    },
    /// Empty the loops marked true. Their length setting, level and
    /// output stay.
    Clear {
        /// The looper.
        slot: PluginInstanceId,
        /// Loop 1, Loop 2.
        loops: [bool; 2],
    },
    /// Change one loop's settings.
    Set {
        /// The looper.
        slot: PluginInstanceId,
        /// Which loop.
        loop_: u8,
        /// The change.
        change: LoopChange,
    },
    /// Change the looper's options.
    SetOptions {
        /// The looper.
        slot: PluginInstanceId,
        /// Take Turns.
        take_turns: bool,
        /// When Stop silences a loop.
        stop_at: LoopStopAt,
        /// With Song.
        with_song: bool,
    },
    /// Put a loop on new audio tracks, below the looper's own track or else
    /// at the end. Each has a channel of its own with the output, fader and
    /// pan of the looper's, or for a loop with an output of its own with that,
    /// at 0 dB and centred. The loop stays as it is.
    ///
    /// A copy that would make the song longer, and change what other tracks
    /// play by that, ends where the song ended, with a warning.
    ToTrack {
        /// The looper.
        slot: PluginInstanceId,
        /// Which loop.
        loop_: u8,
        /// The sequence the tracks are in.
        seq: SeqId,
        /// The tracks, from the top.
        tracks: Vec<LoopTrack>,
    },
}

impl LooperCmd {
    /// Stable command name. [`LooperCmd::label`] tells a first layer from
    /// an overdub, and Undo from Redo.
    pub fn name(&self) -> &'static str {
        match self {
            LooperCmd::AddLayer { .. } => "Record Loop",
            LooperCmd::ShowLayers { .. } => "Undo Layer",
            LooperCmd::Clear {
                loops: [true, true],
                ..
            } => "Clear Loops",
            LooperCmd::Clear { .. } => "Clear Loop",
            LooperCmd::Set { .. } | LooperCmd::SetOptions { .. } => "Change Looper",
            LooperCmd::ToTrack { .. } => "Loop to Track",
        }
    }

    /// The undo label of this command applied to `before`.
    pub fn label(&self, before: &Document) -> &'static str {
        let row = |slot: &PluginInstanceId, loop_: &u8| {
            before
                .plugin_slot(*slot)
                .and_then(|p| p.looper.as_deref())
                .and_then(|s| s.loops.get(usize::from(*loop_)))
        };
        match self {
            LooperCmd::AddLayer { slot, loop_, .. }
                if row(slot, loop_).is_some_and(|l| !l.layers.is_empty()) =>
            {
                "Overdub Loop"
            }
            LooperCmd::ShowLayers { slot, loop_, shown }
                if row(slot, loop_).is_some_and(|l| *shown > l.shown) =>
            {
                "Redo Layer"
            }
            _ => self.name(),
        }
    }
}

/// The strip of looper `slot`.
fn strip_of(d: &Document, slot: PluginInstanceId) -> Result<StripId> {
    check_looper(d, slot)?;
    match d.find_slot(slot) {
        Some(SlotOwner::Insert(strip, _) | SlotOwner::Eq(strip)) => Ok(strip),
        _ => Err(ModelError::invalid("that plug-in is not a looper")),
    }
}

/// Refuses a slot that holds no looper.
fn check_looper(d: &Document, slot: PluginInstanceId) -> Result<()> {
    let held = d
        .plugin_slot(slot)
        .ok_or(ModelError::UnknownId(AnyId::Plugin(slot)))?;
    let instrument = matches!(d.find_slot(slot), Some(SlotOwner::Instrument(_)));
    if instrument || !is_looper(&held.plugin) {
        return Err(ModelError::invalid("that plug-in is not a looper"));
    }
    Ok(())
}

/// Changes the loop set of looper `slot` with `f` and checks the result. A
/// looper without one starts from a new looper's, and stays without one if
/// `f` leaves it at that.
fn edit(
    d: &mut Document,
    slot: PluginInstanceId,
    f: impl FnOnce(&mut LoopSet) -> Result<()>,
) -> Result<()> {
    check_looper(d, slot)?;
    let held = d
        .plugin_slot(slot)
        .ok_or(ModelError::UnknownId(AnyId::Plugin(slot)))?;
    let (mut set, fresh) = match &held.looper {
        Some(old) => (old.as_ref().clone(), None),
        None => {
            let fresh = LoopSet::new(next_shown(d).unwrap_or(SeqId(0)));
            (fresh.clone(), Some(fresh))
        }
    };
    f(&mut set)?;
    check(d, &set)?;
    if fresh.as_ref() != Some(&set) {
        d.slot_mut(slot)?.looper = Some(Arc::new(set));
    }
    Ok(())
}

fn row_mut(set: &mut LoopSet, loop_: u8) -> Result<&mut LoopRow> {
    set.loops
        .get_mut(usize::from(loop_))
        .ok_or(ModelError::range("loop", loop_))
}

/// Puts `layer` on `l`, after its shown layers.
fn add_layer(l: &mut LoopRow, layer: LoopLayer, row: &NewLoop) -> Result<()> {
    if l.layers.is_empty() {
        l.unit = row.unit;
        l.count = row.count;
        l.beats = row.beats;
        l.frames_exact = row.frames_exact;
        l.rate = row.rate;
        l.bpm = row.bpm;
        l.beats_per_bar = row.beats_per_bar;
        l.offset_beats = row.offset_beats;
        l.on = row.on;
    } else {
        l.layers.truncate(usize::from(l.shown));
    }
    if l.layers.len() >= MAX_LAYERS {
        return Err(ModelError::invalid(format!(
            "a loop holds at most {MAX_LAYERS} layers"
        )));
    }
    l.layers.push_back(layer);
    l.shown = count(l);
    Ok(())
}

/// How many layers `l` has.
fn count(l: &LoopRow) -> u16 {
    u16::try_from(l.layers.len()).unwrap_or(u16::MAX)
}

/// Where in `seq` the new tracks of looper `slot` go: below the last track
/// that plays through its strip, else at the end.
pub fn track_index(d: &Document, seq: SeqId, slot: PluginInstanceId) -> Result<usize> {
    index_below(d, seq, strip_of(d, slot)?)
}

/// Makes one track of audio that `strip` played, at `index`; its media is of
/// `origin`. `routed` is where it went if not through the rest of `strip`.
/// Returns its regions.
fn add_track(
    d: &mut Document,
    seq: SeqId,
    index: usize,
    (strip, routed): (StripId, Option<Output>),
    t: &LoopTrack,
    origin: MediaOrigin,
    r: &mut Report,
) -> Result<Vec<Made>> {
    let media = add_file(d, &t.media, origin, r)?;
    let own = d.mixer().strip(strip)?;
    let set = match routed {
        // As it enters there.
        Some(output) => Some((output, 0.0, 0.0)),
        // The master's fader works on the new track too.
        None => (own.kind != StripKind::Master).then_some((own.output, own.gain_db, own.pan)),
    };
    let (lane, new) = add_audio_track(d, seq, index, &t.name, r)?;
    if let Some((output, gain_db, pan)) = set {
        let s = d.mixer_mut().strip_mut(new)?;
        (s.output, s.gain_db, s.pan) = (output, gain_db, pan);
    }
    let mut made = Vec::with_capacity(t.copies.len());
    for copy in &t.copies {
        let region = AudioCmd::Insert {
            seq,
            lane,
            tick: copy.tick,
            media,
            source_offset: copy.source_offset,
            length: copy.length,
            gain_db: 0.0,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
        };
        audio::apply(d, &region, r)?;
        if let Some(AnyId::Event(region)) = r.created.last() {
            made.push(Made {
                lane,
                strip: new,
                region: *region,
            });
        }
    }
    Ok(made)
}

pub(crate) fn apply(d: &mut Document, cmd: &LooperCmd, r: &mut Report) -> Result<()> {
    match cmd {
        LooperCmd::AddLayer {
            slot,
            seq,
            loop_,
            media,
            row,
        } => {
            d.sequence(*seq)?;
            let id = add_file(d, media, MediaOrigin::Looped, r)?;
            let layer = LoopLayer {
                media: id,
                speed: row.speed,
                reversed: row.reversed,
            };
            edit(d, *slot, |set| {
                if set.is_empty() {
                    set.seq = *seq;
                }
                add_layer(row_mut(set, *loop_)?, layer, row)
            })
        }
        LooperCmd::ShowLayers { slot, loop_, shown } => edit(d, *slot, |set| {
            let l = row_mut(set, *loop_)?;
            if !l.layers.is_empty() {
                l.shown = (*shown).clamp(1, count(l));
            }
            Ok(())
        }),
        LooperCmd::Clear { slot, loops } => edit(d, *slot, |set| {
            for (l, _) in set.loops.iter_mut().zip(loops).filter(|(_, c)| **c) {
                *l = l.cleared();
            }
            Ok(())
        }),
        LooperCmd::Set {
            slot,
            loop_,
            change,
        } => {
            edit(d, *slot, |set| {
                let l = row_mut(set, *loop_)?;
                match *change {
                    LoopChange::Length { unit, count } => {
                        let same = (l.unit, l.count) == (unit, count);
                        if !l.layers.is_empty() && !same {
                            return Err(ModelError::invalid("clear the loop to change its length"));
                        }
                        l.unit = unit;
                        l.count = count;
                    }
                    LoopChange::Level(db) => l.level_db = db,
                    LoopChange::Reverse(on) => l.reverse = on,
                    LoopChange::Half(on) => l.half = on,
                    LoopChange::Output(to) => l.output = to,
                }
                Ok(())
            })?;
            if matches!(change, LoopChange::Output(_)) {
                check_routing(d.mixer())?;
            }
            Ok(())
        }
        LooperCmd::SetOptions {
            slot,
            take_turns,
            stop_at,
            with_song,
        } => edit(d, *slot, |set| {
            set.take_turns = *take_turns;
            set.stop_at = *stop_at;
            set.with_song = *with_song;
            Ok(())
        }),
        LooperCmd::ToTrack {
            slot,
            loop_,
            seq,
            tracks,
        } => {
            let strip = strip_of(d, *slot)?;
            let set = d.plugin_slot(*slot).and_then(|p| p.looper.as_deref());
            let row = set.and_then(|s| s.loops.get(usize::from(*loop_)));
            let routed = row.and_then(|l| l.output);
            let first = index_below(d, *seq, strip)?;
            let before = d.clone();
            let (mut made, mut names) = (Vec::new(), Vec::new());
            for (i, t) in tracks.iter().enumerate() {
                let new = add_track(
                    d,
                    *seq,
                    first + i,
                    (strip, routed),
                    t,
                    MediaOrigin::Looped,
                    r,
                )?;
                names.extend(new.iter().map(|_| t.name.clone()));
                made.extend(new);
            }
            // One that starts there is meant to make the song longer.
            let end = seq_length(&before, *seq)?;
            let inside = tracks.iter().flat_map(|t| &t.copies).all(|c| c.tick < end);
            if inside && passes_end(d, *seq, &made, end)? {
                let before = Before::new(&before, *seq, &[])?;
                keep_song_end(d, &before, &made, &names, r)?;
            }
            Ok(())
        }
    }
}
