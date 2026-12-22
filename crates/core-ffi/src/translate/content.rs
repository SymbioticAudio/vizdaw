//! The drum rows and takes of the gap slice (Task 12: cluster A, M8 and
//! M10's row rename): a drum track's rows added, renamed, split to a track
//! of their own and removed, and a track's takes chosen, renamed and
//! deleted. Each checks its targets against the song, so a hostile
//! argument is a `Model` error naming it, never a panic.

use super::args::{model, need_id, need_text, opt_int, opt_text, track};
use crate::error::VizError;
use crate::mixer_chores::PluginLookup;
use core_control::registry::ArgValue;
use core_model::command::{Command, DrumCmd, LaneCmd};
use core_model::document::Document;
use core_model::ids::{DrumRowId, LaneId, SeqId, TakeId};
use core_model::lane::{Lane, valid_name};

/// The refusal of a row edit on a track that is not a drum track.
pub const NOT_DRUM: &str = "`lane` is not a drum track";

/// The refusal of deleting a track's only take.
pub const ONLY_TAKE: &str = "`take` is the track's only take, which a track keeps";

fn drum_track(doc: &Document, seq: SeqId, lane: LaneId) -> Result<&Lane, VizError> {
    let l = doc.lane(seq, lane)?;
    if l.drum.is_none() {
        return Err(model(format!("drum row: {NOT_DRUM}")));
    }
    Ok(l)
}

/// The row `row` of the drum track `seq`, `lane` the args name.
fn row_of(
    id: &str,
    doc: &Document,
    args: &[(String, ArgValue)],
) -> Result<(SeqId, LaneId, DrumRowId), VizError> {
    let (seq, lane) = track(id, doc, args)?;
    let l = drum_track(doc, seq, lane).map_err(|_| model(format!("{id}: {NOT_DRUM}")))?;
    let row = DrumRowId(need_id(id, args, "row")?);
    let known = l
        .drum
        .iter()
        .flat_map(|d| d.rows.iter())
        .any(|r| r.id == row);
    if !known {
        return Err(model(format!("{id}: `row` names no row of that track")));
    }
    Ok((seq, lane, row))
}

/// A row's or take's name, by the track rename rule.
fn row_name(id: &str, name: &str) -> Result<String, VizError> {
    valid_name(name).map(str::to_owned).ok_or_else(|| {
        model(format!(
            "{id}: `name` cannot be empty or hold control or zero-width characters"
        ))
    })
}

/// `drum.add_row`: a row for `pitch` (default: the next free kit note) on
/// a drum track, named `name` (default: the note's drum name).
pub(crate) fn add_row(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = track(id, doc, args)?;
    let l = drum_track(doc, seq, lane).map_err(|_| model(format!("{id}: {NOT_DRUM}")))?;
    let used: Vec<u8> = l
        .drum
        .iter()
        .flat_map(|d| d.rows.iter().map(|r| r.note))
        .collect();
    let note = match opt_int(id, args, "pitch")? {
        Some(p) => {
            let p = u8::try_from(p)
                .ok()
                .filter(|p| *p <= 127)
                .ok_or_else(|| model(format!("{id}: `pitch` must be from 0 to 127")))?;
            if l.drum
                .iter()
                .flat_map(|d| d.rows.iter())
                .any(|r| r.matches(p, None))
            {
                return Err(model(format!("{id}: `pitch` already has a row")));
            }
            p
        }
        None => {
            core_editor::drum::next_row(&used)
                .ok_or_else(|| model(format!("{id}: every note already has a row")))?
                .0
        }
    };
    let name = match opt_text(id, args, "name")? {
        Some(n) => row_name(id, n)?,
        None => core_editor::drum::row_name(note),
    };
    Ok(vec![Command::Drum(DrumCmd::AddRow {
        seq,
        lane,
        name,
        note,
        dest: None,
    })])
}

/// `drum.rename_row`.
pub(crate) fn rename_row(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane, row) = row_of(id, doc, args)?;
    let name = row_name(id, need_text(id, args, "name")?)?;
    Ok(vec![Command::Drum(DrumCmd::RenameRow {
        seq,
        lane,
        row,
        name,
    })])
}

/// `drum.set_row_note`.
pub(crate) fn set_row_note(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane, row) = row_of(id, doc, args)?;
    let note = opt_int(id, args, "pitch")?
        .and_then(|p| u8::try_from(p).ok())
        .filter(|p| *p <= 127)
        .ok_or_else(|| model(format!("{id}: `pitch` must be from 0 to 127")))?;
    let l = drum_track(doc, seq, lane).map_err(|_| model(format!("{id}: {NOT_DRUM}")))?;
    let rows = || l.drum.iter().flat_map(|d| d.rows.iter());
    let old = rows()
        .find(|r| r.id == row)
        .ok_or_else(|| model(format!("{id}: `row` names no row of that track")))?;
    if old.note == note {
        return Err(model(format!("{id}: the row plays that note already")));
    }
    if rows().any(|r| r.id != row && r.matches(note, old.dest)) {
        return Err(model(format!("{id}: `pitch` already has a row")));
    }
    Ok(vec![Command::Drum(DrumCmd::SetRowNote {
        seq,
        lane,
        row,
        note,
        name: core_editor::drum::followed_name(&old.name, old.note, note),
    })])
}

/// `drum.split_row` and `drum.remove_row`.
pub(crate) fn split_or_remove_row(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane, row) = row_of(id, doc, args)?;
    Ok(vec![Command::Drum(if id == "drum.split_row" {
        DrumCmd::SplitRowToLane { seq, lane, row }
    } else {
        DrumCmd::RemoveRow { seq, lane, row }
    })])
}

/// `track.choose_take`, `track.rename_take` and `track.delete_take`.
pub(crate) fn take(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = track(id, doc, args)?;
    let take = TakeId(need_id(id, args, "take")?);
    let l = doc.lane(seq, lane)?;
    if l.take(take).is_none() {
        return Err(model(format!("{id}: `take` names no take of that track")));
    }
    Ok(vec![Command::Lane(match id {
        "track.choose_take" => LaneCmd::SetActiveTake { seq, lane, take },
        "track.rename_take" => LaneCmd::RenameTake {
            seq,
            lane,
            take,
            name: row_name(id, need_text(id, args, "name")?)?,
        },
        _ => {
            if l.takes.len() < 2 {
                return Err(model(format!("{id}: {ONLY_TAKE}")));
            }
            LaneCmd::RemoveTake { seq, lane, take }
        }
    })])
}
