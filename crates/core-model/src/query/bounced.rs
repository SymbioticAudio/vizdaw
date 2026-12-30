//! What Bounce in Place takes: the channels the chosen parts of a track
//! sound through, who else sounds there, and the time they cover.

use super::flatten::ResolvedEvent;
use super::length::audio_end;
use super::routing::strip_for;
use crate::document::Document;
use crate::event::EventBody;
use crate::ids::{DestId, EventId, LaneId, OutputPathId, SeqId, StripId};
use crate::mixer::StripKind;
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
    /// First sounding tick and last end, over the chosen parts. None:
    /// nothing to play.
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

/// Who sounds on one channel.
#[derive(Default)]
struct Users {
    /// The chosen parts do.
    part: bool,
    others: BTreeSet<LaneId>,
}

/// What a bounce of `part` takes. Only notes and audio sound; controllers
/// and automation take no channel and no time.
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
