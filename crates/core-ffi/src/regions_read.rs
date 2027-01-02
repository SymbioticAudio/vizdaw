//! Read-backs of regions, the document's maps and play settings (gap slice
//! Task 18). Everything here reads a `&Document`; nothing changes it.

use crate::error::VizError;
use crate::events::{MeterEntryRow, TempoPointRow};
use core_model::diff::{region_name, shown_name};
use core_model::document::Document;
use core_model::event::{EventBody, FadeShape, LoopCount};
use core_model::ids::{LaneId, SeqId};

/// A loop count as `region.loop` and `sequence.set_reference` take it: 0
/// for fill (until the next region).
fn loops(l: &LoopCount) -> u32 {
    match l {
        LoopCount::Fill => 0,
        LoopCount::Count(n) => *n,
    }
}
use core_model::shape::SegmentShape;

/// A reference's read-back.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ReferenceReadRow {
    /// The sequence it plays.
    pub target: u64,
    /// That sequence's name, as the lists show it.
    pub target_name: String,
    /// The per-use length in ticks; none: the sequence's own.
    pub length: Option<i64>,
    /// The number of plays, 0 for fill (as `sequence.set_reference` takes
    /// it).
    pub loop_count: u32,
    /// Semitones.
    pub transpose: i8,
}

/// One audio or MIDI region or reference of a track's active take.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RegionReadRow {
    /// Event id.
    pub event: u64,
    /// Track id.
    pub lane: u64,
    /// `"audio"`, `"midi"` or `"reference"` (MIDI regions Task 17).
    pub kind: String,
    /// As the lists name it: a region's own name, else its media's (audio)
    /// or its track's (MIDI); a reference's sequence name.
    pub name: String,
    /// An audio region's media; none for a MIDI region or a reference.
    pub media: Option<u64>,
    /// Start, in ticks.
    pub tick: i64,
    /// An audio region's length in sample frames of its media; a MIDI
    /// region's in ticks; a reference's use in ticks.
    pub length: u64,
    /// Where in the media the region starts, in frames (0 for a reference).
    pub source_offset: u64,
    /// Gain in dB as text (`"-3"`, `"-inf"` when silent; `"0"` for a
    /// reference), as `region.set_gain` takes it.
    pub gain_db: String,
    /// Fade in, in whole milliseconds (as `region.set_fades` takes it).
    pub fade_in_ms: u64,
    /// Fade out, in whole milliseconds.
    pub fade_out_ms: u64,
    /// Fade in shape, as `region.set_fade_shape` spells it (empty for a
    /// reference).
    pub fade_in_shape: String,
    /// Fade out shape, likewise.
    pub fade_out_shape: String,
    /// Set for a reference.
    pub reference: Option<ReferenceReadRow>,
    /// Muted (the event's own mute; MIDI regions Task 17).
    pub mute: bool,
    /// How often it plays: 1 for an audio region, a MIDI region's or a
    /// reference's loop count, 0 for until the next region (a reference:
    /// fill).
    pub loop_count: u32,
    /// The events a MIDI region holds, hidden ones included; the hits of a
    /// pattern's one pass, muted ones included; 0 for the others.
    pub events: u64,
}

/// A sequence's tempo and meter maps.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SeqMapsRow {
    /// Sequence id.
    pub seq: u64,
    /// Tempo points in index order, point 0 first.
    pub tempo: Vec<TempoPointRow>,
    /// Meter entries in index order, entry 0 first.
    pub meter: Vec<MeterEntryRow>,
}

/// A track's play settings.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct LanePlayRow {
    /// Sequence id.
    pub seq: u64,
    /// Track id.
    pub lane: u64,
    /// `"off"`, a grid as `lane.set_play_quantize` names it, or the grid's
    /// ticks as text when it is none of those.
    pub play_quantize: String,
    /// Ticks, early (negative) or late.
    pub play_shift: i64,
}

/// Everything `state.get document` adds for the whole song.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct DocumentReadRow {
    /// Per sequence.
    pub maps: Vec<SeqMapsRow>,
    /// Per track of every sequence.
    pub play: Vec<LanePlayRow>,
}

fn bad(message: String) -> VizError {
    VizError::Model { message }
}

fn shape_word(shape: FadeShape) -> &'static str {
    match shape {
        FadeShape::Linear => "linear",
        FadeShape::EqualPower => "equal_power",
        FadeShape::Exponential => "exponential",
        FadeShape::SCurve => "s_curve",
    }
}

/// A tempo or automation shape as `transport.set_tempo` spells it (the
/// plain word; a bend other than the default is not part of the word).
pub fn segment_word(shape: SegmentShape) -> &'static str {
    match shape {
        SegmentShape::Straight => "straight",
        SegmentShape::Hold => "hold",
        SegmentShape::EaseIn { .. } => "ease_in",
        SegmentShape::EaseOut { .. } => "ease_out",
        SegmentShape::SCurve { .. } => "s_curve",
    }
}

fn thousandths(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// A gain as text: thousandths, `-inf` at the floor.
fn db_text(db: f32) -> String {
    if f64::from(db) <= -144.0 {
        "-inf".into()
    } else {
        format!("{}", thousandths(f64::from(db)))
    }
}

/// The audio and MIDI regions and references of `seq`'s tracks' active takes (`lane`:
/// that one track), by track then start. An unknown sequence or track, or
/// a track not in that sequence, is `Model` naming the parameter.
pub fn regions_of(
    doc: &Document,
    seq: u64,
    lane: Option<u64>,
) -> Result<Vec<RegionReadRow>, VizError> {
    let s = doc
        .sequence(SeqId(seq))
        .map_err(|_| bad(format!("state.get: `seq` {seq} names no sequence")))?;
    if let Some(l) = lane
        && s.lane(LaneId(l)).is_none()
    {
        return Err(bad(format!(
            "state.get: `lane` {l} is not a track of sequence {seq}"
        )));
    }
    let mut rows = Vec::new();
    for l in s.lanes.iter().filter(|l| lane.is_none_or(|w| l.id.0 == w)) {
        let Some(take) = l.active() else { continue };
        let mut events: Vec<_> = take.events.values().collect();
        events.sort_by_key(|e| (e.tick, e.id));
        for e in events {
            match &e.body {
                EventBody::AudioRegion {
                    media,
                    source_offset,
                    length,
                    gain_db,
                    fade_in,
                    fade_out,
                    ..
                } => {
                    let rate = doc
                        .media()
                        .get(media)
                        .map_or(48_000.0, |m| f64::from(m.sample_rate.max(1)));
                    let ms = |frames: u64| (frames as f64 * 1000.0 / rate).round() as u64;
                    rows.push(RegionReadRow {
                        event: e.id.0,
                        lane: l.id.0,
                        kind: "audio".into(),
                        name: region_name(doc, e),
                        media: Some(media.0),
                        tick: e.tick.0,
                        length: *length,
                        source_offset: *source_offset,
                        gain_db: db_text(*gain_db),
                        fade_in_ms: ms(fade_in.length_frames),
                        fade_out_ms: ms(fade_out.length_frames),
                        fade_in_shape: shape_word(fade_in.shape).into(),
                        fade_out_shape: shape_word(fade_out.shape).into(),
                        reference: None,
                        mute: e.mute,
                        loop_count: 1,
                        events: 0,
                    });
                }
                EventBody::MidiRegion {
                    length, loop_count, ..
                } => {
                    let (kind, events) = match e.pattern() {
                        Some(p) => ("pattern", p.hit_count(*length)),
                        None => {
                            let held = take.events.values().filter(|o| o.region == Some(e.id));
                            ("midi", held.count() as u64)
                        }
                    };
                    rows.push(RegionReadRow {
                        event: e.id.0,
                        lane: l.id.0,
                        kind: kind.into(),
                        name: region_name(doc, e),
                        media: None,
                        tick: e.tick.0,
                        length: u64::try_from(length.0).unwrap_or(0),
                        source_offset: 0,
                        gain_db: "0".into(),
                        fade_in_ms: 0,
                        fade_out_ms: 0,
                        fade_in_shape: String::new(),
                        fade_out_shape: String::new(),
                        reference: None,
                        mute: e.mute,
                        loop_count: loops(loop_count),
                        events,
                    });
                }
                EventBody::Reference {
                    seq: target,
                    length,
                    loop_count,
                    transpose,
                } => {
                    let name = doc
                        .sequence(*target)
                        .map(|t| shown_name(&t.name))
                        .unwrap_or_default();
                    let used = length
                        .map(|t| t.0)
                        .or_else(|| {
                            crate::events::sequence_info(doc, *target)
                                .ok()
                                .map(|i| i.length_ticks)
                        })
                        .unwrap_or(0);
                    rows.push(RegionReadRow {
                        event: e.id.0,
                        lane: l.id.0,
                        kind: "reference".into(),
                        name: name.clone(),
                        media: None,
                        tick: e.tick.0,
                        length: u64::try_from(used).unwrap_or(0),
                        source_offset: 0,
                        gain_db: "0".into(),
                        fade_in_ms: 0,
                        fade_out_ms: 0,
                        fade_in_shape: String::new(),
                        fade_out_shape: String::new(),
                        reference: Some(ReferenceReadRow {
                            target: target.0,
                            target_name: name,
                            length: length.map(|t| t.0),
                            loop_count: loops(loop_count),
                            transpose: *transpose,
                        }),
                        mute: e.mute,
                        loop_count: loops(loop_count),
                        events: 0,
                    });
                }
                _ => {}
            }
        }
    }
    Ok(rows)
}

/// The maps and play settings of every sequence.
pub fn document_read(doc: &Document) -> Result<DocumentReadRow, VizError> {
    let mut maps = Vec::new();
    let mut play = Vec::new();
    for (id, s) in doc.sequences().iter() {
        let info = crate::events::sequence_info(doc, *id)?;
        maps.push(SeqMapsRow {
            seq: id.0,
            tempo: info.tempo,
            meter: info.meter,
        });
        for l in s.lanes.iter() {
            play.push(LanePlayRow {
                seq: id.0,
                lane: l.id.0,
                play_quantize: match &l.play_quantize {
                    None => "off".into(),
                    Some(q) => core_control::registry::GRIDS
                        .iter()
                        .find(|(_, t)| *t == q.grid.0)
                        .map_or_else(|| q.grid.0.to_string(), |(n, _)| (*n).to_string()),
                },
                play_shift: l.play_shift.0,
            });
        }
    }
    Ok(DocumentReadRow { maps, play })
}
