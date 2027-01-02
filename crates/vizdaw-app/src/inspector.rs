//! The left pane's Inspector: its rows, and the Region name field's draft
//! (Swift `M/PaneContent.swift:83-188`, `M/DocumentModel.swift:656-705`).

use vizdaw_ffi::DestRow;
use vizdaw_ffi::edit::{AudioEdit, EditCommand};
use vizdaw_ffi::events::{EventRow, FadeRow};
use vizdaw_ffi::mixer::{StripKindRow, StripRow};
use vizdaw_ffi::snapshot::LaneRow;

use crate::audio_editor::handles::FADE_SHAPES;
use crate::document::DocumentModel;
use crate::lane_inputs::LaneInputs;

/// Shown when no track and no region is selected (`M/PaneContent.swift:141`).
pub const EMPTY_MESSAGE: &str = "Select a track or a region.";

/// The Region name field's label (`S/PaneViews.swift:187`).
pub const REGION_NAME_LABEL: &str = "Region name";

/// What a row shows: text, or the region's name, which can be typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorRowKind {
    Text,
    RegionName,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectorRow {
    pub label: String,
    pub value: String,
    pub kind: InspectorRowKind,
}

impl InspectorRow {
    pub fn text(label: impl Into<String>, value: impl Into<String>) -> Self {
        InspectorRow {
            label: label.into(),
            value: value.into(),
            kind: InspectorRowKind::Text,
        }
    }
}

/// The inspector's rows: the followed lane's, then the single selected
/// audio region's, with fades in ms at `sample_rate` (frames without one).
pub fn rows(
    lane: Option<&LaneRow>,
    region: Option<&EventRow>,
    region_name: Option<&str>,
    dests: &[DestRow],
    strips: &[StripRow],
    sample_rate: f64,
) -> Vec<InspectorRow> {
    let mut out = vec![];
    if let Some(lane) = lane {
        let mut plays = "Nothing".to_owned();
        if let Some(p) = lane.audio_out {
            if let Some(s) = strips
                .iter()
                .find(|s| s.kind == StripKindRow::AudioPath { path: p })
            {
                plays = format!("Audio: {}", s.name);
            }
        } else if let Some(d) = lane.midi_dest
            && let Some(dest) = dests.iter().find(|x| x.id == d)
        {
            plays = dest.name.clone();
        }
        out.extend([
            InspectorRow::text("Name", lane.name.clone()),
            InspectorRow::text("Plays", plays),
            InspectorRow::text("Input", LaneInputs::title_of(lane)),
            InspectorRow::text("Monitor", LaneInputs::monitor_label(lane.monitor)),
            InspectorRow::text("Takes", lane.take_count.to_string()),
            InspectorRow::text("Armed", if lane.arm { "Yes" } else { "No" }),
        ]);
    }
    if let Some(region) = region {
        out.push(InspectorRow {
            label: "Region".into(),
            value: region_name.unwrap_or("Region").to_owned(),
            kind: InspectorRowKind::RegionName,
        });
        out.push(InspectorRow::text(
            "Gain",
            format!("{:.1} dB", region.gain_db),
        ));
        out.push(if region.crossfade {
            InspectorRow::text("Crossfade", crossfade_text(&region.fade_in, sample_rate))
        } else {
            InspectorRow::text("Fade In", fade_text(region.fade_in.length, sample_rate))
        });
        out.push(InspectorRow::text(
            "Fade Out",
            fade_text(region.fade_out.length, sample_rate),
        ));
    }
    out
}

/// A crossfade's length and shape: "10 ms, Equal Power".
fn crossfade_text(fade: &FadeRow, rate: f64) -> String {
    let shape = FADE_SHAPES
        .iter()
        .find(|(s, _)| *s == fade.shape)
        .map_or("Linear", |(_, t)| *t);
    format!("{}, {shape}", fade_text(fade.length, rate))
}

/// A fade's length: "<n> frames" without a rate, else whole ms.
pub fn fade_text(frames: i64, rate: f64) -> String {
    if rate <= 0. {
        return format!("{frames} frames");
    }
    format!("{:.0} ms", frames as f64 / rate * 1000.)
}

/// The Region name field's draft: typed for `event`, whose own name was
/// `name` when typing began.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RegionNameDraft {
    pub(crate) event: u64,
    pub(crate) text: String,
    pub(crate) name: String,
}

/// What a region's new name says when its track hid while it was typed:
/// the region goes by its old name. An empty name is none.
fn renamed_text(old: &str, new: &str, track: &str) -> String {
    let region = match old {
        "" => "A region without a name".to_owned(),
        _ => format!("Region \u{201C}{old}\u{201D}"),
    };
    let done = match new {
        "" => "has no name of its own now".to_owned(),
        _ => format!("is now named \u{201C}{new}\u{201D}"),
    };
    format!("{region} on the hidden track {track} {done}.")
}

impl DocumentModel {
    /// The inspector's rows now: the followed lane and the edited region.
    pub fn inspector_rows(&self, dests: &[DestRow], strips: &[StripRow]) -> Vec<InspectorRow> {
        let edited = self.edited_region();
        let region = edited.as_ref().map(|e| &e.row);
        let name = region.and_then(|r| {
            r.region_name
                .as_deref()
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
                .or_else(|| edited.as_ref()?.media.as_ref().map(|m| m.name.clone()))
        });
        let file_rate = edited
            .as_ref()
            .and_then(|e| e.media.as_ref())
            .map(|m| m.sample_rate)
            .filter(|r| *r > 0);
        let rate = file_rate
            .or_else(|| self.project_info().map(|i| i.format.sample_rate))
            .unwrap_or(0);
        let mut out = rows(
            self.focus_lanes().first().copied(),
            region,
            name.as_deref(),
            dests,
            strips,
            f64::from(rate),
        );
        // A single selected MIDI region shows its name field (slice
        // midi-regions Task 12); it has no gain or fades.
        if region.is_none()
            && let Some(block) = self.selected_midi_region()
        {
            out.push(InspectorRow {
                label: "Region".into(),
                value: block.name.unwrap_or_else(|| "Region".to_owned()),
                kind: InspectorRowKind::RegionName,
            });
        }
        out
    }

    /// The block of MIDI region `region` on the shown sequence's tracks.
    fn midi_region_block(&self, region: u64) -> Option<vizdaw_ffi::blocks::BlockRow> {
        self.lanes().iter().find_map(|l| {
            self.blocks(l.id)
                .iter()
                .find(|b| {
                    b.kind == vizdaw_ffi::blocks::BlockKind::MidiRegion && b.region == Some(region)
                })
                .cloned()
        })
    }

    /// The MIDI region the inspector shows: the only selected event, when
    /// it is a MIDI region.
    fn selected_midi_region(&self) -> Option<vizdaw_ffi::blocks::BlockRow> {
        let [id] = self.selection().events.as_slice() else {
            return None;
        };
        self.midi_region_block(*id)
    }

    /// The region the inspector's name field edits, with the placeholder
    /// shown for an unnamed one: the edited audio region (its file's
    /// name), or the single selected MIDI region ("Region").
    pub fn inspected_region(&self) -> Option<(u64, String)> {
        if let Some(r) = self.edited_region() {
            return Some((
                r.row.id,
                r.media.map_or_else(|| "Region".to_owned(), |m| m.name),
            ));
        }
        self.selected_midi_region()
            .and_then(|b| b.region)
            .map(|r| (r, "Region".to_owned()))
    }

    /// Region `event`'s own name ("" without one).
    fn own_region_name(&self, event: u64) -> String {
        match self.edited_region() {
            Some(r) if r.row.id == event => r.row.region_name.unwrap_or_default(),
            _ => self
                .midi_region_block(event)
                .and_then(|b| b.name)
                .unwrap_or_default(),
        }
    }

    /// Names region `event` (empty clears the name): one undo step.
    pub fn rename_region(&mut self, event: u64, name: &str) -> bool {
        if self.midi_region_block(event).is_some() {
            return self.rename_region_block(event, name);
        }
        self.edit(EditCommand::Audio {
            edit: AudioEdit::SetName {
                event,
                name: (!name.is_empty()).then(|| name.to_owned()),
            },
        })
    }

    /// The Region name field's text for `event`: the draft, else the
    /// region's own name ("" without one: the file's name is the
    /// placeholder).
    pub fn region_name_text(&self, event: u64) -> String {
        if let Some(d) = &self.region_name_draft
            && d.event == event
        {
            return d.text.clone();
        }
        self.own_region_name(event)
    }

    pub fn edit_region_name(&mut self, event: u64, text: &str) {
        if let Some(d) = &mut self.region_name_draft
            && d.event == event
        {
            d.text = text.to_owned();
            return;
        }
        // Another region's draft is committed first: it never carries over.
        self.commit_region_name();
        let name = self.own_region_name(event);
        self.region_name_draft = Some(RegionNameDraft {
            event,
            text: text.to_owned(),
            name,
        });
    }

    pub fn cancel_region_name(&mut self) {
        self.region_name_draft = None;
    }

    /// Return in the field: one rename of the region the draft was typed
    /// for, when the trimmed text differs from its name then (blank clears
    /// it). A draft whose region was deleted meanwhile goes quietly; when
    /// its track hid meanwhile, the status line says what was renamed.
    pub fn commit_region_name(&mut self) {
        let Some(d) = self.region_name_draft.take() else {
            return;
        };
        let name = d.text.trim();
        if name == d.name {
            return;
        }
        let Some((track, row)) = self.region_on(d.event) else {
            return;
        };
        let (lane, track) = (track.id, track.name.clone());
        let seen = |m: &Self| m.selected_seq().is_some_and(|s| m.lane_in_sight(s, lane));
        if self.rename_region(d.event, name) && !seen(self) {
            let old = row.region_name.unwrap_or_default();
            self.say(renamed_text(&old, name, &track));
        }
    }

    /// The shown sequence's track that event `event` is still on, and its
    /// row.
    fn region_on(&self, event: u64) -> Option<(&LaneRow, EventRow)> {
        let seq = self.selected_seq()?;
        self.lanes().iter().find_map(|l| {
            let rows = self.lane_events_read(seq, l.id).rows;
            let row = rows.iter().find(|e| e.id == event)?;
            Some((l, row.clone()))
        })
    }

    /// The inspector's region changed or the field went away: the draft
    /// goes to the region it was typed for.
    pub fn region_selection_changed(&mut self) {
        self.commit_region_name();
    }

    /// The draft as (event, text), if any.
    pub fn region_name_draft(&self) -> Option<(u64, &str)> {
        self.region_name_draft
            .as_ref()
            .map(|d| (d.event, d.text.as_str()))
    }
}
