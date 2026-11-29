//! The Audio Editor's typed values (plan 7c Ruling 7): gain, fades, time
//! and peak, and its typed boxes. Ports `M/AudioEditorEntry.swift` and
//! `M/AudioEditorModel.swift:8-41`. Strict like [`StripEntry`]: ASCII
//! digits only, no sign on a time, no exponent, `nan` or `inf`, and text
//! over 32 scalars is refused.

use crate::mixer::StripEntry;

/// The unit of a bare number in a time box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Ms,
    S,
}

/// The Audio Editor's grammar.
pub struct AudioEditorEntry;

impl AudioEditorEntry {
    /// `M/AudioEditorEntry.swift:9`.
    pub const GAIN_HINT: &'static str = "Type a gain in dB, like \u{2212}4.2 or +6.";
    /// `M/AudioEditorEntry.swift:10`.
    pub const FADE_HINT: &'static str = "Type a fade like 250 ms, 1.5 s or 480 frames.";
    /// The Fade In box of a region whose fade in is a crossfade (plan 6c,
    /// `M/AudioEditorEntry.swift:12-13`).
    pub const CROSSFADE_IN_HINT: &'static str =
        "This region's fade in is a crossfade: type its length in the Crossfade box.";
    /// The Crossfade box of a region without one (plan 6c,
    /// `M/AudioEditorEntry.swift:15`).
    pub const NO_CROSSFADE_HINT: &'static str =
        "This region has no crossfade. Use Region \u{203A} Crossfade.";
    /// `M/AudioEditorEntry.swift:16`.
    pub const TIME_HINT: &'static str = "Type a time like 0:01.250, 1.25 s or 1250 ms.";
    /// `M/AudioEditorEntry.swift:17`.
    pub const PEAK_HINT: &'static str = "Type a peak from \u{2212}96 to 0 dB, like \u{2212}0.3.";
    /// `M/AudioEditorEntry.swift:18`.
    pub const NO_MEDIA_HINT: &'static str = "This region's audio file is unknown.";

    /// Lowest peak target, in dB.
    pub const PEAK_FLOOR_DB: f64 = -96.0;

    /// Gain in dB, clamped to −144…+24 (−144 is −∞); `None` when refused.
    pub fn gain(text: &str) -> Option<f64> {
        StripEntry::level_max(text, 24.0)
    }

    /// Peak target in dB, clamped to −96…0; `-inf` is refused.
    pub fn peak(text: &str) -> Option<f64> {
        let t = StripEntry::clean(text)?.to_lowercase();
        if t.contains("inf") || t.contains('\u{221E}') {
            return None;
        }
        let v = StripEntry::level_max(text, 0.0)?;
        Some(v.max(Self::PEAK_FLOOR_DB))
    }

    /// Seconds from `N`, `N ms`, `N s`, `M:SS` or `M:SS.fff`; a bare `N`
    /// is in `bare`. `None` when refused.
    pub fn duration(text: &str, bare: Unit) -> Option<f64> {
        let t = StripEntry::clean(text)?.to_lowercase();
        if t.contains(':') {
            let (m, rest) = t.split_once(':')?;
            if rest.contains(':') || !ascii(m, Some(4), None) {
                return None;
            }
            let (ss, frac) = match rest.split_once('.') {
                Some((ss, f)) => (ss, Some(f)),
                None => (rest, None),
            };
            if !ascii(ss, None, Some(2)) {
                return None;
            }
            let ss: f64 = ss.parse().ok()?;
            if ss >= 60.0 {
                return None;
            }
            let frac = match frac {
                Some(f) => {
                    if !ascii(f, Some(3), None) {
                        return None;
                    }
                    format!("0.{f}").parse::<f64>().ok()?
                }
                None => 0.0,
            };
            let m: f64 = m.parse().ok()?;
            return Some(m * 60.0 + ss + frac);
        }
        let (body, unit) = if let Some(b) = t.strip_suffix("ms") {
            (b, Unit::Ms)
        } else if let Some(b) = t.strip_suffix('s') {
            (b, Unit::S)
        } else {
            return number(&t, bare);
        };
        number(body.strip_suffix(' ').unwrap_or(body), unit)
    }

    /// Whole frames for `seconds` at `rate`, clamped to 0…`i64::MAX / 2`;
    /// 0 for a non-finite product or a zero rate.
    pub fn frames(seconds: f64, rate: u32) -> i64 {
        if rate == 0 {
            return 0;
        }
        let v = (seconds * f64::from(rate)).round();
        if !v.is_finite() {
            return 0;
        }
        // `i64::MAX / 2` as f64 rounds up to 2^62: clamp the integer too.
        ((v.max(0.0).min((i64::MAX / 2) as f64)) as i64).min(i64::MAX / 2)
    }

    /// A fade's frames from `N frames` or `N frame` (a whole number from 0
    /// to `i64::MAX / 2`), else from a duration with bare numbers in ms
    /// (plan 6c). `None` when refused.
    pub fn fade_frames(text: &str, rate: u32) -> Option<i64> {
        let t = StripEntry::clean(text)?.to_lowercase();
        for unit in ["frames", "frame"] {
            if let Some(body) = t.strip_suffix(unit) {
                let body = body.strip_suffix(' ').unwrap_or(body);
                // Digits only: no sign, point, exponent or hex; at most 19
                // of them, so `i64` reads every one it is given.
                if !ascii(body, Some(19), None) {
                    return None;
                }
                let n: i64 = body.parse().ok()?;
                return (n <= i64::MAX / 2).then_some(n);
            }
        }
        let s = Self::duration(text, Unit::Ms)?;
        Some(Self::frames(s, rate))
    }

    /// "−4.2 dB", "+24.0 dB", "−∞ dB".
    pub fn gain_text(db: f64) -> String {
        StripEntry::level_text_max(db, 24.0)
    }

    /// "−0.3 dB", "0.0 dB".
    pub fn peak_text(db: f64) -> String {
        StripEntry::level_text_max(db, 0.0)
    }

    /// Whole milliseconds: "250 ms", "1500 ms"; "–" without a rate.
    pub fn fade_text(frames: i64, rate: u32) -> String {
        if rate == 0 {
            return "\u{2013}".into();
        }
        // `f64::round` rounds half away from zero.
        let ms = (frames.max(0) as f64 * 1000.0 / f64::from(rate)).round();
        format!("{} ms", ms.min(9e18) as i64)
    }
}

/// Non-empty ASCII digits, at most `max` or exactly `exactly` of them.
fn ascii(p: &str, max: Option<usize>, exactly: Option<usize>) -> bool {
    let n = p.chars().count();
    if n == 0 || !p.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    max.is_none_or(|m| n <= m) && exactly.is_none_or(|e| n == e)
}

fn number(t: &str, unit: Unit) -> Option<f64> {
    let n = StripEntry::number(t)?;
    Some(if unit == Unit::Ms { n / 1000.0 } else { n })
}

/// The Audio Editor's typed boxes (plan 7c Ruling 7,
/// `M/AudioEditorModel.swift:8-41`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioBox {
    Gain,
    FadeIn,
    /// A crossfade's length (plan 6c): the fade in of a crossfaded region.
    Crossfade,
    FadeOut,
    Start,
    Length,
    Peak,
}

impl AudioBox {
    pub const ALL: [AudioBox; 7] = [
        AudioBox::Gain,
        AudioBox::FadeIn,
        AudioBox::Crossfade,
        AudioBox::FadeOut,
        AudioBox::Start,
        AudioBox::Length,
        AudioBox::Peak,
    ];

    /// The control channel's name.
    pub fn name(self) -> &'static str {
        match self {
            AudioBox::Gain => "gain",
            AudioBox::FadeIn => "fade_in",
            AudioBox::Crossfade => "crossfade",
            AudioBox::FadeOut => "fade_out",
            AudioBox::Start => "start",
            AudioBox::Length => "length",
            AudioBox::Peak => "peak",
        }
    }

    /// The box's accessibility label (`M/AudioEditorModel.swift:17-27`).
    pub fn label(self) -> &'static str {
        match self {
            AudioBox::Gain => "Region Gain",
            AudioBox::FadeIn => "Fade In Length",
            AudioBox::Crossfade => "Crossfade Length",
            AudioBox::FadeOut => "Fade Out Length",
            AudioBox::Start => "Region Start",
            AudioBox::Length => "Region Length",
            AudioBox::Peak => "Normalize Peak",
        }
    }

    /// What the status line says when the box refuses its text
    /// (`M/AudioEditorModel.swift:30-37`).
    pub fn hint(self) -> &'static str {
        match self {
            AudioBox::Gain => AudioEditorEntry::GAIN_HINT,
            AudioBox::FadeIn | AudioBox::Crossfade | AudioBox::FadeOut => {
                AudioEditorEntry::FADE_HINT
            }
            AudioBox::Start | AudioBox::Length => AudioEditorEntry::TIME_HINT,
            AudioBox::Peak => AudioEditorEntry::PEAK_HINT,
        }
    }

    /// Fades, the crossfade, start and length need the media's rate.
    pub fn is_time(self) -> bool {
        !matches!(self, AudioBox::Gain | AudioBox::Peak)
    }
}
