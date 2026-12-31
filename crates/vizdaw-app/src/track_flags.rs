//! Hide Track, Show All Hidden Tracks and Lock Track: the commands on the
//! selected tracks. The session decides what a lock or a recording refuses;
//! its sentence is shown as it is.

use crate::commands::{NO_SEQUENCE, NO_TRACK, Ran, check_names, from_viz, ran};
use crate::commands::{refused, unavailable};
use crate::document::DocumentModel;
use crate::editor::GESTURE_OPEN;
use core_control::ControlError;
use core_control::registry::{self, ArgValue};
use vizdaw_ffi::{EditCommand, LaneEdit, LaneRow};

const HIDE: &str = "track.hide";
const SHOW_ALL: &str = "track.show_all_hidden";
const LOCK: &str = "track.lock";

const ALREADY_HIDDEN: &str = "The selected tracks are already hidden.";
const NONE_HIDDEN: &str = "No track is hidden.";

/// Whether `id` is one of the three.
pub fn is_command(id: &str) -> bool {
    core_control::track_flags::IDS.contains(&id)
}

/// The selected tracks of the shown sequence.
fn selected(doc: &DocumentModel) -> impl Iterator<Item = &LaneRow> {
    let picked = doc.selected_lanes();
    doc.lanes().iter().filter(move |l| picked.contains(&l.id))
}

/// Whether Lock Track unlocks: every selected track is locked.
fn unlocks(doc: &DocumentModel) -> bool {
    selected(doc).next().is_some() && selected(doc).all(|l| l.locked)
}

/// What the menu calls `track.lock` now.
pub fn lock_title(doc: &DocumentModel) -> &'static str {
    if unlocks(doc) {
        "Unlock Track"
    } else {
        registry::find(LOCK).map_or(LOCK, |c| c.title)
    }
}

/// The edit `id` makes now, or why there is nothing for it to act on.
fn edit_of(id: &str, doc: &DocumentModel) -> Result<LaneEdit, &'static str> {
    let seq = doc.selected_seq().ok_or(NO_SEQUENCE)?;
    if id == SHOW_ALL {
        let hidden = doc.lanes().iter().filter(|l| l.hidden);
        let lanes: Vec<u64> = hidden.map(|l| l.id).collect();
        return if lanes.is_empty() {
            Err(NONE_HIDDEN)
        } else {
            Ok(LaneEdit::SetHidden {
                seq,
                lanes,
                hidden: false,
            })
        };
    }
    if selected(doc).next().is_none() {
        return Err(NO_TRACK);
    }
    if id == HIDE {
        let lanes: Vec<u64> = selected(doc).filter(|l| !l.hidden).map(|l| l.id).collect();
        return if lanes.is_empty() {
            Err(ALREADY_HIDDEN)
        } else {
            Ok(LaneEdit::SetHidden {
                seq,
                lanes,
                hidden: true,
            })
        };
    }
    let locked = !unlocks(doc);
    let lanes = selected(doc).filter(|l| l.locked != locked);
    Ok(LaneEdit::SetLocked {
        seq,
        lanes: lanes.map(|l| l.id).collect(),
        locked,
    })
}

/// Whether `id` has something to act on.
pub fn enabled(id: &str, doc: &DocumentModel) -> bool {
    !doc.gesture_open() && edit_of(id, doc).is_ok()
}

/// Runs `id` on the selected tracks: one undo step.
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    if doc.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    let edit = edit_of(id, doc).map_err(unavailable)?;
    let cmd = EditCommand::Lane { edit };
    let result = match registry::find(SHOW_ALL).filter(|c| c.id == id) {
        // Its step has the command's name; the others' name their edits.
        Some(c) => doc.session().edit_all(c.title, vec![cmd]),
        None => doc.session().edit(cmd),
    };
    doc.apply_result(result).map_err(|e| from_viz(&e))?;
    Ok(ran(doc))
}

/// [`run`] from the menu or a key: a refusal shows in the status line too.
pub fn perform_from_menu(id: &str, doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    run(id, &[], doc).map_err(|e| refused(doc, e))
}
