//! Loops in the song (looper design, "How it is built"): what a looper
//! effect recorded, kept on its plug-in slot as two rows of layers over
//! media items. Edits are in `crate::command::looper`; the effect itself is
//! not known here, so its small enums are mirrored.

use crate::document::{DestKind, Document};
use crate::error::{ModelError, Result};
use crate::event::EventBody;
use crate::ids::{AnyId, MediaId, PluginInstanceId, SeqId};
use crate::mixer::{Output, PluginFormat, PluginRef, PluginSlot};
use crate::mixer_rules::{Feeders, check_loop_output};
use crate::tempo::Bpm;
use im::Vector;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeSet;
use std::ops::RangeInclusive;
use std::sync::Arc;

/// The unit ID of the built-in looper.
pub const LOOPER_ID: &str = "looper";
/// The most layers one loop holds, undone ones included.
pub const MAX_LAYERS: usize = 128;
/// The sample rates a loop may be made at.
const RATES: RangeInclusive<f64> = 8_000.0..=768_000.0;
/// The sound a looper's memory holds, over both loops and all their layers,
/// in seconds. It comes in whole chunks, so a little more fits.
pub const LOOPER_SECONDS: f64 = 600.0;
/// The longest loop, and the longest layer of one, in seconds: longer than
/// the memory, for what is left out as silent, and Half, can make a layer
/// longer.
pub const LONGEST_LOOP_SECONDS: u32 = 40 * 60;
/// The farthest a loop may be from its looper's origin, in quarter notes.
const MAX_OFFSET: f64 = 1_000_000.0;

/// Whether `plugin` is the built-in looper, the only plug-in whose slot
/// holds loops.
pub fn is_looper(plugin: &PluginRef) -> bool {
    plugin.format == PluginFormat::Builtin && plugin.id == LOOPER_ID
}

/// What a loop's length is counted in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopUnit {
    /// Whole bars.
    #[default]
    Bars,
    /// Whole beats.
    Beats,
    /// The exact time between the two presses.
    Free,
}

/// When Stop silences a playing loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopStopAt {
    /// At once.
    #[default]
    Now,
    /// At the end of the loop.
    LoopEnd,
    /// Fading over the rest of the loop.
    Fade,
}

/// A looper's two loops and its options.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoopSet {
    /// The sequence the loops belong to: the one the first was made in.
    /// It means nothing while both loops are empty.
    pub seq: SeqId,
    /// Take Turns: one loop plays at a time.
    pub take_turns: bool,
    /// When a stopped loop falls silent.
    pub stop_at: LoopStopAt,
    /// With Song: the song's Play and Stop also start and stop the loops.
    pub with_song: bool,
    /// Loop 1 and Loop 2.
    pub loops: [LoopRow; 2],
}

/// One loop: its length setting, what it was recorded as, how it plays and
/// its layers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoopRow {
    /// The length setting's unit.
    pub unit: LoopUnit,
    /// The set number of bars or beats; 0 is Auto. Ignored for
    /// [`LoopUnit::Free`].
    pub count: u16,
    /// The recorded length in beats with Half off, if it is a whole number.
    pub beats: Option<u32>,
    /// The loop's exact length in frames at [`LoopRow::rate`], with Half
    /// off. 0 while empty, as the next three.
    #[serde(deserialize_with = "number")]
    pub frames_exact: f64,
    /// The sample rate the loop was made at. Its files may have another.
    #[serde(deserialize_with = "number")]
    pub rate: f64,
    /// The tempo it was made at.
    #[serde(deserialize_with = "number")]
    pub bpm: f64,
    /// The meter's numerator at its start.
    pub beats_per_bar: u16,
    /// Its distance from the looper's origin, in quarter notes.
    #[serde(deserialize_with = "number")]
    pub offset_beats: f64,
    /// Level in dB.
    #[serde(deserialize_with = "number")]
    pub level_db: f32,
    /// Where it goes. None: this channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Output>,
    /// Plays backward.
    pub reverse: bool,
    /// Plays at half speed, an octave down.
    pub half: bool,
    /// On: the song's Play starts it.
    pub on: bool,
    /// How many layers sound, from the first; the rest are undone.
    pub shown: u16,
    /// Every layer, oldest first, undone ones included.
    pub layers: Vector<LoopLayer>,
}

/// One layer of a loop.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoopLayer {
    /// Its audio, as it was played.
    pub media: MediaId,
    /// How many of its frames pass per frame heard with Half off: 1, or 2
    /// if it was made at half speed.
    #[serde(deserialize_with = "number")]
    pub speed: f32,
    /// Whether the loop was reversed when it was made.
    pub reversed: bool,
}

/// Where a loop stands after a press: what
/// [`History::capture_loops`](crate::history::History::capture_loops) keeps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopPlace {
    /// As [`LoopRow::on`].
    pub on: bool,
    /// As [`LoopRow::offset_beats`].
    pub offset_beats: f64,
}

/// A number, or NaN for the `null` one that is not finite is written as:
/// [`problems`] then refuses it and names its slot.
fn number<'de, D: Deserializer<'de>, T: Deserialize<'de> + From<f32>>(
    d: D,
) -> std::result::Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_else(|| T::from(f32::NAN)))
}

impl Default for LoopRow {
    /// An empty loop: bars, Auto, at 0 dB.
    fn default() -> LoopRow {
        LoopRow {
            unit: LoopUnit::default(),
            count: 0,
            beats: None,
            frames_exact: 0.0,
            rate: 0.0,
            bpm: 0.0,
            beats_per_bar: 0,
            offset_beats: 0.0,
            level_db: 0.0,
            output: None,
            reverse: false,
            half: false,
            on: false,
            shown: 0,
            layers: Vector::new(),
        }
    }
}

impl LoopRow {
    /// This loop after a Clear: empty, with its length setting, level and
    /// output.
    pub fn cleared(&self) -> LoopRow {
        LoopRow {
            unit: self.unit,
            count: self.count,
            level_db: self.level_db,
            output: self.output,
            ..LoopRow::default()
        }
    }
}

impl LoopSet {
    /// Two empty loops with the options of a new looper.
    pub fn new(seq: SeqId) -> LoopSet {
        LoopSet {
            seq,
            take_turns: false,
            stop_at: LoopStopAt::default(),
            with_song: true,
            loops: [LoopRow::default(), LoopRow::default()],
        }
    }

    /// Whether the song's Play starts loop `i` (0 is Loop 1) when it starts
    /// the looper's loops. When they take turns it starts only one.
    pub fn starts(&self, i: usize) -> bool {
        let on = |l: &LoopRow| l.on && !l.layers.is_empty();
        let [one, _] = &self.loops;
        self.loops.get(i).is_some_and(on) && !(i == 1 && self.take_turns && on(one))
    }

    /// Whether neither loop has a layer.
    pub fn is_empty(&self) -> bool {
        self.loops.iter().all(|l| l.layers.is_empty())
    }

    /// The media of every layer, undone ones included.
    pub fn media(&self) -> impl Iterator<Item = MediaId> + '_ {
        self.loops
            .iter()
            .flat_map(|l| l.layers.iter().map(|x| x.media))
    }
}

/// Every loop set of `d` with its slot.
pub fn loop_sets(d: &Document) -> impl Iterator<Item = (PluginInstanceId, &LoopSet)> + '_ {
    d.mixer()
        .slots()
        .filter_map(|(_, p)| Some((p.id, p.looper.as_deref()?)))
}

/// After an undo or a redo from `left` to `now`: starting and stopping are not
/// steps, so a loop that both have stands as it did. It is the same loop if
/// its first layer is.
pub(crate) fn keep_places(left: &Document, now: &mut Document) {
    let mut kept = Vec::new();
    for (slot, was) in loop_sets(left) {
        let Some(is) = now.plugin_slot(slot).and_then(|p| p.looper.as_deref()) else {
            continue;
        };
        let mut set = is.clone();
        for (to, from) in set.loops.iter_mut().zip(&was.loops) {
            let first = |l: &LoopRow| l.layers.front().map(|x| x.media);
            if first(from).is_some() && first(from) == first(to) {
                to.on = from.on;
                to.offset_beats = from.offset_beats;
            }
        }
        if set != *is {
            kept.push((slot, set));
        }
    }
    for (slot, set) in kept {
        if let Ok(p) = now.slot_mut(slot) {
            p.looper = Some(std::sync::Arc::new(set));
        }
    }
}

/// Every media item some loop uses, undone layers included.
pub fn looped_media(d: &Document) -> BTreeSet<MediaId> {
    loop_sets(d).flat_map(|(_, s)| s.media()).collect()
}

/// The sequence shown when the one shown is gone, as the app picks it: the
/// first no reference uses, else the first.
pub(crate) fn next_shown(d: &Document) -> Option<SeqId> {
    let used: BTreeSet<SeqId> = d
        .all_events()
        .filter_map(|(_, e)| match e.body {
            EventBody::Reference { seq, .. } => Some(seq),
            _ => None,
        })
        .collect();
    let seqs = d.sequences();
    seqs.keys()
        .find(|s| !used.contains(s))
        .or_else(|| seqs.keys().next())
        .copied()
}

/// Sequence `gone` has left `d`: the loops that belonged to it now belong
/// to the sequence shown next, and With Song goes off, so its Play does not
/// start loops made elsewhere. Refused when no sequence is left.
pub(crate) fn sequence_removed(d: &mut Document, gone: SeqId) -> Result<()> {
    let slots: Vec<PluginInstanceId> = loop_sets(d)
        .filter(|(_, s)| s.seq == gone && !s.is_empty())
        .map(|(id, _)| id)
        .collect();
    if slots.is_empty() {
        return Ok(());
    }
    let next = next_shown(d).ok_or(ModelError::LoopsNeedSequence)?;
    for id in slots {
        if let Some(s) = d.slot_mut(id)?.looper.as_mut() {
            let s = Arc::make_mut(s);
            s.seq = next;
            s.with_song = false;
        }
    }
    Ok(())
}

/// Takes the loop files `after` no longer uses out of its pool: those a
/// loop of `before` used and no loop or region uses now (a cleared loop, a
/// dropped layer, a removed looper). The undo history keeps them. Returns
/// what went.
pub(crate) fn drop_unused_media(before: &Document, after: &mut Document) -> Vec<MediaId> {
    if after.mixer().strips().ptr_eq(before.mixer().strips()) {
        return Vec::new();
    }
    let still = looped_media(after);
    let mut gone: Vec<MediaId> = looped_media(before)
        .into_iter()
        .filter(|m| !still.contains(m))
        .filter(|m| {
            after
                .media()
                .get(m)
                .is_some_and(|i| i.origin == crate::document::MediaOrigin::Looped)
        })
        .collect();
    if gone.is_empty() {
        return gone;
    }
    let regions: BTreeSet<MediaId> = after
        .all_events()
        .filter_map(|(_, e)| match e.body {
            EventBody::AudioRegion { media, .. } => Some(media),
            _ => None,
        })
        .collect();
    gone.retain(|m| !regions.contains(m));
    for m in &gone {
        after.media_mut().remove(m);
    }
    gone
}

/// Turns off every empty loop of a loaded song that a file has on or with
/// layers shown: there is nothing to play.
pub(crate) fn settle_empty(d: &mut Document) {
    let wrong = |l: &LoopRow| l.layers.is_empty() && (l.on || l.shown != 0);
    let slots: Vec<PluginInstanceId> = loop_sets(d)
        .filter(|(_, s)| s.loops.iter().any(wrong))
        .map(|(id, _)| id)
        .collect();
    for id in slots {
        if let Ok(PluginSlot {
            looper: Some(s), ..
        }) = d.slot_mut(id)
        {
            for l in Arc::make_mut(s).loops.iter_mut().filter(|l| wrong(l)) {
                l.on = false;
                l.shown = 0;
            }
        }
    }
}

/// Checks a loop set's values and that its media and sequence exist in `d`;
/// the first problem, with the loop it is in.
pub(crate) fn check(d: &Document, set: &LoopSet) -> Result<()> {
    if !set.is_empty() {
        d.sequence(set.seq)?;
    }
    for l in &set.loops {
        check_row(d, l)?;
    }
    Ok(())
}

fn need(ok: bool, field: &'static str, value: impl std::fmt::Display) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(ModelError::range(field, value))
    }
}

fn check_row(d: &Document, l: &LoopRow) -> Result<()> {
    crate::mixer_rules::level("loop.level_db", f64::from(l.level_db))?;
    need(
        l.offset_beats.abs() <= MAX_OFFSET,
        "loop.offset_beats",
        l.offset_beats,
    )?;
    let full = !l.layers.is_empty();
    // Only an empty loop has no rate, length or tempo.
    let frames = 1.0..=l.rate * f64::from(LONGEST_LOOP_SECONDS);
    let tempos = Bpm::MIN.as_f64()..=Bpm::MAX.as_f64();
    for (field, v, range) in [
        ("loop.rate", l.rate, RATES),
        ("loop.frames_exact", l.frames_exact, frames),
        ("loop.bpm", l.bpm, tempos),
    ] {
        need(range.contains(&v) || (!full && v == 0.0), field, v)?;
    }
    need(l.layers.len() <= MAX_LAYERS, "loop.layers", l.layers.len())?;
    if !full {
        return Ok(());
    }
    need(l.beats != Some(0), "loop.beats", 0)?;
    need(l.beats_per_bar > 0, "loop.beats_per_bar", l.beats_per_bar)?;
    let shown = usize::from(l.shown);
    need((1..=l.layers.len()).contains(&shown), "loop.shown", l.shown)?;
    for x in &l.layers {
        need(x.speed == 1.0 || x.speed == 2.0, "loop.speed", x.speed)?;
        if !d.media().contains_key(&x.media) {
            return Err(ModelError::UnknownId(AnyId::Media(x.media)));
        }
    }
    Ok(())
}

/// Every looper problem of `d`, each naming its slot, for
/// [`crate::rules::validate`].
pub(crate) fn problems(d: &Document) -> Vec<String> {
    let instruments = d.instruments().values().filter_map(|x| match &x.kind {
        DestKind::PluginInstrument { slot } => Some((x.id.to_string(), slot, None)),
        DestKind::MidiEndpoint { .. } => None,
    });
    let chains = d
        .mixer()
        .slots()
        .map(|(s, p)| (s.to_string(), p, is_looper(&p.plugin).then_some(s)));
    let mut feeders = Feeders::new(d.mixer());
    instruments
        .chain(chains)
        .filter_map(|(owner, p, strip)| {
            let set = p.looper.as_deref()?;
            let r = match strip {
                Some(strip) => check(d, set).and_then(|()| {
                    let mut outputs = set.loops.iter().filter_map(|l| l.output);
                    outputs.try_for_each(|o| check_loop_output(d.mixer(), strip, o, &mut feeders))
                }),
                None => Err(ModelError::invalid("loops on a slot that is not a looper")),
            };
            r.err().map(|e| format!("{owner}/{}: {e}", p.id))
        })
        .collect()
}
