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

/// The tracks `lanes` of the shown sequence, in order.
fn rows<'a>(doc: &'a DocumentModel, lanes: &'a [u64]) -> impl Iterator<Item = &'a LaneRow> {
    doc.lanes().iter().filter(|l| lanes.contains(&l.id))
}

/// Whether Lock Track on `lanes` unlocks: every one of them is locked.
fn unlocks(doc: &DocumentModel, lanes: &[u64]) -> bool {
    rows(doc, lanes).next().is_some() && rows(doc, lanes).all(|l| l.locked)
}

/// What the menu calls `track.lock` now.
pub fn lock_title(doc: &DocumentModel) -> &'static str {
    lock_title_on(doc, &doc.selected_lanes())
}

/// What a menu calls `track.lock` on `lanes` of the shown sequence.
pub fn lock_title_on(doc: &DocumentModel, lanes: &[u64]) -> &'static str {
    if unlocks(doc, lanes) {
        "Unlock Track"
    } else {
        registry::find(LOCK).map_or(LOCK, |c| c.title)
    }
}

/// Whether a track header offers hiding and locking: once the app does,
/// and in a song that came with a hidden or locked track, so that it can
/// be shown or unlocked.
pub fn offered_in(doc: &DocumentModel) -> bool {
    core_control::track_flags::OFFERED || doc.lanes().iter().any(|l| l.hidden || l.locked)
}

/// The tracks a header menu's Hide Track and Lock Track act on: the
/// selected ones in sight when track `lane` is one of them, else `lane`.
pub fn targets(doc: &DocumentModel, lane: u64) -> Vec<u64> {
    let mut picked = doc.selected_lanes();
    picked.retain(|id| doc.visible_lanes().any(|l| l.id == *id));
    if picked.contains(&lane) {
        picked
    } else {
        vec![lane]
    }
}

/// What an edit of the locked track `name` says.
pub fn locked_text(name: &str) -> String {
    format!("{name} is locked. Nothing was changed.")
}

/// The edit `id` makes now on `lanes`, or why there is nothing for it to
/// act on.
fn edit_of(id: &str, lanes: &[u64], doc: &DocumentModel) -> Result<LaneEdit, &'static str> {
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
    if rows(doc, lanes).next().is_none() {
        return Err(NO_TRACK);
    }
    if id == HIDE {
        let shown = rows(doc, lanes).filter(|l| !l.hidden);
        let lanes: Vec<u64> = shown.map(|l| l.id).collect();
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
    let locked = !unlocks(doc, lanes);
    let changed = rows(doc, lanes).filter(|l| l.locked != locked);
    Ok(LaneEdit::SetLocked {
        seq,
        lanes: changed.map(|l| l.id).collect(),
        locked,
    })
}

/// Whether `id` has something to act on.
pub fn enabled(id: &str, doc: &DocumentModel) -> bool {
    !doc.gesture_open() && edit_of(id, &doc.selected_lanes(), doc).is_ok()
}

/// Runs `id` on the selected tracks: one undo step.
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    let lanes = doc.selected_lanes();
    run_on(id, &lanes, doc)
}

fn run_on(id: &str, lanes: &[u64], doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    if doc.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    let edit = edit_of(id, lanes, doc).map_err(unavailable)?;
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

/// `id` on `lanes` of the shown sequence, whatever is selected (a track
/// header's menu); a refusal shows in the status line too.
pub fn perform_on(id: &str, lanes: &[u64], doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    run_on(id, lanes, doc).map_err(|e| refused(doc, e))
}

/// Shows hidden track `lane` of `seq` again: one undo step. A refusal is
/// the status line.
pub fn show(seq: u64, lane: u64, doc: &mut DocumentModel) {
    doc.edit(EditCommand::Lane {
        edit: LaneEdit::SetHidden {
            seq,
            lanes: vec![lane],
            hidden: false,
        },
    });
}

impl DocumentModel {
    /// Whether one of `lanes` (sequence, track) is locked, asked when a
    /// press would begin an edit there: the status line then says so, once,
    /// and nothing moves under the pointer first. The core is what refuses
    /// the edit; rows of an older version (a busy core) leave it to that.
    pub(crate) fn refuse_locked(&mut self, lanes: &[(u64, u64)]) -> bool {
        let name = lanes.iter().find_map(|&(seq, lane)| {
            let read = self.lane_rows_read(seq);
            let row = read.rows.iter().find(|l| l.id == lane && l.locked);
            row.filter(|_| read.fresh).map(|l| l.name.clone())
        });
        let Some(name) = name else {
            return false;
        };
        self.say(locked_text(&name));
        true
    }

    /// Whether track `lane` of `seq` is known to be locked now.
    pub(crate) fn lane_locked(&self, seq: u64, lane: u64) -> bool {
        let read = self.lane_rows_read(seq);
        read.fresh && read.rows.iter().any(|l| l.id == lane && l.locked)
    }
}
