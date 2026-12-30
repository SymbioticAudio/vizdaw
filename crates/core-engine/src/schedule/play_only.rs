//! Bounce in Place: play only the chosen parts of a song.

use core_model::document::Document;
use core_model::event::EventBody;
use core_model::ids::{DestId, LaneId, StripId};
use core_model::query::ResolvedEvent;
use core_model::query::bounced::{Part, in_part, strip_of_event};
use core_model::query::routing::strip_for;
use std::collections::{BTreeMap, BTreeSet};

/// What one render pass plays: on `strips`, the notes and audio of `parts`
/// alone; everywhere else, everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayOnly {
    /// The chosen parts.
    pub parts: Vec<Part>,
    /// The channels they are taken from.
    pub strips: BTreeSet<StripId>,
}

impl PlayOnly {
    /// Whether `ev` plays. Automation, controllers, program changes and
    /// SysEx always do: they shape what the instrument plays. So do notes
    /// and audio on other channels: they may be a sidechain's key.
    pub fn keeps(&self, doc: &Document, ev: &ResolvedEvent) -> bool {
        self.keeps_on(doc, ev, || strip_of_event(doc, ev))
    }

    /// Drops what [`PlayOnly::keeps`] does not keep from `flat`, with one
    /// strip lookup for each source, not for each event.
    pub(super) fn retain(&self, doc: &Document, flat: &mut Vec<ResolvedEvent>) {
        let mut strips = BTreeMap::new();
        flat.retain(|ev| {
            self.keeps_on(doc, ev, || {
                *strips
                    .entry((ev.dest, ev.audio_out))
                    .or_insert_with(|| strip_of_event(doc, ev))
            })
        });
    }

    /// [`PlayOnly::keeps`], with `ev`'s channel from `strip`.
    fn keeps_on(
        &self,
        doc: &Document,
        ev: &ResolvedEvent,
        strip: impl FnOnce() -> Option<StripId>,
    ) -> bool {
        let sounds = match ev.body {
            EventBody::Note { .. } | EventBody::AudioRegion { .. } => true,
            // On an MPE instrument it is part of its note; without the note
            // it would press the whole zone.
            EventBody::PolyPressure { .. } => ev
                .dest
                .and_then(|d| doc.instruments().get(&d))
                .is_some_and(|d| d.mpe.is_some()),
            _ => false,
        };
        !sounds
            || self.parts.iter().any(|p| in_part(doc, p, ev))
            || strip().is_none_or(|s| !self.strips.contains(&s))
    }

    /// Whether the notes that top-level track `lane`'s playback MIDI
    /// effects send to `dest` play. An effect with a pattern of its own
    /// sounds without any event for [`PlayOnly::keeps`] to drop.
    pub(super) fn keeps_effects(&self, doc: &Document, lane: LaneId, dest: DestId) -> bool {
        self.parts.iter().any(|p| p.lane == lane)
            || strip_for(doc, Some(dest), None).is_none_or(|s| !self.strips.contains(&s))
    }
}
