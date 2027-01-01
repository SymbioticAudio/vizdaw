//! Commands whose model edit is the translator table's (gap slice spec
//! §5.2, §12 C2): the core builds them as Co-Producer's preview builds
//! them (`Session::run_translated`), so what the composer says yes to is
//! what runs. [`IDS`] are the new commands that have no other handler;
//! an existing handler's explicit-target form (every parameter of its
//! `core_control::co_producer::TARGETS` row given) calls [`explicit`] for
//! its model edit and keeps its menu path otherwise.

use core_control::ControlError;
use core_control::registry::ArgValue;
use vizdaw_ffi::VizError;

use crate::commands::{Ran, check_names, from_viz, ran, wait_refusal};
use crate::document::DocumentModel;
use crate::mixer::commands::{control_args, thrown};

/// The new commands `run` handles (each later task of the slice appends
/// its own).
pub const IDS: &[&str] = &[
    "track.set_flags",
    "mixer.rename_strip",
    "lane.set_destination",
    "lane.set_play_quantize",
    "lane.set_play_shift",
    "region.set_gain",
    "region.rename",
    "region.move",
    "region.copy",
    "region.trim",
    "region.split",
    "region.delete",
    "region.set_fades",
    "region.mute",
    "region.create",
    "region.loop",
    "region.join",
    "midi.write_notes",
    "midi.delete_notes",
    "midi.move_notes",
    "midi.set_notes",
    "midi.write_controller",
    "lane.set_fx_acts_on",
    "sequence.rename",
    "sequence.delete",
    "sequence.set_comment",
    "sequence.set_key_slot",
    "drum.rename_row",
    "drum.set_row_note",
    "sequence.set_reference",
    "sequence.make_private_copy",
    "sequence.flatten",
    "sequence.re_point",
    "media.remove",
    "file.set_song_info",
    "transport.set_click",
    "pattern.create",
    "pattern.set_steps",
    "pattern.set_row",
    "pattern.add_row",
    "pattern.remove_row",
    "pattern.row_up",
    "pattern.row_down",
    "pattern.spread",
    "pattern.turn",
    "pattern.set_swing",
    "pattern.to_notes",
    "pattern.from_notes",
];

/// Runs `id` with the channel's `args` as one undo step through the
/// table: a parameter it does not take is refused, an open drag or a
/// recording refuses first ([`wait_refusal`]), and the core's refusal is
/// the answer.
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    run_failing(id, args, doc, &from_viz)
}

/// [`run`] with the core's refusal worded by `fail`.
fn run_failing(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
    fail: &dyn Fn(&VizError) -> ControlError,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    if let Some(e) = wait_refusal(doc) {
        return Err(e);
    }
    let result = doc
        .session()
        .run_translated(id.to_owned(), control_args(args));
    doc.apply_result(result).map_err(|e| fail(&e))?;
    // The media pool's rows are read once per media version.
    if id.starts_with("media.") {
        doc.refresh_selection();
        doc.media_version += 1;
    }
    Ok(ran(doc))
}

/// [`run`] for an existing handler's explicit-target form: its model
/// edit, after the handler's own checks.
pub fn explicit(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    run(id, args, doc)
}

/// [`explicit`] for a handler whose own refusals are worded "<title>:
/// <the core's words>" (`thrown`), as its menu path words them.
pub fn explicit_titled(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
    title: &str,
) -> Result<Ran, ControlError> {
    run_failing(id, args, doc, &|e| thrown(e, title))
}

/// Whether `args` give every parameter of `id`'s
/// `core_control::co_producer::TARGETS` row (false for an id without
/// one): the handler's model edit is then [`explicit`].
pub fn names_targets(id: &str, args: &[(String, ArgValue)]) -> bool {
    core_control::co_producer::TARGETS
        .iter()
        .find(|t| t.id == id)
        .is_some_and(|t| t.params.iter().all(|p| args.iter().any(|(n, _)| n == p)))
}
