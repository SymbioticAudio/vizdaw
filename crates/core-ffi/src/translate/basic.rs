//! The translators that are not a group's (moved from `co_producer.rs`,
//! gap slice Task 1): the track menu's Rename and Delete, the strip's
//! colour, the loop range, and the release-fixes changes. Each builds the
//! core-model commands the app's own handler builds, with that handler's
//! refusals.

use super::args::{model, opt_id, opt_int, opt_text};
use crate::error::VizError;
use crate::mixer_chores::PluginLookup;
use core_control::registry::{self, ArgValue};
use core_model::command::Command;
use core_model::diff;
use core_model::document::Document;

/// A track's ID (`seq`, `lane`, `event`, `dest`): the words the preview
/// has always given when it is missing.
fn track_id(id: &str, args: &[(String, ArgValue)], name: &str) -> Result<u64, VizError> {
    opt_id(id, args, name)?.ok_or_else(|| model(format!("{id}: name the track's `{name}`")))
}

/// The core-model command the track menu's Rename or Delete builds, as
/// `Session::edit` does.
pub(crate) fn track(
    _doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    use crate::edit::{EditCommand, LaneEdit};
    let (seq, lane) = (track_id(id, args, "seq")?, track_id(id, args, "lane")?);
    let edit = match id {
        "track.rename" => {
            let name = opt_text(id, args, "name")?
                .ok_or_else(|| model("track.rename: give the track's new `name`"))?
                .to_string();
            LaneEdit::Rename { seq, lane, name }
        }
        _ => LaneEdit::Remove { seq, lane },
    };
    Ok(vec![crate::edit::to_command(&EditCommand::Lane { edit })?])
}

/// The core-model command `transport.set_loop_range` or
/// `transport.clear_loop_range` builds (slice s88 Task 10), as
/// `Session::edit` does: the plan names the sequence.
pub(crate) fn loop_range(
    _doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    use crate::edit::{EditCommand, SequenceEdit};
    use crate::selection::TickRange;
    let int = |name: &str| {
        opt_int(id, args, name)?.ok_or_else(|| model(format!("{id}: name the sequence's `{name}`")))
    };
    let seq =
        u64::try_from(int("seq")?).map_err(|_| model(format!("{id}: `seq` is out of range")))?;
    let range = if id == "transport.set_loop_range" {
        Some(TickRange {
            start: int("start")?,
            end: int("end")?,
        })
    } else {
        None
    };
    Ok(vec![crate::edit::to_command(&EditCommand::Sequence {
        edit: SequenceEdit::SetLoopRange { seq, range },
    })?])
}

/// The core-model command the strip's Colour menu builds (plan 8b Ruling
/// 3): `none` clears the colour.
pub(crate) fn colour(
    _doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    use core_model::command::MixerCmd;
    use core_model::mixer::Swatch;
    let strip =
        opt_id(id, args, "strip")?.ok_or_else(|| model("mixer.set_colour: name the `strip`"))?;
    let colour = match opt_text(id, args, "colour")? {
        Some("none") => None,
        Some("red") => Some(Swatch::Red),
        Some("orange") => Some(Swatch::Orange),
        Some("yellow") => Some(Swatch::Yellow),
        Some("green") => Some(Swatch::Green),
        Some("teal") => Some(Swatch::Teal),
        Some("blue") => Some(Swatch::Blue),
        Some("purple") => Some(Swatch::Purple),
        Some("pink") => Some(Swatch::Pink),
        Some(other) => {
            return Err(model(format!(
                "mixer.set_colour: `{}` is not a colour",
                diff::shown_name(other)
            )));
        }
        None => return Err(model("mixer.set_colour: give the `colour`")),
    };
    Ok(vec![Command::Mixer(MixerCmd::SetColour {
        strip: core_model::ids::StripId(strip),
        colour,
    })])
}

/// The app's refusal of a fade in on a crossfaded start (release-fixes
/// Decision 9).
const CROSSFADED_START: &str =
    "This region's start is a crossfade: set its shape with region.crossfade.";

/// The core-model command the app's handler for one of the release-fixes
/// changes (plan 8e Task 6b: `region.set_fade_shape`,
/// `destination.set_sound`, `lane.set_output`) builds on `doc`, refused
/// with the handler's words when the handler would refuse it; none when
/// the handler changes nothing (a fade already of that shape).
pub(crate) fn fixes(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    use core_model::command::{AudioCmd, LaneCmd};
    use core_model::event::{EventBody, Fade, FadeShape};
    use core_model::ids::{DestId, EventId, LaneId, OutputPathId, SeqId};
    match id {
        "region.set_fade_shape" => {
            let (seq, lane) = (track_id(id, args, "seq")?, track_id(id, args, "lane")?);
            let event = EventId(track_id(id, args, "event")?);
            let l = doc
                .lane(SeqId(seq), LaneId(lane))
                .map_err(|_| model(format!("{id}: `lane` names no track of that sequence")))?;
            let ev = l
                .active()
                .and_then(|t| t.events.values().find(|e| e.id == event))
                .ok_or_else(|| {
                    model(format!(
                        "{id}: `event` names no event on that track's active take"
                    ))
                })?;
            let EventBody::AudioRegion {
                fade_in,
                fade_out,
                crossfade,
                ..
            } = &ev.body
            else {
                return Err(model(format!("{id}: `event` must be an audio region")));
            };
            let shape = match opt_text(id, args, "shape")? {
                Some("linear") => FadeShape::Linear,
                Some("equal_power") => FadeShape::EqualPower,
                Some("exponential") => FadeShape::Exponential,
                Some("s_curve") => FadeShape::SCurve,
                _ => return Err(model(format!("{id}: give the fade's `shape`"))),
            };
            let fade_in_edge = match opt_text(id, args, "fade")? {
                Some("in") => true,
                Some("out") => false,
                _ => return Err(model(format!("{id}: give the `fade`, in or out"))),
            };
            if fade_in_edge && *crossfade {
                return Err(model(CROSSFADED_START));
            }
            let with = |f: &Fade| Fade { shape, ..*f };
            let (new_in, new_out) = if fade_in_edge {
                (with(fade_in), *fade_out)
            } else {
                (*fade_in, with(fade_out))
            };
            if (new_in, new_out) == (*fade_in, *fade_out) {
                return Ok(Vec::new());
            }
            Ok(vec![Command::Audio(AudioCmd::SetFades {
                event,
                fade_in: new_in,
                fade_out: new_out,
            })])
        }
        "destination.set_sound" => {
            let dest = DestId(track_id(id, args, "dest")?);
            let sound = opt_text(id, args, "sound")?
                .and_then(crate::builtin_sound::BuiltinSound::named)
                .ok_or_else(|| model(format!("{id}: give the `sound`")))?;
            Ok(vec![crate::builtin_sound::sound_command(doc, dest, sound)?])
        }
        "lane.set_output" => {
            let (seq, lane) = (track_id(id, args, "seq")?, track_id(id, args, "lane")?);
            let kind = crate::tracks::track_kind(doc, SeqId(seq), LaneId(lane))?;
            if kind != crate::tracks::TrackKindRow::Audio {
                return Err(model("Only an audio track has an output."));
            }
            let output = match args.iter().find(|(n, _)| n == "output") {
                Some((_, ArgValue::Text(t))) if t == registry::NULL_TEXT => None,
                Some((_, ArgValue::Int(o))) => {
                    let o = u64::try_from(*o)
                        .map_err(|_| model(format!("{id}: `output` is out of range")))?;
                    if !doc.outputs().contains_key(&OutputPathId(o)) {
                        return Err(model(format!("There is no output {o}.")));
                    }
                    Some(OutputPathId(o))
                }
                _ => return Err(model(format!("{id}: give the `output`, or null"))),
            };
            Ok(vec![Command::Lane(LaneCmd::SetOutput {
                seq: SeqId(seq),
                lane: LaneId(lane),
                output,
            })])
        }
        other => Err(model(format!("Co-Producer cannot preview {other} yet."))),
    }
}
