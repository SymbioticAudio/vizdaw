//! The detail pane's content (Swift `EditorTypes.swift`): which editor,
//! on what. Encoded as Swift's `Codable` writes them, so `ui.json` reads
//! in both apps.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::strip_chart::{MAX_ROWS, StripLane};

pub use crate::list::ListFilter;

/// The detail editors. `ui.json` spells them camel-case (`pianoRoll`), the
/// control channel snake-case ([`DetailEditorKind::name`]). One a newer
/// app wrote reads as the Piano Roll.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DetailEditorKind {
    #[default]
    PianoRoll,
    List,
    StripChart,
    DrumGrid,
    StepEditor,
}

impl<'de> Deserialize<'de> for DetailEditorKind {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        Ok(match name.as_str() {
            "list" => DetailEditorKind::List,
            "stripChart" => DetailEditorKind::StripChart,
            "drumGrid" => DetailEditorKind::DrumGrid,
            "stepEditor" => DetailEditorKind::StepEditor,
            _ => DetailEditorKind::PianoRoll,
        })
    }
}

impl DetailEditorKind {
    pub const ALL: [DetailEditorKind; 5] = [
        DetailEditorKind::PianoRoll,
        DetailEditorKind::List,
        DetailEditorKind::StripChart,
        DetailEditorKind::DrumGrid,
        DetailEditorKind::StepEditor,
    ];

    /// The app offers the editor; `in_song`: the song has a pattern, beside
    /// which the Step Editor shows before it is offered.
    pub fn is_available(self, in_song: bool) -> bool {
        self != DetailEditorKind::StepEditor
            || !core_control::pattern::is_hidden("editors.step_editor", in_song)
    }

    /// The editor can be the last-used one, which opens regions that name
    /// no other: patterns open in the Step Editor by themselves, and
    /// nothing else can.
    pub fn is_remembered(self) -> bool {
        self != DetailEditorKind::StepEditor
    }

    pub fn title(self) -> &'static str {
        match self {
            DetailEditorKind::PianoRoll => "Piano Roll",
            DetailEditorKind::List => "List",
            DetailEditorKind::StripChart => "Strip Chart",
            DetailEditorKind::DrumGrid => "Drum Grid",
            DetailEditorKind::StepEditor => "Step Editor",
        }
    }

    /// The control channel's name (`wait detail_kind`, `state.get editor`).
    pub fn name(self) -> &'static str {
        match self {
            DetailEditorKind::PianoRoll => "piano_roll",
            DetailEditorKind::List => "list",
            DetailEditorKind::StripChart => "strip_chart",
            DetailEditorKind::DrumGrid => "drum_grid",
            DetailEditorKind::StepEditor => "step_editor",
        }
    }

    /// The digit of its ⌘ shortcut.
    pub fn key(self) -> &'static str {
        match self {
            DetailEditorKind::PianoRoll => "1",
            DetailEditorKind::List => "2",
            DetailEditorKind::StripChart => "3",
            DetailEditorKind::DrumGrid => "4",
            DetailEditorKind::StepEditor => "6",
        }
    }
}

/// What a detail editor shows. Swift writes `{"block":{"seq":…}}`,
/// `{"lane":{"seq":…,"lane":…}}` and `{"sequence":{"_0":…}}`; a MIDI
/// region (slice midi-regions) is `{"region":{"seq":…,"lane":…,"region":…}}`,
/// its window read live ([`crate::DocumentModel::target_range`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EditorTarget {
    Block {
        seq: u64,
        lane: u64,
        start: i64,
        end: i64,
    },
    Lane {
        seq: u64,
        lane: u64,
    },
    /// A MIDI region of track `lane`: the editors scope to its current
    /// window; gone, it reads as the track.
    Region {
        seq: u64,
        lane: u64,
        region: u64,
    },
    Sequence {
        #[serde(rename = "_0")]
        seq: u64,
    },
}

impl EditorTarget {
    pub fn seq(&self) -> u64 {
        match *self {
            EditorTarget::Block { seq, .. }
            | EditorTarget::Lane { seq, .. }
            | EditorTarget::Region { seq, .. }
            | EditorTarget::Sequence { seq } => seq,
        }
    }

    pub fn lane(&self) -> Option<u64> {
        match *self {
            EditorTarget::Block { lane, .. }
            | EditorTarget::Lane { lane, .. }
            | EditorTarget::Region { lane, .. } => Some(lane),
            EditorTarget::Sequence { .. } => None,
        }
    }

    /// The same thing as `other`: a region is, on whichever track it is.
    pub fn same_as(&self, other: &EditorTarget) -> bool {
        match (*self, *other) {
            (
                EditorTarget::Region { seq, region, .. },
                EditorTarget::Region {
                    seq: s, region: r, ..
                },
            ) => (seq, region) == (s, r),
            (a, b) => a == b,
        }
    }
}

/// A detail editor and its target. Fields this app does not model (the
/// piano roll's `lanes`, the Strip Chart's `stripRows`, …) ride along in
/// `extra`, so a save keeps them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailState {
    pub kind: DetailEditorKind,
    pub target: EditorTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_filter: Option<ListFilter>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl DetailState {
    pub fn new(kind: DetailEditorKind, target: EditorTarget) -> Self {
        DetailState {
            kind,
            target,
            list_filter: None,
            extra: Map::new(),
        }
    }

    /// The piano roll's shown tracks (`lanes`): besides a track target's
    /// own, or exactly those of a sequence target; `None` (also when
    /// malformed) is the default set.
    pub fn lanes(&self) -> Option<Vec<u64>> {
        Vec::<u64>::deserialize(self.extra.get("lanes")?).ok()
    }

    /// Sets the shown tracks; `None` leaves the key out (as Swift omits a
    /// nil optional).
    pub fn set_lanes(&mut self, lanes: Option<Vec<u64>>) {
        match lanes {
            Some(l) => {
                self.extra.insert("lanes".into(), Value::from(l));
            }
            None => {
                self.extra.remove("lanes");
            }
        }
    }

    /// The Strip Chart's rows (`stripRows`); `None` when missing or
    /// malformed: an unknown entry, no rows, or more than `MAX_ROWS + 1`
    /// (the saved rows plus an opening target's row,
    /// `M/StripChartModel.swift:180-190`).
    pub fn strip_rows(&self) -> Option<Vec<StripLane>> {
        Vec::<StripLane>::deserialize(self.extra.get("stripRows")?)
            .ok()
            .filter(|r| (1..=MAX_ROWS + 1).contains(&r.len()))
    }

    /// Sets the Strip Chart's rows; `None` leaves the key out.
    pub fn set_strip_rows(&mut self, rows: Option<Vec<StripLane>>) {
        match rows.and_then(|r| serde_json::to_value(r).ok()) {
            Some(v) => {
                self.extra.insert("stripRows".into(), v);
            }
            None => {
                self.extra.remove("stripRows");
            }
        }
    }

    /// The track the rows were saved for (`stripRowsLane`, Swift's
    /// `LaneKey` `{"seq":…,"lane":…}`); `None` when missing or malformed.
    pub fn strip_rows_lane(&self) -> Option<(u64, u64)> {
        let k = RowsLane::deserialize(self.extra.get("stripRowsLane")?).ok()?;
        Some((k.seq, k.lane))
    }

    /// Sets the rows' track; `None` leaves the key out.
    pub fn set_strip_rows_lane(&mut self, lane: Option<(u64, u64)>) {
        match lane {
            Some((seq, lane)) => {
                self.extra
                    .insert("stripRowsLane".into(), json!({"seq": seq, "lane": lane}));
            }
            None => {
                self.extra.remove("stripRowsLane");
            }
        }
    }
}

/// Swift's `LaneKey` JSON.
#[derive(Deserialize)]
struct RowsLane {
    seq: u64,
    lane: u64,
}
