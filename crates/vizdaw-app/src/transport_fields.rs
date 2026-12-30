//! The transport bar's Position, Edit In/Out, Loop Start/End and Punch In/Out fields
//! (Swift: `TransportFields.swift`): what each shows, what typed text
//! does, the Tab order and where a field key (P, E, U) takes the keyboard
//! (Swift `TransportItemEntries.fieldKey`). Also the Tempo and Sig
//! readouts as fields (owner 2026-12-02): they edit the tempo point and
//! the meter entry in effect at the playhead of the shown sequence, one
//! undo step each, by the List editor's rules.

use vizdaw_ffi::events::{MeterEntryRow, SequenceInfo};
use vizdaw_ffi::selection::TickRange;

use crate::alerts::error_message;
use crate::commands::TEXT_FIELD_HAS_KEYBOARD;
use crate::document::DocumentModel;
use crate::editor::GESTURE_OPEN;
use crate::interchange::NO_SEQUENCE;
use crate::list::{ListChange, ListColumn, ListContext, ListEdit};
use crate::position::{Bbu, bar_ticks, parse_position};
use crate::transport::ReadoutBox;
use crate::transport_bar::{Size, TransportItem};

/// The text-editing owner while a field is typed in.
pub const TEXT_OWNER: &str = "transport";
/// The farthest position a field takes, either side of 0.
pub const TICK_LIMIT: i64 = crate::editor::TransportMarks::TICK_LIMIT;
/// Why a punch range was refused: it would pass the last position.
pub const PUNCH_LIMIT: &str = "The punch range must end by the last position.";
/// Why the Tempo and Sig readouts take no edit, and Insert Tempo Change
/// and Insert Meter Change wait: the core's sentence.
pub const READOUT_RECORDING: &str = vizdaw_ffi::session::RECORDING_TEMPO;
pub const READOUT_ELSEWHERE: &str =
    "Another sequence plays. Stop, or show it, to change its tempo or time signature.";
/// Why a readout's edit did nothing and closed.
pub const READOUT_GONE: &str =
    "Nothing was changed: what the field was opened on is not shown any more.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransportField {
    Position,
    EditIn,
    EditOut,
    PunchIn,
    PunchOut,
    /// The shown sequence's loop range start.
    LoopStart,
    /// The shown sequence's loop range end.
    LoopEnd,
    /// The Tempo readout.
    Tempo,
    /// The Sig readout.
    Signature,
}

impl TransportField {
    /// Every position field, in bar (and Tab) order.
    pub const ALL: [TransportField; 7] = [
        Self::Position,
        Self::EditIn,
        Self::EditOut,
        Self::LoopStart,
        Self::LoopEnd,
        Self::PunchIn,
        Self::PunchOut,
    ];
    /// Every field: the position fields and the two readouts.
    pub const EVERY: [TransportField; 9] = [
        Self::Position,
        Self::EditIn,
        Self::EditOut,
        Self::LoopStart,
        Self::LoopEnd,
        Self::PunchIn,
        Self::PunchOut,
        Self::Tempo,
        Self::Signature,
    ];

    /// The Tempo or the Sig readout: a double-click edits it, and Tab does
    /// not stop there.
    pub fn is_readout(self) -> bool {
        matches!(self, Self::Tempo | Self::Signature)
    }

    /// Its label (and its accessibility title).
    pub fn title(self) -> &'static str {
        match self {
            Self::Position => "Position",
            Self::EditIn => "Edit In",
            Self::EditOut => "Edit Out",
            Self::LoopStart => "Loop Start",
            Self::LoopEnd => "Loop End",
            Self::PunchIn => "Punch In",
            Self::PunchOut => "Punch Out",
            Self::Tempo => ReadoutBox::Tempo.title(),
            Self::Signature => ReadoutBox::Signature.title(),
        }
    }
}

/// The bar item that shows `f`.
pub fn item_holding(f: TransportField) -> TransportItem {
    match f {
        TransportField::Position => TransportItem::PositionField,
        TransportField::EditIn | TransportField::EditOut => TransportItem::EditFields,
        TransportField::LoopStart | TransportField::LoopEnd => TransportItem::LoopFields,
        TransportField::PunchIn | TransportField::PunchOut => TransportItem::PunchFields,
        TransportField::Tempo => TransportItem::Tempo(Size::Large),
        TransportField::Signature => TransportItem::Signature,
    }
}

/// Where a field key (P, E, U) takes the keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldKeyTarget {
    /// The field on the row.
    OnRow,
    /// The » menu, opened at this folded item.
    Folded(TransportItem),
}

/// Where `f` is on a row of `items` (in bar order) of which `folded` are
/// in »; `None` when the bar has no item holding it: the window then
/// shows no transport field for the key ("The window shows no transport
/// fields.").
pub fn field_key(
    f: TransportField,
    items: &[TransportItem],
    folded: &[TransportItem],
) -> Option<FieldKeyTarget> {
    let item = item_holding(f);
    if folded.contains(&item) {
        Some(FieldKeyTarget::Folded(item))
    } else if items.contains(&item) {
        Some(FieldKeyTarget::OnRow)
    } else {
        None
    }
}

/// The field Tab (or Shift-Tab, `back`) moves to from `f` among the
/// `shown` fields (in bar order), going round; `None` when `f` is not
/// shown or is the only one.
pub fn tab_target(
    shown: &[TransportField],
    f: TransportField,
    back: bool,
) -> Option<TransportField> {
    let i = shown.iter().position(|g| *g == f)?;
    let n = shown.len();
    if n < 2 {
        return None;
    }
    Some(if back {
        shown[(i + n - 1) % n]
    } else {
        shown[(i + 1) % n]
    })
}

/// The shown sequence's meter (empty: 4/4 from bar 1).
fn shown_meter(doc: &DocumentModel) -> Vec<MeterEntryRow> {
    doc.selected_seq()
        .and_then(|s| doc.sequence_info(s))
        .map(|i| i.meter.clone())
        .unwrap_or_default()
}

/// Why the Tempo and Sig readouts cannot be edited now.
pub fn readout_refusal(doc: &DocumentModel) -> Option<&'static str> {
    let shown = doc
        .selected_seq()
        .filter(|s| doc.sequence_info(*s).is_some());
    let t = doc.last_transport();
    let elsewhere = t.playing && t.seq != shown;
    if shown.is_none() {
        Some(NO_SEQUENCE)
    } else if doc.record().is_recording() || t.counting_in {
        Some(READOUT_RECORDING)
    } else if doc.gesture_open() {
        Some(GESTURE_OPEN)
    } else if doc.text_owners().iter().any(|o| o != TEXT_OWNER) {
        Some(TEXT_FIELD_HAS_KEYBOARD)
    } else if elsewhere {
        Some(READOUT_ELSEWHERE)
    } else {
        None
    }
}

/// The entry of `ticks` (in order) in effect at `at`: the last one at or
/// before it, else the first.
fn in_effect(ticks: impl DoubleEndedIterator<Item = i64> + ExactSizeIterator, at: i64) -> usize {
    ticks.rev().skip_while(|t| *t > at).count().max(1) - 1
}

/// What the Tempo or Sig field of the shown sequence edits with the
/// playhead at `at`: the tempo point in effect there (on a ramp, the one
/// that starts it), to the model's thousandths, or the meter entry. Empty
/// with no sequence.
pub fn readout_value(doc: &DocumentModel, f: TransportField, at: i64) -> String {
    let Some(info) = doc.selected_seq().and_then(|s| doc.sequence_info(s)) else {
        return String::new();
    };
    if f == TransportField::Signature {
        let i = in_effect(info.meter.iter().map(|m| m.tick), at);
        return info
            .meter
            .get(i)
            .map_or_else(|| "4/4".into(), |m| format!("{}/{}", m.num, m.den));
    }
    let i = in_effect(info.tempo.iter().map(|p| p.tick), at);
    info.tempo.get(i).map_or_else(String::new, |p| {
        let exact = format!("{:.3}", p.bpm);
        // Two places, as the readout, unless it has a third.
        exact.strip_suffix('0').unwrap_or(&exact).to_owned()
    })
}

/// The tempo point or meter entry that a Tempo or Sig field edits, fixed as
/// it opens: the sequence shown then, the entry's own tick and the text the
/// field opened with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadoutEntry {
    seq: u64,
    tick: i64,
    text: String,
}

impl ReadoutEntry {
    /// Where the entry starts.
    pub fn tick(&self) -> i64 {
        self.tick
    }

    pub(crate) fn seq(&self) -> u64 {
        self.seq
    }
}

/// The ticks of the entries `f` can edit, in order.
fn entry_ticks(info: &SequenceInfo, f: TransportField) -> Vec<i64> {
    if f == TransportField::Signature {
        info.meter.iter().map(|m| m.tick).collect()
    } else {
        info.tempo.iter().map(|p| p.tick).collect()
    }
}

/// What the Tempo or Sig field edits when it opens with the playhead at
/// `at` ([`readout_value`] is its value).
pub fn readout_entry(doc: &DocumentModel, f: TransportField, at: i64) -> Option<ReadoutEntry> {
    let seq = doc.selected_seq()?;
    let ticks = entry_ticks(doc.sequence_info(seq)?, f);
    let tick = *ticks.get(in_effect(ticks.iter().copied(), at))?;
    let text = readout_value(doc, f, at);
    Some(ReadoutEntry { seq, tick, text })
}

/// Commits `text` typed into the Tempo or Sig field opened on `entry`: it
/// changes, in one undo step ("Set Tempo", "Set Meter"). A song's only
/// entry is the whole song's. With another sequence shown by now, or the
/// entry gone, nothing changes, nor with the text the field opened with: an
/// undo may have changed the entry since, and Return in an untouched field
/// must not put the old value back. True when the field is done (the status
/// line says so if its entry was gone); false, with the status line saying
/// why, when refused.
pub fn commit_readout(
    doc: &mut DocumentModel,
    f: TransportField,
    text: &str,
    entry: &ReadoutEntry,
) -> bool {
    let seq = entry.seq;
    let found = doc
        .sequence_info(seq)
        .filter(|_| doc.selected_seq() == Some(seq))
        .and_then(|info| {
            let i = entry_ticks(info, f).iter().position(|t| *t == entry.tick)?;
            Some((info.clone(), i))
        });
    let Some((info, i)) = found else {
        doc.set_status(Some(READOUT_GONE.into()));
        return true;
    };
    if let Some(why) = readout_refusal(doc) {
        doc.set_status(Some(why.into()));
        return false;
    }
    if text.trim() == entry.text {
        return true;
    }
    let mut c = ListContext::new(seq);
    c.info = Some(info.clone());
    let change = if f == TransportField::Signature {
        ListEdit::meter(text.trim(), ListColumn::Data1, i, &info.meter[i], &c)
    } else {
        let point = text.trim().replace(',', ".");
        ListEdit::tempo(&point, ListColumn::Data1, i, &info.tempo[i], &c)
    };
    match change {
        Ok(ListChange::Unchanged) => true,
        Ok(ListChange::Edit(cmd, _)) => {
            let took = doc.edit(cmd);
            if took {
                // Why an earlier value was refused.
                doc.set_status(None);
            }
            took
        }
        Err(e) => {
            doc.set_status(Some(e.0));
            false
        }
    }
}

/// The tick a field holds; `None` for an edit range that is not set, and
/// for the readouts, which hold none.
pub fn field_tick(doc: &DocumentModel, f: TransportField) -> Option<i64> {
    match f {
        TransportField::Position => Some(doc.last_transport().tick),
        TransportField::EditIn => doc.selection().time_range.map(|r| r.start),
        TransportField::EditOut => doc.selection().time_range.map(|r| r.end),
        TransportField::LoopStart => doc.loop_range().map(|r| r.start),
        TransportField::LoopEnd => doc.loop_range().map(|r| r.end),
        TransportField::PunchIn => Some(doc.layout().transport.punch_in),
        TransportField::PunchOut => Some(doc.layout().transport.punch_out),
        TransportField::Tempo | TransportField::Signature => None,
    }
}

/// A field's text: bar.beat.unit, empty when it holds nothing; a readout's
/// is [`readout_value`] at the playhead.
pub fn field_text(doc: &DocumentModel, f: TransportField) -> String {
    if f.is_readout() {
        return readout_value(doc, f, doc.last_transport().tick);
    }
    let meter = shown_meter(doc);
    field_tick(doc, f)
        .map(|t| Bbu::of(t, &meter).text())
        .unwrap_or_default()
}

/// The tick typed `text` names, read against the field's position (an
/// empty part keeps that part); ":", "," and spaces separate like dots.
pub fn field_input(doc: &DocumentModel, f: TransportField, text: &str) -> Option<i64> {
    let meter = shown_meter(doc);
    let typed: String = text
        .trim()
        .chars()
        .map(|c| if ":, ".contains(c) { '.' } else { c })
        .collect();
    let current = Bbu::of(field_tick(doc, f).unwrap_or(0), &meter);
    parse_position(&typed, current).map(|b| b.tick(&meter))
}

/// [`commit_field`] for a field that opened with `opened_on` the shown
/// sequence (slice s88 final review I2): a Loop Start or Loop End with
/// another sequence shown by now changes nothing and is done, the status
/// line saying so ([`READOUT_GONE`]), as the readouts do.
pub fn commit_field_on(
    doc: &mut DocumentModel,
    f: TransportField,
    text: &str,
    opened_on: Option<u64>,
) -> bool {
    let is_loop = matches!(f, TransportField::LoopStart | TransportField::LoopEnd);
    if is_loop && doc.selected_seq() != opened_on {
        doc.set_status(Some(READOUT_GONE.into()));
        return true;
    }
    commit_field(doc, f, text)
}

/// Commits typed text to a field. False, with the status line saying why,
/// for unreadable text or an impossible range.
pub fn commit_field(doc: &mut DocumentModel, f: TransportField, text: &str) -> bool {
    if f.is_readout() {
        let Some(entry) = readout_entry(doc, f, doc.last_transport().tick) else {
            doc.set_status(Some(NO_SEQUENCE.into()));
            return false;
        };
        return commit_readout(doc, f, text, &entry);
    }
    let Some(t) = field_input(doc, f, text).filter(|t| t.abs() <= TICK_LIMIT) else {
        doc.set_status(Some(format!(
            "\u{201c}{text}\u{201d} is not a position (bar.beat.unit)."
        )));
        return false;
    };
    let range = doc.selection().time_range;
    match f {
        TransportField::Position => {
            if let Err(e) = doc.move_to(t) {
                doc.set_status(Some(error_message(&e)));
                return false;
            }
        }
        TransportField::EditIn => {
            let bar = bar_ticks(t, &shown_meter(doc));
            let length = range.map_or(bar, |r| r.end - r.start);
            let end = match range {
                Some(r) if r.end > t => r.end,
                _ => t.saturating_add(length),
            };
            doc.set_time_range(TickRange { start: t, end });
        }
        TransportField::EditOut => {
            let Some(r) = range else {
                doc.set_status(Some("Set Edit In first.".into()));
                return false;
            };
            if t <= r.start {
                doc.set_status(Some("Edit Out must be after Edit In.".into()));
                return false;
            }
            doc.set_time_range(TickRange {
                start: r.start,
                end: t,
            });
        }
        TransportField::LoopStart | TransportField::LoopEnd => {
            let Some(seq) = doc.selected_seq() else {
                doc.set_status(Some(NO_SEQUENCE.into()));
                return false;
            };
            let current = doc.loop_range();
            let new = if f == TransportField::LoopStart {
                // The end stays when it is still after the start; else the
                // song's end, or a bar.
                let keep = match current {
                    Some(r) => Some(r.end),
                    None => doc.default_loop().map(|d| d.end),
                };
                let end = match keep {
                    Some(e) if e > t => e,
                    _ => t.saturating_add(bar_ticks(t, &shown_meter(doc))),
                };
                TickRange { start: t, end }
            } else {
                let start = current.map_or(0, |r| r.start);
                if t <= start {
                    doc.set_status(Some("Loop End must be after Loop Start.".into()));
                    return false;
                }
                TickRange { start, end: t }
            };
            // Loop's switch is left as it is.
            return doc.set_loop_range(seq, Some(new));
        }
        TransportField::PunchIn | TransportField::PunchOut => {
            let mut marks = doc.layout().transport.clone();
            if f == TransportField::PunchOut && t <= marks.punch_in {
                doc.set_status(Some("Punch Out must be after Punch In.".into()));
                return false;
            }
            let (a, b) = if f == TransportField::PunchIn {
                let out = if marks.punch_out > t {
                    marks.punch_out
                } else {
                    t.saturating_add(bar_ticks(t, &shown_meter(doc)))
                };
                (t, out)
            } else {
                (marks.punch_in, t)
            };
            // A range past the last position changes nothing.
            if !marks.set_punch(a, b) {
                doc.set_status(Some(PUNCH_LIMIT.into()));
                return false;
            }
            doc.update_layout(|l| l.transport = marks);
        }
        TransportField::Tempo | TransportField::Signature => {}
    }
    true
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::testing::demo_fake;

    const BAR: i64 = 61_440;
    const BEAT: i64 = 15_360;

    #[test]
    fn fields_show_and_take_bar_beat_unit() {
        let fake = Arc::new(demo_fake());
        let mut m = DocumentModel::new(fake.clone()).unwrap();
        fake.set_transport(|t| t.tick = BAR + BEAT);
        m.poll_transport().unwrap();
        assert_eq!(field_text(&m, TransportField::Position), "2.2.0");
        assert_eq!(field_text(&m, TransportField::EditIn), "");
        assert!(commit_field(&mut m, TransportField::Position, "3"));
        assert_eq!(m.poll_transport().unwrap().tick, 2 * BAR);
        assert!(commit_field(&mut m, TransportField::Position, "4:2:480"));
        assert_eq!(m.poll_transport().unwrap().tick, 3 * BAR + BEAT + BEAT / 2);
        assert!(commit_field(&mut m, TransportField::Position, ".3"));
        assert_eq!(
            m.poll_transport().unwrap().tick,
            3 * BAR + 2 * BEAT + BEAT / 2
        );
        assert!(!commit_field(&mut m, TransportField::Position, "x.y"));
        assert_eq!(
            m.status(),
            Some("\u{201c}x.y\u{201d} is not a position (bar.beat.unit).")
        );
        // A bar beyond the typed range is refused, not clamped.
        assert!(!commit_field(&mut m, TransportField::Position, "2000000"));
    }

    #[test]
    fn edit_in_and_out_set_the_selections_range() {
        let mut m = DocumentModel::new(Arc::new(demo_fake())).unwrap();
        let range = |m: &DocumentModel| m.selection().time_range.map(|r| (r.start, r.end));
        assert!(!commit_field(&mut m, TransportField::EditOut, "3"));
        assert_eq!(m.status(), Some("Set Edit In first."));
        assert!(commit_field(&mut m, TransportField::EditIn, "2"));
        assert_eq!(range(&m), Some((BAR, 2 * BAR)), "a bar long");
        assert!(commit_field(&mut m, TransportField::EditOut, "4"));
        assert_eq!(range(&m), Some((BAR, 3 * BAR)));
        assert!(!commit_field(&mut m, TransportField::EditOut, "1"));
        assert_eq!(m.status(), Some("Edit Out must be after Edit In."));
        assert!(commit_field(&mut m, TransportField::EditIn, "5"));
        assert_eq!(
            range(&m),
            Some((4 * BAR, 6 * BAR)),
            "the length moves along"
        );
        assert_eq!(field_text(&m, TransportField::EditIn), "5.1.0");
        assert_eq!(field_text(&m, TransportField::EditOut), "7.1.0");
    }
}
