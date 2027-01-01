//! One translator table (gap slice spec §5.2): every Co-Producer change or
//! remove that is a model edit maps here to the function that turns its
//! registry arguments into core-model commands. The preview runs them on a
//! clone of the history; the table's ids are the gate's
//! [`core_control::co_producer::TRANSLATED`], which a test keeps equal.
//!
//! A translator never panics on hostile args: an unknown id, a wrong kind
//! of event or track, or an out-of-range value is `VizError::Model` with
//! words naming the parameter.

pub(crate) mod args;
pub(crate) mod basic;
pub(crate) mod content;
pub(crate) mod lanes;
pub(crate) mod looper;
pub(crate) mod midi;
pub(crate) mod pattern;
pub(crate) mod references;
pub(crate) mod regions;
pub(crate) mod routing;
pub(crate) mod sequences;
pub(crate) mod song;

use crate::error::VizError;
use crate::mixer_chores::PluginLookup;
use core_control::registry::ArgValue;
use core_model::command::Command;
use core_model::document::Document;

/// Turns one command's validated arguments into core-model commands on
/// `doc`. `id` is the registry ID, so one function serves a group of ids.
/// Nothing to do is an empty list.
pub type Translator =
    fn(&Document, &str, &[(String, ArgValue)], &dyn PluginLookup) -> Result<Vec<Command>, VizError>;

/// One row of the table.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    /// Registry ID.
    pub id: &'static str,
    /// Builds its commands.
    pub translate: Translator,
    /// New strips get the EQ the apply gives them, so the clone is armed
    /// first (`bundled::arm`, plan 8d Ruling 1).
    pub arm_eq: bool,
}

fn chore_commands(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    Ok(vec![crate::chores::command_for(doc, id, args)?])
}

const fn entry_of(id: &'static str, translate: Translator) -> Entry {
    Entry {
        id,
        translate,
        arm_eq: false,
    }
}

const fn mixer(id: &'static str) -> Entry {
    Entry {
        id,
        translate: crate::mixer_chores::commands_for,
        arm_eq: true,
    }
}

const fn creative(id: &'static str) -> Entry {
    entry_of(id, crate::creative::commands_for)
}

const fn chore(id: &'static str) -> Entry {
    entry_of(id, chore_commands)
}

const fn fixes(id: &'static str) -> Entry {
    entry_of(id, basic::fixes)
}

/// Every translated command, in the gate's [`TRANSLATED`] order.
///
/// [`TRANSLATED`]: core_control::co_producer::TRANSLATED
pub const TABLE: &[Entry] = &[
    entry_of("track.rename", basic::track),
    entry_of("track.delete", basic::track),
    entry_of("mixer.set_colour", basic::colour),
    chore("modify.quantize_notes"),
    chore("modify.transpose_notes"),
    chore("modify.velocity_notes"),
    chore("modify.move_notes"),
    chore("modify.length_notes"),
    chore("modify.humanize_notes"),
    chore("modify.thin_notes"),
    chore("marker.rename"),
    chore("marker.remove"),
    mixer("mixer.new_bus"),
    mixer("mixer.set_strip"),
    mixer("mixer.set_output"),
    mixer("mixer.add_send"),
    mixer("mixer.set_send"),
    mixer("mixer.remove_send"),
    mixer("mixer.add_insert"),
    mixer("mixer.remove_insert"),
    mixer("mixer.move_insert"),
    mixer("mixer.set_bypass"),
    mixer("mixer.set_eq"),
    mixer("mixer.set_param"),
    mixer("mixer.remove_bus"),
    mixer("track.set_instrument"),
    creative("automation.write"),
    creative("automation.set_shape"),
    creative("automation.thin"),
    fixes("region.set_fade_shape"),
    fixes("destination.set_sound"),
    fixes("lane.set_output"),
    mixer("mixer.new_group"),
    mixer("mixer.rename_group"),
    mixer("mixer.set_group_colour"),
    mixer("mixer.add_to_group"),
    mixer("mixer.remove_from_group"),
    mixer("mixer.set_group_links"),
    mixer("mixer.delete_group"),
    mixer("mixer.new_vca"),
    mixer("mixer.rename_vca"),
    mixer("mixer.set_vca_colour"),
    mixer("mixer.assign_vca"),
    mixer("mixer.unassign_vca"),
    mixer("mixer.set_vca"),
    mixer("mixer.delete_vca"),
    entry_of("transport.set_loop_range", basic::loop_range),
    entry_of("transport.clear_loop_range", basic::loop_range),
    chore("transport.insert_tempo"),
    chore("transport.insert_meter"),
    entry_of("track.set_flags", lanes::set_flags),
    entry_of("mixer.rename_strip", lanes::rename_strip),
    entry_of("lane.set_destination", lanes::set_destination),
    entry_of("lane.set_play_quantize", lanes::set_play_quantize),
    entry_of("lane.set_play_shift", lanes::set_play_shift),
    entry_of("region.set_gain", regions::set_gain),
    entry_of("region.rename", regions::rename),
    entry_of("region.move", regions::move_region),
    entry_of("region.copy", regions::copy_region),
    entry_of("region.trim", regions::trim),
    entry_of("region.split", regions::split),
    entry_of("region.delete", regions::delete),
    entry_of("region.set_fades", regions::set_fades),
    entry_of("region.mute", regions::mute),
    entry_of("region.create", regions::create),
    entry_of("region.loop", regions::loop_),
    entry_of("region.join", regions::join),
    entry_of("midi.write_notes", midi::write_notes),
    entry_of("midi.delete_notes", midi::delete_notes),
    entry_of("midi.move_notes", midi::move_notes),
    entry_of("midi.set_notes", midi::set_notes),
    entry_of("midi.write_controller", midi::write_controller),
    entry_of("file.import_midi", midi::import_onto_track),
    entry_of("sequence.rename", sequences::rename),
    entry_of("sequence.delete", sequences::delete),
    entry_of("sequence.set_comment", sequences::set_comment),
    entry_of("sequence.set_key_slot", sequences::set_key_slot),
    chore("transport.set_tempo"),
    chore("transport.set_meter"),
    chore("transport.remove_tempo"),
    chore("transport.remove_meter"),
    chore("marker.move"),
    entry_of("drum.add_row", content::add_row),
    entry_of("drum.rename_row", content::rename_row),
    entry_of("drum.set_row_note", content::set_row_note),
    entry_of("drum.split_row", content::split_or_remove_row),
    entry_of("drum.remove_row", content::split_or_remove_row),
    entry_of("track.choose_take", content::take),
    entry_of("track.rename_take", content::take),
    entry_of("track.delete_take", content::take),
    entry_of("lane.set_input", routing::set_input),
    entry_of("lane.set_monitor", routing::set_monitor),
    entry_of("lane.set_input_fx", routing::set_input_fx),
    entry_of("lane.set_fx_acts_on", routing::set_fx_acts_on),
    entry_of("lane.set_mpe", routing::set_lane_mpe),
    entry_of("lane.track_synth", routing::track_synth),
    entry_of(
        "destination.set_return_latency",
        routing::set_return_latency,
    ),
    entry_of("destination.set_midi_mix", routing::set_midi_mix),
    entry_of("destination.set_mpe", routing::set_destination_mpe),
    entry_of("destination.add_midi", routing::add_midi),
    entry_of("destination.edit_midi", routing::edit_midi),
    entry_of("region.remove_fades", regions::remove_fades),
    entry_of("region.crossfade", regions::crossfade),
    entry_of("region.remove_crossfade", regions::remove_crossfade),
    entry_of("sequence.make_reference", references::make_reference),
    entry_of("sequence.set_reference", references::set_reference),
    entry_of("sequence.make_private_copy", references::make_private_copy),
    entry_of("sequence.flatten", references::flatten),
    entry_of("sequence.re_point", references::re_point),
    entry_of("media.rename", song::rename_media),
    entry_of("media.remove", song::remove_media),
    entry_of("file.set_song_info", song::set_song_info),
    entry_of("transport.set_click", song::set_click),
    mixer("mixer.set_sidechain"),
    mixer("mixer.replace_insert"),
    mixer("automation.set_mode"),
    mixer("mixer.load_preset"),
    entry_of("looper.undo_layer", looper::change),
    entry_of("looper.redo_layer", looper::change),
    entry_of("looper.reverse", looper::change),
    entry_of("looper.half", looper::change),
    entry_of("looper.set_length", looper::change),
    entry_of("looper.set_level", looper::change),
    entry_of("looper.set_option", looper::change),
    entry_of("looper.set_output", looper::change),
    entry_of("pattern.create", pattern::create),
    entry_of("pattern.set_steps", pattern::set_steps),
    entry_of("pattern.set_row", pattern::set_row),
    entry_of("pattern.add_row", pattern::add_row),
    entry_of("pattern.remove_row", pattern::edit_row),
    entry_of("pattern.row_up", pattern::edit_row),
    entry_of("pattern.row_down", pattern::edit_row),
    entry_of("pattern.spread", pattern::edit_row),
    entry_of("pattern.turn", pattern::edit_row),
    entry_of("pattern.set_swing", pattern::set_swing),
    entry_of("pattern.to_notes", pattern::to_notes),
    entry_of("pattern.from_notes", pattern::from_notes),
];

/// The table's row for `id`.
pub fn entry(id: &str) -> Option<&'static Entry> {
    TABLE.iter().find(|e| e.id == id)
}

/// The undo step `cmds` (built for `id` on `doc`, not empty) make, as
/// the app's own handler names it: a chore's
/// [`chores::label`](crate::chores::label); a mixer, group or creative
/// edit's [`mixer_chores::step_label`](crate::mixer_chores::step_label)
/// with its registry title; the Built-in Synth's sound "Set Built-in
/// Synth Sound", as [`Session::set_builtin_sound`] names it; else the
/// first command's label, as `Session::edit` names it.
///
/// [`Session::set_builtin_sound`]: crate::session::Session::set_builtin_sound
pub fn step_label(doc: &Document, id: &str, cmds: &[Command]) -> String {
    use core_control::registry::CREATIVE_IDS;
    if crate::chores::CHORE_IDS.contains(&id) {
        if let Some(cmd) = cmds.first() {
            return crate::chores::label(id, cmd);
        }
    }
    if crate::mixer_chores::builds(id) || CREATIVE_IDS.contains(&id) {
        let title = core_control::registry::find(id).map_or("", |spec| spec.title);
        return crate::mixer_chores::step_label(doc, id, title, cmds);
    }
    if id == "destination.set_sound" {
        return SET_BUILTIN_SOUND.to_string();
    }
    // The destination editor's one step, whichever of its commands comes
    // first (a rename, then the port and channel).
    if id == "destination.edit_midi" {
        return "Edit Destination".to_string();
    }
    // The pool's Delete: the regions go inside the one step "Remove
    // Media", as `Session::remove_media` names it.
    if id == "media.remove" {
        return "Remove Media".to_string();
    }
    cmds.first()
        .map(|c| c.label(doc).to_string())
        .unwrap_or_default()
}

/// The Built-in Synth sound's undo step (release-fixes Task 8).
pub const SET_BUILTIN_SOUND: &str = "Set Built-in Synth Sound";

/// `id`'s core-model commands on `doc`; an id the table does not hold is
/// refused.
pub fn translate(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let e =
        entry(id).ok_or_else(|| args::model(format!("Co-Producer cannot preview {id} yet.")))?;
    (e.translate)(doc, id, args, host)
}
