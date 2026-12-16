//! A MIDI FX slot's settings with no UI (Swift `InputFxSettings`,
//! `S/InputFxSettings.swift`): the four sliders' ranges and labels, the
//! arpeggiator's rates and feels, and the chord's interval steps. The
//! popover draws them; every value here is the Swift one.

use vizdaw_ffi::input_fx::{EuclidOrderRow, EuclidSourceRow, FeelRow, InputFxKindRow};

use super::signed;

/// The settings that drag a draft and edit once at their end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxSlider {
    /// The arpeggiator's or Euclidean's gate, in percent of a step.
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
            (
                FxSlider::Gate,
                InputFxKindRow::Arpeggiator { gate, .. } | InputFxKindRow::Euclidean { gate, .. },
            ) => Some(i64::from(*gate)),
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
            (
                FxSlider::Gate,
                InputFxKindRow::Arpeggiator { gate, .. } | InputFxKindRow::Euclidean { gate, .. },
            ) => {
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

/// The Euclidean pattern's longest length.
pub const EUCLID_MAX_STEPS: u8 = 32;
/// The held-notes orders and their names, in the menu's order.
pub const EUCLID_ORDERS: [(EuclidOrderRow, &str); 4] = [
    (EuclidOrderRow::AllAtOnce, "All at once"),
    (EuclidOrderRow::Up, "Up"),
    (EuclidOrderRow::Down, "Down"),
    (EuclidOrderRow::AsPlayed, "As played"),
];
/// A Euclidean effect switched to its own note plays this pitch.
pub const EUCLID_OWN_PITCH: u8 = 36;
/// ... and, when its velocity was As Played, this fixed one.
pub const EUCLID_OWN_VELOCITY: u8 = 100;

fn clamp_u8(v: i64, lo: u8, hi: u8) -> u8 {
    u8::try_from(v.clamp(i64::from(lo), i64::from(hi))).unwrap_or(hi)
}

/// `k` with Steps at `steps` (1–32); hits and rotation follow to stay
/// valid. `None` when `k` is not a Euclidean effect.
pub fn euclid_steps(k: &InputFxKindRow, steps: i64) -> Option<InputFxKindRow> {
    let mut out = k.clone();
    let InputFxKindRow::Euclidean {
        steps: s,
        hits,
        rotation,
        ..
    } = &mut out
    else {
        return None;
    };
    *s = clamp_u8(steps, 1, EUCLID_MAX_STEPS);
    *hits = (*hits).min(*s);
    *rotation = (*rotation).min(*s - 1);
    Some(out)
}

/// `k` with Hits at `hits` (0 to the steps). `None` for another effect.
pub fn euclid_hits(k: &InputFxKindRow, hits: i64) -> Option<InputFxKindRow> {
    let mut out = k.clone();
    let InputFxKindRow::Euclidean { steps, hits: h, .. } = &mut out else {
        return None;
    };
    *h = clamp_u8(hits, 0, *steps);
    Some(out)
}

/// `k` with Rotate at `rotation` (0 to the steps minus 1). `None` for
/// another effect.
pub fn euclid_rotation(k: &InputFxKindRow, rotation: i64) -> Option<InputFxKindRow> {
    let mut out = k.clone();
    let InputFxKindRow::Euclidean {
        steps, rotation: r, ..
    } = &mut out
    else {
        return None;
    };
    *r = clamp_u8(rotation, 0, steps.saturating_sub(1));
    Some(out)
}

/// `k` switched to play its own note (`own`) or the held notes. To own:
/// pitch 36, and a velocity As Played becomes a fixed 100. To held: all at
/// once, no latch; the velocity stays. `None` for another effect.
pub fn euclid_own(k: &InputFxKindRow, own: bool) -> Option<InputFxKindRow> {
    let mut out = k.clone();
    let InputFxKindRow::Euclidean {
        velocity, source, ..
    } = &mut out
    else {
        return None;
    };
    if own {
        *source = EuclidSourceRow::Own {
            pitch: EUCLID_OWN_PITCH,
        };
        velocity.get_or_insert(EUCLID_OWN_VELOCITY);
    } else {
        *source = EuclidSourceRow::Held {
            order: EuclidOrderRow::AllAtOnce,
            latch: false,
        };
    }
    Some(out)
}

/// The pattern row: one entry per step, true for a hit. Empty for another
/// effect.
pub fn euclid_dots(k: &InputFxKindRow) -> Vec<bool> {
    let InputFxKindRow::Euclidean {
        steps,
        hits,
        rotation,
        ..
    } = k
    else {
        return Vec::new();
    };
    let bits = core_model::input_fx::euclid_pattern(*steps, *hits, *rotation);
    (0..u32::from(*steps)).map(|i| bits >> i & 1 == 1).collect()
}

/// A pitch as the Pitch stepper shows it: "C2 (36)".
pub fn pitch_title(pitch: u8) -> String {
    format!("{} ({pitch})", core_model::command::event::note_name(pitch))
}
