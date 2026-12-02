//! The Piano Roll's expression pane: the per-note controller kinds it
//! can show and the saved choice (Swift `ExpressionKind`).
//!
//! `S/` is `app/Sources/VizDAW`, `M/` is `VizDAWAppModel`, `E/` is
//! `VizDAWEditors`.

use serde_json::{Map, Value, json};
use vizdaw_ffi::events::PerNoteKindRow;

use crate::document::DocumentModel;

/// The pane's accessibility group and the bar's toggle title
/// (`S/PianoRollPane.swift:71`).
pub const EXPRESSION: &str = "Expression";

/// A MIDI 2.0 per-note controller the pane shows
/// (`M/PianoRollSettings.swift:5-8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExpressionKind {
    PitchBend,
    Registered(u8),
    Assignable(u8),
}

impl ExpressionKind {
    /// The menu's kinds, in Swift's order (`M/PianoRollSettings.swift:10-13`).
    pub const CHOICES: [ExpressionKind; 11] = [
        ExpressionKind::PitchBend,
        ExpressionKind::Registered(1),
        ExpressionKind::Registered(2),
        ExpressionKind::Registered(3),
        ExpressionKind::Registered(7),
        ExpressionKind::Registered(10),
        ExpressionKind::Registered(74),
        ExpressionKind::Assignable(1),
        ExpressionKind::Assignable(2),
        ExpressionKind::Assignable(3),
        ExpressionKind::Assignable(4),
    ];

    /// `registeredNames` (`M/PianoRollSettings.swift:15-17`).
    fn registered_name(index: u8) -> Option<&'static str> {
        match index {
            1 => Some("Modulation"),
            2 => Some("Breath"),
            3 => Some("Pitch 7.25"),
            7 => Some("Volume"),
            10 => Some("Pan"),
            74 => Some("Timbre"),
            _ => None,
        }
    }

    /// The menu title (`M/PianoRollSettings.swift:35-41`).
    pub fn title(self) -> String {
        match self {
            ExpressionKind::PitchBend => "Per-Note Pitch Bend".to_string(),
            ExpressionKind::Registered(i) => match Self::registered_name(i) {
                Some(name) => format!("Registered {i} ({name})"),
                None => format!("Registered {i}"),
            },
            ExpressionKind::Assignable(i) => format!("Assignable {i}"),
        }
    }

    /// The pane header's label (`E/Expression.swift:76-82`).
    pub fn short_title(self) -> String {
        match self {
            ExpressionKind::PitchBend => "Bend".to_string(),
            ExpressionKind::Registered(i) => format!("Reg {i}"),
            ExpressionKind::Assignable(i) => format!("Asg {i}"),
        }
    }

    /// A note's value before its first point: centre for pitch bend
    /// (`M/PianoRollSettings.swift:44`).
    pub fn neutral(self) -> u32 {
        if self == ExpressionKind::PitchBend {
            0x8000_0000
        } else {
            0
        }
    }

    /// The engine's row (`M/PianoRollSettings.swift:27-33`).
    pub fn row(self) -> PerNoteKindRow {
        match self {
            ExpressionKind::PitchBend => PerNoteKindRow::PitchBend,
            ExpressionKind::Registered(index) => PerNoteKindRow::Registered { index },
            ExpressionKind::Assignable(index) => PerNoteKindRow::Assignable { index },
        }
    }

    /// The kind of an engine row (`M/PianoRollSettings.swift:19-25`).
    pub fn of_row(r: PerNoteKindRow) -> Self {
        match r {
            PerNoteKindRow::PitchBend => ExpressionKind::PitchBend,
            PerNoteKindRow::Registered { index } => ExpressionKind::Registered(index),
            PerNoteKindRow::Assignable { index } => ExpressionKind::Assignable(index),
        }
    }

    /// Swift's enum JSON: `{"pitchBend":{}}`, `{"registered":{"_0":n}}`
    /// or `{"assignable":{"_0":n}}` with `n` a byte.
    pub fn from_json(v: &Value) -> Option<Self> {
        let obj = v.as_object()?;
        let [(kind, payload)] = obj.iter().collect::<Vec<_>>()[..] else {
            return None;
        };
        let payload = payload.as_object()?;
        let index = |p: &Map<String, Value>| {
            p.get("_0")
                .and_then(Value::as_u64)
                .and_then(|n| u8::try_from(n).ok())
        };
        match kind.as_str() {
            "pitchBend" => Some(ExpressionKind::PitchBend),
            "registered" => index(payload).map(ExpressionKind::Registered),
            "assignable" => index(payload).map(ExpressionKind::Assignable),
            _ => None,
        }
    }

    /// The saved form, Swift's enum JSON.
    pub fn json(self) -> Value {
        match self {
            ExpressionKind::PitchBend => json!({"pitchBend": {}}),
            ExpressionKind::Registered(i) => json!({"registered": {"_0": i}}),
            ExpressionKind::Assignable(i) => json!({"assignable": {"_0": i}}),
        }
    }
}

/// The pane's accessibility label (`E/ExpressionPaneView.swift:215`).
pub fn group_label(kind: ExpressionKind) -> String {
    format!("Expression: {}", kind.title())
}

impl DocumentModel {
    /// Saves the pane's kind in the layout's `pianoRoll.expression`.
    pub fn set_roll_expression_kind(&mut self, kind: ExpressionKind) {
        self.update_layout(|l| l.piano_roll.expression = kind.json());
    }
}
