//! Where regions may go (slice s88 Task 14a, owner bug B-002; MIDI regions
//! ruling R5): a track's kind from its routing, whether it is blank, and
//! the refusals of a region on a track of the other kind. The FFI's track
//! kind and placement checks are built on these.

use crate::document::Document;
use crate::error::Result;
use crate::event::EventBody;
use crate::ids::{LaneId, SeqId};
use crate::lane::{Lane, LaneInput};

/// The refusal of MIDI events on an audio track.
pub const MIDI_ON_AUDIO: &str = "A MIDI region goes only on a MIDI or instrument track.";

/// The refusal of an audio region on a MIDI or instrument track.
pub const AUDIO_ON_MIDI: &str = "An audio region goes only on an audio track.";

/// What a track is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrackKind {
    /// Records and plays audio.
    Audio,
    /// Plays a built-in synth or a plugin instrument.
    Instrument,
    /// Plays an external MIDI destination, or nothing yet.
    Midi,
}

/// The kind of lane `lane` of `seq`; the first rule that matches wins:
/// an audio input is Audio; a built-in synth or plugin instrument
/// destination is Instrument; an external destination is Midi; an output
/// path or audio regions in the active take are Audio; otherwise Midi.
pub fn track_kind(doc: &Document, seq: SeqId, lane: LaneId) -> Result<TrackKind> {
    let l = doc.lane(seq, lane)?;
    if matches!(l.input, Some(LaneInput::Audio { .. })) {
        return Ok(TrackKind::Audio);
    }
    if let Some(d) = l.midi_dest.and_then(|d| doc.instruments().get(&d)) {
        match &d.kind {
            crate::document::DestKind::PluginInstrument { .. } => {
                return Ok(TrackKind::Instrument);
            }
            k if k.is_builtin_synth() => return Ok(TrackKind::Instrument),
            k if k.is_external() => return Ok(TrackKind::Midi),
            _ => {}
        }
    }
    let regions = l.active().is_some_and(|t| {
        t.events
            .values()
            .any(|e| matches!(e.body, EventBody::AudioRegion { .. }))
    });
    if l.audio_out.is_some() || regions {
        return Ok(TrackKind::Audio);
    }
    Ok(TrackKind::Midi)
}

/// Whether a track is blank, and so takes either kind: no input, no MIDI
/// destination, no output path, and its active take holds no audio region
/// and no MIDI or text event (references and automation points don't
/// count). A track with no routing that holds notes is not blank.
pub fn lane_is_blank(l: &Lane) -> bool {
    l.input.is_none()
        && l.midi_dest.is_none()
        && l.audio_out.is_none()
        && l.active().is_none_or(|t| {
            t.events.values().all(|e| {
                matches!(
                    e.body,
                    EventBody::Reference { .. } | EventBody::Automation { .. }
                )
            })
        })
}

/// The refusal of a region with `body` landing on lane `lane` of `seq`:
/// a MIDI region goes only on a MIDI or instrument track, an audio region
/// only on an audio track, and a blank track takes either. `None` when it
/// may go there, when `body` is no region, or when the lane is unknown
/// (that is the command's own refusal).
pub fn region_refusal(
    doc: &Document,
    seq: SeqId,
    lane: LaneId,
    body: &EventBody,
) -> Option<&'static str> {
    let l = doc.lane(seq, lane).ok()?;
    if lane_is_blank(l) {
        return None;
    }
    let kind = track_kind(doc, seq, lane).ok()?;
    match (body, kind) {
        (EventBody::MidiRegion { .. }, TrackKind::Audio) => Some(MIDI_ON_AUDIO),
        (EventBody::AudioRegion { .. }, TrackKind::Instrument | TrackKind::Midi) => {
            Some(AUDIO_ON_MIDI)
        }
        _ => None,
    }
}
