//! The region edits of the gap slice (Task 7, H2): a region's gain, name,
//! place, trim, split, fades, and deleting it; Task 14 (M11) adds removing
//! fades and a crossfade's set and remove. MIDI regions Task 17 widens the
//! name, place, trim, split and delete to MIDI regions (a MIDI region
//! takes every note it holds with it), and adds a region's mute and an
//! empty MIDI region at a bar; Task 18 adds a MIDI region's loop, Task
//! 19 MIDI regions joined (named by their `events` ids). Each other edit
//! names the region by its `event` id, and its track and sequence are
//! found from it. Each checks its targets against the song, so a hostile
//! argument is a `Model` error naming it in plain words, never a panic.

use super::args::{
    id_list, model, need_flag, need_id, need_int, need_text, opt_db, opt_id, opt_int, opt_text,
};
use crate::error::VizError;
use crate::mixer_chores::PluginLookup;
use crate::tracks::TrackKindRow;
use core_control::registry::{
    self, ArgValue, FADE_MS_MAX, REGION_CREATE_MAX_BAR, REGION_CREATE_MAX_BARS,
};
use core_model::command::region::{
    CONVERT_TO_JOIN, JOIN_MIDI_ONLY, JOIN_NEEDS_TWO, JOIN_ONE_TRACK, JOIN_SAME_MUTE,
    LOOP_MIDI_ONLY, UNLOOP_BETWEEN_TO_JOIN, UNLOOP_TO_JOIN, UNLOOP_TO_SPLIT,
};
use core_model::command::{
    AudioCmd, Command, CrossfadeLength, EventCmd, PasteEvent, PasteTrack, RegionCmd,
};
use core_model::document::{Document, EventLoc, MAX_INFO_BYTES};
use core_model::event::{Event, EventBody, Fade, FadeShape, LoopCount};
use core_model::ids::{EventId, LaneId, SeqId};
use core_model::rules::MAX_TICKS;
use core_model::tempo::TempoMap;
use core_model::time::{BarBeatUnit, Tick};

/// The refusal of a fade in on a region whose start is a crossfade.
pub const CROSSFADED_START: &str = "region.set_fades: `fade_in_ms` cannot change: this region's start is a crossfade (set it with region.crossfade).";

/// The region `event` names, checked against `doc`.
struct Region<'a> {
    id: EventId,
    event: &'a Event,
    loc: EventLoc,
    /// Its media's sample rate (at least 1).
    rate: f64,
    /// Its media's length in frames.
    media_frames: u64,
    /// Its sequence's tempo map.
    tempo: &'a TempoMap,
}

impl Region<'_> {
    /// Its start within the media and its length, in frames.
    fn span(&self) -> (u64, u64) {
        match &self.event.body {
            EventBody::AudioRegion {
                source_offset,
                length,
                ..
            } => (*source_offset, *length),
            _ => (0, 0),
        }
    }

    /// Its fades and whether its start is a crossfade.
    fn fades(&self) -> (Fade, Fade, bool) {
        match &self.event.body {
            EventBody::AudioRegion {
                fade_in,
                fade_out,
                crossfade,
                ..
            } => (*fade_in, *fade_out, *crossfade),
            _ => (Fade::default(), Fade::default(), false),
        }
    }

    /// Frames from the region's start to `at` (negative before it).
    fn frames_to(&self, at: Tick) -> f64 {
        let secs = self.tempo.tick_to_seconds(at) - self.tempo.tick_to_seconds(self.event.tick);
        (secs * self.rate).round()
    }
}

/// The region `event` names, of either kind (MIDI regions Task 17).
enum Target<'a> {
    /// An audio region.
    Audio(Region<'a>),
    /// A MIDI region.
    Midi {
        /// Its id.
        id: EventId,
        /// The region event.
        event: &'a Event,
        /// Where it is.
        loc: EventLoc,
    },
}

impl Target<'_> {
    fn id(&self) -> EventId {
        match self {
            Target::Audio(r) => r.id,
            Target::Midi { id, .. } => *id,
        }
    }
}

/// The region `event` names, MIDI or audio, checked against `doc`.
fn region<'a>(
    id: &str,
    doc: &'a Document,
    args: &[(String, ArgValue)],
) -> Result<Target<'a>, VizError> {
    let event = EventId(need_id(id, args, "event")?);
    let (ev, loc) = doc
        .event(event)
        .map_err(|_| model(format!("{id}: `event` names no event")))?;
    match &ev.body {
        EventBody::MidiRegion { .. } => Ok(Target::Midi {
            id: event,
            event: ev,
            loc,
        }),
        EventBody::AudioRegion { .. } => audio_region(id, doc, args).map(Target::Audio),
        _ => Err(model(format!(
            "{id}: `event` must be a MIDI or audio region"
        ))),
    }
}

/// The audio region `event` names, checked against `doc`: the gain,
/// fades and crossfades are audio's only.
fn audio_region<'a>(
    id: &str,
    doc: &'a Document,
    args: &[(String, ArgValue)],
) -> Result<Region<'a>, VizError> {
    let event = EventId(need_id(id, args, "event")?);
    let (ev, loc) = doc
        .event(event)
        .map_err(|_| model(format!("{id}: `event` names no event")))?;
    let EventBody::AudioRegion { media, .. } = &ev.body else {
        return Err(model(format!("{id}: `event` must be an audio region")));
    };
    let m = doc
        .media()
        .get(media)
        .ok_or_else(|| model(format!("{id}: `event`'s media is not in the song")))?;
    let tempo = &doc
        .sequence(loc.seq)
        .map_err(|_| model(format!("{id}: `event` names no event")))?
        .tempo;
    Ok(Region {
        id: event,
        event: ev,
        loc,
        rate: f64::from(m.sample_rate.max(1)),
        media_frames: m.length_frames,
        tempo,
    })
}

/// `region.set_gain`: the region's gain, −144 to 12 dB or `-inf`.
pub(crate) fn set_gain(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = audio_region(id, doc, args)?;
    let gain =
        opt_db(id, args, "gain_db")?.ok_or_else(|| model(format!("{id}: give `gain_db`")))?;
    Ok(vec![Command::Audio(AudioCmd::SetGain {
        event: r.id,
        gain_db: gain as f32,
    })])
}

/// `region.rename`: the region's name, by the track rename rule; empty
/// clears it. Either kind.
pub(crate) fn rename(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = region(id, doc, args)?;
    let text = need_text(id, args, "name")?;
    let name = if text.trim().is_empty() {
        None
    } else {
        Some(region_name_of(id, text)?)
    };
    Ok(vec![match r {
        Target::Audio(r) => Command::Audio(AudioCmd::SetName { event: r.id, name }),
        Target::Midi { id, .. } => Command::Region(RegionCmd::SetName { region: id, name }),
    }])
}

/// Where `region.move` and `region.copy` put a region: its `tick`, and
/// `lane` when it names another track than `loc`'s (of the region's kind).
fn landing(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    r: &Target,
    loc: EventLoc,
) -> Result<(i64, Option<(SeqId, LaneId)>), VizError> {
    let tick = need_int(id, args, "tick")?;
    if !(0..MAX_TICKS).contains(&tick) {
        return Err(model(format!(
            "{id}: `tick` must be from 0 to {}",
            MAX_TICKS - 1
        )));
    }
    let to_lane = match opt_id(id, args, "lane")?.map(LaneId) {
        Some(lane) if lane != loc.lane => {
            if doc.lane(loc.seq, lane).is_err() {
                return Err(model(format!(
                    "{id}: `lane` names no track of the region's sequence"
                )));
            }
            let audio = crate::tracks::track_kind(doc, loc.seq, lane)? == TrackKindRow::Audio;
            match (r, audio) {
                (Target::Audio(_), false) => {
                    return Err(model(format!("{id}: `lane` must be an audio track")));
                }
                (Target::Midi { .. }, true) => {
                    return Err(model(format!(
                        "{id}: `lane` must be a MIDI or instrument track"
                    )));
                }
                _ => {}
            }
            Some((loc.seq, lane))
        }
        _ => None,
    };
    Ok((tick, to_lane))
}

/// `region.move`: the region starts at `tick`, on `lane` (a track of
/// its kind in its sequence: audio for an audio region, MIDI or
/// instrument for a MIDI region) when given. A MIDI region takes every
/// note it holds with it, hidden ones too.
pub(crate) fn move_region(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = region(id, doc, args)?;
    let (event, loc) = match &r {
        Target::Audio(a) => (a.event, a.loc),
        Target::Midi { event, loc, .. } => (*event, *loc),
    };
    let (tick, to_lane) = landing(doc, id, args, &r, loc)?;
    let delta = Tick(tick) - event.tick;
    if delta == Tick(0) && to_lane.is_none() {
        return Ok(Vec::new());
    }
    Ok(vec![match r {
        Target::Audio(a) => Command::Event(EventCmd::Move {
            events: vec![a.id],
            delta,
            to_lane,
        }),
        Target::Midi { id: region, .. } => {
            // Its hidden notes move by as much: none may leave the timeline.
            let (lo, hi) = carried_span(doc, region, loc);
            if lo.0.saturating_add(delta.0) < 0 || hi.0.saturating_add(delta.0) >= MAX_TICKS {
                return Err(model(format!(
                    "{id}: `tick` would move the region's notes off the timeline"
                )));
            }
            Command::Region(RegionCmd::Move {
                regions: vec![region],
                delta,
                to_lane,
            })
        }
    }])
}

/// `region.copy`: a copy of the region starts at `tick`, on `lane` when
/// given ([`move_region`]'s rules); a MIDI region's copy holds copies of
/// every note it holds.
pub(crate) fn copy_region(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = region(id, doc, args)?;
    let (region, event, loc) = match &r {
        Target::Audio(a) => (a.id, a.event, a.loc),
        Target::Midi { id, event, loc, .. } => (*id, *event, *loc),
    };
    let (tick, to_lane) = landing(doc, id, args, &r, loc)?;
    let delta = Tick(tick) - event.tick;
    if matches!(r, Target::Midi { .. }) {
        let (lo, hi) = carried_span(doc, region, loc);
        if lo.0.saturating_add(delta.0) < 0 || hi.0.saturating_add(delta.0) >= MAX_TICKS {
            return Err(model(format!(
                "{id}: `tick` would put the copy's notes off the timeline"
            )));
        }
    }
    let events: Vec<PasteEvent> = doc
        .lane(loc.seq, loc.lane)
        .ok()
        .and_then(|l| l.takes.iter().find(|t| t.id == loc.take))
        .into_iter()
        .flat_map(|t| t.events.values())
        .filter(|e| e.id == region || e.region == Some(region))
        .map(|e| {
            let mut spec = e.spec();
            spec.tick = spec.tick + delta;
            PasteEvent {
                key: e.id.0,
                owner: e.region.map(|r| r.0),
                spec,
            }
        })
        .collect();
    Ok(vec![Command::Event(EventCmd::Paste {
        seq: loc.seq,
        tracks: vec![PasteTrack {
            lane: to_lane.map_or(loc.lane, |(_, lane)| lane),
            events,
        }],
    })])
}

/// The earliest and latest tick of MIDI region `region` and the events it
/// owns, hidden ones included.
fn carried_span(doc: &Document, region: EventId, loc: EventLoc) -> (Tick, Tick) {
    let owned = doc
        .lane(loc.seq, loc.lane)
        .ok()
        .and_then(|l| l.takes.iter().find(|t| t.id == loc.take))
        .map(|t| {
            t.events
                .values()
                .filter(|e| e.id == region || e.region == Some(region))
                .map(|e| e.tick)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let lo = owned.iter().copied().min().unwrap_or(Tick(0));
    let hi = owned.iter().copied().max().unwrap_or(Tick(0));
    (lo, hi)
}

/// The refusal of a trim without a MIDI region's pair (MIDI regions
/// Task 17).
pub const TRIM_MIDI: &str = "region.trim: give `tick` and `length_ticks` for a MIDI region";

/// The refusal of a trim without an audio region's pair.
pub const TRIM_AUDIO: &str =
    "region.trim: give `start_frames` and `length_frames` for an audio region";

/// `region.trim`. An audio region plays `length_frames` of its media from
/// `start_frames`, both within the media; its start moves with
/// `start_frames`, so the audio stays where it was. A MIDI region's
/// window becomes `tick` for `length_ticks`; its notes stay where they
/// are, those outside hidden, not deleted; an edge moved out brings back
/// none that it hid. Each kind takes only its own
/// pair, both given.
pub(crate) fn trim(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = region(id, doc, args)?;
    let given = |name: &str| args.iter().any(|(n, _)| n == name);
    let frames = given("start_frames") || given("length_frames");
    let ticks = given("tick") || given("length_ticks");
    match r {
        Target::Midi {
            id: region, event, ..
        } => {
            if frames || !(given("tick") && given("length_ticks")) {
                return Err(model(TRIM_MIDI));
            }
            trim_midi(id, args, region, event)
        }
        Target::Audio(r) => {
            if ticks || !(given("start_frames") && given("length_frames")) {
                return Err(model(TRIM_AUDIO));
            }
            trim_audio(id, args, &r)
        }
    }
}

/// [`trim`] of a MIDI region: within the timeline.
fn trim_midi(
    id: &str,
    args: &[(String, ArgValue)],
    region: EventId,
    event: &Event,
) -> Result<Vec<Command>, VizError> {
    let start = need_int(id, args, "tick")?;
    let length = need_int(id, args, "length_ticks")?;
    if !(0..MAX_TICKS).contains(&start) {
        return Err(model(format!(
            "{id}: `tick` must be from 0 to {}",
            MAX_TICKS - 1
        )));
    }
    if length < 1 {
        return Err(model(format!("{id}: `length_ticks` must be at least 1")));
    }
    if length > MAX_TICKS - start {
        return Err(model(format!(
            "{id}: `length_ticks` runs past the end of the timeline"
        )));
    }
    let old = match event.body {
        EventBody::MidiRegion { length, .. } => length,
        _ => Tick(0),
    };
    if (event.tick, old) == (Tick(start), Tick(length)) {
        return Ok(Vec::new());
    }
    Ok(vec![Command::Region(RegionCmd::Trim {
        region,
        start: Tick(start),
        length: Tick(length),
    })])
}

/// [`trim`] of an audio region.
fn trim_audio(
    id: &str,
    args: &[(String, ArgValue)],
    r: &Region<'_>,
) -> Result<Vec<Command>, VizError> {
    let start = need_int(id, args, "start_frames")?;
    let length = need_int(id, args, "length_frames")?;
    if start < 0 {
        return Err(model(format!("{id}: `start_frames` must be 0 or more")));
    }
    if length < 1 {
        return Err(model(format!("{id}: `length_frames` must be at least 1")));
    }
    let (start, length) = (i128::from(start), i128::from(length));
    if start + length > i128::from(r.media_frames) {
        return Err(model(format!(
            "{id}: `start_frames` and `length_frames` run past the end of the media ({} frames)",
            r.media_frames
        )));
    }
    let (offset, len) = r.span();
    let (offset, len) = (i128::from(offset), i128::from(len));
    let front = start - offset;
    let back = (offset + len) - (start + length);
    let starts_at = r.tempo.tick_to_seconds(r.event.tick) + front as f64 / r.rate;
    if starts_at < 0.0 {
        return Err(model(format!(
            "{id}: `start_frames` would start the region before the song's start"
        )));
    }
    if front == 0 && back == 0 {
        return Ok(Vec::new());
    }
    let frames = |v: i128, name: &str| {
        i64::try_from(v).map_err(|_| model(format!("{id}: `{name}` is out of range")))
    };
    Ok(vec![Command::Audio(AudioCmd::Trim {
        event: r.id,
        front_frames: frames(front, "start_frames")?,
        back_frames: frames(back, "length_frames")?,
    })])
}

/// `region.split`: the region in two at `tick`, strictly inside it. A
/// looped MIDI region is refused with the Split tool's words.
pub(crate) fn split(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = region(id, doc, args)?;
    let at = Tick(need_int(id, args, "tick")?);
    let inside = || model(format!("{id}: `tick` must be strictly inside the region"));
    match r {
        Target::Audio(r) => {
            let (_, len) = r.span();
            let first = r.frames_to(at);
            if at <= r.event.tick || first < 1.0 || first >= len as f64 {
                return Err(inside());
            }
            Ok(vec![Command::Audio(AudioCmd::Split { event: r.id, at })])
        }
        Target::Midi {
            id: region, event, ..
        } => {
            let EventBody::MidiRegion {
                length, loop_count, ..
            } = &event.body
            else {
                return Err(inside());
            };
            if *loop_count != LoopCount::Count(1) {
                return Err(model(format!("{id}: {UNLOOP_TO_SPLIT}")));
            }
            let end = event.tick.0.saturating_add(length.0);
            if !(event.tick.0 < at.0 && at.0 < end) {
                return Err(inside());
            }
            Ok(vec![Command::Region(RegionCmd::Split {
                regions: vec![region],
                at,
            })])
        }
    }
}

/// `region.delete`: the region is removed; a MIDI region with every note
/// it holds, hidden ones too, and nothing another region holds.
pub(crate) fn delete(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = region(id, doc, args)?;
    Ok(vec![Command::Event(EventCmd::Delete {
        events: vec![r.id()],
    })])
}

/// `region.mute` (MIDI regions Task 17): the region's own mute, either
/// kind; its notes keep theirs.
pub(crate) fn mute(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = region(id, doc, args)?;
    let on = need_flag(id, args, "mute")?;
    let was = match &r {
        Target::Audio(a) => a.event.mute,
        Target::Midi { event, .. } => event.mute,
    };
    if was == on {
        return Ok(Vec::new());
    }
    Ok(vec![Command::Event(EventCmd::SetMute {
        events: vec![r.id()],
        mute: on,
    })])
}

/// `region.loop` (MIDI regions Task 18): how a MIDI region repeats: `off`
/// plays it once, `2` to `16` that many times, `until_next` until the next
/// region on its track. An audio region is refused in the menu's words.
pub(crate) fn loop_(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = region(id, doc, args)?;
    let choice = need_text(id, args, "loop")?;
    let Some(loop_count) = loop_choice(choice) else {
        return Err(model(format!(
            "{id}: `loop` must be off, 2 to 16, or until_next"
        )));
    };
    let Target::Midi {
        id: region, event, ..
    } = r
    else {
        return Err(model(format!("{id}: {LOOP_MIDI_ONLY}")));
    };
    if matches!(&event.body, EventBody::MidiRegion { loop_count: was, .. } if *was == loop_count) {
        return Ok(Vec::new());
    }
    Ok(vec![Command::Region(RegionCmd::SetLoop {
        regions: vec![region],
        loop_count,
    })])
}

/// `region.join` (MIDI regions Task 19): two to 64 MIDI regions on one
/// track and take, none looped, all muted or none, with no unselected
/// looped region starting between them, joined into the earliest. Refused in the
/// Edit menu's words.
pub(crate) fn join(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let ids = registry::id_text_list(need_text(id, args, "events")?, registry::REGION_JOIN_MAX)
        .map_err(|m| model(format!("{id}: `events`: {m}")))?;
    if ids.len() < 2 {
        return Err(model(format!("{id}: {JOIN_NEEDS_TWO}")));
    }
    let mut regions = Vec::with_capacity(ids.len());
    let mut place = None;
    let mut patterned = false;
    let mut looped = false;
    let mut mutes = std::collections::BTreeSet::new();
    let mut span: Option<(Tick, Tick)> = None;
    for raw in ids {
        let event = EventId(raw);
        let (ev, loc) = doc
            .event(event)
            .map_err(|_| model(format!("{id}: `events`: {raw} names no event")))?;
        match &ev.body {
            EventBody::MidiRegion {
                loop_count, length, ..
            } => {
                patterned |= ev.pattern().is_some();
                looped |= *loop_count != LoopCount::Count(1);
                let (a, b) = (ev.tick, ev.tick + *length);
                span = Some(span.map_or((a, b), |(s, t)| (s.min(a), t.max(b))));
                mutes.insert(ev.mute);
            }
            EventBody::AudioRegion { .. } => return Err(model(format!("{id}: {JOIN_MIDI_ONLY}"))),
            _ => {
                return Err(model(format!(
                    "{id}: `events`: event {raw} is not a MIDI region"
                )));
            }
        }
        let here = (loc.seq, loc.lane, loc.take);
        if *place.get_or_insert(here) != here {
            return Err(model(format!("{id}: {JOIN_ONE_TRACK}")));
        }
        regions.push(event);
    }
    if patterned {
        return Err(model(format!("{id}: {CONVERT_TO_JOIN}")));
    }
    if looped {
        return Err(model(format!("{id}: {UNLOOP_TO_JOIN}")));
    }
    if mutes.len() > 1 {
        return Err(model(format!("{id}: {JOIN_SAME_MUTE}")));
    }
    // An unselected looped region starting inside the span (fix round 1).
    if let (Some((start, end)), Some((seq, lane, take))) = (span, place) {
        let between = doc
            .lane(seq, lane)
            .ok()
            .and_then(|l| l.take(take))
            .into_iter()
            .flat_map(|t| t.events.values())
            .any(|e| {
                !regions.contains(&e.id)
                    && start <= e.tick
                    && e.tick < end
                    && matches!(&e.body, EventBody::MidiRegion { loop_count, .. }
                        if *loop_count != LoopCount::Count(1))
            });
        if between {
            return Err(model(format!("{id}: {UNLOOP_BETWEEN_TO_JOIN}")));
        }
    }
    Ok(vec![Command::Region(RegionCmd::Join { regions })])
}

/// The loop a `region.loop` choice names: `off`, `2`–`16` or
/// `until_next`.
fn loop_choice(choice: &str) -> Option<LoopCount> {
    match choice {
        "off" => Some(LoopCount::Count(1)),
        "until_next" => Some(LoopCount::Fill),
        n => n
            .parse::<u32>()
            .ok()
            .filter(|n| (2..=16).contains(n) && n.to_string() == choice)
            .map(LoopCount::Count),
    }
}

/// `region.create` (MIDI regions Task 17): an empty MIDI region on a MIDI
/// or instrument track, from bar `bar` for `bars` bars (default 1), in
/// the sequence's meter, named `name` when given.
pub(crate) fn create(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = super::args::track(id, doc, args)?;
    if crate::tracks::track_kind(doc, seq, lane)? == TrackKindRow::Audio {
        return Err(model(format!(
            "{id}: `lane` must be a MIDI or instrument track"
        )));
    }
    let bar = need_int(id, args, "bar")?;
    if !(1..=REGION_CREATE_MAX_BAR).contains(&bar) {
        return Err(model(format!(
            "{id}: `bar` must be from 1 to {REGION_CREATE_MAX_BAR}"
        )));
    }
    let bars = opt_int(id, args, "bars")?.unwrap_or(1);
    if !(1..=REGION_CREATE_MAX_BARS).contains(&bars) {
        return Err(model(format!(
            "{id}: `bars` must be from 1 to {REGION_CREATE_MAX_BARS}"
        )));
    }
    let name = match opt_text(id, args, "name")? {
        None => None,
        Some(t) if t.trim().is_empty() => None,
        Some(t) => Some(region_name_of(id, t)?),
    };
    let (start, end) = bar_span(doc, seq, bar, bars);
    if start.0 < 0 {
        return Err(model(format!("{id}: `bar` is before the song's start")));
    }
    if end.0 > MAX_TICKS || end <= start {
        return Err(model(format!(
            "{id}: `bar` is past the end of the timeline"
        )));
    }
    Ok(vec![Command::Region(RegionCmd::Insert {
        seq,
        lane,
        tick: start,
        length: end - start,
        name,
        events: Vec::new(),
    })])
}

/// The ticks bar `bar` starts at and bar `bar + bars` starts at, in
/// `seq`'s meter.
fn bar_span(doc: &Document, seq: SeqId, bar: i64, bars: i64) -> (Tick, Tick) {
    let Ok(s) = doc.sequence(seq) else {
        return (Tick(-1), Tick(-1));
    };
    let at = |b: i64| {
        s.meter.bbu_to_tick(
            BarBeatUnit {
                bar: i32::try_from(b).unwrap_or(i32::MAX),
                beat: 1,
                unit: 0,
            },
            1,
        )
    };
    (at(bar), at(bar.saturating_add(bars)))
}

/// A region name `text` by the track rename rule, trimmed.
fn region_name_of(id: &str, text: &str) -> Result<String, VizError> {
    let n = core_model::lane::valid_name(text).ok_or_else(|| {
        model(format!(
            "{id}: `name` cannot hold control or zero-width characters"
        ))
    })?;
    if n.len() > MAX_INFO_BYTES {
        return Err(model(format!(
            "{id}: `name` is longer than {MAX_INFO_BYTES} bytes"
        )));
    }
    Ok(n.to_string())
}

/// `region.set_fades`: the fade in's or fade out's length (at least one),
/// in milliseconds; the shapes stay, and together they fit the region.
pub(crate) fn set_fades(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = audio_region(id, doc, args)?;
    let ms = |name: &str| -> Result<Option<u64>, VizError> {
        opt_int(id, args, name)?
            .map(|v| {
                if (0..=FADE_MS_MAX).contains(&v) {
                    Ok((v as f64 * r.rate / 1000.0).round() as u64)
                } else {
                    Err(model(format!(
                        "{id}: `{name}` must be from 0 to {FADE_MS_MAX}"
                    )))
                }
            })
            .transpose()
    };
    let (fade_in_frames, fade_out_frames) = (ms("fade_in_ms")?, ms("fade_out_ms")?);
    if fade_in_frames.is_none() && fade_out_frames.is_none() {
        return Err(model(format!(
            "{id}: give at least one of `fade_in_ms` and `fade_out_ms`"
        )));
    }
    let (old_in, old_out, crossfade) = r.fades();
    let fade_in = Fade {
        length_frames: fade_in_frames.unwrap_or(old_in.length_frames),
        ..old_in
    };
    let fade_out = Fade {
        length_frames: fade_out_frames.unwrap_or(old_out.length_frames),
        ..old_out
    };
    if crossfade && fade_in != old_in {
        return Err(model(CROSSFADED_START));
    }
    let (_, len) = r.span();
    if fade_in.length_frames.saturating_add(fade_out.length_frames) > len {
        return Err(model(format!(
            "{id}: `fade_in_ms` and `fade_out_ms` together must fit the region ({} ms)",
            (len as f64 * 1000.0 / r.rate).floor()
        )));
    }
    if (fade_in, fade_out) == (old_in, old_out) {
        return Ok(Vec::new());
    }
    Ok(vec![Command::Audio(AudioCmd::SetFades {
        event: r.id,
        fade_in,
        fade_out,
    })])
}

/// `region.remove_fades`: both fades of each region `events` names go;
/// each must be an audio region. A crossfaded start stays a crossfade
/// (only its fade out goes), as the menu's Remove Fades leaves it.
pub(crate) fn remove_fades(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let ids = id_list(id, args, "events")?;
    let mut events = Vec::with_capacity(ids.len());
    for e in ids {
        let (ev, _) = doc
            .event(EventId(e))
            .map_err(|_| model(format!("{id}: `events` names no event ({e})")))?;
        if !matches!(ev.body, EventBody::AudioRegion { .. }) {
            return Err(model(format!(
                "{id}: `events` must all be audio regions ({e} is not)"
            )));
        }
        events.push(EventId(e));
    }
    Ok(vec![Command::Audio(AudioCmd::RemoveFades { events })])
}

/// The later region `seq`, `lane` and `event` name: `event` must be an
/// audio region on that track of that sequence.
fn later_region<'a>(
    id: &str,
    doc: &'a Document,
    args: &[(String, ArgValue)],
) -> Result<Region<'a>, VizError> {
    let r = audio_region(id, doc, args)?;
    let (seq, lane) = super::args::track(id, doc, args)?;
    if (r.loc.seq, r.loc.lane) != (seq, lane) {
        return Err(model(format!("{id}: `event` is not on that track")));
    }
    Ok(r)
}

/// `region.crossfade`: the later region's start becomes a crossfade of
/// `length_ms` (more than 0, as text, "12.5"), in `shape` (default equal
/// power), with the region it starts inside.
pub(crate) fn crossfade(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = later_region(id, doc, args)?;
    let ms = registry::decimal(need_text(id, args, "length_ms")?, 0.0, MAX_CROSSFADE_MS)
        .ok()
        .filter(|ms| *ms > 0.0)
        .ok_or_else(|| {
            model(format!(
                "{id}: `length_ms` must be milliseconds more than 0 and at most {MAX_CROSSFADE_MS}, as text (\"12.5\")"
            ))
        })?;
    let shape = match opt_text(id, args, "shape")? {
        None => FadeShape::EqualPower,
        Some(t) => fade_shape(t).ok_or_else(|| {
            model(format!(
                "{id}: `shape` is linear, equal_power, exponential or s_curve"
            ))
        })?,
    };
    if core_model::crossfade::overlap(doc, r.id)
        .ok()
        .flatten()
        .is_none()
    {
        return Err(model(format!(
            "{id}: `event` does not start inside another region on its track"
        )));
    }
    // As the menu's: rounded, at least one frame; it must fit the overlap
    // and the region with its fade out.
    let frames = ((ms * r.rate / 1000.0).round() as u64).max(1);
    let room = core_model::crossfade::room(doc, r.id).unwrap_or(0);
    if frames > room {
        return Err(model(format!(
            "{id}: `length_ms` must fit the overlap and the region with its fade out ({} ms)",
            (room as f64 * 1000.0 / r.rate).floor()
        )));
    }
    Ok(vec![Command::Audio(AudioCmd::Crossfade {
        event: r.id,
        length: CrossfadeLength::Frames(frames),
        shape,
    })])
}

/// `region.remove_crossfade`: the later region's start is no longer a
/// crossfade; its fade in stays as a plain one.
pub(crate) fn remove_crossfade(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = later_region(id, doc, args)?;
    if !r.fades().2 {
        return Err(model(format!("{id}: `event` has no crossfade")));
    }
    Ok(vec![Command::Audio(AudioCmd::RemoveCrossfade {
        event: r.id,
    })])
}

/// The longest crossfade, an hour in milliseconds, as the channel's.
const MAX_CROSSFADE_MS: f64 = 3_600_000.0;

/// The shape a `shape` argument names.
fn fade_shape(text: &str) -> Option<FadeShape> {
    Some(match text {
        "linear" => FadeShape::Linear,
        "equal_power" => FadeShape::EqualPower,
        "exponential" => FadeShape::Exponential,
        "s_curve" => FadeShape::SCurve,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::ParamRow;
    use core_host::PluginKind;
    use core_model::command::{SequenceCmd, apply};
    use core_model::event::EventSpec;
    use core_model::ids::{PluginInstanceId, StepRowId};
    use core_model::mixer::PluginRef;
    use core_model::pattern::{NEW_HIT, Step, StepPattern, StepRow, StepSize};

    struct NoHost;

    impl PluginLookup for NoHost {
        fn resolve(&self, _: &str, _: PluginKind) -> Result<PluginRef, VizError> {
            Err(model("no plug-ins"))
        }

        fn params(&self, _: PluginInstanceId) -> Option<Vec<ParamRow>> {
            None
        }
    }

    /// Co-Producer's Join names the pattern first, as the menu's does: a
    /// loop would be undone for nothing.
    #[test]
    fn join_with_a_looped_pattern_says_convert() {
        let row = StepRow {
            id: StepRowId(0),
            name: "Kick".into(),
            note: 36,
            dest: None,
            mute: false,
            size: StepSize::Quarter,
            hit_len: 50,
            steps: vec![Step {
                velocity: NEW_HIT,
                repeats: 1,
            }],
        };
        let pattern = StepPattern {
            phase: Tick(0),
            swing: 50,
            rows: vec![row],
        };
        let region = |tick, pattern| {
            let body = EventBody::MidiRegion {
                length: Tick(61_440),
                name: None,
                loop_count: LoopCount::Count(2),
                fill_cap: None,
                pattern,
            };
            EventSpec::new(Tick(tick), body)
        };
        let new = SequenceCmd::New { name: "S".into() };
        let d = apply(&Document::new(), &Command::Sequence(new))
            .unwrap()
            .doc;
        let insert = EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            events: vec![region(0, Some(pattern.into())), region(245_760, None)],
        };
        let d = apply(&d, &Command::Event(insert)).unwrap().doc;
        let args = [("events".to_string(), ArgValue::Text("0,1".into()))];
        let why = join(&d, "region.join", &args, &NoHost).unwrap_err();
        assert!(why.to_string().contains(CONVERT_TO_JOIN), "{why}");
    }
}
