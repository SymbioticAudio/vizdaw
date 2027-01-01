//! The strip's MIDI FX section's model (Swift `InputFxModel`, plan 5g-1
//! Task 8 and Ruling 16): the chain of one MIDI or instrument track, shown
//! in the channel strip. Every change is one undoable lane edit on the
//! shown sequence; a slider drags a draft and edits once, at its end. A
//! draft lands only on the effect it began from: one that an Undo or the
//! Co-Producer changed while the slider was held is dropped (slice 10r
//! Ruling 5; Swift wrote it over the new row).

pub mod settings;

use vizdaw_ffi::edit::{EditCommand, FxActsOnRow, LaneEdit};
use vizdaw_ffi::input_fx::{
    ArpModeRow, EuclidOrderRow, EuclidSourceRow, FeelRow, InputFxKindRow, InputFxRow,
};
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::tracks::TrackKindRow;

use crate::document::DocumentModel;
use crate::mixer::MixerPlacement;

/// The six input effects, in the Add menu's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputFxName {
    Arpeggiator,
    Transpose,
    Velocity,
    Chord,
    InputQuantize,
    Euclidean,
}

impl InputFxName {
    pub const ALL: [InputFxName; 6] = [
        InputFxName::Arpeggiator,
        InputFxName::Transpose,
        InputFxName::Velocity,
        InputFxName::Chord,
        InputFxName::InputQuantize,
        InputFxName::Euclidean,
    ];
}

/// The most effects one chain holds.
pub const MAX_EFFECTS: usize = 8;
/// The status line after a click from the control channel.
pub const SECTION_ON_CHANNEL: &str =
    "MIDI FX opens a menu or a popover: use lane.set_input_fx over the control channel.";
/// The undo step of a chain's first effect (the name of its other adds).
pub const ADD_FIRST: &str = "Set Input Effects";
/// The status line after an add past the bound.
pub const CHAIN_FULL: &str = "A chain holds at most 8 effects.";
/// The status line after a second Input Quantize.
pub const ONE_QUANTIZE: &str = "A chain holds one Input Quantize.";

/// The MIDI FX section exists on MIDI and instrument tracks, not audio
/// ones (Ruling 16).
pub fn shows_section(l: &LaneRow) -> bool {
    l.kind != TrackKindRow::Audio
}

/// The section heading's text: "MIDI FX" in both modes. The view draws
/// the transport Play icon after it while the chain acts on playback.
pub fn heading_title(_acts_on: FxActsOnRow) -> &'static str {
    "MIDI FX"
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
        InputFxName::Euclidean => InputFxKindRow::Euclidean {
            steps: 8,
            hits: 3,
            rotation: 0,
            division: 16,
            feel: FeelRow::Straight,
            gate: 50,
            velocity: None,
            source: EuclidSourceRow::Held {
                order: EuclidOrderRow::AllAtOnce,
                latch: false,
            },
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
        InputFxKindRow::Euclidean { .. } => "Euclidean",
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

fn feel_suffix(f: FeelRow) -> &'static str {
    match f {
        FeelRow::Straight => "",
        FeelRow::Dotted => ".",
        FeelRow::Triplet => "T",
    }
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
            let suffix = feel_suffix(*feel);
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
        InputFxKindRow::Euclidean {
            steps,
            hits,
            rotation,
            division,
            feel,
            ..
        } => {
            let shift = if *rotation > 0 {
                format!("+{rotation}")
            } else {
                String::new()
            };
            format!(
                "E({hits},{steps}){shift} 1/{division}{}",
                feel_suffix(*feel)
            )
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

/// A slider's draft: the slot it was grabbed on, the effect that slot held
/// then, and the effect as the slider has it now.
#[derive(Debug, Clone, PartialEq)]
struct Draft {
    lane: u64,
    index: usize,
    from: InputFxKindRow,
    kind: InputFxKindRow,
}

/// The editor's state: the lane whose chain is open, the selected slot,
/// the slot whose settings popover shows and a slider's draft.
#[derive(Default)]
pub struct InputFx {
    lane: Option<u64>,
    selected: Option<usize>,
    settings: Option<SettingsSlot>,
    draft: Option<Draft>,
    /// The open lane's chain as the editor last saw or sent it: a snapshot
    /// with another one came from an Undo or the Co-Producer.
    known: Option<Vec<InputFxRow>>,
    /// The editor's own edit is being applied: its caller moves the
    /// selection, the popover and the draft.
    sending: bool,
}

impl InputFx {
    /// Shows `lane`'s chain with nothing selected (no popover, no draft).
    pub fn open(&mut self, lane: u64) {
        self.lane = Some(lane);
        self.selected = None;
        self.settings = None;
        self.draft = None;
    }

    /// Closes the editor and the popover, dropping any draft.
    pub fn close(&mut self) {
        *self = InputFx::default();
    }

    /// Selects row `i`. A draft belongs to the row it was grabbed on: a
    /// change of row drops it.
    fn select(&mut self, i: Option<usize>) {
        if self.selected != i {
            self.draft = None;
        }
        self.selected = i;
    }

    /// The selected effect as a held slider has it; `None` when no slider
    /// is held.
    pub fn draft(&self) -> Option<&InputFxKindRow> {
        self.draft.as_ref().map(|d| &d.kind)
    }

    /// The track and slot the draft was grabbed on.
    pub fn draft_slot(&self) -> Option<(u64, usize)> {
        self.draft.as_ref().map(|d| (d.lane, d.index))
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
        self.input_fx.known = Some(self.midi_fx_committed());
    }

    /// `lane`'s chain as its slots show it: the draft in place of the
    /// selected row when `lane` is the open one and that row still holds
    /// the effect the draft began from.
    pub fn midi_fx_chain(&self, lane: &LaneRow) -> Vec<InputFxRow> {
        let mut rows = lane.input_fx.clone();
        if let Some(d) = self.input_fx.draft.as_ref()
            && d.lane == lane.id
            && self.midi_fx_draft_holds(d)
            && let Some(r) = rows.get_mut(d.index)
            && r.kind == d.from
        {
            r.kind = d.kind.clone();
        }
        rows
    }

    /// `d` is still on the open track's selected row, and the document's
    /// row there is the effect it began from.
    fn midi_fx_draft_holds(&self, d: &Draft) -> bool {
        self.input_fx.lane == Some(d.lane)
            && self.input_fx.selected == Some(d.index)
            && self
                .midi_fx_committed()
                .get(d.index)
                .is_some_and(|r| r.kind == d.from)
    }

    /// A new snapshot. One in which an Undo or the Co-Producer changed the
    /// open chain (moved, added, removed or edited a row) leaves no row
    /// known to be the one the popover, the selection or a draft named: two
    /// alike effects can trade places, so a place or a value can't tell. All
    /// three go, unsent. The editor's own edits keep them (their callers
    /// move them with their rows); a draft whose row one of them changed is
    /// dropped, unsent (Ruling 5).
    pub(crate) fn midi_fx_document_changed(&mut self) {
        let now = self.input_fx.lane.map(|_| self.midi_fx_committed());
        if !self.input_fx.sending && now != self.input_fx.known {
            self.input_fx.settings = None;
            self.input_fx.selected = None;
            self.input_fx.draft = None;
        }
        self.input_fx.known = now;
        if let Some(d) = self.input_fx.draft.as_ref()
            && !self.midi_fx_draft_holds(d)
        {
            self.input_fx.draft = None;
        }
    }

    /// Opens the editor on `lane` unless it is already the open one, so a
    /// second click on the same track keeps the selection.
    fn midi_fx_focus(&mut self, lane: u64) {
        if self.input_fx.lane != Some(lane) {
            self.midi_fx_open(lane);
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
        self.input_fx.sending = true;
        let edit = EditCommand::Lane {
            edit: LaneEdit::SetInputFx { seq, lane, chain },
        };
        // The first effect of a chain acts on playback, so it is heard on
        // the notes already there (owner 2026-12-21); one step with the
        // add. The switch still turns it to live input.
        let first =
            self.midi_fx_committed().is_empty() && self.midi_fx_acts_on(lane) == FxActsOnRow::Input;
        let sent = if first {
            let mode = EditCommand::Lane {
                edit: LaneEdit::SetFxActsOn {
                    seq,
                    lane,
                    acts_on: FxActsOnRow::Playback,
                },
            };
            self.edit_all(vec![edit, mode], ADD_FIRST)
        } else {
            self.edit(edit)
        };
        self.input_fx.sending = false;
        sent
    }

    /// What `lane`'s chain acts on; live input for a lane not shown.
    pub fn midi_fx_acts_on(&self, lane: u64) -> FxActsOnRow {
        self.lanes()
            .iter()
            .find(|l| l.id == lane)
            .map_or(FxActsOnRow::Input, |l| l.fx_acts_on)
    }

    /// Sets what `lane`'s chain acts on: one edit ("Set MIDI Effects
    /// Mode"); none, and false, when it is already so or the lane is not
    /// shown.
    pub fn midi_fx_set_acts_on(&mut self, lane: u64, acts_on: FxActsOnRow) -> bool {
        let Some(seq) = self.selected_seq() else {
            return false;
        };
        if !self.lanes().iter().any(|l| l.id == lane) || self.midi_fx_acts_on(lane) == acts_on {
            return false;
        }
        self.midi_fx_focus(lane);
        self.input_fx.sending = true;
        let sent = self.edit(EditCommand::Lane {
            edit: LaneEdit::SetFxActsOn { seq, lane, acts_on },
        });
        self.input_fx.sending = false;
        sent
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
        self.input_fx.select(Some(i));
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

    /// The popover closed. A draft still held is committed first (one
    /// edit, as [`DocumentModel::midi_fx_commit_draft`]); the editor stays
    /// open.
    pub fn midi_fx_close_settings(&mut self) {
        self.midi_fx_commit_draft();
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
            self.input_fx.select(Some(at));
        }
    }

    /// Puts `n`'s default in place of row `i`, which keeps its place and
    /// its bypass: one edit. Nothing for the same effect; refused for a
    /// second Input Quantize: the status line says why.
    pub fn midi_fx_replace(&mut self, i: usize, n: InputFxName) {
        let mut rows = self.midi_fx_committed();
        let kind = default_kind(n);
        let same = |k: &InputFxKindRow| std::mem::discriminant(k) == std::mem::discriminant(&kind);
        if rows.get(i).is_none_or(|r| same(&r.kind)) {
            return;
        }
        if n == InputFxName::InputQuantize && rows.iter().any(|r| same(&r.kind)) {
            self.set_status(Some(ONE_QUANTIZE.into()));
            return;
        }
        rows[i].kind = kind;
        if self.midi_fx_send(rows) {
            self.input_fx.draft = None;
            self.input_fx.select(Some(i));
        }
    }

    /// Removes row `i`; the selection and the popover follow their rows
    /// (and go with row `i`).
    pub fn midi_fx_remove(&mut self, i: usize) {
        let mut rows = self.midi_fx_committed();
        if i >= rows.len() {
            return;
        }
        rows.remove(i);
        if !self.midi_fx_send(rows) {
            return;
        }
        self.input_fx.draft = None;
        let after = |s: usize| match s.cmp(&i) {
            std::cmp::Ordering::Less => Some(s),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(s - 1),
        };
        self.input_fx.selected = self.input_fx.selected.and_then(after);
        self.input_fx.settings = self
            .input_fx
            .settings
            .and_then(|p| after(p.index).map(|index| SettingsSlot { index, ..p }));
    }

    /// Slot `from` of `lane` lands at slot `to`: one edit; the selection
    /// and the popover follow their rows and a draft is dropped. False,
    /// with no edit, for a track not shown, a place out of range or
    /// nothing moved.
    pub fn midi_fx_reorder(&mut self, lane: u64, from: usize, to: usize) -> bool {
        if !self.lanes().iter().any(|l| l.id == lane) {
            return false;
        }
        self.midi_fx_focus(lane);
        let mut rows = self.midi_fx_committed();
        if from >= rows.len() || to >= rows.len() || from == to {
            return false;
        }
        let row = rows.remove(from);
        rows.insert(to, row);
        if !self.midi_fx_send(rows) {
            return false;
        }
        self.input_fx.draft = None;
        let after = |s: usize| {
            if s == from {
                to
            } else if from < s && s <= to {
                s - 1
            } else if to <= s && s < from {
                s + 1
            } else {
                s
            }
        };
        self.input_fx.selected = self.input_fx.selected.map(after);
        self.input_fx.settings = self.input_fx.settings.map(|p| SettingsSlot {
            index: after(p.index),
            ..p
        });
        true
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

    /// Replaces row `i`'s settings (a button, menu or stepper): one edit;
    /// none when they are the same or there is no row `i`.
    pub fn midi_fx_update(&mut self, i: usize, kind: InputFxKindRow) {
        let mut rows = self.midi_fx_committed();
        let Some(row) = rows.get_mut(i) else { return };
        if row.kind == kind {
            return;
        }
        row.kind = kind;
        self.midi_fx_send(rows);
    }

    /// A slider grabbed: the selected row's settings become the draft,
    /// which remembers its track, its slot and the effect it began from.
    pub fn midi_fx_begin_draft(&mut self) {
        let (Some(lane), Some(index)) = (self.input_fx.lane, self.input_fx.selected) else {
            return;
        };
        let Some(row) = self.midi_fx_committed().get(index).cloned() else {
            return;
        };
        self.input_fx.draft = Some(Draft {
            lane,
            index,
            from: row.kind.clone(),
            kind: row.kind,
        });
    }

    /// While the slider moves: the draft changes, no edit. A draft whose
    /// row changed meanwhile is dropped, unsent. With no draft at all (a
    /// keyboard arrow, no drag) it is one edit of the selected row; the
    /// view never takes that path (slice 10r pre-flight F2).
    pub fn midi_fx_set_draft(&mut self, kind: InputFxKindRow) {
        if let Some(d) = self.input_fx.draft.as_ref() {
            if self.midi_fx_draft_holds(d) {
                if let Some(d) = self.input_fx.draft.as_mut() {
                    d.kind = kind;
                }
            } else {
                self.input_fx.draft = None;
            }
            return;
        }
        if let Some(i) = self.input_fx.selected {
            self.midi_fx_update(i, kind);
        }
    }

    /// The draft goes, unsent.
    pub fn midi_fx_drop_draft(&mut self) {
        self.input_fx.draft = None;
    }

    /// Released: one edit when the draft differs from its row, and only
    /// while that row still holds the effect the draft began from
    /// (Ruling 5). The draft is gone either way.
    pub fn midi_fx_commit_draft(&mut self) {
        let Some(d) = self.input_fx.draft.take() else {
            return;
        };
        if self.midi_fx_draft_holds(&d) {
            self.midi_fx_update(d.index, d.kind);
        }
    }
}
