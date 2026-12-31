//! The Audio menu's region commands (slice 10g Task 1; Swift
//! `M/RegionCommands.swift` and the arms of
//! `M/ControlCommands.swift:618-631`): Normalize…, the fades to and from
//! the cursor, Remove Fades, Crossfade, Remove Crossfade, the external
//! sample editor's pair, and the channel's key-only
//! `region.set_fade_shape`.
//!
//! Every entry takes the document it acts on and reads its selection and
//! rows at the call: no edit is built from an earlier read.

use std::path::{Path, PathBuf};

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_ffi::edit::{AudioEdit, CrossfadeLengthRow, EditCommand};
use vizdaw_ffi::events::{EventKindRow, EventRow, FadeShapeRow};

use crate::alerts::AlertItem;
use crate::audio_editor::handles::FADE_SHAPES;
pub use crate::audio_editor::model::{DEFAULT_PEAK_DB, NO_SELECTION};
use crate::commands::{Ran, check_names, ran};
use crate::document::DocumentModel;
use crate::editing_prefs::CROSSFADE_DEFAULT;
use crate::editor::GESTURE_OPEN;
use crate::external::model::{ExternalOutcome, OPEN_FAILED_TITLE};
use crate::mixer::StripEntry;
use crate::mixer::commands::thrown;
use crate::normalize::NORMALIZE_RUNNING;

pub const NORMALIZE: &str = "region.normalize";
pub const FADE_IN: &str = "region.fade_in_to_cursor";
pub const FADE_OUT: &str = "region.fade_out_from_cursor";
pub const REMOVE_FADES: &str = "region.remove_fades";
pub const CROSSFADE: &str = "region.crossfade";
pub const REMOVE_CROSSFADE: &str = "region.remove_crossfade";
/// Open in External Editor and Reload External Edit (plan 5f-3): one
/// region (`M/RegionCommands.swift:13-18`).
pub const OPEN_EXTERNAL: &str = "region.open_external";
pub const RELOAD_EXTERNAL: &str = "region.reload_external";

/// Edit > Split at Playhead (slice midi-regions Task 12): not a Region
/// menu entry, so it is not in [`REGION_COMMANDS`]; `commands` routes it.
pub const SPLIT_AT_PLAYHEAD_ID: &str = "edit.split_at_playhead";
/// Edit > Join (MIDI regions Task 19): routed as Split at Playhead is.
pub const JOIN_ID: &str = "edit.join";
/// Edit > Mute or Unmute Regions and Rename Region: the region menu's
/// Mute and Rename… on the selection, so keys can be bound to them.
pub const MUTE_REGIONS_ID: &str = "edit.mute_regions";
/// Edit > Loop or Unloop Regions: Loop ▸ as one on/off switch.
pub const LOOP_REGIONS_ID: &str = "edit.loop_regions";
pub const RENAME_REGION_ID: &str = "edit.rename_region";
/// The dialog Rename Region asks with, which the window shows.
pub const RENAME_REGION_DIALOG: &str = "Rename Region";
const SELECT_A_REGION: &str = "Select a region first.";
const SELECT_A_MIDI_REGION: &str = "Select a MIDI region first.";
const SELECT_ONE_TO_RENAME: &str = "Select one region to rename.";

// The region block menu's titles (spec: Open in Piano Roll / List / Drum
// Editor, Rename…, Mute, Loop ▸, Split at Playhead, Join, Make Reference,
// Takes ▸, Delete). The other entries keep the arrangement's constants.
pub const OPEN_IN_DRUM_EDITOR: &str = "Open in Drum Editor";
pub const RENAME: &str = "Rename\u{2026}";
pub const MUTE: &str = "Mute";
pub const UNMUTE: &str = "Unmute";
pub const SPLIT_AT_PLAYHEAD: &str = "Split at Playhead";
/// Join (MIDI regions Task 19): after Split at Playhead (ruling R11),
/// enabled with two or more regions selected.
pub const JOIN: &str = "Join";
/// Loop ▸ and its entries (MIDI regions Task 18): Off, 2 to 16, Until
/// next region.
pub const LOOP: &str = "Loop";
pub const LOOP_OFF: &str = "Off";
pub const LOOP_UNTIL_NEXT: &str = "Until next region";

/// Loop ▸'s entries in order: each title and the loop count it sets (1
/// plays once, 0 until the next region).
pub fn loop_entries() -> Vec<(String, u32)> {
    std::iter::once((LOOP_OFF.to_owned(), 1))
        .chain((2..=16).map(|n| (n.to_string(), n)))
        .chain(std::iter::once((LOOP_UNTIL_NEXT.to_owned(), 0)))
        .collect()
}

/// Split at Playhead for the channel and the menu: the model's split, its
/// refusal in plain words (the status line says them too).
pub fn run_split_at_playhead(
    args: &[(String, ArgValue)],
    d: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(SPLIT_AT_PLAYHEAD_ID, args)?;
    if d.gesture_open() {
        return Err(crate::commands::unavailable(GESTURE_OPEN));
    }
    if d.split_at_playhead() {
        return Ok(ran(d));
    }
    let message = d
        .status()
        .unwrap_or(core_model::command::region::NOTHING_TO_SPLIT)
        .to_owned();
    Err(crate::commands::failed(message))
}

/// Edit > Join for the channel and the menu (MIDI regions Task 19): the
/// selected regions joined, or the refusal in plain words (the status
/// line says them too).
pub fn run_join(args: &[(String, ArgValue)], d: &mut DocumentModel) -> Result<Ran, ControlError> {
    check_names(JOIN_ID, args)?;
    if d.gesture_open() {
        return Err(crate::commands::unavailable(GESTURE_OPEN));
    }
    if d.join_selected_regions() {
        return Ok(ran(d));
    }
    let message = d
        .status()
        .unwrap_or(core_model::command::region::JOIN_NEEDS_TWO)
        .to_owned();
    Err(crate::commands::failed(message))
}

/// Edit > Mute or Unmute Regions: every selected region takes the
/// opposite of the first one's mute, one undo step.
pub fn run_mute_regions(
    args: &[(String, ArgValue)],
    d: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(MUTE_REGIONS_ID, args)?;
    if d.gesture_open() {
        return Err(crate::commands::unavailable(GESTURE_OPEN));
    }
    let Some(block) = d
        .selected_regions()
        .first()
        .and_then(|r| d.region_block(*r))
    else {
        return Err(crate::commands::unavailable(SELECT_A_REGION));
    };
    if d.toggle_region_mute(&block) {
        return Ok(ran(d));
    }
    let message = d.status().unwrap_or(SELECT_A_REGION).to_owned();
    Err(crate::commands::failed(message))
}

/// Edit > Loop or Unloop Regions: every selected MIDI region plays once
/// when the first one repeats, else loops until the next region. One undo
/// step; selected audio regions are left alone.
pub fn run_loop_regions(
    args: &[(String, ArgValue)],
    d: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(LOOP_REGIONS_ID, args)?;
    if d.gesture_open() {
        return Err(crate::commands::unavailable(GESTURE_OPEN));
    }
    let Some(block) = d.first_selected_midi_region() else {
        return Err(crate::commands::unavailable(SELECT_A_MIDI_REGION));
    };
    if d.set_region_loop(&block, u32::from(block.loops != 1)) {
        return Ok(ran(d));
    }
    let message = d.status().unwrap_or(SELECT_A_MIDI_REGION).to_owned();
    Err(crate::commands::failed(message))
}

/// Edit > Rename Region: the one selected region takes `name` (empty
/// clears it); without one it asks with [`RENAME_REGION_DIALOG`].
pub fn run_rename_region(
    args: &[(String, ArgValue)],
    d: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(RENAME_REGION_ID, args)?;
    if d.gesture_open() {
        return Err(crate::commands::unavailable(GESTURE_OPEN));
    }
    let [region] = d.selected_regions()[..] else {
        return Err(crate::commands::unavailable(SELECT_ONE_TO_RENAME));
    };
    let Some((_, ArgValue::Text(name))) = args.iter().find(|(n, _)| n == "name") else {
        return Err(ControlError::dialog(RENAME_REGION_DIALOG, &["name"]));
    };
    if d.rename_region_block(region, name) {
        return Ok(ran(d));
    }
    let message = d.status().unwrap_or(SELECT_ONE_TO_RENAME).to_owned();
    Err(crate::commands::failed(message))
}

/// The Audio menu's region commands, in menu order (`M/RegionCommands.swift:31-33`,
/// `S/AppCommands.swift:276-310`).
pub const REGION_COMMANDS: &[&str] = &[
    NORMALIZE,
    FADE_IN,
    FADE_OUT,
    REMOVE_FADES,
    CROSSFADE,
    REMOVE_CROSSFADE,
    OPEN_EXTERNAL,
    RELOAD_EXTERNAL,
];

/// A fade's shape on the control channel (`M/RegionCommands.swift:24-26`):
/// no menu item, so not in [`REGION_COMMANDS`].
pub const SET_FADE_SHAPE: &str = "region.set_fade_shape";

/// Decision 9: a crossfaded start's shape is the crossfade's
/// (`M/RegionCommands.swift:28`).
pub const CROSSFADED_START: &str =
    "This region's start is a crossfade: set its shape with region.crossfade.";
/// `M/RegionCommands.swift:47`.
pub const NO_CROSSFADE_TARGET: &str =
    "Select two overlapping audio regions on one track, or the later one.";
/// `M/RegionCommands.swift:48`.
pub const NO_CROSSFADE_MESSAGE: &str = "The selected region has no crossfade.";
/// Keys, surfaces and the channel without a chosen editor
/// (`M/RegionCommands.swift:52`, U+203A).
pub const NO_EDITOR: &str = "Choose an external editor in Settings \u{203A} Editing.";
/// `M/RegionCommands.swift:53`.
pub const ONE_REGION_MESSAGE: &str = "Select one audio region first.";
/// The longest `length_ms` the channel takes: an hour
/// (`M/RegionCommands.swift:122`).
pub const MAX_CROSSFADE_MS: f64 = 3_600_000.;

/// The Normalize… sheet's strings (`S/AppCommands.swift:510-516`).
pub const NORMALIZE_TITLE: &str = "Normalize";
pub const NORMALIZE_MESSAGE: &str =
    "Set the gain of each selected region so its loudest sample reaches this peak level (dB).";
pub const NORMALIZE_LABEL: &str = "Peak level in dB";
pub const NORMALIZE_BAD_LEVEL: &str = "Enter a level from \u{2212}96 to 0 dB, like -0.3.";

/// The channel's bad `peak_db` (`M/ControlCommands.swift:623`).
const BAD_PEAK: &str = "`peak_db` must be a level from -96 to 0 dB, like \"-0.3\"";
/// Refusals with no word from the core (`M/RegionCommands.swift:90,170,180`).
const REGION_REFUSED: &str = "The region command was refused.";
const CROSSFADE_REFUSED: &str = "The crossfade was refused.";
const REMOVE_CROSSFADE_REFUSED: &str = "Remove Crossfade was refused.";
/// The dialog Open in External Editor names with no editor chosen
/// (`registry.rs`, Ruling 9), answered by `app`.
pub const CHOOSE_EDITOR_DIALOG: &str = "Choose External Editor";
/// Reload's refusal alert from the menu (`M/RegionCommands.swift:463`).
pub const RELOAD_FAILED_TITLE: &str = "Reload External Edit Failed";
/// The menu's Reload with nothing changed (`M/RegionCommands.swift:462`).
pub const UNCHANGED_MESSAGE: &str = "The external edit is unchanged.";
/// `bad(...)`'s texts (`M/RegionCommands.swift:201-247,287-317`).
const IDS_MISSING: &str =
    "is missing: give `seq`, `lane` and `event` together, or none for the selection";
const SHAPES: &str = "is linear, equal_power, exponential or s_curve";

/// The editor `region.open_external` and keys use without `app`
/// (`M/ExternalEditModel.swift:6-10`): none chosen, the chosen
/// application, or the stub, which needs none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ExternalEditorChoice {
    #[default]
    None,
    App(PathBuf),
    Stub,
}

/// Settings › Editing's parts the Region commands read, stamped on the
/// document before each command (Ruling 7).
#[derive(Debug, Clone, PartialEq)]
pub struct RegionPrefs {
    /// The default crossfade, in milliseconds.
    pub crossfade_ms: f64,
    /// The external sample editor.
    pub editor: ExternalEditorChoice,
}

impl Default for RegionPrefs {
    fn default() -> Self {
        RegionPrefs {
            crossfade_ms: CROSSFADE_DEFAULT,
            editor: ExternalEditorChoice::None,
        }
    }
}

impl DocumentModel {
    /// The Region settings as the window last stamped them.
    pub fn region_prefs(&self) -> &RegionPrefs {
        &self.region_prefs
    }

    /// Hands Settings › Editing's Region parts to the document before a
    /// command runs; written only when they changed.
    pub fn set_region_prefs(&mut self, prefs: RegionPrefs) {
        // A NaN length never equals itself: compare its bits.
        let same = self.region_prefs.crossfade_ms.to_bits() == prefs.crossfade_ms.to_bits()
            && self.region_prefs.editor == prefs.editor;
        if !same {
            self.region_prefs = prefs;
        }
    }
}

// The pure helpers.

/// The level a text names ("-0.3", "−1", "0"): `None` unless it is a
/// finite number from −96 to 0 (`M/RegionCommands.swift:117-121`).
pub fn parse_peak(text: &str) -> Option<f64> {
    let t = text.trim().replace('\u{2212}', "-");
    let v: f64 = t.parse().ok()?;
    (v.is_finite() && (-96.0..=0.0).contains(&v)).then_some(v)
}

/// A length in milliseconds: decimal text, finite, more than 0, at most
/// an hour (`M/RegionCommands.swift:125-132`).
pub fn parse_length_ms(text: &str) -> Option<f64> {
    let t = StripEntry::clean(text)?;
    if t.is_empty() || !t.chars().all(|c| "0123456789.eE+-".contains(c)) {
        return None;
    }
    let v: f64 = t.parse().ok()?;
    (v.is_finite() && v > 0. && v <= MAX_CROSSFADE_MS).then_some(v)
}

/// The shape a `shape` argument names (`M/RegionCommands.swift:135-143`).
pub fn shape(text: &str) -> Option<FadeShapeRow> {
    Some(match text {
        "linear" => FadeShapeRow::Linear,
        "equal_power" => FadeShapeRow::EqualPower,
        "exponential" => FadeShapeRow::Exponential,
        "s_curve" => FadeShapeRow::SCurve,
        _ => return None,
    })
}

/// The region's media rate, the project rate when the media is unknown,
/// else 48 kHz (`M/RegionCommands.swift:147-151`).
pub fn sample_rate(row: &EventRow, d: &DocumentModel) -> u32 {
    let media = row.media.and_then(|id| {
        d.media_rows()
            .into_iter()
            .find(|m| m.id == id)
            .map(|m| m.sample_rate)
    });
    if let Some(r) = media.filter(|&r| r > 0) {
        return r;
    }
    match d.project_info().map(|i| i.format.sample_rate) {
        Some(r) if r > 0 => r,
        _ => 48_000,
    }
}

/// `ms` as frames at [`sample_rate`]: rounded, at least 1, at most 1e15
/// (`M/RegionCommands.swift:155-159`). NaN is 1.
pub fn frames_for_ms(ms: f64, row: &EventRow, d: &DocumentModel) -> u64 {
    let f = (ms * f64::from(sample_rate(row, d)) / 1_000.).round();
    if f >= 1. { f.min(1e15) as u64 } else { 1 }
}

// The selection.

/// The later region the selection names (`M/RegionCommands.swift:60-79`):
/// one selected region that starts inside another, or two selected
/// regions of one selected track of which one starts inside the other,
/// with its `(seq, lane)`. `None` for anything else.
pub fn crossfade_target(d: &DocumentModel) -> Option<(EventRow, (u64, u64))> {
    let s = d.acted_selection();
    let wanted = &s.events;
    if !(wanted.len() == 1 || wanted.len() == 2) {
        return None;
    }
    if wanted.len() == 2 && wanted[0] == wanted[1] {
        return None;
    }
    for r in &s.lanes {
        let rows = d.lane_events(r.seq, r.lane);
        let picked: Vec<&EventRow> = rows.iter().filter(|e| wanted.contains(&e.id)).collect();
        if picked.len() != wanted.len()
            || !picked.iter().all(|e| e.kind == EventKindRow::AudioRegion)
        {
            continue;
        }
        let key = (r.seq, r.lane);
        if let [one] = picked.as_slice() {
            return one.overlap_with.map(|_| ((*one).clone(), key));
        }
        return picked
            .iter()
            .find(|r| picked.iter().any(|o| Some(o.id) == r.overlap_with))
            .map(|r| ((*r).clone(), key));
    }
    None
}

/// The one selected event when it is an audio region on a selected
/// track's active take (`M/RegionCommands.swift:332-341`).
pub fn selected_region(d: &DocumentModel) -> Option<EventRow> {
    let s = d.acted_selection();
    let [only] = s.events.as_slice() else {
        return None;
    };
    for r in &s.lanes {
        if let Some(e) = d.lane_events(r.seq, r.lane).iter().find(|e| e.id == *only) {
            return (e.kind == EventKindRow::AudioRegion).then(|| e.clone());
        }
    }
    None
}

// The entries.

/// Whether `id`'s menu item is enabled (`M/RegionCommands.swift:65-71`):
/// never during a drag; Crossfade needs a target, Remove Crossfade a
/// crossfaded one, the external pair one selected event, the rest some.
pub fn enabled(id: &str, d: &DocumentModel) -> bool {
    if !REGION_COMMANDS.contains(&id) || d.gesture_open() || d.normalizing() {
        return false;
    }
    match id {
        CROSSFADE => crossfade_target(d).is_some(),
        REMOVE_CROSSFADE => crossfade_target(d).is_some_and(|t| t.0.crossfade),
        OPEN_EXTERNAL | RELOAD_EXTERNAL => d.acted_selection().events.len() == 1,
        _ => !d.acted_selection().events.is_empty(),
    }
}

/// No Region item shows a check mark (`M/RegionCommands.swift:72`).
pub fn is_on(_id: &str, _d: &DocumentModel) -> bool {
    false
}

/// The menu and keys. Normalize asks the UI for its level (the
/// `"Normalize"` dialog); Crossfade takes the stamped default length. A
/// refusal shows in the status line, and is returned.
pub fn perform_from_menu(id: &str, d: &mut DocumentModel) -> Result<Ran, ControlError> {
    let result = match id {
        NORMALIZE => {
            // Ask only when there is something to normalize.
            if d.acted_selection().events.is_empty() {
                Err(unavailable(NO_SELECTION))
            } else if d.gesture_open() {
                Err(unavailable(GESTURE_OPEN))
            } else if d.normalizing() {
                Err(running())
            } else {
                return Err(normalize_dialog());
            }
        }
        CROSSFADE => menu_crossfade(d),
        REMOVE_CROSSFADE => menu_remove_crossfade(d),
        // A surface button runs as its menu item, but never asks for an
        // editor (Ruling 9): it goes the key's way.
        OPEN_EXTERNAL if d.surface_acting => run(id, &[], d),
        OPEN_EXTERNAL | RELOAD_EXTERNAL => return menu_external(id, d),
        _ => run(id, &[], d),
    };
    result.inspect_err(|e| {
        if e.code != ErrorCode::DialogRequired {
            d.set_status(Some(e.message.clone()));
        }
    })
}

/// The control channel: `id` with `args` on `d`.
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    d: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    match id {
        CROSSFADE | REMOVE_CROSSFADE => return run_channel(id, args, d),
        SET_FADE_SHAPE => return run_set_fade_shape(args, d),
        _ if !REGION_COMMANDS.contains(&id) => {
            return Err(ControlError::new(
                ErrorCode::UnknownId,
                format!("There is no command {id}."),
            ));
        }
        _ => {}
    }
    check_names(id, args)?;
    if id == OPEN_EXTERNAL || id == RELOAD_EXTERNAL {
        return run_external(id, args, d);
    }
    if id == NORMALIZE {
        // Gap slice Task 17: with `events` the regions are named, and the
        // level must be too: a partly named form is refused, never run on
        // the selection or opening the dialog.
        let named = has(args, "events");
        // `M/ControlCommands.swift:620-625`: no text level names the
        // dialog.
        let Some(text) = text_arg(args, "peak_db") else {
            if named {
                return Err(ControlError::params(
                    id,
                    "with `events`, give `peak_db` too",
                ));
            }
            return Err(normalize_dialog());
        };
        let Some(peak) = parse_peak(text) else {
            return Err(ControlError::new(ErrorCode::InvalidParams, BAD_PEAK));
        };
        let events = if named {
            let list = text_arg(args, "events")
                .ok_or_else(|| ControlError::params(id, "`events` is a list of region IDs"))?;
            core_control::co_producer::id_list(list)
                .map_err(|m| ControlError::params(id, format!("`events`: {m}")))?
        } else {
            d.acted_selection().events.clone()
        };
        d.normalize_events_coded(&events, peak)?;
        return Ok(ran(d));
    }
    // Gap slice Task 14: Remove Fades of the regions `events` names
    // builds through the translator table, as Co-Producer's preview does.
    if id == REMOVE_FADES && has(args, "events") {
        if d.normalizing() {
            return Err(running());
        }
        return crate::translated_commands::explicit_titled(id, args, d, "Remove Fades Failed");
    }
    // `M/RegionCommands.swift:80-91`.
    let events = d.acted_selection().events.clone();
    if events.is_empty() {
        return Err(unavailable(NO_SELECTION));
    }
    if d.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    let edit = match id {
        REMOVE_FADES => AudioEdit::RemoveFades { events },
        _ => AudioEdit::FadeTo {
            events,
            at: d.last_transport().tick,
            fade_in: id == FADE_IN,
        },
    };
    if !d.edit(EditCommand::Audio { edit }) {
        return Err(refusal(d, REGION_REFUSED));
    }
    Ok(ran(d))
}

/// What a key press comes to after its command ran (Swift `KeyAfter`):
/// used up, or passed on to the menus and views as with a disabled menu
/// item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAfter {
    Handled,
    Pass,
}

/// A key bound to a Region command (Swift `KeyDispatch.command`,
/// `M/KeyBindings.swift:262-270`): Reload External Edit on one region
/// goes the menu item's way, so its import shows its banner and a
/// failure its alert (final review M9); everything else runs as the
/// channel's, so Open with no editor says [`NO_EDITOR`] in the status
/// line and never asks (Ruling 9). A refusal shows in the status line as
/// `KeyDispatch.after` (`:240-255`) shows it.
pub fn perform_from_key(id: &str, d: &mut DocumentModel) -> KeyAfter {
    if id == RELOAD_EXTERNAL && enabled(id, d) {
        let _ = menu_external(id, d);
        return KeyAfter::Handled;
    }
    match run(id, &[], d) {
        Ok(_) => KeyAfter::Handled,
        Err(e) => match e.code {
            // No editor chosen: the key says so; passed on, it would
            // reach the menu item, which opens the chooser.
            ErrorCode::Unavailable if e.message == NO_EDITOR => {
                d.set_status(Some(e.message));
                KeyAfter::Handled
            }
            ErrorCode::Unavailable
            | ErrorCode::DialogRequired
            | ErrorCode::UnknownId
            | ErrorCode::NoDocument => KeyAfter::Pass,
            _ => {
                d.set_status(Some(e.message));
                KeyAfter::Handled
            }
        },
    }
}

/// The application `region.open_external` and keys open the copy with
/// (`M/RegionCommands.swift:378-408`): `arg` when given, else the
/// preference; the stub needs none (`Ok(None)`). An application is an
/// absolute path that exists: on macOS a folder ending in `.app`, on
/// Linux an executable regular file (Ruling 6). Checked before anything
/// is written.
pub fn editor_app(
    arg: Option<&str>,
    choice: &ExternalEditorChoice,
) -> Result<Option<PathBuf>, ControlError> {
    let path = match (arg, choice) {
        (Some(a), _) => PathBuf::from(a),
        (None, ExternalEditorChoice::None) => return Err(unavailable(NO_EDITOR)),
        (None, ExternalEditorChoice::Stub) => return Ok(None),
        (None, ExternalEditorChoice::App(p)) => p.clone(),
    };
    if path.is_absolute() && is_application(&path) {
        return Ok(Some(path));
    }
    Err(ControlError::new(
        ErrorCode::Failed,
        format!("{} is not an application.", path.display()),
    ))
}

/// An absolute `path` names an application (Ruling 6): on macOS an `.app`
/// folder, on Windows a file ending `.exe`, `.bat` or `.cmd` (any case),
/// elsewhere a file with an execute bit.
fn is_application(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(target_os = "macos")]
    {
        meta.is_dir() && path.extension().is_some_and(|e| e == "app")
    }
    #[cfg(windows)]
    {
        meta.is_file()
            && path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                ["exe", "bat", "cmd"]
                    .iter()
                    .any(|a| e.eq_ignore_ascii_case(a))
            })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::is_application;

    /// On Windows an application is a file ending `.exe`, `.bat` or
    /// `.cmd`, in any case; a folder with that ending is not.
    #[test]
    fn an_application_is_an_exe_bat_or_cmd_file() {
        let dir = tempfile::tempdir().unwrap();
        for (name, app) in [
            ("editor.exe", true),
            ("editor.BAT", true),
            ("editor.Cmd", true),
            ("editor.txt", false),
            ("editor", false),
        ] {
            let p = dir.path().join(name);
            std::fs::write(&p, b"").unwrap();
            assert_eq!(is_application(&p), app, "{name}");
        }
        let folder = dir.path().join("folder.exe");
        std::fs::create_dir(&folder).unwrap();
        assert!(!is_application(&folder));
        assert!(!is_application(&dir.path().join("missing.exe")));
    }
}

/// The one selected event, or `None` (`M/RegionCommands.swift:410-413`).
fn one_region(d: &DocumentModel) -> Option<u64> {
    match d.acted_selection().events.as_slice() {
        [only] => Some(*only),
        _ => None,
    }
}

/// `region.open_external` and `region.reload_external` on the channel
/// (`runExternal`, `M/RegionCommands.swift:415-449`), also Open for keys
/// and surface buttons: never a dialog. Open answers "editing <copy>";
/// Reload answers its import job (`Ran::job`), or "unchanged".
fn run_external(
    id: &str,
    args: &[(String, ArgValue)],
    d: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    let Some(region) = one_region(d) else {
        return Err(unavailable(ONE_REGION_MESSAGE));
    };
    if d.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    if d.normalizing() {
        return Err(running());
    }
    if id == RELOAD_EXTERNAL {
        return match d.external_reload(region, false) {
            ExternalOutcome::Importing(job) => Ok(Ran {
                job: Some(job),
                ..ran(d)
            }),
            ExternalOutcome::Unchanged => {
                d.set_status(Some("unchanged".into()));
                Ok(ran(d))
            }
            ExternalOutcome::Unavailable(why) => Err(unavailable(&why)),
            ExternalOutcome::Busy(why) => Err(ControlError::new(ErrorCode::Busy, why)),
            ExternalOutcome::Failed(why) => Err(ControlError::new(ErrorCode::Failed, why)),
        };
    }
    let arg = match args.iter().find(|(n, _)| n == "app") {
        None => None,
        Some((_, ArgValue::Text(t))) => Some(t.as_str()),
        Some(_) => return Err(ControlError::params(id, "`app` must be a path")),
    };
    let app = editor_app(arg, &d.region_prefs.editor)?;
    let path = d
        .external_open(region, app.as_deref())
        .map_err(|e| thrown(&e, OPEN_FAILED_TITLE))?;
    d.set_status(Some(format!("editing {path}")));
    Ok(ran(d))
}

/// The Region menu's two items (`runMenu`, `M/RegionCommands.swift:
/// 451-480`). Open with no editor chosen asks for one (the
/// [`CHOOSE_EDITOR_DIALOG`]; Ruling 9). Reload's import shows its banner
/// and a failure's alert, as any job; a refusal is an alert titled for
/// the item; `unavailable` and `busy` go to the status line. Open shows
/// "editing <copy>" as the key does.
fn menu_external(id: &str, d: &mut DocumentModel) -> Result<Ran, ControlError> {
    let Some(region) = one_region(d) else {
        return Err(status(d, unavailable(ONE_REGION_MESSAGE)));
    };
    if d.gesture_open() {
        return Err(status(d, unavailable(GESTURE_OPEN)));
    }
    if d.normalizing() {
        return Err(status(d, running()));
    }
    if id == RELOAD_EXTERNAL {
        return match d.external_reload(region, true) {
            ExternalOutcome::Importing(job) => Ok(Ran {
                job: Some(job),
                ..ran(d)
            }),
            ExternalOutcome::Unchanged => {
                d.set_status(Some(UNCHANGED_MESSAGE.into()));
                Ok(ran(d))
            }
            ExternalOutcome::Failed(why) => {
                d.alert = Some(AlertItem::new(RELOAD_FAILED_TITLE, why.clone()));
                Err(ControlError::new(ErrorCode::Failed, why))
            }
            ExternalOutcome::Unavailable(why) => Err(status(d, unavailable(&why))),
            ExternalOutcome::Busy(why) => Err(status(d, ControlError::new(ErrorCode::Busy, why))),
        };
    }
    if d.region_prefs.editor == ExternalEditorChoice::None {
        return Err(ControlError::dialog(CHOOSE_EDITOR_DIALOG, &["app"]));
    }
    let app = editor_app(None, &d.region_prefs.editor).inspect_err(|e| {
        d.alert = Some(AlertItem::new(OPEN_FAILED_TITLE, e.message.clone()));
    })?;
    match d.external_open(region, app.as_deref()) {
        Ok(path) => {
            d.set_status(Some(format!("editing {path}")));
            Ok(ran(d))
        }
        Err(e) => {
            d.alert = Some(AlertItem::from_error(&e, OPEN_FAILED_TITLE));
            Err(thrown(&e, OPEN_FAILED_TITLE))
        }
    }
}

/// A refusal the status line shows, returned.
fn status(d: &mut DocumentModel, e: ControlError) -> ControlError {
    d.set_status(Some(e.message.clone()));
    e
}

/// `dialog_required` for Normalize…, answered by `peak_db`.
fn normalize_dialog() -> ControlError {
    ControlError::dialog(NORMALIZE_TITLE, &["peak_db"])
}

/// Audio › Crossfade: the stamped default length, or the overlap if
/// shorter, equal power, as one edit (`M/RegionCommands.swift:163-172`).
fn menu_crossfade(d: &mut DocumentModel) -> Result<Ran, ControlError> {
    if d.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    let Some((row, _)) = crossfade_target(d) else {
        return Err(unavailable(NO_CROSSFADE_TARGET));
    };
    let frames = frames_for_ms(d.region_prefs.crossfade_ms, &row, d);
    let edit = AudioEdit::Crossfade {
        event: row.id,
        length: CrossfadeLengthRow::UpTo { frames },
        shape: FadeShapeRow::EqualPower,
    };
    if !d.edit(EditCommand::Audio { edit }) {
        return Err(refusal(d, CROSSFADE_REFUSED));
    }
    Ok(ran(d))
}

/// Audio › Remove Crossfade: the fade in stays as a plain one
/// (`M/RegionCommands.swift:175-183`).
fn menu_remove_crossfade(d: &mut DocumentModel) -> Result<Ran, ControlError> {
    if d.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    let Some((row, _)) = crossfade_target(d).filter(|t| t.0.crossfade) else {
        return Err(unavailable(NO_CROSSFADE_MESSAGE));
    };
    let edit = AudioEdit::RemoveCrossfade { event: row.id };
    if !d.edit(EditCommand::Audio { edit }) {
        return Err(refusal(d, REMOVE_CROSSFADE_REFUSED));
    }
    Ok(ran(d))
}

/// `region.crossfade` and `region.remove_crossfade` on the channel
/// (`M/RegionCommands.swift:191-268`): the ids name the later region, or
/// none name the selection's. Bad arguments are `invalid_params` before
/// any edit; the core's refusals `failed`; a drag or no target
/// `unavailable`. Never a dialog.
fn run_channel(
    id: &str,
    args: &[(String, ArgValue)],
    d: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    let bad = |param: &str, why: &str| ControlError::params(id, format!("`{param}` {why}"));
    for name in ["seq", "lane", "event", "length_ms", "shape"] {
        if args.iter().filter(|(n, _)| n == name).count() > 1 {
            return Err(bad(name, "is given more than once"));
        }
    }
    check_names(id, args)?;
    ids_together(args).map_err(|missing| bad(missing, IDS_MISSING))?;
    let mut length_ms = None;
    let mut shape_row = FadeShapeRow::EqualPower;
    if id == CROSSFADE {
        if has(args, "length_ms") {
            let ms = text_arg(args, "length_ms").and_then(parse_length_ms);
            let Some(ms) = ms else {
                return Err(bad(
                    "length_ms",
                    "must be text for milliseconds more than 0 and at most 3600000, like \"12.5\"",
                ));
            };
            length_ms = Some(ms);
        }
        if has(args, "shape") {
            let Some(s) = text_arg(args, "shape").and_then(shape) else {
                return Err(bad("shape", SHAPES));
            };
            shape_row = s;
        }
    }
    let row = if has(args, "event") {
        let (seq, lane, event) = id_args(args).map_err(|(p, why)| bad(p, why))?;
        if !d.lane_rows(seq).iter().any(|l| l.id == lane) {
            return Err(bad("lane", "names no track of that sequence"));
        }
        let rows = d.lane_events(seq, lane);
        let Some(row) = rows
            .iter()
            .find(|e| e.id == event && e.kind == EventKindRow::AudioRegion)
        else {
            return Err(bad(
                "event",
                "must be an audio region on that track's active take",
            ));
        };
        if d.gesture_open() {
            return Err(unavailable(GESTURE_OPEN));
        }
        if d.normalizing() {
            return Err(running());
        }
        row.clone()
    } else {
        if d.gesture_open() {
            return Err(unavailable(GESTURE_OPEN));
        }
        if d.normalizing() {
            return Err(running());
        }
        let Some((row, _)) = crossfade_target(d) else {
            return Err(unavailable(NO_CROSSFADE_TARGET));
        };
        if id == REMOVE_CROSSFADE && !row.crossfade {
            return Err(unavailable(NO_CROSSFADE_MESSAGE));
        }
        row
    };
    // Gap slice Task 14: the explicit form (the ids, and for a crossfade
    // its `length_ms`) builds through the translator table, as
    // Co-Producer's preview does; without `length_ms` the default comes
    // from Settings, which the table cannot read.
    if crate::translated_commands::names_targets(id, args) {
        let title = if id == CROSSFADE {
            "Crossfade Failed"
        } else {
            "Remove Crossfade Failed"
        };
        return crate::translated_commands::explicit_titled(id, args, d, title);
    }
    let (edit, title) = if id == CROSSFADE {
        let length = match length_ms {
            Some(ms) => CrossfadeLengthRow::Frames {
                frames: frames_for_ms(ms, &row, d),
            },
            None => CrossfadeLengthRow::UpTo {
                frames: frames_for_ms(d.region_prefs.crossfade_ms, &row, d),
            },
        };
        let edit = AudioEdit::Crossfade {
            event: row.id,
            length,
            shape: shape_row,
        };
        (edit, "Crossfade Failed")
    } else {
        let edit = AudioEdit::RemoveCrossfade { event: row.id };
        (edit, "Remove Crossfade Failed")
    };
    let result = d.session().edit(EditCommand::Audio { edit });
    d.apply_result(result).map_err(|e| thrown(&e, title))?;
    Ok(ran(d))
}

/// `region.set_fade_shape` (`M/RegionCommands.swift:281-330`): `fade`
/// ("in" or "out") of the region the ids name, or of the one selected
/// audio region, takes `shape`; both lengths are kept. Answers
/// "Fade In: S-Curve". Bad arguments are `invalid_params`, an id that
/// names nothing `unknown_id`, a crossfaded start `failed`, all before
/// any edit.
fn run_set_fade_shape(
    args: &[(String, ArgValue)],
    d: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    let id = SET_FADE_SHAPE;
    let bad = |param: &str, why: &str| ControlError::params(id, format!("`{param}` {why}"));
    let names = ["seq", "lane", "event", "fade", "shape"];
    if let Some((other, _)) = args.iter().find(|(n, _)| !names.contains(&n.as_str())) {
        let name: String = other.chars().take(64).collect();
        return Err(bad(&name, &format!("is not a parameter of {id}")));
    }
    for name in names {
        if args.iter().filter(|(n, _)| n == name).count() > 1 {
            return Err(bad(name, "is given more than once"));
        }
    }
    ids_together(args).map_err(|missing| bad(missing, IDS_MISSING))?;
    if !has(args, "fade") {
        return Err(bad("fade", "is missing: in or out"));
    }
    let fade_in = match text_arg(args, "fade") {
        Some("in") => true,
        Some("out") => false,
        _ => return Err(bad("fade", "is in or out")),
    };
    if !has(args, "shape") {
        return Err(bad(
            "shape",
            "is missing: linear, equal_power, exponential or s_curve",
        ));
    }
    let shape_text = text_arg(args, "shape").unwrap_or_default();
    let Some(new_shape) = shape(shape_text) else {
        return Err(bad("shape", SHAPES));
    };
    let row = if has(args, "event") {
        let (seq, lane, event) = id_args(args).map_err(|(p, why)| bad(p, why))?;
        if !d.lane_rows(seq).iter().any(|l| l.id == lane) {
            return Err(ControlError::new(
                ErrorCode::UnknownId,
                format!("{id}: `lane` names no track of that sequence"),
            ));
        }
        let rows = d.lane_events(seq, lane);
        let Some(row) = rows.iter().find(|e| e.id == event) else {
            return Err(ControlError::new(
                ErrorCode::UnknownId,
                format!("{id}: `event` names no event on that track's active take"),
            ));
        };
        if row.kind != EventKindRow::AudioRegion {
            return Err(bad("event", "must be an audio region"));
        }
        if d.gesture_open() {
            return Err(unavailable(GESTURE_OPEN));
        }
        if d.normalizing() {
            return Err(running());
        }
        row.clone()
    } else {
        if d.gesture_open() {
            return Err(unavailable(GESTURE_OPEN));
        }
        if d.normalizing() {
            return Err(running());
        }
        selected_region(d).ok_or_else(|| unavailable(ONE_REGION_MESSAGE))?
    };
    if fade_in && row.crossfade {
        return Err(ControlError::new(ErrorCode::Failed, CROSSFADED_START));
    }
    let mut new_in = row.fade_in;
    let mut new_out = row.fade_out;
    if fade_in {
        new_in.shape = new_shape;
    } else {
        new_out.shape = new_shape;
    }
    if new_in != row.fade_in || new_out != row.fade_out {
        // The explicit form (`seq`, `lane` and `event` given) builds
        // through the translator table, as Co-Producer's preview does.
        if crate::translated_commands::names_targets(id, args) {
            crate::translated_commands::explicit(id, args, d)?;
        } else {
            let edit = AudioEdit::SetFades {
                event: row.id,
                fade_in: new_in,
                fade_out: new_out,
            };
            let result = d.session().edit(EditCommand::Audio { edit });
            d.apply_result(result)
                .map_err(|e| thrown(&e, "Set Fade Shape Failed"))?;
        }
    }
    let title = FADE_SHAPES
        .iter()
        .find(|(s, _)| *s == new_shape)
        .map_or(shape_text, |(_, t)| *t);
    let which = if fade_in { "Fade In" } else { "Fade Out" };
    d.set_status(Some(format!("{which}: {title}")));
    Ok(ran(d))
}

// Arguments.

fn has(args: &[(String, ArgValue)], name: &str) -> bool {
    args.iter().any(|(n, _)| n == name)
}

/// Swift `args.text(name)`: the first `name`'s text, if it is text.
fn text_arg<'a>(args: &'a [(String, ArgValue)], name: &str) -> Option<&'a str> {
    match args.iter().find(|(n, _)| n == name) {
        Some((_, ArgValue::Text(t))) => Some(t),
        _ => None,
    }
}

/// Swift `MpeCommands.id`: a whole number from 0.
fn id_arg(args: &[(String, ArgValue)], name: &str) -> Option<u64> {
    match args.iter().find(|(n, _)| n == name) {
        Some((_, ArgValue::Int(i))) => u64::try_from(*i).ok(),
        _ => None,
    }
}

/// `seq`, `lane` and `event` together or none: the first one missing.
fn ids_together(args: &[(String, ArgValue)]) -> Result<(), &'static str> {
    let names = ["seq", "lane", "event"];
    let given = names.iter().filter(|n| has(args, n)).count();
    if given == 0 || given == names.len() {
        return Ok(());
    }
    Err(names.into_iter().find(|n| !has(args, n)).unwrap_or("event"))
}

/// The three ids, or the first bad one and why.
fn id_args(args: &[(String, ArgValue)]) -> Result<(u64, u64, u64), (&'static str, &'static str)> {
    let seq = id_arg(args, "seq").ok_or(("seq", "must be a sequence ID"))?;
    let lane = id_arg(args, "lane").ok_or(("lane", "must be a track ID"))?;
    let event = id_arg(args, "event").ok_or(("event", "must be a region ID"))?;
    Ok((seq, lane, event))
}

/// A running Normalize holds the channel's own edits off (slice 10g
/// Ruling 2), as `change` does the others.
fn running() -> ControlError {
    ControlError::new(ErrorCode::Busy, NORMALIZE_RUNNING)
}

fn unavailable(message: &str) -> ControlError {
    ControlError::new(ErrorCode::Unavailable, message)
}

/// A refused edit: the status line's words, else `fallback`.
fn refusal(d: &DocumentModel, fallback: &str) -> ControlError {
    let message = d.status().filter(|s| !s.is_empty()).unwrap_or(fallback);
    ControlError::new(ErrorCode::Failed, message)
}
