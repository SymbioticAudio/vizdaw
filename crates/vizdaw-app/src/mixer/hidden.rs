//! The channels of hidden tracks leave the mixer; they still play. Hiding
//! is per sequence and the mixer per song, so a channel hides only while
//! every track that uses it, in any sequence, is hidden. One no track uses
//! stays, and so do buses, VCAs and master.
//!
//! A channel is deselected the moment it hides. A controller, or a hidden
//! track's own editor, may select it again; an action on the selected
//! strips then leaves it alone unless the left pane shows it
//! ([`MixerModel::acted_strips`]).

use std::collections::BTreeSet;
use std::sync::Arc;

use vizdaw_ffi::mixer::{DestRow, StripKindRow, StripRow};
use vizdaw_ffi::snapshot::LaneRow;

use super::model::{MixerColumn, MixerModel, MixerPlacement};
use crate::document::DocumentModel;
use crate::view::StripFocus;

/// What typing a strip's name says when the channel hid meanwhile.
pub const NAME_NOT_CHANGED: &str = "Not changed: its track is hidden.";

/// "3 hidden channels left out": what an action over every strip says.
pub fn channels_left_out_text(count: usize) -> String {
    match count {
        1 => "1 hidden channel left out".to_owned(),
        n => format!("{n} hidden channels left out"),
    }
}

/// The hidden channels: strips, and external destinations.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HiddenChannels {
    pub strips: BTreeSet<u64>,
    dests: BTreeSet<u64>,
}

impl HiddenChannels {
    /// Of `lanes`, every sequence's tracks.
    fn of(lanes: &[Arc<[LaneRow]>], dests: &[DestRow], strips: &[StripRow]) -> Self {
        let (mut hidden, mut seen) = (HiddenChannels::default(), HiddenChannels::default());
        for l in lanes.iter().flat_map(|rows| rows.iter()) {
            let set = if l.hidden { &mut hidden } else { &mut seen };
            if let Some(strip) = StripFocus::strip_of(l, dests, strips) {
                set.strips.insert(strip);
            } else if let Some(d) = l.midi_dest
                && dests.iter().any(|x| x.id == d && x.external)
            {
                set.dests.insert(d);
            }
        }
        hidden.strips.retain(|s| !seen.strips.contains(s));
        hidden.dests.retain(|d| !seen.dests.contains(d));
        // An instrument's extra outputs go with its main one.
        let hides = |dest: u64| {
            strips.iter().any(|s| {
                s.kind == StripKindRow::Instrument { dest } && hidden.strips.contains(&s.id)
            })
        };
        let extra: Vec<u64> = strips
            .iter()
            .filter(
                |s| matches!(s.kind, StripKindRow::InstrumentOutput { dest, .. } if hides(dest)),
            )
            .map(|s| s.id)
            .collect();
        hidden.strips.extend(extra);
        hidden
    }

    /// `doc`'s, among the strips and destinations a mixer read gave.
    /// `None` while a busy core cannot say.
    pub(super) fn read(
        doc: &DocumentModel,
        dests: &[DestRow],
        strips: &[StripRow],
    ) -> Option<Self> {
        Some(Self::of(&every_lane(doc)?, dests, strips))
    }
}

/// Every sequence's tracks, as `doc` shows them now.
fn every_lane(doc: &DocumentModel) -> Option<Vec<Arc<[LaneRow]>>> {
    let sequences = &doc.snapshot().sequences;
    let reads = sequences.iter().map(|q| doc.lane_rows_read(q.id));
    reads.map(|r| r.fresh.then_some(r.rows)).collect()
}

impl DocumentModel {
    /// The hidden channels now. The mixer is read only when a track is
    /// hidden and no mixer model is up to date. `None` when it cannot be
    /// said.
    pub(super) fn hidden_channels(&self) -> Option<HiddenChannels> {
        let lanes = every_lane(self)?;
        if !lanes.iter().any(|rows| rows.iter().any(|l| l.hidden)) {
            return Some(HiddenChannels::default());
        }
        if let Some(m) = self.mixer().filter(|m| !m.needs_refresh(self)) {
            return Some(m.hidden.clone());
        }
        let mixer = self.session().mixer().ok()?;
        let dests = self.session().destinations().ok()?;
        Some(HiddenChannels::of(&lanes, &dests, &mixer.strips))
    }

    /// The selected strips an action on the selection changes (see
    /// [`MixerModel::acted_strips`]).
    pub fn acted_strips(&self) -> BTreeSet<u64> {
        match self.mixer() {
            Some(m) => m.acted_strips(self),
            None => self
                .selected_strips()
                .difference(&self.mixer.picked_hidden)
                .copied()
                .collect(),
        }
    }
}

impl MixerModel {
    /// Whether `column` is left out of [`MixerModel::columns`].
    pub fn is_hidden(&self, column: &MixerColumn<'_>) -> bool {
        match column {
            MixerColumn::Audio(s) => self.hidden.strips.contains(&s.id),
            MixerColumn::Midi(d) => self.hidden.dests.contains(&d.id),
            MixerColumn::Vca(_) => false,
        }
    }

    /// Whether strip `strip` has no column in placement `p`. The left pane
    /// shows its track's strip, hidden or not.
    pub fn hides_strip(&self, strip: u64, p: MixerPlacement) -> bool {
        p != MixerPlacement::Strip && self.hidden.strips.contains(&strip)
    }

    /// As [`MixerModel::hides_strip`], for an external destination's.
    pub(super) fn hides_dest(&self, dest: u64, p: MixerPlacement) -> bool {
        p != MixerPlacement::Strip && self.hidden.dests.contains(&dest)
    }

    /// The strip the left pane shows, while it shows one.
    fn left_pane_strip(&self, doc: &DocumentModel) -> Option<u64> {
        if !self.placements().contains(&MixerPlacement::Strip) {
            return None;
        }
        match doc.left_strip(&self.snapshot().strips, self.destinations()) {
            StripFocus::Strip(id) => Some(id),
            _ => None,
        }
    }

    /// The selected strips an action on the selection changes: all but
    /// the hidden ones the left pane does not show.
    pub fn acted_strips(&self, doc: &DocumentModel) -> BTreeSet<u64> {
        let mut out = doc.selected_strips().clone();
        let picked = &doc.mixer.picked_hidden;
        if !picked.is_empty() {
            let shown = self.left_pane_strip(doc);
            out.retain(|s| !picked.contains(s) || Some(*s) == shown);
        }
        out
    }

    /// Every strip, master included, that is in sight, and how many are
    /// not.
    pub(super) fn strips_in_sight(&self, doc: &DocumentModel) -> (Vec<u64>, usize) {
        let shown = self.left_pane_strip(doc);
        let all = &self.snapshot().strips;
        let ids: Vec<u64> = all
            .iter()
            .map(|s| s.id)
            .filter(|s| !self.hidden.strips.contains(s) || Some(*s) == shown)
            .collect();
        let away = all.len() - ids.len();
        (ids, away)
    }

    /// The strip in sight that stands for `strip` when a controller asks
    /// to see it: itself, else the next one shown, else the last.
    pub fn stand_in(&self, strip: u64) -> Option<u64> {
        let shown = |s: &&StripRow| !self.hidden.strips.contains(&s.id);
        let at = self.strips().position(|s| s.id == strip)?;
        let next = self.strips().skip(at).find(shown);
        next.or_else(|| self.strips().filter(shown).last())
            .map(|s| s.id)
    }
}
