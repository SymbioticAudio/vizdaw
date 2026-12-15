//! The region edits of the gap slice (Task 7, H2): a region's gain, name,
//! place, trim, split, fades, and deleting it; Task 14 (M11) adds removing
//! fades and a crossfade's set and remove. Each names the region by
//! its `event` id, and its track and sequence are found from it. Each
//! checks its targets against the song, so a hostile argument is a
//! `Model` error naming it, never a panic.

use super::args::{
    id_list, model, need_id, need_int, need_text, opt_db, opt_id, opt_int, opt_text,
};
use crate::error::VizError;
use crate::mixer_chores::PluginLookup;
use crate::tracks::TrackKindRow;
use core_control::registry::{self, ArgValue, FADE_MS_MAX};
use core_model::command::{AudioCmd, Command, CrossfadeLength, EventCmd};
use core_model::document::{Document, EventLoc, MAX_INFO_BYTES};
use core_model::event::{Event, EventBody, Fade, FadeShape};
use core_model::ids::{EventId, LaneId};
use core_model::tempo::TempoMap;
use core_model::time::Tick;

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

fn region<'a>(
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
    let r = region(id, doc, args)?;
    let gain =
        opt_db(id, args, "gain_db")?.ok_or_else(|| model(format!("{id}: give `gain_db`")))?;
    Ok(vec![Command::Audio(AudioCmd::SetGain {
        event: r.id,
        gain_db: gain as f32,
    })])
}

/// `region.rename`: the region's name, by the track rename rule; empty
/// clears it.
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
        Some(n.to_string())
    };
    Ok(vec![Command::Audio(AudioCmd::SetName {
        event: r.id,
        name,
    })])
}

/// `region.move`: the region starts at `tick`, on `lane` (an audio track
/// of its sequence) when given.
pub(crate) fn move_region(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = region(id, doc, args)?;
    let tick = need_int(id, args, "tick")?;
    if tick < 0 {
        return Err(model(format!("{id}: `tick` must be 0 or more")));
    }
    let to_lane = match opt_id(id, args, "lane")?.map(LaneId) {
        Some(lane) if lane != r.loc.lane => {
            if doc.lane(r.loc.seq, lane).is_err() {
                return Err(model(format!(
                    "{id}: `lane` names no track of the region's sequence"
                )));
            }
            if crate::tracks::track_kind(doc, r.loc.seq, lane)? != TrackKindRow::Audio {
                return Err(model(format!("{id}: `lane` must be an audio track")));
            }
            Some((r.loc.seq, lane))
        }
        _ => None,
    };
    let delta = Tick(tick) - r.event.tick;
    if delta == Tick(0) && to_lane.is_none() {
        return Ok(Vec::new());
    }
    Ok(vec![Command::Event(EventCmd::Move {
        events: vec![r.id],
        delta,
        to_lane,
    })])
}

/// `region.trim`: the region plays `length_frames` of its media from
/// `start_frames`, both within the media; its start moves with
/// `start_frames`, so the audio stays where it was.
pub(crate) fn trim(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = region(id, doc, args)?;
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

/// `region.split`: the region in two at `tick`, strictly inside it.
pub(crate) fn split(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = region(id, doc, args)?;
    let at = Tick(need_int(id, args, "tick")?);
    let (_, len) = r.span();
    let first = r.frames_to(at);
    if at <= r.event.tick || first < 1.0 || first >= len as f64 {
        return Err(model(format!(
            "{id}: `tick` must be strictly inside the region"
        )));
    }
    Ok(vec![Command::Audio(AudioCmd::Split { event: r.id, at })])
}

/// `region.delete`: the region is removed.
pub(crate) fn delete(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = region(id, doc, args)?;
    Ok(vec![Command::Event(EventCmd::Delete {
        events: vec![r.id],
    })])
}

/// `region.set_fades`: the fade in's or fade out's length (at least one),
/// in milliseconds; the shapes stay, and together they fit the region.
pub(crate) fn set_fades(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let r = region(id, doc, args)?;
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
    let r = region(id, doc, args)?;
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
