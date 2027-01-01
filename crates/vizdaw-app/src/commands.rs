//! The document commands the menus, keys and control channel share: Undo,
//! Redo, the Track menu and the transport (Swift: `TrackCommands`,
//! `TransportCommands`, and the arms of `ControlCommands`). Recording and
//! open-drag refusals come with those features. A transport command reads
//! the transport fresh from the session, as Swift polls first.

use core_control::registry::{self, ArgValue};
use core_control::{ControlError, ErrorCode};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::selection::TickRange;
use vizdaw_ffi::session::{RECORDING_LANES, RECORDING_LOOP};
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::tracks::TrackKindRow;

use vizdaw_ffi::automation::automation_suspended;

use crate::alerts::error_message;
pub use crate::clipboard::CLIPBOARD_COMMANDS;
pub use crate::destination_commands::DESTINATION_COMMANDS;
use crate::document::DocumentModel;
pub use crate::drum_grid::{DRUM_COMMANDS, drum_enabled, drum_is_on, run_drum};
use crate::editor::{
    DetailEditorKind, DetailSlot, GESTURE_OPEN, NOTHING_TO_TEAR_OFF, NudgeDirection, Tool, TornId,
};
pub use crate::lane_inputs::LANE_INPUT_COMMANDS;
use crate::list::MapChange;
pub use crate::media_pool::MEDIA_POOL_COMMANDS;
use crate::mixer::commands::{SUSPEND, mode_of, suspend};
pub use crate::modify_commands::MODIFY_COMMANDS;
use crate::prefs::Prefs;
use crate::references::NEEDS_RANGE;
pub use crate::region_commands::REGION_COMMANDS;
use crate::region_commands::SET_FADE_SHAPE;
use crate::select_modify::model::HIDDEN_SELECTION;
use crate::step_entry::STEP_COMMANDS;
pub use crate::take_commands::TAKE_COMMANDS;
pub use crate::track_routing::ROUTING_COMMANDS;
use crate::transport_bar::TransportLayout;
use crate::transport_fields::{READOUT_RECORDING, TransportField, readout_refusal};

/// The registry IDs `run` handles.
pub const DOCUMENT_COMMANDS: &[&str] = &[
    "edit.undo",
    "edit.redo",
    "edit.split_at_playhead",
    "edit.join",
    "edit.mute_regions",
    "edit.loop_regions",
    "edit.rename_region",
    "edit.cut",
    "edit.copy",
    "edit.paste",
    "edit.duplicate",
    "edit.repeat",
    "edit.select_all",
    "automation.thin_low",
    "automation.thin_medium",
    "automation.thin_high",
    "track.new_audio",
    "track.new_instrument",
    "track.new_midi",
    "track.duplicate",
    "track.delete",
    "track.rename",
    "track.bounce_in_place",
    "region.bounce_in_place",
    "track.make_mine",
    "track.select_previous",
    "track.select_next",
    "track.hide",
    "track.show_all_hidden",
    "track.lock",
];

/// The tool an `editors.tool_…` command picks.
fn tool_of(id: &str) -> Option<Tool> {
    let name = id.strip_prefix("editors.tool_")?;
    Tool::ALL.into_iter().find(|t| t.name() == name)
}

/// The commands that select the track above or below.
pub const TRACK_STEPS: &[&str] = &["track.select_previous", "track.select_next"];

/// The registry IDs of the editor commands `run` handles (the detail pane,
/// the bottom pane that holds it, the grid and the nudges). The menus, keys
/// and channel route them once their views exist.
pub const EDITOR_COMMANDS: &[&str] = &[
    "editors.snap",
    "editors.tool_arrow",
    "editors.tool_pencil",
    "editors.tool_eraser",
    "editors.tool_split",
    "editors.piano_roll",
    "editors.list",
    "editors.strip_chart",
    "editors.drum_grid",
    "editors.step_editor",
    "editors.piano_roll_window",
    "editors.list_window",
    "editors.strip_chart_window",
    "editors.drum_grid_window",
    "editors.step_editor_window",
    "editors.close_detail",
    "editors.insert_event",
    "editors.nudge_earlier",
    "editors.nudge_later",
    "editors.nudge_up",
    "editors.nudge_down",
];

/// The registry IDs of the View menu's commands `run` handles: the main
/// views, the pane toggles, `ui.pane`, the arrange view's tempo and
/// automation lanes (key-only) and Editors › Audio Editor (⌘5;
/// Swift `ViewCommands`, `M/ViewCommands.swift:16-17`).
pub const VIEW_COMMANDS: &[&str] = &[
    "ui.view_arrange",
    "ui.view_mix",
    "ui.toggle_left",
    "ui.toggle_bottom",
    "ui.toggle_right",
    "ui.pane",
    "ui.tempo_lane",
    "ui.automation_lane",
    "ui.track_height",
    "editors.audio_editor",
];

/// The registry IDs of the mixer's commands `run` handles: the Mixer
/// window (the UI opens it, see [`Ran::open_mixer_window`]), the channel's
/// automation commands, the Automation menu's modes, New Bus, the strip
/// edits, the plug-in edits, Set Track Instrument and New Plug-in
/// Instrument Track, the strip colour, Make Mine on a Co-Producer strip,
/// the group and VCA edits (registry `GROUP_IDS`) and a MIDI strip's mix.
pub const MIXER_COMMANDS: &[&str] = &[
    "window.mixer",
    "automation.set_mode",
    "automation.gesture",
    "automation.release_all",
    "automation.mode.off",
    "automation.mode.read",
    "automation.mode.touch",
    "automation.mode.latch",
    "automation.mode.write",
    "automation.mode.trim",
    "mixer.new_bus",
    "mixer.set_strip",
    "mixer.set_output",
    "mixer.add_send",
    "mixer.set_send",
    "mixer.remove_send",
    "mixer.add_insert",
    "mixer.remove_insert",
    "mixer.move_insert",
    "mixer.set_bypass",
    "mixer.set_eq",
    "mixer.set_sidechain",
    "mixer.replace_insert",
    "mixer.set_param",
    "mixer.load_preset",
    "mixer.save_preset",
    "mixer.rename_preset",
    "mixer.delete_preset",
    "track.set_instrument",
    "track.new_plugin_instrument",
    "mixer.remove_bus",
    "mixer.set_colour",
    "mixer.make_mine",
    "mixer.new_group",
    "mixer.rename_group",
    "mixer.set_group_colour",
    "mixer.add_to_group",
    "mixer.remove_from_group",
    "mixer.set_group_links",
    "mixer.delete_group",
    "mixer.new_vca",
    "mixer.rename_vca",
    "mixer.set_vca_colour",
    "mixer.assign_vca",
    "mixer.unassign_vca",
    "mixer.set_vca",
    "mixer.delete_vca",
    "mixer.reset_loudness",
    "destination.set_midi_mix",
];

/// The Editors menu's Open … in Window commands (⌥⌘1–⌥⌘4, ⌥⌘6) and the editor
/// each opens (`M/ControlCommands.swift:291`, `S/AppCommands.swift:206-212`).
pub const WINDOW_COMMANDS: [(&str, DetailEditorKind); 5] = [
    ("editors.piano_roll_window", DetailEditorKind::PianoRoll),
    ("editors.list_window", DetailEditorKind::List),
    ("editors.strip_chart_window", DetailEditorKind::StripChart),
    ("editors.drum_grid_window", DetailEditorKind::DrumGrid),
    ("editors.step_editor_window", DetailEditorKind::StepEditor),
];

/// The Editors menu's ⌘1–⌘4 and ⌘6, and the editor each shows
/// (`M/ControlCommands.swift:287-290`).
const DETAIL_COMMANDS: [(&str, DetailEditorKind); 5] = [
    ("editors.piano_roll", DetailEditorKind::PianoRoll),
    ("editors.list", DetailEditorKind::List),
    ("editors.strip_chart", DetailEditorKind::StripChart),
    ("editors.drum_grid", DetailEditorKind::DrumGrid),
    ("editors.step_editor", DetailEditorKind::StepEditor),
];

const NO_DETAIL: &str = "No detail editor is open.";
const NO_LIST: &str = "Insert Event needs a list editor that has the keyboard.";
/// The nudges' refusals (`M/ControlCommands.swift:643-647`).
const NUDGE_NEEDS: &str = "Nudge needs selected events and no text being edited.";
const NUDGE_REFUSED: &str = "The nudge was refused.";

/// The registry IDs of the transport commands `run` handles: the keys,
/// Record and its loop passes, the record modes, the click, arming, the
/// field keys and the locators (Swift `TransportCommands.ids`).
pub const TRANSPORT_COMMANDS: &[&str] = &[
    "transport.play_stop",
    "transport.stop",
    "transport.play",
    "transport.play_selection",
    "transport.play_from_selection",
    "transport.play_from_edit_in",
    "transport.scrub",
    "transport.return_to_start",
    "transport.rewind",
    "transport.fast_forward",
    "transport.previous_marker",
    "transport.next_marker",
    "transport.loop",
    "transport.set_loop_range",
    "transport.clear_loop_range",
    "transport.loop_to_selection",
    "transport.insert_tempo",
    "transport.insert_meter",
    TAP_TEMPO,
    "transport.go_position",
    "transport.go_edit_in",
    "transport.record",
    "record.keep_pass",
    "record.discard_pass",
    "transport.overdub",
    "transport.punch",
    "transport.click",
    "transport.set_click_level",
    "transport.set_click_mode",
    "transport.arm_previous",
    "transport.arm_next",
    "transport.go_punch",
    "locator.go_0",
    "locator.set_0",
    "locator.clear_0",
    "locator.go_1",
    "locator.set_1",
    "locator.clear_1",
    "locator.go_2",
    "locator.set_2",
    "locator.clear_2",
    "locator.go_3",
    "locator.set_3",
    "locator.clear_3",
    "locator.go_4",
    "locator.set_4",
    "locator.clear_4",
    "locator.go_5",
    "locator.set_5",
    "locator.clear_5",
    "locator.go_6",
    "locator.set_6",
    "locator.clear_6",
    "locator.go_7",
    "locator.set_7",
    "locator.clear_7",
    "locator.go_8",
    "locator.set_8",
    "locator.clear_8",
    "locator.go_9",
    "locator.set_9",
    "locator.clear_9",
    "transport.set_overdub",
    "transport.set_punch",
    "locator.set",
    "locator.clear",
];

/// The layout's marks and record modes by name (gap slice Task 17): the
/// channel gives every value, so no key or text field is in the way.
const NAMED_MARKS: &[&str] = &[
    "transport.set_overdub",
    "transport.set_punch",
    "locator.set",
    "locator.clear",
];

/// The record commands only the channel sends (Swift `ControlCommands`'
/// arms): Record Options, recovery, the marker chores, MIDI injection, and
/// the tempo, meter and marker edits (gap slice Task 11), chores too.
/// `run` handles them; see `record::run_record`.
pub const RECORD_COMMANDS: &[&str] = &[
    "record.set",
    "record.recover",
    "marker.add",
    "marker.rename",
    "marker.remove",
    "midi.inject",
    "marker.move",
    "transport.set_tempo",
    "transport.set_meter",
    "transport.remove_tempo",
    "transport.remove_meter",
];

/// The click's three commands: Click toggles it; the level and mode take
/// their argument from the channel. Project settings, one undo step each.
const CLICK_COMMANDS: &[&str] = &[
    "transport.click",
    "transport.set_click_level",
    "transport.set_click_mode",
];

/// What a key or menu item of a click setting says: it has no argument.
pub const CLICK_LEVEL_NEEDS: &str = "Click Level needs a level, such as -12 dB.";
pub const CLICK_MODE_NEEDS: &str = "Click Mode needs a mode: play_and_record or record_only.";
/// Arming moved nothing and the core said nothing.
pub const ARM_DID_NOT_MOVE: &str = "Record arm did not move.";

/// The registry IDs `run_app` handles: app-wide, so they need no document.
pub const APP_COMMANDS: &[&str] = &[
    "ui.set_transport_bar",
    "ui.reset_transport_bar",
    "ui.customize_transport",
    "automation.suspend",
    "audio.set",
    "ui.theme",
];

/// The loop range commands (slice s88 Task 10). They have no key of
/// their own, so a text field never holds them.
const LOOP_RANGE_COMMANDS: &[&str] = &[
    "transport.set_loop_range",
    "transport.clear_loop_range",
    "transport.loop_to_selection",
];

/// Insert Tempo Change and Insert Meter Change (slice s88 Task 10b). They
/// have no key of their own, so a text field never holds them.
const MAP_CHANGE_COMMANDS: &[&str] = &["transport.insert_tempo", "transport.insert_meter"];
/// Tap Tempo: one tap, now. The window times a key's and a learned MIDI
/// message's itself.
pub const TAP_TEMPO: &str = "transport.tap_tempo";
/// An insert refused with no word from the core.
const MAP_CHANGE_REFUSED: &str = "The change was refused.";

/// What a key bound to Set Loop Range says: it has no range to give.
pub const LOOP_RANGE_NEEDS: &str = "Set Loop Range needs a start and an end.";
/// Set Loop Range with its ends the wrong way round, or equal.
pub const LOOP_END_FIRST: &str = "End must be after Start.";
/// A loop range edit refused with no word from the core.
const LOOP_RANGE_REFUSED: &str = "The loop range was refused.";

/// Why a bare transport key does nothing while a field is typed in.
pub const TEXT_FIELD_HAS_KEYBOARD: &str = "A text field has the keyboard.";
const NO_PLAY_SEQUENCE: &str = "Select a sequence to play.";
const NOT_YET: &str = "Scrubbing is not available yet.";
const NO_SELECTION: &str = "Select something in the shown sequence first.";
const NO_EDIT_IN: &str = "Set an edit-in point (select a time range) first.";

pub(crate) const NO_SEQUENCE: &str = "Select a sequence first.";
pub(crate) const NO_TRACK: &str = "Select a track in the arrangement first.";
/// What the status line says after a MIDI track is made with no destination.
const NO_MIDI_DESTINATION_YET: &str =
    "No external MIDI destination yet: choose one in the track's destination menu.";

/// What a command left behind, for the channel's reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    /// The undo label afterwards.
    pub undo: Option<String>,
    /// The status line afterwards.
    pub status: Option<String>,
    /// A transport field the UI is to focus (Go to Position, Go to Edit In).
    pub focus: Option<FieldFocus>,
    /// The UI is to open this document's Mixer window, or bring it to the
    /// front (`window.mixer`).
    pub open_mixer_window: bool,
    /// The UI is to show this document's Select and Modify panel, or
    /// bring it to the front (a Modify menu task).
    pub open_modify_panel: bool,
    /// The UI is to open this editor window, or bring it to the front
    /// (an Open … in Window command).
    pub open_editor_window: Option<TornId>,
    /// The job the command started, which the channel answers when it
    /// ends, as `media.import`'s (Reload External Edit).
    pub job: Option<u64>,
    /// The UI is to open this document's Media Pool window, or bring it to
    /// the front (`window.media_pool`).
    pub open_media_pool: bool,
    /// The UI is to open this file in the composer's own editor, off the UI
    /// thread (Window › Song Notes; the channel never sets it).
    pub open_notes: Option<String>,
    /// The Co-Producer switch went off: the caller ends every request and
    /// makes every open approval sheet a no (Swift `didTurnOff`).
    pub did_turn_off: bool,
}

/// A transport bar field a command asks the UI to focus. The UI answers
/// `unavailable` "The window shows no transport fields." when the bar is
/// folded or absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldFocus {
    Position,
    EditIn,
    /// Go to Punch Fields: Punch In.
    Punch,
}

impl FieldFocus {
    /// The field that takes the keyboard.
    pub fn field(self) -> TransportField {
        match self {
            FieldFocus::Position => TransportField::Position,
            FieldFocus::EditIn => TransportField::EditIn,
            FieldFocus::Punch => TransportField::PunchIn,
        }
    }
}

/// A locator command's operation (`go`, `set`, `clear`) and number.
pub fn locator(id: &str) -> Option<(&str, usize)> {
    let rest = id.strip_prefix("locator.")?;
    let (op, n) = rest.rsplit_once('_')?;
    Some((op, n.parse().ok()?))
}

/// Runs an app-wide command (`APP_COMMANDS`) with the channel's `args`
/// against the preferences; no document is needed.
pub fn run_app(
    id: &str,
    args: &[(String, ArgValue)],
    prefs: &mut Prefs,
) -> Result<Ran, ControlError> {
    let status = |s: &str| Ran {
        undo: None,
        status: Some(s.into()),
        focus: None,
        open_mixer_window: false,
        open_modify_panel: false,
        open_editor_window: None,
        job: None,
        open_media_pool: false,
        open_notes: None,
        did_turn_off: false,
    };
    let write = |r: Result<(), String>| r.map_err(failed);
    match id {
        "ui.set_transport_bar" => {
            check_names(id, args)?;
            let Some((_, ArgValue::Text(items))) = args.iter().find(|(n, _)| n == "items") else {
                return Err(ControlError::params(
                    id,
                    "`items` lists the bar's items, such as \"cluster,loop\"",
                ));
            };
            let layout = TransportLayout::parse(items).map_err(|m| ControlError::params(id, m))?;
            write(prefs.set_transport_bar(&layout))?;
            Ok(status(&format!(
                "transport bar: {} items",
                layout.items.len()
            )))
        }
        // The View menu's sheet; over the channel it only asks for it.
        "ui.customize_transport" => Err(ControlError::dialog("Customize Transport Bar", &[])),
        "ui.reset_transport_bar" => {
            check_names(id, args)?;
            write(prefs.reset_transport_bar())?;
            Ok(status("transport bar: the default"))
        }
        SUSPEND => {
            suspend(args)?;
            Ok(Ran {
                undo: None,
                status: None,
                focus: None,
                open_mixer_window: false,
                open_modify_panel: false,
                open_editor_window: None,
                job: None,
                open_media_pool: false,
                open_notes: None,
                did_turn_off: false,
            })
        }
        _ => Err(ControlError::new(
            ErrorCode::UnknownId,
            format!("There is no command {id}."),
        )),
    }
}

fn kind_of(id: &str) -> Option<TrackKindRow> {
    match id {
        "track.new_audio" => Some(TrackKindRow::Audio),
        "track.new_instrument" => Some(TrackKindRow::Instrument),
        "track.new_midi" => Some(TrackKindRow::Midi),
        _ => None,
    }
}

/// The File menu's commands, in menu order (Swift `AppCommands`'s File
/// groups; `media.convert` is the banner's, not a menu item).
pub const FILE_COMMANDS: &[&str] = &[
    "file.new",
    "file.open",
    "file.open_copy",
    "media.import",
    "file.import_midi",
    "file.import_dawproject",
    "file.import_aaf",
    "file.import_stems",
    "file.create_demo",
    "file.create_demo_audio",
    "file.close",
    "file.save",
    "file.save_as",
    "file.project_settings",
    "file.bounce",
    "file.export_dawproject",
    "file.export_aaf",
    "file.export_midi",
    "file.export_midi_clip",
    "file.export_for_daw",
    "file.interchange_report",
    "media.relink",
];

/// Whether File menu item `id` is enabled with `doc` the front document
/// (Swift `AppCommands`): the new projects, the opens, Import Project,
/// Import Stems Folder… and Close always; Open Co-Producer Copy… when the
/// project is saved and has copies; Last Import or Export Report… when the
/// UI has a report; Relink Media… when an item is relinkable and no merge is
/// held; the rest with a document.
pub fn file_enabled(id: &str, doc: Option<&DocumentModel>) -> bool {
    match id {
        "file.new"
        | "file.open"
        | "file.import_dawproject"
        | "file.import_aaf"
        | "file.import_stems"
        | "file.create_demo"
        | "file.create_demo_audio"
        | "file.close" => true,
        "file.open_copy" => doc.is_some_and(DocumentModel::has_copies),
        "file.interchange_report" => doc.is_some_and(|d| d.last_report().is_some()),
        "media.relink" => doc.is_some_and(|d| !d.merge_held() && !d.relinkable().is_empty()),
        _ => FILE_COMMANDS.contains(&id) && doc.is_some(),
    }
}

/// Whether `id` can run on `doc` now (its menu item is enabled).
pub fn enabled(id: &str, doc: &DocumentModel) -> bool {
    // The views and panes can change at any time; the mixer's commands
    // need only the document, the mode commands a strip selection.
    if mode_of(id).is_some() {
        return !doc.acted_strips().is_empty();
    }
    if crate::looper::is_command(id) {
        return doc.has_looper();
    }
    if id == SUSPEND
        || VIEW_COMMANDS.contains(&id)
        || MIXER_COMMANDS.contains(&id)
        || crate::view::SHOW_COMMANDS.contains(&id)
    {
        return true;
    }
    if TRANSPORT_COMMANDS.contains(&id) {
        return transport_enabled(id, doc);
    }
    if RECORD_COMMANDS.contains(&id) {
        return crate::record::record_command_enabled(id, doc);
    }
    if LANE_INPUT_COMMANDS.contains(&id) {
        return crate::lane_inputs::lane_input_enabled(doc);
    }
    if STEP_COMMANDS.contains(&id) {
        return crate::step_entry::step_enabled(id, doc);
    }
    if crate::references::SEQUENCE_COMMANDS.contains(&id) {
        return crate::references::enabled(id, doc);
    }
    if MODIFY_COMMANDS.contains(&id) {
        return crate::modify_commands::enabled(id, doc);
    }
    if is_region(id) {
        return crate::region_commands::enabled(id, doc);
    }
    if TAKE_COMMANDS.contains(&id) {
        return doc.selected_seq().is_some() && doc.selected_lane().is_some();
    }
    if MEDIA_POOL_COMMANDS.contains(&id) {
        return true;
    }
    if ROUTING_COMMANDS.contains(&id) {
        return doc.selected_seq().is_some();
    }
    if DESTINATION_COMMANDS.contains(&id) {
        return true;
    }
    if DRUM_COMMANDS.contains(&id) {
        return drum_enabled(id, doc);
    }
    if crate::step_editor::is_command(id) {
        return crate::step_editor::enabled(id, doc);
    }
    if EDITOR_COMMANDS.contains(&id) {
        return match id {
            "editors.close_detail" => doc.layout().detail.is_some(),
            "editors.insert_event" => insert_event_ready(doc),
            _ if NudgeDirection::of_command(id).is_some() => nudge_ready(doc),
            // A drag keeps the tool it began with.
            _ if tool_of(id).is_some() => !doc.gesture_open(),
            _ if core_control::pattern::EDITOR_IDS.contains(&id) => {
                DetailEditorKind::StepEditor.is_available(doc.has_pattern())
            }
            _ => true,
        };
    }
    if !DOCUMENT_COMMANDS.contains(&id) {
        return false;
    }
    match id {
        "edit.undo" => doc.tapping() || (doc.can_undo() && !doc.steps_wait()),
        "edit.redo" => doc.can_redo() && !doc.steps_wait(),
        // Midi-regions Task 12: any song with a shown sequence; a
        // playhead outside every region says so when it runs.
        "edit.split_at_playhead" => doc.selected_seq().is_some() && !doc.gesture_open(),
        // MIDI regions Task 19: two or more regions selected.
        "edit.join" => doc.selected_regions().len() >= 2 && !doc.gesture_open(),
        "edit.mute_regions" => !doc.selected_regions().is_empty() && !doc.gesture_open(),
        "edit.loop_regions" => doc.first_selected_midi_region().is_some() && !doc.gesture_open(),
        "edit.rename_region" => doc.selected_regions().len() == 1 && !doc.gesture_open(),
        _ if crate::bounce_in_place::is_command(id) => crate::bounce_in_place::enabled(id, doc),
        _ if CLIPBOARD_COMMANDS.contains(&id) => crate::clipboard::enabled(id, doc),
        _ if crate::thin::thinning_of(id).is_some() => crate::thin::enabled(doc),
        _ if crate::track_flags::is_command(id) => crate::track_flags::enabled(id, doc),
        _ if TRACK_STEPS.contains(&id) => {
            doc.visible_lanes().next().is_some() && !doc.gesture_open()
        }
        _ if kind_of(id).is_some() => doc.selected_seq().is_some(),
        "track.delete" | "track.rename" => selected_row(doc).is_some_and(|l| !l.locked),
        // Plan 8b Ruling 1: only a Co-Producer track (`M/TrackCommands.swift:61-65`).
        "track.make_mine" => {
            doc.selected_seq().is_some()
                && doc
                    .selected_lane()
                    .and_then(|l| doc.lanes().iter().find(|r| r.id == l))
                    .is_some_and(|r| r.co_producer && !r.locked)
        }
        _ => doc.selected_seq().is_some() && doc.selected_lane().is_some(),
    }
}

/// The menu and key entry: acts on the selection. Undo and Redo swallow a
/// busy core; Rename asks the UI to start the header's rename field. What
/// cannot run shows in the status line (and is returned).
pub fn perform_from_menu(id: &str, doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    perform_from_menu_in(id, doc, None)
}

/// [`perform_from_menu`] from editor window `window` (the key window), or
/// from the document window with `None`: the Editors menu's commands act
/// on that window (Ruling 2; `S/AppCommands.swift:191-213`).
pub fn perform_from_menu_in(
    id: &str,
    doc: &mut DocumentModel,
    window: Option<TornId>,
) -> Result<Ran, ControlError> {
    if id == SUSPEND {
        suspend(&[]).map_err(|e| refused(doc, e))?;
        return Ok(ran(doc));
    }
    if crate::looper::is_command(id) {
        return crate::looper::run_key(id, None, doc);
    }
    // The selection's group and VCA commands: the channel name menu's
    // implementation, or the VCA picker (mixer channel menu slice).
    if let Some(r) = crate::mixer::selection::perform_key(id, doc) {
        return r.map(|()| ran(doc)).map_err(|e| match e.dialog {
            Some(_) => e,
            None => refused(doc, e),
        });
    }
    if VIEW_COMMANDS.contains(&id) || MIXER_COMMANDS.contains(&id) {
        return run(id, &[], doc).map_err(|e| refused(doc, e));
    }
    if TRANSPORT_COMMANDS.contains(&id) {
        return transport_from_menu(id, doc);
    }
    if RECORD_COMMANDS.contains(&id) {
        return crate::record::run_record(id, &[], doc).map_err(|e| refused(doc, e));
    }
    if LANE_INPUT_COMMANDS.contains(&id) {
        return crate::lane_inputs::run_lane_input(id, &[], doc).map_err(|e| refused(doc, e));
    }
    if STEP_COMMANDS.contains(&id) {
        return crate::step_entry::run_step(id, &[], doc).map_err(|e| refused(doc, e));
    }
    if crate::references::SEQUENCE_COMMANDS.contains(&id) {
        return crate::references::run(id, &[], doc).map_err(|e| refused(doc, e));
    }
    if MODIFY_COMMANDS.contains(&id) {
        return crate::modify_commands::perform_from_menu(id, doc);
    }
    if is_region(id) {
        return crate::region_commands::perform_from_menu(id, doc);
    }
    if TAKE_COMMANDS.contains(&id) {
        return crate::take_commands::run(id, &[], doc).map_err(|e| refused(doc, e));
    }
    if MEDIA_POOL_COMMANDS.contains(&id) {
        return crate::media_pool::perform_from_menu(id, doc).map_err(|e| refused(doc, e));
    }
    // Key-only: the header's pickers run them, never the menu bar.
    if ROUTING_COMMANDS.contains(&id) {
        return Err(unavailable(&format!("There is no command {id}.")));
    }
    if DESTINATION_COMMANDS.contains(&id) {
        return Err(unavailable(&format!("There is no command {id}.")));
    }
    if DRUM_COMMANDS.contains(&id) {
        return run_drum(id, &[], doc).map_err(|e| refused(doc, e));
    }
    // What the app does not offer yet does nothing, and says nothing.
    if core_control::pattern::is_hidden(id, doc.has_pattern()) {
        return Err(unavailable(&format!("There is no command {id}.")));
    }
    if crate::step_editor::is_command(id) {
        return crate::step_editor::run_key(id, doc, window).map_err(|e| match e.dialog {
            Some(_) => e,
            None => refused(doc, e),
        });
    }
    if EDITOR_COMMANDS.contains(&id) {
        return run_editor(id, &[], doc, window).map_err(|e| refused(doc, e));
    }
    if !DOCUMENT_COMMANDS.contains(&id) {
        return Err(unavailable(&format!("There is no command {id}.")));
    }
    if id == crate::region_commands::SPLIT_AT_PLAYHEAD_ID {
        return crate::region_commands::run_split_at_playhead(&[], doc)
            .map_err(|e| refused(doc, e));
    }
    if id == crate::region_commands::JOIN_ID {
        return crate::region_commands::run_join(&[], doc).map_err(|e| refused(doc, e));
    }
    if id == crate::region_commands::MUTE_REGIONS_ID {
        return crate::region_commands::run_mute_regions(&[], doc).map_err(|e| refused(doc, e));
    }
    if id == crate::region_commands::LOOP_REGIONS_ID {
        return crate::region_commands::run_loop_regions(&[], doc).map_err(|e| refused(doc, e));
    }
    if id == crate::region_commands::RENAME_REGION_ID {
        return crate::region_commands::run_rename_region(&[], doc).map_err(|e| match e.dialog {
            Some(_) => e,
            None => refused(doc, e),
        });
    }
    if crate::bounce_in_place::is_command(id) {
        return crate::bounce_in_place::run(id, &[], doc).map_err(|e| match e.dialog {
            Some(_) => e,
            None => refused(doc, e),
        });
    }
    if CLIPBOARD_COMMANDS.contains(&id) {
        return crate::clipboard::run(id, &[], doc).map_err(|e| match e.dialog {
            Some(_) => e,
            None => refused(doc, e),
        });
    }
    if crate::thin::thinning_of(id).is_some() {
        return crate::thin::run(id, &[], doc).map_err(|e| refused(doc, e));
    }
    if crate::track_flags::is_command(id) {
        return crate::track_flags::perform_from_menu(id, doc);
    }
    if TRACK_STEPS.contains(&id) {
        return run_track_step(id, &[], doc).map_err(|e| refused(doc, e));
    }
    if matches!(id, "edit.undo" | "edit.redo") {
        let undo = id == "edit.undo";
        // Taps go first, as with Esc: Undo means them and not the edit
        // before them. Redo drops them and goes on.
        if doc.cancel_taps() && undo {
            return Ok(ran(doc));
        }
        if !(if undo { doc.can_undo() } else { doc.can_redo() }) {
            return Err(refused(
                doc,
                unavailable(if undo {
                    "Nothing to undo."
                } else {
                    "Nothing to redo."
                }),
            ));
        }
        if doc.steps_wait() {
            return Err(refused(doc, unavailable(GESTURE_OPEN)));
        }
        // The model's own step: Busy is silent, any other failure an alert.
        if undo {
            doc.undo();
        } else {
            doc.redo();
        }
        return Ok(ran(doc));
    }
    if doc.selected_seq().is_none() && kind_of(id).is_some() {
        return Err(refused(doc, unavailable(NO_SEQUENCE)));
    }
    if kind_of(id).is_none() {
        if doc.selected_seq().is_none() {
            return Err(refused(doc, unavailable(NO_SEQUENCE)));
        }
        if doc.selected_lane().is_none() {
            return Err(refused(doc, unavailable(NO_TRACK)));
        }
    }
    // Ruling 8: an open drag or a recording refuses first, as Swift's
    // `execute` (`M/TrackCommands.swift:96`).
    if let Some(e) = wait_refusal(doc) {
        return Err(refused(doc, e));
    }
    if id == "track.rename" {
        // No field opens for a name that would be refused.
        if let Some(l) = selected_row(doc).filter(|l| l.locked) {
            let said = crate::track_flags::locked_text(&l.name);
            return Err(refused(doc, unavailable(&said)));
        }
        return Err(ControlError::dialog("Rename Track", &["name"]));
    }
    run_track(id, &[], doc, false).map_err(|e| refused(doc, e))
}

/// The selected track of the shown sequence.
fn selected_row(doc: &DocumentModel) -> Option<&LaneRow> {
    let id = doc.selected_lane()?;
    doc.lanes().iter().find(|l| l.id == id)
}

/// A Region menu command, or the channel's key-only Set Fade Shape.
fn is_region(id: &str) -> bool {
    REGION_COMMANDS.contains(&id) || id == SET_FADE_SHAPE
}

/// A refusal shows in the status line, and is returned.
pub(crate) fn refused(doc: &mut DocumentModel, e: ControlError) -> ControlError {
    doc.set_status(Some(e.message.clone()));
    e
}

pub(crate) fn ran(doc: &DocumentModel) -> Ran {
    Ran {
        undo: doc.snapshot().undo_label.clone(),
        status: doc.status().map(String::from),
        focus: None,
        open_mixer_window: false,
        open_modify_panel: false,
        open_editor_window: None,
        job: None,
        open_media_pool: false,
        open_notes: None,
        did_turn_off: false,
    }
}

/// Whether `id`'s menu item shows a check mark: the current main view,
/// the panes the current view shows, Snap to Grid.
pub fn is_on(id: &str, doc: &DocumentModel) -> bool {
    match id {
        "editors.snap" => doc.layout().snap.enabled,
        _ if tool_of(id).is_some() => tool_of(id) == Some(doc.tool()),
        "transport.overdub" => doc.layout().transport.overdub,
        "transport.punch" => doc.layout().transport.punch,
        "transport.click" => doc.last_transport().click.is_some_and(|c| c.on),
        "modify.exact_mode" => doc.exact_mode(),
        _ if is_region(id) => crate::region_commands::is_on(id, doc),
        _ if TAKE_COMMANDS.contains(&id)
            || ROUTING_COMMANDS.contains(&id)
            || MEDIA_POOL_COMMANDS.contains(&id) =>
        {
            false
        }
        _ if DESTINATION_COMMANDS.contains(&id) => false,
        SUSPEND => automation_suspended(),
        _ if STEP_COMMANDS.contains(&id) => crate::step_entry::step_is_on(id, doc),
        _ if DRUM_COMMANDS.contains(&id) => drum_is_on(id, doc),
        _ if crate::step_editor::is_command(id) => crate::step_editor::is_on(id, doc),
        _ => crate::view::is_on(id, doc),
    }
}

pub(crate) fn unavailable(message: &str) -> ControlError {
    ControlError::new(ErrorCode::Unavailable, message)
}

pub(crate) fn failed(message: impl Into<String>) -> ControlError {
    ControlError::new(ErrorCode::Failed, message)
}

fn no_track(lane: u64) -> ControlError {
    failed(format!("There is no track {lane} in this sequence."))
}

/// A core error as a control error: a busy core is `busy`.
pub(crate) fn from_viz(e: &VizError) -> ControlError {
    let code = if matches!(e, VizError::Busy { .. }) {
        ErrorCode::Busy
    } else {
        ErrorCode::Failed
    };
    ControlError::new(code, error_message(e))
}

/// The whole-number argument `name`: absent, a value, or an error.
pub(crate) fn number(
    id: &str,
    args: &[(String, ArgValue)],
    name: &str,
) -> Result<Option<u64>, ControlError> {
    let Some((_, v)) = args.iter().find(|(n, _)| n == name) else {
        return Ok(None);
    };
    match v {
        ArgValue::Int(i) => u64::try_from(*i).map(Some).ok(),
        _ => None,
    }
    .ok_or_else(|| ControlError::params(id, format!("`{name}` is a whole number from 0")))
}

/// Runs `id` with the channel's `args` on `doc`. `seq` defaults to the
/// shown sequence, `lane` to the selection's first track and `after` (a New
/// command) to the selected track.
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    run_in(id, args, doc, None)
}

/// [`run`] aimed at editor window `window`, or at the document window with
/// `None`: an editor command acts on that window, and a window that is
/// gone changes nothing (Ruling 2).
pub fn run_in(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
    window: Option<TornId>,
) -> Result<Ran, ControlError> {
    core_fsafe::app_log!("command {id}");
    let ran = run_quietly(id, args, doc, window);
    if let Err(e) = &ran {
        core_fsafe::app_log!("command {id}: {}", e.message);
    }
    ran
}

/// [`run_in`], not logged.
fn run_quietly(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
    window: Option<TornId>,
) -> Result<Ran, ControlError> {
    if crate::step_editor::is_command(id) {
        if let Some(w) = window {
            doc.step_editor_used(DetailSlot::Window(w));
        }
        return crate::step_editor::run(id, args, doc);
    }
    // The gap slice's new commands run through the translator table.
    if crate::translated_commands::IDS.contains(&id) {
        return crate::translated_commands::run(id, args, doc);
    }
    if crate::looper::is_command(id) {
        return crate::looper::run_command(id, args, doc);
    }
    if crate::bounce_in_place::is_command(id) {
        return crate::bounce_in_place::run(id, args, doc);
    }
    if crate::sequences::SEQUENCE_ADDS.contains(&id) {
        return crate::sequences::run_add(id, args, doc);
    }
    if TRANSPORT_COMMANDS.contains(&id) {
        return run_transport(id, args, doc);
    }
    if RECORD_COMMANDS.contains(&id) {
        return crate::record::run_record(id, args, doc);
    }
    if LANE_INPUT_COMMANDS.contains(&id) {
        return crate::lane_inputs::run_lane_input(id, args, doc);
    }
    if crate::references::SEQUENCE_COMMANDS.contains(&id) {
        return crate::references::run(id, args, doc);
    }
    if STEP_COMMANDS.contains(&id) {
        return crate::step_entry::run_step(id, args, doc);
    }
    if MODIFY_COMMANDS.contains(&id) {
        return crate::modify_commands::run(id, args, doc);
    }
    if is_region(id) {
        return crate::region_commands::run(id, args, doc);
    }
    if TAKE_COMMANDS.contains(&id) {
        return crate::take_commands::run(id, args, doc);
    }
    if crate::creative::IDS.contains(&id) {
        return crate::creative::run(id, args, doc);
    }
    // Gap slice Task 19: what the window shows, named.
    if crate::view::SHOW_COMMANDS.contains(&id) {
        return crate::view::run_show(id, args, doc);
    }
    if MEDIA_POOL_COMMANDS.contains(&id) {
        return crate::media_pool::run(id, args, doc);
    }
    if ROUTING_COMMANDS.contains(&id) {
        return crate::track_routing::run(id, args, doc);
    }
    if DESTINATION_COMMANDS.contains(&id) {
        return crate::destination_commands::run(id, args, doc);
    }
    if DRUM_COMMANDS.contains(&id) {
        return run_drum(id, args, doc);
    }
    if EDITOR_COMMANDS.contains(&id) {
        return run_editor(id, args, doc, window);
    }
    if VIEW_COMMANDS.contains(&id) {
        return crate::view::run(id, args, doc);
    }
    if id == "window.mixer" {
        check_names(id, args)?;
        return Ok(Ran {
            open_mixer_window: true,
            ..ran(doc)
        });
    }
    if MIXER_COMMANDS.contains(&id) {
        return crate::mixer::commands::run(id, args, doc);
    }
    if !DOCUMENT_COMMANDS.contains(&id) {
        return Err(ControlError::new(
            ErrorCode::UnknownId,
            format!("There is no command {id}."),
        ));
    }
    if id == crate::region_commands::SPLIT_AT_PLAYHEAD_ID {
        return crate::region_commands::run_split_at_playhead(args, doc);
    }
    if id == crate::region_commands::JOIN_ID {
        return crate::region_commands::run_join(args, doc);
    }
    if id == crate::region_commands::MUTE_REGIONS_ID {
        return crate::region_commands::run_mute_regions(args, doc);
    }
    if id == crate::region_commands::LOOP_REGIONS_ID {
        return crate::region_commands::run_loop_regions(args, doc);
    }
    if id == crate::region_commands::RENAME_REGION_ID {
        return crate::region_commands::run_rename_region(args, doc);
    }
    if CLIPBOARD_COMMANDS.contains(&id) {
        return crate::clipboard::run(id, args, doc);
    }
    if crate::thin::thinning_of(id).is_some() {
        return crate::thin::run(id, args, doc);
    }
    if matches!(id, "edit.undo" | "edit.redo") {
        return run_step(id == "edit.undo", doc);
    }
    if crate::track_flags::is_command(id) {
        return crate::track_flags::run(id, args, doc);
    }
    if TRACK_STEPS.contains(&id) {
        return run_track_step(id, args, doc);
    }
    run_track(id, args, doc, true)
}

/// Select Previous or Next Track: a selection, so no undo step.
fn run_track_step(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    if let Some(e) = wait_refusal(doc) {
        return Err(e);
    }
    if doc.lanes().is_empty() {
        return Err(unavailable("There are no tracks to select."));
    }
    if doc.visible_lanes().next().is_none() {
        return Err(unavailable("Every track is hidden."));
    }
    doc.step_track(id == "track.select_next");
    Ok(ran(doc))
}

/// A Track command (New, Duplicate, Delete, Rename, Make Mine) with the
/// channel's `args`. `wait`: check [`wait_refusal`] after the arguments
/// (the menu's entry has checked it already).
fn run_track(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
    wait: bool,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    let seq_arg = number(id, args, "seq")?;
    let lane_arg = number(id, args, "lane")?;
    let after_arg = number(id, args, "after")?;
    let name = match args.iter().find(|(n, _)| n == "name") {
        None => None,
        Some((_, ArgValue::Text(t))) => Some(t.clone()),
        Some(_) => return Err(ControlError::params(id, "`name` is text")),
    };

    let Some(seq) = seq_arg.or(doc.selected_seq()) else {
        return Err(unavailable(NO_SEQUENCE));
    };
    if !doc.snapshot().sequences.iter().any(|q| q.id == seq) {
        return Err(failed(format!("There is no sequence {seq}.")));
    }
    let shown = Some(seq) == doc.selected_seq();
    let rows = if shown {
        doc.lanes().to_vec()
    } else {
        doc.session().lanes(seq).unwrap_or_default()
    };
    let known = |lane: u64| rows.iter().any(|l| l.id == lane);
    if let Some(a) = after_arg
        && !known(a)
    {
        return Err(no_track(a));
    }
    let lane = match lane_arg {
        Some(l) if !known(l) => return Err(no_track(l)),
        Some(l) => Some(l),
        None if shown => doc.selected_lane(),
        None => None,
    };

    if kind_of(id).is_none() {
        if lane.is_none() {
            return Err(unavailable(NO_TRACK));
        }
        if id == "track.rename" && name.is_none() {
            return Err(ControlError::dialog("Rename Track", &["name"]));
        }
    }
    // Ruling 8: refused before any call (`M/TrackCommands.swift:96`).
    if wait && let Some(e) = wait_refusal(doc) {
        return Err(e);
    }
    let before: Vec<u64> = rows.iter().map(|l| l.id).collect();
    if let Some(kind) = kind_of(id) {
        let anchor = after_arg.or(if shown { doc.selected_lane() } else { None });
        let result = doc.session().new_track(seq, kind, anchor);
        doc.apply_result(result).map_err(|e| from_viz(&e))?;
        select_new(doc, seq, &before);
        let made = doc.lanes().iter().find(|l| !before.contains(&l.id));
        if shown && kind == TrackKindRow::Midi && made.is_some_and(|l| l.midi_dest.is_none()) {
            doc.set_status(Some(NO_MIDI_DESTINATION_YET.into()));
        }
        return Ok(ran(doc));
    }
    let Some(lane) = lane else {
        return Err(unavailable(NO_TRACK));
    };
    // The explicit form (`seq` and `lane` given) builds through the
    // translator table, as Co-Producer's preview does.
    if matches!(id, "track.rename" | "track.delete")
        && crate::translated_commands::names_targets(id, args)
    {
        crate::translated_commands::explicit(id, args, doc)?;
        return Ok(ran(doc));
    }
    match id {
        "track.duplicate" => {
            let result = doc.session().duplicate_track(seq, lane);
            doc.apply_result(result).map_err(|e| from_viz(&e))?;
            select_new(doc, seq, &before);
        }
        "track.delete" => lane_edit(doc, LaneEdit::Remove { seq, lane })?,
        "track.make_mine" => {
            let result = doc.session().make_mine_track(seq, lane);
            doc.apply_result(result).map_err(|e| from_viz(&e))?;
        }
        _ => {
            let Some(name) = name else {
                return Err(ControlError::dialog("Rename Track", &["name"]));
            };
            lane_edit(doc, LaneEdit::Rename { seq, lane, name })?;
        }
    }
    Ok(ran(doc))
}

/// Refuses a parameter the command does not take, or one given twice.
pub(crate) fn check_names(id: &str, args: &[(String, ArgValue)]) -> Result<(), ControlError> {
    let spec = registry::find(id);
    for (i, (name, _)) in args.iter().enumerate() {
        if spec.is_some_and(|s| !s.params.iter().any(|p| p.name == name))
            || args[..i].iter().any(|(n, _)| n == name)
        {
            return Err(ControlError::params(
                id,
                format!("`{name}` is not a parameter, or is repeated"),
            ));
        }
    }
    Ok(())
}

/// Why a Track or take edit cannot start now (Ruling 8; Swift
/// `waitRefusal`, `M/TrackCommands.swift:147-156`): an open drag is
/// `unavailable` [`GESTURE_OPEN`]; a recording, read fresh, is `busy`
/// [`RECORDING_LANES`], and the status line says so. The core refuses New
/// and Duplicate while recording, Delete and Rename it does not, so all
/// are refused here before any call.
pub(crate) fn wait_refusal(doc: &mut DocumentModel) -> Option<ControlError> {
    if doc.gesture_open() {
        return Some(unavailable(GESTURE_OPEN));
    }
    doc.refresh_record(true);
    if doc.record().is_recording() {
        doc.set_status(Some(RECORDING_LANES.into()));
        return Some(ControlError::new(ErrorCode::Busy, RECORDING_LANES));
    }
    None
}

/// The track header's Make Mine, for the track it was opened on (plan 8b
/// Ruling 1; `M/TrackCommands.swift:85-90`): one undo step "Make Mine".
/// A refusal shows in the status line (and is returned).
pub fn make_mine_track(doc: &mut DocumentModel, seq: u64, lane: u64) -> Result<Ran, ControlError> {
    if let Some(e) = wait_refusal(doc) {
        return Err(refused(doc, e));
    }
    let result = doc.session().make_mine_track(seq, lane);
    doc.apply_result(result)
        .map_err(|e| refused(doc, from_viz(&e)))?;
    Ok(ran(doc))
}

/// The track a channel call acts on (Swift `TrackCommands.target`,
/// `M/TrackCommands.swift:172-186`): sequence `seq` (else the shown one)
/// and track `lane` (else the selection's first track, in the shown
/// sequence), read now; or the refusal `track.rename` gives.
pub(crate) fn track_target(
    doc: &DocumentModel,
    seq_arg: Option<u64>,
    lane_arg: Option<u64>,
) -> Result<(u64, LaneRow), ControlError> {
    let Some(seq) = seq_arg.or(doc.selected_seq()) else {
        return Err(unavailable(NO_SEQUENCE));
    };
    if !doc.snapshot().sequences.iter().any(|q| q.id == seq) {
        return Err(failed(format!("There is no sequence {seq}.")));
    }
    let shown = Some(seq) == doc.selected_seq();
    let rows = if shown {
        doc.lanes().to_vec()
    } else {
        doc.session().lanes(seq).unwrap_or_default()
    };
    let lane = match lane_arg {
        Some(l) => l,
        None => match doc.selected_lane().filter(|_| shown) {
            Some(l) => l,
            None => return Err(unavailable(NO_TRACK)),
        },
    };
    let row = rows.into_iter().find(|r| r.id == lane);
    match row {
        Some(row) => Ok((seq, row)),
        None if lane_arg.is_some() => Err(no_track(lane)),
        None => Err(unavailable(NO_TRACK)),
    }
}

fn lane_edit(doc: &mut DocumentModel, edit: LaneEdit) -> Result<(), ControlError> {
    let result = doc.session().edit(EditCommand::Lane { edit });
    doc.apply_result(result).map_err(|e| from_viz(&e))
}

/// Selects the lane that was not in `before` (the new track or the copy),
/// when it is in the shown sequence.
fn select_new(doc: &mut DocumentModel, seq: u64, before: &[u64]) {
    if Some(seq) != doc.selected_seq() {
        return;
    }
    if let Some(made) = doc.lanes().iter().find(|l| !before.contains(&l.id)) {
        let id = made.id;
        doc.select_track(id, false);
    }
}

/// Undo or Redo over the channel: a busy core is the call's `busy` error.
/// Taps are dropped, and the step is made all the same: a program means its
/// step.
fn run_step(undo: bool, doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    doc.cancel_taps();
    let has = if undo { doc.can_undo() } else { doc.can_redo() };
    if !has {
        return Err(unavailable(if undo {
            "Nothing to undo."
        } else {
            "Nothing to redo."
        }));
    }
    if doc.steps_wait() {
        return Err(unavailable(GESTURE_OPEN));
    }
    let result = if undo {
        doc.session().undo()
    } else {
        doc.session().redo()
    };
    let verb = if undo { "Undo" } else { "Redo" };
    doc.apply_result(result).map_err(|e| {
        let mut e = from_viz(&e);
        if e.code != ErrorCode::Busy {
            e.message = format!("{verb} Failed: {}", e.message);
        }
        e
    })?;
    Ok(ran(doc))
}

/// The `on` flag: absent, or true or false.
pub(crate) fn on_flag(id: &str, args: &[(String, ArgValue)]) -> Result<Option<bool>, ControlError> {
    match args.iter().find(|(n, _)| n == "on") {
        None => Ok(None),
        Some((_, ArgValue::Flag(f))) => Ok(Some(*f)),
        Some(_) => Err(ControlError::params(id, "`on` is true or false")),
    }
}

/// An editor command: Snap to Grid (`on`, absent toggles), Piano Roll,
/// List, Strip Chart and Drum Grid (each opens on the open detail's target
/// or the selection; nothing to show opens nothing; from editor window
/// `window`, that window switches editor), Open … in Window (a window on
/// the pane's target or the selection's, or on `window`'s), Close Detail
/// Editor, Insert Event and the nudges (with the settings the UI handed
/// the document).
fn run_editor(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
    window: Option<TornId>,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    if core_control::pattern::is_hidden(id, doc.has_pattern()) {
        return Err(unavailable(&format!("There is no command {id}.")));
    }
    if let Some(&(_, kind)) = WINDOW_COMMANDS.iter().find(|(w, _)| *w == id) {
        // `S/AppCommands.swift:209`: from a window, a copy of its detail;
        // a window that is gone tears off nothing.
        let torn = match window {
            Some(w) => doc.tear_off_from(w, kind),
            None => doc.tear_off(kind),
        };
        let Some(torn) = torn else {
            return Err(unavailable(NOTHING_TO_TEAR_OFF));
        };
        return Ok(Ran {
            open_editor_window: Some(torn),
            job: None,
            ..ran(doc)
        });
    }
    if let Some(&(_, kind)) = DETAIL_COMMANDS.iter().find(|(d, _)| *d == id) {
        // `S/AppCommands.swift:194-197`; a stale window is a no-op.
        match window {
            Some(w) => doc.set_window_kind(w, kind),
            None => doc.show_detail(kind),
        }
        return Ok(ran(doc));
    }
    match id {
        "editors.snap" => {
            let on = on_flag(id, args)?;
            doc.update_layout(|l| l.snap.enabled = on.unwrap_or(!l.snap.enabled));
        }
        _ if tool_of(id).is_some() => {
            check_names(id, args)?;
            if doc.gesture_open() {
                return Err(unavailable(GESTURE_OPEN));
            }
            doc.set_tool(tool_of(id).unwrap_or_default());
        }
        "editors.insert_event" => {
            let Some(slot) = doc.list_command_slot().filter(|_| insert_event_ready(doc)) else {
                return Err(unavailable(NO_LIST));
            };
            doc.list_insert_in(slot, None);
        }
        _ if NudgeDirection::of_command(id).is_some() => {
            let dir = NudgeDirection::of_command(id).unwrap_or(NudgeDirection::Later);
            // Owner decision 5 (plan release-fixes Task 5).
            if doc.selection_hidden() {
                return Err(unavailable(HIDDEN_SELECTION));
            }
            if !doc.transport_keys_enabled() || doc.selection().events.is_empty() {
                return Err(unavailable(NUDGE_NEEDS));
            }
            let settings = doc.nudge_settings().clone();
            if !doc.nudge(dir, &settings) {
                let why = doc.status().filter(|s| !s.is_empty());
                return Err(failed(why.unwrap_or(NUDGE_REFUSED)));
            }
        }
        _ => {
            // Close Detail Editor is the pane's: aimed at an editor window
            // the UI closes that window before this is reached (owner
            // ruling 2026-12-01), so a window here has nothing to do.
            if window.is_some() || doc.layout().detail.is_none() {
                return Err(unavailable(NO_DETAIL));
            }
            doc.close_detail();
        }
    }
    Ok(ran(doc))
}

/// The nudges work with selected events in sight and no text being typed
/// in (Swift `AppCommands.swift:463-467`).
fn nudge_ready(doc: &DocumentModel) -> bool {
    doc.transport_keys_enabled() && !doc.selection().events.is_empty() && !doc.selection_hidden()
}

/// Insert Event works with a list to act on (the one last focused, else
/// the pane's) and no text being typed in.
fn insert_event_ready(doc: &DocumentModel) -> bool {
    doc.list_command_slot().is_some() && doc.transport_keys_enabled()
}

/// Whether `id` waits while a text field has the keyboard: every
/// transport command but the loop passes (no key), arming (a chorded key)
/// and the click (Swift `TransportCommands.typesText`).
fn types_text(id: &str) -> bool {
    !matches!(
        id,
        "record.keep_pass"
            | "record.discard_pass"
            | "transport.arm_previous"
            | "transport.arm_next"
    ) && !CLICK_COMMANDS.contains(&id)
        && !LOOP_RANGE_COMMANDS.contains(&id)
        && !MAP_CHANGE_COMMANDS.contains(&id)
}

/// Whether a transport command can run now (its menu item is enabled).
fn transport_enabled(id: &str, doc: &DocumentModel) -> bool {
    if types_text(id) && !doc.transport_keys_enabled() {
        return false;
    }
    let seq = doc.selected_seq().is_some();
    match id {
        "transport.scrub" => false,
        "transport.record" => doc.record_button_enabled(),
        "record.keep_pass" | "record.discard_pass" => doc.record().is_loop_recording(),
        _ if CLICK_COMMANDS.contains(&id) => true,
        "transport.stop" => doc.is_playing(),
        "transport.play_stop" | "transport.play" => seq || doc.is_playing(),
        "transport.play_from_edit_in" => seq && doc.selection().time_range.is_some(),
        "transport.return_to_start" => seq && doc.return_key_enabled(),
        "transport.go_position" | "transport.go_edit_in" | "transport.go_punch" => true,
        "transport.overdub" | "transport.punch" => true,
        _ if NAMED_MARKS.contains(&id) => true,
        "transport.clear_loop_range" => doc.loop_range().is_some(),
        "transport.loop_to_selection" => seq && doc.selection().time_range.is_some(),
        _ if MAP_CHANGE_COMMANDS.contains(&id) => {
            seq && !doc.gesture_open() && !doc.map_change_waits()
        }
        TAP_TEMPO => readout_refusal(doc).is_none(),
        // Locators need no sequence, as in `run`.
        _ if locator(id).is_some() => true,
        _ => seq,
    }
}

/// A transport command from a menu item or key: what cannot run shows in
/// the status line, and Play, Stop, Return and Loop raise their alerts as
/// the model's own intents do.
fn transport_from_menu(id: &str, doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    match id {
        "transport.play_stop" | "transport.return_to_start" | "transport.loop" => {
            let gate = match id {
                "transport.play_stop" => text_gate(doc).or_else(|| {
                    (doc.selected_seq().is_none() && !doc.is_playing())
                        .then(|| unavailable(NO_PLAY_SEQUENCE))
                }),
                "transport.return_to_start" => {
                    (!doc.return_key_enabled()).then(|| unavailable(RETURN_KEY_BUSY))
                }
                _ => text_gate(doc),
            };
            if let Some(e) = gate {
                return Err(refused(doc, e));
            }
            match id {
                "transport.play_stop" => doc.play_stop(),
                "transport.return_to_start" => doc.return_to_start(),
                _ => doc.toggle_loop(),
            }
            Ok(ran(doc))
        }
        // A key or menu item has no argument to give.
        "transport.set_click_level" => Err(refused(doc, unavailable(CLICK_LEVEL_NEEDS))),
        "transport.set_click_mode" => Err(refused(doc, unavailable(CLICK_MODE_NEEDS))),
        "transport.set_loop_range" => Err(refused(doc, unavailable(LOOP_RANGE_NEEDS))),
        _ => run_transport(id, &[], doc).map_err(|e| refused(doc, e)),
    }
}

const RETURN_KEY_BUSY: &str = "A text field or list has the keyboard.";

fn text_gate(doc: &DocumentModel) -> Option<ControlError> {
    (!doc.transport_keys_enabled()).then(|| unavailable(TEXT_FIELD_HAS_KEYBOARD))
}

/// A transport command over the channel (and the keys that share it).
fn run_transport(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    let on = on_flag(id, args)?;
    // A typed punch time not yet set refuses Record before the text-field
    // gate (the punch field holds the keyboard), on every path.
    if id == "transport.record" && !doc.record().is_recording() && doc.has_open_punch_draft() {
        return Err(failed(crate::record::OPEN_DRAFT));
    }
    match id {
        "transport.record" => {
            if let Some(e) = text_gate(doc) {
                return Err(e);
            }
            doc.toggle_record()?;
        }
        "record.keep_pass" | "record.discard_pass" => {
            doc.press_pass(id == "record.keep_pass")?;
        }
        _ if CLICK_COMMANDS.contains(&id) => run_click(id, args, doc)?,
        "transport.arm_previous" | "transport.arm_next" => {
            move_record_arm(id == "transport.arm_next", doc)?;
        }
        "transport.play_stop" => {
            let _ = doc.poll_transport();
            if doc.selected_seq().is_none() && !doc.is_playing() {
                return Err(unavailable(NO_PLAY_SEQUENCE));
            }
            if let Some(e) = text_gate(doc) {
                return Err(e);
            }
            doc.try_play_stop().map_err(|(playing, e)| {
                let mut e = from_viz(&e);
                if e.code != ErrorCode::Busy {
                    let verb = if playing { "Stop" } else { "Play" };
                    e.message = format!("{verb} Failed: {}", e.message);
                }
                e
            })?;
        }
        "transport.loop" => {
            if on.unwrap_or(!doc.looping()) != doc.looping() {
                doc.toggle_loop();
            }
        }
        "transport.return_to_start" => {
            if !doc.return_key_enabled() {
                return Err(unavailable(RETURN_KEY_BUSY));
            }
            doc.return_to_start();
        }
        "transport.go_position" | "transport.go_edit_in" | "transport.go_punch" => {
            if let Some(e) = text_gate(doc) {
                return Err(e);
            }
            let mut ran = ran(doc);
            ran.focus = Some(match id {
                "transport.go_position" => FieldFocus::Position,
                "transport.go_edit_in" => FieldFocus::EditIn,
                _ => FieldFocus::Punch,
            });
            return Ok(ran);
        }
        "transport.overdub" | "transport.punch" => {
            if let Some(e) = text_gate(doc) {
                return Err(e);
            }
            // The layout's switch (saved in `ui.json`): no undo step.
            let overdub = id == "transport.overdub";
            doc.update_layout(|l| {
                let flag = if overdub {
                    &mut l.transport.overdub
                } else {
                    &mut l.transport.punch
                };
                *flag = on.unwrap_or(!*flag);
            });
        }
        _ if LOOP_RANGE_COMMANDS.contains(&id) => run_loop_range(id, args, doc)?,
        _ if MAP_CHANGE_COMMANDS.contains(&id) => run_map_change(id, args, doc)?,
        TAP_TEMPO => {
            doc.tap_tempo(None);
            if !doc.tapping() {
                return Err(unavailable(doc.status().unwrap_or_default()));
            }
        }
        _ if NAMED_MARKS.contains(&id) => run_named_mark(id, args, doc)?,
        _ if locator(id).is_some() => {
            if let Some(e) = text_gate(doc) {
                return Err(e);
            }
            if let Some((op, n)) = locator(id) {
                run_locator(op, n, None, doc)?;
            }
        }
        _ => run_key_command(id, doc)?,
    }
    Ok(ran(doc))
}

/// Set Loop Range, Clear Loop Range or Set Loop to Selection on the named
/// (`seq`) or shown sequence: one undo step "Set Loop Range". Only Set
/// Loop to Selection turns Loop on. An open drag is `unavailable`; a
/// recording, read fresh, is `busy` [`RECORDING_LOOP`] with the status
/// line saying so; the core's refusal is `failed` with its words.
fn run_loop_range(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<(), ControlError> {
    let Some(seq) = number(id, args, "seq")?.or(doc.selected_seq()) else {
        return Err(unavailable(NO_SEQUENCE));
    };
    if !doc.snapshot().sequences.iter().any(|q| q.id == seq) {
        return Err(failed(format!("There is no sequence {seq}.")));
    }
    let tick = |name: &str| -> Result<Option<i64>, ControlError> {
        Ok(number(id, args, name)?.and_then(|t| i64::try_from(t).ok()))
    };
    let range = match id {
        "transport.set_loop_range" => {
            let (Some(start), Some(end)) = (tick("start")?, tick("end")?) else {
                return Err(ControlError::params(id, "give `start` and `end`"));
            };
            if end <= start {
                return Err(ControlError::new(ErrorCode::InvalidParams, LOOP_END_FIRST));
            }
            Some(TickRange { start, end })
        }
        "transport.loop_to_selection" if doc.selection().time_range.is_none() => {
            return Err(unavailable(NEEDS_RANGE));
        }
        _ => None,
    };
    if doc.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    doc.refresh_record(true);
    if doc.record().is_recording() {
        doc.set_status(Some(RECORDING_LOOP.into()));
        return Err(ControlError::new(ErrorCode::Busy, RECORDING_LOOP));
    }
    let done = if id == "transport.loop_to_selection" {
        doc.loop_to_selection()
    } else {
        doc.set_loop_range(seq, range)
    };
    if !done {
        let message = doc.status().filter(|s| !s.is_empty());
        return Err(failed(message.unwrap_or(LOOP_RANGE_REFUSED)));
    }
    Ok(())
}

/// Insert Tempo Change or Insert Meter Change (slice s88 Task 10b) through
/// [`DocumentModel::insert_map_change`]: `seq` defaults to the shown
/// sequence, `tick` to the transport's when it stands on that sequence
/// (else bar 1), and the value is the core's to check. With no value the
/// List shows the new row. An open drag is `unavailable`; a recording or
/// count-in, read fresh, is `busy` [`READOUT_RECORDING`] with the status
/// line saying so (slice s88 final review I1); the core's refusal is
/// `failed` with its words (the status line says them too).
fn run_map_change(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<(), ControlError> {
    let Some(seq) = number(id, args, "seq")?.or(doc.selected_seq()) else {
        return Err(unavailable(NO_SEQUENCE));
    };
    if !doc.snapshot().sequences.iter().any(|q| q.id == seq) {
        return Err(failed(format!("There is no sequence {seq}.")));
    }
    let kind = if id == "transport.insert_tempo" {
        MapChange::Tempo
    } else {
        MapChange::Meter
    };
    let value = match args.iter().find(|(n, _)| n == kind.value_name()) {
        None => None,
        Some((_, ArgValue::Text(t))) => Some(t.clone()),
        Some(_) => {
            return Err(ControlError::params(
                id,
                format!("`{}` is text", kind.value_name()),
            ));
        }
    };
    if doc.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    if doc.refuse_map_change_while_recording() {
        return Err(ControlError::new(ErrorCode::Busy, READOUT_RECORDING));
    }
    let tick = match number(id, args, "tick")? {
        Some(t) => {
            i64::try_from(t).map_err(|_| ControlError::params(id, "`tick` is out of range"))?
        }
        None => {
            let _ = doc.poll_transport();
            let t = doc.last_transport();
            if t.seq == Some(seq) { t.tick } else { 0 }
        }
    };
    let shape = match args.iter().find(|(n, _)| n == "shape") {
        None => None,
        Some((_, ArgValue::Text(t))) => Some(t.clone()),
        Some(_) => {
            return Err(ControlError::params(id, "`shape` is text"));
        }
    };
    if !doc.insert_map_change_shaped(kind, seq, tick, value, shape) {
        let message = doc.status().filter(|s| !s.is_empty());
        return Err(failed(message.unwrap_or(MAP_CHANGE_REFUSED)));
    }
    Ok(())
}

/// One of the click commands with the channel's `args` as given: the
/// session checks them and makes one undo step; the transport is read
/// again, so Click's check follows. A refusal raises no alert.
fn run_click(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<(), ControlError> {
    if doc.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    let result = doc
        .session()
        .run_click(id.to_owned(), crate::mixer::commands::control_args(args));
    doc.apply_result(result).map_err(|e| from_viz(&e))?;
    let _ = doc.poll_transport();
    Ok(())
}

/// Arm Previous or Next Track on the shown sequence: one undo step "Move
/// Record Arm" (with none armed, Previous arms the last track). The core's
/// refusal, Busy too, shows in the status line.
fn move_record_arm(forward: bool, doc: &mut DocumentModel) -> Result<(), ControlError> {
    let Some(seq) = doc.selected_seq() else {
        return Err(unavailable(NO_SEQUENCE));
    };
    if doc.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    let result = doc.session().move_record_arm(seq, forward);
    doc.apply_result(result).map_err(|e| {
        let mut message = error_message(&e);
        if message.is_empty() {
            message = ARM_DID_NOT_MOVE.into();
        }
        doc.set_status(Some(message.clone()));
        let code = if matches!(e, VizError::Busy { .. }) {
            ErrorCode::Busy
        } else {
            ErrorCode::Failed
        };
        ControlError::new(code, message)
    })
}

/// The layout's marks and record modes by name (gap slice Task 17), as
/// Co-Producer's preview described them: Overdub set from `on`, the punch
/// range from `start` and `end`, locator `index` set at `tick` or
/// cleared. Every value is required; none falls back to the playhead.
/// No undo step, as with the keys.
fn run_named_mark(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<(), ControlError> {
    let int = |name: &str| -> Result<i64, ControlError> {
        match args.iter().find(|(n, _)| n == name) {
            Some((_, ArgValue::Int(i))) => Ok(*i),
            Some(_) => Err(ControlError::params(
                id,
                format!("`{name}` is a whole number"),
            )),
            None => Err(ControlError::params(id, format!("give `{name}`"))),
        }
    };
    let index = || -> Result<usize, ControlError> {
        usize::try_from(int("index")?)
            .ok()
            .filter(|n| *n < crate::editor::TransportMarks::LOCATOR_COUNT)
            .ok_or_else(|| ControlError::params(id, "`index` is a locator from 0 to 9"))
    };
    match id {
        "transport.set_overdub" => {
            let Some(on) = on_flag(id, args)? else {
                return Err(ControlError::params(id, "give `on`"));
            };
            doc.update_layout(|l| l.transport.overdub = on);
            Ok(())
        }
        "transport.set_punch" => {
            let (start, end) = (int("start")?, int("end")?);
            let mut marks = doc.layout().transport.clone();
            if !marks.set_punch(start, end) {
                return Err(ControlError::params(
                    id,
                    "`end` must be after `start`, both within the timeline",
                ));
            }
            doc.update_layout(|l| l.transport = marks);
            Ok(())
        }
        "locator.set" => {
            let n = index()?;
            run_locator("set", n, Some(int("tick")?), doc)
        }
        _ => run_locator("clear", index()?, None, doc),
    }
}

/// Go to, set (at `tick`, else the transport's tick, read first) or clear
/// locator `n`: the layout's marks, no undo step and no sequence needed.
fn run_locator(
    op: &str,
    n: usize,
    tick: Option<i64>,
    doc: &mut DocumentModel,
) -> Result<(), ControlError> {
    let mut marks = doc.layout().transport.clone();
    match op {
        "go" => {
            let Some(t) = marks.locator(n) else {
                return Err(unavailable(&format!("Locator {n} is not set.")));
            };
            return doc.move_to(t).map_err(|e| from_viz(&e));
        }
        "set" => {
            let tick = match tick {
                Some(t) => t,
                None => {
                    let _ = doc.poll_transport();
                    doc.last_transport().tick
                }
            };
            if !marks.set_locator(n, Some(tick)) {
                return Err(failed(format!(
                    "Locator {n} cannot be set at this position."
                )));
            }
        }
        _ => {
            if !marks.set_locator(n, None) {
                return Err(failed(format!("There is no locator {n}.")));
            }
        }
    }
    doc.update_layout(|l| l.transport = marks);
    Ok(())
}

/// The commands that wait for the text fields and then act on the session.
fn run_key_command(id: &str, doc: &mut DocumentModel) -> Result<(), ControlError> {
    if let Some(e) = text_gate(doc) {
        return Err(e);
    }
    // Read first, as Swift polls: a busy read keeps the last good one.
    let _ = doc.poll_transport();
    let playing = || doc.is_playing();
    match id {
        "transport.scrub" => return Err(unavailable(NOT_YET)),
        "transport.stop" => {
            if !playing() {
                return Err(unavailable("Nothing is playing."));
            }
            return doc.stop_and_return().map_err(|e| from_viz(&e));
        }
        "transport.play" => {
            // Play only starts: while playing it does nothing; a stopped
            // transport plays from where it stands.
            if playing() {
                return Ok(());
            }
            if doc.selected_seq().is_none() {
                return Err(unavailable(NO_PLAY_SEQUENCE));
            }
            return doc.start_playing(None, None).map_err(|e| from_viz(&e));
        }
        _ => {}
    }
    let Some(seq) = doc.selected_seq() else {
        return Err(unavailable(NO_SEQUENCE));
    };
    match id {
        "transport.play_selection" | "transport.play_from_selection" => {
            let span = doc
                .session()
                .selection_span(seq)
                .map_err(|e| from_viz(&e))?;
            let Some(span) = span else {
                return Err(unavailable(NO_SELECTION));
            };
            let to = (id == "transport.play_selection").then_some(span.end);
            doc.start_playing(Some(span.start), to)
                .map_err(|e| from_viz(&e))
        }
        "transport.play_from_edit_in" => {
            let Some(range) = doc.selection().time_range else {
                return Err(unavailable(NO_EDIT_IN));
            };
            doc.start_playing(Some(range.start), None)
                .map_err(|e| from_viz(&e))
        }
        "transport.previous_marker" | "transport.next_marker" => {
            let forward = id == "transport.next_marker";
            let tick = doc.last_transport().tick;
            let target = doc
                .session()
                .marker_step(seq, tick, forward)
                .map_err(|e| from_viz(&e))?;
            let Some(target) = target else {
                return Err(unavailable(if forward {
                    "No marker after the position."
                } else {
                    "No marker before the position."
                }));
            };
            doc.move_to(target).map_err(|e| from_viz(&e))
        }
        // One bar, as a click on the bar's button. A held key goes to
        // `Shuttle::key_down` instead.
        _ => doc
            .session()
            .transport_step_bar(id == "transport.fast_forward")
            .map(|_| ())
            .map_err(|e| from_viz(&e)),
    }
}
