//! The Step Editor's colours, and the painting of its three canvases.

use gpui::{
    App, BorderStyle, Bounds, Corners, FontWeight, HighlightStyle, Hsla, Pixels, Point, ShapedLine,
    SharedString, TextAlign, TextRun, Window, fill, point, px, quad, rgb, size,
};
use vizdaw_app::drum_grid::MAX_TREE_ITEMS;
use vizdaw_app::step_editor::{RowInk, StepFrame};

use super::layout::{Drawn, DrawnCell, Mark, Span, rect};
use super::{CORNER, GRIP, LANE_BAR, LANE_FOOT, ROW_HEIGHT};
use crate::appearance::{contrast, corner, current};
use crate::arrangement::colors::paint;
use crate::registry::ChildRecorder;

/// Whether `colour` shows on the steps' ground.
fn shows(colour: u32) -> bool {
    contrast(colour, current().readout.background.rgb) >= 3.
}

/// A row's colour. A drifting row has the pan colour, or the teal of the
/// swatches where that one does not show; EG13's is the mockup's own.
pub fn ink(row: RowInk) -> u32 {
    let t = current();
    match row {
        RowInk::Bar => t.readout.text.rgb,
        RowInk::Triplet => t.control.send.rgb,
        RowInk::Drifting if shows(t.control.pan.rgb) || t.id == "eg13" => t.control.pan.rgb,
        RowInk::Drifting => t.swatch.teal.rgb,
    }
}

/// The dashes round a step of a later pass: the row's colour, or the
/// steps' own light where that does not show.
pub fn dashes(ink: u32) -> u32 {
    if shows(ink) {
        ink
    } else {
        current().readout.text.rgb
    }
}

/// The line round the selected step: the theme's focus ring, or the
/// steps' own light where that ring does not show on their ground.
pub fn selected_line() -> u32 {
    let t = current();
    if shows(t.surface.focus_ring.rgb) {
        t.surface.focus_ring.rgb
    } else {
        t.readout.text.rgb
    }
}

/// Every text the editor draws: its ink and what it stands on.
pub fn text_pairs() -> Vec<(&'static str, u32, u32)> {
    let t = current();
    let (lit, back) = (t.readout.text.rgb, t.readout.background.rgb);
    let shown = crate::appearance::composite(lit, SHOWN_BAR, back);
    let text = t.text.primary.rgb;
    vec![
        ("a display", lit, back),
        ("a button that is on", back, lit),
        ("the shown bar's number", lit, shown),
        ("the header", text, t.surface.window.rgb),
        ("a row's head", text, t.surface.panel.rgb),
        ("the selected row's head", text, t.surface.raised.rgb),
    ]
}

/// The shown bar's shade in the overview.
const SHOWN_BAR: f32 = 0.16;

pub(super) fn ink_at(rgb_value: u32, alpha: f32) -> Hsla {
    Hsla::from(rgb(rgb_value)).opacity(alpha)
}

pub(super) fn strong() -> HighlightStyle {
    HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        ..HighlightStyle::default()
    }
}

/// `text` in the displays' face.
pub(super) fn mono(text: &str, points: f32, colour: u32, window: &Window) -> ShapedLine {
    let mut font = gpui::font(crate::fonts::MONO);
    font.weight = FontWeight::BOLD;
    let run = TextRun {
        len: text.len(),
        font,
        color: rgb(colour).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let text = SharedString::from(text.to_owned());
    window
        .text_system()
        .shape_line(text, px(points), &[run], None)
}

pub(super) fn put_line(
    line: &ShapedLine,
    at: Point<Pixels>,
    high: f32,
    window: &mut Window,
    cx: &mut App,
) {
    line.paint(at, px(high), TextAlign::Left, None, window, cx)
        .ok();
}

/// An outline of `b`, `width` thick inside it.
fn outline(
    b: Bounds<Pixels>,
    r: f32,
    width: f32,
    colour: Hsla,
    style: BorderStyle,
) -> gpui::PaintQuad {
    quad(
        b,
        Corners::all(px(corner(r))),
        gpui::transparent_black(),
        px(width),
        colour,
        style,
    )
}

/// `line` without its left or right side where the step goes on.
fn open_side(mut line: gpui::PaintQuad, open: (bool, bool)) -> gpui::PaintQuad {
    if open.0 {
        line.border_widths.left = px(0.);
        (line.corner_radii.top_left, line.corner_radii.bottom_left) = (px(0.), px(0.));
    }
    if open.1 {
        line.border_widths.right = px(0.);
        (line.corner_radii.top_right, line.corner_radii.bottom_right) = (px(0.), px(0.));
    }
    line
}

/// A triangle in the upper left corner at `at`, `side` long.
fn paint_corner(at: Point<Pixels>, side: f32, colour: Hsla, window: &mut Window) {
    let mut path = gpui::PathBuilder::fill();
    path.move_to(at);
    path.line_to(at + point(px(side), px(0.)));
    path.line_to(at + point(px(0.), px(side)));
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}

/// The lines of the bar's beats but its first.
fn beat_lines(f: &StepFrame, span: Span, bounds: Bounds<Pixels>, window: &mut Window) {
    let line = ink_at(current().readout.text.rgb, 0.28);
    for t in f.bar.beats.iter().filter(|t| **t > f.bar.start) {
        let x = span.x(*t as f64);
        let high = f32::from(bounds.size.height);
        window.paint_quad(fill(rect(x, f32::from(bounds.top()), 1., high), line));
    }
}

/// Where a press takes a row's end.
pub(super) fn grip(line: Bounds<Pixels>) -> Bounds<Pixels> {
    line.extend(gpui::Edges {
        left: px(GRIP - 1.5),
        right: px(GRIP - 1.5),
        ..gpui::Edges::default()
    })
}

pub(super) fn record_steps(f: &StepFrame, d: &Drawn, recorder: &mut ChildRecorder) {
    for (c, step) in d.cells.iter().zip(&f.cells).take(MAX_TREE_ITEMS) {
        let state = match (step.velocity > 0, c.look.hollow) {
            (false, _) => "off",
            (true, true) => "muted",
            (true, false) => "on",
        };
        recorder.record_value("gridcell", &step.name, c.bounds, c.look.selected, state);
    }
    for (i, b) in &d.ends {
        if let Some(r) = f.rows.get(*i) {
            let steps = format!("{} steps", r.steps);
            let name = format!("End of {}", r.name);
            recorder.record_value("splitter", &name, grip(*b), false, &steps);
        }
    }
}

pub(super) fn paint_steps(f: &StepFrame, d: &Drawn, bounds: Bounds<Pixels>, window: &mut Window) {
    let t = current();
    let (lit, back) = (t.readout.text.rgb, t.readout.background.rgb);
    let (left, top) = (f32::from(bounds.left()), f32::from(bounds.top()));
    beat_lines(f, d.span, bounds, window);
    for i in 0..f.rows.len() {
        let y = top + i as f32 * ROW_HEIGHT;
        let line = rect(left, y, f32::from(bounds.size.width), 1.);
        window.paint_quad(fill(line, paint(t.surface.panel)));
        window.paint_quad(fill(line, ink_at(t.text.primary.rgb, 0.18)));
    }
    let mask = window.content_mask().bounds;
    let seen = |c: &&DrawnCell| c.bounds.bottom() >= mask.top() && c.bounds.top() <= mask.bottom();
    for c in d.cells.iter().filter(seen) {
        let r = CORNER.min(f32::from(c.bounds.size.width) / 3.);
        // Square where the step goes on.
        let round = |open: bool| px(if open { 0. } else { corner(r) });
        let corners = Corners {
            top_left: round(c.look.open.0),
            bottom_left: round(c.look.open.0),
            top_right: round(c.look.open.1),
            bottom_right: round(c.look.open.1),
        };
        if c.look.ground {
            let shade = if c.on_beat { 0.24 } else { 0.13 };
            let ground = fill(c.bounds, rgb(back)).corner_radii(corners);
            window.paint_quad(ground);
            let shade = fill(c.bounds, ink_at(c.ink, shade)).corner_radii(corners);
            window.paint_quad(shade);
        }
        paint_hits(
            &c.look.hits,
            corners,
            c.ink,
            c.look.hollow,
            c.look.dashed,
            window,
        );
        if c.look.dashed {
            let line = rgb(dashes(c.ink)).into();
            window.paint_quad(open_side(
                outline(c.bounds, r, 1., line, BorderStyle::Dashed),
                c.look.open,
            ));
        }
        if c.look.selected {
            let b = c.bounds.dilate(px(2.));
            let line = rgb(selected_line()).into();
            window.paint_quad(open_side(
                outline(b, r + 2., 2., line, BorderStyle::Solid),
                c.look.open,
            ));
            // A filled corner, which the ring of a sounding step has not.
            let side = (f32::from(c.bounds.size.width) / 2.).min(9.);
            paint_corner(c.bounds.origin, side, rgb(back).into(), window);
            paint_corner(c.bounds.origin, side - 2., line, window);
        }
        if c.look.ring {
            let b = c.bounds.dilate(px(3.));
            let line = rgb(lit).into();
            window.paint_quad(open_side(
                outline(b, r + 3., 2., line, BorderStyle::Solid),
                c.look.open,
            ));
        }
    }
    for (i, b) in &d.ends {
        if let Some(r) = f.rows.get(*i) {
            window.paint_quad(fill(*b, rgb(ink(r.ink))).corner_radii(px(corner(1.))));
        }
    }
    if let Some(b) = d.playhead {
        let edge = Bounds::new(
            b.origin - point(px(2.), px(0.)),
            b.size + size(px(4.), px(0.)),
        );
        window.paint_quad(fill(edge, rgb(back)));
        window.paint_quad(fill(b, rgb(lit)));
    }
}

/// Hits as bodies, fainter in a later pass, or as outlines when muted; the
/// first and the last end in the cell's own corners.
fn paint_hits(
    hits: &[Bounds<Pixels>],
    cell: Corners<Pixels>,
    ink: u32,
    hollow: bool,
    later: bool,
    window: &mut Window,
) {
    let last = hits.len().saturating_sub(1);
    for (i, b) in hits.iter().enumerate() {
        let small = 1_f32.min(f32::from(b.size.width) / 3.);
        let foot = |ends: bool, r: Pixels| if ends { r } else { px(corner(small)) };
        let corners = Corners {
            top_left: px(corner(small)),
            top_right: px(corner(small)),
            bottom_left: foot(i == 0, cell.bottom_left),
            bottom_right: foot(i == last, cell.bottom_right),
        };
        window.paint_quad(if hollow {
            let mut line = outline(*b, small, 1., rgb(ink).into(), BorderStyle::Solid);
            line.corner_radii = corners;
            line
        } else {
            let alpha = if later { 0.62 } else { 1. };
            fill(*b, ink_at(ink, alpha)).corner_radii(corners)
        });
    }
}

pub(super) fn paint_overview(
    f: &StepFrame,
    span: Span,
    marks: &[Mark],
    playhead: Option<f64>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let lit = current().readout.text.rgb;
    let (top, high) = (f32::from(bounds.top()), f32::from(bounds.size.height));
    let (from, to) = (span.x(f.bar.start as f64), span.x(f.bar.end as f64));
    window.paint_quad(fill(
        rect(from, top, to - from, high),
        ink_at(lit, SHOWN_BAR),
    ));
    let mut clear = f32::MIN;
    for b in &f.overview.bars {
        let x = span.x(b.start as f64);
        window.paint_quad(fill(rect(x, top, 1., high), ink_at(lit, 0.3)));
        let line = mono(&b.number.to_string(), 11., lit, window);
        let end = x + 6. + f32::from(line.width);
        if x >= clear && end <= f32::from(bounds.right()) {
            put_line(&line, point(px(x + 6.), px(top + 3.)), 14., window, cx);
            clear = end + 2.;
        }
    }
    for m in marks {
        window.paint_quad(fill(m.bounds, ink_at(m.ink, m.alpha)));
    }
    for t in &f.overview.meets {
        let x = span.x(*t as f64);
        window.paint_quad(fill(rect(x - 1., top, 2., high), rgb(lit)));
        let mut arrow = gpui::PathBuilder::fill();
        arrow.move_to(point(px(x - 7.), px(top + high)));
        arrow.line_to(point(px(x + 7.), px(top + high)));
        arrow.line_to(point(px(x), px(top + high - 8.)));
        arrow.close();
        if let Ok(arrow) = arrow.build() {
            window.paint_path(arrow, rgb(lit));
        }
    }
    let inside = f.overview.start as f64..f.overview.end as f64;
    if let Some(t) = playhead.filter(|t| inside.contains(t)) {
        window.paint_quad(fill(rect(span.x(t), top, 2., high - 12.), rgb(lit)));
    }
}

pub(super) fn paint_lane(
    f: &StepFrame,
    span: Span,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let lit = current().readout.text.rgb;
    beat_lines(f, span, bounds, window);
    let Some(row) = f.rows.iter().find(|r| r.selected) else {
        return;
    };
    let ink = ink(row.ink);
    for b in &f.lower.bars {
        let (from, to) = (span.x(b.start as f64), span.x(b.end as f64));
        let (w, h) = ((to - from - 2.).clamp(1., 10.), b.height as f32 * LANE_BAR);
        let middle = (from + to) / 2.;
        let y = f32::from(bounds.bottom()) - LANE_FOOT - h;
        let body = rect(middle - w / 2., y, w, h);
        paint_hits(
            &[body],
            Corners::all(px(corner(1.))),
            ink,
            row.muted || f.muted,
            b.later_pass,
            window,
        );
        if b.later_pass {
            let line = rgb(dashes(ink)).into();
            window.paint_quad(outline(body, 1., 1., line, BorderStyle::Dashed));
        }
        let line = mono(&b.label, 10., lit, window);
        if f32::from(line.width) + 2. <= to - from {
            let at = point(px(middle) - line.width / 2., px(y - 15.));
            put_line(&line, at, 12., window, cx);
        }
    }
}
