//! Thin Automation: takes out the automation points a line can lose and
//! still play the same shape. It acts on the selected points; with none
//! selected, on the automation the pane with the keys shows.

use std::collections::HashSet;

use core_control::ControlError;
use core_control::registry::ArgValue;
use vizdaw_ffi::automation::ThinningRow;
use vizdaw_ffi::edit::{EditCommand, EventEdit};
use vizdaw_ffi::events::{AutomationTargetRow, EventKindRow, EventRow};

use crate::clipboard::EditPane;
use crate::commands::{Ran, check_names, failed, ran, unavailable};
use crate::document::DocumentModel;
use crate::editor::{DetailEditorKind, GESTURE_OPEN};
use crate::strip_chart::{ChartSlot, StripLane};

/// The commands [`run`] handles, in menu order, with the setting of each
/// and its title in the Thin Automation submenu.
pub const THIN: [(&str, ThinningRow, &str); 3] = [
    ("automation.thin_low", ThinningRow::Low, "Low"),
    ("automation.thin_medium", ThinningRow::Medium, "Medium"),
    ("automation.thin_high", ThinningRow::High, "High"),
];

/// The submenu's title.
pub const MENU: &str = "Thin Automation";

/// The refusal with nothing to act on.
pub const NOTHING_SHOWN: &str =
    "Select automation points, or a track with its automation lanes open.";

/// The setting of command `id`, if it is one of [`THIN`].
pub fn thinning_of(id: &str) -> Option<ThinningRow> {
    THIN.iter().find(|t| t.0 == id).map(|t| t.1)
}

/// Whether the commands can run now.
pub fn enabled(doc: &DocumentModel) -> bool {
    doc.selected_seq().is_some() && !doc.gesture_open()
}

fn target_of(e: &EventRow) -> Option<AutomationTargetRow> {
    (e.kind == EventKindRow::Automation)
        .then(|| e.automation.as_ref().map(|a| a.target))
        .flatten()
}

/// One point the command may take out.
struct Chosen {
    /// Its sequence and track.
    on: (u64, u64),
    id: u64,
    target: AutomationTargetRow,
}

impl DocumentModel {
    /// The points Thin Automation acts on.
    fn thin_points(&self) -> Vec<Chosen> {
        let selection = self.acted_selection();
        let chosen: HashSet<u64> = selection.events.iter().copied().collect();
        if !chosen.is_empty() {
            let mut seqs: Vec<u64> = selection.lanes.iter().map(|l| l.seq).collect();
            seqs.extend(self.selected_seq());
            seqs.sort_unstable();
            seqs.dedup();
            let mut out = Vec::new();
            for seq in seqs {
                for lane in self.lane_rows(seq).iter() {
                    out.extend(self.points_on((seq, lane.id), |e, _| chosen.contains(&e.id)));
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
        let Some((seq, lane, targets)) = self.shown_automation() else {
            return vec![];
        };
        self.points_on((seq, lane), |_, t| targets.contains(&t))
    }

    /// Track `on`'s automation points that `wanted` takes.
    fn points_on(
        &self,
        on: (u64, u64),
        wanted: impl Fn(&EventRow, AutomationTargetRow) -> bool,
    ) -> Vec<Chosen> {
        self.lane_events(on.0, on.1)
            .iter()
            .filter_map(|e| {
                let target = target_of(e)?;
                wanted(e, target).then_some(Chosen {
                    on,
                    id: e.id,
                    target,
                })
            })
            .collect()
    }

    /// The track whose automation the pane with the keys shows, and which:
    /// a Strip Chart's automation rows, else the selected track's open
    /// lanes.
    fn shown_automation(&self) -> Option<(u64, u64, Vec<AutomationTargetRow>)> {
        let chart = match self.edit_pane() {
            EditPane::Controllers => Some(ChartSlot::Controllers),
            EditPane::Detail(slot)
                if self
                    .detail_in(slot)
                    .is_some_and(|d| d.kind == DetailEditorKind::StripChart) =>
            {
                Some(slot.into())
            }
            _ => None,
        };
        if let Some(slot) = chart {
            let (seq, lane) = self.strip_lane(slot)?;
            let targets = self
                .strip_rows(slot)
                .into_iter()
                .filter_map(|r| match r {
                    StripLane::Automation(t) => Some(t),
                    _ => None,
                })
                .collect();
            return Some((seq, lane, targets));
        }
        let (seq, lane) = (self.selected_seq()?, self.selected_lane()?);
        Some((seq, lane, self.arrange_lanes(seq, lane)))
    }

    /// Whether `t` may hold its values between points: a plug-in's stepped
    /// parameter, or one whose plug-in has not said.
    fn may_hold(&self, t: AutomationTargetRow) -> bool {
        match t {
            AutomationTargetRow::PluginParam { slot, param } => self
                .automation_targets()
                .names
                .param(slot, param)
                .is_none_or(|p| p.stepped),
            _ => false,
        }
    }

    /// Thin Automation: one undo step. Whether points went; the status
    /// line says how many, or why none did.
    pub fn thin_automation(&mut self, thinning: ThinningRow) -> bool {
        let points = self.thin_points();
        if points.is_empty() {
            self.say(NOTHING_SHOWN.to_owned());
            return false;
        }
        let mut stepped: Vec<AutomationTargetRow> = Vec::new();
        for p in &points {
            if !stepped.contains(&p.target) && self.may_hold(p.target) {
                stepped.push(p.target);
            }
        }
        let edit = EditCommand::Event {
            edit: EventEdit::ThinAutomation {
                events: points.iter().map(|p| p.id).collect(),
                thinning,
                stepped,
            },
        };
        if !self.edit(edit) {
            return false;
        }
        let tracks: HashSet<(u64, u64)> = points.iter().map(|p| p.on).collect();
        let left: HashSet<u64> = tracks
            .into_iter()
            .flat_map(|on| self.points_on(on, |_, _| true))
            .map(|p| p.id)
            .collect();
        let gone = points.iter().filter(|p| !left.contains(&p.id)).count();
        self.say(format!(
            "Removed {gone} of {} automation points.",
            points.len()
        ));
        true
    }
}

/// Runs one of [`THIN`] for the menu, a key or the channel.
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    if doc.gesture_open() {
        return Err(unavailable(GESTURE_OPEN));
    }
    let Some(thinning) = thinning_of(id) else {
        return Err(unavailable(&format!("There is no command {id}.")));
    };
    if doc.thin_automation(thinning) {
        return Ok(ran(doc));
    }
    Err(failed(doc.status().unwrap_or(NOTHING_SHOWN).to_owned()))
}
