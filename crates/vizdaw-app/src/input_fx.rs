//! The strip's MIDI FX section's model (Swift `InputFxModel`, plan 5g-1
//! Task 8 and Ruling 16): the chain of one MIDI or instrument track, shown
//! in the channel strip. Every change is one undoable lane edit on the
//! shown sequence. The per-effect settings and the drag-reorder of slots
//! wait for a later slice, so there is no draft here.

use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::input_fx::{ArpModeRow, FeelRow, InputFxKindRow, InputFxRow};
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::tracks::TrackKindRow;

use crate::document::DocumentModel;
use crate::mixer::MixerPlacement;

/// The five input effects, in the Add menu's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputFxName {
    Arpeggiator,
    Transpose,
    Velocity,
    Chord,
    InputQuantize,
}

impl InputFxName {
    pub const ALL: [InputFxName; 5] = [
        InputFxName::Arpeggiator,
        InputFxName::Transpose,
        InputFxName::Velocity,
        InputFxName::Chord,
        InputFxName::InputQuantize,
    ];
}

/// The most effects one chain holds.
pub const MAX_EFFECTS: usize = 8;
/// The status line after a click from the control channel.
pub const SECTION_ON_CHANNEL: &str =
    "MIDI FX opens a menu or a popover: use lane.set_input_fx over the control channel.";
/// The status line after an add past the bound.
pub const CHAIN_FULL: &str = "A chain holds at most 8 effects.";
/// The status line after a second Input Quantize.
pub const ONE_QUANTIZE: &str = "A chain holds one Input Quantize.";

/// The MIDI FX section exists on MIDI and instrument tracks, not audio
/// ones (Ruling 16).
pub fn shows_section(l: &LaneRow) -> bool {
    l.kind != TrackKindRow::Audio
}

/// [`shows_section`], and the chain has an effect that is not bypassed.
pub fn is_lit(l: &LaneRow) -> bool {
    shows_section(l) && l.input_fx.iter().any(|r| !r.bypass)
}

/// Ruling 14's defaults.
pub fn default_kind(n: InputFxName) -> InputFxKindRow {
    match n {
        InputFxName::Arpeggiator => InputFxKindRow::Arpeggiator {
            mode: ArpModeRow::Up,
            division: 16,
            feel: FeelRow::Straight,
            octaves: 1,
            gate: 50,
            velocity: None,
            latch: false,
        },
        InputFxName::Transpose => InputFxKindRow::Transpose { semitones: 12 },
        InputFxName::Velocity => InputFxKindRow::Velocity {
            scale: 100,
            offset: 0,
            min: 1,
            max: 127,
            fixed: None,
        },
        InputFxName::Chord => InputFxKindRow::Chord {
            intervals: vec![4, 7],
        },
        InputFxName::InputQuantize => InputFxKindRow::InputQuantize {
            grid: 3840,
            strength: 100,
        },
    }
}

/// What a row is called.
pub fn title(k: &InputFxKindRow) -> &'static str {
    match k {
        InputFxKindRow::Arpeggiator { .. } => "Arpeggiator",
        InputFxKindRow::Transpose { .. } => "Transpose",
        InputFxKindRow::Velocity { .. } => "Velocity",
        InputFxKindRow::Chord { .. } => "Chord",
        InputFxKindRow::InputQuantize { .. } => "Input Quantize",
    }
}

/// An arpeggiator mode's name.
pub fn mode_title(m: ArpModeRow) -> &'static str {
    match m {
        ArpModeRow::Up => "Up",
        ArpModeRow::Down => "Down",
        ArpModeRow::UpDown => "Up/Down",
        ArpModeRow::DownUp => "Down/Up",
        ArpModeRow::AsPlayed => "As Played",
        ArpModeRow::Random => "Random",
        ArpModeRow::Chord => "Chord",
    }
}

/// The Input Quantize grids by name ("1/16", "1/8T", "1/4."), in
/// `input_quantize_grids` order: for 1/2, 1/4, 1/8, 1/16 and 1/32, the
/// straight, dotted and triplet value. A quarter is 15360 ticks.
pub fn quantize_grids() -> Vec<(String, i64)> {
    const QUARTER: i64 = 15_360;
    let bases = [
        (2, QUARTER * 2),
        (4, QUARTER),
        (8, QUARTER / 2),
        (16, QUARTER / 4),
        (32, QUARTER / 8),
    ];
    bases
        .into_iter()
        .flat_map(|(d, t)| {
            [
                (format!("1/{d}"), t),
                (format!("1/{d}."), t * 3 / 2),
                (format!("1/{d}T"), t * 2 / 3),
            ]
        })
        .collect()
}

fn signed(n: i64) -> String {
    if n < 0 {
        format!("\u{2212}{}", -n)
    } else {
        format!("+{n}")
    }
}

fn grid_title(ticks: i64) -> String {
    quantize_grids()
        .into_iter()
        .find(|(_, t)| *t == ticks)
        .map_or_else(|| format!("{ticks} ticks"), |(n, _)| n)
}

/// A row's settings in one line.
pub fn summary(k: &InputFxKindRow) -> String {
    match k {
        InputFxKindRow::Arpeggiator {
            mode,
            division,
            feel,
            octaves,
            gate,
            ..
        } => {
            let suffix = match feel {
                FeelRow::Straight => "",
                FeelRow::Dotted => ".",
                FeelRow::Triplet => "T",
            };
            format!(
                "{} 1/{division}{suffix} \u{B7} {octaves} oct \u{B7} {gate}%",
                mode_title(*mode)
            )
        }
        InputFxKindRow::Transpose { semitones } => signed(i64::from(*semitones)),
        InputFxKindRow::Velocity {
            scale,
            offset,
            min,
            max,
            fixed,
        } => {
            if let Some(f) = fixed {
                return format!("= {f}");
            }
            let range = if *min != 1 || *max != 127 {
                format!(" {min}\u{2013}{max}")
            } else {
                String::new()
            };
            format!("\u{D7}{scale}% {}{range}", signed(i64::from(*offset)))
        }
        InputFxKindRow::Chord { intervals } => intervals
            .iter()
            .map(|i| signed(i64::from(*i)))
            .collect::<Vec<_>>()
            .join(" "),
        InputFxKindRow::InputQuantize { grid, strength } => {
            format!("{} \u{B7} {strength}%", grid_title(*grid))
        }
    }
}

/// Where a slot's settings popover shows: one at a time (Ruling 16).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsSlot {
    pub placement: MixerPlacement,
    pub strip: u64,
    pub index: usize,
}

/// The editor's state: the lane whose chain is open, the selected slot and
/// the slot whose settings popover shows.
#[derive(Default)]
pub struct InputFx {
    lane: Option<u64>,
    selected: Option<usize>,
    settings: Option<SettingsSlot>,
}

impl InputFx {
    /// Shows `lane`'s chain with nothing selected (and no popover).
    pub fn open(&mut self, lane: u64) {
        self.lane = Some(lane);
        self.selected = None;
        self.settings = None;
    }

    /// Closes the editor and the popover.
    pub fn close(&mut self) {
        *self = InputFx::default();
    }

    pub fn lane(&self) -> Option<u64> {
        self.lane
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn settings(&self) -> Option<SettingsSlot> {
        self.settings
    }
}

impl DocumentModel {
    /// The MIDI FX editor's state.
    pub fn input_fx(&self) -> &InputFx {
        &self.input_fx
    }

    /// Opens the editor on `lane` (nothing selected).
    pub fn midi_fx_open(&mut self, lane: u64) {
        self.input_fx.open(lane);
    }

    /// `lane`'s chain as its slots show it.
    pub fn midi_fx_chain(&self, lane: &LaneRow) -> Vec<InputFxRow> {
        lane.input_fx.clone()
    }

    /// Opens the editor on `lane` unless it is already the open one, so a
    /// second click on the same track keeps the selection.
    fn midi_fx_focus(&mut self, lane: u64) {
        if self.input_fx.lane != Some(lane) {
            self.input_fx.open(lane);
        }
    }

    /// The open lane's chain as the document holds it; empty when the lane
    /// is gone (an Undo removed it).
    fn midi_fx_committed(&self) -> Vec<InputFxRow> {
        let Some(lane) = self.input_fx.lane else {
            return vec![];
        };
        self.lanes()
            .iter()
            .find(|l| l.id == lane)
            .map(|l| l.input_fx.clone())
            .unwrap_or_default()
    }

    fn midi_fx_lane_exists(&self) -> bool {
        self.input_fx
            .lane
            .is_some_and(|id| self.lanes().iter().any(|l| l.id == id))
    }

    /// One lane edit on the shown sequence; false when refused or the lane
    /// is gone.
    fn midi_fx_send(&mut self, chain: Vec<InputFxRow>) -> bool {
        let (Some(lane), Some(seq)) = (self.input_fx.lane, self.selected_seq()) else {
            return false;
        };
        if !self.midi_fx_lane_exists() {
            return false;
        }
        self.edit(EditCommand::Lane {
            edit: LaneEdit::SetInputFx { seq, lane, chain },
        })
    }

    /// A click on the empty slot: opens the editor on `lane`. True when
    /// the caller may pop up the effect menu; with the channel on it may
    /// not, and the status line says why.
    pub fn midi_fx_click_empty(&mut self, lane: u64, channel_on: bool) -> bool {
        self.midi_fx_focus(lane);
        if channel_on {
            self.set_status(Some(SECTION_ON_CHANNEL.into()));
            return false;
        }
        true
    }

    /// A click on slot `i`: opens on `lane`, selects `i` and shows its
    /// settings in `p`; with the channel on, the status line instead.
    pub fn midi_fx_click_slot(
        &mut self,
        i: usize,
        lane: u64,
        strip: u64,
        p: MixerPlacement,
        channel_on: bool,
    ) {
        self.midi_fx_focus(lane);
        self.input_fx.selected = Some(i);
        if channel_on {
            self.set_status(Some(SECTION_ON_CHANNEL.into()));
        } else {
            self.input_fx.settings = Some(SettingsSlot {
                placement: p,
                strip,
                index: i,
            });
        }
    }

    pub fn midi_fx_shows_settings(&self, strip: u64, i: usize, p: MixerPlacement) -> bool {
        self.input_fx.settings
            == Some(SettingsSlot {
                placement: p,
                strip,
                index: i,
            })
    }

    /// The popover closed; the editor stays open.
    pub fn midi_fx_close_settings(&mut self) {
        self.input_fx.settings = None;
    }

    /// The slot's bypass dot: opens on `lane`, then flips row `i`. A plain
    /// toggle that opens nothing, so the channel may press it.
    pub fn midi_fx_toggle_bypass(&mut self, i: usize, lane: u64) {
        self.midi_fx_focus(lane);
        let Some(row) = self.midi_fx_committed().get(i).cloned() else {
            return;
        };
        self.midi_fx_set_bypass(i, !row.bypass);
    }

    /// Adds `n`'s default at the end and selects it. Refused past 8
    /// effects and for a second Input Quantize: the status line says why.
    pub fn midi_fx_add(&mut self, n: InputFxName) {
        if !self.midi_fx_lane_exists() {
            return;
        }
        let mut rows = self.midi_fx_committed();
        if rows.len() >= MAX_EFFECTS {
            self.set_status(Some(CHAIN_FULL.into()));
            return;
        }
        if n == InputFxName::InputQuantize
            && rows
                .iter()
                .any(|r| matches!(r.kind, InputFxKindRow::InputQuantize { .. }))
        {
            self.set_status(Some(ONE_QUANTIZE.into()));
            return;
        }
        let at = rows.len();
        rows.push(InputFxRow {
            kind: default_kind(n),
            bypass: false,
        });
        if self.midi_fx_send(rows) {
            self.input_fx.selected = Some(at);
        }
    }

    /// Removes row `i`; the selection follows.
    pub fn midi_fx_remove(&mut self, i: usize) {
        let mut rows = self.midi_fx_committed();
        if i >= rows.len() {
            return;
        }
        rows.remove(i);
        if !self.midi_fx_send(rows) {
            return;
        }
        self.input_fx.selected = self.input_fx.selected.and_then(|s| {
            if s == i {
                None
            } else if s > i {
                Some(s - 1)
            } else {
                Some(s)
            }
        });
    }

    /// Bypasses or restores row `i`.
    pub fn midi_fx_set_bypass(&mut self, i: usize, on: bool) {
        let mut rows = self.midi_fx_committed();
        let Some(row) = rows.get_mut(i) else { return };
        if row.bypass == on {
            return;
        }
        row.bypass = on;
        self.midi_fx_send(rows);
    }
}
