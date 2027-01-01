//! Copies of a song to work something out on: the song's locks do not hold
//! there.

use core_model::command::{Command, LaneCmd, apply};
use core_model::document::Document;
use core_model::error::Result;
use core_model::ids::{LaneId, SeqId};

/// The command that locks or unlocks the tracks `lanes` of `seq`.
pub(crate) fn set_locked(seq: SeqId, lanes: Vec<LaneId>, locked: bool) -> Command {
    Command::Lane(LaneCmd::SetLocked { seq, lanes, locked })
}

/// The locked tracks of `seq`.
pub(crate) fn locked_lanes(doc: &Document, seq: SeqId) -> Result<Vec<LaneId>> {
    let lanes = doc.sequence(seq)?.lanes.iter();
    Ok(lanes.filter(|l| l.locked).map(|l| l.id).collect())
}

/// A copy of `doc` with no track of `seq` locked. Never for a document that
/// becomes the song.
pub(crate) fn unlocked(doc: &Document, seq: SeqId) -> Result<Document> {
    let lanes = locked_lanes(doc, seq)?;
    if lanes.is_empty() {
        return Ok(doc.clone());
    }
    Ok(apply(doc, &set_locked(seq, lanes, false))?.doc)
}
