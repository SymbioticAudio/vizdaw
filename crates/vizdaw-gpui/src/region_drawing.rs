//! Drawing an audio region (Swift `RegionDrawing.draw`,
//! `WaveformGeometry.bars`, `RegionHandles.fadeInX`/`fadeOutX`): its
//! body, then, clipped to it, the hatching and `Offline` pill of offline
//! media or the waveform bars (`Ready` or `Coarse` rows only) under the
//! gain band, then the fade lines and the outline, the gain line when the
//! gain is not 0 dB and the corner handles when asked for.
//!
//! The geometry is pure ([`waveform_bars`], [`hatch_lines`],
//! [`fade_lines`], [`offline_pill_rect`]); [`paint_waveform`] paints rows
//! into a rect and is what the growing take draws with its own rows.
//! Nothing here reads the session: rows come from the cache.

use std::sync::Arc;

use gpui::{
    App, BorderStyle, ContentMask, FillOptions, FillRule, Hsla, PathBuilder, PathStyle, Pixels,
    Window, fill, point, px, quad,
};
use vizdaw_app::arrangement::{Point, Rect, TimeAxis};
use vizdaw_app::audio_editor::RegionHandle;
use vizdaw_app::audio_editor::handles;
use vizdaw_app::region_waves::{RegionWant, Slice, WaveLook, WaveState};
use vizdaw_ffi::events::EventRow;
use vizdaw_ffi::selection::TickRange;
use vizdaw_ffi::{OverviewRows, OverviewStateRow};

use crate::arrangement::{canvas_rect, colors, paint_text, with_alpha};
use crate::strip_palette::Bar;

/// The waveform starts under the gain band; a corner handle's side.
pub use vizdaw_app::audio_editor::handles::{BAND, SIZE as HANDLE, fade_in_x, fade_out_x};

/// The offline pill's text (Swift `RegionDrawing.draw`).
pub const OFFLINE: &str = "Offline";
/// The hatching's spacing.
const HATCH_STEP: f32 = 6.;

/// One bar per column and channel in `rect` (Swift
/// `WaveformGeometry.bars`): channels stacked top to bottom, each bar
/// from the column's max to its min around its channel's centre line,
/// clipped to ±1; silence is a hairline; a non-finite value counts as
/// silence. Rows whose arrays do not hold `channels × columns` values
/// draw nothing.
pub fn waveform_bars(rows: &OverviewRows, rect: Rect) -> Vec<Rect> {
    let n = rows.columns as usize;
    let ch = usize::from(rows.channels);
    let Some(total) = n.checked_mul(ch) else {
        return vec![];
    };
    if n == 0
        || ch == 0
        || rows.min.len() < total
        || rows.max.len() < total
        || !positive(rect.width)
        || !positive(rect.height)
    {
        return vec![];
    }
    let w = rect.width / n as f32;
    let h = rect.height / ch as f32;
    let clip = |v: f32| if v.is_finite() { v.clamp(-1., 1.) } else { 0. };
    let mut out = Vec::with_capacity(total);
    for k in 0..ch {
        let mid = rect.y + h * (k as f32 + 0.5);
        for c in 0..n {
            let lo = clip(rows.min[k * n + c]);
            let hi = clip(rows.max[k * n + c]);
            let top = mid - hi.max(lo) * h / 2.;
            let bottom = mid - hi.min(lo) * h / 2.;
            out.push(Rect {
                x: rect.x + c as f32 * w,
                y: top,
                width: w.max(0.5),
                height: (bottom - top).max(0.5),
            });
        }
    }
    out
}

/// More than zero (NaN is not).
fn positive(v: f32) -> bool {
    v > 0.
}

/// Diagonal hatching over `rect` for offline media (Swift
/// `RegionDrawing.hatch`): lines from bottom left to top right, 6 points
/// apart.
pub fn hatch_lines(rect: Rect) -> Vec<(Point, Point)> {
    let h = rect.height;
    if !positive(h) || !positive(rect.width) {
        return vec![];
    }
    let mut out = vec![];
    let mut x = rect.x - h;
    while x < rect.max_x() {
        out.push((
            Point { x, y: rect.max_y() },
            Point {
                x: x + h,
                y: rect.y,
            },
        ));
        x += HATCH_STEP;
    }
    out
}

/// The fade lines (Swift `RegionDrawing.draw`): a crossfade's X over the
/// fade-in area, else the fade in's rising line; the fade out's falling
/// line.
pub fn fade_lines(r: &EventRow, rect: Rect) -> Vec<(Point, Point)> {
    let p = |x, y| Point { x, y };
    let mut out = vec![];
    if r.crossfade {
        let x = fade_in_x(r, rect);
        out.push((p(rect.x, rect.max_y()), p(x, rect.y)));
        out.push((p(rect.x, rect.y), p(x, rect.max_y())));
    } else if r.fade_in.length > 0 {
        out.push((p(rect.x, rect.max_y()), p(fade_in_x(r, rect), rect.y)));
    }
    if r.fade_out.length > 0 {
        out.push((
            p(fade_out_x(r, rect), rect.y),
            p(rect.max_x(), rect.max_y()),
        ));
    }
    out
}

/// Where a region's `Offline` pill goes for a label `width` × `height`
/// (Swift `RegionDrawing.offlineLabelRect`): top left under the gain
/// band, after the fade-in handle; `None` when the region cannot hold it.
pub fn offline_pill_rect(r: &EventRow, rect: Rect, width: f32, height: f32) -> Option<Rect> {
    let (w, h) = (width + 8., height + 2.);
    let mut x = rect.x + 4.;
    if r.fade_in.length > 0 {
        x = x.max(fade_in_x(r, rect) + HANDLE / 2. + 2.);
    }
    let pill = Rect {
        x,
        y: rect.y + BAND + 2.,
        width: w,
        height: h,
    };
    (pill.max_x() <= rect.max_x() - 2. && pill.max_y() <= rect.max_y() - 2.).then_some(pill)
}

/// The gain line: inside the gain band, just below the outline's stroke,
/// so the selected outline never hides it (`E/RegionDrawing.swift:44-47`).
pub fn gain_line_rect(rect: Rect) -> Rect {
    Rect {
        x: rect.x + 1.,
        y: rect.y + 2.,
        width: (rect.width - 2.).max(0.),
        height: 1.5,
    }
}

/// The waveform's rect for rows covering `from_x..to_x` of a region in
/// `rect` (Swift: the visible part, under the gain band).
pub fn wave_rect(rect: Rect, from_x: f32, to_x: f32) -> Rect {
    Rect {
        x: from_x,
        y: rect.y + BAND,
        width: (to_x - from_x).max(0.),
        height: (rect.height - BAND - 2.).max(1.),
    }
}

/// Paints `rows` (`Ready` or `Coarse` only) as bars in `wave` (canvas
/// points from origin `o`) in `colour`. The growing take calls it with
/// its own rows.
pub fn paint_waveform(
    rows: &OverviewRows,
    wave: Rect,
    o: gpui::Point<Pixels>,
    colour: Hsla,
    window: &mut Window,
) {
    if !matches!(
        rows.state,
        OverviewStateRow::Ready | OverviewStateRow::Coarse
    ) {
        return;
    }
    if let Some(p) = waveform_path(rows, wave, o)
        && let Ok(path) = p.build()
    {
        window.paint_path(path, colour);
    }
}

/// The path [`paint_waveform`] fills: every bar, a run of equal bars as
/// one rectangle; `None` with no bars. One path, not a quad per bar: a
/// quad per bar costs too much per frame while a take grows (plan 8c
/// Task 5). Bars narrower than half a point overlap, so it fills by the
/// non-zero rule: their union, never holes.
pub fn waveform_path(
    rows: &OverviewRows,
    wave: Rect,
    o: gpui::Point<Pixels>,
) -> Option<PathBuilder> {
    let mut p = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
        fill_rule: FillRule::NonZero,
    }));
    let mut any = false;
    for b in merge_runs(waveform_bars(rows, wave)) {
        let (x0, y0) = (o.x + px(b.x), o.y + px(b.y));
        let (x1, y1) = (x0 + px(b.width), y0 + px(b.height));
        p.add_polygon(
            &[point(x0, y0), point(x1, y0), point(x1, y1), point(x0, y1)],
            true,
        );
        any = true;
    }
    any.then_some(p)
}

/// `bars` with each run of side-by-side bars of the same top and height
/// joined into one rectangle (what is covered is the same).
pub fn merge_runs(bars: Vec<Rect>) -> Vec<Rect> {
    let mut out: Vec<Rect> = Vec::with_capacity(bars.len());
    for b in bars {
        if let Some(last) = out.last_mut()
            && last.y == b.y
            && last.height == b.height
            && (last.max_x() - b.x).abs() < 1e-3
        {
            last.width = b.max_x() - last.x;
            continue;
        }
        out.push(b);
    }
    out
}

/// One audio region, laid out for painting.
pub(crate) struct RegionDraw {
    pub(crate) row: EventRow,
    pub(crate) rect: Rect,
    pub(crate) offline: bool,
    pub(crate) selected: bool,
    /// Draw its corner handles.
    pub(crate) handles: bool,
    /// The rows held and the rects they cover (one, or the pieces of the
    /// take Stop placed here until the region's own rows are held).
    pub(crate) wave: Vec<(Rect, Arc<OverviewRows>)>,
    /// Its track's strip colour (Swift `RegionPalette.tint`); none in
    /// the Piano Roll's region strip.
    pub(crate) tint: Option<Bar>,
}

fn stroke(lines: &[(Point, Point)], o: gpui::Point<Pixels>, colour: Hsla, window: &mut Window) {
    if lines.is_empty() {
        return;
    }
    let mut p = PathBuilder::stroke(px(1.));
    for (a, b) in lines {
        p.move_to(point(o.x + px(a.x), o.y + px(a.y)));
        p.line_to(point(o.x + px(b.x), o.y + px(b.y)));
    }
    if let Ok(path) = p.build() {
        window.paint_path(path, colour);
    }
}

/// The read region `e` needs when `rect` (its rectangle, in the axis's
/// x) shows between `from_x` and `to_x` and its rows for the slice in
/// view are not held; none for offline media. The arrangement's
/// `region_want` arithmetic on a rectangle clipped to the view: the
/// visible ticks are asked for, so a scroll that keeps the whole region in
/// view asks nothing new.
pub(crate) fn visible_want(
    e: &EventRow,
    look: &WaveLook,
    rect: Rect,
    from_x: f32,
    to_x: f32,
    axis: &TimeAxis,
) -> Option<RegionWant> {
    let view = Rect {
        x: from_x,
        y: rect.y,
        width: to_x - from_x,
        height: rect.height,
    };
    rect.intersection(&view)?;
    if look.state == WaveState::Offline {
        return None;
    }
    let end = e.tick.saturating_add(e.duration.max(0));
    let from = e.tick.max(axis.tick_at(from_x));
    let to = end.min(axis.tick_at(to_x)).max(from + 1);
    let width = ((to - from) as f64 / axis.ticks_per_point()) as f32;
    let visible = TickRange {
        start: from,
        end: to,
    };
    Slice::of(visible, width)
        .is_some_and(|s| look.needs(s))
        .then(|| RegionWant {
            region: e.clone(),
            visible,
            width,
        })
}

/// Paints region `d` (canvas points from origin `o`), with the `Offline`
/// pill.
pub(crate) fn paint_region(
    d: &RegionDraw,
    o: gpui::Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    paint_region_with(d, o, true, window, cx);
}

/// [`paint_region`], the `Offline` pill only when `pill` (the region
/// strip labels its regions itself).
pub(crate) fn paint_region_with(
    d: &RegionDraw,
    o: gpui::Point<Pixels>,
    pill: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let r = d.rect;
    let muted = d.row.mute;
    let region_fill = colors::block_fill(false, muted, d.tint);
    let body = canvas_rect(
        o,
        r.x + 0.5,
        r.y + 0.5,
        (r.width - 1.).max(0.),
        (r.height - 1.).max(0.),
    );
    window.paint_quad(
        fill(body, region_fill).corner_radii(px(crate::appearance::corner(colors::RADIUS))),
    );
    let inside = canvas_rect(o, r.x, r.y, r.width, r.height);
    window.with_content_mask(Some(ContentMask { bounds: inside }), |window| {
        if d.offline {
            stroke(
                &hatch_lines(r),
                o,
                with_alpha(colors::offline(), colors::OFFLINE_HATCH_ALPHA),
                window,
            );
        } else {
            for (wave, rows) in &d.wave {
                paint_waveform(
                    rows,
                    *wave,
                    o,
                    with_alpha(colors::region_line(), colors::WAVEFORM_ALPHA),
                    window,
                );
            }
        }
        stroke(
            &fade_lines(&d.row, r),
            o,
            Hsla::from(gpui::rgb(colors::tick())),
            window,
        );
    });
    let (line, width) = if d.selected {
        (colors::region_selected(), 2.)
    } else {
        (colors::region_line(), 1.)
    };
    window.paint_quad(quad(
        body,
        px(crate::appearance::corner(colors::RADIUS)),
        gpui::transparent_black(),
        px(width),
        gpui::rgb(line),
        if muted {
            BorderStyle::Dashed
        } else {
            BorderStyle::Solid
        },
    ));
    // After the outline, below its stroke.
    if d.row.gain_db != 0. {
        let g = gain_line_rect(r);
        window.paint_quad(fill(
            canvas_rect(o, g.x, g.y, g.width, g.height),
            colors::gain_line(),
        ));
    }
    if d.handles {
        for (_, b) in handles::rects(&d.row, r)
            .iter()
            .filter(|(h, _)| *h != RegionHandle::Gain)
        {
            window.paint_quad(fill(
                canvas_rect(o, b.x, b.y, b.width, b.height),
                colors::handle(),
            ));
        }
    }
    if d.offline && pill {
        paint_pill(d, o, window, cx);
    }
}

/// The `Offline` pill, when the region has room for it.
fn paint_pill(d: &RegionDraw, o: gpui::Point<Pixels>, window: &mut Window, cx: &mut App) {
    let font = window.text_style().font();
    let run = gpui::TextRun {
        len: OFFLINE.len(),
        font,
        color: gpui::rgb(colors::offline()).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(OFFLINE.into(), px(10.), &[run], None);
    let Some(pill) = offline_pill_rect(&d.row, d.rect, f32::from(line.width), 12.) else {
        return;
    };
    window.paint_quad(
        fill(
            canvas_rect(o, pill.x, pill.y, pill.width, pill.height),
            gpui::rgb(colors::offline_pill()),
        )
        .corner_radii(px(crate::appearance::corner(colors::RADIUS))),
    );
    paint_text(
        OFFLINE,
        o.x + px(pill.x + 4.),
        o.y + px(pill.y + 1.),
        colors::offline(),
        window,
        cx,
    );
}
