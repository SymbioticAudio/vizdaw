//! Co-Producer's command rules in the app (slice 10l Task 3; Swift
//! `M/CoProducerCommands.swift`): the ids and words the channel uses, what
//! Co-Producer may not run, what changes the composer's work, the stamp of
//! a saved copy, and the three settings of the developer channel.
//!
//! The registry's lists are core-control's (one source): this version's
//! refusals are its `REFUSED_IN_26` through `effective_class`, and the
//! chores, mixer edits, group and VCA commands, fixes and `automation.write`
//! are the commands its registry classes Change or Remove.

use std::time::Duration;

use core_control::co_producer::{effective_class, output};
use core_control::registry::{self, ArgValue, Class};
use core_control::{ControlError, ErrorCode};
use vizdaw_ffi::{JobKindRow, JobRow, VizError};

use super::CoProducer;
use crate::alerts::error_message;
use crate::commands::Ran;
use crate::interchange_commands::merge_date;
use crate::prefs::Prefs;

/// Settings › Co-Producer's switch (`:15`).
pub const SETTING: &str = "settings.co_producer";
/// Opens a Co-Producer copy (`:16`).
pub const OPEN_COPY: &str = "file.open_copy";
/// Settings › Co-Producer › Count where my time goes (`:18`).
pub const METRICS_SETTING: &str = "settings.co_producer_metrics";
/// Delete All Time Records (`:20`).
pub const DELETE_TIME_RECORDS: &str = "settings.delete_time_records";
/// The e2e's answer to the sheet, test hooks only (`:657`).
pub const ANSWER_HOOK: &str = "settings.co_producer_answer";
/// A `window` that names no document (`:22-23`).
pub const NO_WINDOW: &str = "No such VizDAW window (see state.get windows).";
/// The line of a planned command after one that failed (`:25`).
pub const NOT_RUN: &str = "not run (an earlier command failed)";
/// A nested run loop inside a plug-in call could deliver the composer's
/// events while Co-Producer acts (`:41`).
pub const HOST_BUSY: &str = "a plugin call is running on the main thread; try again";
/// A call that needs a document, with none open (`:516`).
pub const NO_DOCUMENT: &str = "No document is open.";
/// A request the app does not take (`:179`).
pub const CANNOT_CALL: &str = "Co-Producer cannot make that call.";
/// The answer to a starter while another is being made (`:528`).
pub const STARTER_BUSY: &str = "A starter project is being made.";
/// The spec is not a JSON object with a title (`:547`).
pub const STARTER_NOT_OBJECT: &str = "The starter project is not a JSON object with a title.";
/// File › New made no song (`:557`).
pub const NO_NEW_SONG: &str = "No new song was made.";
/// The new song closed before its window was up (`:589`).
pub const NEW_SONG_CLOSED: &str = "the new song closed";
/// The new song's window never came (`:600`).
pub const NEW_SONG_NO_WINDOW: &str = "the new song's window did not appear within 30 s";
/// How long a starter waits for its new song's window (`:530`).
pub const STARTER_WINDOW_WAIT: Duration = Duration::from_secs(30);

fn spec(id: &str) -> Option<&'static registry::CommandSpec> {
    registry::find(id)
}

/// Whether Co-Producer may not run `id` with `args` at all in this version
/// (release gate B2): a MIDI import, a track duplicate, or an audio import
/// onto a track (`lane`), whose region would play over what is there
/// (`:251-260`).
pub fn refused_in_26(id: &str, args: &[(String, ArgValue)]) -> bool {
    spec(id).is_some_and(|s| effective_class(s, args) == Class::Refused)
}

/// Whether `id` with `args` changes or removes the composer's work, so
/// runs only through `co_producer.apply` after its take (`:236-276`): the
/// chores, the mixer edits, a new bus fed from a `strip`, the group and
/// VCA commands (a new group or VCA only with `strips`), `automation.write`
/// and the release-fixes changes. A new plug-in instrument track only adds.
pub fn changes_work(id: &str, args: &[(String, ArgValue)]) -> bool {
    spec(id).is_some_and(|s| matches!(effective_class(s, args), Class::Change | Class::Remove))
}

/// The file outward command `id` writes: its `path`, unless it is a dry
/// run, which writes nothing (`:231-234,280-283`).
pub fn outward_path(id: &str, args: &[(String, ArgValue)]) -> Option<String> {
    output(id, args)?;
    if args
        .iter()
        .any(|(n, v)| n == "dry_run" && *v == ArgValue::Flag(true))
    {
        return None;
    }
    args.iter().find_map(|(n, v)| match v {
        ArgValue::Text(t) if n == "path" => Some(t.clone()),
        _ => None,
    })
}

/// "yyyy-MM-dd HH-mm" in the zone `offset` seconds east of UTC: the saved
/// copy's stamp for the instant `unix_secs` (`:456-463`).
pub fn stamp(unix_secs: i64, offset: i64) -> String {
    let local = unix_secs + offset;
    let of_day = local.rem_euclid(86_400);
    format!(
        "{} {:02}-{:02}",
        merge_date(unix_secs, offset),
        of_day / 3_600,
        of_day % 3_600 / 60
    )
}

/// The spec's title, trimmed; `None` when the text is not a JSON object
/// with a text title (`:606-613`).
pub fn starter_title(spec: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(spec).ok()?;
    let title = value.as_object()?.get("title")?.as_str()?.trim();
    (!title.is_empty()).then(|| title.to_owned())
}

/// A Co-Producer failure: a busy core stays `busy` with its message;
/// anything else is `failed` in the session's words (`:511-514`).
pub fn failure(e: &VizError) -> ControlError {
    let code = if matches!(e, VizError::Busy { .. }) {
        ErrorCode::Busy
    } else {
        ErrorCode::Failed
    };
    ControlError::new(code, error_message(e))
}

/// The files job `job` wrote, each once: a bounce's files (`bounce_files`,
/// from its result), else an export's `written` (`:313-317`).
pub fn written(job: &JobRow, bounce_files: Option<Vec<String>>) -> Vec<String> {
    let all = if job.kind == JobKindRow::Bounce {
        bounce_files.unwrap_or_default()
    } else {
        job.written.clone()
    };
    let mut seen = std::collections::HashSet::new();
    all.into_iter().filter(|p| seen.insert(p.clone())).collect()
}

fn nothing(did_turn_off: bool) -> Ran {
    Ran {
        undo: None,
        status: None,
        focus: None,
        open_mixer_window: false,
        open_modify_panel: false,
        open_editor_window: None,
        job: None,
        open_media_pool: false,
        open_notes: None,
        did_turn_off,
    }
}

fn on_flag(id: &str, args: &[(String, ArgValue)]) -> Result<bool, ControlError> {
    match args.iter().find(|(n, _)| n == "on") {
        Some((_, ArgValue::Flag(on))) => Ok(*on),
        _ => Err(ControlError::params(id, "`on` is true or false")),
    }
}

/// The three settings of the developer channel (`:467-494`). `None` for
/// any other id. A `Ran` with `did_turn_off` set tells the caller the
/// switch went off, so every request ends (Task 6's `tidy(all)`).
pub fn run_app_wide(
    id: &str,
    args: &[(String, ArgValue)],
    co: &mut CoProducer,
    prefs: &mut Prefs,
) -> Option<Result<Ran, ControlError>> {
    Some(match id {
        SETTING => on_flag(id, args).and_then(|want| {
            let off = co.settings.set_on(want, prefs);
            if want && !co.settings.on() {
                return Err(ControlError::new(
                    ErrorCode::Failed,
                    co.settings
                        .problem()
                        .unwrap_or("Co-Producer could not start."),
                ));
            }
            Ok(nothing(off))
        }),
        METRICS_SETTING => on_flag(id, args).and_then(|want| {
            co.metrics.set_on(want, prefs);
            if want && !co.metrics.on() {
                return Err(ControlError::new(
                    ErrorCode::Failed,
                    co.metrics
                        .problem()
                        .unwrap_or("Time counting could not start."),
                ));
            }
            Ok(nothing(false))
        }),
        // Programmatic calls open nothing: no alert asks first.
        DELETE_TIME_RECORDS => {
            if co.metrics.delete_all() {
                Ok(nothing(false))
            } else {
                Err(ControlError::new(
                    ErrorCode::Failed,
                    co.metrics
                        .problem()
                        .unwrap_or("The time records could not be deleted."),
                ))
            }
        }
        _ => return None,
    })
}
