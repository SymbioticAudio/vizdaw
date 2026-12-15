//! Plan 8e Ruling 1's creative command, `automation.write` (slice 10l
//! Task 3; Swift `M/CreativeCommands.swift`): automation as real points,
//! run through one session call with the arguments as given (the core
//! checks them), its snapshot applied, answering its title. On the
//! Co-Producer socket it runs only through `co_producer.apply`, after its
//! take. Note writing has its own commands and goes through the change tool. Nothing here
//! opens a dialog or a sheet.

use core_control::registry::{ArgValue, CREATIVE_IDS};
use core_control::{ControlError, ErrorCode};

use crate::co_producer::commands::failure;
use crate::commands::{Ran, ran};
use crate::document::DocumentModel;
use crate::editor::GESTURE_OPEN;
use crate::mixer::commands::control_args;

/// The creative commands: the registry's `CREATIVE_IDS`.
pub const IDS: &[&str] = CREATIVE_IDS;
/// The status `automation.write` answers (`:16-20`); the others answer
/// their registry titles.
pub const TITLE: &str = "Write Automation";

/// Runs `id` (one of [`IDS`]) on `doc`: an open gesture is `unavailable`;
/// then one `run_creative`, its snapshot applied, the status
/// [`TITLE`]. A refusal is [`failure`]: `failed` in the session's words,
/// its Busy `busy` (`:25-35`).
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    if !IDS.contains(&id) {
        return Err(ControlError::new(
            ErrorCode::UnknownId,
            format!("VizDAW has no handler for {id}."),
        ));
    }
    if doc.gesture_open() {
        return Err(ControlError::new(ErrorCode::Unavailable, GESTURE_OPEN));
    }
    let result = doc
        .session()
        .run_creative(id.to_owned(), control_args(args));
    doc.apply_result(result).map_err(|e| failure(&e))?;
    let title = core_control::registry::find(id).map_or(TITLE, |s| s.title);
    doc.set_status(Some(title.into()));
    Ok(ran(doc))
}
