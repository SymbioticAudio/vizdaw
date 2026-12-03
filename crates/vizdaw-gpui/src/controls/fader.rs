//! The long-throw fader (Swift `Fader`, `FaderDrawing`): the dB scale's
//! labels on the left, then the cap column with the well, the scale's
//! ticks either side of it and the cap in the strip kind's colour and the
//! theme's cap style: outlined, flush, or ridged and shaded (ported from
//! symbiotic-design 0.2.3, MIT). Drag up or down anywhere on the cap column
//! (⌥ fine; ⌥ at the press moves a strip fader alone), double-click for
//! 0 dB, Up and Down (⇧ ×10) when focused. No scroll wheel (Swift has none).

use gpui::{
    AnyElement, App, Background, BorderStyle, Bounds, IntoElement, ParentElement, Pixels, Rgba,
    Styled, Window, canvas, div, point, px, quad, rgb, size,
};
use vizdaw_app::mixer::MixerMath;
use vizdaw_app::theme::{CapStyle, Theme};

use super::relief::{self, Layer};
use super::{ControlBinding, StepKeys, drag_state, drag_surface, has_focus};
use crate::appearance::current;
use crate::arrangement::colors;
use crate::legend::Typed;
use crate::registry::RegistryScope;
use crate::strip_palette::tokens;

/// The cap's drawn size (Swift `ControlMetrics.faderCap`).
pub const CAP: (f64, f64) = (29., 42.);
/// The cap's least hit size (Swift `ControlMetrics.faderCapHit`).
pub const CAP_HIT: (f64, f64) = (36., 52.);
/// The scale's label column (Swift `Fader.scaleWidth`).
pub const SCALE_WIDTH: f64 = 24.;
/// The cap column: the cap's hit width.
pub const COLUMN: f64 = CAP_HIT.0;
/// The scale marks: +12 +6 0 −6 −12 −24 −36 −48 −∞ (Swift
/// `StripLayout.faderMarks`).
pub fn marks() -> Vec<(f64, &'static str)> {
    let mut m: Vec<(f64, &'static str)> = [
        (12., "+12"),
        (6., "+6"),
        (0., "0"),
        (-6., "\u{2212}6"),
        (-12., "\u{2212}12"),
        (-24., "\u{2212}24"),
        (-36., "\u{2212}36"),
        (-48., "\u{2212}48"),
    ]
    .into_iter()
    .map(|(db, label)| (MixerMath::fader_position(db), label))
    .collect();
    m.push((0., "\u{2212}\u{221E}"));
    m
}

/// The y (down from the top) of position `v`'s cap centre on a throw of
/// `throw` points.
pub fn cap_y(v: f64, throw: f64) -> f64 {
    let v = if v.is_nan() { 0. } else { v.clamp(0., 1.) };
    CAP.1 / 2. + throw - v * throw
}

/// The whole fader's size for a throw: scale column and cap column wide,
/// the throw and the cap high.
pub fn fader_size(throw: f64) -> (f64, f64) {
    (SCALE_WIDTH + COLUMN, throw.max(0.) + CAP.1)
}

/// Fader `b` with a throw of `throw` points and its cap in `cap`, on the
/// dB scale.
pub fn fader(
    b: &ControlBinding,
    throw: f64,
    cap: Rgba,
    scope: &mut RegistryScope,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let marks: Vec<(f64, String)> = marks()
        .into_iter()
        .map(|(p, l)| (p, l.to_owned()))
        .collect();
    fader_on(b, throw, cap, &marks, scope, window, cx)
}

/// Fader `b` on the scale `marks` (position, label), as [`fader`] (a
/// MIDI strip's 0…127).
pub fn fader_on(
    b: &ControlBinding,
    throw: f64,
    cap: Rgba,
    marks: &[(f64, String)],
    scope: &mut RegistryScope,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let throw = throw.max(0.);
    let (w, h) = fader_size(throw);
    let state = drag_state(b, window, cx);
    let focused = has_focus(&state, window, cx);
    let t = tokens();
    let scale = div()
        .relative()
        .w(px(SCALE_WIDTH as f32))
        .h(px(h as f32))
        .flex_none()
        .children(marks.iter().map(|(p, label)| {
            let (p, label) = (*p, label.clone());
            div()
                .absolute()
                .left_0()
                .w(px((SCALE_WIDTH - 2.) as f32))
                .top(px((cap_y(p, throw) - 6.) as f32))
                .h(px(12.))
                .flex()
                .justify_end()
                .items_center()
                .text_size(px(9.))
                .digits()
                .line_height(px(12.))
                .text_color(rgb(t.fader_scale))
                .child(label)
        }));
    let drawing = Drawing {
        value: b.position,
        throw,
        cap,
        focused,
        touched: b.touched,
        marks: marks.iter().map(|m| m.0).collect(),
    };
    let column = div()
        .relative()
        .w(px(COLUMN as f32))
        .h(px(h as f32))
        .flex_none()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| drawing.paint(bounds, window),
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
    let column = drag_surface(column, b, throw.max(1.), StepKeys::Vertical, &state, cx);
    div()
        .relative()
        .flex()
        .flex_row()
        .flex_none()
        .w(px(w as f32))
        .h(px(h as f32))
        .opacity(if b.enabled { 1. } else { 0.45 })
        .child(scale)
        .child(column)
        .child(scope.control_with("slider", &b.label, b.enabled, Some(&b.value), focused))
        .into_any_element()
}

/// What a fader's layers depend on, beside its scale and the theme.
pub struct CapLook {
    /// The position, 0 to 1.
    pub value: f64,
    pub throw: f64,
    /// The cap's colour.
    pub cap: Rgba,
    /// The window's device pixels to a point.
    pub scale: f32,
}

impl CapLook {
    /// `points` to the nearest device pixel.
    fn snap(&self, points: f64) -> f64 {
        let scale = f64::from(self.scale);
        (points * scale).round() / scale
    }

    /// The cap's place in its column, its top and height on whole device
    /// pixels.
    fn cap_bounds(&self) -> Bounds<Pixels> {
        let top = self.snap(cap_y(self.value, self.throw) - CAP.1 / 2.);
        rect((COLUMN - CAP.0) / 2., top, CAP.0, self.snap(CAP.1))
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Bounds<Pixels> {
    Bounds::new(
        point(px(x as f32), px(y as f32)),
        size(px(w as f32), px(h as f32)),
    )
}

/// The well, the scale's ticks at `marks` and the cap, back to front, with
/// the origin at the cap column's top left (Swift `FaderDrawing.draw`). The
/// cap and what lies on it stand on whole device pixels, so the ridges keep
/// their places on it while it moves.
pub fn layers(look: &CapLook, marks: &[f64], t: &Theme) -> Vec<Layer> {
    let layer = |bounds, radius, fill| Layer {
        bounds,
        radius,
        fill,
        border: None,
    };
    let solid = |c| Background::from(colors::paint(c));
    let r = t.radius.s;
    let cx = COLUMN / 2.;
    let mut out = Vec::with_capacity(marks.len() * 2 + 21);
    // The well, spanning the cap's travel.
    let well = rect(cx - 2., CAP.1 / 2. - 2., 4., look.throw + 4.);
    out.push(layer(well, r, solid(t.fader.well)));
    // The scale's ticks either side of the well.
    for m in marks {
        let y = cap_y(*m, look.throw) - 0.5;
        for x in [cx - 10., cx + 5.] {
            out.push(layer(rect(x, y, 5., 1.), 0., solid(t.fader.scale)));
        }
    }
    // The cap: its shadow, its colour, the light on it.
    let shaded = t.has_relief();
    let style = t.styles.cap_style;
    let line = colors::paint(t.fader.cap_line);
    let cap = look.cap_bounds();
    if shaded && style != CapStyle::Flush {
        let under = cap + point(px(0.), px(look.snap(1.5) as f32));
        out.push(layer(under, r, solid(t.relief.shadow)));
    }
    out.push(Layer {
        border: (style == CapStyle::Outlined).then(|| (1., line.opacity(0.6))),
        ..layer(cap, r, look.cap.into())
    });
    if shaded {
        let shine = relief::down(t.relief.cap_top, t.relief.cap_bottom);
        out.push(layer(cap, r, shine));
    }
    let left = f64::from(cap.left());
    let middle = f64::from(cap.center().y);
    if style == CapStyle::Ridged {
        // Four ridges above the value line, and their mirror images below,
        // each with a light edge under it.
        let (high, edge) = (look.snap(1.), look.snap(0.75));
        let dark = if shaded {
            solid(t.relief.shadow)
        } else {
            line.opacity(0.4).into()
        };
        for i in 1..=4 {
            let up = look.snap(middle - f64::from(i) * CAP.1 / 11. - 0.5);
            for y in [up, 2. * middle - up - high] {
                let w = CAP.0 - 8.;
                out.push(layer(rect(left + 4., y, w, high), 0., dark));
                if shaded {
                    let under = rect(left + 4., y + high, w, edge);
                    out.push(layer(under, 0., solid(t.relief.highlight)));
                }
            }
        }
    }
    // The value line across it.
    let across = rect(left + 2., middle - 1., CAP.0 - 4., 2.);
    out.push(layer(across, 0., line.into()));
    out
}

/// The fader's drawing, apart from its behaviour.
struct Drawing {
    value: f64,
    throw: f64,
    cap: Rgba,
    focused: bool,
    touched: bool,
    marks: Vec<f64>,
}

impl Drawing {
    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let t = current();
        let look = CapLook {
            value: self.value,
            throw: self.throw,
            cap: self.cap,
            scale: window.scale_factor(),
        };
        let mut layers = layers(&look, &self.marks, t);
        for l in &mut layers {
            l.bounds.origin += bounds.origin;
        }
        relief::paint(&layers, window);
        if self.focused {
            let cap = look.cap_bounds() + bounds.origin;
            window.paint_quad(ring(cap.dilate(px(2.)), t.radius.s + 2.));
        }
        if self.touched {
            window.paint_quad(ring(bounds, t.radius.s));
        }
    }
}

/// A 2-point ring in the focus colour (focus, and the touch ring).
pub(crate) fn ring(bounds: Bounds<Pixels>, radius: f32) -> gpui::PaintQuad {
    let c = rgb(tokens().focus_ring);
    quad(
        bounds,
        px(radius),
        gpui::transparent_black(),
        px(2.),
        c,
        BorderStyle::Solid,
    )
}
