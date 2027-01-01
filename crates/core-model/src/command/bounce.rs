//! Bounce in Place: the tracks that chosen parts of the song become, made
//! from finished files in one step. What a part sounds through, and who else
//! does, is in [`crate::query::bounced`].

use super::Report;
use super::audio::{self, AudioCmd};
use super::event::insert_specs;
use super::media::{NewMedia, add_file};
use super::new_audio_track::add_audio_track;
use crate::automation::{AutomationMode, AutomationTarget, strip_of, switch_on};
use crate::document::{Document, MediaOrigin, SlotOwner};
use crate::error::{ModelError, Result};
use crate::event::{Event, EventBody, EventSpec, Fade, LoopCount};
use crate::groups::{MAX_MEMBERS, group_of, vca_label, vca_soloed, vcas_of};
use crate::ids::{AnyId, DestId, EventId, LaneId, PluginInstanceId, SeqId, StripId};
use crate::lane::Lane;
use crate::lock::refuse_locked;
use crate::looper::LoopRow;
use crate::marks::SUFFIX;
use crate::mixer::{Strip, StripKind};
use crate::mixer_rules::{EdgeKind, routing_edges, upstream};
use crate::query::bounced::{
    Part, acts_on_playback, audible_copy, in_part, plays_by_itself, plays_on_between_regions, taken,
};
use crate::query::length::audio_end;
use crate::query::routing::{resolve, strip_for};
use crate::query::{ResolvedEvent, flatten, seq_length};
use crate::rules::references_to;
use crate::selection::ViewFilter;
use crate::sequence::SeqLength;
use crate::shape::SegmentShape;
use crate::tempo::TempoMap;
use crate::time::Tick;
use std::collections::{BTreeMap, BTreeSet};

/// One new track, and what it was made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BouncedTrack {
    /// The source.
    pub part: Part,
    /// The channel this file was taken from.
    pub from: StripId,
    /// Its file.
    pub media: NewMedia,
    /// Where its region begins.
    pub tick: Tick,
    /// The region's first frame in the file.
    pub source_offset: u64,
    /// The region's length in frames.
    pub length: u64,
}

/// Bounce in Place edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BounceCmd {
    /// Put bounced files on new tracks below their sources, each with a copy
    /// of the channel it was taken from, and mute the sources.
    InPlace {
        /// The sequence the parts are in.
        seq: SeqId,
        /// The tracks, from the top for each source. Those from one source
        /// have equal parts.
        tracks: Vec<BouncedTrack>,
    },
}

impl BounceCmd {
    /// Stable command name.
    pub fn name(&self) -> &'static str {
        match self {
            BounceCmd::InPlace { .. } => "Bounce in Place",
        }
    }
}

/// The names of the new tracks for `wanted`, each a source track and the
/// channel it is taken from, in order: after the track, or after the channel
/// for a track taken from several. No track of `seq` has them yet.
pub fn bounced_names(doc: &Document, seq: SeqId, wanted: &[(LaneId, StripId)]) -> Vec<String> {
    let mut used: BTreeSet<String> = doc
        .sequence(seq)
        .map(|s| s.lanes.iter().map(|l| l.name.clone()).collect())
        .unwrap_or_default();
    let mut out = Vec::with_capacity(wanted.len());
    for (lane, strip) in wanted {
        let several = wanted.iter().filter(|(l, _)| l == lane).count() > 1;
        let base = if several {
            strip_name(doc, *strip)
        } else {
            track_name(doc, seq, *lane)
        };
        // The new track is marked as Co-Producer's only if it makes it.
        let base = base.strip_suffix(SUFFIX).unwrap_or(&base);
        let mut name = format!("{base} (bounced)");
        let mut n = 2;
        while used.contains(&name) {
            name = format!("{base} (bounced {n})");
            n += 1;
        }
        used.insert(name.clone());
        out.push(name);
    }
    out
}

fn track_name(doc: &Document, seq: SeqId, lane: LaneId) -> String {
    doc.lane(seq, lane)
        .map_or("Track".into(), |l| l.name.clone())
}

fn strip_name(doc: &Document, strip: StripId) -> String {
    let s = doc.mixer().strip(strip);
    s.map_or("Channel".into(), |s| s.name.clone())
}

/// "A", "A and B", "A, B and C".
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// The song before the command, as it looks at it.
pub(super) struct Before<'a> {
    doc: &'a Document,
    seq: SeqId,
    /// One for each source, in the order of the tracks.
    parts: Vec<Part>,
    /// Everything the tracks would play if none was muted or soloed.
    flat: Vec<ResolvedEvent>,
    /// Who sounds on each source's channels.
    users: BTreeMap<LaneId, BTreeMap<StripId, Users>>,
    /// Where each source stops sounding.
    ends: BTreeMap<LaneId, Tick>,
}

/// The other tracks that sound on a channel, without the sources of which
/// the whole track is bounced: those are muted.
#[derive(Default)]
struct Users {
    heard: BTreeSet<LaneId>,
    muted: BTreeSet<LaneId>,
}

/// `doc` with no track of `seq` muted or soloed.
fn all_heard(doc: &Document, seq: SeqId) -> Result<Document> {
    let lanes = doc.sequence(seq)?.lanes.iter();
    let whole = lanes.map(|l| Part {
        lane: l.id,
        regions: None,
    });
    Ok(audible_copy(doc, seq, &whole.collect::<Vec<_>>()))
}

fn all_events(heard: &Document, seq: SeqId) -> Result<Vec<ResolvedEvent>> {
    Ok(flatten(heard, seq, None, &ViewFilter::default())?.collect())
}

impl<'a> Before<'a> {
    pub(super) fn new(
        doc: &'a Document,
        seq: SeqId,
        tracks: &[BouncedTrack],
    ) -> Result<Before<'a>> {
        let mut parts: Vec<Part> = Vec::new();
        for t in tracks {
            doc.mixer().strip(t.from)?;
            match parts.iter().find(|p| p.lane == t.part.lane) {
                Some(p) if *p == t.part => continue,
                Some(_) => return Err(ModelError::invalid("a track is bounced in two ways")),
                None => {}
            }
            doc.lane(seq, t.part.lane)?;
            if t.part.regions.is_some() {
                // Also when their mute would change nothing. Muting all of a
                // locked track is free.
                refuse_locked(doc, seq, t.part.lane)?;
            }
            for id in t.part.regions.iter().flatten() {
                let at = doc.locate(*id)?;
                if (at.seq, at.lane) != (seq, t.part.lane) {
                    return Err(ModelError::invalid(format!(
                        "region {id} is not on the bounced track"
                    )));
                }
            }
            parts.push(t.part.clone());
        }
        let heard = all_heard(doc, seq)?;
        let flat = all_events(&heard, seq)?;
        let mut b = Before {
            doc,
            seq,
            parts,
            flat,
            users: BTreeMap::new(),
            ends: BTreeMap::new(),
        };
        for p in &b.parts {
            let mut of = BTreeMap::new();
            let all = taken(&heard, seq, p, &b.flat);
            if let Some((_, end)) = all.span {
                b.ends.insert(p.lane, end);
            }
            for c in all.channels {
                let others = c.others.into_iter().filter(|l| !b.is_whole(*l));
                let (muted, heard) = others.partition(|l| b.is_muted(*l));
                of.insert(c.strip, Users { heard, muted });
            }
            b.users.insert(p.lane, of);
        }
        Ok(b)
    }

    fn part(&self, lane: LaneId) -> Option<&Part> {
        self.parts.iter().find(|p| p.lane == lane)
    }

    /// Whether all of `lane` is bounced.
    fn is_whole(&self, lane: LaneId) -> bool {
        self.part(lane).is_some_and(|p| p.regions.is_none())
    }

    fn is_muted(&self, lane: LaneId) -> bool {
        self.doc.lane(self.seq, lane).is_ok_and(|l| l.mute)
    }

    /// Whether `lane` is heard: not muted, nor silenced by a solo.
    fn is_heard(&self, lane: LaneId) -> bool {
        self.doc.sequence(self.seq).is_ok_and(|s| {
            let any_solo = s.lanes.iter().any(|l| l.solo);
            s.lane(lane)
                .is_some_and(|l| !l.mute && (l.solo || !any_solo))
        })
    }

    fn names(&self, lanes: &BTreeSet<LaneId>) -> String {
        let s = self.doc.sequence(self.seq);
        let lanes = s
            .iter()
            .flat_map(|s| &s.lanes)
            .filter(|l| lanes.contains(&l.id));
        listed(&lanes.map(|l| l.name.clone()).collect::<Vec<_>>())
    }

    /// The events on tracks that are not muted and on `and`, with the track
    /// each is on. Solos do not count.
    fn playing(&self, and: Option<LaneId>) -> impl Iterator<Item = (LaneId, &ResolvedEvent)> {
        let muted: BTreeSet<LaneId> = self
            .doc
            .sequence(self.seq)
            .iter()
            .flat_map(|s| &s.lanes)
            .filter(|l| l.mute && Some(l.id) != and)
            .map(|l| l.id)
            .collect();
        self.flat
            .iter()
            .filter_map(|ev| Some((ev.path.first()?.lane, ev)))
            .filter(move |(lane, _)| !muted.contains(lane))
    }

    /// Whether `strip`, a channel of source `lane`, may still sound when the
    /// source is muted: another track, muted now or not, or a looper's loops.
    fn stays_in_use(&self, lane: LaneId, strip: StripId) -> bool {
        let users = self.users.get(&lane).and_then(|u| u.get(&strip));
        users.is_some_and(|u| !(u.heard.is_empty() && u.muted.is_empty()))
            || has_loops(self.doc, strip)
    }
}

/// The loops on `strip`, with or without an output of their own.
fn loops(doc: &Document, strip: StripId) -> impl Iterator<Item = &LoopRow> {
    let slots = doc.mixer().strip(strip).into_iter().flat_map(Strip::chain);
    let sets = slots.filter_map(|p| p.looper.as_deref());
    sets.flat_map(|l| &l.loops).filter(|l| !l.layers.is_empty())
}

/// Whether a looper on `strip` holds loops.
fn has_loops(doc: &Document, strip: StripId) -> bool {
    loops(doc, strip).next().is_some()
}

/// A new track, or one of its regions.
pub(super) struct Made {
    pub(super) lane: LaneId,
    pub(super) strip: StripId,
    pub(super) region: EventId,
}

pub(crate) fn apply(d: &mut Document, cmd: &BounceCmd, r: &mut Report) -> Result<()> {
    match cmd {
        BounceCmd::InPlace { seq, tracks } => in_place(d, *seq, tracks, r),
    }
}

fn in_place(d: &mut Document, seq: SeqId, tracks: &[BouncedTrack], r: &mut Report) -> Result<()> {
    let before = d.clone();
    let b = Before::new(&before, seq, tracks)?;
    let wanted: Vec<(LaneId, StripId)> = tracks.iter().map(|t| (t.part.lane, t.from)).collect();
    let names = bounced_names(&before, seq, &wanted);
    let places = places(&before, seq, &wanted)?;
    let mut made = Vec::with_capacity(tracks.len());
    for ((t, name), index) in tracks.iter().zip(&names).zip(places) {
        made.push(add_track(d, seq, index, t, name, r)?);
    }
    copy_automation(d, &b, tracks, &made, &names, r)?;
    silence_sources(d, &b, tracks, &made)?;
    name_swapped_moves(d, &b, tracks, &made, r)?;
    switch_sidechains(d, &b, tracks, &made, r)?;
    name_lost_controllers(&b, r);
    keep_song_end(d, &b, &made, &names, r)?;
    name_other_uses(d, &b, tracks, &made, &names, r)?;
    let new: Vec<_> = tracks.iter().map(|t| t.from).zip(names).collect();
    r.warnings.extend(solo_notes(&before, seq, &new));
    Ok(())
}

/// Names the new tracks, each with the channel it is taken from, that a solo
/// silences though the old channel sounds: a soloed channel that only a loop
/// goes to does not get the new track, which has no loops.
pub fn solo_notes(doc: &Document, seq: SeqId, new: &[(StripId, String)]) -> Vec<String> {
    let m = doc.mixer();
    let edges = routing_edges(m);
    // All that `from` feeds, with its own loops or without.
    let feeds = |from: StripId, loops: bool| {
        let mut found = BTreeSet::new();
        let mut open = vec![from];
        while let Some(s) = open.pop() {
            for (a, b, kind) in &edges {
                let way = match kind {
                    EdgeKind::Sidechain(_) => false,
                    EdgeKind::Loop(..) => loops || *a != from,
                    EdgeKind::Output | EdgeKind::Send(_) => true,
                };
                if way && *a == s && found.insert(*b) {
                    open.push(*b);
                }
            }
        }
        found
    };
    let mut drawn: Option<BTreeMap<StripId, bool>> = None;
    let mut out = Vec::new();
    for (from, name) in new {
        let without = feeds(*from, false);
        let with = feeds(*from, true);
        let only: Vec<StripId> = with.difference(&without).copied().collect();
        if only.is_empty() {
            continue;
        }
        let drawn = drawn.get_or_insert_with(|| drawn_solos(doc, seq));
        // Moves replace the channel's own solo, and a VCA's counts beside it.
        let by_hand = |s: &StripId| {
            let own = !drawn.contains_key(s) && m.strip(*s).is_ok_and(|x| x.solo);
            own || vca_soloed(m, *s)
        };
        // Then the new track sounds all the same.
        if by_hand(from) || without.iter().any(by_hand) {
            continue;
        }
        for bus in only {
            let held = by_hand(&bus);
            if !held && drawn.get(&bus) != Some(&true) {
                continue;
            }
            let loops = edges.iter().filter_map(|(a, b, kind)| match kind {
                EdgeKind::Loop(_, i)
                    if a == from && (*b == bus || feeds(*b, true).contains(&bus)) =>
                {
                    Some(format!("Loop {}", i + 1))
                }
                _ => None,
            });
            let loops: BTreeSet<String> = loops.collect();
            let go = if loops.len() == 1 { "goes" } else { "go" };
            let loops = listed(&loops.into_iter().collect::<Vec<_>>());
            let (bus, of) = (strip_name(doc, bus), strip_name(doc, *from));
            let silent = if held {
                format!("{bus} is soloed. {name} is silent until the solo is off")
            } else {
                format!("Automation solos {bus}. {name} is silent while it does")
            };
            out.push(format!("{silent}, as only {loops} of {of} {go} there."));
        }
    }
    out
}

/// The channels whose solo `seq` moves as it plays, each with whether it is
/// ever on.
fn drawn_solos(doc: &Document, seq: SeqId) -> BTreeMap<StripId, bool> {
    let mut out = BTreeMap::new();
    let flat = flatten(doc, seq, None, &ViewFilter::default());
    for ev in flat.into_iter().flatten() {
        if let EventBody::Automation {
            target: AutomationTarget::StripSolo(s),
            value,
            ..
        } = ev.body
            && doc
                .mixer()
                .strip(s)
                .is_ok_and(|x| x.automation != AutomationMode::Off)
        {
            *out.entry(s).or_insert(false) |= switch_on(value);
        }
    }
    out
}

/// Where each new track is inserted, in order: below its source, after those
/// from the same source.
fn places(doc: &Document, seq: SeqId, wanted: &[(LaneId, StripId)]) -> Result<Vec<usize>> {
    let s = doc.sequence(seq)?;
    let below = |(lane, _): &(LaneId, StripId)| {
        let i = s.lane_index(*lane);
        i.map(|i| i + 1)
            .ok_or(ModelError::UnknownId(AnyId::Lane(*lane)))
    };
    let old: Vec<usize> = wanted.iter().map(below).collect::<Result<_>>()?;
    // Those already in, above this one, move it down.
    let above = |(i, at): (usize, &usize)| at + old.iter().take(i).filter(|o| *o <= at).count();
    Ok(old.iter().enumerate().map(above).collect())
}

/// Makes the track of `t` with its channel and its region.
fn add_track(
    d: &mut Document,
    seq: SeqId,
    index: usize,
    t: &BouncedTrack,
    name: &str,
    r: &mut Report,
) -> Result<Made> {
    let media = add_file(d, &t.media, MediaOrigin::Bounced, r)?;
    let (lane, strip) = add_audio_track(d, seq, index, name, r)?;
    let source = d.mixer().strip(t.from)?.clone();
    copy_channel(d, &source, strip, r)?;
    let insert = AudioCmd::Insert {
        seq,
        lane,
        tick: t.tick,
        media,
        source_offset: t.source_offset,
        length: t.length,
        gain_db: 0.0,
        fade_in: Fade::default(),
        fade_out: Fade::default(),
    };
    audio::apply(d, &insert, r)?;
    let region = match r.created.last() {
        Some(AnyId::Event(id)) => *id,
        _ => return Err(ModelError::invalid("the bounced region was not made")),
    };
    Ok(Made {
        lane,
        strip,
        region,
    })
}

/// Sets channel `to` as `source` from the fader on. The EQ and the inserts
/// are in the audio.
fn copy_channel(d: &mut Document, source: &Strip, to: StripId, r: &mut Report) -> Result<()> {
    let s = d.mixer_mut().strip_mut(to)?;
    s.colour = source.colour;
    s.gain_db = source.gain_db;
    s.pan = source.pan;
    s.mute = source.mute;
    s.solo = source.solo;
    s.sends = source.sends.clone();
    s.output = source.output;
    // A mode that writes would overwrite the copied moves on the next Play.
    s.automation = match source.automation {
        AutomationMode::Off => AutomationMode::Off,
        _ => AutomationMode::Read,
    };
    let name = s.name.clone();
    let full = |what: &str| format!("{what} is full, so {name} is not in it.");
    let m = d.mixer_mut();
    if let Some((id, n)) = group_of(m, source.id).map(|g| (g.id, g.members.len())) {
        let g = m.group_mut(id)?;
        if n < MAX_MEMBERS {
            g.members.push_back(to);
        } else {
            r.warnings.push(full(&g.name));
        }
    }
    let vcas: Vec<_> = vcas_of(m, source.id).map(|v| v.id).collect();
    for id in vcas {
        let v = m.vca_mut(id)?;
        if v.members.len() < MAX_MEMBERS {
            v.members.push_back(to);
        } else {
            r.warnings.push(full(&vca_label(&v.name)));
        }
    }
    Ok(())
}

/// `target` on channel `to`, if it is a control of channel `from`.
fn moved(target: AutomationTarget, from: StripId, to: StripId) -> Option<AutomationTarget> {
    use AutomationTarget as T;
    match target {
        T::StripFader(s) if s == from => Some(T::StripFader(to)),
        T::StripPan(s) if s == from => Some(T::StripPan(to)),
        T::StripMute(s) if s == from => Some(T::StripMute(to)),
        T::StripSolo(s) if s == from => Some(T::StripSolo(to)),
        T::SendLevel(s, i) if s == from => Some(T::SendLevel(to, i)),
        _ => None,
    }
}

/// Puts on each new track the moves of its old channel. A muted track's
/// moves go only to its own new tracks; those that a solo silences are
/// copied, or they would be lost, and named.
///
/// The first new track from each source also gets the moves that stop when
/// the source is muted, for what they moved: a whole track's, if that still
/// sounds, and all those in a chosen reference, as the rest of the track
/// plays on.
fn copy_automation(
    d: &mut Document,
    b: &Before<'_>,
    tracks: &[BouncedTrack],
    made: &[Made],
    names: &[String],
    r: &mut Report,
) -> Result<()> {
    let mut done = BTreeSet::new();
    for ((t, m), name) in tracks.iter().zip(made).zip(names) {
        let source = t.part.lane;
        let first = done.insert(source);
        let heard = b.is_heard(source);
        let mut silenced = BTreeSet::new();
        let mut points = Vec::new();
        for (lane, ev) in b.playing(Some(source)) {
            let EventBody::Automation {
                target,
                value,
                shape,
            } = ev.body
            else {
                continue;
            };
            let mut push = |target| {
                let body = EventBody::automation_shaped(target, value, shape);
                points.push(EventSpec::new(ev.tick, body));
            };
            if let Some(new) = moved(target, t.from, m.strip) {
                push(new);
                if heard && !b.is_heard(lane) {
                    silenced.insert(lane);
                }
                // The copy does not play now, but the original does: the
                // new channel must not solo itself meanwhile.
                if matches!(target, AutomationTarget::StripSolo(_)) && !heard && b.is_heard(lane) {
                    d.mixer_mut().strip_mut(m.strip)?.solo = false;
                }
            }
            let stops = match t.part.regions {
                None => still_needed(b, source, target),
                Some(_) => in_part(b.doc, &t.part, ev),
            };
            if first && lane == source && stops {
                push(target);
            }
        }
        insert_specs(d, b.seq, m.lane, &points, r)?;
        if !silenced.is_empty() {
            r.warnings.push(format!(
                "{name} follows moves on {}, which the solo silences.",
                b.names(&silenced)
            ));
        }
    }
    Ok(())
}

/// Whether `target` still counts when all of source `lane` is muted: it
/// still sounds, or it is a solo, which silences the other channels even
/// from a silent one.
fn still_needed(b: &Before<'_>, lane: LaneId, target: AutomationTarget) -> bool {
    let strip = match target {
        AutomationTarget::StripSolo(_) => return true,
        AutomationTarget::VelocityScale(dest) => strip_for(b.doc, Some(dest), None),
        _ => strip_of(b.doc, target),
    };
    let own = |s: &StripId| b.users.get(&lane).is_some_and(|u| u.contains_key(s));
    strip.filter(own).is_none_or(|s| b.stays_in_use(lane, s))
}

/// Mutes the sources, and gives their mutes and solos to the new tracks. A
/// track with only some regions bounced keeps its own.
fn silence_sources(
    d: &mut Document,
    b: &Before<'_>,
    tracks: &[BouncedTrack],
    made: &[Made],
) -> Result<()> {
    for (t, m) in tracks.iter().zip(made) {
        let l = b.doc.lane(b.seq, t.part.lane)?;
        let new = d.lane_mut(b.seq, m.lane)?;
        (new.mute, new.solo) = (l.mute, l.solo);
    }
    for p in &b.parts {
        let Some(regions) = &p.regions else {
            let l = d.lane_mut(b.seq, p.lane)?;
            (l.mute, l.solo) = (true, false);
            continue;
        };
        for id in regions {
            let mut e = d.event(*id)?.0.clone();
            e.mute = true;
            d.replace_event(e)?;
        }
    }
    Ok(())
}

/// The values that automation sets on one tick, in order.
type Moves = BTreeMap<(AutomationTarget, Tick), Vec<(LaneId, f64, SegmentShape)>>;

fn moves(flat: &[ResolvedEvent]) -> Moves {
    let mut out = Moves::new();
    for ev in flat {
        if let (
            EventBody::Automation {
                target,
                value,
                shape,
            },
            Some(top),
        ) = (&ev.body, ev.path.first())
        {
            let at = out.entry((*target, ev.tick)).or_default();
            at.push((top.lane, *value, *shape));
        }
    }
    out
}

/// Names the controls that go another way because a chosen reference and
/// its track move them on one tick: the copy of the reference's move is on
/// the track below, so it now comes last. A silent source is looked at as
/// it will be heard.
fn name_swapped_moves(
    d: &Document,
    b: &Before<'_>,
    tracks: &[BouncedTrack],
    made: &[Made],
    r: &mut Report,
) -> Result<()> {
    let is_move = |ev: &ResolvedEvent| matches!(ev.body, EventBody::Automation { .. });
    let compare = |old: &Document, now: &Document| -> Result<_> {
        let now = all_events(now, b.seq)?;
        Ok((moves(&all_events(old, b.seq)?), moves(&now), now))
    };
    // The song as it is, the same for every source that is heard.
    let mut song_now = None;
    for p in b.parts.iter().filter(|p| p.regions.is_some()) {
        if !b.flat.iter().any(|ev| is_move(ev) && in_part(b.doc, p, ev)) {
            continue;
        }
        // The first new track has the copies.
        let mut pairs = tracks.iter().zip(made);
        let Some((_, new)) = pairs.find(|(t, _)| t.part.lane == p.lane) else {
            continue;
        };
        let own;
        let (old, moves_now, now) = if b.is_heard(p.lane) {
            if song_now.is_none() {
                song_now = Some(compare(b.doc, d)?);
            }
            let Some(both) = &song_now else { continue };
            both
        } else {
            let whole = |lane| Part {
                lane,
                regions: None,
            };
            let ours = [whole(p.lane), whole(new.lane)];
            own = compare(
                &audible_copy(b.doc, b.seq, &ours[..1]),
                &audible_copy(d, b.seq, &ours),
            )?;
            &own
        };
        // By control: the first tick, how many, and whether the value that
        // counts from there on is another one.
        let mut found: BTreeMap<AutomationTarget, (Tick, usize, bool)> = BTreeMap::new();
        for ((target, tick), now) in moves_now {
            let Some(was) = old.get(&(*target, *tick)) else {
                continue;
            };
            let on = |lane| now.iter().any(|m| m.0 == lane);
            if !on(p.lane) || !on(new.lane) {
                continue;
            }
            let ends = |of: &[(LaneId, f64, SegmentShape)]| {
                let first = of.first().map(|m| m.1).filter(|_| !target.is_stepped());
                (first, of.last().map(|m| (m.1, m.2)))
            };
            let (was, now) = (ends(was), ends(now));
            if was != now {
                let at = found.entry(*target).or_insert((*tick, 0, false));
                at.1 += 1;
                at.2 |= was.1 != now.1;
            }
        }
        let song = b.doc.sequence(b.seq)?;
        for (target, (tick, times, counts)) in found {
            if !counts_still(d, b, tracks, now, target) {
                continue;
            }
            let at = song.meter.tick_to_bbu(tick, 1);
            let more = match times {
                1 => String::new(),
                2 => " and 1 other place".into(),
                n => format!(" and {} other places", n - 1),
            };
            let how = if counts { "counts" } else { "comes last" };
            r.warnings.push(format!(
                "{} has two moves of {} at {}.{}{more}. The one in the reference now {how}.",
                track_name(b.doc, b.seq, p.lane),
                control_name(b.doc, target),
                at.bar,
                at.beat
            ));
        }
    }
    Ok(())
}

/// Whether `target` does something after the bounce, when `now` plays: not
/// if it is on an old channel that nothing sounds on any more, except for
/// its solo.
fn counts_still(
    d: &Document,
    b: &Before<'_>,
    tracks: &[BouncedTrack],
    now: &[ResolvedEvent],
    target: AutomationTarget,
) -> bool {
    let strip = match target {
        AutomationTarget::StripSolo(_) => return true,
        AutomationTarget::VelocityScale(dest) => strip_for(d, Some(dest), None),
        _ => strip_of(d, target),
    };
    let old = strip.filter(|s| tracks.iter().any(|t| t.from == *s));
    old.is_none_or(|s| {
        let main = Some(main_strip(d, s));
        let sounds = |ev: &ResolvedEvent| {
            matches!(
                ev.body,
                EventBody::Note { .. } | EventBody::AudioRegion { .. }
            ) && strip_for(d, ev.dest, ev.audio_out) == main
        };
        let mut lanes = d.sequence(b.seq).into_iter().flat_map(|s| &s.lanes);
        has_loops(d, s)
            || now.iter().any(sounds)
            || lanes
                .any(|l| !l.mute && plays_by_itself(l) && strip_for(d, l.midi_dest, None) == main)
    })
}

/// "Master's fader", "Pad's send to Reverb".
fn control_name(doc: &Document, target: AutomationTarget) -> String {
    use AutomationTarget as T;
    let of = |s, what: &str| format!("{}'s {what}", strip_name(doc, s));
    match target {
        T::StripFader(s) => of(s, "fader"),
        T::StripPan(s) => of(s, "pan"),
        T::StripMute(s) => of(s, "mute"),
        T::StripSolo(s) => of(s, "solo"),
        T::SendLevel(s, i) => {
            let send = doc.mixer().strip(s).ok();
            match send.and_then(|x| x.sends.get(usize::from(i.0))) {
                Some(send) => of(s, &format!("send to {}", strip_name(doc, send.target))),
                None => of(s, "send"),
            }
        }
        T::PluginParam(slot, _) => {
            let name = doc.plugin_slot(slot).map_or("plug-in", |p| &p.plugin.name);
            match strip_of(doc, target) {
                Some(s) => of(s, name),
                None => name.into(),
            }
        }
        T::VelocityScale(dest) => {
            let name = doc.instruments().get(&dest).map(|d| d.name.clone());
            format!("{}'s velocity", name.unwrap_or("Instrument".into()))
        }
        T::VcaFader(v) => {
            let name = doc.mixer().vca(v).map(|v| vca_label(&v.name));
            format!("{}'s fader", name.unwrap_or("VCA".into()))
        }
    }
}

/// Lets the plug-ins that listen to an old channel listen to the new one,
/// when it has all that sounded there; else names each plug-in.
fn switch_sidechains(
    d: &mut Document,
    b: &Before<'_>,
    tracks: &[BouncedTrack],
    made: &[Made],
    r: &mut Report,
) -> Result<()> {
    let mut done = BTreeSet::new();
    for (t, m) in tracks.iter().zip(made) {
        if !done.insert(t.from) {
            continue;
        }
        let keyed: Vec<(StripId, PluginInstanceId, &str)> = b
            .doc
            .mixer()
            .slots()
            .filter(|(_, p)| p.sidechain == Some(t.from))
            .map(|(s, p)| (s, p.id, p.plugin.name.as_str()))
            .collect();
        if keyed.is_empty() {
            continue;
        }
        let users = b.users.get(&t.part.lane).and_then(|u| u.get(&t.from));
        let all_of_it = t.part.regions.is_none()
            && tracks.iter().filter(|x| x.from == t.from).count() == 1
            && users.is_none_or(|u| u.heard.is_empty())
            // One with an output of its own is not heard there.
            && loops(b.doc, t.from).all(|l| l.output.is_some())
            && !plays_elsewhere(b.doc, b.seq, t.from);
        let old = strip_name(b.doc, t.from);
        for (on, slot, plugin) in keyed {
            if all_of_it {
                d.slot_mut(slot)?.sidechain = Some(m.strip);
            } else {
                r.warnings.push(format!(
                    "{}: {plugin} still listens to {old}. Check its sidechain.",
                    strip_name(b.doc, on)
                ));
            }
        }
        if let Some(muted) = users
            .map(|u| &u.muted)
            .filter(|m| all_of_it && !m.is_empty())
        {
            let are = if muted.len() == 1 { "is" } else { "are" };
            r.warnings.push(format!(
                "Sidechains from {old} no longer hear {}, which {are} muted.",
                b.names(muted)
            ));
        }
    }
    Ok(())
}

/// Whether a track of another sequence than `seq` plays through `strip`.
/// Its mute does not count.
fn plays_elsewhere(doc: &Document, seq: SeqId, strip: StripId) -> bool {
    let through = |l: &Lane, e: &Event| match e.body {
        EventBody::Note { .. } => strip_for(doc, resolve(doc, l, e).dest, None),
        EventBody::AudioRegion { .. } => strip_for(doc, None, l.audio_out),
        _ => None,
    };
    let from = main_strip(doc, strip);
    let others = doc.sequences().values().filter(|s| s.id != seq);
    others.flat_map(|s| &s.lanes).any(|l| {
        let own = plays_by_itself(l) && strip_for(doc, l.midi_dest, None) == Some(from);
        let mut events = l.active().into_iter().flat_map(|t| t.events.values());
        own || events.any(|e| !e.mute && through(l, e) == Some(from))
    })
}

/// The channel the notes of `strip` go to: for an extra output, its
/// instrument's.
fn main_strip(doc: &Document, strip: StripId) -> StripId {
    let m = doc.mixer();
    match m.strip(strip).map(|s| s.kind) {
        Ok(StripKind::InstrumentOutput(dest, _)) => {
            m.find_kind(StripKind::Instrument(dest)).unwrap_or(strip)
        }
        _ => strip,
    }
}

/// Names the instruments that get a source's controllers no more, though
/// something else still sounds on them after the first one lost. A muted
/// source had no controllers to lose.
fn name_lost_controllers(b: &Before<'_>, r: &mut Report) {
    // Who still plays each instrument and until when, and the first thing
    // that each source took from it.
    let mut players: BTreeMap<DestId, BTreeMap<LaneId, Tick>> = BTreeMap::new();
    let mut lost: BTreeMap<LaneId, BTreeMap<DestId, Tick>> = BTreeMap::new();
    let mut notes: BTreeSet<(LaneId, DestId)> = BTreeSet::new();
    for (lane, ev) in b.playing(None) {
        let Some(dest) = ev.dest else { continue };
        let bounced = b.part(lane).is_some_and(|p| in_part(b.doc, p, ev));
        match ev.body {
            EventBody::Note { .. } if bounced => {
                notes.insert((lane, dest));
            }
            EventBody::Note { duration, .. } => {
                let until = players.entry(dest).or_default().entry(lane);
                let until = until.or_insert(Tick::MIN);
                *until = (*until).max(ev.tick + duration);
            }
            EventBody::Cc { .. }
            | EventBody::PitchBend { .. }
            | EventBody::ChannelPressure { .. }
            | EventBody::Program { .. }
            | EventBody::SysEx { .. }
                if bounced =>
            {
                // They come in time order.
                lost.entry(lane).or_default().entry(dest).or_insert(ev.tick);
            }
            _ => {}
        }
    }
    let lanes = b.doc.sequence(b.seq);
    for l in lanes.iter().flat_map(|s| &s.lanes) {
        if l.mute || b.is_whole(l.id) || !plays_on_between_regions(l) {
            continue;
        }
        // To the song's end, but a latched effect only after a note.
        if let Some(dest) = l.midi_dest {
            let on = players.entry(dest).or_default();
            if plays_by_itself(l) || on.contains_key(&l.id) {
                on.insert(l.id, Tick::MAX);
            }
        }
    }
    for p in &b.parts {
        let track = track_name(b.doc, b.seq, p.lane);
        let mut rest = false;
        for (dest, first) in lost.get(&p.lane).into_iter().flatten() {
            let on = players.get(dest).into_iter().flatten();
            let after = on.filter(|(_, until)| *until > first);
            let mut others: BTreeSet<LaneId> = after.map(|(l, _)| *l).collect();
            rest |= others.remove(&p.lane);
            let Some(to) = b.doc.instruments().get(dest) else {
                continue;
            };
            let also = match others.len() {
                // An effects unit needs no notes.
                0 if to.kind.is_external()
                    && !notes.contains(&(p.lane, *dest))
                    && players.get(dest).is_none_or(BTreeMap::is_empty) =>
                {
                    String::new()
                }
                0 => continue,
                1 => format!(", which {} also plays", b.names(&others)),
                _ => format!(", which {} also play", b.names(&others)),
            };
            r.warnings.push(format!(
                "{track}'s controllers no longer reach {}{also}.",
                to.name
            ));
        }
        if rest {
            r.warnings.push(format!(
                "{track}'s other regions no longer get the controllers in the bounced ones."
            ));
        }
    }
}

/// Whether one of the new regions goes on past the old end of the song.
pub(super) fn passes_end(d: &Document, seq: SeqId, made: &[Made], end: Tick) -> Result<bool> {
    let s = d.sequence(seq)?;
    for m in made {
        let e = d.event(m.region)?.0;
        if let EventBody::AudioRegion { media, length, .. } = e.body
            && audio_end(d, s, e.tick, media, length) > end
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Ends the new regions at the old end of the song, if a longer song would
/// change what other tracks play.
pub(super) fn keep_song_end(
    d: &mut Document,
    b: &Before<'_>,
    made: &[Made],
    names: &[String],
    r: &mut Report,
) -> Result<()> {
    let end = seq_length(b.doc, b.seq)?;
    let mut cut: Vec<(EventId, u64)> = Vec::new();
    let mut named = Vec::new();
    for (m, name) in made.iter().zip(names) {
        let e = d.event(m.region)?.0;
        let EventBody::AudioRegion { media, length, .. } = e.body else {
            continue;
        };
        if audio_end(d, d.sequence(b.seq)?, e.tick, media, length) > end {
            let tempo = &d.sequence(b.seq)?.tempo;
            let rate = d.media().get(&media).map_or(0, |m| m.sample_rate);
            let room = frames_between(tempo, e.tick, end, rate);
            cut.push((m.region, room.clamp(1, length)));
            if named.last() != Some(name) {
                named.push(name.clone());
            }
        }
    }
    if cut.is_empty() {
        return Ok(());
    }
    if !longer_song_is_heard(d, b, made, end)? {
        // A song of a fixed length did not get longer: playback stops there.
        if matches!(d.sequence(b.seq)?.length, SeqLength::Locked(_)) {
            let are = if named.len() == 1 { "is" } else { "are" };
            let named = listed(&named);
            r.warnings
                .push(format!("{named} {are} cut where the song ends."));
        }
        return Ok(());
    }
    for (id, room) in cut {
        let mut e = d.event(id)?.0.clone();
        if let EventBody::AudioRegion { length, .. } = &mut e.body {
            *length = room;
        }
        d.replace_event(e)?;
    }
    let ends = if named.len() == 1 { "ends" } else { "end" };
    r.warnings.push(format!(
        "{} {ends} where the song ended, so that the rest of the song plays as before.",
        listed(&named)
    ));
    Ok(())
}

/// Whether a looper plays loops to the end of `seq`. A bounced track's goes on
/// too, and a muted channel can be unmuted.
fn loops_play(d: &Document, seq: SeqId) -> bool {
    let mut slots = d.mixer().slots().filter(|(_, p)| !p.bypass);
    slots.any(|(_, p)| {
        p.looper
            .as_deref()
            .is_some_and(|x| x.with_song && x.seq == seq && (x.starts(0) || x.starts(1)))
    })
}

/// Whether what is not bounced plays otherwise in `d` than before, where the
/// song ended at `end`. A muted track counts: it can be unmuted.
fn longer_song_is_heard(d: &Document, b: &Before<'_>, made: &[Made], end: Tick) -> Result<bool> {
    let new = |lane: LaneId| made.iter().any(|m| m.lane == lane);
    if seq_length(d, b.seq)? > end {
        // Sequences that use this one for as long as it is.
        let follows = references_to(d, b.seq).into_iter().any(|id| {
            let e = d.event(id).map(|(e, _)| &e.body);
            matches!(
                e,
                Ok(EventBody::Reference { length: None, .. }
                    | EventBody::Reference {
                        loop_count: LoopCount::Fill,
                        ..
                    })
            )
        });
        // MIDI effects that play on to the song's end leave no event.
        let mut lanes = d.sequence(b.seq)?.lanes.iter();
        let plays_on =
            lanes.any(|l| !new(l.id) && !b.is_whole(l.id) && plays_on_between_regions(l));
        if follows || plays_on || loops_play(d, b.seq) {
            return Ok(true);
        }
    }
    let after = all_events(&all_heard(d, b.seq)?, b.seq)?;
    let rest = |ev: &&ResolvedEvent| {
        ev.path
            .first()
            .is_some_and(|p| !new(p.lane) && !b.is_whole(p.lane))
            && !b.parts.iter().any(|p| in_part(b.doc, p, ev))
    };
    Ok(!b.flat.iter().filter(rest).eq(after.iter().filter(rest)))
}

/// The whole frames at `rate` from `from` to `to`.
fn frames_between(tempo: &TempoMap, from: Tick, to: Tick, rate: u32) -> u64 {
    let seconds = tempo.tick_to_seconds(to) - tempo.tick_to_seconds(from);
    // A little more keeps float error from losing a whole frame.
    // Float-to-int `as` saturates.
    (seconds * f64::from(rate) + 1e-6).floor() as u64
}

/// The sequences that use `seq`, directly or through others.
fn sequences_with(doc: &Document, seq: SeqId) -> Result<BTreeSet<SeqId>> {
    let mut found = BTreeSet::new();
    let mut open = vec![seq];
    while let Some(s) = open.pop() {
        for id in references_to(doc, s) {
            let user = doc.locate(id)?.seq;
            if found.insert(user) {
                open.push(user);
            }
        }
    }
    Ok(found)
}

/// What a bounced file does not follow where another sequence uses the song.
struct Source<'a> {
    /// It has notes that a transposed use moves.
    pitched: bool,
    /// Its MIDI effects run only when the song itself plays.
    effects: bool,
    /// Where its audio regions start; `None` if it played notes.
    starts: Option<Vec<Tick>>,
    /// Where it stopped sounding.
    end: Tick,
    /// The new track's.
    name: &'a String,
    region: EventId,
    tick: Tick,
    /// The frames that play in the song.
    frames: u64,
    /// Something in it starts at bar 1 or later, so a pass without the
    /// time before bar 1 played that.
    goes_on: bool,
    /// The file has a tail, or its source would ring on.
    rings: bool,
}

/// Names the sequences that use this one in a way audio does not follow as
/// notes did: transposed, at another tempo, without the MIDI effects, for
/// less than the audio lasts, or again from bar 1; and those with something of
/// their own for a source's channel ([`other_uses_own`]). The mutes and solos
/// of both sequences do not count: they can be taken off.
fn name_other_uses(
    d: &Document,
    b: &Before<'_>,
    tracks: &[BouncedTrack],
    made: &[Made],
    names: &[String],
    r: &mut Report,
) -> Result<()> {
    let users = sequences_with(d, b.seq)?;
    if users.is_empty() {
        return Ok(());
    }
    let song = d.sequence(b.seq)?;
    let end = seq_length(d, b.seq)?;
    let mut sources = Vec::new();
    for ((t, m), name) in tracks.iter().zip(made).zip(names) {
        let e = d.event(m.region)?.0;
        let EventBody::AudioRegion { media, length, .. } = e.body else {
            continue;
        };
        let from = main_strip(b.doc, t.from);
        let lane = b.doc.lane(b.seq, t.part.lane)?;
        let ours = || {
            b.flat.iter().filter(|ev| {
                in_part(b.doc, &t.part, ev) && strip_for(b.doc, ev.dest, ev.audio_out) == Some(from)
            })
        };
        let is_audio = matches!(b.doc.mixer().strip(from)?.kind, StripKind::AudioPath(_));
        let starts = ours()
            .filter(|ev| matches!(ev.body, EventBody::AudioRegion { .. }))
            .map(|ev| ev.tick);
        let stops = b.ends.get(&t.part.lane).copied().unwrap_or(e.tick);
        sources.push(Source {
            pitched: ours().any(|ev| is_transposed(b.doc, ev)),
            effects: acts_on_playback(lane) && strip_for(b.doc, lane.midi_dest, None) == Some(from),
            starts: is_audio.then(|| starts.collect()),
            end: stops,
            name,
            region: m.region,
            tick: e.tick,
            frames: length.min(frames_between(
                &song.tempo,
                e.tick,
                end,
                t.media.sample_rate,
            )),
            goes_on: ours().any(|ev| {
                ev.tick >= Tick::ZERO
                    && matches!(
                        ev.body,
                        EventBody::Note { .. } | EventBody::AudioRegion { .. }
                    )
            }),
            rings: !is_audio || audio_end(d, song, e.tick, media, length) > stops + Tick(1),
        });
    }
    let at_bar_1 = starts_at_bar_1(d, b.seq, &sources, end)?;
    for user in users {
        let heard = all_heard(&all_heard(d, user)?, b.seq)?;
        let flat = all_events(&heard, user)?;
        let every = match &at_bar_1 {
            Some(d) => all_events(&all_heard(&all_heard(d, user)?, b.seq)?, user)?,
            None => Vec::new(),
        };
        let user = d.sequence(user)?;
        let mut how = [false; 4];
        let (mut fixed, mut cut) = (Vec::new(), Vec::new());
        // Those that play never, once or not each time.
        let mut missing: [Vec<String>; 3] = Default::default();
        for s in &sources {
            let mut is = [false; 4];
            for ev in &flat {
                let EventBody::AudioRegion { length, .. } = ev.body else {
                    continue;
                };
                let Some((last, uses)) = ev.path.split_last() else {
                    continue;
                };
                if last.event != s.region {
                    continue;
                }
                let mut transpose = 0;
                for u in uses {
                    if let EventBody::Reference { transpose: t, .. } = d.event(u.event)?.0.body {
                        transpose += i32::from(t);
                    }
                }
                is[0] |= s.pitched && transpose != 0;
                is[1] |= !s.keeps_time(&song.tempo, &user.tempo, ev.tick);
                is[2] |= s.effects;
                is[3] |= s.rings && length + 1 < s.frames;
            }
            for (how, is) in how.iter_mut().zip(is) {
                *how |= is;
            }
            for (names, is) in [(&mut fixed, is[0] || is[1] || is[2]), (&mut cut, is[3])] {
                if is {
                    names.push(s.name.clone());
                }
            }
            // Where each pass would play it, and where it does.
            let starts = |flat: &[ResolvedEvent], from: Tick| -> Vec<Tick> {
                let own = flat.iter().filter(|ev| {
                    let last = ev.path.last();
                    last.is_some_and(|p| p.event == s.region)
                });
                own.map(|ev| ev.tick - from).collect()
            };
            if s.tick < Tick::ZERO && s.goes_on {
                let (should, does) = (starts(&every, Tick::ZERO), starts(&flat, s.tick));
                let how = match does.len() {
                    n if n >= should.len() => continue,
                    0 => 0,
                    1 if does.first() == should.first() => 1,
                    _ => 2,
                };
                if let Some(names) = missing.get_mut(how) {
                    names.push(s.name.clone());
                }
            }
        }
        let words = [
            "transposed",
            "at another tempo",
            "without its MIDI effects",
            "cut short",
        ];
        let how: Vec<String> = words
            .iter()
            .zip(how)
            .filter(|(_, is)| *is)
            .map(|(w, _)| w.to_string())
            .collect();
        let mut said = Vec::new();
        if !how.is_empty() {
            said.push(format!(
                "{} plays {} {}.",
                user.name,
                song.name,
                listed(&how)
            ));
        }
        if !fixed.is_empty() {
            let does = if fixed.len() == 1 { "does" } else { "do" };
            said.push(format!("{} {does} not follow.", listed(&fixed)));
        }
        if !cut.is_empty() {
            let is = if cut.len() == 1 { "is" } else { "are" };
            said.push(format!("{} {is} cut off there.", listed(&cut)));
        }
        if !said.is_empty() {
            r.warnings.push(said.join(" "));
        }
        let [never, once, some] = &missing;
        for (names, uses, how) in [
            (never, "plays", "does not play there"),
            (once, "repeats", "plays only the first time"),
            (some, "repeats", "does not play every time"),
        ] {
            let (start, it, how) = match names.len() {
                0 => continue,
                1 => ("starts", "it", how.to_string()),
                _ => (
                    "start",
                    "they",
                    how.replace("does not", "do not").replace("plays", "play"),
                ),
            };
            let from = if uses == "plays" { " from bar 1" } else { "" };
            r.warnings.push(format!(
                "{} {uses} {}{from}. {} {start} before bar 1, so {it} {how}.",
                user.name,
                song.name,
                listed(names)
            ));
        }
    }
    let taken: Vec<_> = tracks.iter().map(|t| (t.part.lane, t.from)).collect();
    r.warnings.extend(other_uses_own(b.doc, b.seq, &taken)?);
    Ok(())
}

/// What a bounce of `taken`, each a source track of `seq` and a channel it is
/// taken from, does not follow in the sequences that use `seq`: automation that
/// they have themselves for the source's channel, and what they play themselves
/// into the sidechain of a plug-in there. `doc` is the song before the bounce.
/// Sequences with the same say share a line.
pub fn other_uses_own(
    doc: &Document,
    seq: SeqId,
    taken: &[(LaneId, StripId)],
) -> Result<Vec<String>> {
    let m = doc.mixer();
    let mut keys = Vec::new();
    for (_, from) in taken {
        let chain = m.strip(*from)?.chain().filter(|p| !p.bypass);
        let heard = upstream(m, chain.filter_map(|p| p.sidechain)).into_iter();
        // The notes for an instrument's extra output go to its main one.
        keys.push(heard.map(|s| main_strip(doc, s)).collect::<BTreeSet<_>>());
    }
    // Which of automation and a key, for which of `taken`, in which sequences.
    let mut found: Vec<([bool; 2], Vec<usize>, Vec<String>)> = Vec::new();
    for user in sequences_with(doc, seq)? {
        let flat = all_events(&all_heard(&all_heard(doc, user)?, seq)?, user)?;
        let own = flat
            .iter()
            .filter(|ev| ev.path.iter().all(|p| p.seq != seq));
        let mut moved = BTreeSet::new();
        let mut played = BTreeSet::new();
        for ev in own {
            match ev.body {
                EventBody::Automation { target, .. } => {
                    moved.insert(target);
                }
                EventBody::Note { .. } | EventBody::AudioRegion { .. } => {
                    played.extend(strip_for(doc, ev.dest, ev.audio_out));
                }
                _ => {}
            }
        }
        let mut has: BTreeMap<[bool; 2], Vec<usize>> = BTreeMap::new();
        for (i, ((_, from), keys)) in taken.iter().zip(&keys).enumerate() {
            let is = [
                moved.iter().any(|t| acts_on(doc, *t, *from)),
                !keys.is_disjoint(&played),
            ];
            if is != [false; 2] {
                has.entry(is).or_default().push(i);
            }
        }
        let name = &doc.sequence(user)?.name;
        for (is, of) in has {
            match found.iter_mut().find(|f| f.0 == is && f.1 == of) {
                Some((.., users)) => users.push(name.clone()),
                None => found.push((is, of, vec![name.clone()])),
            }
        }
    }
    let names = bounced_names(doc, seq, taken);
    let say = |(is, of, users): ([bool; 2], Vec<usize>, Vec<String>)| {
        let what = match (is, users.len()) {
            ([true, false], 1) => "has automation of its own",
            ([true, false], _) => "have automation of their own",
            ([false, _], 1) => "has a sidechain key of its own",
            ([false, _], _) => "have sidechain keys of their own",
            (_, 1) => "has automation and a sidechain key of its own",
            _ => "have automation and sidechain keys of their own",
        };
        let mut tracks: Vec<String> = Vec::new();
        for (lane, _) in of.iter().filter_map(|i| taken.get(*i)) {
            let name = track_name(doc, seq, *lane);
            if !tracks.contains(&name) {
                tracks.push(name);
            }
        }
        let channels = match tracks.as_slice() {
            [one] => format!("{one}'s channel"),
            all => format!("the channels of {}", listed(all)),
        };
        let new: Vec<String> = of.iter().filter_map(|i| names.get(*i).cloned()).collect();
        let does = if new.len() == 1 { "does" } else { "do" };
        format!(
            "{} {what} for {channels}. {} {does} not follow.",
            listed(&users),
            listed(&new)
        )
    };
    Ok(found.into_iter().map(say).collect())
}

/// Whether automation of `target` changes what is heard from `strip`: its
/// fader, pan, mute, solo, sends or plug-ins, or the instrument it is an
/// output of.
fn acts_on(doc: &Document, target: AutomationTarget, strip: StripId) -> bool {
    let on = strip_of(doc, target);
    on == Some(strip)
        || on == Some(main_strip(doc, strip))
            && matches!(target, AutomationTarget::PluginParam(p, _)
                if matches!(doc.find_slot(p), Some(SlotOwner::Instrument(_))))
}

/// `d` with the new regions that start before bar 1 of `seq` starting there,
/// to count the passes that begin at bar 1; `None` if there are none. The
/// length stays: `end`.
fn starts_at_bar_1(
    d: &Document,
    seq: SeqId,
    sources: &[Source<'_>],
    end: Tick,
) -> Result<Option<Document>> {
    let early: Vec<_> = sources.iter().filter(|s| s.tick < Tick::ZERO).collect();
    if early.is_empty() {
        return Ok(None);
    }
    let mut d = d.clone();
    d.seq_mut(seq)?.length = SeqLength::Locked(end);
    for s in early {
        let mut e = d.event(s.region)?.0.clone();
        e.tick = Tick::ZERO;
        if let EventBody::AudioRegion { length, .. } = &mut e.body {
            *length = 1;
        }
        d.replace_event(e)?;
    }
    Ok(Some(d))
}

/// Whether a transposed use of its sequence moves `ev`: a note on a track
/// that is not a drum track.
fn is_transposed(doc: &Document, ev: &ResolvedEvent) -> bool {
    matches!(ev.body, EventBody::Note { .. })
        && ev
            .path
            .last()
            .is_some_and(|p| doc.lane(p.seq, p.lane).is_ok_and(|l| l.drum.is_none()))
}

impl Source<'_> {
    /// Whether what was bounced sounds at the same times after the start of
    /// the file in `song`, and where it starts at `at` in `user`. Audio
    /// follows the tempo only where a region starts.
    fn keeps_time(&self, song: &TempoMap, user: &TempoMap, at: Tick) -> bool {
        let there = at - self.tick;
        let from = |tempo: &TempoMap, a: Tick, b: Tick| {
            tempo.tick_to_seconds(b) - tempo.tick_to_seconds(a)
        };
        let same = |t: Tick| (from(song, self.tick, t) - from(user, at, t + there)).abs() < 1e-4;
        if let Some(starts) = &self.starts {
            return starts.iter().all(|t| same(*t));
        }
        let own = song.points().iter().map(|p| p.tick);
        let theirs = user.points().iter().map(|p| p.tick - there);
        own.chain(theirs)
            .filter(|t| *t > self.tick && *t < self.end)
            .all(same)
            && same(self.end)
    }
}
