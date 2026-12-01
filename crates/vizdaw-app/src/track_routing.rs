//! A track's routing (slice 10h Task 2; Swift `M/TrackCommands.swift:23-35,
//! 226-300` and `E/LaneHeaderView.swift:219-224,474-536`): Set Track
//! Output for an audio track, the header's output and destination
//! pickers as data the UI draws, and the header's routing text.
//!
//! The pickers read the session once, when they open (Ruling 5), and keep
//! the rows; a pick never trusts those rows. Set Track Output reads the
//! output paths again at the pick (`pathName`), so a path that went while
//! the menu was open is refused and nothing is sent.

use core_control::registry::{ArgValue, NULL_TEXT};
use core_control::{ControlError, ErrorCode};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::tracks::TrackKindRow;

use crate::commands::{Ran, check_names, from_viz, number, ran, track_target};
use crate::document::DocumentModel;
use crate::editor::GESTURE_OPEN;

/// Set Track Output (release-fixes Task 6; `M/TrackCommands.swift:25`).
pub const SET_OUTPUT: &str = "lane.set_output";

/// The track routing commands. All are key-only: the menu bar has none.
/// Task 3 fills the last four; until then each answers `unavailable`.
pub const ROUTING_COMMANDS: &[&str] = &[
    SET_OUTPUT,
    "lane.set_mpe",
    "destination.set_mpe",
    "lane.set_input_fx",
    "lane.track_synth",
];

/// The output menu's first item, and the status after choosing it
/// (`M/TrackCommands.swift:27`).
pub const NO_OUTPUT: &str = "No Output";
/// Why a MIDI or instrument track has no output to set
/// (`M/TrackCommands.swift:29`).
pub const NOT_AUDIO: &str = "Only an audio track has an output.";
/// Why the output waits for Stop (`M/TrackCommands.swift:31`).
pub const RECORDING_OUTPUT: &str = "Stop recording to change a track's output.";
/// The destination menu's first item (`E/LaneHeaderView.swift:512`).
pub const NO_DESTINATION: &str = "No Destination";
/// The output menu's disabled item when the paths cannot be read
/// (`E/LaneHeaderView.swift:494`).
pub const OUTPUTS_UNAVAILABLE: &str = "Outputs unavailable";
/// [`OUTPUTS_UNAVAILABLE`] when the core is busy (`E/LaneHeaderView.swift:494`).
pub const OUTPUTS_UNAVAILABLE_BUSY: &str = "Outputs unavailable (busy)";
/// The destination menu's disabled item when the destinations cannot be
/// read (`E/LaneHeaderView.swift:525`).
pub const DESTINATIONS_UNAVAILABLE: &str = "Destinations unavailable";
/// [`DESTINATIONS_UNAVAILABLE`] when the core is busy
/// (`E/LaneHeaderView.swift:524`).
pub const DESTINATIONS_UNAVAILABLE_BUSY: &str = "Destinations unavailable (busy)";
/// The core refused with no words (`M/TrackCommands.swift:236,264`).
const OUTPUT_REFUSED: &str = "Set Track Output was refused.";

/// "There is no output `n`." (`M/TrackCommands.swift:269`).
pub fn unknown_output(n: u64) -> String {
    format!("There is no output {n}.")
}

// ---- Set Track Output ----

/// Sets track `lane`'s output to `output` (`None`: no output) as one undo
/// step, "Set Track Output"; the status names the output, or
/// [`NO_OUTPUT`] (`M/TrackCommands.swift:226-241`). Refused, with nothing
/// sent, during an open drag or a recording and for an output the
/// document does not have now. The header's output picker runs this; a
/// refusal shows in the status line (and is returned).
pub fn set_output(
    doc: &mut DocumentModel,
    seq: u64,
    lane: u64,
    output: Option<u64>,
) -> Result<Ran, ControlError> {
    apply_output(doc, seq, lane, output).inspect_err(|e| doc.set_status(Some(e.message.clone())))
}

/// [`set_output`] without the status for the refusals Swift leaves out of
/// it (an open drag, an unknown output): the channel's answer says them.
fn apply_output(
    doc: &mut DocumentModel,
    seq: u64,
    lane: u64,
    output: Option<u64>,
) -> Result<Ran, ControlError> {
    if let Some(e) = output_wait(doc) {
        return Err(e);
    }
    let name = match output {
        None => NO_OUTPUT.to_owned(),
        Some(id) => path_name(doc, id)?
            .ok_or_else(|| ControlError::new(ErrorCode::UnknownId, unknown_output(id)))?,
    };
    if !doc.edit(EditCommand::Lane {
        edit: LaneEdit::SetOutput { seq, lane, output },
    }) {
        let message = doc.status().unwrap_or(OUTPUT_REFUSED).to_owned();
        return Err(ControlError::new(ErrorCode::Failed, message));
    }
    doc.set_status(Some(name));
    Ok(ran(doc))
}

/// Why the output cannot change now: an open drag first, then a
/// recording, read fresh, which shows in the status line
/// (`outputWait`, `M/TrackCommands.swift:244-252`).
fn output_wait(doc: &mut DocumentModel) -> Option<ControlError> {
    if doc.gesture_open() {
        return Some(ControlError::new(ErrorCode::Unavailable, GESTURE_OPEN));
    }
    doc.refresh_record(true);
    if doc.record().is_recording() {
        doc.set_status(Some(RECORDING_OUTPUT.into()));
        return Some(ControlError::new(ErrorCode::Busy, RECORDING_OUTPUT));
    }
    None
}

/// Output path `id`'s name, read now (`None` when the document has none
/// such), or why the paths could not be read: a busy core is `busy`, in
/// the status line; another failure is reported (`pathName`,
/// `M/TrackCommands.swift:256-266`).
fn path_name(doc: &mut DocumentModel, id: u64) -> Result<Option<String>, ControlError> {
    match doc.session().output_paths() {
        Ok(paths) => Ok(paths.into_iter().find(|p| p.id == id).map(|p| p.name)),
        Err(e @ VizError::Busy { .. }) => {
            let e = from_viz(&e);
            doc.set_status(Some(e.message.clone()));
            Err(e)
        }
        Err(e) => {
            doc.report(&e);
            let message = doc.status().unwrap_or(OUTPUT_REFUSED).to_owned();
            Err(ControlError::new(ErrorCode::Failed, message))
        }
    }
}

// ---- The control channel ----

/// The channel's entry for [`ROUTING_COMMANDS`]. `lane.set_output`
/// (`runSetOutput`, `M/TrackCommands.swift:273-300`): `seq` and `lane`
/// default as the Track commands' do; `output` is an output id from 0 or
/// the registry's null ("none"). The other four are Task 3's.
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    if id != SET_OUTPUT {
        return Err(ControlError::new(
            ErrorCode::Unavailable,
            format!("There is no command {id}."),
        ));
    }
    check_names(id, args)?;
    let seq_arg = number(id, args, "seq")?;
    let lane_arg = number(id, args, "lane")?;
    let given: Vec<&ArgValue> = args
        .iter()
        .filter(|(n, _)| n == "output")
        .map(|(_, v)| v)
        .collect();
    let output = match given.as_slice() {
        [ArgValue::Int(v)] if *v >= 0 => Some(*v as u64),
        [ArgValue::Text(t)] if t == NULL_TEXT => None,
        _ => {
            return Err(ControlError::params(
                id,
                "`output` is an output id from 0, or null for none",
            ));
        }
    };
    let (seq, row) = track_target(doc, seq_arg, lane_arg)?;
    if row.kind != TrackKindRow::Audio {
        return Err(ControlError::new(ErrorCode::Failed, NOT_AUDIO));
    }
    apply_output(doc, seq, row.id, output)
}

// ---- The pickers ----

/// An MPE Output choice of a destination. Task 3 replaces this with the
/// MPE menus' choice; until then no row makes one.
#[derive(Debug, Clone, PartialEq)]
pub enum MpeChoice {}

/// What a picker's row does when chosen.
#[derive(Debug, Clone, PartialEq)]
pub enum RoutingPick {
    /// Set Track Output: a path, or none.
    Output(Option<u64>),
    /// The track's destination, or none.
    Dest(Option<u64>),
    /// An MPE Output choice of destination `dest` (Task 3).
    DestMpe { dest: u64, choice: MpeChoice },
}

/// One row of a picker, as the UI draws it.
#[derive(Debug, Clone, PartialEq)]
pub enum RoutingRow {
    /// A choice, checked when it is the track's.
    Choice {
        title: String,
        pick: RoutingPick,
        checked: bool,
    },
    /// A disabled item (the list could not be read).
    Disabled(String),
    /// A section title (Task 3's MPE Output sections).
    Title(String),
    Separator,
}

fn choice(title: impl Into<String>, pick: RoutingPick, checked: bool) -> RoutingRow {
    RoutingRow::Choice {
        title: title.into(),
        pick,
        checked,
    }
}

/// The disabled row of a failed read: the busy form for a busy core;
/// another failure is also reported in the status line
/// (`E/LaneHeaderView.swift:488-500,518-530`).
fn unavailable_row(doc: &mut DocumentModel, e: &VizError, words: (&str, &str)) -> RoutingRow {
    if matches!(e, VizError::Busy { .. }) {
        return RoutingRow::Disabled(words.1.into());
    }
    doc.report(e);
    RoutingRow::Disabled(words.0.into())
}

/// The output picker of audio track `lane` (`E/LaneHeaderView.swift:474-503`):
/// [`NO_OUTPUT`] (checked when the track has none), a separator, then
/// each output path by name, the track's checked. Built once when the
/// picker opens; when the paths cannot be read, [`NO_OUTPUT`] is followed
/// by the one disabled row.
pub fn output_menu(doc: &mut DocumentModel, lane: &LaneRow) -> Vec<RoutingRow> {
    let mut rows = vec![choice(
        NO_OUTPUT,
        RoutingPick::Output(None),
        lane.audio_out.is_none(),
    )];
    let read = doc.session().output_paths();
    match read {
        Ok(paths) => {
            rows.push(RoutingRow::Separator);
            rows.extend(paths.into_iter().map(|p| {
                let checked = lane.audio_out == Some(p.id);
                choice(p.name, RoutingPick::Output(Some(p.id)), checked)
            }));
        }
        Err(e) => rows.push(unavailable_row(
            doc,
            &e,
            (OUTPUTS_UNAVAILABLE, OUTPUTS_UNAVAILABLE_BUSY),
        )),
    }
    rows
}

/// The destination picker of MIDI or instrument track `lane`
/// (`E/LaneHeaderView.swift:507-536`): [`NO_DESTINATION`], then every
/// destination, the track's checked. Built once when the picker opens;
/// when the destinations cannot be read, [`NO_DESTINATION`] is followed
/// by the one disabled row.
pub fn destination_menu(doc: &mut DocumentModel, lane: &LaneRow) -> Vec<RoutingRow> {
    let mut rows = vec![choice(
        NO_DESTINATION,
        RoutingPick::Dest(None),
        lane.midi_dest.is_none(),
    )];
    let read = doc.session().destinations();
    match read {
        Ok(dests) => rows.extend(dests.into_iter().map(|d| {
            let checked = lane.midi_dest == Some(d.id);
            choice(d.name, RoutingPick::Dest(Some(d.id)), checked)
        })),
        Err(e) => rows.push(unavailable_row(
            doc,
            &e,
            (DESTINATIONS_UNAVAILABLE, DESTINATIONS_UNAVAILABLE_BUSY),
        )),
    }
    rows
}

/// Runs a picker's row on track `lane` of sequence `seq`: an output goes
/// through [`set_output`], which reads the paths again; a destination is
/// one `LaneEdit::SetDest`, named by the core. Whether it applied.
pub fn pick(doc: &mut DocumentModel, seq: u64, lane: u64, p: &RoutingPick) -> bool {
    match p {
        RoutingPick::Output(output) => set_output(doc, seq, lane, *output).is_ok(),
        RoutingPick::Dest(dest) => doc.edit(EditCommand::Lane {
            edit: LaneEdit::SetDest {
                seq,
                lane,
                dest: *dest,
            },
        }),
        RoutingPick::DestMpe { choice, .. } => match *choice {},
    }
}

// ---- The header's routing row ----

/// The track header's routing text (`E/LaneHeaderView.swift:219-224`):
/// "→ <output or No Output>" for an audio track, else
/// "▾ <destination or No Destination>".
pub fn routing_text(lane: &LaneRow) -> String {
    if lane.kind == TrackKindRow::Audio {
        format!(
            "\u{2192} {}",
            lane.audio_out_name.as_deref().unwrap_or(NO_OUTPUT)
        )
    } else {
        format!(
            "\u{25BE} {}",
            lane.destination.as_deref().unwrap_or(NO_DESTINATION)
        )
    }
}
