//! The channels of hidden tracks leave the mixer; they still play. Hiding
//! is per sequence and the mixer per song, so a channel hides only while
//! every track that plays it, in any sequence, is hidden. One no track
//! plays stays, and so do buses, VCAs and master.
//!
//! A channel is deselected the moment it hides. A controller, or a hidden
//! track's own editor, may select it again; an action on the selected
//! strips then leaves it alone unless the left pane shows it
//! ([`MixerModel::acted_strips`]).

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use vizdaw_ffi::mixer::{DestRow, StripKindRow, StripRow};
use vizdaw_ffi::revs::LaneRev;
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::track_plays::TrackPlaysRow;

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

/// What plays where ([`TrackPlaysRow`]), read again only once a track
/// changed.
#[derive(Default)]
pub(super) struct Plays(Mutex<Option<PlaysAt>>);

/// The rows, and the track revisions they were read at.
type PlaysAt = (Vec<LaneRev>, Arc<[TrackPlaysRow]>);

/// The hidden channels: strips, and destinations.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HiddenChannels {
    pub strips: BTreeSet<u64>,
    /// The destinations only hidden tracks play, external or not. Several
    /// can share the built-in synth's strip.
    pub dests: BTreeSet<u64>,
}

impl HiddenChannels {
    /// Of `tracks`, every sequence's.
    fn of(tracks: &[TrackPlaysRow], dests: &[DestRow], strips: &[StripRow]) -> Self {
        let (mut hidden, mut seen) = (HiddenChannels::default(), HiddenChannels::default());
        for t in tracks {
            let set = if t.hidden { &mut hidden } else { &mut seen };
            set.dests.extend(&t.dests);
            let through = |d: &u64| StripFocus::strip_of_dest(*d, dests, strips);
            let audio = strips.iter().filter(
                |s| matches!(s.kind, StripKindRow::AudioPath { path } if t.paths.contains(&path)),
            );
            set.strips.extend(audio.map(|s| s.id));
            set.strips.extend(t.dests.iter().filter_map(through));
        }
        hidden.strips.retain(|s| !seen.strips.contains(s));
        hidden.dests.retain(|d| !seen.dests.contains(d));
        // An instrument's extra outputs go with its main one.
        let extra = strips.iter().filter(|s| {
            matches!(s.kind, StripKindRow::InstrumentOutput { dest, .. } if hidden.dests.contains(&dest))
        });
        hidden.strips.extend(extra.map(|s| s.id));
        hidden
    }

    /// `doc`'s, among the strips and destinations a mixer read gave.
    /// Nothing is read while no track is hidden. `None` while a busy core
    /// cannot say.
    pub(super) fn read(
        doc: &DocumentModel,
        dests: &[DestRow],
        strips: &[StripRow],
    ) -> Option<Self> {
        if !doc.snapshot().hidden_tracks {
            return Some(HiddenChannels::default());
        }
        Some(Self::of(&doc.track_plays()?, dests, strips))
    }
}

impl DocumentModel {
    /// What plays where, read once for each change of a track. `None`
    /// while the core cannot say.
    fn track_plays(&self) -> Option<Arc<[TrackPlaysRow]>> {
        let revs = &self.snapshot().lane_revs;
        let mut held = self.mixer.plays.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, rows)) = &*held
            && at == revs
        {
            return Some(rows.clone());
        }
        let rows: Arc<[TrackPlaysRow]> = self.session().track_plays().ok()?.into();
        *held = Some((revs.clone(), rows.clone()));
        Some(rows)
    }

    /// The hidden channels now. The mixer is read only when a track is
    /// hidden and no mixer model is up to date. `None` when it cannot be
    /// said.
    pub(super) fn hidden_channels(&self) -> Option<HiddenChannels> {
        if !self.snapshot().hidden_tracks {
            return Some(HiddenChannels::default());
        }
        if let Some(m) = self.mixer().filter(|m| !m.needs_refresh(self)) {
            return Some(m.hidden.clone());
        }
        self.hidden_among(&self.session().mixer().ok()?.strips)
    }

    /// As [`DocumentModel::hidden_channels`], among `strips` just read.
    pub(super) fn hidden_among(&self, strips: &[StripRow]) -> Option<HiddenChannels> {
        if !self.snapshot().hidden_tracks {
            return Some(HiddenChannels::default());
        }
        let dests = self.session().destinations().ok()?;
        HiddenChannels::read(self, &dests, strips)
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

    /// The destinations the Instruments menu offers: all but the hidden
    /// tracks'.
    pub fn offered_destinations(&self) -> impl Iterator<Item = &DestRow> {
        let hidden = |d: &&DestRow| self.hidden.dests.contains(&d.id);
        self.destinations().iter().filter(move |d| !hidden(d))
    }

    /// Whether the user sees what a strip's control changes of track
    /// `lane` of the shown sequence: it is not hidden, or the left pane
    /// follows it. An editor of its notes shows neither its input nor its
    /// effects.
    pub fn shows_lane(&self, doc: &DocumentModel, lane: &LaneRow) -> bool {
        !lane.hidden
            || self.placements().contains(&MixerPlacement::Strip)
                && doc.focus_lanes().first().is_some_and(|l| l.id == lane.id)
    }

    /// Whether strip `strip` is in sight: it has a column in the mixer, or
    /// the left pane shows it.
    pub fn strip_in_sight(&self, doc: &DocumentModel, strip: u64) -> bool {
        !self.hidden.strips.contains(&strip) || self.left_pane_strip(doc) == Some(strip)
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
