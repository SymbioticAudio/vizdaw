//! The Step Editor's overview and the words for lengths: the hits over the
//! whole region, where all rows start together, "Rows meet every 3 bars",
//! "6 in a bar".

use core_model::pattern::StepSize;
use core_model::time::Tick;
use vizdaw_ffi::pattern::{StepRowRow, pattern_of, velocity7};

use super::model::OpenPattern;
use super::{Hits, RowInk};
use crate::arrangement::{bar_length, beat_ticks};
use crate::document::DocumentModel;

/// How many bars ahead the rows may meet.
const MEET_BARS: i64 = 64;
/// The most bars, and the most meetings, the overview marks: of a longer
/// region it marks every second bar, every third…, and its first meetings.
const MAX_MARKS: i64 = 256;

/// One bar of the overview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverviewBar {
    /// 0 is the bar the region starts in.
    pub index: i64,
    /// The song's number of the bar.
    pub number: i64,
    /// Cut at the region's ends.
    pub start: i64,
    pub end: i64,
}

/// One hit of the overview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverviewHit {
    /// The row's place, from 0.
    pub row: u32,
    /// In the sequence's ticks.
    pub tick: i64,
    pub length: i64,
    pub velocity: u8,
    /// Its row is muted.
    pub muted: bool,
}

/// The whole pattern, small.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overview {
    pub start: i64,
    pub end: i64,
    pub bars: Vec<OverviewBar>,
    /// By start, then row.
    pub hits: Hits,
    /// Where all rows start together, inside the region; none when they
    /// meet more often than every second bar.
    pub meets: Vec<i64>,
}

fn plural(n: i64, unit: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{n} {unit}{s}")
}

/// `ticks` in the bars of the region's first meter, else in beats:
/// "3 bars", "5 beats", "2.67 beats".
fn length_words(p: &OpenPattern, ticks: i64) -> String {
    let meter = p.meters.bar_at(p.start).meter;
    let (bar, beat) = (bar_length(&meter), beat_ticks(&meter).max(1));
    if ticks % bar == 0 && p.one_meter() {
        plural(ticks / bar, "bar")
    } else if ticks % beat == 0 {
        plural(ticks / beat, "beat")
    } else {
        let text = format!("{:.2}", ticks as f64 / beat as f64);
        let text = text.trim_end_matches('0').trim_end_matches('.');
        format!("{text} beats")
    }
}

/// A row's length: "3 beats", "1 bar"; a triplet row that fills a bar is
/// "6 in a bar".
pub(super) fn row_words(p: &OpenPattern, r: &StepRowRow) -> String {
    let size = StepSize::from(r.size);
    let n = r.steps.len() as i64;
    let length = n * size.ticks();
    let bar = bar_length(&p.meters.bar_at(p.start).meter);
    if size.is_triplet() && length == bar && p.one_meter() {
        return format!("{n} in a bar");
    }
    length_words(p, length)
}

/// How a row sits in the bars of the region's first meter.
pub(super) fn row_ink(p: &OpenPattern, r: &StepRowRow) -> RowInk {
    let size = StepSize::from(r.size);
    let bar = bar_length(&p.meters.bar_at(p.start).meter);
    if (r.steps.len() as i64 * size.ticks()) % bar != 0 {
        RowInk::Drifting
    } else if size.is_triplet() {
        RowInk::Triplet
    } else {
        RowInk::Bar
    }
}

/// After how many ticks all rows start together; `None` past
/// [`MEET_BARS`].
fn meets_every(p: &OpenPattern) -> Option<i64> {
    let bar = bar_length(&p.meters.bar_at(p.start).meter);
    let every = pattern_of(&p.rows).meets_every(Tick(bar * MEET_BARS))?.0;
    (every > 0).then_some(every)
}

pub(super) fn meets_text(p: &OpenPattern) -> String {
    let Some(every) = meets_every(p) else {
        return "Rows rarely meet".into();
    };
    let words = length_words(p, every);
    let words = words.strip_prefix("1 ").unwrap_or(&words);
    format!("Rows meet every {words}")
}

impl DocumentModel {
    /// The overview of `p`. Its hits are worked out once per version of
    /// the song.
    pub(super) fn step_overview(&self, p: &OpenPattern) -> Overview {
        let end = p.start + p.length;
        let count = p.bar_count();
        let stride = (count + MAX_MARKS - 1) / MAX_MARKS;
        let bars = (0..count)
            .step_by(usize::try_from(stride.max(1)).unwrap_or(usize::MAX))
            .map(|i| {
                let b = p.bar(i);
                OverviewBar {
                    index: i,
                    number: b.number,
                    start: b.start,
                    end: b.end,
                }
            })
            .collect();
        let bar = bar_length(&p.meters.bar_at(p.start).meter);
        let mut meets = Vec::new();
        if let Some(every) = meets_every(p).filter(|e| *e >= 2 * bar) {
            let mut t = p.start + every - p.rows.phase.rem_euclid(every);
            while t < end && meets.len() < MAX_MARKS as usize {
                meets.push(t);
                t += every;
            }
        }
        let version = self.snapshot().version;
        let hits = if p.fresh {
            self.step_editors.hits(p.region, version, || hits_of(p))
        } else {
            hits_of(p)
        };
        Overview {
            start: p.start,
            end,
            bars,
            hits,
            meets,
        }
    }
}

/// The hits of one pass, from the core that plays them.
fn hits_of(p: &OpenPattern) -> Hits {
    let pattern = pattern_of(&p.rows);
    // The song's own patterns pass this; it bounds the work.
    if pattern.check(Tick(p.length)).is_err() {
        return Hits::from([]);
    }
    let hits = pattern.hits(Tick(p.length));
    hits.iter()
        .map(|h| OverviewHit {
            row: h.row as u32,
            tick: p.start + h.at.0,
            length: h.length.0,
            velocity: velocity7(h.velocity),
            muted: p.rows.rows.get(h.row).is_some_and(|r| r.mute),
        })
        .collect()
}
