//! Bounce in Place: the tracks that chosen parts of the song become, made
//! from finished files in one step. What a part sounds through, and who else
//! does, is in [`crate::query::bounced`].

use super::Report;
use super::audio::{self, AudioCmd};
use super::event::insert_specs;
use super::media::{NewMedia, add_file};
use super::new_audio_track::add_audio_track;
use crate::automation::{AutomationMode, AutomationTarget, strip_of};
use crate::document::{Document, MediaOrigin};
use crate::error::{ModelError, Result};
use crate::event::{EventBody, EventSpec, Fade, LoopCount};
use crate::groups::{MAX_MEMBERS, group_of, vca_label, vcas_of};
use crate::ids::{AnyId, DestId, EventId, LaneId, PluginInstanceId, SeqId, StripId};
use crate::marks::SUFFIX;
use crate::mixer::Strip;
use crate::query::bounced::{
    Part, audible_copy, in_part, plays_by_itself, plays_on_between_regions, taken,
};
use crate::query::length::audio_end;
use crate::query::routing::strip_for;
use crate::query::{ResolvedEvent, flatten, seq_length};
use crate::rules::references_to;
use crate::selection::ViewFilter;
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

/// The song before the bounce, as the command looks at it.
struct Before<'a> {
    doc: &'a Document,
    seq: SeqId,
    /// One for each source, in the order of the tracks.
    parts: Vec<Part>,
    /// Everything the tracks would play if none was muted or soloed.
    flat: Vec<ResolvedEvent>,
    /// Who sounds on each source's channels.
    users: BTreeMap<LaneId, BTreeMap<StripId, Users>>,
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
    fn new(doc: &'a Document, seq: SeqId, tracks: &[BouncedTrack]) -> Result<Before<'a>> {
        let mut parts: Vec<Part> = Vec::new();
        for t in tracks {
            doc.mixer().strip(t.from)?;
            match parts.iter().find(|p| p.lane == t.part.lane) {
                Some(p) if *p == t.part => continue,
                Some(_) => return Err(ModelError::invalid("a track is bounced in two ways")),
                None => {}
            }
            doc.lane(seq, t.part.lane)?;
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
        };
        for p in &b.parts {
            let mut of = BTreeMap::new();
            for c in taken(&heard, seq, p, &b.flat).channels {
                let others = c.others.into_iter().filter(|l| !b.is_whole(*l));
                let (heard, muted) = others.partition(|l| b.plays(*l));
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

    /// Whether `lane` is a source or not muted. Solos do not count.
    fn plays(&self, lane: LaneId) -> bool {
        self.part(lane).is_some() || self.doc.lane(self.seq, lane).is_ok_and(|l| !l.mute)
    }

    fn names(&self, lanes: &BTreeSet<LaneId>) -> String {
        let s = self.doc.sequence(self.seq);
        let lanes = s
            .iter()
            .flat_map(|s| &s.lanes)
            .filter(|l| lanes.contains(&l.id));
        listed(&lanes.map(|l| l.name.clone()).collect::<Vec<_>>())
    }

    /// The events that play, with the track each is on.
    fn playing(&self) -> impl Iterator<Item = (LaneId, &ResolvedEvent)> {
        let muted: BTreeSet<LaneId> = self
            .doc
            .sequence(self.seq)
            .iter()
            .flat_map(|s| &s.lanes)
            .filter(|l| !self.plays(l.id))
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

/// Whether a looper on `strip` holds loops.
fn has_loops(doc: &Document, strip: StripId) -> bool {
    doc.mixer().strip(strip).is_ok_and(|s| {
        s.chain()
            .any(|p| p.looper.as_deref().is_some_and(|l| !l.is_empty()))
    })
}

/// A new track.
struct Made {
    lane: LaneId,
    strip: StripId,
    region: EventId,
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
    copy_automation(d, &b, tracks, &made, r)?;
    silence_sources(d, &b, tracks, &made)?;
    switch_sidechains(d, &b, tracks, &made, r)?;
    name_lost_controllers(&b, r);
    keep_song_end(d, &b, tracks, &made, &names, r)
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

/// Puts on each new track the moves of its old channel, from any track, and
/// on the first one from a whole track also the moves that track holds for
/// something else: they stop when it is muted.
fn copy_automation(
    d: &mut Document,
    b: &Before<'_>,
    tracks: &[BouncedTrack],
    made: &[Made],
    r: &mut Report,
) -> Result<()> {
    let mut done = BTreeSet::new();
    for (t, m) in tracks.iter().zip(made) {
        let source = t.part.lane;
        let first = done.insert(source);
        let others = first && t.part.regions.is_none();
        let mut points = Vec::new();
        for (lane, ev) in b.playing() {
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
            if let Some(target) = moved(target, t.from, m.strip) {
                push(target);
            }
            if others && lane == source && still_needed(b, source, target) {
                push(target);
            }
        }
        insert_specs(d, b.seq, m.lane, &points, r)?;
    }
    Ok(())
}

/// Whether `target` is something that still sounds when source `lane` is
/// muted.
fn still_needed(b: &Before<'_>, lane: LaneId, target: AutomationTarget) -> bool {
    let strip = match target {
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
            && !has_loops(b.doc, t.from);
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

/// Names the instruments that get a source's controllers no more, though
/// other tracks play them.
fn name_lost_controllers(b: &Before<'_>, r: &mut Report) {
    let mut players: BTreeMap<DestId, BTreeSet<LaneId>> = BTreeMap::new();
    let mut lost: BTreeMap<LaneId, BTreeSet<DestId>> = BTreeMap::new();
    for (lane, ev) in b.playing() {
        let Some(dest) = ev.dest else { continue };
        match ev.body {
            EventBody::Note { .. } => {
                players.entry(dest).or_default().insert(lane);
            }
            EventBody::Cc { .. }
            | EventBody::PitchBend { .. }
            | EventBody::ChannelPressure { .. }
            | EventBody::Program { .. }
            | EventBody::SysEx { .. }
                if b.part(lane).is_some_and(|p| in_part(b.doc, p, ev)) =>
            {
                lost.entry(lane).or_default().insert(dest);
            }
            _ => {}
        }
    }
    let lanes = b.doc.sequence(b.seq);
    for l in lanes.iter().flat_map(|s| &s.lanes) {
        if let Some(dest) = l.midi_dest.filter(|_| b.plays(l.id) && plays_by_itself(l)) {
            players.entry(dest).or_default().insert(l.id);
        }
    }
    for p in &b.parts {
        for dest in lost.get(&p.lane).into_iter().flatten() {
            let mut others = players.get(dest).cloned().unwrap_or_default();
            others.retain(|l| *l != p.lane && !b.is_whole(*l));
            let Some(name) = b.doc.instruments().get(dest).map(|x| &x.name) else {
                continue;
            };
            let play = match others.len() {
                0 => continue,
                1 => "plays",
                _ => "play",
            };
            r.warnings.push(format!(
                "{}'s controllers no longer reach {name}, which {} also {play}.",
                track_name(b.doc, b.seq, p.lane),
                b.names(&others)
            ));
        }
    }
}

/// Ends the new regions at the old end of the song, if a longer song would
/// change what other tracks play.
fn keep_song_end(
    d: &mut Document,
    b: &Before<'_>,
    tracks: &[BouncedTrack],
    made: &[Made],
    names: &[String],
    r: &mut Report,
) -> Result<()> {
    let end = seq_length(b.doc, b.seq)?;
    let tempo = d.sequence(b.seq)?.tempo.clone();
    let mut cut: Vec<(EventId, u64)> = Vec::new();
    let mut named = Vec::new();
    for ((t, m), name) in tracks.iter().zip(made).zip(names) {
        let e = d.event(m.region)?.0;
        let EventBody::AudioRegion { media, length, .. } = e.body else {
            continue;
        };
        if audio_end(d, d.sequence(b.seq)?, e.tick, media, length) > end {
            let seconds = tempo.tick_to_seconds(end) - tempo.tick_to_seconds(e.tick);
            // A little more keeps float error from losing a whole frame.
            // Float-to-int `as` saturates.
            let room = (seconds * f64::from(t.media.sample_rate) + 1e-6).floor() as u64;
            cut.push((m.region, room.clamp(1, length)));
            named.push(name.clone());
        }
    }
    if cut.is_empty() || !longer_song_is_heard(d, b, made, end)? {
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
        "{} {ends} where the song ended, so that other tracks play as before.",
        listed(&named)
    ));
    Ok(())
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
        if follows || plays_on {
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
