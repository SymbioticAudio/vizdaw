//! What the last frame drew: the steps, the playhead and the overview's
//! marks, each at its place, and which parts of the editor stand still.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use gpui::{Bounds, Pixels, point, px, size};
use vizdaw_app::step_editor::{self as model, Cell as Step, StepFrame};

use super::painting::ink;
use super::{
    BAR_HEIGHT, GAP, HEAD_WIDTH, HEADER_HEIGHT, LANE_HEIGHT, OVERVIEW_HEIGHT, ROW_HEIGHT,
    RULER_HEIGHT, SPARE, WIDE,
};

/// How a step is drawn.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Look {
    /// It has a ground of its own.
    pub ground: bool,
    /// Its outline is dashed: a later pass.
    pub dashed: bool,
    /// It goes on over the left or right edge of the bar shown: open there.
    pub open: (bool, bool),
    /// One bar for each hit.
    pub hits: Vec<Bounds<Pixels>>,
    /// The hits are outlines only: muted.
    pub hollow: bool,
    /// It sounds now.
    pub ring: bool,
    pub selected: bool,
}

/// A step as drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnCell {
    pub row: u64,
    pub step: u32,
    pub start: i64,
    pub end: i64,
    pub bounds: Bounds<Pixels>,
    pub look: Look,
    pub(super) ink: u32,
    pub(super) on_beat: bool,
}

/// The steps as drawn.
#[derive(Debug, Clone, Default)]
pub struct Drawn {
    pub cells: Vec<DrawnCell>,
    /// The line at the transport's tick, over every row.
    pub playhead: Option<Bounds<Pixels>>,
    /// The rows' IDs from the top.
    pub(super) rows: Vec<u64>,
    /// The rows' ends that show: the row and its line.
    pub(super) ends: Vec<(usize, Bounds<Pixels>)>,
    pub(super) span: Span,
    pub(super) top: f32,
}

/// A time on the screen: `start..end` over `w` points from `x`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct Span {
    pub(super) start: i64,
    pub(super) end: i64,
    pub(super) x: f32,
    pub(super) w: f32,
}

impl Span {
    pub(super) fn x(&self, tick: f64) -> f32 {
        let part = (tick - self.start as f64) / (self.end - self.start).max(1) as f64;
        self.x + part as f32 * self.w
    }

    pub(super) fn tick(&self, x: Pixels) -> i64 {
        let part = f64::from((f32::from(x) - self.x) / self.w.max(1.));
        self.start + (part * (self.end - self.start) as f64).floor() as i64
    }
}

pub(super) fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w.max(0.)), px(h.max(0.))))
}

/// The steps of `f` on `bounds`, a row each [`ROW_HEIGHT`].
pub(super) fn lay_out(
    f: &StepFrame,
    bounds: Bounds<Pixels>,
    playhead: Option<f64>,
    playing: bool,
) -> Drawn {
    let (left, top) = (f32::from(bounds.left()), f32::from(bounds.top()));
    let span = Span {
        start: f.bar.start,
        end: f.bar.end,
        x: left,
        w: (f32::from(bounds.size.width) - SPARE).max(1.),
    };
    let places: HashMap<u64, usize> = f.rows.iter().zip(0..).map(|(r, i)| (r.id, i)).collect();
    let cell = |c: &Step| -> Option<DrawnCell> {
        let at = *places.get(&c.row)?;
        let row = f.rows.get(at)?;
        let (from, to) = (span.x(c.start as f64), span.x(c.end as f64));
        let whole = (span.x(c.whole_start as f64), span.x(c.whole_end as f64));
        let open = (c.whole_start < c.start, c.end < c.whole_end);
        let inset = ((whole.1 - whole.0) / 6.).min(2.);
        let side = |open: bool| if open { 0. } else { inset };
        let (x, w) = (from + side(open.0), to - from - side(open.0) - side(open.1));
        let y = top + at as f32 * ROW_HEIGHT + 1. + 4.;
        let h = ROW_HEIGHT - 1. - 8.;
        let whole = (whole.0 + inset, whole.1 - inset);
        let sounds = playhead.is_some_and(|t| c.start as f64 <= t && t < c.end as f64);
        let muted = row.muted || f.muted;
        let on = c.velocity > 0;
        Some(DrawnCell {
            row: c.row,
            step: c.step,
            start: c.start,
            end: c.end,
            bounds: rect(x, y, w, h),
            look: Look {
                ground: !c.later_pass,
                dashed: c.later_pass,
                hits: if on {
                    hits(c, rect(x, y, w, h), whole)
                } else {
                    vec![]
                },
                open,
                hollow: muted && on,
                ring: playing && sounds && on && !muted,
                selected: row.selected && c.step == f.view.step,
            },
            ink: ink(row.ink),
            on_beat: f.bar.beats.contains(&c.whole_start),
        })
    };
    let ends = f.rows.iter().enumerate().filter_map(|(i, r)| {
        let end = r.end?;
        // One at the bar's end stands clear of the last step.
        let past = if end == f.bar.end { 4. } else { 0. };
        let y = top + i as f32 * ROW_HEIGHT + 2.;
        let x = span.x(end as f64) + past - 2.;
        Some((i, rect(x, y, 3., ROW_HEIGHT - 3.)))
    });
    let line = playhead
        .filter(|t| (f.bar.start as f64..f.bar.end as f64).contains(t))
        .map(|t| rect(span.x(t) - 1., top, 2., f32::from(bounds.size.height)));
    Drawn {
        cells: f.cells.iter().filter_map(cell).collect(),
        playhead: line,
        rows: f.rows.iter().map(|r| r.id).collect(),
        ends: ends.collect(),
        span,
        top,
    }
}

/// A bar for each hit of `c`, as high as its velocity. They divide the
/// `whole` step, from its left to its right; what of them is in the part
/// shown, `b`, is drawn.
fn hits(c: &Step, b: Bounds<Pixels>, whole: (f32, f32)) -> Vec<Bounds<Pixels>> {
    let n = f32::from(c.repeats.max(1));
    let (w, h) = (whole.1 - whole.0, f32::from(b.size.height));
    let gap = (w / (3. * n)).min(2.);
    let one = (w - (n - 1.) * gap) / n;
    let high = h * (0.25 + 0.75 * f32::from(c.velocity) / 127.);
    let y = f32::from(b.bottom()) - high;
    let (left, right) = (f32::from(b.left()), f32::from(b.right()));
    (0..c.repeats.max(1))
        .filter_map(|i| {
            let x = whole.0 + f32::from(i) * (one + gap);
            let (from, to) = (x.max(left), (x + one).min(right));
            (from < to).then(|| rect(from, y, to - from, high))
        })
        .collect()
}

/// A hit in the overview.
#[derive(Debug, Clone, Copy)]
pub(super) struct Mark {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) ink: u32,
    pub(super) alpha: f32,
}

/// The overview's marks, kept while nothing they are made from changes.
#[derive(Default)]
pub(super) struct Marks {
    /// The hits they show (kept, so that its address stays its own), where,
    /// and in which colours.
    of: Option<(model::Overview, Bounds<Pixels>, Vec<u32>)>,
    pub(super) marks: Rc<Vec<Mark>>,
}

impl Marks {
    /// At most one mark on a point, the loudest hit's. A muted row's hits
    /// are left out, as in the arrangement.
    pub(super) fn on(
        &mut self,
        f: &StepFrame,
        span: Span,
        bounds: Bounds<Pixels>,
    ) -> Rc<Vec<Mark>> {
        let inks: Vec<u32> = f.rows.iter().map(|r| ink(r.ink)).collect();
        let same = self.of.as_ref().is_some_and(|(o, b, i)| {
            std::sync::Arc::ptr_eq(&o.hits, &f.overview.hits)
                && (o.start, o.end) == (f.overview.start, f.overview.end)
                && *b == bounds
                && *i == inks
        });
        if same {
            return self.marks.clone();
        }
        let high = (56. / inks.len().max(1) as f32).min(10.);
        let body = if high > 4. { high - 3. } else { high };
        // By place, so that marks that overlap always lie the same way.
        let mut found: BTreeMap<(i32, i32), (u8, Mark)> = BTreeMap::new();
        for h in f.overview.hits.iter().filter(|h| !h.muted) {
            let x = span.x(h.tick as f64) + 1.;
            let y = f32::from(bounds.top()) + 20. + h.row as f32 * high;
            let w = (span.x((h.tick + h.length) as f64) - x).max(3.);
            let mark = Mark {
                bounds: rect(x, y, w, body.max(1.)),
                ink: inks.get(h.row as usize).copied().unwrap_or_default(),
                alpha: (0.45 + f32::from(h.velocity) / 231.).min(1.),
            };
            let at = (y.floor() as i32, x.floor() as i32);
            let slot = found.entry(at).or_insert((h.velocity, mark));
            if h.velocity > slot.0 {
                *slot = (h.velocity, mark);
            }
        }
        self.marks = Rc::new(found.into_values().map(|(_, m)| m).collect());
        self.of = Some((f.overview.clone(), bounds, inks));
        self.marks.clone()
    }
}

/// Which parts stand still above and below the rows; the others scroll with
/// them, in the same order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Fit {
    pub(super) ruler: bool,
    pub(super) header: bool,
    pub(super) overview: bool,
    /// The lower lane and the bottom bar.
    pub(super) below: bool,
    /// The heads' width.
    pub(super) head: f32,
    pub(super) narrow: bool,
}

impl Fit {
    pub(super) fn of(area: Bounds<Pixels>, rows: usize) -> Fit {
        let (mut w, mut h) = (f32::from(area.size.width), f32::from(area.size.height));
        if w <= 0. || h <= 0. {
            // Not measured yet: the first frame draws all of it.
            (w, h) = (2_000., 2_000.);
        }
        let w = w - 2. * GAP;
        let narrow = w < WIDE;
        // Two rows show whatever else does.
        let ruler = h - 2. * GAP >= RULER_HEIGHT + ROW_HEIGHT;
        let mut left = h - 2. * GAP - RULER_HEIGHT - rows.min(2) as f32 * ROW_HEIGHT;
        let mut takes = |height: f32| {
            let fits = left >= height + GAP;
            if fits {
                left -= height + GAP;
            }
            fits
        };
        // Stacked, or on more lines, in a narrow one.
        let more = if narrow { 40. } else { 0. };
        Fit {
            ruler,
            header: takes(HEADER_HEIGHT + more),
            overview: takes(OVERVIEW_HEIGHT + 2. * more),
            below: takes(LANE_HEIGHT + GAP + BAR_HEIGHT + 6. * more),
            head: if narrow {
                (w * 0.42).clamp(96., 150.)
            } else {
                HEAD_WIDTH
            },
            narrow,
        }
    }
}
