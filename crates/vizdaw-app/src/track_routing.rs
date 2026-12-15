//! A track's routing (slice 10h Task 2; Swift `M/TrackCommands.swift:23-35,
//! 226-300` and `E/LaneHeaderView.swift:219-224,474-536`): Set Track
//! Output for an audio track, the header's output and destination
//! pickers as data the UI draws, and the header's routing text.
//!
//! The pickers read the session once, when they open (Ruling 5), and keep
//! the rows; a pick never trusts those rows. Set Track Output reads the
//! output paths again at the pick (`pathName`), so a path that went while
//! the menu was open is refused and nothing is sent.
//!
//! Task 3 adds the MPE sections ([`mpe`]) and the channel arms of
//! `lane.set_mpe`, `destination.set_mpe` (`M/MpeCommands.swift:41-64`),
//! `lane.set_input_fx` (`M/InputFxCommands.swift:25-46`) and
//! `lane.track_synth` (`M/SynthCommands.swift:131-149`).

pub mod mpe;

use core_control::registry::{ArgValue, NULL_TEXT};
use core_control::{ControlError, ErrorCode};
use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::tracks::TrackKindRow;
use vizdaw_ffi::{VizError, input_fx_from_json};

use self::mpe::{MpeChoice, choose_mpe_output, mpe_from_args, mpe_output_sections};
use crate::alerts::error_message;
use crate::commands::{Ran, check_names, from_viz, number, ran, track_target};
use crate::document::DocumentModel;
use crate::editor::GESTURE_OPEN;

/// Set Track Output (release-fixes Task 6; `M/TrackCommands.swift:25`).
pub const SET_OUTPUT: &str = "lane.set_output";

/// A track's MPE input (plan 5g-2 Task 7; `M/MpeCommands.swift:14`).
pub const SET_LANE_MPE: &str = "lane.set_mpe";
/// A destination's MPE output (`M/MpeCommands.swift:14`).
pub const SET_DESTINATION_MPE: &str = "destination.set_mpe";
/// A track's MIDI input effect chain (plan 5g-1 Task 7;
/// `M/InputFxCommands.swift:17`).
pub const SET_INPUT_FX: &str = "lane.set_input_fx";
/// Track Synth (plan 5c-2; `M/SynthCommands.swift:27`).
pub const TRACK_SYNTH: &str = "lane.track_synth";

/// The track routing commands. All are key-only: the menu bar has none.
pub const ROUTING_COMMANDS: &[&str] = &[
    SET_OUTPUT,
    SET_LANE_MPE,
    SET_DESTINATION_MPE,
    SET_INPUT_FX,
    TRACK_SYNTH,
];

/// The MPE commands' usage tail (`M/MpeCommands.swift:49`).
const MPE_TAIL: &str = "; `zone` is off, lower or upper, `members` 1 to 15 and `bend_range` 1 to 96 (neither with off)";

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
    let name = output_name(doc, output)?;
    if !doc.edit(EditCommand::Lane {
        edit: LaneEdit::SetOutput { seq, lane, output },
    }) {
        let message = doc.status().unwrap_or(OUTPUT_REFUSED).to_owned();
        return Err(ControlError::new(ErrorCode::Failed, message));
    }
    doc.set_status(Some(name));
    Ok(ran(doc))
}

/// What the status line says for `output`: "No Output", or the path's
/// name; an unknown path is refused.
fn output_name(doc: &mut DocumentModel, output: Option<u64>) -> Result<String, ControlError> {
    match output {
        None => Ok(NO_OUTPUT.to_owned()),
        Some(id) => path_name(doc, id)?
            .ok_or_else(|| ControlError::new(ErrorCode::UnknownId, unknown_output(id))),
    }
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

/// The channel's entry for [`ROUTING_COMMANDS`]. An open drag refuses
/// each first, with nothing sent, as Swift's arms do
/// (`M/MpeCommands.swift:42`, `M/InputFxCommands.swift:26`,
/// `M/SynthCommands.swift:132`).
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    if doc.gesture_open() {
        return Err(ControlError::new(ErrorCode::Unavailable, GESTURE_OPEN));
    }
    check_names(id, args)?;
    match id {
        SET_OUTPUT => run_set_output(id, args, doc),
        SET_LANE_MPE | SET_DESTINATION_MPE => run_mpe(id, args, doc),
        SET_INPUT_FX => run_input_fx(id, args, doc),
        TRACK_SYNTH => run_track_synth(id, args, doc),
        _ => Err(ControlError::new(
            ErrorCode::Unavailable,
            format!("There is no command {id}."),
        )),
    }
}

/// `lane.set_output` (`runSetOutput`, `M/TrackCommands.swift:273-300`):
/// `seq` and `lane` default as the Track commands' do; `output` is an
/// output id from 0 or the registry's null ("none").
fn run_set_output(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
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
    // The explicit form (`seq` and `lane` given) builds through the
    // translator table, as Co-Producer's preview does.
    if crate::translated_commands::names_targets(id, args) {
        if let Some(e) = output_wait(doc) {
            return Err(e);
        }
        let name = output_name(doc, output)?;
        crate::translated_commands::explicit(id, args, doc)?;
        doc.set_status(Some(name));
        return Ok(ran(doc));
    }
    apply_output(doc, seq, row.id, output)
}

/// Id argument `name` as Swift's `id` read it (`M/MpeCommands.swift:36-38`):
/// a whole number from 0; absent, another type or a negative is `None`.
fn id_arg(args: &[(String, ArgValue)], name: &str) -> Option<u64> {
    match args.iter().find(|(n, _)| n == name) {
        Some((_, ArgValue::Int(v))) => u64::try_from(*v).ok(),
        _ => None,
    }
}

/// `seq` and `lane`, or the usage refusal `usage`.
fn track_ids(
    id: &str,
    args: &[(String, ArgValue)],
    usage: &str,
) -> Result<(u64, u64), ControlError> {
    match (id_arg(args, "seq"), id_arg(args, "lane")) {
        (Some(seq), Some(lane)) => Ok((seq, lane)),
        _ => Err(ControlError::params(id, usage)),
    }
}

/// Applies a core call's snapshot; its refusal is `failed` with the
/// core's words, and a `Busy` is `busy` with them unchanged.
fn applied(
    doc: &mut DocumentModel,
    result: Result<vizdaw_ffi::snapshot::DocSnapshot, VizError>,
) -> Result<Ran, ControlError> {
    doc.apply_result(result).map_err(|e| from_viz(&e))?;
    Ok(ran(doc))
}

/// `lane.set_mpe` and `destination.set_mpe` (`M/MpeCommands.swift:41-64`):
/// ids that are not ids, a missing or unknown `zone`, `members` outside 1
/// to 15, `bend_range` outside 1 to 96, or either given with `off` are
/// `invalid_params` and never reach the session. The core's refusals are
/// `failed` with its message.
fn run_mpe(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    let lane_cmd = id == SET_LANE_MPE;
    let usage = if lane_cmd {
        "`seq` and `lane` name the track"
    } else {
        "`dest` names a destination"
    };
    let refuse = || ControlError::params(id, format!("{usage}{MPE_TAIL}"));
    let ids = if lane_cmd {
        id_arg(args, "seq").zip(id_arg(args, "lane"))
    } else {
        id_arg(args, "dest").map(|d| (d, 0))
    };
    let (Some(ids), Some(setting)) = (ids, mpe_from_args(args)) else {
        return Err(refuse());
    };
    let result = if lane_cmd {
        let (seq, lane) = ids;
        doc.session().edit(EditCommand::Lane {
            edit: LaneEdit::SetMpe {
                seq,
                lane,
                mpe: setting,
            },
        })
    } else {
        doc.session().set_destination_mpe(ids.0, setting)
    };
    applied(doc, result)
}

/// `lane.set_input_fx` (`M/InputFxCommands.swift:25-46`): `seq` or `lane`
/// that is not an id, a missing `chain`, or text `input_fx_from_json`
/// cannot parse is `invalid_params` and never reaches the session. A chain
/// that parses but breaks the model's rules (a value out of range, more
/// than eight effects, two Input Quantize effects) reaches the session and
/// is `failed` with the core's message; its `Busy` is `busy`.
fn run_input_fx(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    let (seq, lane) = track_ids(id, args, "`seq` and `lane` name the track")?;
    let Some((_, ArgValue::Text(text))) = args.iter().find(|(n, _)| n == "chain") else {
        return Err(ControlError::params(
            id,
            "`chain` is the effect chain as JSON",
        ));
    };
    let chain = input_fx_from_json(text.clone())
        .map_err(|e| ControlError::params(id, error_message(&e)))?;
    let result = doc.session().edit(EditCommand::Lane {
        edit: LaneEdit::SetInputFx { seq, lane, chain },
    });
    applied(doc, result)
}

/// A flag argument of `lane.track_synth`: absent is false.
fn synth_flag(id: &str, args: &[(String, ArgValue)], name: &str) -> Result<bool, ControlError> {
    match args.iter().find(|(n, _)| n == name) {
        None => Ok(false),
        Some((_, ArgValue::Flag(f))) => Ok(*f),
        Some(_) => Err(ControlError::params(
            id,
            format!("`{name}` is true or false"),
        )),
    }
}

/// `lane.track_synth` (`M/SynthCommands.swift:131-149`): `channel` is
/// counted from 1 (default 1) and checked 1 to 256; the core gets it from
/// 0. The flags default to false. An unknown track, or one that plays no
/// external synth, is the core's refusal, `failed`; its `Busy` (recording,
/// an open edit) is `busy` with its message unchanged.
fn run_track_synth(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    let (seq, lane) = track_ids(id, args, "`seq` and `lane` name the MIDI track")?;
    let channel = match args.iter().find(|(n, _)| n == "channel") {
        None => 1,
        Some((_, ArgValue::Int(c))) if (1..=256).contains(c) => *c,
        Some(_) => return Err(ControlError::params(id, "`channel` is 1 to 256")),
    };
    let first = u16::try_from(channel - 1).unwrap_or(u16::MAX);
    let stereo = synth_flag(id, args, "stereo")?;
    let arm_midi = synth_flag(id, args, "arm_midi")?;
    let mute_after = synth_flag(id, args, "mute_after")?;
    let result = doc
        .session()
        .track_synth(seq, lane, first, stereo, arm_midi, mute_after);
    applied(doc, result)
}

// ---- The pickers ----

/// What a picker's row does when chosen.
#[derive(Debug, Clone, PartialEq)]
pub enum RoutingPick {
    /// Set Track Output: a path, or none.
    Output(Option<u64>),
    /// The track's destination, or none.
    Dest(Option<u64>),
    /// An MPE Output choice of destination `dest`.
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
    /// A section title (the MPE Output sections).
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
/// destination, the track's checked, then the "MPE Output: <name>"
/// sections of the track's destination, each after a separator
/// (`addMpe`, `:573-584`). Built once when the picker opens; when the
/// destinations cannot be read, [`NO_DESTINATION`] is followed by the one
/// disabled row.
pub fn destination_menu(doc: &mut DocumentModel, lane: &LaneRow) -> Vec<RoutingRow> {
    let mut rows = vec![choice(
        NO_DESTINATION,
        RoutingPick::Dest(None),
        lane.midi_dest.is_none(),
    )];
    let read = doc.session().destinations();
    match read {
        Ok(dests) => {
            rows.extend(dests.iter().map(|d| {
                let checked = lane.midi_dest == Some(d.id);
                choice(d.name.clone(), RoutingPick::Dest(Some(d.id)), checked)
            }));
            if let Some(d) = dests.iter().find(|d| lane.midi_dest == Some(d.id)) {
                for section in mpe_output_sections(d) {
                    rows.push(RoutingRow::Separator);
                    rows.push(RoutingRow::Title(section.title));
                    rows.extend(section.choices.into_iter().map(|c| {
                        let checked = c.checked;
                        let pick = RoutingPick::DestMpe {
                            dest: d.id,
                            choice: c.clone(),
                        };
                        choice(c.title, pick, checked)
                    }));
                }
            }
        }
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
/// one `LaneEdit::SetDest`, named by the core; an MPE Output choice
/// applies over the destination's setting read now. Whether it applied.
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
        RoutingPick::DestMpe { dest, choice } => choose_mpe_output(doc, *dest, choice),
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
