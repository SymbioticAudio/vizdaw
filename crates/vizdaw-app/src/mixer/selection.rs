//! The mixer selection's group and VCA operations (mixer channel menu
//! slice, design point 5): Group, Ungroup, New VCA from Selection,
//! Assign to VCA and Remove from VCA, on the selected strips. One
//! implementation behind the channel name menu, the mixer bar's Add VCA,
//! the keys and the VCA picker: each runs [`run_op`].

use core_control::{ControlError, ErrorCode};

use super::commands::NO_STRIPS_SELECTED;
use crate::document::DocumentModel;

/// What a selection operation does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixerOp {
    /// A group of the selected strips.
    Group,
    /// Deletes the group every selected strip is in.
    Ungroup,
    /// A VCA of the selected strips.
    NewVca,
    /// Assigns the selected strips `vca` lacks to it.
    Assign { vca: u64 },
    /// Takes `vca`'s members among the selected strips out of it.
    Unassign { vca: u64 },
}

impl MixerOp {
    /// The registered command it runs.
    pub fn command(self) -> &'static str {
        match self {
            MixerOp::Group => "mixer.new_group",
            MixerOp::Ungroup => "mixer.delete_group",
            MixerOp::NewVca => "mixer.new_vca",
            MixerOp::Assign { .. } => "mixer.assign_vca",
            MixerOp::Unassign { .. } => "mixer.unassign_vca",
        }
    }
}

/// The VCA picker a key's Assign to VCA asks for.
pub const ASSIGN_PICKER: &str = "Assign to VCA";
/// The VCA picker a key's Remove from VCA asks for.
pub const REMOVE_PICKER: &str = "Remove from VCA";
/// The status line when a key asks for the picker with no mixer shown.
pub const NO_MIXER_SHOWN: &str = "Show the mixer to pick a VCA.";
/// The status line when a key's Remove from VCA finds no VCA to pick.
pub const NO_VCA_HOLDS: &str = "No VCA holds the selected strips.";

/// The operation a key (or any run with no parameters) of `id` is, when
/// it needs no VCA: Group, Ungroup and New VCA from Selection.
pub fn key_op(id: &str) -> Option<MixerOp> {
    Some(match id {
        "mixer.new_group" => MixerOp::Group,
        "mixer.delete_group" => MixerOp::Ungroup,
        "mixer.new_vca" => MixerOp::NewVca,
        _ => return None,
    })
}

/// The picker a key of `id` opens: Assign to VCA or Remove from VCA.
pub fn key_picker(id: &str) -> Option<&'static str> {
    match id {
        "mixer.assign_vca" => Some(ASSIGN_PICKER),
        "mixer.unassign_vca" => Some(REMOVE_PICKER),
        _ => None,
    }
}

/// A key of `id` (one of the selection's commands) on `doc`: Group,
/// Ungroup and New VCA run [`run_op`]; Assign and Remove from VCA answer
/// `dialog_required` naming their picker, for the window to show (none
/// selected: [`NO_STRIPS_SELECTED`]). `None` for another ID.
pub fn perform_key(id: &str, doc: &mut DocumentModel) -> Option<Result<(), ControlError>> {
    if let Some(op) = key_op(id) {
        run_op(op, doc);
        return Some(Ok(()));
    }
    let picker = key_picker(id)?;
    if doc.selected_member_strips().is_empty() {
        return Some(Err(ControlError::new(
            ErrorCode::Unavailable,
            NO_STRIPS_SELECTED,
        )));
    }
    Some(Err(ControlError::dialog(picker, &["vca", "strips"])))
}

/// Runs `op` on `doc`'s mixer and its selected strips; a refusal is the
/// mixer's alert.
pub fn run_op(op: MixerOp, doc: &mut DocumentModel) {
    doc.with_mixer(|m, d| {
        // The selection's strips as the mixer has them now (a strip can go
        // while no placement refetches).
        m.refetch(d);
        run_on(op, m, d);
    });
}

fn run_on(op: MixerOp, m: &mut super::MixerModel, d: &mut DocumentModel) {
    match op {
        MixerOp::Group => m.group_selection(d),
        MixerOp::Ungroup => m.ungroup_selection(d),
        MixerOp::NewVca => m.new_vca_from_selection(d, true),
        MixerOp::Assign { vca } | MixerOp::Unassign { vca } => {
            let Some(v) = m.vca(vca).cloned() else { return };
            let strips = m.selected_members(d);
            let on = matches!(op, MixerOp::Assign { .. });
            let which: Vec<u64> = if on {
                m.assignable(&strips, &v)
            } else {
                strips
                    .into_iter()
                    .filter(|s| v.members.contains(s))
                    .collect()
            };
            m.assign(d, &which, vca, on);
        }
    }
}
