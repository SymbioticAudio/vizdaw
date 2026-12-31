//! The preset commands from their beginning to their end (own presets):
//! `mixer.load_preset`, `mixer.save_preset`, `mixer.rename_preset` and
//! `mixer.delete_preset`. A file may take seconds, so each has a beginning
//! here ([`begin`], or for a row of the plug-in window's menu [`load`],
//! [`save`], [`rename`] and [`delete`]), its [`PresetWork::run`] on the
//! background executor, and [`finish`] here again.
//!
//! [`crate::commands::run`] does all three at once: for Co-Producer, whose
//! plan is one stretch on the main thread, and for a factory preset, which
//! has no file.

use core_control::registry::{self, ArgValue};
use core_control::{ControlError, ErrorCode};
use vizdaw_ffi::{PresetDone, PresetFrom, PresetWork, VizError};

use crate::commands::{Ran, check_names, from_viz, ran};
use crate::document::DocumentModel;
use crate::editor::GESTURE_OPEN;

pub const LOAD: &str = "mixer.load_preset";
pub const SAVE: &str = "mixer.save_preset";
pub const RENAME: &str = "mixer.rename_preset";
pub const DELETE: &str = "mixer.delete_preset";

/// The preset commands.
pub const IDS: [&str; 4] = [LOAD, SAVE, RENAME, DELETE];

/// Begins command `id`, which finds the preset by its name.
pub fn begin(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &DocumentModel,
) -> Result<PresetWork, ControlError> {
    check_names(id, args)?;
    start(id, doc, || doc.session().preset_command(id, args))
}

/// [`LOAD`] for a row of the menu: `mark` tells two of one name apart.
pub fn load(
    doc: &DocumentModel,
    slot: u64,
    name: &str,
    from: PresetFrom,
    mark: Option<String>,
) -> Result<PresetWork, ControlError> {
    start(LOAD, doc, || {
        doc.session()
            .preset_load(slot, name.to_owned(), Some(from), mark)
    })
}

/// [`SAVE`]: `replace` is the mark of the preset the user said yes to
/// replacing.
pub fn save(
    doc: &DocumentModel,
    slot: u64,
    name: &str,
    replace: Option<String>,
) -> Result<PresetWork, ControlError> {
    start(SAVE, doc, || {
        doc.session().preset_save(slot, name.to_owned(), replace)
    })
}

/// [`RENAME`] for the row with `mark`.
pub fn rename(
    doc: &DocumentModel,
    slot: u64,
    name: &str,
    to: &str,
    mark: String,
) -> Result<PresetWork, ControlError> {
    start(RENAME, doc, || {
        doc.session()
            .preset_rename(slot, name.to_owned(), to.to_owned(), mark)
    })
}

/// [`DELETE`] for the row with `mark`.
pub fn delete(
    doc: &DocumentModel,
    slot: u64,
    name: &str,
    mark: String,
) -> Result<PresetWork, ControlError> {
    start(DELETE, doc, || {
        doc.session().preset_delete(slot, name.to_owned(), mark)
    })
}

fn start(
    id: &str,
    doc: &DocumentModel,
    work: impl FnOnce() -> Result<PresetWork, VizError>,
) -> Result<PresetWork, ControlError> {
    core_fsafe::app_log!("command {id}");
    if doc.gesture_open() {
        return Err(ControlError::new(ErrorCode::Unavailable, GESTURE_OPEN));
    }
    work().map_err(|e| logged(id, from_viz(&e)))
}

/// Takes what the work of command `id` came to into the song. The error is
/// the sentence for the user.
pub fn finish(id: &str, done: PresetDone, doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    let result = doc.session().preset_finish(done);
    doc.apply_result(result)
        .map_err(|e| logged(id, from_viz(&e)))?;
    doc.set_status(registry::find(id).map(|c| c.title.to_owned()));
    Ok(ran(doc))
}

fn logged(id: &str, e: ControlError) -> ControlError {
    core_fsafe::app_log!("command {id}: {}", e.message);
    e
}
