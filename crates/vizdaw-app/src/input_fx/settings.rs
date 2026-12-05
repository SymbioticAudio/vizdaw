//! A MIDI FX slot's settings with no UI (Swift `InputFxSettings`,
//! `S/InputFxSettings.swift`): the four sliders' ranges and labels, the
//! arpeggiator's rates and feels, and the chord's interval steps. The
//! popover draws them; every value here is the Swift one.

use vizdaw_ffi::input_fx::{FeelRow, InputFxKindRow};

use super::signed;

/// The settings that drag a draft and edit once at their end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxSlider {
    /// The arpeggiator's gate, in percent of a step.
    Gate,
    /// Velocity's scale, in percent.
    Scale,
    /// Velocity's offset, in 7-bit steps.
    Offset,
    /// Input Quantize's strength, in percent.
    Strength,
}

impl FxSlider {
    /// The lowest and highest value, both included.
    pub fn range(self) -> (i64, i64) {
        match self {
            FxSlider::Gate => (5, 200),
            FxSlider::Scale => (0, 400),
            FxSlider::Offset => (-127, 127),
            FxSlider::Strength => (0, 100),
        }
    }

    /// The slider's name, for its accessibility label.
    pub fn label(self) -> &'static str {
        match self {
            FxSlider::Gate => "Gate",
            FxSlider::Scale => "Scale",
            FxSlider::Offset => "Offset",
            FxSlider::Strength => "Strength",
        }
    }

    /// The slider's value in `k`; `None` when `k` is another effect.
    pub fn of(self, k: &InputFxKindRow) -> Option<i64> {
        match (self, k) {
            (FxSlider::Gate, InputFxKindRow::Arpeggiator { gate, .. }) => Some(i64::from(*gate)),
            (FxSlider::Scale, InputFxKindRow::Velocity { scale, .. }) => Some(i64::from(*scale)),
            (FxSlider::Offset, InputFxKindRow::Velocity { offset, .. }) => Some(i64::from(*offset)),
            (FxSlider::Strength, InputFxKindRow::InputQuantize { strength, .. }) => {
                Some(i64::from(*strength))
            }
            _ => None,
        }
    }

    /// `k` with the slider at `value`, clamped to [`FxSlider::range`];
    /// every other setting kept. Another effect comes back as it was.
    pub fn with(self, k: &InputFxKindRow, value: i64) -> InputFxKindRow {
        let (lo, hi) = self.range();
        let v = value.clamp(lo, hi);
        let mut out = k.clone();
        // In range, so every conversion below succeeds.
        match (self, &mut out) {
            (FxSlider::Gate, InputFxKindRow::Arpeggiator { gate, .. }) => {
                *gate = u16::try_from(v).unwrap_or(*gate);
            }
            (FxSlider::Scale, InputFxKindRow::Velocity { scale, .. }) => {
                *scale = u16::try_from(v).unwrap_or(*scale);
            }
            (FxSlider::Offset, InputFxKindRow::Velocity { offset, .. }) => {
                *offset = i16::try_from(v).unwrap_or(*offset);
            }
            (FxSlider::Strength, InputFxKindRow::InputQuantize { strength, .. }) => {
                *strength = u8::try_from(v).unwrap_or(*strength);
            }
            _ => {}
        }
        out
    }

    /// The line above the slider: "Gate 50%", "Offset −5".
    pub fn text(self, value: i64) -> String {
        match self {
            FxSlider::Offset => format!("Offset {}", signed(value)),
            _ => format!("{} {value}%", self.label()),
        }
    }
}

/// The arpeggiator's rates, as "1/<n>".
pub const DIVISIONS: [u8; 7] = [1, 2, 4, 8, 16, 32, 64];

/// The arpeggiator's feels and their names.
pub const FEELS: [(FeelRow, &str); 3] = [
    (FeelRow::Straight, "Straight"),
    (FeelRow::Dotted, "Dotted"),
    (FeelRow::Triplet, "Triplet"),
];

/// The most intervals a chord holds.
const MAX_INTERVALS: usize = 6;
/// The widest interval either way.
const MAX_SPAN: i64 = 48;

/// The next interval from `value` in direction `step` (±1; only its sign
/// counts) within ±48, not 0, not in `others`; `None` when there is none.
pub fn next_interval(value: i64, step: i64, others: &[i8]) -> Option<i8> {
    let step = step.signum();
    if step == 0 {
        return None;
    }
    let mut v = value + step;
    while (-MAX_SPAN..=MAX_SPAN).contains(&v) {
        if let Ok(i) = i8::try_from(v)
            && i != 0
            && !others.contains(&i)
        {
            return Some(i);
        }
        v += step;
    }
    None
}

/// What "+" adds: the next interval up from the highest, else down from
/// 0; `None` with 6 intervals.
pub fn added_interval(intervals: &[i8]) -> Option<i8> {
    if intervals.len() >= MAX_INTERVALS {
        return None;
    }
    let top = intervals.iter().copied().max().map_or(0, i64::from);
    next_interval(top, 1, intervals).or_else(|| next_interval(0, -1, intervals))
}
