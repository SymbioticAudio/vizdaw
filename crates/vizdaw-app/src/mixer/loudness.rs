//! Master's live loudness as its strip shows it.

use vizdaw_ffi::mixer::LiveLoudnessRow;

/// What a click on the readout does, and its units.
pub const LOUDNESS_HELP: &str = "How loud the mix is, while it plays: over the whole of it, the \
                                 last 3 seconds and the last 0.4 seconds, in LUFS, and its \
                                 highest true peak, in dBTP. Each Play starts afresh. Click to \
                                 start afresh now.";
/// A reading there is nothing to say of.
const NONE: &str = "\u{2013}";

/// The readings, as text: two reads that show the same are equal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loudness {
    /// Each line's name and value, top to bottom.
    pub lines: [(&'static str, String); 4],
    /// The true peak went over 0 dBTP: the mix can clip once converted.
    pub over: bool,
}

impl Loudness {
    /// `l` as shown, to a tenth.
    pub fn of(l: &LiveLoudnessRow) -> Loudness {
        let text = |v: Option<f64>| match v {
            // Adding 0 turns "-0.0" into "0.0".
            Some(v) => format!("{:.1}", (v * 10.0).round() / 10.0 + 0.0),
            None => NONE.to_owned(),
        };
        Loudness {
            lines: [
                ("Integrated", text(l.integrated)),
                ("Short-term", text(l.short_term)),
                ("Momentary", text(l.momentary)),
                ("True peak", text(l.true_peak)),
            ],
            over: l.true_peak.is_some_and(|p| p > 0.0),
        }
    }

    /// The readings as one line, for the accessibility tree.
    pub fn label(&self) -> String {
        let said: Vec<String> = self.lines.iter().map(|(n, v)| format!("{n} {v}")).collect();
        format!("Loudness: {}", said.join(", "))
    }
}

impl Default for Loudness {
    fn default() -> Loudness {
        Loudness::of(&LiveLoudnessRow::default())
    }
}
