//! What Bounce in Place takes: the channels the chosen parts of a track
//! sound through, who else sounds there, and the time they cover.

use super::flatten::ResolvedEvent;
use super::length::{Lengths, audio_end, event_end, fill_stop, seq_length};
use super::routing::strip_for;
use crate::document::Document;
use crate::event::{EventBody, LoopCount};
use crate::ids::{DestId, EventId, LaneId, OutputPathId, SeqId, StripId};
use crate::input_fx::{EuclidSource, InputFx, InputFxKind};
use crate::lane::Lane;
use crate::mixer::StripKind;
use crate::sequence::Sequence;
use crate::time::Tick;
use std::collections::{BTreeMap, BTreeSet};

/// The chosen parts of one track. `regions: None` is the whole track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// The track.
    pub lane: LaneId,
    /// The chosen regions (MIDI or audio) and references on it.
    pub regions: Option<BTreeSet<EventId>>,
}

/// A channel the chosen parts sound through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    /// Its strip.
    pub strip: StripId,
    /// Other tracks whose notes or audio sound here, by top track. Muted
    /// tracks are not in it: [`taken`] reads what the audible copy plays.
    pub others: BTreeSet<LaneId>,
}

/// What a bounce of one [`Part`] takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taken {
    /// Plug-in instruments by destination id, each followed by its extra
    /// outputs in number order; then the built-in synth; then audio paths
    /// by id. The track's own instrument is not always first: a note's own
    /// destination may have a lower id.
    pub channels: Vec<Channel>,
    /// The external destinations the parts play notes on.
    pub external: BTreeSet<DestId>,
    /// First sounding tick and last end, over the chosen parts; the song's
    /// end for parts that a track's MIDI effects play on ([`part_plays_on`]).
    /// None: nothing to play.
    pub span: Option<(Tick, Tick)>,
}

/// The channel a flattened event sounds through; None for external and
/// unrouted.
pub fn strip_of_event(doc: &Document, ev: &ResolvedEvent) -> Option<StripId> {
    strip_for(doc, ev.dest, ev.audio_out)
}

/// Whether a flattened event belongs to `part` (by its top track and top
/// event): an event a chosen region owns belongs to it, and so does
/// everything inside a chosen reference.
pub fn in_part(doc: &Document, part: &Part, ev: &ResolvedEvent) -> bool {
    let Some(top) = ev.path.first() else {
        return false;
    };
    if top.lane != part.lane {
        return false;
    }
    let Some(chosen) = &part.regions else {
        return true;
    };
    chosen.contains(&top.event)
        || doc
            .event(top.event)
            .is_ok_and(|(e, _)| e.region.is_some_and(|r| chosen.contains(&r)))
}

/// `part` with the regions of its track that overlap a chosen one, and
/// those that overlap them: an audio region covers or crossfades with the
/// one it starts inside, so one alone, or one muted, does not sound as it
/// does in the song. Regions that only touch stay apart, and a reference
/// neither covers a region nor is covered.
///
/// MIDI regions never cover each other. They join only under an effect on
/// playback that hears overlapping notes as one chord: an arpeggiator or a
/// held pattern. A reference whose notes go through the effect joins too.
/// Loose notes cannot be chosen: see [`loose_notes_overlap`].
///
/// `flat` is the flattening of [`audible_copy`], so a muted region neither
/// joins nor connects others. A whole track comes back unchanged.
pub fn with_overlaps(doc: &Document, seq: SeqId, part: &Part, flat: &[ResolvedEvent]) -> Part {
    let (Some(chosen), Ok(s)) = (&part.regions, doc.sequence(seq)) else {
        return part.clone();
    };
    let mut groups = overlapping(audio_spans(doc, s, part.lane, flat));
    if let Some(lane) = s.lane(part.lane)
        && playback_effects(lane).any(mixes_notes)
    {
        groups.extend(overlapping(midi_spans(doc, seq, lane, flat)));
    }
    let mut all = chosen.clone();
    // On a looped track one region can be in several groups.
    loop {
        let before = all.len();
        for g in &groups {
            if !g.is_disjoint(&all) {
                all.extend(g);
            }
        }
        if all.len() == before {
            break;
        }
    }
    Part {
        lane: part.lane,
        regions: Some(all),
    }
}

/// Whether notes in no region play into the chosen regions or references
/// of `part` under an effect that hears them as one chord. They cannot be
/// chosen, so such a part does not sound alone as it does in the song: only
/// the whole track can be bounced. `part` is one from [`with_overlaps`], and
/// `flat` the flattening it got. Never for a whole track.
pub fn loose_notes_overlap(
    doc: &Document,
    seq: SeqId,
    part: &Part,
    flat: &[ResolvedEvent],
) -> bool {
    let (Some(chosen), Ok(s)) = (&part.regions, doc.sequence(seq)) else {
        return false;
    };
    let Some(lane) = s.lane(part.lane) else {
        return false;
    };
    if !playback_effects(lane).any(mixes_notes) {
        return false;
    }
    let mut spans = midi_spans(doc, seq, lane, flat);
    spans.retain(|(_, _, id)| chosen.contains(id));
    let mut loose = BTreeSet::new();
    for ev in flat.iter().filter(|ev| through_effects(doc, lane, ev)) {
        if let ([top], EventBody::Note { duration, .. }) = (ev.path.as_slice(), &ev.body)
            && let Ok((e, _)) = doc.event(top.event)
            && e.region.is_none()
        {
            loose.insert((e.tick.0, (e.tick + *duration).0));
        }
    }
    spans.iter().any(|(start, end, _)| {
        loose
            .iter()
            .any(|(from, to)| end.min(to).saturating_sub(*start.max(from)) > 1)
    })
}

/// The effects of `lane`'s chain that act on what plays back.
fn playback_effects(lane: &Lane) -> impl Iterator<Item = &InputFx> {
    let on = !lane.acts_on.is_input();
    lane.input_fx.iter().filter(move |f| on && !f.bypass)
}

/// Whether `lane` plays its notes through MIDI effects. Only the song that
/// plays does so for its own tracks, not for those of a sequence it uses.
pub(crate) fn acts_on_playback(lane: &Lane) -> bool {
    lane.midi_dest.is_some() && playback_effects(lane).next().is_some()
}

/// Whether `f` hears the notes that sound together as one chord. The other
/// effects treat each note alone, and an own pattern hears none.
fn mixes_notes(f: &InputFx) -> bool {
    match &f.kind {
        InputFxKind::Arpeggiator(_) => true,
        InputFxKind::Euclidean(e) => matches!(e.source, EuclidSource::Held { .. }),
        _ => false,
    }
}

/// Whether `ev` is a note that goes through `lane`'s playback effects: one
/// of its own or of a reference on it, played on the track's instrument and
/// with no routing of its own.
fn through_effects(doc: &Document, lane: &Lane, ev: &ResolvedEvent) -> bool {
    matches!(ev.body, EventBody::Note { .. })
        && ev.path.first().is_some_and(|p| p.lane == lane.id)
        && ev.dest.is_some()
        && ev.dest == lane.midi_dest
        && ev
            .path
            .last()
            .and_then(|p| doc.event(p.event).ok())
            .is_some_and(|(e, _)| e.dest.is_none() && e.group_channel.is_none())
}

/// Whether `lane`'s MIDI effects play on where it has no region: a pattern
/// with a note of its own, or an effect that latches the last notes. Single
/// regions of such a track cannot be bounced, only all of it.
pub fn plays_on_between_regions(lane: &Lane) -> bool {
    lane.midi_dest.is_some() && playback_effects(lane).any(|f| own_pattern(f) || latches(f))
}

/// Whether what `part` plays goes on where it has no region, through the
/// MIDI effects of its track `lane` ([`plays_on_between_regions`]): a
/// latched effect needs a note of the part that goes through it. `flat` is
/// the flattening that [`taken`] gets.
pub fn part_plays_on(doc: &Document, lane: &Lane, part: &Part, flat: &[ResolvedEvent]) -> bool {
    let holds = |ev: &ResolvedEvent| in_part(doc, part, ev) && through_effects(doc, lane, ev);
    plays_on_between_regions(lane) && (plays_by_itself(lane) || flat.iter().any(holds))
}

/// Whether `lane`'s MIDI effects sound without any note on it: a pattern
/// with a note of its own.
pub(crate) fn plays_by_itself(lane: &Lane) -> bool {
    lane.midi_dest.is_some() && playback_effects(lane).any(own_pattern)
}

/// A pattern with a note of its own, which needs no event to sound. One
/// with no hits is silent.
fn own_pattern(f: &InputFx) -> bool {
    matches!(&f.kind, InputFxKind::Euclidean(e)
        if e.hits > 0 && matches!(e.source, EuclidSource::Own { .. }))
}

/// An effect that keeps the held notes after the keys are released.
fn latches(f: &InputFx) -> bool {
    match &f.kind {
        InputFxKind::Arpeggiator(a) => a.latch,
        InputFxKind::Euclidean(e) => matches!(e.source, EuclidSource::Held { latch: true, .. }),
        _ => false,
    }
}

/// Where a region plays: its start, its end and its id.
type Span = (i64, i64, EventId);

/// The audio regions that play directly on track `lane`, in media frames
/// from the song's start, rounded as playback rounds them.
fn audio_spans(doc: &Document, s: &Sequence, lane: LaneId, flat: &[ResolvedEvent]) -> Vec<Span> {
    let rate_of = |m| doc.media().get(m).map_or(48_000, |m| m.sample_rate.max(1));
    let regions = || {
        flat.iter()
            .filter_map(move |ev| match (ev.path.as_slice(), &ev.body) {
                ([top], EventBody::AudioRegion { media, length, .. }) if top.lane == lane => {
                    Some((top.event, ev.seconds, rate_of(media), *length))
                }
                _ => None,
            })
    };
    let rate = f64::from(regions().map(|r| r.2).max().unwrap_or(48_000));
    let origin = s.tempo.tick_to_seconds(-s.start_offset);
    regions()
        .map(|(id, seconds, own, length)| {
            // Float-to-int `as` saturates.
            let start = ((seconds - origin) * rate).round() as i64;
            let frames = (length as f64 * rate / f64::from(own)).round() as i64;
            (start, start.saturating_add(frames), id)
        })
        .collect()
}

/// The MIDI regions that play on `lane`, with their loops, and the
/// references on it with notes that go through its effects, in ticks.
fn midi_spans(doc: &Document, seq: SeqId, lane: &Lane, flat: &[ResolvedEvent]) -> Vec<Span> {
    let Some(take) = lane.active() else {
        return Vec::new();
    };
    let heard: BTreeSet<EventId> = flat
        .iter()
        .filter(|ev| ev.path.len() > 1 && through_effects(doc, lane, ev))
        .filter_map(|ev| Some(ev.path.first()?.event))
        .collect();
    let mut lengths = Lengths::default();
    let mut out = Vec::new();
    for e in take.events.values().filter(|e| !e.mute) {
        let end = match e.body {
            EventBody::MidiRegion {
                length,
                loop_count: LoopCount::Count(n),
                ..
            } => e.tick + length.times(i64::from(n.max(1))),
            EventBody::MidiRegion { length, .. } => {
                let one = e.tick + length;
                fill_stop(&mut lengths, doc, seq, (lane, take), e).map_or(one, |f| f.max(one))
            }
            EventBody::Reference { .. } if heard.contains(&e.id) => {
                event_end(doc, seq, e).unwrap_or(e.tick)
            }
            _ => continue,
        };
        let end = lane.length.map_or(end, |l| end.min(l));
        out.push((e.tick.0, end.0, e.id));
    }
    out
}

/// `spans` that overlap by more than one frame (or tick), in groups. One
/// is a split's rounding, or the tick past a last point that a MIDI
/// region's window needs.
fn overlapping(mut spans: Vec<Span>) -> Vec<BTreeSet<EventId>> {
    spans.sort_unstable();
    let mut out: Vec<BTreeSet<EventId>> = Vec::new();
    // The last end in the current group.
    let mut last = i64::MIN;
    for (start, end, id) in spans {
        if end.saturating_sub(start) <= 1 {
            continue;
        }
        match out.last_mut() {
            Some(g) if last.saturating_sub(start) > 1 => {
                g.insert(id);
                last = last.max(end);
            }
            _ => {
                out.push(BTreeSet::from([id]));
                last = end;
            }
        }
    }
    out
}

/// Who sounds on one channel.
#[derive(Default)]
struct Users {
    /// The chosen parts do.
    part: bool,
    others: BTreeSet<LaneId>,
}

/// What a bounce of `part` takes. Only notes and audio sound, and the notes
/// that playback MIDI effects make; controllers and automation take no
/// channel and no time.
///
/// `flat` is the flattening of `audible_copy(doc, seq, parts)`, with
/// `part` one of `parts`: the part plays though its track is muted, and
/// what is silent in the song, on another track or inside a reference,
/// takes nothing.
pub fn taken(doc: &Document, seq: SeqId, part: &Part, flat: &[ResolvedEvent]) -> Taken {
    let mut external = BTreeSet::new();
    let mut span: Option<(Tick, Tick)> = None;
    // One strip lookup for each source, not for each event.
    let mut strips: BTreeMap<(Option<DestId>, Option<OutputPathId>), Option<StripId>> =
        BTreeMap::new();
    let mut users: BTreeMap<StripId, Users> = BTreeMap::new();
    for ev in flat {
        let end = match &ev.body {
            EventBody::Note { duration, .. } => ev.tick + *duration,
            EventBody::AudioRegion { media, length, .. } => doc
                .sequence(seq)
                .map_or(ev.tick, |s| audio_end(doc, s, ev.tick, *media, *length)),
            _ => continue,
        };
        let Some(top) = ev.path.first() else { continue };
        let strip = *strips
            .entry((ev.dest, ev.audio_out))
            .or_insert_with(|| strip_of_event(doc, ev));
        let ours = in_part(doc, part, ev);
        if let Some(s) = strip {
            let u = users.entry(s).or_default();
            if ours {
                u.part = true;
            } else if top.lane != part.lane {
                u.others.insert(top.lane);
            }
        }
        if !ours {
            continue;
        }
        let outside = ev.dest.filter(|d| {
            doc.instruments()
                .get(d)
                .is_some_and(|d| d.kind.is_external())
        });
        external.extend(outside);
        if strip.is_some() || outside.is_some() {
            span = Some(span.map_or((ev.tick, end), |(a, b)| (a.min(ev.tick), b.max(end))));
        }
    }
    if let Ok(s) = doc.sequence(seq) {
        // Such effects leave no event in `flat`. The copy plays the part's
        // own track though it is muted.
        let playing = s.lanes.iter().filter(|l| !l.mute || l.id == part.lane);
        for l in playing.filter(|l| plays_on_between_regions(l)) {
            let ours = l.id == part.lane;
            let own = playback_effects(l).any(own_pattern);
            let strip = strip_for(doc, l.midi_dest, None);
            // A latched effect sounds only after a note, which is in `flat`.
            if let Some(strip) = strip.filter(|_| own) {
                let u = users.entry(strip).or_default();
                if ours {
                    u.part = true;
                } else {
                    u.others.insert(l.id);
                }
            }
            if !ours {
                continue;
            }
            let outside = l.midi_dest.filter(|d| {
                doc.instruments()
                    .get(d)
                    .is_some_and(|d| d.kind.is_external())
            });
            // The pattern runs from the song's start; a latched effect waits
            // for its first note.
            if own && (strip.is_some() || outside.is_some()) {
                external.extend(outside);
                let start = -s.start_offset;
                span = Some(span.map_or((start, start), |(a, b)| (a.min(start), b)));
            }
            if !part_plays_on(doc, l, part, flat) {
                continue;
            }
            let end = seq_length(doc, seq).unwrap_or(Tick::ZERO);
            span = span.map(|(a, b)| (a, b.max(end)));
        }
    }
    Taken {
        channels: channels(doc, users),
        external,
        span,
    }
}

/// The channels the parts sound through, in [`Taken::channels`]' order.
/// An instrument sounds on all its outputs, so each has its users.
fn channels(doc: &Document, users: BTreeMap<StripId, Users>) -> Vec<Channel> {
    let m = doc.mixer();
    // `StripKind` orders instruments before audio paths, each by id.
    let mut fed: Vec<(StripKind, StripId, BTreeSet<LaneId>)> = users
        .into_iter()
        .filter(|(_, u)| u.part)
        .filter_map(|(id, u)| Some((m.strip(id).ok()?.kind, id, u.others)))
        .collect();
    fed.sort_by_key(|(kind, ..)| *kind);
    let mut out = Vec::new();
    for (kind, strip, others) in fed {
        let mut outputs: Vec<(u16, StripId)> = match kind {
            StripKind::Instrument(dest) => m
                .strips()
                .values()
                .filter_map(|s| match s.kind {
                    StripKind::InstrumentOutput(d, n) if d == dest => Some((n, s.id)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        outputs.sort_unstable();
        out.push(Channel {
            strip,
            others: others.clone(),
        });
        out.extend(outputs.into_iter().map(|(_, strip)| Channel {
            strip,
            others: others.clone(),
        }));
    }
    out
}

/// `doc` with the mutes a bounce ignores taken off: the parts' own track
/// mutes, and every solo of `seq`'s tracks, of strips and of VCAs. Every
/// other mute stays: a muted key is silent in the song too.
///
/// Mutes and solos inside a referenced sequence stay as they are: they
/// are part of what the reference plays, and a bounce must sound like the
/// song.
///
/// `parts` are the parts of one render pass, not of a whole bounce. A
/// muted part unmuted here is heard by every other part's sidechains, so
/// it would duck them as it does not in the song: such a part needs a
/// pass, and a copy, of its own.
pub fn audible_copy(doc: &Document, seq: SeqId, parts: &[Part]) -> Document {
    let mut d = doc.clone();
    // Only what changes is touched, so the copy shares the rest.
    for l in doc.sequence(seq).iter().flat_map(|s| &s.lanes) {
        let unmute = l.mute && parts.iter().any(|p| p.lane == l.id);
        if (l.solo || unmute)
            && let Ok(x) = d.lane_mut(seq, l.id)
        {
            x.solo = false;
            x.mute = l.mute && !unmute;
        }
    }
    for s in doc.mixer().strips().values().filter(|s| s.solo) {
        if let Ok(x) = d.mixer_mut().strip_mut(s.id) {
            x.solo = false;
        }
    }
    for v in doc.mixer().vcas().values().filter(|v| v.solo) {
        if let Ok(x) = d.mixer_mut().vca_mut(v.id) {
            x.solo = false;
        }
    }
    d
}
