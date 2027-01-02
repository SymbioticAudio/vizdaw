//! The Co-Producer gate (Co-Producer spec §6.5–§6.7, plan 8a Rulings 5, 6,
//! 7 and 11, pre-flight P1–P3). A `Role::CoProducer` server runs every
//! validated call through [`admit`] before it reaches the app:
//!
//! - only `ping`, `commands.list`, `state.get` (not `input`), `wait`,
//!   `ui.screenshot` (window and scale only), `command.run`, `manual.search`
//!   (a read of the embedded manual) and the fifteen `co_producer.*` commands
//!   are allowed;
//! - `command.run` runs read, add and outward commands only; a change or
//!   remove goes through `co_producer.preview` and the composer's yes;
//! - a plan holds only the commands 8a can preview ([`PREVIEWABLE`]), with
//!   explicit targets;
//! - `replace: true` is refused everywhere, and every outward `path` is
//!   checked by [`check_output`] so no file is ever replaced.
//!
//! Every function here is total: hostile input gives an error, never a
//! panic.

use crate::error::{ControlError, ErrorCode};
use crate::registry::{self, ArgValue, COMMANDS, Class, CommandSpec};
use crate::request::{Command, StateTarget};
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};

/// The change and remove commands core-ffi's translator table holds
/// (gap slice spec §5.2), each previewed by running its translated model
/// commands on a clone. Its history: 8a Ruling 6 starts it (without
/// undo, redo and save, now [`OWN_BRANCHES`]); 8b Ruling 9 adds
/// `mixer.set_colour`; 8c Rulings 2 and 4 add the note chores and the
/// marker changes; 8d Ruling 1 adds `mixer.new_bus` with a `strip` and
/// the twelve mixer edits; 8e Ruling 1 adds `automation.write`;
/// 8e Task 6b adds the release-fixes fade shape, Built-in Synth sound and
/// track output; groups-vcas-transport Task 7 adds the fourteen group and
/// VCA commands, `registry::GROUP_IDS`, whose new group and new VCA preview
/// only with `strips`; stems-import adds `track.set_instrument`; slice
/// s88 adds the loop range's set and clear, then Insert Tempo Change and
/// Insert Meter Change; automation-curves adds `automation.set_shape`;
/// gap slice Task 6 adds the track and strip edits (`track.set_flags`,
/// `mixer.rename_strip`, `lane.set_destination` and the play settings);
/// gap slice Task 7 adds the region edits by event (`region.set_gain`,
/// `region.rename`, `region.move`, `region.trim`, `region.split`,
/// `region.delete` and `region.set_fades`); gap slice Task 8 adds the MIDI
/// writes (`midi.write_notes`, `midi.delete_notes`, `midi.move_notes`,
/// `midi.set_notes` and `midi.write_controller`) and `file.import_midi`
/// onto a track (its `lane` form; see its [`TARGETS`] row); gap slice Task 9
/// adds the explicit note family (`modify.move_notes`, `modify.length_notes`,
/// `modify.humanize_notes` and `modify.thin_notes`); gap slice Task 10
/// adds the sequence edits (`sequence.rename`, `sequence.delete`,
/// `sequence.set_comment` and `sequence.set_key_slot`); gap slice Task 11
/// adds the tempo, meter and marker edits (`transport.set_tempo`,
/// `transport.set_meter`, `transport.remove_tempo`,
/// `transport.remove_meter` and `marker.move`); gap slice Task 12 adds the
/// drum rows (`drum.add_row`, `drum.rename_row`, `drum.split_row` and
/// `drum.remove_row`) and the takes (`track.choose_take`,
/// `track.rename_take` and `track.delete_take`); gap slice Task 13 adds the
/// lane inputs (`lane.set_input`, `lane.set_monitor`,
/// `lane.set_input_fx`, `lane.set_mpe` and `lane.track_synth`) and the
/// destinations (`destination.set_return_latency`,
/// `destination.set_midi_mix`, `destination.set_mpe`,
/// `destination.add_midi` and `destination.edit_midi`); gap slice Task 14
/// adds the fades and crossfades by region (`region.remove_fades`,
/// `region.crossfade` and `region.remove_crossfade`) and the references
/// (`sequence.make_reference` over named tracks and a range,
/// `sequence.set_reference`, `sequence.make_private_copy`,
/// `sequence.flatten` and `sequence.re_point`); gap slice Task 15 adds
/// the media and song-wide settings (`media.rename` by `media`,
/// `media.remove`, `file.set_song_info` and `transport.set_click`); gap
/// slice Task 16 adds the mixer extras (`mixer.set_sidechain`,
/// `mixer.replace_insert` and `automation.set_mode`); MIDI regions Task 17
/// widens the region edits to MIDI regions and adds `region.mute` and
/// `region.create`; Task 18 adds `region.loop`; Task 19 `region.join`;
/// plugin-suite Task 6 adds `mixer.load_preset`; step sequencer Task 7
/// adds the pattern edits.
pub const TRANSLATED: &[&str] = &[
    "track.rename",
    "track.delete",
    "mixer.set_colour",
    "modify.quantize_notes",
    "modify.transpose_notes",
    "modify.velocity_notes",
    "modify.move_notes",
    "modify.length_notes",
    "modify.humanize_notes",
    "modify.thin_notes",
    "marker.rename",
    "marker.remove",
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
    "mixer.set_param",
    "mixer.remove_bus",
    "track.set_instrument",
    "automation.write",
    "automation.set_shape",
    "automation.thin",
    "region.set_fade_shape",
    "destination.set_sound",
    "lane.set_output",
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
    "transport.set_loop_range",
    "transport.clear_loop_range",
    "transport.insert_tempo",
    "transport.insert_meter",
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
    "file.import_midi",
    "sequence.rename",
    "sequence.delete",
    "sequence.set_comment",
    "sequence.set_key_slot",
    "transport.set_tempo",
    "transport.set_meter",
    "transport.remove_tempo",
    "transport.remove_meter",
    "marker.move",
    "drum.add_row",
    "drum.rename_row",
    "drum.set_row_note",
    "drum.split_row",
    "drum.remove_row",
    "track.choose_take",
    "track.rename_take",
    "track.delete_take",
    "lane.set_input",
    "lane.set_monitor",
    "lane.set_input_fx",
    "lane.set_fx_acts_on",
    "lane.set_mpe",
    "lane.track_synth",
    "destination.set_return_latency",
    "destination.set_midi_mix",
    "destination.set_mpe",
    "destination.add_midi",
    "destination.edit_midi",
    "region.remove_fades",
    "region.crossfade",
    "region.remove_crossfade",
    "sequence.make_reference",
    "sequence.set_reference",
    "sequence.make_private_copy",
    "sequence.flatten",
    "sequence.re_point",
    "media.rename",
    "media.remove",
    "file.set_song_info",
    "transport.set_click",
    "mixer.set_sidechain",
    "mixer.replace_insert",
    "automation.set_mode",
    "mixer.load_preset",
    "looper.undo_layer",
    "looper.redo_layer",
    "looper.reverse",
    "looper.half",
    "looper.set_length",
    "looper.set_level",
    "looper.set_option",
    "looper.set_output",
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

/// The change and remove commands with their own preview branch, not a
/// translated model edit (gap slice spec §5.2): undo, redo and save; then
/// spec §12 C1's commands that are not pure model edits (gap slice Task
/// 17: background jobs that write files, audio measured outside the lock,
/// app-wide plug-in and surface settings); then the window layout's marks
/// and record modes, which are not the document, so no model translator
/// exists for them. Each branch describes its outcome in words without
/// running it, and always asks, but for To Track, which only adds.
pub const OWN_BRANCHES: &[&str] = &[
    "edit.undo",
    "edit.redo",
    "file.save",
    "media.convert",
    "media.relink",
    "file.project_settings",
    "region.normalize",
    "plugins.set_enabled",
    "surface.add",
    "surface.remove",
    "surface.unlearn",
    "transport.set_overdub",
    "transport.set_punch",
    "locator.set",
    "locator.clear",
    // A press acts on the running looper; a clear lands when the layers
    // it clears have.
    "looper.loop_1",
    "looper.loop_2",
    "looper.stop",
    "looper.clear",
    "looper.clear_all",
    // Its files are made by a job. It adds tracks, so it needs no yes.
    "looper.to_track",
    // Made by a job too. What was bounced is muted, so they ask.
    "track.bounce_in_place",
    "region.bounce_in_place",
    // The user's preset files, which are in no song.
    "mixer.rename_preset",
    "mixer.delete_preset",
];

/// Whether changing command `id` is asked about every time, whatever the
/// composer always allows: Undo cannot bring back what it does, and it is
/// in no song.
pub fn always_asks(id: &str) -> bool {
    matches!(id, "mixer.rename_preset" | "mixer.delete_preset")
}

/// Every command Co-Producer can preview: [`TRANSLATED`], then
/// [`OWN_BRANCHES`] (gap slice spec §5.2: derived, not hand-kept).
pub static PREVIEWABLE: std::sync::LazyLock<Vec<&'static str>> =
    std::sync::LazyLock::new(|| TRANSLATED.iter().chain(OWN_BRANCHES).copied().collect());

const CLIPBOARD: &str = "acts on the selection and the clipboard; Co-Producer names what it copies with region.copy, midi.write_notes and midi.delete_notes";
const NUDGE: &str = "nudges the selection: use midi.move_notes or region.move";
const MODIFY: &str = "modifies the selection: use the matching modify.*_notes command";
const PANEL: &str = "panel memory, not an edit of named notes";
const FADE_TO_CURSOR: &str = "fades the selection to the playhead: use region.set_fades";
const SET_LOCATOR: &str = "sets a locator at the playhead: use locator.set";
const CLEAR_LOCATOR: &str = "clears a locator by its key: use locator.clear";
const AUTOMATION_MODE: &str = "sets the selected strips' mode: use automation.set_mode";
const THIN: &str = "thins the selected points: use automation.thin";
const TRACK_STEP: &str = "changes which track is selected; Co-Producer names tracks";
const TRACK_FLAGS: &str = "acts on the selected tracks: use track.set_flags";
const MAKE_MINE: &str = "only the composer takes a track over";
const NOT_FOR_CO_PRODUCER: &str =
    "a non-goal of the gap slice (spec §3): Co-Producer never runs it";

/// The commands Co-Producer never previews, each with its reason (gap
/// slice spec §6): the selection and playhead forms, pointing at their
/// explicit replacements (§5.4), Make Mine, and §3's non-goals.
pub const EXCLUDED: &[(&str, &str)] = &[
    (
        "editors.insert_event",
        "acts at the list editor's cursor: use midi.write_notes or midi.write_controller",
    ),
    ("editors.nudge_earlier", NUDGE),
    ("editors.nudge_later", NUDGE),
    ("editors.nudge_up", NUDGE),
    ("editors.nudge_down", NUDGE),
    ("modify.transpose", MODIFY),
    ("modify.quantize", MODIFY),
    ("modify.change", MODIFY),
    ("modify.move", MODIFY),
    ("modify.again", PANEL),
    ("modify.template", PANEL),
    ("modify.exact_mode", PANEL),
    (
        "modify.select_by_rule",
        "changes what is selected, not named notes",
    ),
    ("region.fade_in_to_cursor", FADE_TO_CURSOR),
    ("region.fade_out_from_cursor", FADE_TO_CURSOR),
    ("locator.set_0", SET_LOCATOR),
    ("locator.set_1", SET_LOCATOR),
    ("locator.set_2", SET_LOCATOR),
    ("locator.set_3", SET_LOCATOR),
    ("locator.set_4", SET_LOCATOR),
    ("locator.set_5", SET_LOCATOR),
    ("locator.set_6", SET_LOCATOR),
    ("locator.set_7", SET_LOCATOR),
    ("locator.set_8", SET_LOCATOR),
    ("locator.set_9", SET_LOCATOR),
    ("locator.clear_0", CLEAR_LOCATOR),
    ("locator.clear_1", CLEAR_LOCATOR),
    ("locator.clear_2", CLEAR_LOCATOR),
    ("locator.clear_3", CLEAR_LOCATOR),
    ("locator.clear_4", CLEAR_LOCATOR),
    ("locator.clear_5", CLEAR_LOCATOR),
    ("locator.clear_6", CLEAR_LOCATOR),
    ("locator.clear_7", CLEAR_LOCATOR),
    ("locator.clear_8", CLEAR_LOCATOR),
    ("locator.clear_9", CLEAR_LOCATOR),
    (
        "automation.gesture",
        "a live control gesture: use automation.write",
    ),
    ("automation.thin_low", THIN),
    ("automation.thin_medium", THIN),
    ("automation.thin_high", THIN),
    ("automation.mode.off", AUTOMATION_MODE),
    ("automation.mode.read", AUTOMATION_MODE),
    ("automation.mode.touch", AUTOMATION_MODE),
    ("automation.mode.latch", AUTOMATION_MODE),
    ("automation.mode.write", AUTOMATION_MODE),
    ("automation.mode.trim", AUTOMATION_MODE),
    (
        "automation.suspend",
        "app-wide: suspends automation in every open song",
    ),
    (
        "looper.next_output",
        "It steps from what is set now. Use looper.set_output.",
    ),
    ("track.make_mine", MAKE_MINE),
    ("track.select_previous", TRACK_STEP),
    ("track.select_next", TRACK_STEP),
    ("track.hide", TRACK_FLAGS),
    ("track.show_all_hidden", TRACK_FLAGS),
    ("track.lock", TRACK_FLAGS),
    ("mixer.make_mine", MAKE_MINE),
    ("transport.record", NOT_FOR_CO_PRODUCER),
    ("record.keep_pass", NOT_FOR_CO_PRODUCER),
    ("record.discard_pass", NOT_FOR_CO_PRODUCER),
    ("record.set", NOT_FOR_CO_PRODUCER),
    ("record.recover", NOT_FOR_CO_PRODUCER),
    ("media.compact", NOT_FOR_CO_PRODUCER),
    ("region.reload_external", NOT_FOR_CO_PRODUCER),
    ("keys.save", NOT_FOR_CO_PRODUCER),
    ("keys.load", NOT_FOR_CO_PRODUCER),
    ("keys.reset", NOT_FOR_CO_PRODUCER),
    ("file.close", NOT_FOR_CO_PRODUCER),
    ("file.save_as", NOT_FOR_CO_PRODUCER),
    ("audio.set", NOT_FOR_CO_PRODUCER),
    ("ui.theme", NOT_FOR_CO_PRODUCER),
    ("plugins.new_channel_eq", NOT_FOR_CO_PRODUCER),
    ("plugins.show_panels", NOT_FOR_CO_PRODUCER),
    (
        "plugins.show_presets_folder",
        "only shows a folder; nothing to preview",
    ),
    #[cfg(feature = "multiq-install")]
    ("plugins.install_multiq", NOT_FOR_CO_PRODUCER),
    ("plugins.default_eq", NOT_FOR_CO_PRODUCER),
    ("ui.customize_transport", NOT_FOR_CO_PRODUCER),
    ("ui.set_transport_bar", NOT_FOR_CO_PRODUCER),
    ("ui.reset_transport_bar", NOT_FOR_CO_PRODUCER),
    ("settings.co_producer", NOT_FOR_CO_PRODUCER),
    ("settings.co_producer_answer", NOT_FOR_CO_PRODUCER),
    ("surface.inject", NOT_FOR_CO_PRODUCER),
    (
        "surface.learn",
        "waits for a hardware message; nothing to preview",
    ),
    ("edit.cut", CLIPBOARD),
    ("edit.copy", CLIPBOARD),
    ("edit.paste", CLIPBOARD),
    ("edit.duplicate", CLIPBOARD),
    ("edit.repeat", CLIPBOARD),
    (
        "edit.select_all",
        "changes what is selected, not named notes",
    ),
    (
        "edit.split_at_playhead",
        "acts on the playhead and the selection; Co-Producer names the regions and the tick with region.split",
    ),
    (
        "edit.join",
        "acts on the selection; Co-Producer names the regions with region.join",
    ),
    (
        "edit.mute_regions",
        "acts on the selection; Co-Producer names the region with region.mute",
    ),
    (
        "edit.loop_regions",
        "acts on the selection; Co-Producer names the region with region.loop",
    ),
    (
        "edit.rename_region",
        "acts on the selection; Co-Producer names the region with region.rename",
    ),
    (
        "transport.tap_tempo",
        "is tapped by hand: use transport.set_tempo",
    ),
];

/// Why Co-Producer never previews `id`, if it is on [`EXCLUDED`].
pub fn excluded_reason(id: &str) -> Option<&'static str> {
    EXCLUDED.iter().find(|(e, _)| *e == id).map(|(_, why)| *why)
}

/// The arguments a planned command must name, so it acts on explicit
/// targets and not on the composer's selection, sequence or playhead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    /// Registry ID.
    pub id: &'static str,
    /// The parameters every plan must give it.
    pub params: &'static [&'static str],
    /// The refusal's words when one is missing.
    pub message: &'static str,
}

const TRACK: &[&str] = &["seq", "lane"];
const TRACK_MESSAGE: &str = "name the track's `seq` and `lane`";
const SEQ_MESSAGE: &str = "name the sequence's `seq`";
const INSERT: &[&str] = &["seq", "tick"];
const INSERT_MESSAGE: &str = "name the sequence's `seq` and the `tick`";
const REGION: &[&str] = &["event"];
const REGION_MESSAGE: &str = "name the region's `event`";
const REGION_AT: &[&str] = &["event", "tick"];
const REGION_AT_MESSAGE: &str = "name the region's `event` and the `tick`";
const NEW_REGION: &[&str] = &["seq", "lane", "bar"];
const NEW_REGION_MESSAGE: &str = "name the track's `seq` and `lane`, and the `bar`";
const SEQ: &[&str] = &["seq"];
const DRUM_ROW: &[&str] = &["seq", "lane", "row"];
const DRUM_ROW_MESSAGE: &str = "name the drum row's `seq`, `lane` and `row`";
const TAKE: &[&str] = &["seq", "lane", "take"];
const DEST: &[&str] = &["dest"];
const DEST_MESSAGE: &str = "name the destination's `dest`";
const NEW_DEST: &[&str] = &["name", "port"];
const NEW_DEST_MESSAGE: &str = "name the new destination's `name` and `port`";
const TAKE_MESSAGE: &str = "name the take's `seq`, `lane` and `take`";
const LATER_REGION: &[&str] = &["seq", "lane", "event"];
const LATER_REGION_MESSAGE: &str = "name the later region's `seq`, `lane` and `event`";
const CROSSFADE: &[&str] = &["seq", "lane", "event", "length_ms"];
const CROSSFADE_MESSAGE: &str =
    "name the later region's `seq`, `lane` and `event`, and the crossfade's `length_ms`";
const LOOPER: &[&str] = &["slot"];
const LOOPER_MESSAGE: &str = "name the looper's `slot`";
const LOOP: &[&str] = &["slot", "loop"];
const LOOP_MESSAGE: &str = "name the looper's `slot` and the `loop`";
const PATTERN: &[&str] = &["region"];
const PATTERN_MESSAGE: &str = "name the pattern's `region`";
const PATTERN_ROW: &[&str] = &["region", "row"];
const PATTERN_ROW_MESSAGE: &str = "name the pattern's `region` and the `row`";
const REFERENCE: &[&str] = &["event"];
const REFERENCE_MESSAGE: &str = "name the reference's `event`";

const BOUNCE_TRACKS_MESSAGE: &str =
    "name the track's `seq` and `lane`, or the `seq` and `lanes` of several";

/// Every planned command's required targets ([`admit_planned`]).
pub const TARGETS: &[Target] = &[
    Target {
        id: "track.rename",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "track.delete",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "lane.set_output",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    // Not the composer's selection (plan 8e Task 6b).
    Target {
        id: "region.set_fade_shape",
        params: &["seq", "lane", "event"],
        message: "name the region's `seq`, `lane` and `event`",
    },
    // Slice s88: not whichever sequence the composer shows.
    Target {
        id: "transport.set_loop_range",
        params: &["seq"],
        message: SEQ_MESSAGE,
    },
    Target {
        id: "transport.clear_loop_range",
        params: &["seq"],
        message: SEQ_MESSAGE,
    },
    // Slice s88 Task 10b: not the composer's sequence or playhead.
    Target {
        id: "transport.insert_tempo",
        params: INSERT,
        message: INSERT_MESSAGE,
    },
    Target {
        id: "transport.insert_meter",
        params: INSERT,
        message: INSERT_MESSAGE,
    },
    // Gap slice Task 6: the track and strip edits.
    Target {
        id: "track.set_flags",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "mixer.rename_strip",
        params: &["strip"],
        message: "name the `strip`",
    },
    Target {
        id: "lane.set_destination",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "lane.set_play_quantize",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "lane.set_play_shift",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    // Gap slice Task 7: the region edits, by the region's event.
    Target {
        id: "region.set_gain",
        params: REGION,
        message: REGION_MESSAGE,
    },
    Target {
        id: "region.rename",
        params: REGION,
        message: REGION_MESSAGE,
    },
    Target {
        id: "region.move",
        params: REGION_AT,
        message: REGION_AT_MESSAGE,
    },
    Target {
        id: "region.copy",
        params: REGION_AT,
        message: REGION_AT_MESSAGE,
    },
    Target {
        id: "region.trim",
        params: REGION,
        message: REGION_MESSAGE,
    },
    Target {
        id: "region.split",
        params: REGION_AT,
        message: REGION_AT_MESSAGE,
    },
    Target {
        id: "region.delete",
        params: REGION,
        message: REGION_MESSAGE,
    },
    Target {
        id: "region.set_fades",
        params: REGION,
        message: REGION_MESSAGE,
    },
    // MIDI regions Task 17: a region's mute, and a new MIDI region.
    Target {
        id: "region.mute",
        params: REGION,
        message: REGION_MESSAGE,
    },
    Target {
        id: "region.create",
        params: NEW_REGION,
        message: NEW_REGION_MESSAGE,
    },
    // MIDI regions Task 18: a MIDI region's loop.
    Target {
        id: "region.loop",
        params: REGION,
        message: REGION_MESSAGE,
    },
    // MIDI regions Task 19: MIDI regions joined, named by their ids.
    Target {
        id: "region.join",
        params: &["events"],
        message: "name the regions' `events`",
    },
    // Gap slice Task 8: the MIDI writes, on a named track.
    Target {
        id: "midi.write_notes",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "midi.delete_notes",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "midi.move_notes",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "midi.set_notes",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "midi.write_controller",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    // Only the import onto a named track previews (a plain import is an
    // add); its `use_tempo` form is refused ([`USE_TEMPO_REFUSED`]).
    Target {
        id: "file.import_midi",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    // Gap slice Task 10: the sequence edits, on a named sequence.
    Target {
        id: "sequence.rename",
        params: SEQ,
        message: SEQ_MESSAGE,
    },
    Target {
        id: "sequence.delete",
        params: SEQ,
        message: SEQ_MESSAGE,
    },
    Target {
        id: "sequence.set_comment",
        params: SEQ,
        message: SEQ_MESSAGE,
    },
    Target {
        id: "sequence.set_key_slot",
        params: SEQ,
        message: SEQ_MESSAGE,
    },
    // Gap slice Task 12: the drum rows and takes, on named targets, not
    // the grid's selected row or the composer's selected track.
    Target {
        id: "drum.add_row",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "drum.rename_row",
        params: DRUM_ROW,
        message: DRUM_ROW_MESSAGE,
    },
    Target {
        id: "drum.set_row_note",
        params: DRUM_ROW,
        message: DRUM_ROW_MESSAGE,
    },
    Target {
        id: "drum.split_row",
        params: DRUM_ROW,
        message: DRUM_ROW_MESSAGE,
    },
    Target {
        id: "drum.remove_row",
        params: DRUM_ROW,
        message: DRUM_ROW_MESSAGE,
    },
    Target {
        id: "track.choose_take",
        params: TAKE,
        message: TAKE_MESSAGE,
    },
    Target {
        id: "track.rename_take",
        params: TAKE,
        message: TAKE_MESSAGE,
    },
    Target {
        id: "track.delete_take",
        params: TAKE,
        message: TAKE_MESSAGE,
    },
    // Gap slice Task 13: the lane inputs and the destinations.
    Target {
        id: "lane.set_input",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "lane.set_monitor",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "lane.set_input_fx",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "lane.set_fx_acts_on",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "lane.set_mpe",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "lane.track_synth",
        params: TRACK,
        message: TRACK_MESSAGE,
    },
    Target {
        id: "destination.set_return_latency",
        params: DEST,
        message: DEST_MESSAGE,
    },
    Target {
        id: "destination.set_midi_mix",
        params: DEST,
        message: DEST_MESSAGE,
    },
    Target {
        id: "destination.set_mpe",
        params: DEST,
        message: DEST_MESSAGE,
    },
    Target {
        id: "destination.edit_midi",
        params: DEST,
        message: DEST_MESSAGE,
    },
    Target {
        id: "destination.add_midi",
        params: NEW_DEST,
        message: NEW_DEST_MESSAGE,
    },
    // Gap slice Task 14: fades and crossfades by region, not the
    // selection's. A crossfade names its length: the menu's default is
    // the composer's Settings, which the preview cannot read.
    Target {
        id: "region.remove_fades",
        params: &["events"],
        message: "name the regions' `events`",
    },
    Target {
        id: "region.crossfade",
        params: CROSSFADE,
        message: CROSSFADE_MESSAGE,
    },
    Target {
        id: "region.remove_crossfade",
        params: LATER_REGION,
        message: LATER_REGION_MESSAGE,
    },
    // References by their event; Make Reference over named tracks and a
    // range, never the composer's selection.
    Target {
        id: "sequence.make_reference",
        params: &["seq", "lanes", "start", "end"],
        message: "name the sequence's `seq`, its `lanes` and the range's `start` and `end`",
    },
    Target {
        id: "sequence.set_reference",
        params: REFERENCE,
        message: REFERENCE_MESSAGE,
    },
    Target {
        id: "sequence.make_private_copy",
        params: REFERENCE,
        message: REFERENCE_MESSAGE,
    },
    Target {
        id: "sequence.flatten",
        params: REFERENCE,
        message: REFERENCE_MESSAGE,
    },
    Target {
        id: "sequence.re_point",
        params: &["event", "target"],
        message: "name the reference's `event` and its new `target`",
    },
    // Media by its ID, never the pool's selection. The song info and the
    // click name no target: they are the song's own.
    Target {
        id: "media.rename",
        params: &["media", "name"],
        message: "name the media item's `media` and its new `name`",
    },
    Target {
        id: "media.remove",
        params: &["media"],
        message: "name the media item's `media`",
    },
    // Gap slice Task 17: the branches name their targets too, never the
    // composer's selection or the pool's.
    Target {
        id: "media.convert",
        params: &["media"],
        message: "name the media item's `media`",
    },
    Target {
        id: "media.relink",
        params: &["media", "path"],
        message: "name the media item's `media` and the file's `path`",
    },
    Target {
        id: "region.normalize",
        params: &["events", "peak_db"],
        message: "name the regions' `events` and the `peak_db`",
    },
    // `lane` or `lanes`: [`admit_planned`] looks for one of them.
    Target {
        id: "track.bounce_in_place",
        params: SEQ,
        message: BOUNCE_TRACKS_MESSAGE,
    },
    Target {
        id: "region.bounce_in_place",
        params: &["seq", "events"],
        message: "name the sequence's `seq` and the regions' `events`",
    },
    Target {
        id: "looper.clear",
        params: LOOP,
        message: LOOP_MESSAGE,
    },
    Target {
        id: "looper.undo_layer",
        params: LOOP,
        message: LOOP_MESSAGE,
    },
    Target {
        id: "looper.redo_layer",
        params: LOOP,
        message: LOOP_MESSAGE,
    },
    Target {
        id: "looper.reverse",
        params: LOOP,
        message: LOOP_MESSAGE,
    },
    Target {
        id: "looper.half",
        params: LOOP,
        message: LOOP_MESSAGE,
    },
    Target {
        id: "looper.set_length",
        params: LOOP,
        message: LOOP_MESSAGE,
    },
    Target {
        id: "looper.set_level",
        params: LOOP,
        message: LOOP_MESSAGE,
    },
    Target {
        id: "looper.set_output",
        params: LOOP,
        message: LOOP_MESSAGE,
    },
    Target {
        id: "looper.to_track",
        params: LOOP,
        message: LOOP_MESSAGE,
    },
    Target {
        id: "looper.loop_1",
        params: LOOPER,
        message: LOOPER_MESSAGE,
    },
    Target {
        id: "looper.loop_2",
        params: LOOPER,
        message: LOOPER_MESSAGE,
    },
    Target {
        id: "looper.stop",
        params: LOOPER,
        message: LOOPER_MESSAGE,
    },
    Target {
        id: "looper.clear_all",
        params: LOOPER,
        message: LOOPER_MESSAGE,
    },
    Target {
        id: "looper.set_option",
        params: LOOPER,
        message: LOOPER_MESSAGE,
    },
    Target {
        id: "pattern.get",
        params: PATTERN,
        message: PATTERN_MESSAGE,
    },
    Target {
        id: "pattern.set_steps",
        params: PATTERN_ROW,
        message: PATTERN_ROW_MESSAGE,
    },
    Target {
        id: "pattern.set_row",
        params: PATTERN_ROW,
        message: PATTERN_ROW_MESSAGE,
    },
    Target {
        id: "pattern.add_row",
        params: PATTERN,
        message: PATTERN_MESSAGE,
    },
    Target {
        id: "pattern.remove_row",
        params: PATTERN_ROW,
        message: PATTERN_ROW_MESSAGE,
    },
    Target {
        id: "pattern.row_up",
        params: PATTERN_ROW,
        message: PATTERN_ROW_MESSAGE,
    },
    Target {
        id: "pattern.row_down",
        params: PATTERN_ROW,
        message: PATTERN_ROW_MESSAGE,
    },
    Target {
        id: "pattern.spread",
        params: PATTERN_ROW,
        message: PATTERN_ROW_MESSAGE,
    },
    Target {
        id: "pattern.turn",
        params: PATTERN_ROW,
        message: PATTERN_ROW_MESSAGE,
    },
    Target {
        id: "pattern.set_swing",
        params: PATTERN,
        message: PATTERN_MESSAGE,
    },
    Target {
        id: "pattern.to_notes",
        params: PATTERN,
        message: PATTERN_MESSAGE,
    },
    Target {
        id: "pattern.from_notes",
        params: PATTERN,
        message: "name the MIDI region's `region`",
    },
    Target {
        id: "pattern.create",
        params: &["track", "tick", "length"],
        message: "name the `track`, and the region's `tick` and `length`",
    },
];

/// "0,20,-20": whole numbers, comma-separated, spaces around each allowed;
/// the message names the rule broken (gap slice Task 9's `groove`, `limit`
/// and `compress`).
pub fn whole_numbers(text: &str) -> Result<Vec<i64>, String> {
    text.split(',')
        .map(|part| {
            let part = part.trim();
            let digits = part.strip_prefix('-').unwrap_or(part);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!(
                    "{part:?} is not a whole number: give whole numbers, comma-separated"
                ));
            }
            part.parse::<i64>()
                .map_err(|_| format!("{part:?} is too large"))
        })
        .collect()
}

/// The most IDs in one [`id_list`] (plan 8c Rulings 1 and 2).
pub const MAX_IDS: usize = 64;

/// The largest ID an [`id_list`] takes, as the registry's ID parameters.
const MAX_ID: u64 = (i64::MAX / 2) as u64;

/// "1,2,3": 1–64 unique ids, each ≥ 1; the message names the rule broken.
/// Spaces around an ID are allowed; anything else but ASCII digits is not.
pub fn id_list(text: &str) -> Result<Vec<u64>, String> {
    if text.trim().is_empty() {
        return Err(format!("give 1 to {MAX_IDS} IDs, comma-separated"));
    }
    let mut ids = Vec::new();
    for part in text.split(',') {
        if ids.len() == MAX_IDS {
            return Err(format!("give at most {MAX_IDS} IDs"));
        }
        let part = part.trim();
        let id = if !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) {
            part.parse::<u64>().ok().filter(|i| *i <= MAX_ID)
        } else {
            None
        };
        let Some(id) = id else {
            return Err(format!(
                "{:?} is not an ID: give 1 to {MAX_IDS} IDs, comma-separated",
                crate::protocol::truncate(part, 32)
            ));
        };
        if id == 0 {
            return Err("IDs start at 1".into());
        }
        if ids.contains(&id) {
            return Err(format!("ID {id} is given twice"));
        }
        ids.push(id);
    }
    Ok(ids)
}

/// The most commands in one plan (Ruling 11).
pub const MAX_PLAN: usize = 32;

/// The largest `ui.screenshot` scale Co-Producer may ask for (Ruling 11).
pub const MAX_SCREENSHOT_SCALE: f64 = 1.0;

/// One planned command of a preview or apply.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    /// Registry ID.
    pub id: String,
    /// Its validated arguments, in registry order.
    pub args: Vec<(String, ArgValue)>,
}

/// Ruling 11: how an outward command's `path` may be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// A new file that must not exist, ending in one of these extensions.
    NewFile(&'static [&'static str]),
    /// An existing folder that is not a link; the export makes a new
    /// numbered folder inside it.
    IntoFolder,
}

fn arg<'a>(args: &'a [(String, ArgValue)], name: &str) -> Option<&'a ArgValue> {
    args.iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

fn text<'a>(args: &'a [(String, ArgValue)], name: &str) -> Option<&'a str> {
    match arg(args, name) {
        Some(ArgValue::Text(t)) => Some(t),
        _ => None,
    }
}

fn flag(args: &[(String, ArgValue)], name: &str) -> bool {
    matches!(arg(args, name), Some(ArgValue::Flag(true)))
}

/// The class of `spec` run with `args` on the Co-Producer socket (Ruling
/// 5, P3): a new bus with a send from the composer's `strip` is a change,
/// and so is a new group or VCA given `strips` (groups-vcas-transport
/// Ruling 10): an empty one is an add.
/// Release gate B2 is lifted: a MIDI import with a `lane` is a change
/// (without one it is an add), and `track.duplicate` is an add; one that
/// takes the file's tempo into the open song is refused (gap slice Task
/// 17: it changes the song's tempo map from a file). Some
/// commands the registry refuses are Co-Producer's own: the view-only
/// window and editor switches and the plug-in rescan are reads, the three imports that make a new
/// project are adds, and the surface edits are changes (only
/// `surface.inject` stays refused). An audio import with a `lane`, whose
/// region would play over what is on that track, stays refused; without
/// one it goes on new tracks. A looper's press, an outward command that
/// writes no file, asks as a change does. The registry class never changes.
pub fn effective_class(spec: &CommandSpec, args: &[(String, ArgValue)]) -> Class {
    match spec.id {
        // Taking the file's tempo and meter into the open song changes its
        // tempo map from a file: Co-Producer never does it (gap slice Task
        // 17, as the DAWproject merge below).
        "file.import_midi" if flag(args, "use_tempo") && !flag(args, "new_project") => {
            Class::Refused
        }
        // Onto a track changes the composer's work.
        "file.import_midi" if arg(args, "lane").is_some() => Class::Change,
        "file.import_midi" | "track.duplicate" => Class::Add,
        "ui.view_arrange"
        | "ui.view_mix"
        | "editors.piano_roll"
        | "editors.list"
        | "editors.strip_chart"
        | "editors.drum_grid"
        | "editors.step_editor"
        | "editors.audio_editor"
        | "editors.piano_roll_window"
        | "editors.list_window"
        | "editors.strip_chart_window"
        | "editors.drum_grid_window"
        | "editors.step_editor_window"
        | "editors.close_detail"
        | "window.mixer"
        | "window.media_pool"
        | "window.song_notes"
        // Gap slice Task 19 (M5): a scan refreshes the plug-in list and
        // changes no song (running plug-ins keep running).
        | "plugins.rescan" => Class::Read,
        // A DAWproject merge (or a merge source) changes an existing project.
        "file.import_dawproject"
            if text(args, "mode") == Some("merge")
                || arg(args, "project").is_some()
                || arg(args, "snapshot").is_some() =>
        {
            Class::Refused
        }
        "file.import_stems" | "file.import_dawproject" | "file.import_aaf" => Class::Add,
        "surface.add" | "surface.remove" | "surface.unlearn" | "surface.learn" => Class::Change,
        // A press records, plays or stops while the composer listens.
        "looper.loop_1" | "looper.loop_2" | "looper.stop" => Class::Change,
        "mixer.new_bus" if arg(args, "strip").is_some() => Class::Change,
        "mixer.new_group" | "mixer.new_vca" if arg(args, "strips").is_some() => Class::Change,
        "media.import" if arg(args, "lane").is_some() => Class::Refused,
        _ => spec.class,
    }
}

/// The rule for an outward command's `path` (Ruling 11, P1); None when `id`
/// is not outward.
pub fn output(id: &str, args: &[(String, ArgValue)]) -> Option<Output> {
    match id {
        "file.export_midi" => Some(Output::NewFile(&["mid"])),
        // The clip export's own Save panel writes `.midi2` (P1: no looser
        // than the composer's Save dialog) for one named track. Several
        // tracks, or every track (no `lanes`), go into an existing folder
        // (plan 8c): the app names each file and never replaces one.
        "file.export_midi_clip" => Some(match text(args, "lanes") {
            Some(l) if !l.contains(',') => Output::NewFile(&["midi2"]),
            _ => Output::IntoFolder,
        }),
        "file.export_dawproject" => Some(Output::NewFile(&["dawproject"])),
        "file.export_for_daw" | "file.export_aaf" => Some(Output::IntoFolder),
        "file.bounce" => Some(match text(args, "source") {
            Some("stems") => Output::IntoFolder,
            _ => Output::NewFile(match text(args, "format") {
                Some("wav") => &["wav"],
                Some("aiff") => &["aif", "aiff"],
                Some("caf") => &["caf"],
                Some("flac") => &["flac"],
                _ => &["wav", "aif", "aiff", "caf", "flac"],
            }),
        }),
        _ => None,
    }
}

fn refuse(path: &Path, reason: &str) -> ControlError {
    ControlError::not_allowed(format!(
        "Co-Producer will not write {}: {reason}.",
        path.display()
    ))
}

/// Whether `path` is its own components joined again: no trailing `/`,
/// no `.` part and no doubled `/`. On Windows `/` and `\` are both
/// separators, so `C:/a/b` is as normal as `C:\a\b`.
pub fn is_normal(path: &Path) -> bool {
    let joined = path.components().collect::<PathBuf>();
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let (slash, back) = (u16::from(b'/'), u16::from(b'\\'));
        path.as_os_str()
            .encode_wide()
            .map(|u| if u == slash { back } else { u })
            .eq(joined.as_os_str().encode_wide())
    }
    #[cfg(not(windows))]
    {
        path.as_os_str() == joined.as_os_str()
    }
}

/// Whether a component names a `.vizdaw` package, ignoring case as APFS does.
fn is_package(c: Component<'_>) -> bool {
    match c {
        Component::Normal(n) => n.to_string_lossy().to_lowercase().ends_with(".vizdaw"),
        _ => false,
    }
}

/// Checks an outward `path` against `rule` (Ruling 11, P1). The folder the
/// new item goes in (the parent of a new file, or the folder itself) must
/// be an existing directory whose last component is not a link, and its
/// canonical path must not be inside any `.vizdaw` package. A new file
/// must not exist (by `symlink_metadata`, so a dangling link counts), and
/// needs one of the rule's extensions and no leading dot. Relative paths,
/// `..` and paths not in normal form ([`is_normal`]) are refused. Each refusal is `not_allowed`, naming the path.
pub fn check_output(path: &Path, rule: Output) -> Result<(), ControlError> {
    if !path.is_absolute() {
        return Err(refuse(path, "the path must be absolute"));
    }
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(refuse(path, "the path must not hold `..`"));
    }
    // Before any link or "already there" check: a final `/` or `/.` makes
    // the system follow a final link, which `symlink_metadata` and
    // `parent` would not see (review I1).
    if !is_normal(path) {
        return Err(refuse(
            path,
            "the path must be in normal form, with no `.` part, no doubled `/` and no `/` at the end",
        ));
    }
    let folder = match rule {
        Output::NewFile(exts) => {
            let Some(name) = path.file_name().map(|n| n.to_string_lossy()) else {
                return Err(refuse(path, "the path names no file"));
            };
            if name.starts_with('.') {
                return Err(refuse(path, "the file name must not start with a dot"));
            }
            let ext = path.extension().map(|e| e.to_string_lossy());
            if !ext.as_deref().is_some_and(|e| exts.contains(&e)) {
                return Err(refuse(
                    path,
                    &format!("the file must end in .{}", exts.join(" or .")),
                ));
            }
            match std::fs::symlink_metadata(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Ok(_) => {
                    return Err(refuse(
                        path,
                        "something is already there, and Co-Producer never replaces a file",
                    ));
                }
                Err(e) => return Err(refuse(path, &format!("it cannot be checked ({e})"))),
            }
            match path.parent() {
                Some(p) if !p.as_os_str().is_empty() => p,
                _ => return Err(refuse(path, "the path has no folder")),
            }
        }
        Output::IntoFolder => path,
    };
    match std::fs::symlink_metadata(folder) {
        Ok(m) if m.file_type().is_symlink() => {
            return Err(refuse(path, "its folder is a link"));
        }
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(refuse(path, "its folder is not a folder but a file")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(refuse(path, "its folder does not exist"));
        }
        Err(e) => return Err(refuse(path, &format!("its folder cannot be checked ({e})"))),
    }
    let canonical = std::fs::canonicalize(folder)
        .map_err(|e| refuse(path, &format!("its folder cannot be checked ({e})")))?;
    if canonical.components().any(is_package) {
        return Err(refuse(path, "it is inside a project package"));
    }
    Ok(())
}

fn never_replaces(args: &[(String, ArgValue)]) -> Result<(), ControlError> {
    if flag(args, "replace") {
        return Err(ControlError::not_allowed(
            "Co-Producer never replaces a file.",
        ));
    }
    Ok(())
}

fn cannot_run(id: &str) -> ControlError {
    if crate::pattern::SELECTED_IDS.contains(&id) {
        let why = crate::pattern::SELECTED_REFUSED;
        return ControlError::not_allowed(format!("{id} {why}."));
    }
    ControlError::not_allowed(format!("Co-Producer cannot run {id}."))
}

fn spec_of(id: &str) -> Result<&'static CommandSpec, ControlError> {
    registry::find(id).ok_or_else(|| registry::unknown(id))
}

/// A `command.run` on the Co-Producer socket.
fn admit_run(id: &str, args: &[(String, ArgValue)]) -> Result<(), ControlError> {
    let spec = spec_of(id)?;
    let class = effective_class(spec, args);
    if takes_file_tempo(id, args) {
        return Err(ControlError::not_allowed(USE_TEMPO_REFUSED));
    }
    if class == Class::Refused {
        return Err(cannot_run(id));
    }
    never_replaces(args)?;
    // Never the pattern the composer has open.
    if crate::pattern::IDS.contains(&id) {
        names_targets(id, args)?;
    }
    match class {
        Class::Read | Class::Add => Ok(()),
        Class::Change | Class::Remove => Err(ControlError::not_allowed(format!(
            "{id} changes your work: preview it with co_producer.preview and apply it with the composer's yes."
        ))),
        Class::Outward => match (output(id, args), text(args, "path")) {
            (Some(rule), Some(p)) => check_output(Path::new(p), rule),
            // No path: the registry's dialog rule applied in `validate`, or
            // the bounce goes on new tracks inside the project.
            _ => Ok(()),
        },
        Class::Refused => Err(cannot_run(id)),
    }
}

/// The refusal of `file.import_midi` with `use_tempo` into the open song
/// (gap slice Tasks 8 and 17), run or planned.
pub const USE_TEMPO_REFUSED: &str = "Co-Producer cannot run file.import_midi with `use_tempo` on the open song: it changes the song's tempo map from a file. Leave out use_tempo to import the file's notes onto a track (`seq` and `lane`), or give `new_project`.";

/// Whether `id` with `args` is the MIDI import that takes the file's tempo
/// into the open song ([`USE_TEMPO_REFUSED`]).
fn takes_file_tempo(id: &str, args: &[(String, ArgValue)]) -> bool {
    id == "file.import_midi" && flag(args, "use_tempo") && !flag(args, "new_project")
}

/// Refuses `id` without every one of its [`TARGETS`].
fn names_targets(id: &str, args: &[(String, ArgValue)]) -> Result<(), ControlError> {
    match TARGETS.iter().find(|t| t.id == id) {
        Some(t) if t.params.iter().any(|n| arg(args, n).is_none()) => {
            Err(ControlError::params(id, t.message))
        }
        _ => Ok(()),
    }
}

/// One planned command (Ruling 6, P2, P3).
fn admit_planned(p: &Planned) -> Result<(), ControlError> {
    let id = p.id.as_str();
    let spec = spec_of(id)?;
    never_replaces(&p.args)?;
    // Gap slice Tasks 8 and 17: the file's tempo map never enters the
    // open song.
    if takes_file_tempo(id, &p.args) {
        return Err(ControlError::not_allowed(USE_TEMPO_REFUSED));
    }
    // A free bus is an add (8d Ruling 1): only its `strip` form previews.
    // So is an empty group or VCA (groups-vcas-transport Ruling 10).
    // To Track may be previewed all the same: how many copies come, and
    // where, is known only from the playhead and the song's loop range.
    let free_add = effective_class(spec, &p.args) == Class::Add && id != "looper.to_track";
    if !PREVIEWABLE.contains(&id) || free_add {
        return Err(match effective_class(spec, &p.args) {
            Class::Change | Class::Remove => {
                ControlError::not_allowed(format!("Co-Producer cannot preview {id} yet."))
            }
            Class::Refused => cannot_run(id),
            Class::Read | Class::Add | Class::Outward => ControlError::not_allowed(format!(
                "{id} needs no preview: run it with command.run."
            )),
        });
    }
    names_targets(id, &p.args)?;
    if id == "track.bounce_in_place" && !["lane", "lanes"].iter().any(|n| arg(&p.args, n).is_some())
    {
        return Err(ControlError::params(id, BOUNCE_TRACKS_MESSAGE));
    }
    if id == "file.save" && arg(&p.args, "path").is_some() {
        return Err(ControlError::not_allowed(
            "Co-Producer saves only over the song's own file.",
        ));
    }
    Ok(())
}

/// Bounce in Place's commands.
pub const BOUNCES_IN_PLACE: [&str; 2] = ["track.bounce_in_place", "region.bounce_in_place"];
/// A plan with a command after its bounce.
pub const BOUNCE_LAST: &str = "Put the bounce last. Delete or change the track in a new request, once the new track is there.";
/// A plan with two bounces.
pub const ONE_BOUNCE: &str =
    "One bounce at a time: name several tracks in its `lanes`, or several regions in its `events`.";

/// The commands of a plan that only start their work, which changes the song
/// after the plan has run.
const GO_ON: [&str; 6] = [
    "region.normalize",
    "media.convert",
    "media.relink",
    "file.project_settings",
    "file.import_midi",
    "looper.to_track",
];

/// Whether a plan of these commands may bounce in place. Nothing comes after
/// the bounce: its tracks come only when its files are made, long after the
/// plan has run, and a later command that changes the source would make it land
/// nothing. Before it comes nothing that is still at work when it starts
/// ([`GO_ON`]): it would refuse, or bounce what was there before.
pub fn check_bounce<'a>(ids: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
    let mut goes_on = None;
    let mut ids = ids.into_iter();
    let bounces = |id: &str| BOUNCES_IN_PLACE.contains(&id);
    loop {
        match ids.next() {
            None => return Ok(()),
            Some(id) if bounces(id) => break,
            Some(id) if GO_ON.contains(&id) => goes_on = Some(id),
            Some(_) => {}
        }
    }
    match (ids.next(), goes_on) {
        (Some(id), _) if bounces(id) => Err(ONE_BOUNCE.into()),
        (Some(_), _) => Err(BOUNCE_LAST.into()),
        (None, Some(id)) => {
            let title = registry::find(id).map_or(id, |c| c.title);
            Err(format!(
                "{} goes on after its request. Bounce in a new request, once it is done.",
                title.trim_end_matches('…')
            ))
        }
        (None, None) => Ok(()),
    }
}

/// [`admit`] for a request from the socket: a plan may not name what the app
/// does not offer yet, hiding and locking tracks (`track_flags::OFFERED`).
pub fn admit_from_socket(c: &Command) -> Result<(), ControlError> {
    if let Command::CoProducerPreview { plan, .. } | Command::CoProducerApply { plan, .. } = c {
        for p in plan {
            let hidden = |n: &str| crate::track_flags::is_hidden_param(&p.id, n);
            if let Some((name, _)) = p.args.iter().find(|(n, _)| hidden(n)) {
                return Err(ControlError::params(
                    &p.id,
                    format!("`{name}` is not a parameter"),
                ));
            }
        }
    }
    admit(c)
}

/// Whether the Co-Producer socket admits `c`, a validated command
/// (Rulings 5, 6 and 11). The screenshot rate is the server's.
pub fn admit(c: &Command) -> Result<(), ControlError> {
    match c {
        Command::CommandsList
        | Command::Ping
        | Command::Wait { .. }
        | Command::CoProducerBegin { .. }
        | Command::CoProducerEnd { .. }
        | Command::CoProducerStatus { .. }
        | Command::CoProducerNotes { .. }
        | Command::CoProducerNote { .. }
        | Command::CoProducerPlugins { .. }
        | Command::CoProducerParams { .. }
        | Command::CoProducerMidiNotes { .. }
        | Command::CoProducerAutomation { .. }
        // Plan 8f Ruling 6: the time-record read, with no request open.
        | Command::CoProducerMetrics { .. }
        // Help slice Task 5: the manual is read-only, open request or not.
        | Command::ManualSearch { .. }
        | Command::CoProducerExportFolder { parent: None, .. }
        | Command::CoProducerExport { parent: None, .. } => Ok(()),
        // Plan 8b Ruling 6 (and 8c Ruling 1 for the one-call export): a
        // given parent is checked before the app sees it.
        Command::CoProducerExportFolder {
            parent: Some(parent),
            ..
        }
        | Command::CoProducerExport {
            parent: Some(parent),
            ..
        } => check_output(parent, Output::IntoFolder),
        // Plan 8e Ruling 5: the whole spec is checked before the app sees
        // it, so a bad spec opens no window.
        Command::CoProducerStarter { spec } => crate::starter::parse(spec)
            .map(|_| ())
            .map_err(|m| ControlError::params("co_producer.starter", m)),
        Command::StateGet { target, .. } => match target {
            StateTarget::Input => Err(ControlError::not_allowed(
                "Co-Producer does not listen: state.get input is not available to it.",
            )),
            _ => Ok(()),
        },
        Command::UiScreenshot {
            path, scale, live, ..
        } => {
            let bad = |m: &str| Err(ControlError::params("ui.screenshot", m));
            if path.is_some() {
                return bad("Co-Producer cannot choose where a screenshot goes: leave out `path`");
            }
            if *live {
                return bad("Co-Producer cannot take a live screenshot: leave out `live`");
            }
            if scale.is_some_and(|s| s > MAX_SCREENSHOT_SCALE) {
                return bad("`scale` must be at most 1.0 on the Co-Producer socket");
            }
            Ok(())
        }
        Command::UiTree { .. }
        | Command::UiClick { .. }
        | Command::UiDrag { .. }
        | Command::UiKey { .. }
        | Command::AppNewDemo { .. }
        | Command::AppOpen { .. }
        | Command::AppQuit { .. } => Err(ControlError::new(
            ErrorCode::NotAllowed,
            "Co-Producer cannot click, type, open or quit: use commands.list's commands.",
        )),
        Command::CommandRun { id, args, .. } => admit_run(id, args),
        Command::CoProducerPreview { plan, .. } | Command::CoProducerApply { plan, .. } => {
            plan.iter().try_for_each(admit_planned)?;
            check_bounce(plan.iter().map(|p| p.id.as_str())).map_err(ControlError::not_allowed)
        }
    }
}

/// The Co-Producer's `commands.list`: every command it may run, each with
/// its `class` and whether 8a can preview it. A command [`effective_class`]
/// refuses with no args is not listed.
pub fn list_json() -> Value {
    list_json_with(&[], false)
}

/// [`list_json`] beside a song with these `loopers`, which it then shows:
/// each with its slot and what its loops do; `pattern`: the song has one.
pub fn list_json_with(loopers: &[Value], pattern: bool) -> Value {
    let in_song = registry::InSong { pattern };
    let commands: Vec<Value> = COMMANDS
        .iter()
        .filter(|c| !in_song.hides(c.id))
        .filter(|c| effective_class(c, &[]) != Class::Refused)
        .map(|c| {
            let mut v = registry::command_json(c);
            if let Some(o) = v.as_object_mut() {
                o.insert("class".into(), json!(effective_class(c, &[]).name()));
                o.insert("previewable".into(), json!(PREVIEWABLE.contains(&c.id)));
                if let Some(params) = o.get_mut("params").and_then(Value::as_array_mut) {
                    params.retain(|p| {
                        let name = p["name"].as_str().unwrap_or_default();
                        !crate::track_flags::is_hidden_param(c.id, name)
                    });
                }
            }
            v
        })
        .collect();
    if loopers.is_empty() {
        return json!({ "commands": commands });
    }
    json!({ "commands": commands, "loopers": loopers })
}

fn arg_json(v: &ArgValue) -> Value {
    match v {
        ArgValue::Text(t) => json!(t),
        ArgValue::Flag(b) => json!(b),
        ArgValue::Int(i) => json!(i),
    }
}

/// Ruling 7's canonical text of a plan: each command's id and its args in
/// registry order, as JSON (`[{"id":…,"args":[[name, value],…]},…]`).
/// Two plans give the same text only when they are the same commands with
/// the same values in the same order.
pub fn canonical(plan: &[Planned]) -> String {
    let v: Vec<Value> = plan
        .iter()
        .map(|p| {
            let args: Vec<Value> = p
                .args
                .iter()
                .map(|(n, a)| json!([n, arg_json(a)]))
                .collect();
            json!({ "id": p.id, "args": args })
        })
        .collect();
    Value::Array(v).to_string()
}
