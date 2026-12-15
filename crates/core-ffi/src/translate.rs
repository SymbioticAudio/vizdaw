//! One translator table (gap slice spec §5.2): every Co-Producer change or
//! remove that is a model edit maps here to the function that turns its
//! registry arguments into core-model commands. The preview runs them on a
//! clone of the history; the table's ids are the gate's
//! [`core_control::co_producer::TRANSLATED`], which a test keeps equal.
//!
//! A translator never panics on hostile args: an unknown id, a wrong kind
//! of event or track, or an out-of-range value is `VizError::Model` with
//! words naming the parameter.

// Some readers wait for the gap slice's later translators: drop this
// `allow` once every one is used.
#[allow(dead_code)]
pub(crate) mod args;
pub(crate) mod basic;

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

/// Which of the preview's per-group ask rules an entry's rows follow until
/// the shared ask rule replaces them (gap slice Task 3 deletes this).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyAsk {
    /// Each item's own flag decides (8b Ruling 2).
    Own,
    /// Every item is the composer's work.
    Composers,
    /// The strip an item names decides, with the solo and cut-line rules
    /// (plan 8d Ruling 2, 8e Task 6c).
    Mixer,
    /// As [`LegacyAsk::Mixer`], for automation (plan 8e Ruling 4).
    Creative,
    /// Each item's own flag, and routing into a composer's strip asks
    /// (plan 8e Task 6b).
    Fixes,
}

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
    /// Its rows' ask rule until Task 3.
    pub legacy: LegacyAsk,
}

fn chore(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    Ok(vec![crate::chores::command_for(doc, id, args)?])
}

const fn entry_of(id: &'static str, translate: Translator, legacy: LegacyAsk) -> Entry {
    Entry {
        id,
        translate,
        arm_eq: false,
        legacy,
    }
}

const fn mixer(id: &'static str) -> Entry {
    Entry {
        id,
        translate: crate::mixer_chores::commands_for,
        arm_eq: true,
        legacy: LegacyAsk::Mixer,
    }
}

const fn creative(id: &'static str) -> Entry {
    entry_of(id, crate::creative::commands_for, LegacyAsk::Creative)
}

const fn composers(id: &'static str) -> Entry {
    entry_of(id, chore, LegacyAsk::Composers)
}

const fn fixes(id: &'static str) -> Entry {
    entry_of(id, basic::fixes, LegacyAsk::Fixes)
}

/// Every translated command, in the gate's [`TRANSLATED`] order.
///
/// [`TRANSLATED`]: core_control::co_producer::TRANSLATED
pub const TABLE: &[Entry] = &[
    entry_of("track.rename", basic::track, LegacyAsk::Own),
    entry_of("track.delete", basic::track, LegacyAsk::Own),
    entry_of("mixer.set_colour", basic::colour, LegacyAsk::Own),
    // Ruling 3: every note or marker change is the composer's work, even
    // on Co-Producer's own track.
    composers("modify.quantize_notes"),
    composers("modify.transpose_notes"),
    composers("modify.velocity_notes"),
    composers("marker.rename"),
    composers("marker.remove"),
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
    // Slice s88 Task 10: the sequence's item ("loop set to …"), which is
    // the composer's work.
    entry_of(
        "transport.set_loop_range",
        basic::loop_range,
        LegacyAsk::Composers,
    ),
    entry_of(
        "transport.clear_loop_range",
        basic::loop_range,
        LegacyAsk::Composers,
    ),
    composers("transport.insert_tempo"),
    composers("transport.insert_meter"),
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
