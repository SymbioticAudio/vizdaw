//! Which strips have the MIDI FX section and which track it edits (Swift
//! `MixerModel.showsMidiFx`, `midiFxLane(for:in:)`, `midiFxKey`).

use vizdaw_ffi::mixer::{StripKindRow, StripRow};
use vizdaw_ffi::snapshot::LaneRow;

use super::model::{MixerModel, MixerPlacement};
use crate::document::DocumentModel;
use crate::input_fx::shows_section;
use crate::view::StripFocus;

/// The disabled "+"'s help.
pub const NO_TRACK_THROUGH_STRIP: &str = "No track in this sequence plays through this strip.";

/// The key a MIDI strip's MIDI FX settings popover shows under
/// (`SettingsSlot::strip`): the destination, else the track, with the top
/// bit set so it never meets an audio strip's ID.
pub fn midi_fx_key(dest: Option<u64>, lane: u64) -> u64 {
    dest.map_or(lane | (3 << 62), |d| d | (1 << 63))
}

impl MixerModel {
    /// Whether `s` has the MIDI FX section (Ruling 16): a plug-in
    /// instrument's main strip or the shared Built-in Synth strip; not an
    /// instrument's extra output, an audio path, a bus or master.
    pub fn shows_midi_fx(&self, s: &StripRow) -> bool {
        matches!(
            s.kind,
            StripKindRow::Instrument { .. } | StripKindRow::BuiltinSynth
        )
    }

    /// The track `s`'s MIDI FX section edits; `None` when the strip has
    /// no section or no track plays through it. The left pane: the focused
    /// track when it plays through `s`; every other placement: of the shown
    /// sequence's tracks that play through `s`, the first armed one, else
    /// the first in sight; a hidden one only while something shows it.
    pub fn midi_fx_lane<'d>(
        &self,
        doc: &'d DocumentModel,
        s: &StripRow,
        p: MixerPlacement,
    ) -> Option<&'d LaneRow> {
        if !self.shows_midi_fx(s) {
            return None;
        }
        let strips = &self.snapshot().strips;
        let dests = &self.destinations;
        self.playing_lane(doc, p, |l| {
            shows_section(l) && StripFocus::strip_of(l, dests, strips) == Some(s.id)
        })
        .filter(|l| p == MixerPlacement::Strip || self.shows_lane(doc, l))
    }
}
