//! The Destination commands on the control channel (slice 10i Task 1;
//! Swift `M/SynthCommands.swift`, `M/AudioCommands.swift:116-137`):
//! `destination.set_return_latency`, `destination.edit_midi`,
//! `destination.add_midi` and `destination.set_sound`, plus the pure
//! parts of `destination.measure_return`. Measure itself blocks for up to
//! 10 s, so the channel's pump runs it off the UI thread (Task 2); only
//! its checks and its result handling live here.
//!
//! Every refusal comes before any call to the core, in Swift's order. An
//! open drag keeps every command off.

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_ffi::mixer::DestRow;
use vizdaw_ffi::synth::MeasureRow;
use vizdaw_ffi::{BuiltinSound, VizError};

use crate::alerts::error_message;
use crate::builtin_synth_window::{NOT_BUILTIN_SYNTH, is_builtin_synth, sound_title};
use crate::commands::{Ran, check_names, from_viz, ran};
use crate::document::DocumentModel;
use crate::editor::GESTURE_OPEN;

/// Set Return Latency (`M/SynthCommands.swift:34`).
pub const SET_RETURN_LATENCY: &str = "destination.set_return_latency";
/// The Built-in Synth's sound (`M/SynthCommands.swift:38`).
pub const SET_SOUND: &str = "destination.set_sound";
/// Measure (`M/SynthCommands.swift:35`); the channel pump's alone.
pub const MEASURE_RETURN: &str = "destination.measure_return";
/// New MIDI Destination (`M/AudioCommands.swift:40`).
pub const ADD_MIDI: &str = "destination.add_midi";
/// The destination editor's name, port and channel
/// (`M/SynthCommands.swift:40`).
pub const EDIT_MIDI: &str = "destination.edit_midi";

/// The destination commands. All are key-only: the menu bar has none.
pub const DESTINATION_COMMANDS: &[&str] = &[
    SET_RETURN_LATENCY,
    SET_SOUND,
    MEASURE_RETURN,
    ADD_MIDI,
    EDIT_MIDI,
];

/// The largest return latency, spec §4.5a (`M/SynthCommands.swift:56`).
pub const MAX_RETURN_LATENCY_MS: f32 = 500.;
/// The time Measure may block beyond the call's own, in ms: the core's
/// 10 s wait plus a margin (`extraTimeMs`, `M/SynthCommands.swift:89-91`).
pub const MEASURE_EXTRA_MS: u64 = 15_000;

/// `text` as milliseconds: a plain decimal number from 0 to 500 ("12.5");
/// `None` for anything else (`parseMs`, `M/SynthCommands.swift:58-68`).
pub fn parse_ms(text: &str) -> Option<f32> {
    let t = text.trim();
    if t.is_empty() || t.chars().count() > 16 || !t.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return None;
    }
    let v: f32 = t.parse().ok()?;
    (v.is_finite() && (0. ..=MAX_RETURN_LATENCY_MS).contains(&v)).then_some(v)
}

/// A name the core takes as it is: at most 255 characters and no control
/// character (`fitsCore`, `M/AudioCommands.swift:52-55`).
pub fn fits_core(t: &str) -> bool {
    t.chars().count() <= 255 && !t.chars().any(char::is_control)
}

/// The external MIDI destinations (spec §4.5a): what Track Synth plays
/// and Measure measures. A failed read is empty
/// (`M/SynthCommands.swift:72-74`).
pub fn external_destinations(doc: &DocumentModel) -> Vec<DestRow> {
    doc.session()
        .destinations()
        .unwrap_or_default()
        .into_iter()
        .filter(|d| d.external)
        .collect()
}

/// Whether `dest` names one of the external MIDI destinations; `None` when
/// the list cannot be read (the core, which checks again, then decides;
/// `M/SynthCommands.swift:79-82`).
fn is_external(dest: u64, doc: &DocumentModel) -> Option<bool> {
    let all = doc.session().destinations().ok()?;
    Some(all.iter().any(|d| d.external && d.id == dest))
}

/// `invalid_params` for a `dest` that is no external MIDI destination
/// (`M/SynthCommands.swift:129-131`).
fn not_external(id: &str, dest: u64) -> ControlError {
    ControlError::params(
        id,
        format!("destination {dest} is not an external MIDI destination"),
    )
}

fn unavailable(message: &str) -> ControlError {
    ControlError::new(ErrorCode::Unavailable, message)
}

/// A whole-number `name` from 0 (`id`, `M/SynthCommands.swift:125-127`).
fn id_arg(args: &[(String, ArgValue)], name: &str) -> Option<u64> {
    match args.iter().find(|(n, _)| n == name) {
        Some((_, ArgValue::Int(v))) => u64::try_from(*v).ok(),
        _ => None,
    }
}

fn int_arg(args: &[(String, ArgValue)], name: &str) -> Option<i64> {
    match args.iter().find(|(n, _)| n == name) {
        Some((_, ArgValue::Int(v))) => Some(*v),
        _ => None,
    }
}

fn text_arg<'a>(args: &'a [(String, ArgValue)], name: &str) -> Option<&'a str> {
    match args.iter().find(|(n, _)| n == name) {
        Some((_, ArgValue::Text(v))) => Some(v),
        _ => None,
    }
}

/// A core refusal under `title`: `busy` with its message unchanged, else
/// `failed` "title: message" (Swift's `thrown`).
fn thrown(e: &VizError, title: &str) -> ControlError {
    match e {
        VizError::Busy { message } => ControlError::new(ErrorCode::Busy, message.clone()),
        _ => ControlError::new(ErrorCode::Failed, format!("{title}: {}", error_message(e))),
    }
}

/// What a Measure that failed answers (`thrown(_, "Measure Failed")`,
/// `M/SynthCommands.swift:120-122`): the core's `Busy` is `busy` with its
/// message unchanged; anything else is `failed` "Measure Failed: " and the
/// core's words, no dialog and no alert.
pub fn measure_failure(e: &VizError) -> ControlError {
    thrown(e, "Measure Failed")
}

/// Runs `id` (one of [`DESTINATION_COMMANDS`] but Measure) on `doc`.
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    if id == MEASURE_RETURN {
        return Err(unavailable(&format!("There is no command {id}.")));
    }
    // New MIDI Destination checks its values first, as Swift does.
    if id != ADD_MIDI && doc.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    match id {
        SET_RETURN_LATENCY => run_set_return_latency(args, doc),
        EDIT_MIDI => run_edit_midi(args, doc),
        ADD_MIDI => run_add_midi(args, doc),
        SET_SOUND => run_set_sound(args, doc),
        _ => Err(unavailable(&format!("There is no command {id}."))),
    }
}

/// `destination.set_return_latency` (`M/SynthCommands.swift:153-165`).
fn run_set_return_latency(
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(SET_RETURN_LATENCY, args)?;
    let (Some(dest), Some(ms)) = (
        id_arg(args, "dest"),
        text_arg(args, "ms").and_then(parse_ms),
    ) else {
        return Err(ControlError::params(
            SET_RETURN_LATENCY,
            "`dest` names a destination and `ms` is 0 to 500 (\"12.5\")",
        ));
    };
    if is_external(dest, doc) == Some(false) {
        return Err(not_external(SET_RETURN_LATENCY, dest));
    }
    let session = doc.session().clone();
    doc.apply_result(session.set_return_latency(dest, ms))
        .map_err(|e| thrown(&e, "Set Return Latency Failed"))?;
    Ok(ran(doc))
}

/// `destination.edit_midi` (`M/SynthCommands.swift:166-186`): every key is
/// required, the channel 1 to 16 as `destination.add_midi` takes it; the
/// port goes as given.
fn run_edit_midi(
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(EDIT_MIDI, args)?;
    let name = text_arg(args, "name").unwrap_or("").trim();
    let port = text_arg(args, "port").unwrap_or("");
    let channel = int_arg(args, "channel").filter(|c| (1..=16).contains(c));
    let (Some(dest), Some(channel)) = (id_arg(args, "dest"), channel) else {
        return Err(edit_usage());
    };
    if name.is_empty() || port.trim().is_empty() || !fits_core(name) || !fits_core(port) {
        return Err(edit_usage());
    }
    if is_external(dest, doc) == Some(false) {
        return Err(not_external(EDIT_MIDI, dest));
    }
    let session = doc.session().clone();
    doc.apply_result(session.edit_midi_destination(
        dest,
        name.to_owned(),
        port.to_owned(),
        (channel - 1) as u8,
    ))
    .map_err(|e| thrown(&e, "Edit Destination Failed"))?;
    Ok(ran(doc))
}

fn edit_usage() -> ControlError {
    ControlError::params(
        EDIT_MIDI,
        "`dest` names an external MIDI destination, `name` and `port` are 1 to 255 characters, `channel` 1 to 16",
    )
}

/// `destination.add_midi` (`M/AudioCommands.swift:116-137`): `channel`
/// defaults to 1; the drag check comes after the value checks.
fn run_add_midi(args: &[(String, ArgValue)], doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    check_names(ADD_MIDI, args)?;
    let name = text_arg(args, "name").unwrap_or("").trim();
    let port = text_arg(args, "port").unwrap_or("");
    let channel = match args.iter().find(|(n, _)| n == "channel") {
        None => Some(1),
        Some((_, ArgValue::Int(c))) => Some(*c),
        Some(_) => None,
    };
    let Some(channel) = channel.filter(|c| (1..=16).contains(c)) else {
        return Err(add_usage());
    };
    if name.is_empty() || port.trim().is_empty() || !fits_core(name) || !fits_core(port) {
        return Err(add_usage());
    }
    if doc.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    let session = doc.session().clone();
    doc.apply_result(session.add_midi_destination(
        name.to_owned(),
        port.to_owned(),
        (channel - 1) as u8,
    ))
    .map_err(|e| thrown(&e, "New MIDI Destination Failed"))?;
    Ok(ran(doc))
}

fn add_usage() -> ControlError {
    ControlError::params(
        ADD_MIDI,
        "`name` and `port` are 1 to 255 characters, `channel` 1 to 16",
    )
}

/// The `sound` values `destination.set_sound` takes, in the window's order
/// (`soundNames`, `M/SynthCommands.swift:216-218`).
const SOUND_NAMES: [(&str, BuiltinSound); 5] = [
    ("piano", BuiltinSound::Piano),
    ("bass", BuiltinSound::Bass),
    ("pad", BuiltinSound::Pad),
    ("lead", BuiltinSound::Lead),
    ("drums", BuiltinSound::Drums),
];

/// `destination.set_sound` (`runSetSound`, `M/SynthCommands.swift:236-270`):
/// Built-in Synth `dest` plays `sound`; answers the sound's title
/// ("Drums"). Bad arguments are `invalid_params`, a destination that is
/// not there `unknown_id`, one that is not a Built-in Synth `failed`, all
/// before any call.
fn run_set_sound(
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    let id = SET_SOUND;
    let bad = |why: String| ControlError::params(id, why);
    let names = ["dest", "sound"];
    if let Some((other, _)) = args.iter().find(|(n, _)| !names.contains(&n.as_str())) {
        let shown: String = other.chars().take(64).collect();
        return Err(bad(format!("`{shown}` is not a parameter")));
    }
    for name in names {
        if args.iter().filter(|(n, _)| n == name).count() > 1 {
            return Err(bad(format!("`{name}` is given more than once")));
        }
    }
    let Some(dest) = id_arg(args, "dest") else {
        return Err(bad("`dest` names a destination".into()));
    };
    let Some(sound) = text_arg(args, "sound")
        .and_then(|t| SOUND_NAMES.iter().find(|(n, _)| *n == t))
        .map(|(_, s)| *s)
    else {
        return Err(bad("`sound` is piano, bass, pad, lead or drums".into()));
    };
    let session = doc.session().clone();
    let Ok(all) = session.destinations() else {
        return Err(ControlError::new(
            ErrorCode::Failed,
            "Set Built-in Synth Sound Failed: the destinations cannot be read",
        ));
    };
    let Some(row) = all.iter().find(|d| d.id == dest) else {
        return Err(ControlError::new(
            ErrorCode::UnknownId,
            format!("{id}: there is no destination {dest}"),
        ));
    };
    if !is_builtin_synth(row) {
        return Err(ControlError::new(ErrorCode::Failed, NOT_BUILTIN_SYNTH));
    }
    session
        .set_builtin_sound(dest, sound)
        .map_err(|e| from_viz(&e))?;
    if let Ok(snap) = session.snapshot() {
        doc.apply(snap);
    }
    doc.set_status(Some(sound_title(sound).into()));
    Ok(ran(doc))
}

/// Measure's checks, before the core (`M/SynthCommands.swift:129-131,
/// 135`): the open drag, then `dest` naming a destination, then an
/// external one (when the list can be read). Returns the destination.
pub fn measure_target(
    args: &[(String, ArgValue)],
    doc: &DocumentModel,
) -> Result<u64, ControlError> {
    if doc.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    let Some(dest) = id_arg(args, "dest") else {
        return Err(ControlError::params(
            MEASURE_RETURN,
            "`dest` names a destination",
        ));
    };
    if is_external(dest, doc) == Some(false) {
        return Err(not_external(MEASURE_RETURN, dest));
    }
    Ok(dest)
}

/// Applies the snapshot of Measure's step, never a stale one: an edit made
/// while Measure ran wins, and the document reads a fresh snapshot instead
/// (`applyMeasured`, `M/SynthCommands.swift:106-108`).
pub fn apply_measured(doc: &mut DocumentModel, row: &MeasureRow) {
    if row.snapshot.version >= doc.snapshot().version {
        doc.apply(row.snapshot.clone());
    } else if let Ok(snap) = doc.session().snapshot() {
        doc.apply(snap);
    }
}

/// What a finished Measure says on the status line
/// (`M/SynthSheets.swift:186`).
pub fn measured_message(row: &MeasureRow) -> String {
    format!(
        "Return latency {:.1} ms ({} of 5 notes heard).",
        row.return_latency_ms, row.onsets
    )
}
