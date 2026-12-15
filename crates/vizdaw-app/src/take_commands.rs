//! The Takes menu's commands (slice 10h Task 1; Swift
//! `M/TakeCommands.swift` and `E/TakesMenu.swift`, plan 5c-2 takes
//! Rulings 5 and 6): choose which take plays, rename a take and delete
//! one. One implementation for the menus and the control channel; every
//! refusal is made here, before any edit, and none opens a dialog.
//!
//! Every entry reads the track's takes at the call (`take_track`), so a
//! menu built before an Undo never acts on a take that is gone.

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use core_model::lane::valid_name;
use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::snapshot::LaneRow;

use crate::commands::{Ran, check_names, from_viz, number, ran, track_target, wait_refusal};
use crate::document::DocumentModel;

pub const CHOOSE: &str = "track.choose_take";
pub const RENAME: &str = "track.rename_take";
pub const DELETE: &str = "track.delete_take";

/// The take commands (`M/TakeCommands.swift:11-14`).
pub const TAKE_COMMANDS: &[&str] = &[CHOOSE, RENAME, DELETE];

/// The core's refusal for the only take, in the app's words
/// (`M/TakeCommands.swift:17`).
pub const ONLY_TAKE: &str = "A track keeps at least one take.";
/// A blank name, or one holding a control or zero-width character
/// (`M/TakeCommands.swift:21`; Ruling 4).
pub const BAD_NAME: &str = "A take name cannot be empty or hold control characters.";
/// The core refused with no words (`M/TakeCommands.swift:119`).
const NOT_CHANGED: &str = "The take was not changed.";

/// "There is no take `take` on this track." (`M/TakeCommands.swift:24`).
pub fn no_take(take: u64) -> String {
    format!("There is no take {take} on this track.")
}

/// "There is no track `lane` in this sequence."
fn no_track(lane: u64) -> ControlError {
    ControlError::new(
        ErrorCode::Failed,
        format!("There is no track {lane} in this sequence."),
    )
}

/// Track `lane` of sequence `seq`, as the menus show it, read now: the
/// model's rows for the shown sequence, the session's for another
/// (`M/TakeCommands.swift:126-129`). `None` when there is none.
pub fn take_track(doc: &DocumentModel, seq: u64, lane: u64) -> Option<LaneRow> {
    if Some(seq) == doc.selected_seq() {
        return doc.lanes().iter().find(|l| l.id == lane).cloned();
    }
    doc.session()
        .lanes(seq)
        .ok()?
        .into_iter()
        .find(|l| l.id == lane)
}

/// Why `id` cannot act on take `take` of track `row`; `None` when it can
/// (`M/TakeCommands.swift:35-39`).
fn refusal(id: &str, take: u64, row: &LaneRow) -> Option<ControlError> {
    if !row.takes.iter().any(|t| t.id == take) {
        return Some(ControlError::new(ErrorCode::UnknownId, no_take(take)));
    }
    (id == DELETE && row.takes.len() < 2).then(|| ControlError::new(ErrorCode::Failed, ONLY_TAKE))
}

// ---- The menu's entries ----

/// Plays take `take` of track `lane` (one undo step "Set Active Take").
pub fn choose(
    doc: &mut DocumentModel,
    seq: u64,
    lane: u64,
    take: u64,
) -> Result<Ran, ControlError> {
    from_menu(CHOOSE, doc, seq, lane, take, None)
}

/// Renames take `take` of track `lane` to `name` (trimmed; one undo step
/// "Rename Take").
pub fn rename(
    doc: &mut DocumentModel,
    seq: u64,
    lane: u64,
    take: u64,
    name: &str,
) -> Result<Ran, ControlError> {
    from_menu(RENAME, doc, seq, lane, take, Some(name))
}

/// Deletes take `take` of track `lane` (one undo step "Delete Take").
pub fn delete(
    doc: &mut DocumentModel,
    seq: u64,
    lane: u64,
    take: u64,
) -> Result<Ran, ControlError> {
    from_menu(DELETE, doc, seq, lane, take, None)
}

/// A menu entry: every refusal, then the edit; a refusal shows in the
/// status line (`M/TakeCommands.swift:85-106`).
fn from_menu(
    id: &str,
    doc: &mut DocumentModel,
    seq: u64,
    lane: u64,
    take: u64,
    name: Option<&str>,
) -> Result<Ran, ControlError> {
    let checked = (|| {
        let row = take_track(doc, seq, lane).ok_or_else(|| no_track(lane))?;
        if let Some(e) = refusal(id, take, &row) {
            return Err(e);
        }
        let name = match name {
            None => None,
            Some(n) => Some(
                valid_name(n)
                    .ok_or_else(|| ControlError::new(ErrorCode::Failed, BAD_NAME))?
                    .to_owned(),
            ),
        };
        execute(id, doc, seq, lane, take, name)
    })();
    checked.inspect_err(|e| doc.set_status(Some(e.message.clone())))
}

/// The edit itself, after the refusals: an open drag or a recording
/// waits; the core's Busy stays `busy` (`M/TakeCommands.swift:110-122`).
fn execute(
    id: &str,
    doc: &mut DocumentModel,
    seq: u64,
    lane: u64,
    take: u64,
    name: Option<String>,
) -> Result<Ran, ControlError> {
    if let Some(e) = wait_refusal(doc) {
        return Err(e);
    }
    let edit = match id {
        CHOOSE => LaneEdit::SetActiveTake { seq, lane, take },
        RENAME => LaneEdit::RenameTake {
            seq,
            lane,
            take,
            name: name.unwrap_or_default(),
        },
        _ => LaneEdit::RemoveTake { seq, lane, take },
    };
    let result = doc.session().edit(EditCommand::Lane { edit });
    doc.apply_result(result).map_err(|e| {
        let mut e = from_viz(&e);
        if e.message.is_empty() {
            e.message = NOT_CHANGED.into();
        }
        e
    })?;
    Ok(ran(doc))
}

// ---- The control channel ----

/// The channel's entry (`M/TakeCommands.swift:137-164`): `seq` and `lane`
/// default as `track.rename`'s do, `take` is required, and
/// `track.rename_take` needs `name`, which must keep
/// [`valid_name`]'s rule (Ruling 4; the trimmed name is sent). The
/// answer's `status` is the take's name: the chosen one's, the new name,
/// or the deleted one's.
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    if !TAKE_COMMANDS.contains(&id) {
        return Err(ControlError::new(
            ErrorCode::UnknownId,
            format!("There is no command {id}."),
        ));
    }
    check_names(id, args)?;
    let seq_arg = number(id, args, "seq")?;
    let lane_arg = number(id, args, "lane")?;
    let Some(take) = number(id, args, "take")? else {
        return Err(ControlError::params(id, "missing `take`"));
    };
    let name = if id == RENAME {
        let Some((_, ArgValue::Text(n))) = args.iter().find(|(n, _)| n == "name") else {
            return Err(ControlError::params(id, "`name` is text"));
        };
        let Some(n) = valid_name(n) else {
            return Err(ControlError::params(id, BAD_NAME));
        };
        Some(n.to_owned())
    } else {
        None
    };
    let (seq, row) = track_target(doc, seq_arg, lane_arg)?;
    if let Some(e) = refusal(id, take, &row) {
        return Err(e);
    }
    let before = row
        .takes
        .iter()
        .find(|t| t.id == take)
        .map(|t| t.name.clone())
        .unwrap_or_default();
    let answer = name.clone().unwrap_or(before);
    // The explicit form (`seq`, `lane` and `take` given) builds through
    // the translator table, as Co-Producer's preview does.
    let ran = if crate::translated_commands::names_targets(id, args) {
        crate::translated_commands::explicit(id, args, doc)?
    } else {
        execute(id, doc, seq, row.id, take, name)?
    };
    Ok(Ran {
        status: Some(answer),
        ..ran
    })
}

// ---- The Takes menu ----

/// "Takes ▸" as data the UI draws (`E/TakesMenu.swift:12-41`): one item
/// per take, in order, the playing one checked; then Rename… and Delete
/// for the playing take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakesMenu {
    /// Each take's ID, name and whether it plays.
    pub takes: Vec<(u64, String, bool)>,
    /// The playing take's ID and name, when a row matches it.
    pub playing: Option<(u64, String)>,
    /// "Rename “<name>”…".
    pub rename_title: String,
    /// "Delete “<name>”".
    pub delete_title: String,
    /// Rename… needs a playing take.
    pub rename_enabled: bool,
    /// Delete needs a playing take and another take to keep.
    pub delete_enabled: bool,
}

/// The Takes menu of track `lane`, from the row the model holds. The
/// titles name the playing take, or `lane.active_take` when no row
/// matches (`E/TakesMenu.swift:25-28`).
pub fn takes_menu(lane: &LaneRow) -> TakesMenu {
    let takes = lane
        .takes
        .iter()
        .map(|t| (t.id, t.name.clone(), t.id == lane.active_take_id))
        .collect();
    let playing = lane
        .takes
        .iter()
        .find(|t| t.id == lane.active_take_id)
        .map(|t| (t.id, t.name.clone()));
    let name = playing
        .as_ref()
        .map_or(lane.active_take.as_str(), |(_, n)| n.as_str());
    TakesMenu {
        rename_title: format!("Rename \u{201C}{name}\u{201D}\u{2026}"),
        delete_title: format!("Delete \u{201C}{name}\u{201D}"),
        rename_enabled: playing.is_some(),
        delete_enabled: playing.is_some() && lane.takes.len() > 1,
        takes,
        playing,
    }
}
