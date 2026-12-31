//! The track and strip edits of the gap slice (Task 6: H1, H6, M7 and
//! M10's play settings): a track's mute and solo, a strip's name, a MIDI
//! track's destination, and a track's play quantize and play shift. Each
//! checks its targets against the song, so a hostile argument is a
//! `Model` error naming it, never a panic.

use super::args::{model, need_id, need_int, need_text, opt_flag, track};
use crate::error::VizError;
use crate::mixer_chores::PluginLookup;
use crate::tracks::TrackKindRow;
use core_control::registry::{self, ArgValue, PLAY_SHIFT_MAX};
use core_model::command::{Command, LaneCmd, MixerCmd};
use core_model::document::Document;
use core_model::ids::{DestId, StripId};
use core_model::lane::QuantizeSpec;
use core_model::time::Tick;

/// The refusal of a strip rename on the master.
pub const MASTER_NAME: &str = "The master can't be renamed.";

/// The refusal of a MIDI destination on an audio track.
pub const AUDIO_DESTINATION: &str = "Only a MIDI or instrument track has a MIDI destination.";

/// `track.set_flags`: the track's mute and solo, and whether it is hidden
/// and locked (at least one of the four), never its arm. It is unlocked
/// first and locked last.
pub(crate) fn set_flags(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = track(id, doc, args)?;
    let (mute, solo) = (opt_flag(id, args, "mute")?, opt_flag(id, args, "solo")?);
    let hidden = opt_flag(id, args, "hidden")?;
    let locked = opt_flag(id, args, "locked")?;
    let lock = |on| {
        locked
            .filter(|l| *l == on)
            .map(|locked| LaneCmd::SetLocked {
                seq,
                lanes: vec![lane],
                locked,
            })
    };
    let flags = (mute.is_some() || solo.is_some()).then_some(LaneCmd::SetFlags {
        seq,
        lane,
        mute,
        solo,
        arm: None,
    });
    let hide = hidden.map(|hidden| LaneCmd::SetHidden {
        seq,
        lanes: vec![lane],
        hidden,
    });
    let steps = [lock(false), flags, hide, lock(true)];
    let cmds: Vec<Command> = steps.into_iter().flatten().map(Command::Lane).collect();
    if cmds.is_empty() {
        let flags = if core_control::track_flags::OFFERED {
            "`mute`, `solo`, `hidden` and `locked`"
        } else {
            "`mute` and `solo`"
        };
        return Err(model(format!("{id}: give at least one of {flags}")));
    }
    Ok(cmds)
}

/// `mixer.rename_strip`: any strip but the master, to a name the track
/// rename rule takes (trimmed, not empty, no control or zero-width
/// characters).
pub(crate) fn rename_strip(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let strip = StripId(need_id(id, args, "strip")?);
    if doc.mixer().strip(strip).is_err() {
        return Err(model(format!("{id}: `strip` names no strip")));
    }
    if strip == doc.mixer().master() {
        return Err(model(MASTER_NAME));
    }
    let name = core_model::lane::valid_name(need_text(id, args, "name")?).ok_or_else(|| {
        model(format!(
            "{id}: `name` cannot be empty or hold control or zero-width characters"
        ))
    })?;
    Ok(vec![Command::Mixer(MixerCmd::RenameStrip {
        strip,
        name: name.to_string(),
    })])
}

/// `lane.set_destination`: a MIDI or instrument track's MIDI
/// destination, or none.
pub(crate) fn set_destination(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = track(id, doc, args)?;
    if crate::tracks::track_kind(doc, seq, lane)? == TrackKindRow::Audio {
        return Err(model(AUDIO_DESTINATION));
    }
    let dest = match args.iter().find(|(n, _)| n == "destination") {
        Some((_, ArgValue::Text(t))) if t == registry::NULL_TEXT => None,
        Some((_, ArgValue::Int(_))) => {
            let d = DestId(need_id(id, args, "destination")?);
            if !doc.instruments().contains_key(&d) {
                return Err(model(format!(
                    "{id}: `destination` names no MIDI destination"
                )));
            }
            Some(d)
        }
        _ => return Err(model(format!("{id}: give the `destination`, or null"))),
    };
    Ok(vec![Command::Lane(LaneCmd::SetDest { seq, lane, dest })])
}

/// `lane.set_play_quantize`: one of the registry's grids at full
/// strength, as the drum grid's menu sets it, or off.
pub(crate) fn set_play_quantize(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = track(id, doc, args)?;
    let grid = need_text(id, args, "grid")?;
    let quantize = if grid == "off" {
        None
    } else {
        let ticks = registry::GRIDS
            .iter()
            .find(|(n, _)| *n == grid)
            .map(|(_, t)| *t)
            .ok_or_else(|| model(format!("{id}: `grid` must be off or one of the grids")))?;
        Some(QuantizeSpec::grid(Tick(ticks), 100))
    };
    Ok(vec![Command::Lane(LaneCmd::SetPlayQuantize {
        seq,
        lane,
        quantize,
    })])
}

/// `lane.set_play_shift`: how far the track plays early or late, within
/// a quarter note.
pub(crate) fn set_play_shift(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = track(id, doc, args)?;
    let ticks = need_int(id, args, "ticks")?;
    if !(-PLAY_SHIFT_MAX..=PLAY_SHIFT_MAX).contains(&ticks) {
        return Err(model(format!(
            "{id}: `ticks` must be from -{PLAY_SHIFT_MAX} to {PLAY_SHIFT_MAX}"
        )));
    }
    Ok(vec![Command::Lane(LaneCmd::SetPlayShift {
        seq,
        lane,
        shift: Tick(ticks),
    })])
}
